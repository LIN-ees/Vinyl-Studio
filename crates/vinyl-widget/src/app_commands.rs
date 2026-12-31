//! Menu command dispatch, shell/tray synchronization, config persistence, and Studio IPC sync.

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE,
};
use winit::dpi::PhysicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowLevel;

use crate::autostart;
use crate::bench_runner::emit;
use crate::config::{
    FinishKind, PlinthKind, SpeedPreset, WidgetConfig, MAX_LOGICAL_SIZE, MIN_LOGICAL_SIZE,
};
use crate::hud::{build_hud_data, VisualLayoutMode};
use crate::hud_render::HudRenderData;
use crate::media_source::handle_media_source_cmd;
use crate::sleeve::{
    apply_sleeve_window_rgn, canonical_unflipped_x, resolve_sleeve_flipped, sleeve_left_offset_px,
    window_physical_dims, REF_H_DIP, SLEEVE_SIZE_DIP,
};
use crate::smtc::SmtcCommand;
use crate::studio_ipc;
use crate::win32_shell::{
    apply_click_through_style, is_system_light_theme, set_hit_test_state, set_menu_state,
    set_sleeve_hit_test, MenuState, CMD_FINISH_CLASSIC, CMD_FINISH_HOLO, CMD_FINISH_LIQUID,
    CMD_FINISH_PEARL, CMD_NEXT, CMD_OPEN_STUDIO, CMD_PLAY_PAUSE, CMD_PLINTH_ACRYLIC,
    CMD_PLINTH_ALUMINUM, CMD_PLINTH_NONE, CMD_PLINTH_SLEEVE, CMD_PLINTH_SPACE_GRAY,
    CMD_PLINTH_WALNUT, CMD_PREV, CMD_QUIT, CMD_SIZE_200, CMD_SIZE_260, CMD_SIZE_360, CMD_SPEED_12,
    CMD_SPEED_33, CMD_SPEED_6, CMD_TOGGLE_AUTOSTART, CMD_TOGGLE_AUTO_HIDE_FS,
    CMD_TOGGLE_DYNAMIC_ACCENT, CMD_TOGGLE_FETCH_HD_COVER, CMD_RESTORE_CUSTOM_COVER,
    CMD_OPEN_CUSTOM_COVERS_DIR, CMD_TOGGLE_HOVER_HUD, CMD_TOGGLE_LOCK, CMD_TOGGLE_TOPMOST,
    CMD_TOGGLE_VISIBILITY,
};
use crate::WidgetApp;

/// Single source of truth for widget visibility (`user_hidden` is runtime-only, never persisted).
pub(crate) fn compute_widget_visible(
    user_hidden: bool,
    auto_hidden_fullscreen: bool,
    system_suspended: bool,
) -> bool {
    !user_hidden && !auto_hidden_fullscreen && !system_suspended
}

pub(crate) fn should_animate(
    visible: bool,
    playing: bool,
    motor_settled: bool,
    arm_settled: bool,
    liquid_busy: bool,
    crossfade_busy: bool,
) -> bool {
    if !visible {
        return false;
    }
    playing || !motor_settled || !arm_settled || liquid_busy || crossfade_busy
}

impl WidgetApp {
    pub(crate) fn is_effectively_playing(&self) -> bool {
        if self.cli.bench_mode {
            return self.bench.is_spinning();
        }
        if self.smtc_state.has_session {
            self.smtc_state.is_playing
        } else {
            self.local_playing
        }
    }

    pub(crate) fn layout_mode(&self) -> VisualLayoutMode {
        VisualLayoutMode::from_plinth(self.cfg.plinth, self.sleeve.flipped)
    }

    pub(crate) fn save_canonical_window_pos(&mut self, win_x: i32, win_y: i32) {
        if self.cli.bench_mode { return; }
        let save_x = if self.cfg.plinth.is_sleeve() {
            if let Some(hwnd) = self.hwnd {
                let mut wr = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                    canonical_unflipped_x(win_x, wr.right - wr.left, wr.bottom - wr.top, self.sleeve.flipped)
                } else { win_x }
            } else { win_x }
        } else { win_x };
        self.cfg.x = Some(save_x);
        self.cfg.y = Some(win_y);
        self.cfg.save();
    }

    pub(crate) fn sync_sleeve_hit_and_renderer(&mut self) {
        let is_sleeve = self.cfg.plinth.is_sleeve();
        let is_light = self.sleeve_light_override.unwrap_or_else(is_system_light_theme);
        set_sleeve_hit_test(is_sleeve, self.sleeve.flipped, self.sleeve.disc_cx());
        if let Some(ref mut r) = self.renderer {
            r.set_sleeve_state(self.sleeve.render_state(is_light));
        }
    }

    pub(crate) fn sync_sleeve_window_rgn(&mut self, force: bool) {
        let Some(hwnd) = self.hwnd else { return };
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() { return; }
        let w = (wr.right - wr.left).max(1);
        let h = (wr.bottom - wr.top).max(1);
        if !self.cfg.plinth.is_sleeve() || self.sleeve.is_animating() {
            if self.last_rgn_key.is_some() || force {
                apply_sleeve_window_rgn(hwnd, w, h, dpi, None);
                self.last_rgn_key = None;
            }
            return;
        }
        let key = (w, h, dpi, self.sleeve.flipped);
        if force || self.last_rgn_key != Some(key) {
            apply_sleeve_window_rgn(hwnd, w, h, dpi, Some(self.sleeve.flipped));
            self.last_rgn_key = Some(key);
        }
    }

    pub(crate) fn monitor_work_for_hwnd(hwnd: windows::Win32::Foundation::HWND) -> (i32, i32, i32, i32) {
        let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
        } else {
            (0, 0, 1920, 1080)
        }
    }

    /// Re-evaluates multi-monitor Sleeve auto-flip while keeping the cardboard sleeve stationary!
    pub(crate) fn refresh_sleeve_flip(&mut self, anchor_sleeve_left_override: Option<i32>) {
        if !self.cfg.plinth.is_sleeve() {
            return;
        }
        let Some(hwnd) = self.hwnd else { return };
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let scale_px = dpi as f32 / 96.0;
        let (want_w, want_h) = window_physical_dims(self.cfg.size_logical, dpi, true);
        let sleeve_w = ((SLEEVE_SIZE_DIP / REF_H_DIP) * (want_h as f32)).round() as i32;
        let (wl, _wt, wright, _wb) = Self::monitor_work_for_hwnd(hwnd);

        let cur_sleeve_left = anchor_sleeve_left_override
            .unwrap_or_else(|| wr.left + sleeve_left_offset_px(want_w as i32, want_h as i32, self.sleeve.flipped));
        let next_flip = resolve_sleeve_flipped(self.cfg.sleeve_direction, cur_sleeve_left, sleeve_w, wl, wright, scale_px);
        let changed = next_flip != self.sleeve.flipped;
        self.sleeve.flipped = next_flip;
        let new_win_x = cur_sleeve_left - sleeve_left_offset_px(want_w as i32, want_h as i32, next_flip);
        if changed || anchor_sleeve_left_override.is_some() {
            unsafe {
                let _ = SetWindowPos(
                    hwnd, None, new_win_x, wr.top, want_w as i32, want_h as i32,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if let Some(ref mut r) = self.renderer {
                r.resize(want_w, want_h);
            }
            self.sync_sleeve_hit_and_renderer();
            let mode = self.layout_mode();
            if let Some(ref mut h) = self.hud {
                h.sync_layout_mode(mode);
            }
            self.sync_sleeve_window_rgn(true);
        }
    }

    pub(crate) fn set_drop_hover(&mut self, valid: bool) {
        if self.drop_hover_valid == valid {
            return;
        }
        self.drop_hover_valid = valid;
        self.last_step = std::time::Instant::now();
        self.next_frame = self.last_step;
        // Critical for paused 0-FPS wake-up so drag-hover glow lights up & clears immediately.
        if let Some(ref w) = self.window {
            w.request_redraw();
        }
    }

    pub(crate) fn is_cursor_on_exposed_sleeve_disc(&self) -> bool { false }

    pub(crate) fn sync_shell_state(&mut self) {
        let locked = self.cfg.click_through_locked;
        set_hit_test_state(
            self.tonearm.display_angle(self.motor.theta),
            locked,
            self.cfg.plinth.has_plinth(),
        );
        self.sync_sleeve_hit_and_renderer();
        set_menu_state(MenuState {
            is_playing: self.is_effectively_playing(),
            has_session: self.smtc_state.has_session,
            can_toggle: self.smtc_state.can_toggle,
            can_prev: self.smtc_state.can_prev,
            can_next: self.smtc_state.can_next,
            finish: self.cfg.finish,
            plinth: self.cfg.plinth,
            speed: self.cfg.speed_preset,
            size_logical: self.cfg.size_logical,
            always_on_top: self.cfg.always_on_top,
            click_through_locked: locked,
            user_hidden: self.user_hidden,
            auto_hide_fullscreen: self.cfg.auto_hide_fullscreen,
            autostart: !self.cli.bench_mode && autostart::is_enabled(),
            show_hover_hud: self.cfg.show_hover_hud,
            hud_dynamic_accent: self.cfg.hud_dynamic_accent,
            fetch_hd_cover: self.cfg.fetch_hd_cover,
            custom_cover_scope: self.active_custom_cover.map(|(_, s)| s),
            active_app_id: self.smtc_state.app_id.clone(),
            pinned_source: self.cfg.pinned_source.clone(),
            ignored_sources: self.cfg.ignored_sources.clone(),
            sessions: self.sessions.clone(),
        });
        if let Some(ref mut tray) = self.tray {
            let prefix = if self.user_hidden {
                "[Hidden] "
            } else if locked {
                "[Locked] "
            } else {
                ""
            };
            let tip = if self.smtc_state.has_session && !self.smtc_state.title.is_empty() {
                if self.smtc_state.artist.is_empty() {
                    format!("{prefix}Vinyl Studio — {}", self.smtc_state.title)
                } else {
                    format!("{prefix}Vinyl Studio — {} - {}", self.smtc_state.title, self.smtc_state.artist)
                }
            } else {
                format!("{prefix}Vinyl Studio")
            };
            tray.update_tooltip(&tip);
        }
    }

    pub(crate) fn toggle_play(&mut self) {
        if self.smtc_state.has_session {
            if let Some(ref smtc) = self.smtc {
                smtc.send(SmtcCommand::TogglePlayPause);
            }
        } else {
            self.local_playing = !self.local_playing;
            self.motor.is_powered = self.local_playing;
            if self.local_playing {
                self.tonearm.command_play(0.28);
            } else {
                self.tonearm.command_park();
            }
            if self.cfg.plinth.is_sleeve() {
                if !self.local_playing { self.flush_pending_cover_swap(); }
                self.sleeve.set_playing(self.local_playing);
                self.sync_sleeve_window_rgn(false);
            }
        }
        self.last_step = std::time::Instant::now();
        self.next_frame = self.last_step;
        self.sync_shell_state();
    }

    pub(crate) fn set_finish(&mut self, finish: FinishKind) {
        self.cfg.finish = finish;
        if let Some(ref mut r) = self.renderer {
            r.set_finish(finish);
        }
        if finish == FinishKind::Liquid {
            self.gravity.wake(1.0);
        }
        self.draw_now();
        if !self.cli.bench_mode {
            self.cfg.save();
            studio_ipc::notify_studio_config_changed();
        }
    }

    fn apply_plinth_internal(&mut self, plinth: PlinthKind) {
        let was_sleeve = self.cfg.plinth.is_sleeve();
        let now_sleeve = plinth.is_sleeve();
        // Capture current visual square left edge BEFORE switching Turntable <-> Sleeve.
        let prev_anchor_left = if was_sleeve != now_sleeve {
            self.hwnd.and_then(|hwnd| {
                let mut wr = RECT::default();
                unsafe { GetWindowRect(hwnd, &mut wr).ok() }?;
                let w = wr.right - wr.left;
                let h = wr.bottom - wr.top;
                if was_sleeve {
                    Some(wr.left + sleeve_left_offset_px(w, h, self.sleeve.flipped))
                } else {
                    Some(wr.left + ((w as f32) * 0.077).round() as i32)
                }
            })
        } else {
            None
        };
        self.cfg.plinth = plinth;
        if let Some(ref mut r) = self.renderer {
            r.set_plinth(plinth);
        }
        if now_sleeve {
            self.sleeve.snap(self.is_effectively_playing());
            if let (Some(hwnd), Some(anchor)) = (self.hwnd, prev_anchor_left) {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let (want_w, want_h) = window_physical_dims(self.cfg.size_logical, dpi, true);
                let mut wr = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                    let _ = self.window.as_ref().map(|win| win.request_inner_size(PhysicalSize::new(want_w, want_h)));
                    if let Some(ref mut r) = self.renderer { r.resize(want_w, want_h); }
                }
                self.refresh_sleeve_flip(Some(anchor));
            }
        } else if was_sleeve {
            self.flush_pending_cover_swap();
            self.sync_sleeve_window_rgn(true);
            if let Some(hwnd) = self.hwnd {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let (want_w, want_h) = window_physical_dims(self.cfg.size_logical, dpi, false);
                let mut wr = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                    let target_x = prev_anchor_left.map(|a| a - ((want_w as f32) * 0.077).round() as i32).unwrap_or(wr.left);
                    unsafe {
                        let _ = SetWindowPos(hwnd, None, target_x, wr.top, want_w as i32, want_h as i32, SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    let _ = self.window.as_ref().map(|win| win.request_inner_size(PhysicalSize::new(want_w, want_h)));
                    if let Some(ref mut r) = self.renderer { r.resize(want_w, want_h); }
                }
            }
        }
        let mode = self.layout_mode();
        if let Some(ref mut h) = self.hud {
            h.sync_layout_mode(mode);
        }
        self.sync_sleeve_hit_and_renderer();
        self.sync_sleeve_window_rgn(true);
        self.draw_now();
    }

    pub(crate) fn set_plinth(&mut self, plinth: PlinthKind) {
        self.apply_plinth_internal(plinth);
        if !self.cli.bench_mode {
            self.cfg.save();
            studio_ipc::notify_studio_config_changed();
        }
    }

    /// Silent sync handler for Studio -> Widget IPC: never saves back or re-notifies Studio.
    pub(crate) fn apply_synced_config(&mut self) {
        let next = WidgetConfig::load();
        if next.finish != self.cfg.finish {
            self.cfg.finish = next.finish;
            if let Some(ref mut r) = self.renderer { r.set_finish(next.finish); }
            if next.finish == FinishKind::Liquid { self.gravity.wake(1.0); }
        }
        if next.plinth != self.cfg.plinth {
            self.apply_plinth_internal(next.plinth);
        }
        if next.speed_preset != self.cfg.speed_preset {
            self.cfg.speed_preset = next.speed_preset;
            self.motor.set_preset(next.speed_preset);
        }
        self.sync_shell_state();
        self.draw_now();
        emit(&format!(
            "IPC_SYNC_APPLIED finish={:?} plinth={:?} speed={:?}",
            self.cfg.finish, self.cfg.plinth, self.cfg.speed_preset
        ));
    }

    pub(crate) fn resize_logical(&mut self, next_logical: u32) {
        let clamped = next_logical.clamp(MIN_LOGICAL_SIZE, MAX_LOGICAL_SIZE);
        if clamped == self.cfg.size_logical {
            return;
        }
        if let Some(ref mut h) = self.hud {
            if h.is_visible() || self.resize_hud_resume.is_some() {
                h.hide_immediately();
                self.resize_hud_resume = Some(std::time::Instant::now() + std::time::Duration::from_millis(250));
            }
        }
        self.cfg.size_logical = clamped;
        if let (Some(ref w), Some(hwnd)) = (&self.window, self.hwnd) {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
            let (phys_w, phys_h) = window_physical_dims(clamped, dpi, self.cfg.plinth.is_sleeve());
            let _ = w.request_inner_size(PhysicalSize::new(phys_w, phys_h));
            if let Some(ref mut r) = self.renderer {
                r.resize(phys_w, phys_h);
                self.sync_sleeve_window_rgn(true);
                self.draw_now();
            }
        }
        if !self.cli.bench_mode {
            self.cfg.save();
        }
        self.sync_shell_state();
    }

    pub(crate) fn build_hud_data(&self) -> HudRenderData {
        let pal = self.smtc_palette.unwrap_or(self.default_palette);
        build_hud_data(
            &self.smtc_state,
            self.local_playing,
            is_system_light_theme(),
            pal.swirl_accent,
            self.smtc_palette.is_some(),
            self.cfg.hud_dynamic_accent,
        )
    }

    pub(crate) fn apply_smtc_policy(&mut self) {
        self.cfg.save();
        if let Some(ref smtc) = self.smtc {
            smtc.send(SmtcCommand::UpdatePolicy {
                pinned_source: self.cfg.pinned_source.clone(),
                ignored_sources: self.cfg.ignored_sources.clone(),
            });
        }
        emit(&format!(
            "SMTC_POLICY pinned={:?} ignored={:?}",
            self.cfg.pinned_source, self.cfg.ignored_sources
        ));
    }

    pub(crate) fn sync_visibility(&mut self) {
        let want = compute_widget_visible(
            self.user_hidden,
            self.auto_hidden_fullscreen,
            self.system_suspended,
        );
        if want == self.currently_visible {
            return;
        }
        if want {
            if let Some(hwnd) = self.hwnd {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
            let now = std::time::Instant::now();
            self.last_step = now;
            self.next_frame = now;
            self.currently_visible = true;
            self.draw_now();
        } else {
            if let Some(ref mut h) = self.hud {
                h.hide_immediately();
            }
            self.cancel_drag(true);
            if let Some(hwnd) = self.hwnd {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            self.currently_visible = false;
        }
        emit(&format!(
            "WIDGET_VISIBILITY visible={want} user_hidden={} fullscreen={} suspended={}",
            self.user_hidden, self.auto_hidden_fullscreen, self.system_suspended
        ));
        self.sync_shell_state();
    }

    pub(crate) fn shutdown_os_guards(&mut self) {
        if let Some(ref mut g) = self.fs_guard {
            g.cleanup();
        }
        if let Some(ref mut hk) = self.hotkey {
            hk.unregister();
        }
    }

    pub(crate) fn set_speed(&mut self, preset: SpeedPreset) {
        self.cfg.speed_preset = preset;
        self.motor.set_preset(preset);
        self.cfg.save();
        studio_ipc::notify_studio_config_changed();
    }

    pub(crate) fn handle_menu_cmd(&mut self, cmd: usize, event_loop: &ActiveEventLoop) {
        match cmd {
            CMD_PLAY_PAUSE => self.toggle_play(),
            CMD_PREV => if let Some(ref s) = self.smtc { s.send(SmtcCommand::Previous); },
            CMD_NEXT => if let Some(ref s) = self.smtc { s.send(SmtcCommand::Next); },
            CMD_FINISH_CLASSIC => self.set_finish(FinishKind::Classic),
            CMD_FINISH_LIQUID => self.set_finish(FinishKind::Liquid),
            CMD_FINISH_HOLO => self.set_finish(FinishKind::Holo),
            CMD_FINISH_PEARL => self.set_finish(FinishKind::Pearl),
            CMD_PLINTH_NONE => self.set_plinth(PlinthKind::None),
            CMD_PLINTH_ALUMINUM => self.set_plinth(PlinthKind::Aluminum),
            CMD_PLINTH_SPACE_GRAY => self.set_plinth(PlinthKind::SpaceGray),
            CMD_PLINTH_WALNUT => self.set_plinth(PlinthKind::Walnut),
            CMD_PLINTH_ACRYLIC => self.set_plinth(PlinthKind::Acrylic),
            CMD_PLINTH_SLEEVE => self.set_plinth(PlinthKind::Sleeve),
            CMD_SPEED_6 => self.set_speed(SpeedPreset::Ambient),
            CMD_SPEED_12 => self.set_speed(SpeedPreset::Gentle),
            CMD_SPEED_33 => self.set_speed(SpeedPreset::Realistic),
            CMD_SIZE_200 => self.resize_logical(200),
            CMD_SIZE_260 => self.resize_logical(260),
            CMD_SIZE_360 => self.resize_logical(360),
            CMD_TOGGLE_VISIBILITY => {
                self.user_hidden = !self.user_hidden;
                self.sync_visibility();
            }
            CMD_TOGGLE_AUTO_HIDE_FS => {
                self.cfg.auto_hide_fullscreen = !self.cfg.auto_hide_fullscreen;
                self.auto_hidden_fullscreen = if self.cfg.auto_hide_fullscreen {
                    self.fs_guard.as_ref().is_some_and(|g| g.is_fullscreen_now())
                } else {
                    false
                };
                self.cfg.save();
                self.sync_visibility();
            }
            CMD_TOGGLE_TOPMOST => {
                self.cfg.always_on_top = !self.cfg.always_on_top;
                if let Some(ref w) = self.window {
                    w.set_window_level(if self.cfg.always_on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    });
                }
                if let Some(ref mut h) = self.hud { h.sync_topmost(self.cfg.always_on_top); }
                self.cfg.save();
            }
            CMD_TOGGLE_LOCK => {
                self.cfg.click_through_locked = !self.cfg.click_through_locked;
                if let Some(hwnd) = self.hwnd {
                    apply_click_through_style(hwnd, self.cfg.click_through_locked);
                }
                if self.cfg.click_through_locked {
                    self.set_drop_hover(false);
                    if let Some(ref mut h) = self.hud { h.hide_immediately(); }
                }
                self.cfg.save();
            }
            CMD_TOGGLE_HOVER_HUD => {
                self.cfg.show_hover_hud = !self.cfg.show_hover_hud;
                if let Some(ref mut h) = self.hud { h.set_enabled(self.cfg.show_hover_hud); }
                self.cfg.save();
            }
            CMD_TOGGLE_DYNAMIC_ACCENT => {
                self.cfg.hud_dynamic_accent = !self.cfg.hud_dynamic_accent;
                self.cfg.save();
                let hud_data = self.build_hud_data();
                let ts = self.smtc_state.timeline_updated_ms;
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data, ts); }
            }
            CMD_TOGGLE_FETCH_HD_COVER => {
                self.cfg.fetch_hd_cover = !self.cfg.fetch_hd_cover;
                self.cfg.save();
                if let Some(ref smtc) = self.smtc {
                    smtc.send(SmtcCommand::SetFetchHdCover(self.cfg.fetch_hd_cover));
                }
            }
            CMD_RESTORE_CUSTOM_COVER => self.handle_restore_original_artwork(),
            CMD_OPEN_CUSTOM_COVERS_DIR => crate::cover_custom::open_custom_covers_folder(),
            CMD_TOGGLE_AUTOSTART => {
                let next = !autostart::is_enabled();
                emit(&match autostart::set_enabled(next) { Ok(()) => format!("AUTOSTART_SET enabled={next}"), Err(e) => format!("AUTOSTART_ERR={e}") });
            }
            CMD_OPEN_STUDIO => studio_ipc::open_or_focus_studio(),
            CMD_QUIT => {
                self.shutdown_os_guards();
                if let Some(ref s) = self.smtc { s.send(SmtcCommand::Shutdown); }
                event_loop.exit();
            }
            other => {
                if handle_media_source_cmd(other, &mut self.cfg, &self.smtc_state.app_id, &self.sessions) {
                    self.apply_smtc_policy();
                }
            }
        }
        self.sync_shell_state();
    }

    pub(crate) fn is_animating(&self) -> bool {
        if !self.currently_visible || self.system_suspended {
            return false;
        }
        if self.cli.bench_mode {
            return self.bench.is_spinning();
        }
        let liquid_busy = self.cfg.finish == FinishKind::Liquid && self.gravity.should_step_fluid();
        let crossfade_busy = self.renderer.as_ref().is_some_and(|r| r.is_crossfading());
        let sleeve_busy = self.cfg.plinth.is_sleeve() && self.sleeve.is_animating();
        let hover_tgt = if self.drop_hover_valid { 1.0f32 } else { 0.0f32 };
        let hover_busy = (self.drop_hover_t - hover_tgt).abs() > 1e-4;
        should_animate(
            self.currently_visible,
            self.is_effectively_playing(),
            self.motor.is_settled(),
            self.cfg.plinth.is_sleeve() || self.tonearm.is_settled(),
            liquid_busy,
            crossfade_busy || sleeve_busy || hover_busy,
        )
    }
}
