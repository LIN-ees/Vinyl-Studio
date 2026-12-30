//! Option A lazy-allocated full-disc + cover + palette 350ms crossfade helper.
//! - `+0.00 MB` VRAM on boot / steady state (allocates `512x512` 3-mip `prev_albedo` only on
//!   the first track cover change, ~`1.31 MiB`, reused for all subsequent switches).
//! - Copies all 3 mip levels in a single GPU `copy_texture_to_texture` encoder pass (`< 0.05 ms`).
//! - Zero re-bakes during the 350ms fade; `disc.wgsl` short-circuits when `crossfade_t >= 1.0`.

use crate::palette::{smoothstep01, VinylPalette};

pub const CROSSFADE_DURATION_SEC: f32 = 0.350;

pub(crate) struct CoverCrossfade {
    bake_size: u32,
    prev_tex: Option<wgpu::Texture>,
    prev_view: Option<wgpu::TextureView>,
    from_palette: VinylPalette,
    to_palette: VinylPalette,
    elapsed_sec: f32,
    active: bool,
}

impl CoverCrossfade {
    pub(crate) fn new(bake_size: u32, initial_palette: VinylPalette) -> Self {
        Self {
            bake_size,
            prev_tex: None,
            prev_view: None,
            from_palette: initial_palette,
            to_palette: initial_palette,
            elapsed_sec: CROSSFADE_DURATION_SEC,
            active: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_allocated(&self) -> bool {
        self.prev_tex.is_some()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn current_t(&self) -> f32 {
        if !self.active {
            return 1.0;
        }
        smoothstep01(self.elapsed_sec / CROSSFADE_DURATION_SEC)
    }

    pub(crate) fn current_palette(&self) -> VinylPalette {
        if !self.active {
            return self.to_palette;
        }
        VinylPalette::lerp_oklab(self.from_palette, self.to_palette, self.current_t())
    }

    /// Before the first cover change, returns the read-only `baked_albedo_view` as a valid
    /// placeholder binding (zero extra VRAM allocation).
    pub(crate) fn prev_view<'a>(&'a self, fallback: &'a wgpu::TextureView) -> &'a wgpu::TextureView {
        self.prev_view.as_ref().unwrap_or(fallback)
    }

    /// Lazily allocates `prev_albedo` if needed, copies ALL 3 mip levels from `src_albedo`,
    /// and starts a 350ms OKLab palette + linear-light disc/cover dissolve.
    /// Returns `true` if `prev_albedo` was just allocated (caller must rebuild disc BindGroups).
    pub(crate) fn begin_transition(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src_albedo: &wgpu::Texture,
        new_palette: VinylPalette,
    ) -> bool {
        let mut allocated_now = false;
        if self.prev_tex.is_none() {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("prev-baked-albedo"),
                size: wgpu::Extent3d {
                    width: self.bake_size,
                    height: self.bake_size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 3,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            self.prev_tex = Some(tex);
            self.prev_view = Some(view);
            allocated_now = true;
        }

        if let Some(ref dst) = self.prev_tex {
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("crossfade-copy-mips"),
            });
            for lv in 0..3u32 {
                let sz = (self.bake_size >> lv).max(1);
                enc.copy_texture_to_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: src_albedo,
                        mip_level: lv,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: dst,
                        mip_level: lv,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: sz,
                        height: sz,
                        depth_or_array_layers: 1,
                    },
                );
            }
            queue.submit(Some(enc.finish()));
        }

        self.from_palette = self.current_palette();
        self.to_palette = new_palette;
        self.elapsed_sec = 0.0;
        self.active = true;
        allocated_now
    }

    pub(crate) fn step(&mut self, dt: f32) -> (f32, VinylPalette) {
        if !self.active {
            return (1.0, self.to_palette);
        }
        self.elapsed_sec += dt.max(0.0);
        if self.elapsed_sec >= CROSSFADE_DURATION_SEC {
            self.elapsed_sec = CROSSFADE_DURATION_SEC;
            self.active = false;
            self.from_palette = self.to_palette;
            return (1.0, self.to_palette);
        }
        (self.current_t(), self.current_palette())
    }

    pub(crate) fn snap(&mut self) -> VinylPalette {
        self.active = false;
        self.elapsed_sec = CROSSFADE_DURATION_SEC;
        self.from_palette = self.to_palette;
        self.to_palette
    }
}
