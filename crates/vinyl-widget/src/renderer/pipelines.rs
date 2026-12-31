//! Bind group layout and render pipeline constructors kept separate from frame orchestration.

use std::sync::Arc;
use std::time::Instant;

use winit::window::Window;

use crate::config::FinishKind;
use crate::shaders::{
    bake_wgsl, blit_mip_wgsl, disc_wgsl, plinth_wgsl, shadow_wgsl, sleeve_wgsl, tonearm_wgsl,
};

pub(crate) struct WindowedSurfaceInit {
    pub surface: wgpu::Surface<'static>,
    pub adapter: wgpu::Adapter,
    pub format: wgpu::TextureFormat,
    pub alpha_mode: wgpu::CompositeAlphaMode,
    pub adapter_ms: f64,
}

/// Initializes a DX12 DirectComposition surface and validates `PreMultiplied` alpha + non-sRGB
/// format without panicking (returns clear errors for RDP / software-only / unsupported GPUs).
pub(crate) fn init_windowed_surface(window: Arc<Window>) -> Result<WindowedSurfaceInit, String> {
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
    let surface = instance
        .create_surface(window)
        .map_err(|e| format!("Failed to create DX12 DirectComposition surface: {e}"))?;
    let t_adp = Instant::now();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: Some(&surface),
        force_fallback_adapter: false,
    }))
    .map_err(|e| format!("No compatible DirectX 12 graphics adapter found: {e}"))?;
    let adapter_ms = t_adp.elapsed().as_secs_f64() * 1000.0;

    let caps = surface.get_capabilities(&adapter);
    let alpha_mode = if caps
        .alpha_modes
        .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
    {
        wgpu::CompositeAlphaMode::PreMultiplied
    } else {
        return Err(format!(
            "DirectComposition PreMultiplied alpha is not supported (available: {:?})",
            caps.alpha_modes
        ));
    };
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
        .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
        .ok_or_else(|| format!("No non-sRGB DX12 surface format available ({:?})", caps.formats))?;
    if format.is_srgb() {
        return Err(format!("Surface format must be non-sRGB, got {format:?}"));
    }
    Ok(WindowedSurfaceInit {
        surface,
        adapter,
        format,
        alpha_mode,
        adapter_ms,
    })
}

fn pos2_layout() -> [wgpu::VertexBufferLayout<'static>; 1] {
    [wgpu::VertexBufferLayout {
        array_stride: 8,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    }]
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn samp_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn ubuf_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

pub(crate) fn create_bake_pipeline(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bake-bgl"),
        entries: &[ubuf_entry(0, wgpu::ShaderStages::FRAGMENT), samp_entry(1), tex_entry(2)],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("bake-pl-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("bake-wgsl"),
        source: wgpu::ShaderSource::Wgsl(bake_wgsl().into()),
    });
    let target = wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba8Unorm,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    };
    let pl = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("bake-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &sm,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &sm,
            entry_point: Some("fs_main"),
            targets: &[Some(target.clone()), Some(target)],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    });
    (bgl, pl)
}

pub(crate) fn create_blit_mip_pipeline(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("blit-mip-bgl"),
        entries: &[tex_entry(0)],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("blit-mip-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("blit-mip-wgsl"),
        source: wgpu::ShaderSource::Wgsl(blit_mip_wgsl().into()),
    });
    let pl = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("blit-mip-pl"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &sm,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &sm,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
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
    (bgl, pl)
}

pub(crate) fn create_uniform_only_layout(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("u-bgl"),
        entries: &[ubuf_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("u-pl-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    (bgl, pl)
}

pub(crate) fn create_pos2_overlay_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    label: &str,
    wgsl: String,
    strip: bool,
) -> wgpu::RenderPipeline {
    let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &sm,
            entry_point: Some("vs_main"),
            buffers: &pos2_layout(),
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &sm,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: if strip {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

pub(crate) fn create_shadow_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_pos2_overlay_pipeline(device, layout, format, "shadow-pl", shadow_wgsl(), false)
}

pub(crate) fn create_plinth_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_pos2_overlay_pipeline(device, layout, format, "plinth-pl", plinth_wgsl(), false)
}

pub(crate) fn create_tonearm_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    create_pos2_overlay_pipeline(device, layout, format, "tonearm-pl", tonearm_wgsl(), true)
}

pub(crate) fn create_sleeve_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sleeve-bgl"),
        entries: &[
            ubuf_entry(0, wgpu::ShaderStages::FRAGMENT),
            samp_entry(1),
            tex_entry(2),
            tex_entry(3),
            tex_entry(4),
        ],
    });
    let pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sleeve-pl-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    let pl = create_pos2_overlay_pipeline(device, &pl_layout, format, "sleeve-pl", sleeve_wgsl(), false);
    (bgl, pl)
}

pub(crate) fn create_disc_bgl(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("disc-bgl"),
        entries: &[
            ubuf_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
            samp_entry(1),
            tex_entry(2),
            tex_entry(3),
            tex_entry(4),
            samp_entry(5),
            tex_entry(6),
            tex_entry(7),
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("disc-pl-layout"),
        bind_group_layouts: &[&bgl],
        push_constant_ranges: &[],
    });
    (bgl, pl)
}

pub(crate) fn compile_disc_pipeline(
    device: &wgpu::Device,
    pl_layout: &wgpu::PipelineLayout,
    target_format: wgpu::TextureFormat,
    finish: FinishKind,
) -> wgpu::RenderPipeline {
    let label = format!("disc-{}", finish.label());
    let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(&label),
        source: wgpu::ShaderSource::Wgsl(disc_wgsl(finish).into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(&label),
        layout: Some(pl_layout),
        vertex: wgpu::VertexState {
            module: &sm,
            entry_point: Some("vs_main"),
            buffers: &pos2_layout(),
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
