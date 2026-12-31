//! Cover texture replacement, sleeve crossfade, and palette transition helpers extracted from `renderer/mod.rs`.

use crate::palette::VinylPalette;

use super::cover::{create_cover_texture_and_upload, upload_cover_mips};
use super::resources::{make_bake_bg, make_disc_bgs, make_sleeve_bg};
use super::VinylRenderer;

impl VinylRenderer {
    /// Installs the immutable default `PRISM / VS-005` sleeve artwork fallback texture.
    pub fn set_default_sleeve_art(&mut self, size: u32, rgba: &[u8]) {
        let (tex, view) = create_cover_texture_and_upload(&self.device, &self.queue, size, rgba);
        self.default_sleeve_tex = Some(tex);
        self.default_sleeve_view = Some(view);
        self.rebuild_sleeve_bg();
    }

    pub(super) fn rebuild_sleeve_bg(&mut self) {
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
            &self.device,
            bgl,
            &self.uniform_buf,
            &self.sampler,
            cur_v,
            prev_v,
            &self.baked_albedo_view,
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
        let (tex, view) =
            create_cover_texture_and_upload(&self.device, &self.queue, size.max(1), rgba);
        self.sleeve_cf_tex = Some(tex);
        self.sleeve_cf_view = Some(view);
        self.sleeve_cf_active = true;
        self.sleeve_cf_t = 0.0;
        self.rebuild_sleeve_bg();
    }

    pub(super) fn rebuild_disc_bgs(&mut self) {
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

    pub(super) fn apply_palette_uniforms(&mut self, p: VinylPalette, crossfade_t: f32) {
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
            if let (Some(pt), Some(pv)) =
                (self.prev_cover_tex.as_mut(), self.prev_cover_view.as_mut())
            {
                std::mem::swap(&mut self.cover_tex, pt);
                std::mem::swap(&mut self.cover_view, pv);
                std::mem::swap(&mut self.cover_size, &mut self.prev_cover_size);
            }
        } else {
            let (new_tex, new_view) =
                create_cover_texture_and_upload(&self.device, &self.queue, sz, rgba);
            self.prev_cover_tex = Some(std::mem::replace(&mut self.cover_tex, new_tex));
            self.prev_cover_view = Some(std::mem::replace(&mut self.cover_view, new_view));
            self.prev_cover_size = std::mem::replace(&mut self.cover_size, sz);
        }
        self.bake_bg = make_bake_bg(
            &self.device,
            &self.bake_bgl,
            &self.uniform_buf,
            &self.sampler,
            &self.cover_view,
        );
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
            &self.device,
            &self.queue,
            &self.baked_albedo_tex,
            palette,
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
    pub fn crossfade_allocated(&self) -> bool {
        self.crossfade.is_allocated()
    }
}
