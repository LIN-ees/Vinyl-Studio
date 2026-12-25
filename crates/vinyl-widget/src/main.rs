#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod physics;
mod renderer;
mod shaders;
mod smtc;
mod win32_shell;

use std::env;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use config::{
    resolve_window_pos, FinishKind, SpeedPreset, WidgetConfig, MAX_LOGICAL_SIZE, MIN_LOGICAL_SIZE,
};
use physics::{angle_for_progress, PlatterMotor, TonearmKinematics};
use renderer::VinylRenderer;
use smtc::{crop_cover_square_rgba, spawn_smtc_thread, SmtcCommand, SmtcEvent, SmtcHandle, SmtcSnapshot};
use win32_shell::{
    acquire_single_instance, apply_click_through_style, init_dark_mode_menus, install_subclass,
    set_hit_test_state, set_menu_state, show_context_menu, MenuState, SingleInstanceGuard,
    TrayIcon, CMD_FINISH_CLASSIC, CMD_FINISH_HOLO, CMD_NEXT, CMD_OPEN_STUDIO, CMD_PLAY_PAUSE,
    CMD_PREV, CMD_QUIT, CMD_SIZE_200, CMD_SIZE_260, CMD_SIZE_360, CMD_SPEED_12, CMD_SPEED_33,
    CMD_SPEED_6, CMD_TOGGLE_LOCK, CMD_TOGGLE_TOPMOST, WM_MENU_ACTION,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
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
use winit::keyboard::ModifiersState;
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

const DEFAULT_PRISM_PNG: &[u8] = include_bytes!("../assets/default_cover_prism.png");

fn decode_default_cover_rgba() -> (u32, Vec<u8>) {
    let img = image::load_from_memory(DEFAULT_PRISM_PNG).expect("embedded PRISM PNG");
    crop_cover_square_rgba(&img, 512)
}

fn attach_parent_console_if_cli() {
    if env::args().len() <= 1 {
        return;
    }
    unsafe {
        let already_redirected = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(h) if !h.is_invalid() => GetFileType(h) != FILE_TYPE_UNKNOWN,
            _ => false,
        };
        if !already_redirected {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn emit(line: &str) {
    println!("{line}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

enum WidgetEvent {
    Smtc(SmtcEvent),
    MenuCmd(usize),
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
        if let Some(p) = MENU_PROXY.get() {
            let _ = p.send_event(WidgetEvent::MenuCmd(wparam.0));
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

struct CliOpts {
    render_audit_dir: Option<PathBuf>,
    smtc_live_test: bool,
    dump_smtc_cover: Option<PathBuf>,
    bench_mode: bool,
    bench_phys_size: Option<u32>,
    bench_pos: Option<(i32, i32)>,
    bench_finish: Option<FinishKind>,
    bench_spin60_sec: u64,
    bench_spin30_sec: u64,
    bench_idle_sec: u64,
    cold_only: bool,
}

fn parse_cli() -> CliOpts {
    let mut opts = CliOpts {
        render_audit_dir: None,
        smtc_live_test: false,
        dump_smtc_cover: None,
        bench_mode: false,
        bench_phys_size: None,
        bench_pos: None,
        bench_finish: None,
        bench_spin60_sec: 20,
        bench_spin30_sec: 0,
        bench_idle_sec: 20,
        cold_only: false,
    };
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--render-audit" => opts.render_audit_dir = it.next().map(PathBuf::from),
            "--smtc-live-test" => opts.smtc_live_test = true,
            "--dump-smtc-cover" => opts.dump_smtc_cover = it.next().map(PathBuf::from),
            "--bench-mode" => opts.bench_mode = true,
            "--cold-only" => opts.cold_only = true,
            "--phys-size" => opts.bench_phys_size = it.next().and_then(|v| v.parse().ok()),
            "--pos" => {
                if let (Some(xs), Some(ys)) = (it.next(), it.next()) {
                    if let (Ok(x), Ok(y)) = (xs.parse::<i32>(), ys.parse::<i32>()) {
                        opts.bench_pos = Some((x, y));
                    }
                }
            }
            "--spin60" => opts.bench_spin60_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--spin30" => opts.bench_spin30_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--idle" => opts.bench_idle_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--finish" => {
                opts.bench_finish = match it.next().as_deref() {
                    Some("classic") => Some(FinishKind::Classic),
                    Some("holo") => Some(FinishKind::Holo),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    opts
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BenchStage {
    Spin60,
    Spin30,
    Idle,
    Done,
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
    renderer: Option<VinylRenderer>,
    smtc: Option<SmtcHandle>,
    smtc_state: SmtcSnapshot,
    default_cover: (u32, Vec<u8>),

    motor: PlatterMotor,
    tonearm: TonearmKinematics,
    local_playing: bool,
    accum_time: f32,
    last_step: Instant,
    next_frame: Instant,
    first_frame_sent: bool,

    // Pointer interaction (HTCLIENT + 4px drag threshold)
    modifiers: ModifiersState,
    cursor_pos: (f64, f64),
    left_down_pos: Option<(f64, f64)>,
    drag_started: bool,
    last_click: Option<(Instant, (f64, f64))>,

    // Bench state
    bench_stage: BenchStage,
    bench_stage_start: Instant,
    bench_frames: u64,
}

impl WidgetApp {
    fn is_effectively_playing(&self) -> bool {
        if self.cli.bench_mode {
            return matches!(self.bench_stage, BenchStage::Spin60 | BenchStage::Spin30);
        }
        if self.smtc_state.has_session {
            self.smtc_state.is_playing
        } else {
            self.local_playing
        }
    }

    fn sync_shell_state(&self) {
        let locked = self.cfg.click_through_locked;
        set_hit_test_state(self.tonearm.display_angle(self.motor.theta), locked);
        set_menu_state(MenuState {
            is_playing: self.is_effectively_playing(),
            has_session: self.smtc_state.has_session,
            can_toggle: self.smtc_state.can_toggle,
            can_prev: self.smtc_state.can_prev,
            can_next: self.smtc_state.can_next,
            finish: self.cfg.finish,
            speed: self.cfg.speed_preset,
            size_logical: self.cfg.size_logical,
            always_on_top: self.cfg.always_on_top,
            click_through_locked: locked,
        });
        if let Some(ref tray) = self.tray {
            let prefix = if locked { "[Locked] " } else { "" };
            let tip = if self.smtc_state.has_session && !self.smtc_state.title.is_empty() {
                if self.smtc_state.artist.is_empty() {
                    format!("{prefix}Vinyl Studio — {}", self.smtc_state.title)
                } else {
                    format!(
                        "{prefix}Vinyl Studio — {} - {}",
                        self.smtc_state.title, self.smtc_state.artist
                    )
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

    fn resize_logical(&mut self, next_logical: u32) {
        let clamped = next_logical.clamp(MIN_LOGICAL_SIZE, MAX_LOGICAL_SIZE);
        if clamped == self.cfg.size_logical {
            return;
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
        if let Some(ref mut r) = self.renderer {
            let arm_disp = self.tonearm.display_angle(self.motor.theta);
            if r.render_frame(
                self.motor.theta,
                self.motor.visual_omega,
                arm_disp,
                self.tonearm.lift_height,
                self.accum_time,
            ) {
                self.bench_frames += 1;
                if !self.first_frame_sent {
                    self.first_frame_sent = true;
                    let ff_ms = self.t_start.elapsed().as_secs_f64() * 1000.0;
                    emit(&format!(
                        "STARTUP_TIMING adapter_ms={:.2} device_ms={:.2} pipeline_ms={:.2} bake_ms={:.2} first_frame_ms={:.2} adapter={}",
                        r.timing.adapter_ms,
                        r.timing.device_ms,
                        r.timing.pipeline_ms,
                        r.timing.bake_ms,
                        ff_ms,
                        r.adapter_name
                    ));
                }
            }
        }
    }

    fn handle_menu_cmd(&mut self, cmd: usize, event_loop: &ActiveEventLoop) {
        match cmd {
            CMD_PLAY_PAUSE => self.toggle_play(),
            CMD_PREV => {
                if let Some(ref smtc) = self.smtc {
                    smtc.send(SmtcCommand::Previous);
                }
            }
            CMD_NEXT => {
                if let Some(ref smtc) = self.smtc {
                    smtc.send(SmtcCommand::Next);
                }
            }
            CMD_FINISH_CLASSIC => {
                self.cfg.finish = FinishKind::Classic;
                if let Some(ref mut r) = self.renderer {
                    r.set_finish(FinishKind::Classic);
                }
                self.draw_now();
                self.cfg.save();
            }
            CMD_FINISH_HOLO => {
                self.cfg.finish = FinishKind::Holo;
                if let Some(ref mut r) = self.renderer {
                    r.set_finish(FinishKind::Holo);
                }
                self.draw_now();
                self.cfg.save();
            }
            CMD_SPEED_6 => {
                self.cfg.speed_preset = SpeedPreset::Ambient;
                self.motor.set_preset(SpeedPreset::Ambient);
                self.cfg.save();
            }
            CMD_SPEED_12 => {
                self.cfg.speed_preset = SpeedPreset::Gentle;
                self.motor.set_preset(SpeedPreset::Gentle);
                self.cfg.save();
            }
            CMD_SPEED_33 => {
                self.cfg.speed_preset = SpeedPreset::Realistic;
                self.motor.set_preset(SpeedPreset::Realistic);
                self.cfg.save();
            }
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
                self.cfg.save();
            }
            CMD_TOGGLE_LOCK => {
                self.cfg.click_through_locked = !self.cfg.click_through_locked;
                if let Some(hwnd) = self.hwnd {
                    apply_click_through_style(hwnd, self.cfg.click_through_locked);
                }
                self.cfg.save();
            }
            CMD_OPEN_STUDIO => {
                emit("OPEN_STUDIO_PLACEHOLDER (Cut 3 will launch on-demand WebView2)");
            }
            CMD_QUIT => {
                if let Some(ref smtc) = self.smtc {
                    smtc.send(SmtcCommand::Shutdown);
                }
                event_loop.exit();
            }
            _ => {}
        }
        self.sync_shell_state();
    }

    fn is_animating(&self) -> bool {
        if self.cli.bench_mode {
            return matches!(self.bench_stage, BenchStage::Spin60 | BenchStage::Spin30);
        }
        self.is_effectively_playing() || !self.motor.is_settled() || !self.tonearm.is_settled()
    }
}

impl ApplicationHandler<WidgetEvent> for WidgetApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let sys_dpi = unsafe { GetDpiForSystem() }.max(96);
        let phys_size = self.cli.bench_phys_size.unwrap_or_else(|| {
            ((self.cfg.size_logical as f32) * (sys_dpi as f32 / 96.0)).round() as u32
        });
        let (x, y) = if self.cli.bench_mode {
            self.cli.bench_pos.unwrap_or((40, 40))
        } else {
            resolve_window_pos(&self.cfg, phys_size as i32, phys_size as i32)
        };

        // CRITICAL: WS_EX_NOREDIRECTIONBITMAP MUST be passed at CreateWindowExW time via winit!
        // Windows silently ignores setting WS_EX_NOREDIRECTIONBITMAP post-creation via SetWindowLongPtrW.
        let attrs = WindowAttributes::default()
            .with_title("Vinyl Studio")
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
                | if self.cfg.always_on_top {
                    WS_EX_TOPMOST.0 as isize
                } else {
                    0
                };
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
        assert!(
            has_no_redir,
            "WS_EX_NOREDIRECTIONBITMAP missing after CreateWindowExW (exstyle=0x{ex_after:X})"
        );
        apply_click_through_style(hwnd, self.cfg.click_through_locked && !self.cli.bench_mode);

        let win_dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        emit(&format!(
            "HOST_INFO pid={} dpi={} scale={:.3} phys={}x{} logical={} finish={:?}",
            std::process::id(),
            win_dpi,
            win_dpi as f64 / 96.0,
            phys_size,
            phys_size,
            self.cfg.size_logical,
            self.cfg.finish
        ));

        let renderer = VinylRenderer::new_windowed(
            window.clone(),
            phys_size,
            phys_size,
            self.cfg.finish,
            self.default_cover.0,
            &self.default_cover.1,
        );
        emit(&format!(
            "SURFACE_INFO exstyle=0x{ex_after:X} no_redirection_bitmap={has_no_redir} swapchain_kind=DxgiFromVisual format={:?} alpha_mode={:?} cover_fmt=Rgba8Unorm adapter={}",
            renderer.surface_format,
            renderer.alpha_mode,
            renderer.adapter_name
        ));

        let tray = if !self.cli.bench_mode {
            Some(TrayIcon::new(hwnd, "Vinyl Studio"))
        } else {
            None
        };

        let _ = MENU_PROXY.set(self.proxy.clone());
        let smtc = if !self.cli.bench_mode {
            let p = self.proxy.clone();
            Some(spawn_smtc_thread(
                self.cfg.ignored_sources.clone(),
                self.cli.dump_smtc_cover.clone(),
                move |ev| {
                    let _ = p.send_event(WidgetEvent::Smtc(ev));
                },
            ))
        } else {
            None
        };

        self.window = Some(window);
        self.hwnd = Some(hwnd);
        self.tray = tray;
        self.renderer = Some(renderer);
        self.smtc = smtc;
        self.last_step = Instant::now();
        self.next_frame = self.last_step;
        self.bench_stage = BenchStage::Spin60;
        self.bench_stage_start = self.last_step;
        self.bench_frames = 0;

        if self.cli.bench_mode {
            self.motor.is_powered = true;
            self.tonearm.command_play(0.34);
            emit("STAGE_START=spin60");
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
            }
            WidgetEvent::Smtc(SmtcEvent::CoverRgba { size, rgba }) => {
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_rgba(size, &rgba);
                }
                self.draw_now();
            }
            WidgetEvent::Smtc(SmtcEvent::CoverFallbackDefault) => {
                if let Some(ref mut r) = self.renderer {
                    r.set_cover_rgba(self.default_cover.0, &self.default_cover.1);
                }
                self.draw_now();
            }
            WidgetEvent::MenuCmd(cmd) => {
                self.handle_menu_cmd(cmd, event_loop);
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
                // Direct synchronous reconfigure (no 60ms debounce flicker on discrete Ctrl+Wheel!)
                if let Some(ref mut r) = self.renderer {
                    r.resize(new_size.width, new_size.height);
                }
                self.draw_now();
            }
            WindowEvent::Moved(pos) => {
                if !self.cli.bench_mode {
                    self.cfg.x = Some(pos.x);
                    self.cfg.y = Some(pos.y);
                    self.cfg.save();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = (position.x, position.y);
                if let Some((sx, sy)) = self.left_down_pos {
                    if !self.drag_started && (position.x - sx).hypot(position.y - sy) > 4.0 {
                        self.drag_started = true;
                        self.left_down_pos = None;
                        if let Some(ref w) = self.window {
                            let _ = w.drag_window();
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => {
                    self.left_down_pos = Some(self.cursor_pos);
                    self.drag_started = false;
                }
                (MouseButton::Left, ElementState::Released) => {
                    let was_drag = self.drag_started;
                    self.left_down_pos = None;
                    self.drag_started = false;
                    if !was_drag {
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
            WindowEvent::RedrawRequested => {
                self.draw_now();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_none() || self.cli.cold_only {
            return;
        }
        let now = Instant::now();

        if self.cli.bench_mode {
            match self.bench_stage {
                BenchStage::Spin60 => {
                    let el = now.duration_since(self.bench_stage_start);
                    if el >= Duration::from_secs(self.cli.bench_spin60_sec) {
                        let fps = self.bench_frames as f64 / el.as_secs_f64();
                        emit(&format!("FPS:spin60:{fps:.2}:FRAMES={}", self.bench_frames));
                        emit("STAGE_END=spin60");
                        self.bench_stage_start = now;
                        self.bench_frames = 0;
                        self.last_step = now;
                        self.next_frame = now;
                        if self.cli.bench_spin30_sec > 0 {
                            self.bench_stage = BenchStage::Spin30;
                            emit("STAGE_START=spin30");
                            event_loop.set_control_flow(ControlFlow::WaitUntil(now));
                        } else {
                            self.bench_stage = BenchStage::Idle;
                            emit("STAGE_START=idle");
                            event_loop.set_control_flow(ControlFlow::WaitUntil(
                                now + Duration::from_secs(self.cli.bench_idle_sec),
                            ));
                        }
                        return;
                    }
                    if now >= self.next_frame {
                        let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                        self.last_step = now;
                        self.accum_time += dt;
                        self.motor.step(dt);
                        self.tonearm.step(dt);
                        self.draw_now();
                        self.next_frame += Duration::from_nanos(16_666_667);
                        if self.next_frame < now {
                            self.next_frame = now + Duration::from_nanos(16_666_667);
                        }
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                }
                BenchStage::Spin30 => {
                    let el = now.duration_since(self.bench_stage_start);
                    if el >= Duration::from_secs(self.cli.bench_spin30_sec) {
                        let fps = self.bench_frames as f64 / el.as_secs_f64();
                        emit(&format!("FPS:spin30:{fps:.2}:FRAMES={}", self.bench_frames));
                        emit("STAGE_END=spin30");
                        self.bench_stage = BenchStage::Idle;
                        self.bench_stage_start = now;
                        self.bench_frames = 0;
                        emit("STAGE_START=idle");
                        event_loop.set_control_flow(ControlFlow::WaitUntil(
                            now + Duration::from_secs(self.cli.bench_idle_sec),
                        ));
                        return;
                    }
                    if now >= self.next_frame {
                        let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                        self.last_step = now;
                        self.accum_time += dt;
                        self.motor.step(dt);
                        self.tonearm.step(dt);
                        self.draw_now();
                        self.next_frame += Duration::from_nanos(33_333_333);
                        if self.next_frame < now {
                            self.next_frame = now + Duration::from_nanos(33_333_333);
                        }
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                }
                BenchStage::Idle => {
                    let el = now.duration_since(self.bench_stage_start);
                    if el >= Duration::from_secs(self.cli.bench_idle_sec) {
                        emit(&format!("FPS:idle:0.00:FRAMES={}", self.bench_frames));
                        emit("STAGE_END=idle");
                        self.bench_stage = BenchStage::Done;
                        event_loop.exit();
                    } else {
                        event_loop.set_control_flow(ControlFlow::WaitUntil(
                            self.bench_stage_start + Duration::from_secs(self.cli.bench_idle_sec),
                        ));
                    }
                }
                BenchStage::Done => event_loop.exit(),
            }
            return;
        }

        if self.is_animating() {
            if now >= self.next_frame {
                let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                self.last_step = now;
                self.accum_time += dt;
                self.motor.step(dt);
                self.tonearm.step(dt);
                set_hit_test_state(
                    self.tonearm.display_angle(self.motor.theta),
                    self.cfg.click_through_locked,
                );
                self.draw_now();
                self.next_frame += Duration::from_nanos(16_666_667);
                if self.next_frame < now {
                    self.next_frame = now + Duration::from_nanos(16_666_667);
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
        } else {
            // True zero-Hz sleep woken exclusively by EventLoopProxy SMTC events or user input!
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn run_smtc_live_test(dump_cover: Option<PathBuf>) {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel::<SmtcEvent>();
    let handle = spawn_smtc_thread(Vec::new(), dump_cover, move |ev| {
        let _ = tx.send(ev);
    });
    let t0 = Instant::now();
    let mut initial_state: Option<SmtcSnapshot> = None;
    let mut saw_cover = false;
    while t0.elapsed() < Duration::from_secs(4) {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
            match ev {
                SmtcEvent::State(s) => {
                    emit(&format!(
                        "[+{:.0}ms] STATE app={} playing={} title={:?} artist={:?} prog={:.3} end={:.2}s toggle={} next={} prev={}",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        s.app_id, s.is_playing, s.title, s.artist, s.progress, s.end_sec,
                        s.can_toggle, s.can_next, s.can_prev
                    ));
                    initial_state = Some(s);
                }
                SmtcEvent::CoverRgba { size, rgba } => {
                    emit(&format!(
                        "[+{:.0}ms] COVER_RGBA size={size} bytes={}",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        rgba.len()
                    ));
                    saw_cover = true;
                }
                SmtcEvent::CoverFallbackDefault => emit("COVER_FALLBACK_DEFAULT"),
            }
        }
        if initial_state.is_some() && saw_cover {
            break;
        }
    }

    // Non-destructive bidirectional round-trip test: toggle -> wait state flip -> toggle back!
    if let Some(ref st) = initial_state {
        if st.has_session && st.can_toggle {
            let start_playing = st.is_playing;
            emit(&format!("BIDIR_TEST start_playing={start_playing} sending toggle #1..."));
            let t1 = Instant::now();
            handle.send(SmtcCommand::TogglePlayPause);
            let mut flipped = false;
            while t1.elapsed() < Duration::from_secs(4) {
                if let Ok(SmtcEvent::State(s)) = rx.recv_timeout(Duration::from_millis(100)) {
                    if s.is_playing != start_playing {
                        emit(&format!(
                            "BIDIR_FLIP_1 ok=true playing={} event_latency_ms={:.2}",
                            s.is_playing,
                            t1.elapsed().as_secs_f64() * 1000.0
                        ));
                        flipped = true;
                        break;
                    }
                }
            }
            if !flipped {
                emit("BIDIR_FLIP_1 ok=false (timeout 4s)");
            }
            std::thread::sleep(Duration::from_millis(600));
            emit("BIDIR_TEST sending toggle #2 to restore original playback state...");
            let t2 = Instant::now();
            handle.send(SmtcCommand::TogglePlayPause);
            let mut restored = false;
            while t2.elapsed() < Duration::from_secs(4) {
                if let Ok(SmtcEvent::State(s)) = rx.recv_timeout(Duration::from_millis(100)) {
                    if s.is_playing == start_playing {
                        emit(&format!(
                            "BIDIR_RESTORE ok=true playing={} event_latency_ms={:.2}",
                            s.is_playing,
                            t2.elapsed().as_secs_f64() * 1000.0
                        ));
                        restored = true;
                        break;
                    }
                }
            }
            if !restored {
                emit("BIDIR_RESTORE ok=false (timeout 4s)");
            }
        }
    }
    handle.send(SmtcCommand::Shutdown);
    std::thread::sleep(Duration::from_millis(100));
}

fn main() {
    attach_parent_console_if_cli();
    let t_start = Instant::now();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let cli = parse_cli();
    let default_cover = decode_default_cover_rgba();

    if let Some(ref dir) = cli.render_audit_dir {
        let mut r = VinylRenderer::new_headless(FinishKind::Classic, default_cover.0, &default_cover.1);
        let arm_ang = angle_for_progress(0.34);
        let c_path = dir.join("cut22a_wgpu_classic.png");
        let h_path = dir.join("cut22a_wgpu_holo.png");
        let (cc, ce, cm, cb) = r.render_audit_png(FinishKind::Classic, 0.42, arm_ang, 0.0, &c_path);
        let (hc, he, hm, hb) = r.render_audit_png(FinishKind::Holo, 0.0, arm_ang, 0.0, &h_path);
        emit(&format!(
            "RENDER_AUDIT adapter={} classic_corners_ok={cc} classic_edges_ok={ce} classic_borders_max_alpha={cb} classic_center_ok={cm} holo_corners_ok={hc} holo_edges_ok={he} holo_borders_max_alpha={hb} holo_center_ok={hm}",
            r.adapter_name
        ));
        if !cc || !ce || !cm || !hc || !he || !hm {
            std::process::exit(1);
        }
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

    // CRITICAL: Must enable uxtheme AllowDark (#135) BEFORE creating ANY window!
    init_dark_mode_menus();

    let mut cfg = if cli.bench_mode {
        WidgetConfig::default()
    } else {
        WidgetConfig::load()
    };
    if let Some(f) = cli.bench_finish {
        cfg.finish = f;
    }

    let motor = PlatterMotor::new(cfg.speed_preset);
    let event_loop = EventLoop::<WidgetEvent>::with_user_event()
        .build()
        .expect("event_loop");
    let proxy = event_loop.create_proxy();

    let mut app = WidgetApp {
        t_start,
        cli,
        cfg,
        proxy,
        _mutex: mutex_guard,
        window: None,
        hwnd: None,
        tray: None,
        renderer: None,
        smtc: None,
        smtc_state: SmtcSnapshot::default(),
        default_cover,
        motor,
        tonearm: TonearmKinematics::default(),
        local_playing: false,
        accum_time: 0.0,
        last_step: Instant::now(),
        next_frame: Instant::now(),
        first_frame_sent: false,
        modifiers: ModifiersState::empty(),
        cursor_pos: (0.0, 0.0),
        left_down_pos: None,
        drag_started: false,
        last_click: None,
        bench_stage: BenchStage::Spin60,
        bench_stage_start: Instant::now(),
        bench_frames: 0,
    };
    event_loop.run_app(&mut app).expect("run_app");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{angle_for_radius, stylus_pos_for_angle, GROOVE_INNER, GROOVE_OUTER, SMTC_NO_DURATION_PROGRESS};
    use crate::smtc::fnv1a_64;
    use crate::win32_shell::truncate_utf16_safe;

    #[test]
    fn tonearm_law_of_cosines_round_trip() {
        for i in 0..=20 {
            let r = GROOVE_INNER + (i as f32 / 20.0) * (GROOVE_OUTER - GROOVE_INNER);
            let a = angle_for_radius(r);
            let (_, _, rr) = stylus_pos_for_angle(a);
            assert!((rr - r).abs() < 1e-4, "r mismatch: {rr} vs {r}");
        }
    }

    #[test]
    fn hit_test_joint_disc_and_tonearm() {
        assert!(physics::hit_test_ndc(0.0, 0.0, 0.05));
        assert!(physics::hit_test_ndc(0.78, 0.0, 0.05));
        assert!(physics::hit_test_ndc(0.765, 0.585, 0.05)); // pivot outside disc
        assert!(physics::hit_test_ndc(0.775, 0.76, 0.05)); // counterweight outside disc
        assert!(!physics::hit_test_ndc(-0.96, 0.96, 0.05));
        assert!(!physics::hit_test_ndc(-0.96, -0.96, 0.05));
    }

    #[test]
    fn smtc_progress_handles_no_duration_and_stale_ts() {
        assert_eq!(physics::compute_smtc_progress(true, 0.0, 0.0, -1.0), SMTC_NO_DURATION_PROGRESS);
        assert_eq!(physics::compute_smtc_progress(true, 10.0, 100.0, -1.0), 0.10);
        assert!((physics::compute_smtc_progress(true, 10.0, 100.0, 15.0) - 0.25).abs() < 1e-5);
        assert!((physics::compute_smtc_progress(false, 10.0, 100.0, 15.0) - 0.10).abs() < 1e-5);
        assert_eq!(physics::compute_smtc_progress(true, 95.0, 100.0, 30.0), 1.0);
    }

    #[test]
    fn utf16_tooltip_truncation_preserves_surrogate_pairs() {
        let short = truncate_utf16_safe("Vinyl Studio — ☾ - 沙皮", 127);
        assert_eq!(*short.last().unwrap(), 0);
        let with_emoji = format!("{}🎵🎵🎵🎵", "A".repeat(122));
        let trunc = truncate_utf16_safe(&with_emoji, 127);
        assert!(trunc.len() <= 128);
        assert_eq!(*trunc.last().unwrap(), 0);
        // Must decode cleanly as valid UTF-16 without unpaired surrogates
        assert!(String::from_utf16(&trunc[..trunc.len() - 1]).is_ok());
    }

    #[test]
    fn cover_center_square_crop_handles_16_by_9() {
        let mut wide = image::RgbaImage::new(320, 180);
        // Paint center square green, left/right wings red
        for y in 0..180 {
            for x in 0..320 {
                let p = if x >= 70 && x < 250 {
                    image::Rgba([0, 220, 40, 255])
                } else {
                    image::Rgba([220, 0, 0, 255])
                };
                wide.put_pixel(x, y, p);
            }
        }
        let dyn_img = image::DynamicImage::ImageRgba8(wide);
        let (out_size, out) = crop_cover_square_rgba(&dyn_img, 64);
        assert_eq!(out_size, 64);
        assert_eq!(out.len(), 64 * 64 * 4);
        // Left edge of cropped 1:1 square should be green (NOT red wings!)
        assert!(out[1] > 180 && out[0] < 40);
        assert_ne!(fnv1a_64(b"abc"), fnv1a_64(b"abd"));
    }

    #[test]
    fn cover_downscale_only_preserves_small_and_caps_large() {
        let small = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            135,
            135,
            image::Rgba([40, 80, 160, 255]),
        ));
        let (small_sz, small_rgba) = crop_cover_square_rgba(&small, 512);
        assert_eq!(small_sz, 135);
        assert_eq!(small_rgba.len(), 135 * 135 * 4);

        let mut wide = image::RgbaImage::new(1920, 1080);
        for y in 0..1080 {
            for x in 0..1920 {
                let p = if x >= 420 && x < 1500 {
                    image::Rgba([10, 200, 30, 255])
                } else {
                    image::Rgba([220, 10, 10, 255])
                };
                wide.put_pixel(x, y, p);
            }
        }
        let (lg_sz, lg_rgba) = crop_cover_square_rgba(&image::DynamicImage::ImageRgba8(wide), 512);
        assert_eq!(lg_sz, 512);
        assert_eq!(lg_rgba.len(), 512 * 512 * 4);
        assert!(lg_rgba[1] > 180 && lg_rgba[0] < 40);
    }

    #[test]
    fn mip_chain_dimensions_match_npot_and_pot() {
        let npot = vec![128u8; 135 * 135 * 4];
        let npot_dims: Vec<u32> = renderer::generate_rgba_mip_chain(135, &npot)
            .into_iter()
            .map(|(sz, _)| sz)
            .collect();
        assert_eq!(npot_dims, vec![135, 67, 33, 16, 8, 4, 2, 1]);

        let pot = vec![64u8; 512 * 512 * 4];
        let pot_dims: Vec<u32> = renderer::generate_rgba_mip_chain(512, &pot)
            .into_iter()
            .map(|(sz, _)| sz)
            .collect();
        assert_eq!(pot_dims.len(), 10);
        assert_eq!(*pot_dims.first().unwrap(), 512);
        assert_eq!(*pot_dims.last().unwrap(), 1);
    }
}
