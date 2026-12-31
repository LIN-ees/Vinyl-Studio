//! SMTC event synchronization, local custom cover overrides, restore chain, and seek handling.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::cover_custom::{
    composite_alpha_over_matte, custom_cover_key, decode_bytes_safe_with_exif,
    delete_custom_cover, load_custom_cover, resolve_custom_covers_dir, CustomCoverJob,
    CustomCoverResult, CustomCoverScope, CustomCoverWorker, CUSTOM_COVER_SIZE,
};
use crate::cover_hd::{read_cached_hd_jpeg, resolve_cover_cache_dir};
use crate::palette::{extract_vinyl_palette, VinylPalette};
use crate::smtc::{crop_cover_square_rgba, SmtcCommand, SmtcSnapshot};
use crate::WidgetApp;

#[derive(Debug, Clone)]
pub(crate) struct SmtcOriginalCover {
    pub raw_bytes: Vec<u8>,
    pub smtc_hash: u64,
}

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

    pub(crate) fn bump_cover_generation(&mut self) -> u64 {
        self.cover_generation = self.cover_generation.wrapping_add(1);
        self.cover_gen_atomic
            .store(self.cover_generation, Ordering::Release);
        self.cover_generation
    }

    pub(crate) fn dispatch_drop_cover(&mut self, path: std::path::PathBuf) {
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
        let generation = self.bump_cover_generation();
        if self.custom_worker.is_none() {
            let proxy = self.proxy.clone();
            let gen_ref = std::sync::Arc::clone(&self.cover_gen_atomic);
            self.custom_worker = Some(CustomCoverWorker::spawn(gen_ref, move |res| {
                let _ = proxy.send_event(crate::WidgetEvent::CustomCoverReady(res));
            }));
        }
        if let Some(ref w) = self.custom_worker {
            w.enqueue(CustomCoverJob {
                generation,
                key,
                scope,
                path,
            });
        }
    }

    pub(crate) fn handle_custom_cover_ready(&mut self, res: CustomCoverResult) {
        if res.generation != self.cover_generation {
            return;
        }
        if let Some(ref s) = self.smtc {
            s.send(SmtcCommand::CancelHdFetch);
        }
        self.active_custom_cover = Some((res.key, res.scope));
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

    pub(crate) fn handle_restore_original_artwork(&mut self) {
        let Some((key, _scope)) = self.active_custom_cover.take() else {
            return;
        };
        self.bump_cover_generation();
        let _ = delete_custom_cover(&resolve_custom_covers_dir(), key);
        self.pending_swap = None;
        self.restore_from_cached_or_smtc(true);
        self.finish_cover_restore_ui();
    }

    fn restore_from_cached_or_smtc(&mut self, retry_hd: bool) {
        // Step A: HD disk cache hit -> apply immediately.
        if let Some(ref orig) = self.last_smtc_cover {
            if let Some(hd_img) = read_cached_hd_jpeg(&resolve_cover_cache_dir(), orig.smtc_hash) {
                let (sz, rgba) = crop_cover_square_rgba(&hd_img, CUSTOM_COVER_SIZE);
                let pal = extract_vinyl_palette(&rgba, sz, sz);
                self.smtc_palette = Some(pal);
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_and_palette_ex(sz, &rgba, pal, true);
                }
                return;
            }
        }

        // Step B: In-memory `last_smtc_raw_bytes` -> apply immediately, optional async WinHTTP retry.
        if let Some(ref orig) = self.last_smtc_cover {
            if let Ok(img) = decode_bytes_safe_with_exif(&orig.raw_bytes) {
                let (sz, mut rgba) = crop_cover_square_rgba(&img, CUSTOM_COVER_SIZE);
                composite_alpha_over_matte(&mut rgba);
                let pal = extract_vinyl_palette(&rgba, sz, sz);
                self.smtc_palette = Some(pal);
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_and_palette_ex(sz, &rgba, pal, true);
                }
                if retry_hd && self.cfg.fetch_hd_cover {
                    if let Some(ref s) = self.smtc {
                        s.send(SmtcCommand::RetryHdFetch);
                    }
                }
                return;
            }
        }

        // Step C: Fallback to default `PRISM` artwork.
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

    fn finish_cover_restore_ui(&mut self) {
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

    fn apply_custom_cover_if_present(&mut self, key: u64, scope: CustomCoverScope) -> bool {
        let dir = resolve_custom_covers_dir();
        let Some((sz, rgba)) = load_custom_cover(&dir, key) else {
            return false;
        };
        if let Some(ref s) = self.smtc {
            s.send(SmtcCommand::CancelHdFetch);
        }
        let pal = extract_vinyl_palette(&rgba, sz, sz);
        self.active_custom_cover = Some((key, scope));
        self.smtc_palette = Some(pal);
        if self.cfg.plinth.is_sleeve() && self.sleeve.is_swapping() {
            self.pending_swap = Some((Some((sz, rgba)), pal, false));
        } else if let Some(ref mut r) = self.renderer {
            r.set_cover_and_palette_ex(sz, &rgba, pal, true);
        }
        true
    }

    pub(crate) fn handle_smtc_state(&mut self, mut snap: SmtcSnapshot) {
        let was_playing = self.smtc_state.is_playing;
        let track_changed = snap.artist != self.smtc_state.artist
            || snap.title != self.smtc_state.title
            || snap.album != self.smtc_state.album
            || snap.has_session != self.smtc_state.has_session;
        if let Some(until) = self.seek_lock_until {
            if Instant::now() < until && snap.timeline_updated_ms <= self.seek_lock_epoch_ms {
                snap.progress = self.smtc_state.progress;
            } else {
                self.seek_lock_until = None;
            }
        }
        self.smtc_state = snap.clone();
        let had_custom = self.active_custom_cover.is_some();
        if track_changed {
            self.bump_cover_generation();
            if !snap.has_session {
                self.last_smtc_cover = None;
            }
            self.active_custom_cover = None;
        }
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
        if track_changed && snap.has_session {
            let custom_applied = custom_cover_key(&snap.artist, &snap.title, &snap.album)
                .is_some_and(|(key, scope)| self.apply_custom_cover_if_present(key, scope));
            // If switching away from a custom-covered track onto a track without one, immediately
            // restore from `last_smtc_cover` (or HD cache) so Track A's custom art never lingers
            // when SMTC skips re-sending an identical thumbnail hash!
            if !custom_applied && had_custom {
                self.restore_from_cached_or_smtc(false);
            }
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
        raw_bytes: Option<Vec<u8>>,
        smtc_hash: u64,
    ) {
        if let Some(raw) = raw_bytes {
            self.last_smtc_cover = Some(SmtcOriginalCover {
                raw_bytes: raw,
                smtc_hash,
            });
        }
        if self.active_custom_cover.is_some() {
            return;
        }
        if self.smtc_state.has_session {
            if let Some((key, scope)) = custom_cover_key(
                &self.smtc_state.artist,
                &self.smtc_state.title,
                &self.smtc_state.album,
            ) {
                if self.apply_custom_cover_if_present(key, scope) {
                    self.last_step = Instant::now();
                    self.next_frame = self.last_step;
                    self.sync_shell_state();
                    if self.currently_visible {
                        self.draw_now();
                    }
                    return;
                }
            }
        }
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
        // Never allow a late-arriving WinHTTP response to overwrite a user's custom cover!
        if self.active_custom_cover.is_some() {
            return;
        }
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
        self.last_smtc_cover = None;
        if self.active_custom_cover.is_some() {
            return;
        }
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
