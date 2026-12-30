//! OS lifecycle event handlers and pure-English fatal error reporting (keeps `main.rs` lean).
//! - `TaskbarCreated` tray recreation (prevents click-through deadlock after Explorer restart).
//! - Mixed-DPI `ScaleFactorChanged` resizing with proportional drag re-anchoring.
//! - `WM_DISPLAYCHANGE` / `SPI_SETWORKAREA` off-screen window recovery onto primary monitor.
//! - `WM_POWERBROADCAST` suspend/resume render gating (zero DX12 submits while suspended).

use std::env;
use std::time::Instant;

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
use winit::event::InnerSizeWriter;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::bench_runner::emit;
use crate::config::reclamp_window_rect;
use crate::win32_shell::{apply_click_through_style, install_subclass, load_embedded_window_icons};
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
        let new_phys = ((self.cfg.size_logical as f64) * scale_factor)
            .round()
            .clamp(1.0, 4096.0) as u32;

        if self.drag.is_tracking() {
            if let Some(hwnd) = self.hwnd {
                let mut wr = RECT::default();
                let mut pt = POINT::default();
                let ok = unsafe { GetWindowRect(hwnd, &mut wr).is_ok() && GetCursorPos(&mut pt).is_ok() };
                if ok {
                    let old_phys = (wr.right - wr.left).max(1) as u32;
                    if let Some((nx, ny)) = self.drag.reanchor_for_resize(old_phys, new_phys, (pt.x, pt.y)) {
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

        let _ = inner_size_writer.request_inner_size(PhysicalSize::new(new_phys, new_phys));
        if let Some(ref mut r) = self.renderer {
            r.resize(new_phys, new_phys);
        }
        // Tray DPI always follows Shell_TrayWnd (primary taskbar), never widget monitor DPI.
        if let Some(ref mut tray) = self.tray {
            tray.refresh_theme_and_dpi();
        }
        self.draw_now();
        emit(&format!("SCALE_FACTOR_CHANGED scale={scale_factor:.3} phys={new_phys}"));
    }

    pub(crate) fn handle_display_changed(&mut self) {
        if let Some(ref mut h) = self.hud {
            h.hide_immediately();
        }
        if let Some(hwnd) = self.hwnd {
            let mut wr = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                let w = (wr.right - wr.left).max(1);
                let h = (wr.bottom - wr.top).max(1);
                if let Some((nx, ny)) = reclamp_window_rect(wr.left, wr.top, w, h) {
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
                    if !self.cli.bench_mode {
                        self.cfg.x = Some(nx);
                        self.cfg.y = Some(ny);
                        self.cfg.save();
                    }
                    emit(&format!("DISPLAY_RECLAMPED x={nx} y={ny}"));
                }
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let want_phys = ((self.cfg.size_logical as f32) * (dpi as f32 / 96.0)).round() as u32;
                if (w as u32).abs_diff(want_phys) > 1 {
                    if let Some(ref win) = self.window {
                        let _ = win.request_inner_size(PhysicalSize::new(want_phys, want_phys));
                    }
                    if let Some(ref mut r) = self.renderer {
                        r.resize(want_phys, want_phys);
                    }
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
            emit("POWER_SUSPENDED=true");
            self.sync_visibility();
        } else {
            let now = Instant::now();
            self.last_step = now;
            self.next_frame = now;
            emit("POWER_RESUMED=true");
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
}
