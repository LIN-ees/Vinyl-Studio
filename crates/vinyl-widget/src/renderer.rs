//! Lean DX12 DirectComposition renderer for Stage 2A (`Classic` & `Holo`, naked `has_plinth = 0.0`).
//! - Uses `request_adapter(PowerPreference::LowPower)` and `wgpu::MemoryHints::MemoryUsage`.
//! - Lazily compiles finish pipelines (only active finish compiles on startup).
//! - Downscale-only cover texture with full CPU-generated 2x2 mipmap chain uploaded via `queue.write_texture`.
//! - 512x512 4x SSAA MRT static bake, 96-gon disc, 64-gon shadow annulus, dynamic tonearm OBB.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::config::FinishKind;
use crate::physics::{compute_tonearm_obb, DISC_MESH_R, PLATTER_OUTER};
use crate::shaders::{bake_wgsl, disc_wgsl, shadow_wgsl, tonearm_wgsl};

pub const BAKE_SIZE: u32 = 512;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct Uniforms {
    pub theta: f32,
    pub visual_omega: f32,
    pub arm_angle: f32,
    pub lift_height: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub time: f32,
    pub has_plinth: f32,
    pub base_tint: [f32; 4],
    pub swirl_accent: [f32; 4],
    pub rim_highlight: [f32; 4],
    pub track_bands: [f32; 4],
    pub finish_id: i32,
    pub _pad0: i32,
    pub _pad1: i32,
    pub _pad2: i32,
}

/// Generates a complete 2x2 box-filter RGBA8 mipmap chain down to 1x1 (`next = (cur / 2).max(1)`).
pub fn generate_rgba_mip_chain(size: u32, level0: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let sz0 = size.max(1);
    let expected = (sz0 as usize) * (sz0 as usize) * 4;
    assert_eq!(level0.len(), expected, "level0 RGBA byte length mismatch");
    let mut levels: Vec<(u32, Vec<u8>)> = Vec::with_capacity(10);
    levels.push((sz0, level0.to_vec()));
    let mut cur_sz = sz0;
    while cur_sz > 1 {
        let next_sz = (cur_sz / 2).max(1);
        let prev = &levels.last().unwrap().1;
        let mut next = vec![0u8; (next_sz as usize) * (next_sz as usize) * 4];
        for ny in 0..next_sz {
            let y0 = (ny * 2).min(cur_sz - 1) as usize;
            let y1 = (ny * 2 + 1).min(cur_sz - 1) as usize;
            for nx in 0..next_sz {
                let x0 = (nx * 2).min(cur_sz - 1) as usize;
                let x1 = (nx * 2 + 1).min(cur_sz - 1) as usize;
                let stride = cur_sz as usize;
                let i00 = (y0 * stride + x0) * 4;
                let i10 = (y0 * stride + x1) * 4;
                let i01 = (y1 * stride + x0) * 4;
                let i11 = (y1 * stride + x1) * 4;
                let dst = ((ny as usize) * (next_sz as usize) + (nx as usize)) * 4;
                for c in 0..4 {
                    let sum = prev[i00 + c] as u32
                        + prev[i10 + c] as u32
                        + prev[i01 + c] as u32
                        + prev[i11 + c] as u32;
                    next[dst + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push((next_sz, next));
        cur_sz = next_sz;
    }
    levels
}

fn palette_for_finish(finish: FinishKind) -> ([f32; 4], [f32; 4], [f32; 4]) {
    match finish {
        FinishKind::Classic => (
            [0.18, 0.14, 0.18, 1.0],
            [0.52, 0.24, 0.28, 1.0],
            [0.88, 0.78, 0.72, 1.0],
        ),
        FinishKind::Holo => (
            [0.125, 0.19, 0.345, 1.0],
            [0.243, 0.447, 0.776, 1.0],
            [0.66, 0.808, 0.973, 1.0],
        ),
    }
}

fn finish_shader_id(finish: FinishKind) -> i32 {
    match finish {
        FinishKind::Classic => 0,
        FinishKind::Holo => 2,
    }
}

fn build_disc_mesh(segments: u32) -> (Vec<[f32; 2]>, Vec<u16>) {
    let outer_r = DISC_MESH_R / (std::f32::consts::PI / segments as f32).cos();
    let mut verts = Vec::with_capacity((segments + 1) as usize);
    verts.push([0.0, 0.0]);
    for i in 0..segments {
        let a = (i as f32 / segments as f32) * std::f32::consts::TAU;
        verts.push([a.cos() * outer_r, a.sin() * outer_r]);
    }
    let mut indices = Vec::with_capacity((segments * 3) as usize);
    for i in 0..segments {
        indices.push(0);
        indices.push((i + 1) as u16);
        indices.push((((i + 1) % segments) + 1) as u16);
    }
    (verts, indices)
}

fn build_shadow_annulus(segments: u32) -> (Vec<[f32; 2]>, Vec<u16>) {
    let inner_r = PLATTER_OUTER - 0.14;
    let outer_r = PLATTER_OUTER + 0.155;
    let cx = 0.025f32;
    let cy = -0.040f32;
    let mut verts = Vec::with_capacity((segments * 2) as usize);
    let mut indices = Vec::with_capacity((segments * 6) as usize);
    for i in 0..segments {
        let a = (i as f32 / segments as f32) * std::f32::consts::TAU;
        let (ca, sa) = (a.cos(), a.sin());
        verts.push([cx + ca * inner_r, cy + sa * inner_r]);
        verts.push([cx + ca * outer_r, cy + sa * outer_r]);
        let cur = (i * 2) as u16;
        let next = (((i + 1) % segments) * 2) as u16;
        indices.extend_from_slice(&[cur, cur + 1, next + 1, cur, next + 1, next]);
    }
    (verts, indices)
}

pub struct StartupTiming {
    pub adapter_ms: f64,
    pub device_ms: f64,
    pub pipeline_ms: f64,
    pub bake_ms: f64,
}

pub struct VinylRenderer {
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    target_format: wgpu::TextureFormat,
    device: wgpu::Device,
    queue: wgpu::Queue,

    uniform_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
    cover_sampler: wgpu::Sampler,

    cover_size: u32,
    cover_tex: wgpu::Texture,
    cover_view: wgpu::TextureView,
    baked_albedo_view: wgpu::TextureView,
    baked_groove_view: wgpu::TextureView,

    disc_vbuf: wgpu::Buffer,
    disc_ibuf: wgpu::Buffer,
    disc_index_count: u32,
    shadow_vbuf: wgpu::Buffer,
    shadow_ibuf: wgpu::Buffer,
    shadow_index_count: u32,
    arm_vbuf: wgpu::Buffer,

    bake_pipeline: wgpu::RenderPipeline,
    bake_bgl: wgpu::BindGroupLayout,
    bake_bg: wgpu::BindGroup,

    shadow_pipeline: wgpu::RenderPipeline,
    shadow_bg: wgpu::BindGroup,

    disc_bgl: wgpu::BindGroupLayout,
    disc_pl_layout: wgpu::PipelineLayout,
    disc_bg: wgpu::BindGroup,
    classic_pipeline: Option<wgpu::RenderPipeline>,
    holo_pipeline: Option<wgpu::RenderPipeline>,

    tonearm_pipeline: wgpu::RenderPipeline,
    tonearm_bg: wgpu::BindGroup,

    pub active_finish: FinishKind,
    pub surface_format: wgpu::TextureFormat,
    pub alpha_mode: wgpu::CompositeAlphaMode,
    pub timing: StartupTiming,
    pub adapter_name: String,
    uniforms: Uniforms,
}

impl VinylRenderer {
    pub fn new_windowed(
        window: Arc<Window>,
        phys_w: u32,
        phys_h: u32,
        initial_finish: FinishKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
    ) -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    presentation_system: wgpu::wgt::Dx12SwapchainKind::DxgiFromVisual,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        });
        let surface = instance.create_surface(window).expect("create_surface");

        // Request LowPower directly instead of enumerate_adapters -> avoids waking sleeping RTX 4060!
        let t_adp = Instant::now();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .expect("request_adapter");
        let adapter_ms = t_adp.elapsed().as_secs_f64() * 1000.0;

        let caps = surface.get_capabilities(&adapter);
        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            caps.alpha_modes[0]
        };
        // CRITICAL: Shaders output sRGB-encoded colors ported from WebGL2.
        // Pick a non-sRGB swapchain format to prevent hardware double-Gamma washout!
        let target_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
            .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
            .expect("non-sRGB DX12 surface format");
        assert!(
            !target_format.is_srgb(),
            "surface format must be non-sRGB, got {target_format:?}"
        );
        assert_eq!(
            alpha_mode,
            wgpu::CompositeAlphaMode::PreMultiplied,
            "DirectComposition requires PreMultiplied alpha, got {alpha_mode:?} (available: {:?})",
            caps.alpha_modes
        );
        let mut r = Self::init_core(
            adapter,
            Some(surface),
            target_format,
            Some((phys_w.max(1), phys_h.max(1), alpha_mode)),
            initial_finish,
            initial_cover_size,
            initial_cover_rgba,
            adapter_ms,
        );
        r.update_obb(r.uniforms.arm_angle, r.uniforms.lift_height);
        r
    }

    pub fn new_headless(
        initial_finish: FinishKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
    ) -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            ..Default::default()
        });
        let t_adp = Instant::now();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .expect("headless adapter");
        let adapter_ms = t_adp.elapsed().as_secs_f64() * 1000.0;
        Self::init_core(
            adapter,
            None,
            wgpu::TextureFormat::Rgba8Unorm,
            None,
            initial_finish,
            initial_cover_size,
            initial_cover_rgba,
            adapter_ms,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn init_core(
        adapter: wgpu::Adapter,
        surface: Option<wgpu::Surface<'static>>,
        target_format: wgpu::TextureFormat,
        surf_cfg: Option<(u32, u32, wgpu::CompositeAlphaMode)>,
        initial_finish: FinishKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
        adapter_ms: f64,
    ) -> Self {
        let adapter_name = adapter.get_info().name;
        let t_dev = Instant::now();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vinyl-widget-dev"),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .expect("request_device");
        let device_ms = t_dev.elapsed().as_secs_f64() * 1000.0;

        let config = if let (Some(ref s), Some((w, h, alpha_mode))) = (&surface, surf_cfg) {
            let c = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: target_format,
                width: w,
                height: h,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 1,
                alpha_mode,
                view_formats: vec![],
            };
            s.configure(&device, &c);
            Some(c)
        } else {
            None
        };

        let (base_tint, swirl_accent, rim_highlight) = palette_for_finish(initial_finish);
        let uniforms = Uniforms {
            theta: 0.0,
            visual_omega: 0.0,
            arm_angle: -0.165,
            lift_height: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            time: 0.0,
            has_plinth: 0.0, // Stage 2A naked widget strictly hides base hardware
            base_tint,
            swirl_accent,
            rim_highlight,
            track_bands: [0.24, 0.44, 0.63, 0.81],
            finish_id: finish_shader_id(initial_finish),
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vinyl-uniforms"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let cover_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cover-trilinear-aniso"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 4,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let (cover_tex, cover_view) =
            Self::create_cover_texture_and_upload(&device, &queue, initial_cover_size, initial_cover_rgba);

        fn mrt_desc(label: &str) -> wgpu::TextureDescriptor<'_> {
            wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: BAKE_SIZE,
                    height: BAKE_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }
        }
        let baked_albedo_tex = device.create_texture(&mrt_desc("baked-albedo"));
        let baked_groove_tex = device.create_texture(&mrt_desc("baked-groove"));
        let baked_albedo_view = baked_albedo_tex.create_view(&Default::default());
        let baked_groove_view = baked_groove_tex.create_view(&Default::default());

        // Tight clipped geometry
        let (dv, di) = build_disc_mesh(96);
        let disc_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("disc-vb"),
            contents: bytemuck::cast_slice(&dv),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let disc_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("disc-ib"),
            contents: bytemuck::cast_slice(&di),
            usage: wgpu::BufferUsages::INDEX,
        });
        let (sv, si) = build_shadow_annulus(64);
        let shadow_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shadow-vb"),
            contents: bytemuck::cast_slice(&sv),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let shadow_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shadow-ib"),
            contents: bytemuck::cast_slice(&si),
            usage: wgpu::BufferUsages::INDEX,
        });
        let arm_init = compute_tonearm_obb(uniforms.arm_angle, uniforms.lift_height);
        let arm_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("arm-vb"),
            contents: bytemuck::cast_slice(&arm_init),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        let pos2_layout = [wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        }];

        let t_pipe = Instant::now();
        // Bake MRT pipeline
        let bake_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bake-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let bake_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bake-bg"),
            layout: &bake_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&cover_view) },
            ],
        });
        let bake_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bake-pl-layout"),
            bind_group_layouts: &[&bake_bgl],
            push_constant_ranges: &[],
        });
        let bake_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bake-wgsl"),
            source: wgpu::ShaderSource::Wgsl(bake_wgsl().into()),
        });
        let bake_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bake-pipeline"),
            layout: Some(&bake_pl_layout),
            vertex: wgpu::VertexState {
                module: &bake_sm,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &bake_sm,
                entry_point: Some("fs_main"),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });

        // Shadow & Tonearm shared uniform-only BGL
        let u_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("u-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let u_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("u-bg"),
            layout: &u_bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() }],
        });
        let u_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("u-pl-layout"),
            bind_group_layouts: &[&u_bgl],
            push_constant_ranges: &[],
        });

        let sh_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow-wgsl"),
            source: wgpu::ShaderSource::Wgsl(shadow_wgsl().into()),
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow-pl"),
            layout: Some(&u_pl_layout),
            vertex: wgpu::VertexState {
                module: &sh_sm,
                entry_point: Some("vs_main"),
                buffers: &pos2_layout,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &sh_sm,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });

        let arm_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tonearm-wgsl"),
            source: wgpu::ShaderSource::Wgsl(tonearm_wgsl().into()),
        });
        let tonearm_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tonearm-pl"),
            layout: Some(&u_pl_layout),
            vertex: wgpu::VertexState {
                module: &arm_sm,
                entry_point: Some("vs_main"),
                buffers: &pos2_layout,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &arm_sm,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });

        // Disc BGL (lazy finish compilation!)
        let disc_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("disc-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let disc_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("disc-bg"),
            layout: &disc_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&baked_albedo_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&baked_groove_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&cover_view) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&cover_sampler) },
            ],
        });
        let disc_pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("disc-pl-layout"),
            bind_group_layouts: &[&disc_bgl],
            push_constant_ranges: &[],
        });

        let mut classic_pipeline = None;
        let mut holo_pipeline = None;
        match initial_finish {
            FinishKind::Classic => {
                classic_pipeline = Some(Self::compile_disc_pipeline(&device, &disc_pl_layout, target_format, false));
            }
            FinishKind::Holo => {
                holo_pipeline = Some(Self::compile_disc_pipeline(&device, &disc_pl_layout, target_format, true));
            }
        }
        let pipeline_ms = t_pipe.elapsed().as_secs_f64() * 1000.0;

        let mut this = Self {
            surface,
            config,
            target_format,
            device,
            queue,
            uniform_buf,
            sampler,
            cover_sampler,
            cover_size: initial_cover_size,
            cover_tex,
            cover_view,
            baked_albedo_view,
            baked_groove_view,
            disc_vbuf,
            disc_ibuf,
            disc_index_count: di.len() as u32,
            shadow_vbuf,
            shadow_ibuf,
            shadow_index_count: si.len() as u32,
            arm_vbuf,
            bake_pipeline,
            bake_bgl,
            bake_bg,
            shadow_pipeline,
            shadow_bg: u_bg.clone(),
            disc_bgl,
            disc_pl_layout,
            disc_bg,
            classic_pipeline,
            holo_pipeline,
            tonearm_pipeline,
            tonearm_bg: u_bg,
            active_finish: initial_finish,
            surface_format: target_format,
            alpha_mode: surf_cfg
                .map(|(_, _, a)| a)
                .unwrap_or(wgpu::CompositeAlphaMode::PreMultiplied),
            timing: StartupTiming {
                adapter_ms,
                device_ms,
                pipeline_ms,
                bake_ms: 0.0,
            },
            adapter_name,
            uniforms,
        };
        let t_bake = Instant::now();
        this.bake_static();
        this.timing.bake_ms = t_bake.elapsed().as_secs_f64() * 1000.0;
        let _ = (&this.sampler, &this.bake_bgl, &this.disc_bgl, &this.cover_view);
        this
    }

    fn compile_disc_pipeline(
        device: &wgpu::Device,
        pl_layout: &wgpu::PipelineLayout,
        target_format: wgpu::TextureFormat,
        is_holo: bool,
    ) -> wgpu::RenderPipeline {
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(if is_holo { "disc-holo" } else { "disc-classic" }),
            source: wgpu::ShaderSource::Wgsl(disc_wgsl(is_holo).into()),
        });
        let pos2_layout = [wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        }];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(if is_holo { "disc-holo-pl" } else { "disc-classic-pl" }),
            layout: Some(pl_layout),
            vertex: wgpu::VertexState {
                module: &sm,
                entry_point: Some("vs_main"),
                buffers: &pos2_layout,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &sm,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        })
    }

    pub fn set_finish(&mut self, finish: FinishKind) {
        if self.active_finish == finish {
            return;
        }
        self.active_finish = finish;
        let (base, swirl, rim) = palette_for_finish(finish);
        self.uniforms.base_tint = base;
        self.uniforms.swirl_accent = swirl;
        self.uniforms.rim_highlight = rim;
        self.uniforms.finish_id = finish_shader_id(finish);
        match finish {
            FinishKind::Classic if self.classic_pipeline.is_none() => {
                self.classic_pipeline = Some(Self::compile_disc_pipeline(
                    &self.device,
                    &self.disc_pl_layout,
                    self.target_format,
                    false,
                ));
            }
            FinishKind::Holo if self.holo_pipeline.is_none() => {
                self.holo_pipeline = Some(Self::compile_disc_pipeline(
                    &self.device,
                    &self.disc_pl_layout,
                    self.target_format,
                    true,
                ));
            }
            _ => {}
        }
        self.bake_static();
    }

    fn upload_cover_mips(queue: &wgpu::Queue, tex: &wgpu::Texture, size: u32, rgba: &[u8]) {
        let mips = generate_rgba_mip_chain(size, rgba);
        for (level, (sz, data)) in mips.iter().enumerate() {
            // queue.write_texture handles non-256-aligned row pitches (e.g. 135*4 = 540 B) automatically.
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(sz * 4),
                    rows_per_image: Some(*sz),
                },
                wgpu::Extent3d {
                    width: *sz,
                    height: *sz,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn create_cover_texture_and_upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: u32,
        rgba: &[u8],
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let sz = size.max(1);
        let mip_level_count = (sz as f32).log2().floor() as u32 + 1;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vinyl-cover"),
            size: wgpu::Extent3d {
                width: sz,
                height: sz,
                depth_or_array_layers: 1,
            },
            mip_level_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self::upload_cover_mips(queue, &tex, sz, rgba);
        let view = tex.create_view(&Default::default());
        (tex, view)
    }

    pub fn set_cover_rgba(&mut self, size: u32, rgba: &[u8]) {
        let sz = size.max(1);
        if sz == self.cover_size {
            Self::upload_cover_mips(&self.queue, &self.cover_tex, sz, rgba);
        } else {
            let (tex, view) = Self::create_cover_texture_and_upload(&self.device, &self.queue, sz, rgba);
            self.bake_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bake-bg"),
                layout: &self.bake_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniform_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&view) },
                ],
            });
            self.disc_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("disc-bg"),
                layout: &self.disc_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.uniform_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.baked_albedo_view) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.baked_groove_view) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&self.cover_sampler) },
                ],
            });
            self.cover_tex = tex;
            self.cover_view = view;
            self.cover_size = sz;
        }
        self.bake_static();
    }

    pub fn bake_static(&mut self) {
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake-mrt"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.baked_albedo_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.baked_groove_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    }),
                ],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&self.bake_pipeline);
            rp.set_bind_group(0, &self.bake_bg, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
    }

    /// Synchronous immediate surface reconfigure on Resized (prevents DirectComposition flash/clip).
    pub fn resize(&mut self, phys_w: u32, phys_h: u32) {
        if phys_w == 0 || phys_h == 0 {
            return;
        }
        if let (Some(ref s), Some(ref mut c)) = (&self.surface, &mut self.config) {
            if c.width != phys_w || c.height != phys_h {
                c.width = phys_w;
                c.height = phys_h;
                s.configure(&self.device, c);
            }
        }
    }

    fn update_obb(&mut self, arm_angle: f32, lift_height: f32) {
        let verts = compute_tonearm_obb(arm_angle, lift_height);
        self.queue
            .write_buffer(&self.arm_vbuf, 0, bytemuck::cast_slice(&verts));
    }

    pub fn render_to_view(
        &mut self,
        view: &wgpu::TextureView,
        theta: f32,
        visual_omega: f32,
        arm_angle: f32,
        lift_height: f32,
        time: f32,
    ) {
        self.uniforms.theta = theta;
        self.uniforms.visual_omega = visual_omega;
        self.uniforms.arm_angle = arm_angle;
        self.uniforms.lift_height = lift_height;
        self.uniforms.time = time;
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));
        self.update_obb(arm_angle, lift_height);

        let disc_pl = match self.active_finish {
            FinishKind::Classic => self.classic_pipeline.as_ref().expect("classic compiled"),
            FinishKind::Holo => self.holo_pipeline.as_ref().expect("holo compiled"),
        };

        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vinyl-widget-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            // 1. Shadow annulus
            rp.set_pipeline(&self.shadow_pipeline);
            rp.set_bind_group(0, &self.shadow_bg, &[]);
            rp.set_vertex_buffer(0, self.shadow_vbuf.slice(..));
            rp.set_index_buffer(self.shadow_ibuf.slice(..), wgpu::IndexFormat::Uint16);
            rp.draw_indexed(0..self.shadow_index_count, 0, 0..1);

            // 2. Clipped 96-gon disc
            rp.set_pipeline(disc_pl);
            rp.set_bind_group(0, &self.disc_bg, &[]);
            rp.set_vertex_buffer(0, self.disc_vbuf.slice(..));
            rp.set_index_buffer(self.disc_ibuf.slice(..), wgpu::IndexFormat::Uint16);
            rp.draw_indexed(0..self.disc_index_count, 0, 0..1);

            // 3. Dynamic compact OBB tonearm (naked has_plinth = 0.0)
            rp.set_pipeline(&self.tonearm_pipeline);
            rp.set_bind_group(0, &self.tonearm_bg, &[]);
            rp.set_vertex_buffer(0, self.arm_vbuf.slice(..));
            rp.draw(0..4, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
    }

    pub fn render_frame(
        &mut self,
        theta: f32,
        visual_omega: f32,
        arm_angle: f32,
        lift_height: f32,
        time: f32,
    ) -> bool {
        let Some(ref surface) = self.surface else { return false };
        let frame = match surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                if let Some(ref c) = self.config {
                    surface.configure(&self.device, c);
                }
                return false;
            }
            Err(_) => return false,
        };
        let view = frame.texture.create_view(&Default::default());
        self.render_to_view(&view, theta, visual_omega, arm_angle, lift_height, time);
        frame.present();
        true
    }

    /// Offscreen 512x512 RGBA readback for visual audit + corners/midpoints/all-borders alpha check.
    /// Returns `(corners_ok, edges_ok, center_ok, borders_max_alpha)`.
    pub fn render_audit_png(
        &mut self,
        finish: FinishKind,
        theta: f32,
        arm_angle: f32,
        lift_height: f32,
        out_path: &Path,
    ) -> (bool, bool, bool, u8) {
        self.set_finish(finish);
        let rt = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("audit-rt"),
            size: wgpu::Extent3d {
                width: BAKE_SIZE,
                height: BAKE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = rt.create_view(&Default::default());
        self.render_to_view(&view, theta, 0.6283185, arm_angle, lift_height, 1.25);

        let row_bytes = BAKE_SIZE * 4;
        let read_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("audit-buf"),
            size: (row_bytes * BAKE_SIZE) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            rt.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(BAKE_SIZE),
                },
            },
            wgpu::Extent3d {
                width: BAKE_SIZE,
                height: BAKE_SIZE,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));
        let slice = read_buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range();
        let mut straight = vec![0u8; data.len()];
        for chunk in straight.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
            let (dst, src) = chunk;
            let a = src[3];
            if a == 0 || a == 255 {
                dst.copy_from_slice(src);
            } else {
                let af = a as f32 / 255.0;
                dst[0] = ((src[0] as f32 / af).min(255.0)) as u8;
                dst[1] = ((src[1] as f32 / af).min(255.0)) as u8;
                dst[2] = ((src[2] as f32 / af).min(255.0)) as u8;
                dst[3] = a;
            }
        }
        let px = |x: u32, y: u32| straight[((y * BAKE_SIZE + x) * 4 + 3) as usize];
        let last = BAKE_SIZE - 1;
        let mid = BAKE_SIZE / 2;
        let corners_ok = px(0, 0) == 0 && px(last, 0) == 0 && px(0, last) == 0 && px(last, last) == 0;
        let midpoints_ok =
            px(mid, 0) == 0 && px(mid, last) == 0 && px(0, mid) == 0 && px(last, mid) == 0;
        let mut borders_max_alpha = 0u8;
        for i in 0..BAKE_SIZE {
            borders_max_alpha = borders_max_alpha
                .max(px(i, 0))
                .max(px(i, last))
                .max(px(0, i))
                .max(px(last, i));
        }
        let edges_ok = midpoints_ok && borders_max_alpha == 0;
        let center_ok = px(mid, mid) > 240;
        drop(data);
        read_buf.unmap();

        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let img = image::RgbaImage::from_raw(BAKE_SIZE, BAKE_SIZE, straight).expect("rgba image");
        img.save(out_path).expect("save audit png");
        (corners_ok, edges_ok, center_ok, borders_max_alpha)
    }
}
