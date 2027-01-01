//! OS lifecycle event handlers and pure-English fatal error reporting (keeps `main.rs` lean).
//! - `TaskbarCreated` tray recreation (prevents click-through deadlock after Explorer restart).
//! - Mixed-DPI `ScaleFactorChanged` resizing with proportional drag re-anchoring.
//! - `WM_DISPLAYCHANGE` / `SPI_SETWORKAREA` off-screen window recovery onto primary monitor.
//! - `WM_POWERBROADCAST` suspend/resume render gating (zero DX12 submits while suspended).

use std::env;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowLongPtrW, GetWindowRect, MessageBoxW, SendMessageW, SetWindowLongPtrW,
    SetWindowPos, GWL_EXSTYLE, ICON_BIG, ICON_SMALL, MB_ICONERROR, MB_OK, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_SETICON, WS_EX_APPWINDOW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, InnerSizeWriter, MouseButton, MouseScrollDelta};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::bench_runner::emit;
use crate::config::{
    reclamp_sleeve_window_rect, reclamp_window_rect, FinishKind, MAX_LOGICAL_SIZE,
    MIN_LOGICAL_SIZE,
};
use crate::physics::desired_frame_interval;
use crate::sleeve::SwapAction;
use crate::win32_shell::{
    apply_click_through_style, install_subclass, load_embedded_window_icons, set_hit_test_state,
    show_context_menu,
};
use crate::WidgetApp;

/// Extracts the Win32 `HWND`, applies embedded multi-size icons, configures borderless
/// DirectComposition ex-styles, and validates `WS_EX_NOREDIRECTIONBITMAP` without panicking.
pub(crate) fn configure_widget_window(
    window: &Window,
    always_on_top: bool,
    click_through_locked: bool,
    bench_mode: bool,
    subclass_proc: windows::Win32::UI::Shell::SUBCLASSPROC,
) -> Result<(HWND, isize), String> {
    let wh = window
        .window_handle()
        .map_err(|e| format!("Failed to read window handle: {e}"))?;
    let hwnd = match wh.as_raw() {
        RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
        other => return Err(format!("Unsupported window handle: {other:?}")),
    };
    let (ico_sm, ico_bg) = load_embedded_window_icons();
    unsafe {
        if !ico_sm.is_invalid() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(ico_sm.0 as isize)),
            );
        }
        if !ico_bg.is_invalid() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(ICON_BIG as usize)),
                Some(LPARAM(ico_bg.0 as isize)),
            );
        }
    }
    let ex_after = unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = (ex & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_TOOLWINDOW.0 as isize)
            | if always_on_top { WS_EX_TOPMOST.0 as isize } else { 0 };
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
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, subclass_proc, 2, 0);
        GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
    };
    if (ex_after & (WS_EX_NOREDIRECTIONBITMAP.0 as isize)) == 0 {
        return Err(format!("WS_EX_NOREDIRECTIONBITMAP missing (exstyle=0x{ex_after:X})"));
    }
    apply_click_through_style(hwnd, click_through_locked && !bench_mode);
    Ok((hwnd, ex_after))
}

/// Logs a fatal startup error and displays a concise, pure-English actionable `MessageBoxW`
/// unless running in CLI/bench/test mode or with `VINYL_STUDIO_NO_MSGBOX=1`.
pub fn show_fatal_error(title: &str, detail: &str, suppress_msgbox: bool) {
    emit(&format!("FATAL_ERROR title={title:?} detail={detail:?}"));
    if suppress_msgbox || env::var_os("VINYL_STUDIO_NO_MSGBOX").is_some() {
        return;
    }
    let body = format!(
        "Vinyl Studio requires Windows 10/11 with DirectX 12 and DirectComposition support \
         (unavailable in basic RDP or software-only sessions).\n\nTechnical details:\n{detail}"
    );
    let title_w = HSTRING::from(title);
    let body_w = HSTRING::from(body);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

impl WidgetApp {
    pub(crate) fn is_cli_silent(&self) -> bool {
        self.cli.bench_mode
            || self.cli.cold_only
            || self.cli.hud_preview.is_some()
            || self.cli.hud_cycle_test
            || self.cli.render_audit_dir.is_some()
            || self.cli.smtc_live_test
    }

    pub(crate) fn handle_scale_factor_changed(
        &mut self,
        scale_factor: f64,
        mut inner_size_writer: InnerSizeWriter,
    ) {
        if let Some(ref mut h) = self.hud {
            if h.is_visible() || self.resize_hud_resume.is_some() {
                h.hide_immediately();
                self.resize_hud_resume = Some(Instant::now() + std::time::Duration::from_millis(250));
            }
        }
        let dpi_u = (scale_factor * 96.0).round().clamp(96.0, 480.0) as u32;
        if self.cfg.plinth.is_sleeve() && self.sleeve.is_animating() {
            self.sleeve.snap_to_target();
            self.flush_pending_cover_swap();
        }
        let (new_w, new_h) = crate::sleeve::window_physical_dims(self.cfg.size_logical, dpi_u, self.cfg.plinth.is_sleeve());

        if self.drag.is_tracking() {
            if let Some(hwnd) = self.hwnd {
                let mut wr = RECT::default();
                let mut pt = POINT::default();
                let ok = unsafe { GetWindowRect(hwnd, &mut wr).is_ok() && GetCursorPos(&mut pt).is_ok() };
                if ok {
                    let old_phys = (wr.right - wr.left).max(1) as u32;
                    if let Some((nx, ny)) = self.drag.reanchor_for_resize(old_phys, new_w, (pt.x, pt.y)) {
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                nx,
                                ny,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            }
        }

        let _ = inner_size_writer.request_inner_size(PhysicalSize::new(new_w, new_h));
        if let Some(ref mut r) = self.renderer {
            r.resize(new_w, new_h);
        }
        self.sync_sleeve_window_rgn(true);
        // Tray DPI always follows Shell_TrayWnd (primary taskbar), never widget monitor DPI.
        if let Some(ref mut tray) = self.tray {
            tray.refresh_theme_and_dpi();
        }
        self.draw_now();
        emit(&format!("SCALE_FACTOR_CHANGED scale={scale_factor:.3} phys={new_w}x{new_h}"));
    }

    pub(crate) fn handle_display_changed(&mut self) {
        if let Some(ref mut h) = self.hud {
            h.on_display_or_resume();
        }
        if let Some(hwnd) = self.hwnd {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                let w = (wr.right - wr.left).max(1);
                let h = (wr.bottom - wr.top).max(1);
                let reclamped = if self.cfg.plinth.is_sleeve() {
                    reclamp_sleeve_window_rect(wr.left, wr.top, w, h, self.sleeve.flipped)
                } else {
                    reclamp_window_rect(wr.left, wr.top, w, h)
                };
                if let Some((nx, ny)) = reclamped {
                    unsafe {
                        let _ = SetWindowPos(hwnd, None, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    self.save_canonical_window_pos(nx, ny);
                    emit(&format!("DISPLAY_RECLAMPED x={nx} y={ny}"));
                }
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let (want_w, want_h) = crate::sleeve::window_physical_dims(self.cfg.size_logical, dpi, self.cfg.plinth.is_sleeve());
                if (w as u32).abs_diff(want_w) > 1 || (h as u32).abs_diff(want_h) > 1 {
                    if let Some(ref win) = self.window {
                        let _ = win.request_inner_size(PhysicalSize::new(want_w, want_h));
                    }
                    if let Some(ref mut r) = self.renderer {
                        r.resize(want_w, want_h);
                    }
                    self.sync_sleeve_window_rgn(true);
                }
            }
        }
        if let Some(ref mut tray) = self.tray {
            tray.refresh_theme_and_dpi();
        }
        self.draw_now();
    }

    pub(crate) fn handle_power_state(&mut self, suspended: bool) {
        self.system_suspended = suspended;
        if suspended {
            if self.cfg.plinth.is_sleeve() && self.sleeve.is_animating() {
                self.sleeve.snap_to_target();
                self.flush_pending_cover_swap();
                self.sync_sleeve_window_rgn(true);
            }
            emit("POWER_SUSPENDED=true");
            self.sync_visibility();
        } else {
            let now = Instant::now();
            self.last_step = now;
            self.next_frame = now;
            emit("POWER_RESUMED=true");
            if let Some(ref mut h) = self.hud {
                h.on_display_or_resume();
            }
            self.sync_visibility();
            if self.currently_visible {
                self.handle_display_changed();
            }
        }
    }

    pub(crate) fn handle_taskbar_created(&mut self) {
        if let Some(ref mut tray) = self.tray {
            tray.recreate();
        }
        if let Some(ref mut g) = self.fs_guard {
            g.re_register_appbar();
        }
    }

    pub(crate) fn handle_mouse_input(&mut self, state: ElementState, button: MouseButton) {
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                if let Some(hwnd) = self.hwnd {
                    self.drag.on_left_down(hwnd);
                }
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
                if let Some(ref mut h) = self.hud {
                    h.hide_immediately();
                }
                if let Some(hwnd) = self.hwnd {
                    show_context_menu(hwnd);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn handle_mouse_wheel(&mut self, delta: MouseScrollDelta) {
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

    pub(crate) fn poll_resize_hud_resume(&mut self, now: Instant) {
        if let Some(resume_at) = self.resize_hud_resume {
            if now >= resume_at {
                self.resize_hud_resume = None;
                if !self.cfg.click_through_locked && !self.drag.is_tracking() {
                    if let Some(hwnd) = self.hwnd {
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
    }

    pub(crate) fn tick_animation(&mut self, now: Instant) {
        if !self.is_animating() || now < self.next_frame {
            return;
        }
        let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
        self.last_step = now;
        self.accum_time += dt;
        self.motor.step(dt);
        self.tonearm.step(dt);
        if self.cfg.finish == FinishKind::Liquid {
            self.gravity.step(dt, self.motor.visual_omega);
        }
        let mut sleeve_busy = false;
        if self.cfg.plinth.is_sleeve() {
            let swap_act = self.sleeve.step(dt);
            if matches!(swap_act, SwapAction::StartSleeveCrossfade | SwapAction::Both) {
                if let Some((ref cov_opt, _pal, is_def)) = self.pending_swap {
                    if let Some(ref mut r) = self.renderer {
                        match (is_def, cov_opt) {
                            (true, _) => r.start_sleeve_only_crossfade(0, &[], true),
                            (false, Some((sz, rgba))) => r.start_sleeve_only_crossfade(*sz, rgba, false),
                            _ => {}
                        }
                    }
                }
            }
            if matches!(swap_act, SwapAction::CommitDiscCover | SwapAction::Both) {
                self.flush_pending_cover_swap();
            }
            self.sync_sleeve_hit_and_renderer();
            if !self.sleeve.is_animating() { self.sync_sleeve_window_rgn(false); }
            sleeve_busy = self.sleeve.is_animating();
        }
        let hover_busy = self.drop.step_hover(dt);
        let crossfading = if let Some(ref mut r) = self.renderer {
            r.step_crossfade(dt);
            r.is_crossfading()
        } else { false };
        set_hit_test_state(
            self.tonearm.display_angle(self.motor.theta),
            self.cfg.click_through_locked,
            self.cfg.plinth.has_plinth(),
        );
        self.draw_now();
        let step = if crossfading || sleeve_busy || hover_busy {
            std::time::Duration::from_nanos(16_666_667)
        } else {
            desired_frame_interval(
                self.cfg.speed_preset, self.cfg.finish, self.motor.is_steady_speed(),
                self.tonearm.is_tracking(), self.gravity.should_step_fluid(), self.cfg.adaptive_30fps,
            )
        };
        self.next_frame += step;
        if self.next_frame < now { self.next_frame = now + step; }
    }
}
