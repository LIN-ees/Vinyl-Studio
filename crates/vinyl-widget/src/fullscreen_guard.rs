//! Event-driven fullscreen game, F11 video, and presentation-mode auto-sleep guard.
//! - Uses `SHAppBarMessage(ABM_NEW)` (without `ABM_SETPOS` -> zero screen reservation) to receive
//!   `ABN_FULLSCREENAPP` even for borderless Chrome/Edge F11 video where QUNS may remain normal.
//! - Uses `SetWinEventHook(WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` on the UI thread (zero
//!   DLL injection / anti-cheat safe) to catch foreground changes and recover from stale states.
//! - Cleans up BOTH `UnhookWinEvent` and `ABM_REMOVE` deterministically on exit/Drop.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, SHQueryUserNotificationState, ABM_NEW, ABM_REMOVE, ABN_FULLSCREENAPP,
    APPBARDATA, QUERY_USER_NOTIFICATION_STATE, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, PostMessageW,
    GWL_STYLE, WM_APP, WS_CAPTION,
};

pub const WM_APPBAR_CALLBACK: u32 = WM_APP + 10;
pub const WM_FULLSCREEN_CHECK: u32 = WM_APP + 11;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

static GUARD_HWND: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread_id: u32,
    _event_time: u32,
) {
    let raw = GUARD_HWND.load(Ordering::Acquire);
    if raw != 0 {
        let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_FULLSCREEN_CHECK, WPARAM(0), LPARAM(0));
    }
}

/// Pure helper: maps Windows `QUERY_USER_NOTIFICATION_STATE` to fullscreen/busy suppression.
/// Note: intentionally does NOT fire on windowed screen sharing in Zoom/Teams/Discord.
pub fn is_quns_fullscreen(state: QUERY_USER_NOTIFICATION_STATE) -> bool {
    matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_BUSY | QUNS_PRESENTATION_MODE)
}

/// Pure state combiner: OR union so `ABN_FULLSCREENAPP(TRUE)` is never vetoed by `QUNS` lag or
/// borderless F11 video. On foreground changes:
/// - If the newly focused window genuinely covers a monitor (excluding desktop/shell/own/maximized
///   windows), re-activates suppression so clicking back into a borderless game on Monitor 1 hides
///   the widget even without Explorer re-sending `ABN_FULLSCREENAPP(TRUE)`.
/// - Otherwise if `QUNS` is also clear, clears stale `appbar_fs` so the widget never gets stuck.
pub fn compute_fullscreen_state(
    appbar_fs: bool,
    quns_fs: bool,
    fg_covers_monitor: bool,
    from_fg_event: bool,
) -> (bool, bool) {
    let next_appbar = if from_fg_event {
        if fg_covers_monitor {
            true
        } else if !quns_fs {
            false
        } else {
            appbar_fs
        }
    } else {
        appbar_fs
    };
    (next_appbar, next_appbar || quns_fs)
}

fn query_quns_fullscreen() -> bool {
    unsafe {
        SHQueryUserNotificationState()
            .map(is_quns_fullscreen)
            .unwrap_or(false)
    }
}

fn foreground_covers_monitor(own_hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid()
            || fg == own_hwnd
            || fg == GetDesktopWindow()
            || fg == GetShellWindow()
            || !IsWindowVisible(fg).as_bool()
            || IsIconic(fg).as_bool()
        {
            return false;
        }
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == std::process::id() {
            return false;
        }
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        if IsZoomed(fg).as_bool() && (style & WS_CAPTION.0) == WS_CAPTION.0 {
            return false;
        }
        let mut cls_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        wr.left <= m.left + 2
            && wr.top <= m.top + 2
            && wr.right >= m.right - 2
            && wr.bottom >= m.bottom - 2
    }
}

fn register_appbar(hwnd: HWND) -> bool {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APPBAR_CALLBACK,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_NEW, &mut abd) != 0 }
}

fn remove_appbar(hwnd: HWND) {
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    };
    unsafe {
        let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
    }
}

pub struct FullscreenGuard {
    hwnd: HWND,
    appbar_registered: bool,
    hook: HWINEVENTHOOK,
    appbar_fullscreen: bool,
}

impl FullscreenGuard {
    pub fn install(hwnd: HWND) -> Self {
        GUARD_HWND.store(hwnd.0 as usize, Ordering::Release);
        let appbar_registered = register_appbar(hwnd);
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        Self {
            hwnd,
            appbar_registered,
            hook,
            appbar_fullscreen: false,
        }
    }

    pub fn re_register_appbar(&mut self) {
        if self.appbar_registered {
            remove_appbar(self.hwnd);
        }
        self.appbar_registered = register_appbar(self.hwnd);
        self.appbar_fullscreen = false;
    }

    pub fn on_appbar_notify(&mut self, wparam: usize, lparam: isize) -> Option<bool> {
        if wparam as u32 == ABN_FULLSCREENAPP {
            self.appbar_fullscreen = lparam != 0;
            let quns = query_quns_fullscreen();
            let (next_ab, is_fs) = compute_fullscreen_state(self.appbar_fullscreen, quns, false, false);
            self.appbar_fullscreen = next_ab;
            return Some(is_fs);
        }
        None
    }

    pub fn on_foreground_changed(&mut self) -> bool {
        let quns = query_quns_fullscreen();
        let fg_cov = foreground_covers_monitor(self.hwnd);
        let (next_ab, is_fs) = compute_fullscreen_state(self.appbar_fullscreen, quns, fg_cov, true);
        self.appbar_fullscreen = next_ab;
        is_fs
    }

    pub fn is_fullscreen_now(&self) -> bool {
        self.appbar_fullscreen || query_quns_fullscreen()
    }

    pub fn cleanup(&mut self) {
        if !self.hook.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.hook);
            }
            self.hook = HWINEVENTHOOK::default();
        }
        if self.appbar_registered {
            remove_appbar(self.hwnd);
            self.appbar_registered = false;
        }
        GUARD_HWND.store(0, Ordering::Release);
    }
}

impl Drop for FullscreenGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}
