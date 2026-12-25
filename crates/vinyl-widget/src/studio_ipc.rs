//! Zero-WebView2 Win32 IPC helpers for launching, focusing, and syncing the isolated
//! `vinyl-studio-host.exe` subprocess via `RegisterWindowMessageW` + atomic `widget.json`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MessageBoxW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    ShowWindow, MB_ICONERROR, MB_OK, SW_RESTORE,
};

use crate::bench_runner::emit;

pub const WIDGET_WND_TITLE: &str = "VinylStudioWidgetWnd";
pub const STUDIO_WND_CLASS: &str = "VinylStudioHostWnd";
pub const SYNC_MSG_NAME: &str = "VinylStudio_ConfigSync_v1";

static SYNC_MSG_ID: OnceLock<u32> = OnceLock::new();

pub fn sync_message_id() -> u32 {
    *SYNC_MSG_ID.get_or_init(|| {
        let name = HSTRING::from(SYNC_MSG_NAME);
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    })
}

fn show_error_box(title: &str, body: &str) {
    emit(&format!("STUDIO_ERROR title={title:?} body={body:?}"));
    if std::env::var_os("VINYL_STUDIO_NO_MSGBOX").is_some() {
        return;
    }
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

/// Notify the Studio subprocess (if open) that `widget.json` was updated by the widget.
pub fn notify_studio_config_changed() {
    let cls = HSTRING::from(STUDIO_WND_CLASS);
    if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), None) } {
        if !hwnd.is_invalid() {
            let pid = unsafe { GetCurrentProcessId() };
            let _ = unsafe {
                PostMessageW(Some(hwnd), sync_message_id(), WPARAM(pid as usize), LPARAM(0))
            };
        }
    }
}

fn resolve_studio_host_exe() -> Option<PathBuf> {
    if let Some(ov) = std::env::var_os("VINYL_STUDIO_HOST_EXE") {
        if !ov.is_empty() {
            let p = PathBuf::from(ov);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("vinyl-studio-host.exe");
            if sibling.is_file() {
                return Some(sibling);
            }
            // Dev layout: crates/vinyl-widget/target/release/ -> crates/vinyl-studio-host/target/...
            if let Some(crates_dir) = dir.parent().and_then(|d| d.parent()).and_then(|d| d.parent())
            {
                for profile in ["release", "debug"] {
                    let cand = crates_dir
                        .join("vinyl-studio-host")
                        .join("target")
                        .join(profile)
                        .join("vinyl-studio-host.exe");
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

/// Single-instance focus or on-demand detached launch of `vinyl-studio-host.exe`.
pub fn open_or_focus_studio() {
    let cls = HSTRING::from(STUDIO_WND_CLASS);
    if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), None) } {
        if !hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            emit("STUDIO_LAUNCH action=focused");
            return;
        }
    }

    let Some(exe) = resolve_studio_host_exe() else {
        emit("STUDIO_LAUNCH action=missing");
        show_error_box(
            "Vinyl Studio",
            "Could not find vinyl-studio-host.exe.\nPlace it next to vinyl-widget.exe or build crates/vinyl-studio-host in release mode.",
        );
        return;
    };

    let mut cmd = Command::new(&exe);
    match cmd.spawn() {
        Ok(child) => {
            emit(&format!("STUDIO_LAUNCH action=spawned pid={}", child.id()));
        }
        Err(e) => {
            emit(&format!("STUDIO_LAUNCH action=spawn_err err={e}"));
            show_error_box(
                "Vinyl Studio",
                &format!("Failed to launch vinyl-studio-host.exe:\n{}\n\nError: {e}", exe.display()),
            );
        }
    }
}
