//! Lean DX12 DirectComposition renderer orchestrator (Stage 2B: 4 finishes, 3 plinths,
//! lazy 160x160 R16Float fluid pass, 3-level alpha-weighted linear-light albedo mipmaps,
//! OKLab palette-driven shading, non-sRGB swapchain + PreMultiplied alpha).

mod audit;
pub mod cover;
mod crossfade;
mod fluid_pass;
mod geometry;
mod pipelines;
mod resources;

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
use pipelines::{
    compile_disc_pipeline, create_bake_pipeline, create_blit_mip_pipeline, create_disc_bgl,
    create_plinth_pipeline, create_shadow_pipeline, create_sleeve_pipeline,
    create_tonearm_pipeline, create_uniform_only_layout, init_windowed_surface,
};
use resources::{
    create_baked_targets, create_geometry_buffers, create_samplers, encode_and_submit_bake,
    make_bake_bg, make_blit_mip_bgs, make_disc_bgs, make_sleeve_bg,
};

#[cfg(test)]
pub use cover::generate_rgba_mip_chain;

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
    prev_cover_size: u32,
    prev_cover_tex: Option<wgpu::Texture>,
    prev_cover_view: Option<wgpu::TextureView>,
    default_sleeve_tex: Option<wgpu::Texture>,
    default_sleeve_view: Option<wgpu::TextureView>,
    using_external_cover: bool,
    prev_sleeve_was_default: bool,
    sleeve_cf_tex: Option<wgpu::Texture>,
    sleeve_cf_view: Option<wgpu::TextureView>,
    sleeve_cf_active: bool,
    sleeve_cf_t: f32,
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
    sleeve_bgl: Option<wgpu::BindGroupLayout>,
    sleeve_pipeline: Option<wgpu::RenderPipeline>,
    sleeve_bg: Option<wgpu::BindGroup>,
    pub(crate) sleeve_state: (f32, f32, f32, f32, bool, bool), // (sleeve_cx, disc_cx, disc_scale_ndc, disc_elev, disc_on_top, is_light)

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
            label: Some("vinyl-widget-dev"), memory_hints: wgpu::MemoryHints::MemoryUsage, ..Default::default()
        })).map_err(|e| format!("Failed to initialize DirectX 12 device ({adapter_name}): {e}"))?;
        let device_ms = t_dev.elapsed().as_secs_f64() * 1000.0;

        let config = if let (Some(ref s), Some((w, h, alpha_mode))) = (&surface, surf_cfg) {
            let c = wgpu::SurfaceConfiguration { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, format: target_format, width: w, height: h, present_mode: wgpu::PresentMode::Fifo, desired_maximum_frame_latency: 1, alpha_mode, view_formats: vec![] };
            s.configure(&device, &c);
            Some(c)
        } else { None };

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

        let (sampler, cover_sampler) = create_samplers(&device);
        let (cover_tex, cover_view) =
            create_cover_texture_and_upload(&device, &queue, initial_cover_size, initial_cover_rgba);
        let (albedo_tex, baked_albedo_view, baked_albedo_mips, baked_groove_view) =
            create_baked_targets(&device, BAKE_SIZE);
        let geo = create_geometry_buffers(
            &device,
            uniforms.arm_angle,
            uniforms.lift_height,
            initial_plinth.has_plinth(),
        );

        let mut fluid_pass = FluidPass::new(&device, &queue);
        let crossfade = CoverCrossfade::new(BAKE_SIZE, initial_palette);
        let t_pipe = Instant::now();
        let (bake_bgl, bake_pipeline) = create_bake_pipeline(&device);
        let bake_bg = make_bake_bg(&device, &bake_bgl, &uniform_buf, &sampler, &cover_view);

        let (blit_bgl, blit_mip_pipeline) = create_blit_mip_pipeline(&device);
        let blit_mip_bgs = make_blit_mip_bgs(&device, &blit_bgl, &baked_albedo_mips);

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
        let disc_bgs = make_disc_bgs(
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
            prev_cover_size: 0,
            prev_cover_tex: None,
            prev_cover_view: None,
            default_sleeve_tex: None,
            default_sleeve_view: None,
            using_external_cover: false,
            prev_sleeve_was_default: true,
            sleeve_cf_tex: None,
            sleeve_cf_view: None,
            sleeve_cf_active: false,
            sleeve_cf_t: 1.0,
            baked_albedo_tex: albedo_tex,
            baked_albedo_view,
            baked_albedo_mips,
            baked_groove_view,
            crossfade,
            disc_vbuf: geo.disc_vbuf,
            disc_ibuf: geo.disc_ibuf,
            disc_index_count: geo.disc_index_count,
            shadow_vbuf: geo.shadow_vbuf,
            shadow_ibuf: geo.shadow_ibuf,
            shadow_index_count: geo.shadow_index_count,
            plinth_vbuf: geo.plinth_vbuf,
            arm_vbuf: geo.arm_vbuf,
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
            sleeve_bgl: None,
            sleeve_pipeline: None,
            sleeve_bg: None,
            sleeve_state: (crate::sleeve::SLEEVE_CX_RIGHT, crate::sleeve::SLEEVE_CX_RIGHT, crate::sleeve::DISC_SCALE_BASE, 0.0, false, false),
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
        if initial_plinth.is_sleeve() {
            this.ensure_sleeve_pipeline();
        }
        this.bake_static();
        this.timing.bake_ms = t_bake.elapsed().as_secs_f64() * 1000.0;
        Ok(this)
    }

    /// Installs the immutable default `PRISM / VS-005` sleeve artwork fallback texture.
    pub fn set_default_sleeve_art(&mut self, size: u32, rgba: &[u8]) {
        let (tex, view) = create_cover_texture_and_upload(&self.device, &self.queue, size, rgba);
        self.default_sleeve_tex = Some(tex);
        self.default_sleeve_view = Some(view);
        self.rebuild_sleeve_bg();
    }

    fn ensure_sleeve_pipeline(&mut self) {
        if self.sleeve_pipeline.is_none() {
            let (bgl, pl) = create_sleeve_pipeline(&self.device, self.target_format);
            self.sleeve_bgl = Some(bgl);
            self.sleeve_pipeline = Some(pl);
            self.rebuild_sleeve_bg();
        }
    }

    fn rebuild_sleeve_bg(&mut self) {
        let Some(ref bgl) = self.sleeve_bgl else { return };
        let def_v = self.default_sleeve_view.as_ref().unwrap_or(&self.cover_view);
        let cur_v = match (self.sleeve_cf_active, &self.sleeve_cf_view, self.using_external_cover) {
            (true, Some(ov), _) => ov,
            (_, _, false) => def_v,
            _ => &self.cover_view,
        };
        let prev_v = if self.sleeve_cf_active && self.sleeve_cf_view.is_some() {
            if self.using_external_cover { &self.cover_view } else { def_v }
        } else if self.prev_sleeve_was_default {
            def_v
        } else {
            self.prev_cover_view.as_ref().unwrap_or(cur_v)
        };
        self.sleeve_bg = Some(make_sleeve_bg(
            &self.device, bgl, &self.uniform_buf, &self.sampler, cur_v, prev_v, &self.baked_albedo_view,
        ));
    }

    pub fn set_sleeve_state(&mut self, state: (f32, f32, f32, f32, bool, bool)) {
        self.sleeve_state = state;
    }

    pub fn start_sleeve_only_crossfade(&mut self, size: u32, rgba: &[u8], is_default: bool) {
        if is_default {
            self.sleeve_cf_tex = None;
            self.sleeve_cf_view = None;
            self.prev_sleeve_was_default = !self.using_external_cover;
            self.using_external_cover = false;
            self.sleeve_cf_active = false;
            return self.rebuild_sleeve_bg();
        }
        let (tex, view) = create_cover_texture_and_upload(&self.device, &self.queue, size.max(1), rgba);
        self.sleeve_cf_tex = Some(tex);
        self.sleeve_cf_view = Some(view);
        self.sleeve_cf_active = true;
        self.sleeve_cf_t = 0.0;
        self.rebuild_sleeve_bg();
    }

    fn rebuild_disc_bgs(&mut self) {
        self.disc_bgs = make_disc_bgs(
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
        if plinth.is_sleeve() {
            self.ensure_sleeve_pipeline();
        }
        self.update_obb(self.uniforms.arm_angle, self.uniforms.lift_height);
    }

    fn apply_palette_uniforms(&mut self, p: VinylPalette, crossfade_t: f32) {
        self.uniforms.base_tint = [p.base_tint[0], p.base_tint[1], p.base_tint[2], crossfade_t];
        self.uniforms.swirl_accent = p.swirl_vec4();
        self.uniforms.rim_highlight = p.rim_vec4();
    }

    pub fn set_cover_and_palette(&mut self, size: u32, rgba: &[u8], palette: VinylPalette) {
        self.set_cover_and_palette_ex(size, rgba, palette, true);
    }

    fn replace_cover_textures(&mut self, size: u32, rgba: &[u8]) {
        let sz = size.max(1);
        if self.prev_cover_size == sz && self.prev_cover_tex.is_some() {
            if let Some(ref prev_t) = self.prev_cover_tex {
                upload_cover_mips(&self.queue, prev_t, sz, rgba);
            }
            if let (Some(pt), Some(pv)) = (self.prev_cover_tex.as_mut(), self.prev_cover_view.as_mut()) {
                std::mem::swap(&mut self.cover_tex, pt);
                std::mem::swap(&mut self.cover_view, pv);
                std::mem::swap(&mut self.cover_size, &mut self.prev_cover_size);
            }
        } else {
            let (new_tex, new_view) = create_cover_texture_and_upload(&self.device, &self.queue, sz, rgba);
            self.prev_cover_tex = Some(std::mem::replace(&mut self.cover_tex, new_tex));
            self.prev_cover_view = Some(std::mem::replace(&mut self.cover_view, new_view));
            self.prev_cover_size = std::mem::replace(&mut self.cover_size, sz);
        }
        self.bake_bg = make_bake_bg(&self.device, &self.bake_bgl, &self.uniform_buf, &self.sampler, &self.cover_view);
    }

    pub fn set_cover_and_palette_ex(
        &mut self,
        size: u32,
        rgba: &[u8],
        palette: VinylPalette,
        is_external: bool,
    ) {
        self.sleeve_cf_tex = None;
        self.sleeve_cf_view = None;
        self.sleeve_cf_active = false;
        self.sleeve_cf_t = 1.0;
        self.prev_sleeve_was_default = !self.using_external_cover;
        self.using_external_cover = is_external;

        let _ = self.crossfade.begin_transition(
            &self.device, &self.queue, &self.baked_albedo_tex, palette,
        );
        self.replace_cover_textures(size, rgba);
        self.rebuild_disc_bgs();
        self.rebuild_sleeve_bg();
        self.apply_palette_uniforms(palette, 1.0);
        self.bake_static();
        let start_pal = self.crossfade.current_palette();
        self.apply_palette_uniforms(start_pal, self.crossfade.current_t());
    }

    /// In-place HD cover upgrade (`v0.5.1`): preserves SMTC palette (zero HUD jump / zero re-bake).
    pub fn upgrade_cover_in_place(&mut self, size: u32, rgba: &[u8]) {
        self.sleeve_cf_tex = None;
        self.sleeve_cf_view = None;
        self.prev_sleeve_was_default = false;
        self.using_external_cover = true;
        self.sleeve_cf_active = true;
        self.sleeve_cf_t = 0.0;
        self.replace_cover_textures(size, rgba);
        self.rebuild_disc_bgs();
        self.rebuild_sleeve_bg();
    }

    pub fn step_crossfade(&mut self, dt: f32) {
        if self.sleeve_cf_active {
            self.sleeve_cf_t = (self.sleeve_cf_t + dt / 0.350).clamp(0.0, 1.0);
            if self.sleeve_cf_t >= 1.0 {
                self.sleeve_cf_active = false;
            }
        }
        if self.crossfade.is_active() {
            let (t, pal) = self.crossfade.step(dt);
            self.apply_palette_uniforms(pal, t);
        }
    }

    pub fn is_crossfading(&self) -> bool {
        self.crossfade.is_active() || self.sleeve_cf_active
    }
    #[cfg(test)]
    pub fn crossfade_allocated(&self) -> bool { self.crossfade.is_allocated() }

    pub fn bake_static(&mut self) {
        encode_and_submit_bake(
            &self.device,
            &self.queue,
            &self.uniform_buf,
            &self.uniforms,
            &self.bake_pipeline,
            &self.bake_bg,
            &self.baked_albedo_mips,
            &self.baked_groove_view,
            &self.blit_mip_pipeline,
            &self.blit_mip_bgs,
        );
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
        let is_sleeve = self.active_plinth.is_sleeve();
        let saved_has_plinth = self.uniforms.has_plinth;
        let saved_plinth_scale = self.uniforms.plinth_scale;
        let mut disc_on_top = false;
        if is_sleeve {
            let (scx, dcx, dscale, delev, on_top, is_light) = self.sleeve_state;
            disc_on_top = on_top;
            self.uniforms.arm_angle = scx;
            self.uniforms.lift_height = delev;
            self.uniforms.has_plinth = (if on_top { 1.0 } else { -1.0 }) * (if is_light { 2.0 } else { 1.0 });
            self.uniforms.swirl_accent[3] = dcx;
            self.uniforms.rim_highlight[3] = 1.0 / crate::sleeve::SLEEVE_ASPECT;
            self.uniforms.plinth_scale = dscale;
        } else {
            self.uniforms.arm_angle = arm_angle;
            self.uniforms.lift_height = lift_height;
            self.uniforms.swirl_accent[3] = 1.0;
            self.uniforms.rim_highlight[3] = 1.0;
        }
        self.uniforms.time = time;
        self.uniforms.tilt_x = tilt_x;
        self.uniforms.tilt_y = tilt_y;
        self.uniforms.is_playing = if is_playing { 1.0 } else { 0.0 };
        self.uniforms.base_tint[3] = if is_sleeve && self.sleeve_cf_active {
            -(1.0 + self.sleeve_cf_t)
        } else {
            self.crossfade.current_t()
        };
        self.queue.write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&self.uniforms));
        if is_sleeve {
            // Restore clean Turntable values on CPU so `bake_static()` never sees negative `has_plinth`!
            self.uniforms.has_plinth = saved_has_plinth;
            self.uniforms.plinth_scale = saved_plinth_scale;
        } else {
            self.update_obb(arm_angle, lift_height);
        }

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
            let draw_sleeve = |rp: &mut wgpu::RenderPass| {
                if let (Some(ref spl), Some(ref sbg)) = (&self.sleeve_pipeline, &self.sleeve_bg) {
                    rp.set_pipeline(spl);
                    rp.set_bind_group(0, sbg, &[]);
                    rp.set_vertex_buffer(0, self.plinth_vbuf.slice(..));
                    rp.draw(0..6, 0..1);
                }
            };
            let draw_disc = |rp: &mut wgpu::RenderPass| {
                rp.set_pipeline(disc_pl);
                rp.set_bind_group(0, disc_bg, &[]);
                rp.set_vertex_buffer(0, self.disc_vbuf.slice(..));
                rp.set_index_buffer(self.disc_ibuf.slice(..), wgpu::IndexFormat::Uint16);
                rp.draw_indexed(0..self.disc_index_count, 0, 0..1);
            };
            if is_sleeve {
                if disc_on_top { draw_sleeve(&mut rp); draw_disc(&mut rp); }
                else { draw_disc(&mut rp); draw_sleeve(&mut rp); }
            } else {
                draw_disc(&mut rp);
                rp.set_pipeline(&self.tonearm_pipeline);
                rp.set_bind_group(0, &self.u_bg, &[]);
                rp.set_vertex_buffer(0, self.arm_vbuf.slice(..));
                rp.draw(0..4, 0..1);
            }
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
