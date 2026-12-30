//! Menu command dispatch, shell/tray synchronization, config persistence, and Studio IPC sync.

use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};
use winit::dpi::PhysicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowLevel;

use crate::autostart;
use crate::bench_runner::emit;
use crate::config::{
    FinishKind, PlinthKind, SpeedPreset, WidgetConfig, MAX_LOGICAL_SIZE, MIN_LOGICAL_SIZE,
};
use crate::hud::build_hud_data;
use crate::hud_render::HudRenderData;
use crate::media_source::handle_media_source_cmd;
use crate::smtc::SmtcCommand;
use crate::studio_ipc;
use crate::win32_shell::{
    apply_click_through_style, is_system_light_theme, set_hit_test_state, set_menu_state,
    MenuState, CMD_FINISH_CLASSIC, CMD_FINISH_HOLO, CMD_FINISH_LIQUID, CMD_FINISH_PEARL,
    CMD_NEXT, CMD_OPEN_STUDIO, CMD_PLAY_PAUSE, CMD_PLINTH_ACRYLIC, CMD_PLINTH_ALUMINUM,
    CMD_PLINTH_NONE, CMD_PLINTH_SPACE_GRAY, CMD_PLINTH_WALNUT, CMD_PREV, CMD_QUIT, CMD_SIZE_200,
    CMD_SIZE_260, CMD_SIZE_360, CMD_SPEED_12, CMD_SPEED_33, CMD_SPEED_6, CMD_TOGGLE_AUTOSTART,
    CMD_TOGGLE_AUTO_HIDE_FS, CMD_TOGGLE_DYNAMIC_ACCENT, CMD_TOGGLE_HOVER_HUD, CMD_TOGGLE_LOCK,
    CMD_TOGGLE_TOPMOST, CMD_TOGGLE_VISIBILITY,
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

    pub(crate) fn sync_shell_state(&mut self) {
        let locked = self.cfg.click_through_locked;
        set_hit_test_state(
            self.tonearm.display_angle(self.motor.theta),
            locked,
            self.cfg.plinth.has_plinth(),
        );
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
        }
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

    pub(crate) fn set_plinth(&mut self, plinth: PlinthKind) {
        self.cfg.plinth = plinth;
        if let Some(ref mut r) = self.renderer {
            r.set_plinth(plinth);
        }
        if let Some(ref mut h) = self.hud {
            h.sync_plinth(plinth.has_plinth());
        }
        self.draw_now();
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
            self.cfg.plinth = next.plinth;
            if let Some(ref mut r) = self.renderer { r.set_plinth(next.plinth); }
            if let Some(ref mut h) = self.hud { h.sync_plinth(next.plinth.has_plinth()); }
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
            let phys = ((clamped as f32) * (dpi as f32 / 96.0)).round() as u32;
            let _ = w.request_inner_size(PhysicalSize::new(phys, phys));
            if let Some(ref mut r) = self.renderer {
                r.resize(phys, phys);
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
        should_animate(
            self.currently_visible,
            self.is_effectively_playing(),
            self.motor.is_settled(),
            self.tonearm.is_settled(),
            liquid_busy,
            crossfade_busy,
        )
    }
}
