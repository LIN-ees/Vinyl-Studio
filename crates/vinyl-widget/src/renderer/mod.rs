//! Lean DX12 DirectComposition renderer orchestrator (Stage 2B: 4 finishes, 3 plinths,
//! lazy 160x160 R16Float fluid pass, 3-level alpha-weighted linear-light albedo mipmaps,
//! OKLab palette-driven shading, non-sRGB swapchain + PreMultiplied alpha).

mod audit;
pub mod cover;
mod crossfade;
mod fluid_pass;
mod geometry;
mod pipelines;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::config::{FinishKind, PlinthKind};
use crate::palette::{extract_vinyl_palette, VinylPalette};
use crate::physics::compute_tonearm_obb;
use cover::{create_cover_texture_and_upload, upload_cover_mips};
use crossfade::CoverCrossfade;
use fluid_pass::FluidPass;
use geometry::{build_disc_mesh, build_shadow_annulus};
use pipelines::{
    compile_disc_pipeline, create_bake_pipeline, create_blit_mip_pipeline, create_disc_bgl,
    create_plinth_pipeline, create_shadow_pipeline, create_tonearm_pipeline,
    create_uniform_only_layout, init_windowed_surface,
};

#[cfg(test)]
pub use cover::generate_rgba_mip_chain;

pub const BAKE_SIZE: u32 = 512;
const FULLSCREEN_QUAD: [[f32; 2]; 6] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
];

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
    pub plinth_id: i32,
    pub plinth_scale: f32,
    pub is_playing: f32,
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
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,

    uniform_buf: wgpu::Buffer,
    sampler: wgpu::Sampler,
    cover_sampler: wgpu::Sampler,

    cover_size: u32,
    cover_tex: wgpu::Texture,
    cover_view: wgpu::TextureView,
    baked_albedo_tex: wgpu::Texture,
    baked_albedo_view: wgpu::TextureView,
    baked_albedo_mips: [wgpu::TextureView; 3],
    baked_groove_view: wgpu::TextureView,
    crossfade: CoverCrossfade,

    disc_vbuf: wgpu::Buffer,
    disc_ibuf: wgpu::Buffer,
    disc_index_count: u32,
    shadow_vbuf: wgpu::Buffer,
    shadow_ibuf: wgpu::Buffer,
    shadow_index_count: u32,
    plinth_vbuf: wgpu::Buffer,
    arm_vbuf: wgpu::Buffer,

    bake_pipeline: wgpu::RenderPipeline,
    bake_bgl: wgpu::BindGroupLayout,
    bake_bg: wgpu::BindGroup,

    blit_mip_pipeline: wgpu::RenderPipeline,
    blit_mip_bgs: [wgpu::BindGroup; 2],

    u_pl_layout: wgpu::PipelineLayout,
    u_bg: wgpu::BindGroup,
    shadow_pipeline: wgpu::RenderPipeline,
    plinth_pipeline: Option<wgpu::RenderPipeline>,
    tonearm_pipeline: wgpu::RenderPipeline,

    disc_bgl: wgpu::BindGroupLayout,
    disc_pl_layout: wgpu::PipelineLayout,
    disc_bgs: [wgpu::BindGroup; 2],
    disc_pipelines: [Option<wgpu::RenderPipeline>; 4],

    fluid_pass: FluidPass,

    pub active_finish: FinishKind,
    pub active_plinth: PlinthKind,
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
        initial_plinth: PlinthKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
        initial_palette: VinylPalette,
    ) -> Result<Self, String> {
        let init = init_windowed_surface(window)?;
        let mut r = Self::init_core(
            init.adapter,
            Some(init.surface),
            init.format,
            Some((phys_w.max(1), phys_h.max(1), init.alpha_mode)),
            initial_finish,
            initial_plinth,
            initial_cover_size,
            initial_cover_rgba,
            initial_palette,
            init.adapter_ms,
        )?;
        r.update_obb(r.uniforms.arm_angle, r.uniforms.lift_height);
        Ok(r)
    }

    pub fn new_headless(
        initial_finish: FinishKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
        initial_palette: VinylPalette,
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
            PlinthKind::None,
            initial_cover_size,
            initial_cover_rgba,
            initial_palette,
            adapter_ms,
        )
        .expect("headless renderer init")
    }

    #[allow(clippy::too_many_arguments)]
    fn init_core(
        adapter: wgpu::Adapter,
        surface: Option<wgpu::Surface<'static>>,
        target_format: wgpu::TextureFormat,
        surf_cfg: Option<(u32, u32, wgpu::CompositeAlphaMode)>,
        initial_finish: FinishKind,
        initial_plinth: PlinthKind,
        initial_cover_size: u32,
        initial_cover_rgba: &[u8],
        initial_palette: VinylPalette,
        adapter_ms: f64,
    ) -> Result<Self, String> {
        let adapter_name = adapter.get_info().name;
        let t_dev = Instant::now();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vinyl-widget-dev"),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("Failed to initialize DirectX 12 device ({adapter_name}): {e}"))?;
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

        let uniforms = Uniforms {
            theta: 0.0,
            visual_omega: 0.0,
            arm_angle: -0.165,
            lift_height: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            time: 0.0,
            has_plinth: if initial_plinth.has_plinth() { 1.0 } else { 0.0 },
            base_tint: initial_palette.base_vec4(),
            swirl_accent: initial_palette.swirl_vec4(),
            rim_highlight: initial_palette.rim_vec4(),
            track_bands: [0.24, 0.44, 0.63, 0.81],
            finish_id: initial_finish.finish_id(),
            plinth_id: initial_plinth.plinth_id(),
            plinth_scale: initial_plinth.scene_scale(),
            is_playing: 0.0,
        };
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vinyl-uniforms"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("albedo-trilinear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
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
            create_cover_texture_and_upload(&device, &queue, initial_cover_size, initial_cover_rgba);

        let albedo_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("baked-albedo"),
            size: wgpu::Extent3d { width: BAKE_SIZE, height: BAKE_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let baked_albedo_view = albedo_tex.create_view(&Default::default());
        let mip_view = |lv: u32| {
            albedo_tex.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: lv,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let baked_albedo_mips = [mip_view(0), mip_view(1), mip_view(2)];

        let groove_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("baked-groove"),
            size: wgpu::Extent3d { width: BAKE_SIZE, height: BAKE_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let baked_groove_view = groove_tex.create_view(&Default::default());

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
        let plinth_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("plinth-vb"),
            contents: bytemuck::cast_slice(&FULLSCREEN_QUAD),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let arm_init = compute_tonearm_obb(uniforms.arm_angle, uniforms.lift_height, initial_plinth.has_plinth());
        let arm_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("arm-vb"),
            contents: bytemuck::cast_slice(&arm_init),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        let mut fluid_pass = FluidPass::new(&device, &queue);
        let crossfade = CoverCrossfade::new(BAKE_SIZE, initial_palette);
        let t_pipe = Instant::now();
        let (bake_bgl, bake_pipeline) = create_bake_pipeline(&device);
        let bake_bg = Self::make_bake_bg(&device, &bake_bgl, &uniform_buf, &sampler, &cover_view);

        let (blit_bgl, blit_mip_pipeline) = create_blit_mip_pipeline(&device);
        let mk_blit_bg = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit-mip-bg"),
                layout: &blit_bgl,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) }],
            })
        };
        let blit_mip_bgs = [mk_blit_bg(&baked_albedo_mips[0]), mk_blit_bg(&baked_albedo_mips[1])];

        let (u_bgl, u_pl_layout) = create_uniform_only_layout(&device);
        let u_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("u-bg"),
            layout: &u_bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buf.as_entire_binding() }],
        });
        let shadow_pipeline = create_shadow_pipeline(&device, &u_pl_layout, target_format);
        let plinth_pipeline = if initial_plinth.has_plinth() {
            Some(create_plinth_pipeline(&device, &u_pl_layout, target_format))
        } else {
            None
        };
        let tonearm_pipeline = create_tonearm_pipeline(&device, &u_pl_layout, target_format);

        let (disc_bgl, disc_pl_layout) = create_disc_bgl(&device);
        if initial_finish == FinishKind::Liquid {
            fluid_pass.ensure_initialized(&device, &queue, &sampler);
        }
        let disc_bgs = Self::make_disc_bgs(
            &device,
            &disc_bgl,
            &uniform_buf,
            &sampler,
            &baked_albedo_view,
            &baked_groove_view,
            &cover_view,
            &cover_sampler,
            &fluid_pass,
            crossfade.prev_view(&baked_albedo_view),
        );
        let mut disc_pipelines: [Option<wgpu::RenderPipeline>; 4] = [None, None, None, None];
        disc_pipelines[initial_finish.finish_id() as usize] =
            Some(compile_disc_pipeline(&device, &disc_pl_layout, target_format, initial_finish));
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
            baked_albedo_tex: albedo_tex,
            baked_albedo_view,
            baked_albedo_mips,
            baked_groove_view,
            crossfade,
            disc_vbuf,
            disc_ibuf,
            disc_index_count: di.len() as u32,
            shadow_vbuf,
            shadow_ibuf,
            shadow_index_count: si.len() as u32,
            plinth_vbuf,
            arm_vbuf,
            bake_pipeline,
            bake_bgl,
            bake_bg,
            blit_mip_pipeline,
            blit_mip_bgs,
            u_pl_layout,
            u_bg,
            shadow_pipeline,
            plinth_pipeline,
            tonearm_pipeline,
            disc_bgl,
            disc_pl_layout,
            disc_bgs,
            disc_pipelines,
            fluid_pass,
            active_finish: initial_finish,
            active_plinth: initial_plinth,
            surface_format: target_format,
            alpha_mode: surf_cfg.map(|(_, _, a)| a).unwrap_or(wgpu::CompositeAlphaMode::PreMultiplied),
            timing: StartupTiming { adapter_ms, device_ms, pipeline_ms, bake_ms: 0.0 },
            adapter_name,
            uniforms,
        };
        let t_bake = Instant::now();
        this.bake_static();
        this.timing.bake_ms = t_bake.elapsed().as_secs_f64() * 1000.0;
        Ok(this)
    }

    fn make_bake_bg(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        ubuf: &wgpu::Buffer,
        samp: &wgpu::Sampler,
        cover: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bake-bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(samp) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(cover) },
            ],
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn make_disc_bgs(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        ubuf: &wgpu::Buffer,
        samp: &wgpu::Sampler,
        albedo: &wgpu::TextureView,
        groove: &wgpu::TextureView,
        cover: &wgpu::TextureView,
        cover_samp: &wgpu::Sampler,
        fluid: &FluidPass,
        prev_albedo: &wgpu::TextureView,
    ) -> [wgpu::BindGroup; 2] {
        let mk = |fv: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("disc-bg"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(samp) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(albedo) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(groove) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(cover) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(cover_samp) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(fv) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(prev_albedo) },
                ],
            })
        };
        if let Some((v0, v1)) = fluid.view_pair() {
            [mk(v0), mk(v1)]
        } else {
            let d = fluid.dummy_view();
            [mk(d), mk(d)]
        }
    }

    fn rebuild_disc_bgs(&mut self) {
        self.disc_bgs = Self::make_disc_bgs(
            &self.device,
            &self.disc_bgl,
            &self.uniform_buf,
            &self.sampler,
            &self.baked_albedo_view,
            &self.baked_groove_view,
            &self.cover_view,
            &self.cover_sampler,
            &self.fluid_pass,
            self.crossfade.prev_view(&self.baked_albedo_view),
        );
    }

    pub fn set_finish(&mut self, finish: FinishKind) {
        if self.active_finish == finish {
            return;
        }
        self.active_finish = finish;
        self.uniforms.finish_id = finish.finish_id();
        let idx = finish.finish_id() as usize;
        if self.disc_pipelines[idx].is_none() {
            self.disc_pipelines[idx] =
                Some(compile_disc_pipeline(&self.device, &self.disc_pl_layout, self.target_format, finish));
        }
        if finish == FinishKind::Liquid && self.fluid_pass.ensure_initialized(&self.device, &self.queue, &self.sampler) {
            self.rebuild_disc_bgs();
        }
        let target = self.crossfade.snap();
        self.apply_palette_uniforms(target, 1.0);
        self.bake_static();
    }

    pub fn set_plinth(&mut self, plinth: PlinthKind) {
        if self.active_plinth == plinth {
            return;
        }
        self.active_plinth = plinth;
        self.uniforms.plinth_id = plinth.plinth_id();
        self.uniforms.has_plinth = if plinth.has_plinth() { 1.0 } else { 0.0 };
        self.uniforms.plinth_scale = plinth.scene_scale();
        if plinth.has_plinth() && self.plinth_pipeline.is_none() {
            self.plinth_pipeline = Some(create_plinth_pipeline(&self.device, &self.u_pl_layout, self.target_format));
        }
        self.update_obb(self.uniforms.arm_angle, self.uniforms.lift_height);
    }

    fn apply_palette_uniforms(&mut self, p: VinylPalette, crossfade_t: f32) {
        self.uniforms.base_tint = [p.base_tint[0], p.base_tint[1], p.base_tint[2], crossfade_t];
        self.uniforms.swirl_accent = p.swirl_vec4();
        self.uniforms.rim_highlight = p.rim_vec4();
    }

    pub fn set_cover_and_palette(&mut self, size: u32, rgba: &[u8], palette: VinylPalette) {
        let allocated_now = self.crossfade.begin_transition(
            &self.device, &self.queue, &self.baked_albedo_tex, palette,
        );
        let sz = size.max(1);
        let mut need_bg = allocated_now;
        if sz == self.cover_size {
            upload_cover_mips(&self.queue, &self.cover_tex, sz, rgba);
        } else {
            let (tex, view) = create_cover_texture_and_upload(&self.device, &self.queue, sz, rgba);
            self.bake_bg = Self::make_bake_bg(&self.device, &self.bake_bgl, &self.uniform_buf, &self.sampler, &view);
            self.cover_tex = tex;
            self.cover_view = view;
            self.cover_size = sz;
            need_bg = true;
        }
        if need_bg {
            self.rebuild_disc_bgs();
        }
        self.apply_palette_uniforms(palette, 1.0);
        self.bake_static();
        let start_pal = self.crossfade.current_palette();
        self.apply_palette_uniforms(start_pal, self.crossfade.current_t());
    }

    pub fn step_crossfade(&mut self, dt: f32) {
        if self.crossfade.is_active() {
            let (t, pal) = self.crossfade.step(dt);
            self.apply_palette_uniforms(pal, t);
        }
    }

    pub fn is_crossfading(&self) -> bool { self.crossfade.is_active() }
    #[cfg(test)]
    pub fn crossfade_allocated(&self) -> bool { self.crossfade.is_allocated() }

    pub fn bake_static(&mut self) {
        self.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake-mrt"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.baked_albedo_mips[0],
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                        depth_slice: None,
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &self.baked_groove_view,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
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
        // Alpha-weighted linear-light 4-tap mipmap chain (512 -> 256 -> 128)
        for lv in 0..2 {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bake-blit-mip"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.baked_albedo_mips[lv + 1],
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&self.blit_mip_pipeline);
            rp.set_bind_group(0, &self.blit_mip_bgs[lv], &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
    }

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
        let verts = compute_tonearm_obb(arm_angle, lift_height, self.active_plinth.has_plinth());
        self.queue.write_buffer(&self.arm_vbuf, 0, bytemuck::cast_slice(&verts));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_to_view(
        &mut self,
        view: &wgpu::TextureView,
        theta: f32,
        visual_omega: f32,
        arm_angle: f32,
        lift_height: f32,
        time: f32,
        tilt_x: f32,
        tilt_y: f32,
        fluid_energy: f32,
        step_fluid: bool,
        is_playing: bool,
    ) {
        self.uniforms.theta = theta;
        self.uniforms.visual_omega = visual_omega;
        self.uniforms.arm_angle = arm_angle;
        self.uniforms.lift_height = lift_height;
        self.uniforms.time = time;
        self.uniforms.tilt_x = tilt_x;
        self.uniforms.tilt_y = tilt_y;
        self.uniforms.is_playing = if is_playing { 1.0 } else { 0.0 };
        self.uniforms.base_tint[3] = self.crossfade.current_t();
        self.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));
        self.update_obb(arm_angle, lift_height);

        let mut enc = self.device.create_command_encoder(&Default::default());
        if self.active_finish == FinishKind::Liquid && step_fluid && self.fluid_pass.is_allocated() {
            self.fluid_pass.step(&mut enc, &self.queue, tilt_x, tilt_y, time, visual_omega, fluid_energy);
        }
        let disc_pl = self.disc_pipelines[self.active_finish.finish_id() as usize]
            .as_ref()
            .expect("active finish compiled");
        let disc_bg = &self.disc_bgs[self.fluid_pass.current_idx()];

        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vinyl-widget-frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            if let Some(ref ppl) = self.plinth_pipeline.as_ref().filter(|_| self.active_plinth.has_plinth()) {
                rp.set_pipeline(ppl);
                rp.set_bind_group(0, &self.u_bg, &[]);
                rp.set_vertex_buffer(0, self.plinth_vbuf.slice(..));
                rp.draw(0..6, 0..1);
            } else {
                rp.set_pipeline(&self.shadow_pipeline);
                rp.set_bind_group(0, &self.u_bg, &[]);
                rp.set_vertex_buffer(0, self.shadow_vbuf.slice(..));
                rp.set_index_buffer(self.shadow_ibuf.slice(..), wgpu::IndexFormat::Uint16);
                rp.draw_indexed(0..self.shadow_index_count, 0, 0..1);
            }
            rp.set_pipeline(disc_pl);
            rp.set_bind_group(0, disc_bg, &[]);
            rp.set_vertex_buffer(0, self.disc_vbuf.slice(..));
            rp.set_index_buffer(self.disc_ibuf.slice(..), wgpu::IndexFormat::Uint16);
            rp.draw_indexed(0..self.disc_index_count, 0, 0..1);

            rp.set_pipeline(&self.tonearm_pipeline);
            rp.set_bind_group(0, &self.u_bg, &[]);
            rp.set_vertex_buffer(0, self.arm_vbuf.slice(..));
            rp.draw(0..4, 0..1);
        }
        self.queue.submit(Some(enc.finish()));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        theta: f32,
        visual_omega: f32,
        arm_angle: f32,
        lift_height: f32,
        time: f32,
        tilt_x: f32,
        tilt_y: f32,
        fluid_energy: f32,
        step_fluid: bool,
        is_playing: bool,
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
            Err(wgpu::SurfaceError::OutOfMemory) => {
                crate::bench_runner::emit("RENDER_ERR surface=OutOfMemory");
                return false;
            }
            Err(_) => return false,
        };
        let view = frame.texture.create_view(&Default::default());
        self.render_to_view(
            &view, theta, visual_omega, arm_angle, lift_height, time, tilt_x, tilt_y, fluid_energy,
            step_fluid, is_playing,
        );
        frame.present();
        true
    }

    pub fn render_audit_png(
        &mut self,
        finish: FinishKind,
        plinth: PlinthKind,
        theta: f32,
        arm_angle: f32,
        lift_height: f32,
        out_path: &Path,
    ) -> (bool, bool, bool, u8) {
        audit::render_audit_png(self, finish, plinth, theta, arm_angle, lift_height, out_path)
    }

    pub fn default_palette_for_cover(rgba: &[u8], size: u32) -> VinylPalette {
        extract_vinyl_palette(rgba, size, size)
    }

    pub fn fluid_allocated(&self) -> bool {
        self.fluid_pass.is_allocated()
    }
    pub fn fluid_steps(&self) -> u64 { self.fluid_pass.steps }
}
