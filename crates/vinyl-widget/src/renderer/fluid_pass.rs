//! Lazy 160x160 `R16Float` Ping-Pong fluid simulation pass (100 KiB total VRAM).
//! Zero fluid VRAM allocated until `FinishKind::Liquid` is actually activated!

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::shaders::fluid_wgsl;

pub const FLUID_SIZE: u32 = 160;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct FluidUniforms {
    tilt_x: f32,
    tilt_y: f32,
    time: f32,
    omega: f32,
    energy: f32,
    init_flag: i32,
    _pad0: i32,
    _pad1: i32,
}

struct FluidTargets {
    views: [wgpu::TextureView; 2],
    bgs: [wgpu::BindGroup; 2],
    ubuf: wgpu::Buffer,
    pipeline: wgpu::RenderPipeline,
    cur: usize,
    initialized: bool,
}

pub(crate) struct FluidPass {
    dummy_view: wgpu::TextureView,
    targets: Option<FluidTargets>,
    pub generation: u64,
    pub steps: u64,
}

impl FluidPass {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let dummy_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fluid-dummy-r16f"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &dummy_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0u8, 0u8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        Self {
            dummy_view: dummy_tex.create_view(&Default::default()),
            targets: None,
            generation: 0,
            steps: 0,
        }
    }

    pub fn is_allocated(&self) -> bool {
        self.targets.is_some()
    }

    pub fn current_idx(&self) -> usize {
        self.targets.as_ref().map(|t| t.cur).unwrap_or(0)
    }

    pub fn view_pair(&self) -> Option<(&wgpu::TextureView, &wgpu::TextureView)> {
        self.targets.as_ref().map(|t| (&t.views[0], &t.views[1]))
    }

    pub fn dummy_view(&self) -> &wgpu::TextureView {
        &self.dummy_view
    }

    /// Lazily allocates 160x160 R16Float Ping-Pong targets and runs initial marble seed pass.
    pub fn ensure_initialized(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        sampler: &wgpu::Sampler,
    ) -> bool {
        if self.targets.is_some() {
            return false;
        }
        let mk_tex = |label: &str| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: FLUID_SIZE,
                    height: FLUID_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let t0 = mk_tex("fluid-r16f-a");
        let t1 = mk_tex("fluid-r16f-b");
        let v0 = t0.create_view(&Default::default());
        let v1 = t1.create_view(&Default::default());

        let u_init = FluidUniforms {
            tilt_x: 0.0,
            tilt_y: 0.0,
            time: 0.0,
            omega: 0.0,
            energy: 1.0,
            init_flag: 1,
            _pad0: 0,
            _pad1: 0,
        };
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fluid-ubuf"),
            contents: bytemuck::bytes_of(&u_init),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluid-bgl"),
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
        let bg_from_0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluid-bg-from-0"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&v0) },
            ],
        });
        let bg_from_1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluid-bg-from-1"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&v1) },
            ],
        });
        let pl_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluid-pl-layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluid-wgsl"),
            source: wgpu::ShaderSource::Wgsl(fluid_wgsl().into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fluid-pipeline"),
            layout: Some(&pl_layout),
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
                    format: wgpu::TextureFormat::R16Float,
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

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fluid-init-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &v0,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            rp.set_pipeline(&pipeline);
            rp.set_bind_group(0, &bg_from_1, &[]);
            rp.draw(0..3, 0..1);
        }
        queue.submit(Some(enc.finish()));

        self.targets = Some(FluidTargets {
            views: [v0, v1],
            bgs: [bg_from_0, bg_from_1],
            ubuf,
            pipeline,
            cur: 0,
            initialized: true,
        });
        self.generation += 1;
        true
    }

    pub fn step(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        tilt_x: f32,
        tilt_y: f32,
        time: f32,
        omega: f32,
        energy: f32,
    ) {
        let Some(ref mut t) = self.targets else { return };
        if !t.initialized {
            return;
        }
        let next = 1 - t.cur;
        let fu = FluidUniforms {
            tilt_x,
            tilt_y,
            time,
            omega,
            energy,
            init_flag: 0,
            _pad0: 0,
            _pad1: 0,
        };
        queue.write_buffer(&t.ubuf, 0, bytemuck::bytes_of(&fu));
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fluid-step-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.views[next],
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        rp.set_pipeline(&t.pipeline);
        rp.set_bind_group(0, &t.bgs[t.cur], &[]);
        rp.draw(0..3, 0..1);
        t.cur = next;
        self.steps += 1;
    }
}
