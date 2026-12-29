#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod bench_runner;
mod config;
mod drag;
mod hud;
mod hud_render;
mod media_source;
mod palette;
mod physics;
mod renderer;
mod shaders;
mod smtc;
mod studio_ipc;
#[cfg(test)]
mod tests;
mod win32_shell;

use std::sync::Arc;
use std::time::{Duration, Instant};

use bench_runner::{
    attach_parent_console_if_cli, decode_default_cover_rgba, emit, parse_cli, run_render_audit,
    run_smtc_live_test, BenchAction, BenchRunner, BenchStage, CliOpts,
};
use config::{
    resolve_window_pos, FinishKind, PlinthKind, SpeedPreset, WidgetConfig, MAX_LOGICAL_SIZE,
    MIN_LOGICAL_SIZE,
};
use drag::{DragEnd, DragPoll, DragState};
use hud::{build_hud_data, HudController};
use hud_render::{sample_preview_hud_data, sample_preview_hud_data_opts, HudRenderData};
use media_source::{handle_media_source_cmd, SessionSummary};
use palette::VinylPalette;
use physics::{desired_frame_interval, PlatterMotor, TonearmKinematics, VirtualGravity};
use renderer::VinylRenderer;
use smtc::{spawn_smtc_thread, SmtcCommand, SmtcEvent, SmtcHandle, SmtcSnapshot};
use win32_shell::{
    acquire_single_instance, apply_click_through_style, init_dark_mode_menus, install_subclass,
    is_system_light_theme, set_hit_test_state, set_menu_state, show_context_menu, MenuState,
    SingleInstanceGuard, TrayIcon, CMD_FINISH_CLASSIC, CMD_FINISH_HOLO, CMD_FINISH_LIQUID,
    CMD_FINISH_PEARL, CMD_NEXT, CMD_OPEN_STUDIO, CMD_PLAY_PAUSE, CMD_PLINTH_ACRYLIC,
    CMD_PLINTH_ALUMINUM, CMD_PLINTH_NONE, CMD_PLINTH_WALNUT, CMD_PREV, CMD_QUIT, CMD_SIZE_200,
    CMD_SIZE_260, CMD_SIZE_360, CMD_SPEED_12, CMD_SPEED_33, CMD_SPEED_6, CMD_TOGGLE_AUTOSTART,
    CMD_TOGGLE_HOVER_HUD, CMD_TOGGLE_LOCK, CMD_TOGGLE_TOPMOST, WM_CAPTURE_LOST, WM_CONFIG_SYNC_FWD,
    WM_MENU_ACTION, WM_THEME_CHANGED,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

enum WidgetEvent {
    Smtc(SmtcEvent),
    MenuCmd(usize),
    CaptureLost,
    ConfigReload,
    ThemeChanged,
}

static MENU_PROXY: std::sync::OnceLock<EventLoopProxy<WidgetEvent>> = std::sync::OnceLock::new();

extern "system" fn menu_forward_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_MENU_ACTION {
        if let Some(p) = MENU_PROXY.get() { let _ = p.send_event(WidgetEvent::MenuCmd(wparam.0)); }
        return LRESULT(0);
    }
    if msg == WM_CAPTURE_LOST {
        if let Some(p) = MENU_PROXY.get() { let _ = p.send_event(WidgetEvent::CaptureLost); }
        return LRESULT(0);
    }
    if msg == WM_CONFIG_SYNC_FWD {
        if let Some(p) = MENU_PROXY.get() { let _ = p.send_event(WidgetEvent::ConfigReload); }
        return LRESULT(0);
    }
    if msg == WM_THEME_CHANGED {
        if let Some(p) = MENU_PROXY.get() { let _ = p.send_event(WidgetEvent::ThemeChanged); }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

struct WidgetApp {
    t_start: Instant,
    cli: CliOpts,
    cfg: WidgetConfig,
    proxy: EventLoopProxy<WidgetEvent>,
    _mutex: Option<SingleInstanceGuard>,

    window: Option<Arc<Window>>,
    hwnd: Option<HWND>,
    tray: Option<TrayIcon>,
    hud: Option<HudController>,
    renderer: Option<VinylRenderer>,
    smtc: Option<SmtcHandle>,
    smtc_state: SmtcSnapshot,
    sessions: Vec<SessionSummary>,
    smtc_palette: Option<VinylPalette>,
    default_cover: (u32, Vec<u8>),
    default_palette: VinylPalette,

    motor: PlatterMotor,
    tonearm: TonearmKinematics,
    gravity: VirtualGravity,
    local_playing: bool,
    accum_time: f32,
    last_step: Instant,
    next_frame: Instant,
    first_frame_sent: bool,

    modifiers: ModifiersState,
    cursor_pos: (f64, f64),
    drag: DragState,
    last_click: Option<(Instant, (f64, f64))>,

    bench: BenchRunner,
    cycle_stage: u8,
}

impl WidgetApp {
    fn is_effectively_playing(&self) -> bool {
        if self.cli.bench_mode {
            return self.bench.is_spinning();
        }
        if self.smtc_state.has_session {
            self.smtc_state.is_playing
        } else {
            self.local_playing
        }
    }

    fn sync_shell_state(&self) {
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
            autostart: !self.cli.bench_mode && autostart::is_enabled(),
            show_hover_hud: self.cfg.show_hover_hud,
            active_app_id: self.smtc_state.app_id.clone(),
            pinned_source: self.cfg.pinned_source.clone(),
            ignored_sources: self.cfg.ignored_sources.clone(),
            sessions: self.sessions.clone(),
        });
        if let Some(ref tray) = self.tray {
            let prefix = if locked { "[Locked] " } else { "" };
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

    fn toggle_play(&mut self) {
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

    fn set_finish(&mut self, finish: FinishKind) {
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

    fn set_plinth(&mut self, plinth: PlinthKind) {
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
    fn apply_synced_config(&mut self) {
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

    fn resize_logical(&mut self, next_logical: u32) {
        let clamped = next_logical.clamp(MIN_LOGICAL_SIZE, MAX_LOGICAL_SIZE);
        if clamped == self.cfg.size_logical {
            return;
        }
        if let Some(ref mut h) = self.hud {
            h.hide_immediately();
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

    fn draw_now(&mut self) {
        let is_playing = self.is_effectively_playing();
        let is_liquid = self.cfg.finish == FinishKind::Liquid;
        let step_fluid = is_liquid && self.gravity.should_step_fluid();
        let (tx, ty, eng) = if is_liquid {
            (self.gravity.tilt_x, self.gravity.tilt_y, self.gravity.energy)
        } else {
            (0.0, 0.0, 0.0)
        };
        if let Some(ref mut r) = self.renderer {
            let arm_disp = self.tonearm.display_angle(self.motor.theta);
            if r.render_frame(
                self.motor.theta,
                self.motor.visual_omega,
                arm_disp,
                self.tonearm.lift_height,
                self.accum_time,
                tx,
                ty,
                eng,
                step_fluid,
                is_playing,
            ) {
                let now = Instant::now();
                self.bench.record_frame(now, r.fluid_steps());
                if !self.first_frame_sent {
                    self.first_frame_sent = true;
                    let ff_ms = self.t_start.elapsed().as_secs_f64() * 1000.0;
                    emit(&format!(
                        "STARTUP_TIMING adapter_ms={:.2} device_ms={:.2} pipeline_ms={:.2} bake_ms={:.2} first_frame_ms={:.2} fluid_alloc={} adapter={}",
                        r.timing.adapter_ms,
                        r.timing.device_ms,
                        r.timing.pipeline_ms,
                        r.timing.bake_ms,
                        ff_ms,
                        r.fluid_allocated(),
                        r.adapter_name
                    ));
                }
            }
        }
    }

    fn apply_drag_end(&mut self, end: DragEnd) -> bool {
        if let (true, Some((x, y)), false) = (end.was_drag, end.final_pos, self.cli.bench_mode) {
            self.cfg.x = Some(x);
            self.cfg.y = Some(y);
            self.cfg.save(); // Save strictly ONCE after a real drag > 4px!
        }
        end.was_drag
    }
    fn cancel_drag(&mut self, release_os_capture: bool) -> bool {
        let end = self.drag.cancel(self.hwnd, release_os_capture);
        self.apply_drag_end(end)
    }
    fn poll_drag(&mut self) {
        let Some(hwnd) = self.hwnd else { return };
        match self.drag.poll_move(hwnd) {
            // Hard Liquid gate: never wake gravity/fluid on Classic, Holo, or Pearl!
            DragPoll::Moved(ax, ay) => {
                if let Some(ref mut h) = self.hud { h.hide_immediately(); }
                if self.cfg.finish == FinishKind::Liquid { self.gravity.inject_shake(ax, ay); }
            }
            DragPoll::HardwareReleased | DragPoll::EscapePressed => { self.cancel_drag(true); }
            _ => {}
        }
    }

    fn build_hud_data(&self) -> HudRenderData {
        let pal = self.smtc_palette.unwrap_or(self.default_palette);
        build_hud_data(&self.smtc_state, self.local_playing, is_system_light_theme(), pal.swirl_accent)
    }

    fn apply_smtc_policy(&mut self) {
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

    fn set_speed(&mut self, preset: SpeedPreset) {
        self.cfg.speed_preset = preset;
        self.motor.set_preset(preset);
        self.cfg.save();
        studio_ipc::notify_studio_config_changed();
    }

    fn handle_menu_cmd(&mut self, cmd: usize, event_loop: &ActiveEventLoop) {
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
            CMD_PLINTH_WALNUT => self.set_plinth(PlinthKind::Walnut),
            CMD_PLINTH_ACRYLIC => self.set_plinth(PlinthKind::Acrylic),
            CMD_SPEED_6 => self.set_speed(SpeedPreset::Ambient),
            CMD_SPEED_12 => self.set_speed(SpeedPreset::Gentle),
            CMD_SPEED_33 => self.set_speed(SpeedPreset::Realistic),
            CMD_SIZE_200 => self.resize_logical(200),
            CMD_SIZE_260 => self.resize_logical(260),
            CMD_SIZE_360 => self.resize_logical(360),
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
            CMD_TOGGLE_AUTOSTART => {
                let next = !autostart::is_enabled();
                emit(&match autostart::set_enabled(next) { Ok(()) => format!("AUTOSTART_SET enabled={next}"), Err(e) => format!("AUTOSTART_ERR={e}") });
            }
            CMD_OPEN_STUDIO => studio_ipc::open_or_focus_studio(),
            CMD_QUIT => { if let Some(ref s) = self.smtc { s.send(SmtcCommand::Shutdown); } event_loop.exit(); }
            other => {
                if handle_media_source_cmd(other, &mut self.cfg, &self.smtc_state.app_id, &self.sessions) {
                    self.apply_smtc_policy();
                }
            }
        }
        self.sync_shell_state();
    }

    fn is_animating(&self) -> bool {
        if self.cli.bench_mode {
            return self.bench.is_spinning();
        }
        let liquid_busy = self.cfg.finish == FinishKind::Liquid && self.gravity.should_step_fluid();
        self.is_effectively_playing()
            || !self.motor.is_settled()
            || !self.tonearm.is_settled()
            || liquid_busy
    }
}

impl ApplicationHandler<WidgetEvent> for WidgetApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let sys_dpi = unsafe { GetDpiForSystem() }.max(96);
        let eff_logical = self.cli.logical_size_override.unwrap_or(self.cfg.size_logical);
        let phys_size = self.cli.bench_phys_size.unwrap_or_else(|| {
            ((eff_logical as f32) * (sys_dpi as f32 / 96.0)).round() as u32
        });
        let (x, y) = if let Some(pos) = self.cli.bench_pos {
            pos
        } else if self.cli.bench_mode {
            (40, 40)
        } else {
            resolve_window_pos(&self.cfg, phys_size as i32, phys_size as i32)
        };

        let attrs = WindowAttributes::default()
            .with_title(studio_ipc::WIDGET_WND_TITLE)
            .with_inner_size(PhysicalSize::new(phys_size, phys_size))
            .with_position(PhysicalPosition::new(x, y))
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_no_redirection_bitmap(true)
            .with_undecorated_shadow(false)
            .with_skip_taskbar(true)
            .with_window_level(if self.cfg.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        let window = Arc::new(event_loop.create_window(attrs).expect("create_window"));
        let hwnd = match window.window_handle().expect("window_handle").as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => panic!("expected win32 handle"),
        };

        let ex_after = unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let want = (ex & !(WS_EX_APPWINDOW.0 as isize))
                | (WS_EX_TOOLWINDOW.0 as isize)
                | if self.cfg.always_on_top { WS_EX_TOPMOST.0 as isize } else { 0 };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            install_subclass(hwnd);
            let _ = SetWindowSubclass(hwnd, Some(menu_forward_subclass), 2, 0);
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
        };
        let has_no_redir = (ex_after & (WS_EX_NOREDIRECTIONBITMAP.0 as isize)) != 0;
        assert!(has_no_redir, "WS_EX_NOREDIRECTIONBITMAP missing (exstyle=0x{ex_after:X})");
        apply_click_through_style(hwnd, self.cfg.click_through_locked && !self.cli.bench_mode);

        let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        emit(&format!("WIDGET_READY hwnd=0x{:X} pid={}", hwnd.0 as usize, std::process::id()));
        emit(&format!(
            "HOST_INFO pid={} dpi={} scale={:.3} phys={}x{} logical={} finish={:?} plinth={:?}",
            std::process::id(), win_dpi, win_dpi as f64 / 96.0, phys_size, phys_size,
            self.cfg.size_logical, self.cfg.finish, self.cfg.plinth
        ));

        let renderer = VinylRenderer::new_windowed(
            window.clone(),
            phys_size,
            phys_size,
            self.cfg.finish,
            self.cfg.plinth,
            self.default_cover.0,
            &self.default_cover.1,
            self.default_palette,
        );
        emit(&format!(
            "SURFACE_INFO exstyle=0x{ex_after:X} no_redirection_bitmap={has_no_redir} swapchain_kind=DxgiFromVisual format={:?} alpha_mode={:?} cover_fmt=Rgba8Unorm adapter={}",
            renderer.surface_format, renderer.alpha_mode, renderer.adapter_name
        ));

        let no_bg = self.cli.bench_mode || self.cli.hud_preview.is_some() || self.cli.hud_cycle_test;
        let tray = if !no_bg { Some(TrayIcon::new(hwnd, "Vinyl Studio")) } else { None };
        let _ = MENU_PROXY.set(self.proxy.clone());
        let smtc = if !no_bg {
            let p = self.proxy.clone();
            Some(spawn_smtc_thread(
                self.cfg.pinned_source.clone(),
                self.cfg.ignored_sources.clone(),
                self.cli.dump_smtc_cover.clone(),
                move |ev| {
                    let _ = p.send_event(WidgetEvent::Smtc(ev));
                },
            ))
        } else {
            None
        };

        let mut hud_ctrl = HudController::new(
            hwnd,
            self.cfg.always_on_top,
            is_system_light_theme(),
            self.cfg.show_hover_hud,
            self.cfg.plinth.has_plinth(),
        );
        if let Some(ref mode) = self.cli.hud_preview {
            let light = mode.eq_ignore_ascii_case("light");
            let data = sample_preview_hud_data_opts(light, self.cli.hud_no_progress);
            if let Some(pl) = hud_ctrl.show_preview_pinned(data, light) {
                emit(&format!(
                    "HUD_STATE lazy_init={} visible={} flipped_above={} pill_rect={},{},{},{}",
                    hud_ctrl.is_initialized(),
                    hud_ctrl.is_visible(),
                    pl.flipped_above,
                    pl.pill_left, pl.pill_top, pl.pill_right, pl.pill_bottom
                ));
            }
        }

        self.window = Some(window);
        self.hwnd = Some(hwnd);
        self.tray = tray;
        self.hud = Some(hud_ctrl);
        self.renderer = Some(renderer);
        self.smtc = smtc;
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        self.bench = BenchRunner::new(self.last_step);

        if self.cli.bench_mode {
            self.motor.is_powered = true;
            self.tonearm.command_play(0.34);
            if self.cli.bench_shake && self.cfg.finish == FinishKind::Liquid {
                self.gravity.inject_shake(2.6, -1.9);
            }
            let fs0 = self.renderer.as_ref().map_or(0, |r| r.fluid_steps());
            self.bench.start_spin60(self.last_step, fs0);
        }

        self.sync_shell_state();
        self.draw_now();
        if self.cli.cold_only {
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WidgetEvent) {
        match event {
            WidgetEvent::Smtc(SmtcEvent::State(snap)) => {
                let was_playing = self.smtc_state.is_playing;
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
                self.last_step = Instant::now();
                self.next_frame = self.last_step;
                self.sync_shell_state();
                self.draw_now();
                let hud_data = self.build_hud_data();
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data); }
            }
            WidgetEvent::Smtc(SmtcEvent::CoverRgba { size, rgba, palette }) => {
                self.smtc_palette = Some(palette);
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_and_palette(size, &rgba, palette);
                }
                self.draw_now();
                let hud_data = self.build_hud_data();
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data); }
            }
            WidgetEvent::Smtc(SmtcEvent::CoverFallbackDefault) => {
                self.smtc_palette = None;
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_and_palette(self.default_cover.0, &self.default_cover.1, self.default_palette);
                }
                self.draw_now();
                let hud_data = self.build_hud_data();
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data); }
            }
            WidgetEvent::Smtc(SmtcEvent::SessionsList(list)) => {
                self.sessions = list;
                self.sync_shell_state();
            }
            WidgetEvent::MenuCmd(cmd) => self.handle_menu_cmd(cmd, event_loop),
            WidgetEvent::CaptureLost => { self.cancel_drag(false); }
            WidgetEvent::ConfigReload => { self.apply_synced_config(); }
            WidgetEvent::ThemeChanged => {
                if let Some(ref mut h) = self.hud { h.sync_theme(is_system_light_theme()); }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if let Some(ref smtc) = self.smtc {
                    smtc.send(SmtcCommand::Shutdown);
                }
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                if let Some(ref mut r) = self.renderer {
                    r.resize(new_size.width, new_size.height);
                }
                self.draw_now();
            }
            WindowEvent::Focused(false) => { self.cancel_drag(true); }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed && event.logical_key == Key::Named(NamedKey::Escape) {
                    self.cancel_drag(true);
                }
            }
            WindowEvent::ModifiersChanged(m) => { self.modifiers = m.state(); }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = (position.x, position.y);
                self.poll_drag();
                if !self.cli.bench_mode && self.cli.hud_preview.is_none() && !self.cfg.click_through_locked && !self.drag.is_tracking() {
                    let hud_data = self.build_hud_data();
                    if let Some(ref mut h) = self.hud { h.on_widget_hover(hud_data); }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => {
                    if let Some(hwnd) = self.hwnd { self.drag.on_left_down(hwnd); }
                }
                (MouseButton::Left, ElementState::Released) => {
                    let end = self.drag.on_left_up();
                    let was_drag = self.apply_drag_end(end);
                    if !was_drag {
                        // Single click (<= 4px) NEVER writes widget.json!
                        let now = Instant::now();
                        let is_dbl = self
                            .last_click
                            .map(|(t, p)| {
                                now.duration_since(t) < Duration::from_millis(400)
                                    && (self.cursor_pos.0 - p.0).hypot(self.cursor_pos.1 - p.1) < 5.0
                            })
                            .unwrap_or(false);
                        if is_dbl {
                            self.last_click = None;
                            self.toggle_play();
                        } else {
                            self.last_click = Some((now, self.cursor_pos));
                        }
                    }
                }
                (MouseButton::Right, ElementState::Released) => {
                    if let Some(ref mut h) = self.hud { h.hide_immediately(); }
                    if let Some(hwnd) = self.hwnd {
                        show_context_menu(hwnd);
                    }
                }
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                if self.modifiers.control_key() {
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 120.0,
                    };
                    if dy.abs() > 0.01 {
                        let step = if dy > 0.0 { 20i32 } else { -20i32 };
                        let next = (self.cfg.size_logical as i32 + step)
                            .clamp(MIN_LOGICAL_SIZE as i32, MAX_LOGICAL_SIZE as i32)
                            as u32;
                        self.resize_logical(next);
                    }
                }
            }
            WindowEvent::RedrawRequested => self.draw_now(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_none() || self.cli.cold_only {
            return;
        }
        let now = Instant::now();

        if self.cli.bench_mode {
            match self.bench.poll(
                now,
                self.next_frame,
                self.cli.bench_spin60_sec,
                self.cli.bench_spin30_sec,
                self.cli.bench_idle_sec,
            ) {
                BenchAction::TickAndWait(frame_step) => {
                    let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                    self.last_step = now;
                    self.accum_time += dt;
                    self.motor.step(dt);
                    self.tonearm.step(dt);
                    if self.cfg.finish == FinishKind::Liquid {
                        self.gravity.step(dt, self.motor.visual_omega);
                    }
                    self.draw_now();
                    self.next_frame += frame_step;
                    if self.next_frame < now {
                        self.next_frame = now + frame_step;
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                }
                BenchAction::WaitUntil(deadline) => {
                    if self.bench.stage == BenchStage::Spin30 && deadline == now {
                        self.last_step = now;
                        self.next_frame = now;
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
                BenchAction::Exit => {
                    let lazy_init = self.hud.as_ref().is_some_and(|h| h.is_initialized());
                    emit(&format!("HUD_LAZY_INIT={lazy_init}"));
                    event_loop.exit();
                }
            }
            return;
        }

        if self.cli.hud_cycle_test {
            let elapsed = now.duration_since(self.last_step);
            if self.cycle_stage == 0 {
                self.cycle_stage = 1;
                let init = self.hud.as_ref().is_some_and(|h| h.is_initialized());
                emit(&format!("CYCLE_STAGE=pre_hover HUD_LAZY_INIT={init}"));
            } else if self.cycle_stage == 1 && elapsed >= Duration::from_secs(2) {
                self.cycle_stage = 2;
                if let Some(ref mut h) = self.hud {
                    let _ = h.show_preview_pinned(sample_preview_hud_data(false), false);
                    emit(&format!("CYCLE_STAGE=shown HUD_LAZY_INIT={}", h.is_initialized()));
                }
            } else if self.cycle_stage == 2 && elapsed >= Duration::from_secs(4) {
                self.cycle_stage = 3;
                if let Some(ref mut h) = self.hud {
                    h.hide_immediately();
                    emit(&format!("CYCLE_STAGE=post_hide HUD_VISIBLE={}", h.is_visible()));
                }
            } else if self.cycle_stage == 3 && elapsed >= Duration::from_secs(12) {
                emit("CYCLE_STAGE=done");
                event_loop.exit();
                return;
            }
            let next_dl = match self.cycle_stage {
                1 => self.last_step + Duration::from_secs(2),
                2 => self.last_step + Duration::from_secs(4),
                _ => self.last_step + Duration::from_secs(12),
            };
            event_loop.set_control_flow(ControlFlow::WaitUntil(next_dl));
            return;
        }

        if self.cli.hud_preview.is_some() {
            let deadline = self.last_step + Duration::from_secs(self.cli.hud_preview_sec);
            if now >= deadline {
                event_loop.exit();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
            return;
        }

        if self.drag.is_tracking() { self.poll_drag(); }
        if self.is_animating() {
            if now >= self.next_frame {
                let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                self.last_step = now;
                self.accum_time += dt;
                self.motor.step(dt);
                self.tonearm.step(dt);
                if self.cfg.finish == FinishKind::Liquid {
                    self.gravity.step(dt, self.motor.visual_omega);
                }
                set_hit_test_state(
                    self.tonearm.display_angle(self.motor.theta),
                    self.cfg.click_through_locked,
                    self.cfg.plinth.has_plinth(),
                );
                self.draw_now();
                let step = desired_frame_interval(
                    self.cfg.speed_preset,
                    self.cfg.finish,
                    self.motor.is_steady_speed(),
                    self.tonearm.is_tracking(),
                    self.gravity.should_step_fluid(),
                    self.cfg.adaptive_30fps,
                );
                self.next_frame += step;
                if self.next_frame < now {
                    self.next_frame = now + step;
                }
            }
        }
        let drag_wake = self.drag.is_tracking().then(|| now + Duration::from_millis(8));
        match (self.is_animating(), drag_wake) {
            (true, Some(dw)) => event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame.min(dw))),
            (true, None) => event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame)),
            (false, Some(dw)) => event_loop.set_control_flow(ControlFlow::WaitUntil(dw)),
            (false, None) => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    attach_parent_console_if_cli();
    let t_start = Instant::now();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let cli = parse_cli();
    let default_cover = decode_default_cover_rgba();
    let default_palette = VinylRenderer::default_palette_for_cover(&default_cover.1, default_cover.0);

    if let Some(ref dir) = cli.render_audit_dir {
        run_render_audit(dir, &default_cover);
        return;
    }
    if cli.smtc_live_test {
        run_smtc_live_test(cli.dump_smtc_cover);
        return;
    }

    let mutex_guard = if cli.bench_mode {
        None
    } else {
        match acquire_single_instance() {
            Some(g) => Some(g),
            None => {
                emit("ALREADY_RUNNING");
                return;
            }
        }
    };

    init_dark_mode_menus();

    let mut cfg = if cli.bench_mode { WidgetConfig::default() } else { WidgetConfig::load() };
    if let Some(f) = cli.bench_finish {
        cfg.finish = f;
    }
    if let Some(p) = cli.bench_plinth {
        cfg.plinth = p;
    }

    let motor = PlatterMotor::new(cfg.speed_preset);
    let event_loop = EventLoop::<WidgetEvent>::with_user_event().build().expect("event_loop");
    let proxy = event_loop.create_proxy();
    let now = Instant::now();

    let mut app = WidgetApp {
        t_start,
        cli,
        cfg,
        proxy,
        _mutex: mutex_guard,
        window: None,
        hwnd: None,
        tray: None,
        hud: None,
        renderer: None,
        smtc: None,
        smtc_state: SmtcSnapshot::default(),
        sessions: Vec::new(),
        smtc_palette: None,
        default_cover,
        default_palette,
        motor,
        tonearm: TonearmKinematics::default(),
        gravity: VirtualGravity::default(),
        local_playing: false,
        accum_time: 0.0,
        last_step: now,
        next_frame: now,
        first_frame_sent: false,
        modifiers: ModifiersState::empty(),
        cursor_pos: (0.0, 0.0),
        drag: DragState::default(),
        last_click: None,
        bench: BenchRunner::new(now),
        cycle_stage: 0,
    };
    event_loop.run_app(&mut app).expect("run_app");
}
