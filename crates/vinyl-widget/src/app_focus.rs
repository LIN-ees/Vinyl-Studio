//! Safe cross-process player focus/restore triggered when the user clicks the HUD title area.
//! - Stage 1 (`EnumWindows`): strictly filters out owned/tool/cloaked/tiny CEF/desktop-lyric windows.
//! - Stage 2: uses `IApplicationActivationManager::ActivateApplication` for safe UWP AUMIDs, or
//!   triggers single-instance tray restore for *running non-browser* players (e.g. `cloudmusic.exe`).
//! - NEVER uses `AttachThreadInput` and NEVER cold-launches browsers.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IApplicationActivationManager, ShellExecuteW, AO_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, SW_SHOWNORMAL, WS_EX_TOOLWINDOW,
};

use crate::media_source::{is_browser_source, is_safe_uwp_aumid, process_names_for_app_id};

const FOCUS_DEBOUNCE: Duration = Duration::from_millis(500);
static LAST_FOCUS_TS: Mutex<Option<Instant>> = Mutex::new(None);

fn pass_debounce() -> bool {
    let Ok(mut guard) = LAST_FOCUS_TS.lock() else { return false };
    let now = Instant::now();
    if let Some(prev) = *guard {
        if now.duration_since(prev) < FOCUS_DEBOUNCE {
            return false;
        }
    }
    *guard = Some(now);
    true
}

fn query_process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if ok && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}

fn basename_lower(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

struct EnumCtx {
    self_hwnd: isize,
    targets: Vec<String>,
    best_score: i64,
    best_hwnd: HWND,
    best_pid: u32,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);
    if hwnd.0 as isize == ctx.self_hwnd {
        return BOOL(1);
    }
    let visible = IsWindowVisible(hwnd).as_bool();
    let iconic = IsIconic(hwnd).as_bool();
    if !visible && !iconic {
        return BOOL(1);
    }
    // Exclude owned popups (e.g. NetEase floating desktop lyrics) and tool windows.
    if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.0.is_null()) {
        return BOOL(1);
    }
    if (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & (WS_EX_TOOLWINDOW.0 as isize)) != 0 {
        return BOOL(1);
    }
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        (&mut cloaked as *mut u32).cast(),
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rect);
    let w = (rect.right - rect.left).max(0) as i64;
    let h = (rect.bottom - rect.top).max(0) as i64;
    if !iconic && (w < 160 || h < 100) {
        return BOOL(1);
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Some(img_path) = query_process_image_path(pid) else {
        return BOOL(1);
    };
    let base = basename_lower(&img_path);
    if !ctx.targets.iter().any(|t| t == &base) {
        return BOOL(1);
    }

    let has_title = GetWindowTextLengthW(hwnd) > 0;
    let score = if has_title { 10_000_000 } else { 0 }
        + if visible && !iconic { 1_000_000 } else { 0 }
        + (w * h).min(900_000);
    if score > ctx.best_score {
        ctx.best_score = score;
        ctx.best_hwnd = hwnd;
        ctx.best_pid = pid;
    }
    BOOL(1)
}

fn find_running_process_path(targets: &[String]) -> Option<(u32, String)> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
                if targets.iter().any(|t| t == &name) {
                    if let Some(full) = query_process_image_path(entry.th32ProcessID) {
                        found = Some((entry.th32ProcessID, full));
                        break;
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Brings the active media player window to the foreground. Call BEFORE hiding the HUD window so
/// Win32 foreground activation rights from the user click remain valid.
pub fn activate_player_for_app_id(app_id: &str, self_hwnd: HWND) -> bool {
    let trimmed = app_id.trim();
    if trimmed.is_empty() || !pass_debounce() {
        return false;
    }
    let targets = process_names_for_app_id(trimmed);
    if !targets.is_empty() {
        let mut ctx = EnumCtx {
            self_hwnd: self_hwnd.0 as isize,
            targets: targets.clone(),
            best_score: -1,
            best_hwnd: HWND::default(),
            best_pid: 0,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_windows_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
            if !ctx.best_hwnd.0.is_null() {
                let _ = AllowSetForegroundWindow(ctx.best_pid);
                if IsIconic(ctx.best_hwnd).as_bool() {
                    let _ = ShowWindow(ctx.best_hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(ctx.best_hwnd);
                return true;
            }
        }
    }

    // Stage 2a: Safe UWP activation without spawning explorer.exe.
    if is_safe_uwp_aumid(trimmed) {
        unsafe {
            if let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(
                &ApplicationActivationManager,
                None,
                CLSCTX_LOCAL_SERVER,
            ) {
                if mgr
                    .ActivateApplication(&HSTRING::from(trimmed), None, AO_NONE)
                    .is_ok()
                {
                    return true;
                }
            }
        }
    }

    // Stage 2b: Single-instance tray wake for currently running *non-browser* desktop players.
    if !is_browser_source(trimmed) && !targets.is_empty() {
        if let Some((pid, exe_path)) = find_running_process_path(&targets) {
            let path_u16: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = AllowSetForegroundWindow(pid);
                let res = ShellExecuteW(
                    None,
                    w!("open"),
                    PCWSTR(path_u16.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
                return res.0 as isize > 32;
            }
        }
    }
    false
}
