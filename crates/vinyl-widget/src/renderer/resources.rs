//! Pure GPU resource builders, BindGroup constructors, and static MRT + mipmap bake encoder.
//! Extracted from `renderer/mod.rs` to keep the frame orchestrator comfortably below 600 lines.

use wgpu::util::DeviceExt;

use crate::physics::compute_tonearm_obb;
use super::fluid_pass::FluidPass;
use super::geometry::{build_disc_mesh, build_shadow_annulus};
use super::Uniforms;

pub(crate) const FULLSCREEN_QUAD: [[f32; 2]; 6] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
];

pub(crate) struct GeometryBuffers {
    pub disc_vbuf: wgpu::Buffer,
    pub disc_ibuf: wgpu::Buffer,
    pub disc_index_count: u32,
    pub shadow_vbuf: wgpu::Buffer,
    pub shadow_ibuf: wgpu::Buffer,
    pub shadow_index_count: u32,
    pub plinth_vbuf: wgpu::Buffer,
    pub arm_vbuf: wgpu::Buffer,
}

pub(crate) fn create_samplers(device: &wgpu::Device) -> (wgpu::Sampler, wgpu::Sampler) {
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
    (sampler, cover_sampler)
}

pub(crate) fn create_baked_targets(
    device: &wgpu::Device,
    bake_size: u32,
) -> (wgpu::Texture, wgpu::TextureView, [wgpu::TextureView; 3], wgpu::TextureView) {
    let albedo_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("baked-albedo"),
        size: wgpu::Extent3d { width: bake_size, height: bake_size, depth_or_array_layers: 1 },
        mip_level_count: 3,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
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
        size: wgpu::Extent3d { width: bake_size, height: bake_size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let baked_groove_view = groove_tex.create_view(&Default::default());
    (albedo_tex, baked_albedo_view, baked_albedo_mips, baked_groove_view)
}

pub(crate) fn create_geometry_buffers(
    device: &wgpu::Device,
    arm_angle: f32,
    lift_height: f32,
    has_plinth: bool,
) -> GeometryBuffers {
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
    let arm_init = compute_tonearm_obb(arm_angle, lift_height, has_plinth);
    let arm_vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("arm-vb"),
        contents: bytemuck::cast_slice(&arm_init),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
    });
    GeometryBuffers {
        disc_vbuf,
        disc_ibuf,
        disc_index_count: di.len() as u32,
        shadow_vbuf,
        shadow_ibuf,
        shadow_index_count: si.len() as u32,
        plinth_vbuf,
        arm_vbuf,
    }
}

pub(crate) fn make_bake_bg(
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

pub(crate) fn make_sleeve_bg(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    ubuf: &wgpu::Buffer,
    samp: &wgpu::Sampler,
    cover: &wgpu::TextureView,
    prev_cover: &wgpu::TextureView,
    baked_albedo: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sleeve-bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(samp) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(cover) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(prev_cover) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(baked_albedo) },
        ],
    })
}

pub(crate) fn make_blit_mip_bgs(
    device: &wgpu::Device,
    blit_bgl: &wgpu::BindGroupLayout,
    mips: &[wgpu::TextureView; 3],
) -> [wgpu::BindGroup; 2] {
    let mk = |view: &wgpu::TextureView| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blit-mip-bg"),
            layout: blit_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            }],
        })
    };
    [mk(&mips[0]), mk(&mips[1])]
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn make_disc_bgs(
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn encode_and_submit_bake(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    uniform_buf: &wgpu::Buffer,
    uniforms: &Uniforms,
    bake_pipeline: &wgpu::RenderPipeline,
    bake_bg: &wgpu::BindGroup,
    baked_albedo_mips: &[wgpu::TextureView; 3],
    baked_groove_view: &wgpu::TextureView,
    blit_mip_pipeline: &wgpu::RenderPipeline,
    blit_mip_bgs: &[wgpu::BindGroup; 2],
) {
    queue.write_buffer(uniform_buf, 0, bytemuck::bytes_of(uniforms));
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bake-mrt"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &baked_albedo_mips[0],
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                }),
                Some(wgpu::RenderPassColorAttachment {
                    view: baked_groove_view,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                }),
            ],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        rp.set_pipeline(bake_pipeline);
        rp.set_bind_group(0, bake_bg, &[]);
        rp.draw(0..3, 0..1);
    }
    // Alpha-weighted linear-light 4-tap mipmap chain (512 -> 256 -> 128)
    for lv in 0..2 {
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bake-blit-mip"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &baked_albedo_mips[lv + 1],
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        rp.set_pipeline(blit_mip_pipeline);
        rp.set_bind_group(0, &blit_mip_bgs[lv], &[]);
        rp.draw(0..3, 0..1);
    }
    queue.submit(Some(enc.finish()));
}
