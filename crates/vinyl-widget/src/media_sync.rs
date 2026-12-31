//! SMTC event synchronization, cover swap queueing, and seek handling extracted from `main.rs`.

use std::time::{Duration, Instant};

use crate::palette::VinylPalette;
use crate::smtc::{SmtcCommand, SmtcSnapshot};
use crate::WidgetApp;

impl WidgetApp {
    pub(crate) fn flush_pending_cover_swap(&mut self) {
        let Some((cov_opt, pal, is_default)) = self.pending_swap.take() else {
            return;
        };
        if is_default {
            self.smtc_palette = None;
            if let Some(ref mut r) = self.renderer {
                r.set_cover_and_palette_ex(
                    self.default_cover.0,
                    &self.default_cover.1,
                    self.default_palette,
                    false,
                );
            }
        } else if let Some((sz, rgba)) = cov_opt {
            self.smtc_palette = Some(pal);
            if let Some(ref mut r) = self.renderer {
                r.set_cover_and_palette_ex(sz, &rgba, pal, true);
            }
        }
    }

    pub(crate) fn handle_smtc_state(&mut self, mut snap: SmtcSnapshot) {
        let was_playing = self.smtc_state.is_playing;
        if let Some(until) = self.seek_lock_until {
            if Instant::now() < until && snap.timeline_updated_ms <= self.seek_lock_epoch_ms {
                snap.progress = self.smtc_state.progress;
            } else {
                self.seek_lock_until = None;
            }
        }
        self.smtc_state = snap.clone();
        if snap.has_session {
            self.motor.is_powered = snap.is_playing;
            if snap.is_playing {
                if !was_playing || !self.tonearm.is_tracking() {
                    self.tonearm.command_play(snap.progress);
                } else {
                    self.tonearm.sync_track_progress(snap.progress);
                }
            } else {
                self.tonearm.command_park();
            }
        }
        if self.cfg.plinth.is_sleeve() {
            let eff_play = self.is_effectively_playing();
            if !eff_play {
                self.flush_pending_cover_swap();
            }
            self.sleeve.set_playing(eff_play);
            if snap.has_session {
                let _ = self.sleeve.notify_track_change(&snap.title, &snap.artist, Instant::now());
            }
            self.sync_sleeve_window_rgn(false);
        }
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        self.sync_shell_state();
        self.draw_now();
        let hud_data = self.build_hud_data();
        if let Some(ref mut h) = self.hud {
            h.update_data_if_visible(hud_data, snap.timeline_updated_ms);
        }
    }

    pub(crate) fn handle_smtc_cover_rgba(
        &mut self,
        size: u32,
        rgba: Vec<u8>,
        palette: VinylPalette,
    ) {
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        if self.cfg.plinth.is_sleeve() && self.sleeve.is_swapping() {
            self.pending_swap = Some((Some((size, rgba)), palette, false));
        } else {
            self.smtc_palette = Some(palette);
            if let Some(ref mut r) = self.renderer {
                r.set_cover_and_palette(size, &rgba, palette);
            }
        }
        if self.currently_visible {
            self.draw_now();
        }
        let hud_data = self.build_hud_data();
        let ts = self.smtc_state.timeline_updated_ms;
        if let Some(ref mut h) = self.hud {
            h.update_data_if_visible(hud_data, ts);
        }
    }

    pub(crate) fn handle_smtc_cover_hd_upgrade(&mut self, size: u32, rgba: Vec<u8>) {
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        if self.cfg.plinth.is_sleeve() && self.pending_swap.is_some() {
            if let Some((ref mut cov, _, ref mut is_def)) = self.pending_swap {
                *cov = Some((size, rgba));
                *is_def = false;
            }
        } else {
            if let Some(ref mut r) = self.renderer {
                r.upgrade_cover_in_place(size, &rgba);
            }
            if self.currently_visible {
                self.draw_now();
            }
        }
    }

    pub(crate) fn handle_smtc_cover_fallback(&mut self) {
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        if self.cfg.plinth.is_sleeve() && self.sleeve.is_swapping() {
            self.pending_swap = Some((None, self.default_palette, true));
        } else {
            self.smtc_palette = None;
            if let Some(ref mut r) = self.renderer {
                r.set_cover_and_palette_ex(
                    self.default_cover.0,
                    &self.default_cover.1,
                    self.default_palette,
                    false,
                );
            }
        }
        if self.currently_visible {
            self.draw_now();
        }
        let hud_data = self.build_hud_data();
        let ts = self.smtc_state.timeline_updated_ms;
        if let Some(ref mut h) = self.hud {
            h.update_data_if_visible(hud_data, ts);
        }
    }

    pub(crate) fn handle_hud_seek(&mut self, pct: f32) {
        if self.smtc_state.has_session
            && self.smtc_state.can_seek
            && self.smtc_state.end_sec > 0.0
        {
            let epoch_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.seek_lock_until = Some(Instant::now() + Duration::from_millis(750));
            self.seek_lock_epoch_ms = epoch_ms;
            self.smtc_state.progress = pct;
            if self.smtc_state.is_playing {
                self.tonearm.sync_track_progress(pct);
            }
            let ticks = (pct as f64 * self.smtc_state.end_sec * 10_000_000.0).round() as i64;
            if let Some(ref s) = self.smtc {
                s.send(SmtcCommand::SeekPosition(ticks));
            }
            self.draw_now();
        }
    }
}
