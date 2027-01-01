//! Drag-and-drop custom artwork state, hover glow ramp, batch deduplication, and async worker
//! dispatch split from `main.rs`, `app_commands.rs`, and `media_sync.rs`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::cover_custom::{
    custom_cover_key, is_supported_image_ext, CustomCoverJob, CustomCoverResult, CustomCoverScope,
    CustomCoverWorker,
};
use crate::smtc::SmtcCommand;
use crate::{WidgetApp, WidgetEvent};

pub(crate) struct DropHoverState {
    pub hover_valid: bool,
    pub hover_t: f32,
    pub pending_batch: Option<PathBuf>,
    pub cover_generation: u64,
    pub cover_gen_atomic: Arc<AtomicU64>,
    pub custom_worker: Option<CustomCoverWorker>,
    pub active_custom_cover: Option<(u64, CustomCoverScope)>,
}

impl Default for DropHoverState {
    fn default() -> Self {
        Self {
            hover_valid: false,
            hover_t: 0.0,
            pending_batch: None,
            cover_generation: 0,
            cover_gen_atomic: Arc::new(AtomicU64::new(0)),
            custom_worker: None,
            active_custom_cover: None,
        }
    }
}

impl DropHoverState {
    pub(crate) fn bump_generation(&mut self) -> u64 {
        self.cover_generation = self.cover_generation.wrapping_add(1);
        self.cover_gen_atomic
            .store(self.cover_generation, Ordering::Release);
        self.cover_generation
    }

    pub(crate) fn is_hover_animating(&self) -> bool {
        let tgt = if self.hover_valid { 1.0f32 } else { 0.0f32 };
        (self.hover_t - tgt).abs() > 1e-4
    }

    /// Advances the 150 ms linear drag-hover glow ramp; returns `true` while still animating.
    pub(crate) fn step_hover(&mut self, dt: f32) -> bool {
        let hover_tgt = if self.hover_valid { 1.0f32 } else { 0.0f32 };
        if (self.hover_t - hover_tgt).abs() > 1e-4 {
            let delta = dt / 0.150;
            if self.hover_t < hover_tgt {
                self.hover_t = (self.hover_t + delta).min(hover_tgt);
            } else {
                self.hover_t = (self.hover_t - delta).max(hover_tgt);
            }
            (self.hover_t - hover_tgt).abs() > 1e-4
        } else {
            self.hover_t = hover_tgt;
            false
        }
    }
}

impl WidgetApp {
    pub(crate) fn set_drop_hover(&mut self, valid: bool) {
        if self.drop.hover_valid == valid {
            return;
        }
        self.drop.hover_valid = valid;
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        // Critical for paused 0-FPS wake-up so drag-hover glow lights up & clears immediately.
        if let Some(ref w) = self.window {
            w.request_redraw();
        }
    }

    pub(crate) fn handle_hovered_file(&mut self, path: PathBuf) {
        let valid = !self.cfg.click_through_locked
            && self.smtc_state.has_session
            && is_supported_image_ext(&path);
        self.set_drop_hover(valid);
    }

    pub(crate) fn handle_hovered_file_cancelled(&mut self) {
        self.set_drop_hover(false);
    }

    pub(crate) fn handle_dropped_file(&mut self, path: PathBuf) {
        self.set_drop_hover(false);
        if !self.cfg.click_through_locked
            && self.smtc_state.has_session
            && is_supported_image_ext(&path)
        {
            // Multi-file drop deduplication: keep only the last valid image in the batch.
            self.drop.pending_batch = Some(path);
        }
    }

    pub(crate) fn flush_pending_drop_batch(&mut self) {
        if let Some(drop_path) = self.drop.pending_batch.take() {
            self.dispatch_drop_cover(drop_path);
        }
    }

    pub(crate) fn dispatch_drop_cover(&mut self, path: PathBuf) {
        if !self.smtc_state.has_session {
            return;
        }
        let Some((key, scope)) = custom_cover_key(
            &self.smtc_state.artist,
            &self.smtc_state.title,
            &self.smtc_state.album,
        ) else {
            return;
        };
        let generation = self.drop.bump_generation();
        if self.drop.custom_worker.is_none() {
            let proxy = self.proxy.clone();
            let gen_ref = Arc::clone(&self.drop.cover_gen_atomic);
            self.drop.custom_worker = Some(CustomCoverWorker::spawn(gen_ref, move |res| {
                let _ = proxy.send_event(WidgetEvent::CustomCoverReady(res));
            }));
        }
        if let Some(ref w) = self.drop.custom_worker {
            w.enqueue(CustomCoverJob { generation, key, scope, path });
        }
    }

    pub(crate) fn handle_custom_cover_ready(&mut self, res: CustomCoverResult) {
        if res.generation != self.drop.cover_generation {
            return;
        }
        if let Some(ref s) = self.smtc {
            s.send(SmtcCommand::CancelHdFetch);
        }
        self.drop.active_custom_cover = Some((res.key, res.scope));
        self.pending_swap = None;
        self.smtc_palette = Some(res.palette);
        if let Some(ref mut r) = self.renderer {
            r.set_cover_and_palette_ex(res.size, &res.rgba, res.palette, true);
        }
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        self.sync_shell_state();
        if self.currently_visible {
            self.draw_now();
        }
        let hud_data = self.build_hud_data();
        let ts = self.smtc_state.timeline_updated_ms;
        if let Some(ref mut h) = self.hud {
            h.update_data_if_visible(hud_data, ts);
        }
    }
}
