#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_commands;
mod app_focus;
mod autostart;
mod bench_runner;
mod config;
mod cover_hd;
mod cover_http;
mod drag;
mod fullscreen_guard;
mod hotkey;
mod hud;
mod hud_glass;
mod hud_input;
mod hud_layout;
mod hud_render;
mod media_source;
mod os_events;
mod palette;
mod physics;
mod renderer;
mod shaders;
mod sleeve;
mod smtc;
mod studio_ipc;
#[cfg(test)]
mod tests;
mod tray_icon;
mod win32_shell;

use std::sync::Arc;
use std::time::{Duration, Instant};

use bench_runner::{
    attach_parent_console_if_cli, decode_default_cover_rgba, decode_default_sleeve_rgba, emit,
    parse_cli, run_render_audit, run_smtc_live_test, BenchRunner, CliOpts,
};
use config::{
    resolve_window_pos, FinishKind, WidgetConfig, MAX_LOGICAL_SIZE, MIN_LOGICAL_SIZE,
};
use drag::{DragEnd, DragPoll, DragState};
use fullscreen_guard::FullscreenGuard;
use hotkey::GlobalHotkey;
use hud::HudController;
use media_source::SessionSummary;
use palette::VinylPalette;
use physics::{PlatterMotor, TonearmKinematics, VirtualGravity};
use renderer::VinylRenderer;
use sleeve::{window_physical_dims, SleeveState};
use smtc::{spawn_smtc_thread, SmtcCommand, SmtcEvent, SmtcHandle, SmtcSnapshot};
use os_events::{configure_widget_window, show_fatal_error};
use win32_shell::{
    acquire_single_instance, init_dark_mode_menus, is_system_light_theme,
    show_context_menu, SingleInstanceGuard, TrayIcon, WM_APPBAR_NOTIFY_FWD, WM_CAPTURE_LOST,
    WM_CONFIG_SYNC_FWD, WM_DISPLAY_CHANGED, WM_FULLSCREEN_CHECK_FWD, WM_HUD_SEEK, WM_MENU_ACTION,
    WM_POWER_STATE, WM_TASKBAR_CREATED, WM_THEME_CHANGED,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::DefSubclassProc;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

enum WidgetEvent {
    Smtc(SmtcEvent),
    MenuCmd(usize),
    HudSeek(f32),
    CaptureLost,
    ConfigReload,
    ThemeChanged,
    TaskbarCreated,
    DisplayChanged,
    PowerState(bool),
    AppBarNotify(usize, isize),
    FullscreenCheck,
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
    let ev = match msg {
        WM_MENU_ACTION => Some(WidgetEvent::MenuCmd(wparam.0)),
        WM_CAPTURE_LOST => Some(WidgetEvent::CaptureLost),
        WM_CONFIG_SYNC_FWD => Some(WidgetEvent::ConfigReload),
        WM_THEME_CHANGED => Some(WidgetEvent::ThemeChanged),
        WM_TASKBAR_CREATED => Some(WidgetEvent::TaskbarCreated),
        WM_DISPLAY_CHANGED => Some(WidgetEvent::DisplayChanged),
        WM_POWER_STATE => Some(WidgetEvent::PowerState(wparam.0 != 0)),
        WM_APPBAR_NOTIFY_FWD => Some(WidgetEvent::AppBarNotify(wparam.0, lparam.0)),
        WM_FULLSCREEN_CHECK_FWD => Some(WidgetEvent::FullscreenCheck),
        WM_HUD_SEEK => Some(WidgetEvent::HudSeek((wparam.0 as f32 / 10_000.0).clamp(0.0, 1.0))),
        _ => None,
    };
    if let Some(e) = ev {
        if let Some(p) = MENU_PROXY.get() { let _ = p.send_event(e); }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

pub(crate) struct WidgetApp {
    t_start: Instant,
    pub(crate) cli: CliOpts,
    pub(crate) cfg: WidgetConfig,
    proxy: EventLoopProxy<WidgetEvent>,
    _mutex: Option<SingleInstanceGuard>,

    pub(crate) window: Option<Arc<Window>>,
    pub(crate) hwnd: Option<HWND>,
    pub(crate) tray: Option<TrayIcon>,
    pub(crate) hud: Option<HudController>,
    pub(crate) renderer: Option<VinylRenderer>,
    pub(crate) smtc: Option<SmtcHandle>,
    pub(crate) smtc_state: SmtcSnapshot,
    pub(crate) sessions: Vec<SessionSummary>,
    pub(crate) smtc_palette: Option<VinylPalette>,
    default_cover: (u32, Vec<u8>),
    default_sleeve: (u32, Vec<u8>),
    pub(crate) default_palette: VinylPalette,
    pub(crate) pending_swap: Option<(Option<(u32, Vec<u8>)>, VinylPalette, bool)>,
    pub(crate) sleeve_light_override: Option<bool>,

    pub(crate) motor: PlatterMotor,
    pub(crate) tonearm: TonearmKinematics,
    pub(crate) gravity: VirtualGravity,
    pub(crate) local_playing: bool,
    pub(crate) accum_time: f32,
    pub(crate) last_step: Instant,
    pub(crate) next_frame: Instant,
    first_frame_sent: bool,

    modifiers: ModifiersState,
    cursor_pos: (f64, f64),
    drag: DragState,
    last_click: Option<(Instant, (f64, f64))>,

    pub(crate) bench: BenchRunner,
    pub(crate) resize_hud_resume: Option<Instant>,
    pub(crate) seek_lock_until: Option<Instant>,
    pub(crate) seek_lock_epoch_ms: u64,
    pub(crate) system_suspended: bool,
    pub(crate) user_hidden: bool,
    pub(crate) auto_hidden_fullscreen: bool,
    pub(crate) currently_visible: bool,
    pub(crate) fs_guard: Option<FullscreenGuard>,
    pub(crate) hotkey: Option<GlobalHotkey>,
    pub(crate) cycle_stage: u8,
    pub(crate) sleeve: SleeveState,
    pub(crate) last_rgn_key: Option<(i32, i32, u32, bool)>,
}

impl WidgetApp {
    pub(crate) fn draw_now(&mut self) {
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
            if self.cfg.plinth.is_sleeve() { self.refresh_sleeve_flip(None); }
            let mut wr = windows::Win32::Foundation::RECT::default();
            let (wx, wy) = match self.hwnd {
                Some(h) if unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(h, &mut wr) }.is_ok() => (wr.left, wr.top),
                _ => (x, y),
            };
            self.save_canonical_window_pos(wx, wy);
        }
        end.was_drag
    }
    pub(crate) fn cancel_drag(&mut self, release_os_capture: bool) -> bool {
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
}

impl ApplicationHandler<WidgetEvent> for WidgetApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let sys_dpi = unsafe { GetDpiForSystem() }.max(96);
        let eff_logical = self.cli.logical_size_override.unwrap_or(self.cfg.size_logical);
        let (phys_w, phys_h) = if let Some(s) = self.cli.bench_phys_size {
            (s, s)
        } else {
            window_physical_dims(eff_logical, sys_dpi, self.cfg.plinth.is_sleeve())
        };
        let (x, y) = if let Some(pos) = self.cli.bench_pos {
            pos
        } else if self.cli.bench_mode {
            (40, 40)
        } else {
            resolve_window_pos(&self.cfg, phys_w as i32, phys_h as i32)
        };

        let attrs = WindowAttributes::default()
            .with_title(studio_ipc::WIDGET_WND_TITLE)
            .with_inner_size(PhysicalSize::new(phys_w, phys_h))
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
        let silent = self.is_cli_silent();
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                show_fatal_error("Vinyl Studio", &format!("Failed to create window: {e}"), silent);
                event_loop.exit();
                return;
            }
        };
        let (hwnd, ex_after) = match configure_widget_window(
            &window,
            self.cfg.always_on_top,
            self.cfg.click_through_locked,
            self.cli.bench_mode,
            Some(menu_forward_subclass),
        ) {
            Ok(pair) => pair,
            Err(err) => {
                show_fatal_error("Vinyl Studio", &err, silent);
                event_loop.exit();
                return;
            }
        };
        let has_no_redir = true;

        let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        emit(&format!("WIDGET_READY hwnd=0x{:X} pid={}", hwnd.0 as usize, std::process::id()));
        emit(&format!(
            "HOST_INFO pid={} dpi={} scale={:.3} phys={}x{} logical={} finish={:?} plinth={:?}",
            std::process::id(), win_dpi, win_dpi as f64 / 96.0, phys_w, phys_h,
            self.cfg.size_logical, self.cfg.finish, self.cfg.plinth
        ));

        let mut renderer = match VinylRenderer::new_windowed(
            window.clone(),
            phys_w,
            phys_h,
            self.cfg.finish,
            self.cfg.plinth,
            self.default_cover.0,
            &self.default_cover.1,
            self.default_palette,
        ) {
            Ok(r) => r,
            Err(err) => {
                show_fatal_error("Vinyl Studio — Graphics Error", &err, silent);
                event_loop.exit();
                return;
            }
        };
        renderer.set_default_sleeve_art(self.default_sleeve.0, &self.default_sleeve.1);
        emit(&format!(
            "SURFACE_INFO exstyle=0x{ex_after:X} no_redirection_bitmap={has_no_redir} swapchain_kind=DxgiFromVisual format={:?} alpha_mode={:?} cover_fmt=Rgba8Unorm adapter={}",
            renderer.surface_format, renderer.alpha_mode, renderer.adapter_name
        ));

        let no_bg = self.cli.bench_mode
            || self.cli.hud_preview.is_some()
            || self.cli.hud_cycle_test
            || self.cli.sleeve_phase.is_some();
        let tray = if !no_bg { Some(TrayIcon::new(hwnd, "Vinyl Studio")) } else { None };
        let fs_guard = if !no_bg { Some(FullscreenGuard::install(hwnd)) } else { None };
        let hotkey = if !no_bg {
            Some(GlobalHotkey::register(hwnd, self.cfg.toggle_hotkey.as_deref()))
        } else {
            None
        };
        let _ = MENU_PROXY.set(self.proxy.clone());
        let smtc = if !no_bg {
            let p = self.proxy.clone();
            Some(spawn_smtc_thread(
                self.cfg.pinned_source.clone(),
                self.cfg.ignored_sources.clone(),
                self.cfg.fetch_hd_cover,
                self.cli.dump_smtc_cover.clone(),
                move |ev| {
                    let _ = p.send_event(WidgetEvent::Smtc(ev));
                },
            ))
        } else {
            None
        };

        let hud_ctrl = HudController::new(
            hwnd,
            self.cfg.always_on_top,
            is_system_light_theme(),
            self.cfg.show_hover_hud,
            self.layout_mode(),
        );

        self.window = Some(window);
        self.hwnd = Some(hwnd);
        self.tray = tray;
        self.fs_guard = fs_guard;
        self.hotkey = hotkey;
        self.hud = Some(hud_ctrl);
        self.renderer = Some(renderer);
        self.smtc = smtc;
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        self.bench = BenchRunner::new(self.last_step);

        self.init_cli_modes();
        if self.cfg.plinth.is_sleeve() && self.cli.hud_preview.is_none() && self.cli.sleeve_phase.is_none() {
            self.sleeve.snap(self.is_effectively_playing());
            self.refresh_sleeve_flip(None);
        }
        self.sync_sleeve_window_rgn(true);

        if self.cfg.auto_hide_fullscreen {
            if let Some(ref g) = self.fs_guard {
                self.auto_hidden_fullscreen = g.is_fullscreen_now();
            }
        }
        self.sync_shell_state();
        self.sync_visibility();
        if self.currently_visible {
            self.draw_now();
        }
        if self.cli.cold_only {
            self.shutdown_os_guards();
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WidgetEvent) {
        match event {
            WidgetEvent::Smtc(SmtcEvent::State(mut snap)) => {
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
                    if !eff_play { self.flush_pending_cover_swap(); }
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
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data, snap.timeline_updated_ms); }
            }
            WidgetEvent::Smtc(SmtcEvent::CoverRgba { size, rgba, palette }) => {
                self.last_step = Instant::now();
                self.next_frame = self.last_step;
                if self.cfg.plinth.is_sleeve() && self.sleeve.is_swapping() {
                    self.pending_swap = Some((Some((size, rgba)), palette, false));
                } else {
                    self.smtc_palette = Some(palette);
                    if let Some(ref mut r) = self.renderer { r.set_cover_and_palette(size, &rgba, palette); }
                }
                if self.currently_visible { self.draw_now(); }
                let hud_data = self.build_hud_data();
                let ts = self.smtc_state.timeline_updated_ms;
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data, ts); }
            }
            WidgetEvent::Smtc(SmtcEvent::CoverHdUpgrade { size, rgba }) => {
                self.last_step = Instant::now();
                self.next_frame = self.last_step;
                if self.cfg.plinth.is_sleeve() && self.pending_swap.is_some() {
                    if let Some((ref mut cov, _, ref mut is_def)) = self.pending_swap {
                        *cov = Some((size, rgba));
                        *is_def = false;
                    }
                } else {
                    if let Some(ref mut r) = self.renderer { r.upgrade_cover_in_place(size, &rgba); }
                    if self.currently_visible { self.draw_now(); }
                }
            }
            WidgetEvent::Smtc(SmtcEvent::CoverFallbackDefault) => {
                self.last_step = Instant::now();
                self.next_frame = self.last_step;
                if self.cfg.plinth.is_sleeve() && self.sleeve.is_swapping() {
                    self.pending_swap = Some((None, self.default_palette, true));
                } else {
                    self.smtc_palette = None;
                    if let Some(ref mut r) = self.renderer {
                        r.set_cover_and_palette_ex(self.default_cover.0, &self.default_cover.1, self.default_palette, false);
                    }
                }
                if self.currently_visible { self.draw_now(); }
                let hud_data = self.build_hud_data();
                let ts = self.smtc_state.timeline_updated_ms;
                if let Some(ref mut h) = self.hud { h.update_data_if_visible(hud_data, ts); }
            }
            WidgetEvent::HudSeek(pct) => {
                if self.smtc_state.has_session && self.smtc_state.can_seek && self.smtc_state.end_sec > 0.0 {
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
            WidgetEvent::Smtc(SmtcEvent::SessionsList(list)) => {
                self.sessions = list;
                self.sync_shell_state();
            }
            WidgetEvent::MenuCmd(cmd) => self.handle_menu_cmd(cmd, event_loop),
            WidgetEvent::CaptureLost => { self.cancel_drag(false); }
            WidgetEvent::ConfigReload => { self.apply_synced_config(); }
            WidgetEvent::ThemeChanged => {
                if let Some(ref mut h) = self.hud { h.sync_theme(is_system_light_theme()); }
                if let Some(ref mut tray) = self.tray { tray.refresh_theme_and_dpi(); }
            }
            WidgetEvent::TaskbarCreated => self.handle_taskbar_created(),
            WidgetEvent::DisplayChanged => self.handle_display_changed(),
            WidgetEvent::PowerState(suspended) => self.handle_power_state(suspended),
            WidgetEvent::AppBarNotify(wp, lp) => {
                if let Some(ref mut g) = self.fs_guard {
                    if let Some(is_fs) = g.on_appbar_notify(wp, lp) {
                        self.auto_hidden_fullscreen = self.cfg.auto_hide_fullscreen && is_fs;
                        self.sync_visibility();
                    }
                }
            }
            WidgetEvent::FullscreenCheck => {
                if let Some(ref mut g) = self.fs_guard {
                    let is_fs = g.on_foreground_changed();
                    self.auto_hidden_fullscreen = self.cfg.auto_hide_fullscreen && is_fs;
                    self.sync_visibility();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.shutdown_os_guards();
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
            WindowEvent::ScaleFactorChanged { scale_factor, inner_size_writer } => {
                self.handle_scale_factor_changed(scale_factor, inner_size_writer);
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
                        if self.is_cursor_on_exposed_sleeve_disc() {
                            self.last_click = None;
                            self.toggle_play();
                        } else {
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

        if self.poll_cli_modes(event_loop, now) {
            return;
        }

        if self.drag.is_tracking() { self.poll_drag(); }
        if let Some(resume_at) = self.resize_hud_resume {
            if now >= resume_at {
                self.resize_hud_resume = None;
                if !self.cfg.click_through_locked && !self.drag.is_tracking() {
                    if let Some(hwnd) = self.hwnd {
                        use windows::Win32::Foundation::{POINT, RECT};
                        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
                        let mut pt = POINT::default();
                        let mut wr = RECT::default();
                        let inside = unsafe {
                            GetCursorPos(&mut pt).is_ok()
                                && GetWindowRect(hwnd, &mut wr).is_ok()
                                && pt.x >= wr.left
                                && pt.x < wr.right
                                && pt.y >= wr.top
                                && pt.y < wr.bottom
                        };
                        if inside {
                            let hud_data = self.build_hud_data();
                            if let Some(ref mut h) = self.hud {
                                h.on_widget_hover(hud_data);
                            }
                        }
                    }
                }
            }
        }
        self.tick_animation(now);
        let drag_wake = self.drag.is_tracking().then(|| now + Duration::from_millis(8));
        let mut next_wake: Option<Instant> = drag_wake;
        if self.is_animating() {
            next_wake = Some(next_wake.map_or(self.next_frame, |w| w.min(self.next_frame)));
        }
        if let Some(rw) = self.resize_hud_resume {
            next_wake = Some(next_wake.map_or(rw, |w| w.min(rw)));
        }
        if let Some(dl) = next_wake {
            event_loop.set_control_flow(ControlFlow::WaitUntil(dl));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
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
    let default_sleeve = decode_default_sleeve_rgba();
    let default_palette = VinylRenderer::default_palette_for_cover(&default_cover.1, default_cover.0);

    if let Some(ref dir) = cli.render_audit_dir {
        run_render_audit(dir, &default_cover, &default_sleeve);
        return;
    }
    if let Some(ref args) = cli.hd_cover_probe {
        let code = cover_hd::probe_hd_cover_sync(&args.0, &args.1, &args.2, &args.3, &args.4);
        if code != 0 { std::process::exit(code); }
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
        default_sleeve,
        default_palette,
        pending_swap: None,
        sleeve_light_override: None,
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
        resize_hud_resume: None,
        seek_lock_until: None,
        seek_lock_epoch_ms: 0,
        system_suspended: false,
        user_hidden: false,
        auto_hidden_fullscreen: false,
        currently_visible: true,
        fs_guard: None,
        hotkey: None,
        cycle_stage: 0,
        sleeve: SleeveState::default(),
        last_rgn_key: None,
    };
    event_loop.run_app(&mut app).expect("run_app");
}
