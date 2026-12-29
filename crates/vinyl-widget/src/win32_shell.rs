//! Win32 desktop widget chrome helpers:
//! - Single-instance named Mutex (`Local\VinylStudioWidget`)
//! - uxtheme.dll ordinals #135 (AllowDark) called BEFORE window creation + #136 (FlushMenuThemes)
//! - WM_SETTINGCHANGE (ImmersiveColorSet) live theme refresh
//! - System tray icon with UTF-16 surrogate-pair-safe tooltip truncation
//! - Zero-latency native Win32 popup menu with SetForegroundWindow / WM_NULL guard

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Shell::{
    DefSubclassProc, SetWindowSubclass, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, PostMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, TrackPopupMenuEx, GWL_EXSTYLE, HICON, HTCLIENT, HTTRANSPARENT, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_NCHITTEST, WM_NULL, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WS_EX_TRANSPARENT,
};

use crate::config::{FinishKind, PlinthKind, SpeedPreset};
use crate::media_source::{are_all_browsers_blocked, friendly_source_name, is_ignored, SessionSummary};
use crate::physics::hit_test_ndc;

pub const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
pub const WM_MENU_ACTION: u32 = WM_APP + 2;
pub const WM_CAPTURE_LOST: u32 = WM_APP + 3;
pub const WM_CONFIG_SYNC_FWD: u32 = WM_APP + 4;
pub const WM_THEME_CHANGED: u32 = WM_APP + 5;
pub const WM_HUD_SEEK: u32 = WM_APP + 6;

// Menu command IDs
pub const CMD_PLAY_PAUSE: usize = 101;
pub const CMD_PREV: usize = 102;
pub const CMD_NEXT: usize = 103;
pub const CMD_FINISH_CLASSIC: usize = 201;
pub const CMD_FINISH_LIQUID: usize = 202;
pub const CMD_FINISH_HOLO: usize = 203;
pub const CMD_FINISH_PEARL: usize = 204;
pub const CMD_PLINTH_NONE: usize = 251;
pub const CMD_PLINTH_ALUMINUM: usize = 252;
pub const CMD_PLINTH_WALNUT: usize = 253;
pub const CMD_PLINTH_ACRYLIC: usize = 254;
pub const CMD_SPEED_6: usize = 301;
pub const CMD_SPEED_12: usize = 302;
pub const CMD_SPEED_33: usize = 303;
pub const CMD_SIZE_200: usize = 401;
pub const CMD_SIZE_260: usize = 402;
pub const CMD_SIZE_360: usize = 403;
pub const CMD_TOGGLE_TOPMOST: usize = 501;
pub const CMD_TOGGLE_LOCK: usize = 502;
pub const CMD_OPEN_STUDIO: usize = 503;
pub const CMD_TOGGLE_AUTOSTART: usize = 504;
pub const CMD_TOGGLE_HOVER_HUD: usize = 505;
pub const CMD_TOGGLE_DYNAMIC_ACCENT: usize = 506;
pub const CMD_QUIT: usize = 599;
pub const CMD_SRC_AUTO: usize = 600;
pub const CMD_SRC_BLOCK_BROWSERS: usize = 601;
pub const CMD_SRC_IGNORE_CURRENT: usize = 602;
pub const CMD_SRC_CLEAR_BLOCKED: usize = 603;
pub const CMD_SRC_PIN_BASE: usize = 620;
pub const CMD_SRC_PIN_MAX: usize = 640;
pub const CMD_SRC_UNBLOCK_BASE: usize = 650;
pub const CMD_SRC_UNBLOCK_MAX: usize = 690;

// Shared atomic snapshot read safely inside WM_NCHITTEST subclass callback
static ARM_ANGLE_BITS: AtomicU32 = AtomicU32::new(0);
static CLICK_THROUGH_LOCKED: AtomicBool = AtomicBool::new(false);
static HAS_PLINTH: AtomicBool = AtomicBool::new(false);

pub fn set_hit_test_state(arm_angle: f32, locked: bool, has_plinth: bool) {
    ARM_ANGLE_BITS.store(arm_angle.to_bits(), Ordering::Relaxed);
    CLICK_THROUGH_LOCKED.store(locked, Ordering::Relaxed);
    HAS_PLINTH.store(has_plinth, Ordering::Relaxed);
}

#[derive(Clone)]
pub struct MenuState {
    pub is_playing: bool,
    pub has_session: bool,
    pub can_toggle: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub finish: FinishKind,
    pub plinth: PlinthKind,
    pub speed: SpeedPreset,
    pub size_logical: u32,
    pub always_on_top: bool,
    pub click_through_locked: bool,
    pub autostart: bool,
    pub show_hover_hud: bool,
    pub hud_dynamic_accent: bool,
    pub active_app_id: String,
    pub pinned_source: Option<String>,
    pub ignored_sources: Vec<String>,
    pub sessions: Vec<SessionSummary>,
}

static MENU_STATE_PTR: std::sync::Mutex<Option<MenuState>> = std::sync::Mutex::new(None);
pub fn set_menu_state(state: MenuState) {
    if let Ok(mut guard) = MENU_STATE_PTR.lock() {
        *guard = Some(state);
    }
}

pub struct SingleInstanceGuard(#[allow(dead_code)] HANDLE);

pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    unsafe {
        let h = CreateMutexW(None, true, w!("Local\\VinylStudioWidget")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(SingleInstanceGuard(h))
    }
}

/// Enable Windows 11 adaptive dark/light native popup menus. MUST be called BEFORE creating windows!
pub fn init_dark_mode_menus() {
    type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemesFn = unsafe extern "system" fn();
    unsafe {
        if let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) {
            if let Some(f) = GetProcAddress(lib, PCSTR(135usize as *const u8)) {
                let func: SetPreferredAppModeFn = std::mem::transmute(f);
                func(1); // AllowDark (follows Windows light/dark theme!)
            }
            if let Some(f) = GetProcAddress(lib, PCSTR(136usize as *const u8)) {
                let func: FlushMenuThemesFn = std::mem::transmute(f);
                func();
            }
        }
    }
}

pub fn flush_menu_themes() {
    type FlushMenuThemesFn = unsafe extern "system" fn();
    unsafe {
        if let Ok(lib) = LoadLibraryW(w!("uxtheme.dll")) {
            if let Some(f) = GetProcAddress(lib, PCSTR(136usize as *const u8)) {
                let func: FlushMenuThemesFn = std::mem::transmute(f);
                func();
            }
        }
    }
}

/// Reads Windows app light/dark preference (`AppsUseLightTheme == 1`). Defaults to dark (`false`).
pub fn is_system_light_theme() -> bool {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
        REG_DWORD, REG_VALUE_TYPE,
    };
    let mut hkey = HKEY::default();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            Some(0),
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if rc != ERROR_SUCCESS {
        return false;
    }
    let mut val: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let mut kind = REG_VALUE_TYPE::default();
    let q_rc = unsafe {
        RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            Some(&mut kind),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    q_rc == ERROR_SUCCESS && kind == REG_DWORD && val == 1
}

/// Safely truncate a Rust UTF-8 string to fit within `max_utf16_units` UTF-16 code units
/// without splitting surrogate pairs (e.g., emojis / CJK supplementary planes).
pub fn truncate_utf16_safe(s: &str, max_utf16_units: usize) -> Vec<u16> {
    let total_units: usize = s.chars().map(|c| c.len_utf16()).sum();
    if total_units <= max_utf16_units {
        let mut out: Vec<u16> = s.encode_utf16().collect();
        out.push(0);
        return out;
    }
    let budget = max_utf16_units.saturating_sub(3);
    let mut used = 0usize;
    let mut out = Vec::with_capacity(max_utf16_units + 1);
    for ch in s.chars() {
        let need = ch.len_utf16();
        if used + need > budget {
            break;
        }
        let mut tmp = [0u16; 2];
        out.extend_from_slice(ch.encode_utf16(&mut tmp));
        used += need;
    }
    out.extend("...".encode_utf16());
    out.push(0);
    out
}

pub fn apply_click_through_style(hwnd: HWND, locked: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if locked {
            ex | (WS_EX_TRANSPARENT.0 as isize)
        } else {
            ex & !(WS_EX_TRANSPARENT.0 as isize)
        };
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

unsafe fn append_media_source_menu(parent: windows::Win32::UI::WindowsAndMessaging::HMENU, st: &MenuState) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let auto_f = if st.pinned_source.is_none() { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(sub, MF_STRING | auto_f, CMD_SRC_AUTO, w!("Auto (Smart)"));

    if let Some(ref pin) = st.pinned_source {
        let present = st.sessions.iter().any(|s| s.app_id.eq_ignore_ascii_case(pin));
        if !present {
            let lbl = format!("Pinned: {} (Offline)", friendly_source_name(pin));
            let _ = AppendMenuW(sub, MF_STRING | MF_CHECKED | MF_GRAYED, 0, PCWSTR(wide_z(&lbl).as_ptr()));
        }
    }

    if !st.sessions.is_empty() {
        let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
        for (i, s) in st.sessions.iter().take(CMD_SRC_PIN_MAX - CMD_SRC_PIN_BASE).enumerate() {
            let pinned = st.pinned_source.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&s.app_id));
            let blocked = is_ignored(&s.app_id, &st.ignored_sources);
            let prefix = if s.is_playing { "▶ " } else { "" };
            let suffix = if blocked { " (Blocked)" } else { "" };
            let lbl = format!("{prefix}{}{suffix}", s.friendly_name);
            let flag = if pinned { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | flag, CMD_SRC_PIN_BASE + i, PCWSTR(wide_z(&lbl).as_ptr()));
        }
    }

    let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
    let bb_flag = if are_all_browsers_blocked(&st.ignored_sources) { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(sub, MF_STRING | bb_flag, CMD_SRC_BLOCK_BROWSERS, w!("Block Browsers (Edge/Chrome/Firefox)"));
    if !st.active_app_id.is_empty() {
        let lbl = format!("Ignore \"{}\"", friendly_source_name(&st.active_app_id));
        let _ = AppendMenuW(sub, MF_STRING, CMD_SRC_IGNORE_CURRENT, PCWSTR(wide_z(&lbl).as_ptr()));
    }
    if !st.ignored_sources.is_empty() {
        if let Ok(blk) = CreatePopupMenu() {
            for (i, pat) in st.ignored_sources.iter().take(CMD_SRC_UNBLOCK_MAX - CMD_SRC_UNBLOCK_BASE).enumerate() {
                let name = friendly_source_name(pat);
                let lbl = if name.eq_ignore_ascii_case(pat) { format!("Unblock {name}") } else { format!("Unblock {name} ({pat})") };
                let _ = AppendMenuW(blk, MF_STRING, CMD_SRC_UNBLOCK_BASE + i, PCWSTR(wide_z(&lbl).as_ptr()));
            }
            let _ = AppendMenuW(blk, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(blk, MF_STRING, CMD_SRC_CLEAR_BLOCKED, w!("Clear All Blocked"));
            let _ = AppendMenuW(sub, MF_POPUP, blk.0 as usize, w!("Blocked Sources"));
        }
    }
    let _ = AppendMenuW(parent, MF_POPUP, sub.0 as usize, w!("Media Source"));
}

pub fn show_context_menu(hwnd: HWND) {
    let st = MENU_STATE_PTR
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or(MenuState {
            is_playing: false,
            has_session: false,
            can_toggle: true,
            can_prev: false,
            can_next: false,
            finish: FinishKind::Holo,
            plinth: PlinthKind::None,
            speed: SpeedPreset::Ambient,
            size_logical: 260,
            always_on_top: true,
            click_through_locked: false,
            autostart: false,
            show_hover_hud: true,
            hud_dynamic_accent: true,
            active_app_id: String::new(),
            pinned_source: None,
            ignored_sources: Vec::new(),
            sessions: Vec::new(),
        });

    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let play_lbl = if st.is_playing { "Pause" } else { "Play" };
        let play_flags = if st.has_session && !st.can_toggle { MF_STRING | MF_GRAYED } else { MF_STRING };
        let prev_flags = if !st.has_session || !st.can_prev { MF_STRING | MF_GRAYED } else { MF_STRING };
        let next_flags = if !st.has_session || !st.can_next { MF_STRING | MF_GRAYED } else { MF_STRING };

        let _ = AppendMenuW(menu, play_flags, CMD_PLAY_PAUSE, PCWSTR(wide_z(play_lbl).as_ptr()));
        let _ = AppendMenuW(menu, prev_flags, CMD_PREV, w!("Previous Track"));
        let _ = AppendMenuW(menu, next_flags, CMD_NEXT, w!("Next Track"));
        append_media_source_menu(menu, &st);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // Finish submenu (4 materials)
        if let Ok(sub) = CreatePopupMenu() {
            let fc = if st.finish == FinishKind::Classic { MF_CHECKED } else { MF_UNCHECKED };
            let fl = if st.finish == FinishKind::Liquid { MF_CHECKED } else { MF_UNCHECKED };
            let fh = if st.finish == FinishKind::Holo { MF_CHECKED } else { MF_UNCHECKED };
            let fp = if st.finish == FinishKind::Pearl { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | fc, CMD_FINISH_CLASSIC, w!("Classic"));
            let _ = AppendMenuW(sub, MF_STRING | fl, CMD_FINISH_LIQUID, w!("Liquid (R16F)"));
            let _ = AppendMenuW(sub, MF_STRING | fh, CMD_FINISH_HOLO, w!("Holo"));
            let _ = AppendMenuW(sub, MF_STRING | fp, CMD_FINISH_PEARL, w!("Pearl"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Finish"));
        }

        // Plinth submenu (naked + 3 hardware skins)
        if let Ok(sub) = CreatePopupMenu() {
            let pn = if st.plinth == PlinthKind::None { MF_CHECKED } else { MF_UNCHECKED };
            let pa = if st.plinth == PlinthKind::Aluminum { MF_CHECKED } else { MF_UNCHECKED };
            let pw = if st.plinth == PlinthKind::Walnut { MF_CHECKED } else { MF_UNCHECKED };
            let pk = if st.plinth == PlinthKind::Acrylic { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | pn, CMD_PLINTH_NONE, w!("None (Naked)"));
            let _ = AppendMenuW(sub, MF_STRING | pa, CMD_PLINTH_ALUMINUM, w!("Aluminum"));
            let _ = AppendMenuW(sub, MF_STRING | pw, CMD_PLINTH_WALNUT, w!("Walnut"));
            let _ = AppendMenuW(sub, MF_STRING | pk, CMD_PLINTH_ACRYLIC, w!("Acrylic (Smoked)"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Plinth"));
        }

        // Visual Speed submenu
        if let Ok(sub) = CreatePopupMenu() {
            let s6 = if st.speed == SpeedPreset::Ambient { MF_CHECKED } else { MF_UNCHECKED };
            let s12 = if st.speed == SpeedPreset::Gentle { MF_CHECKED } else { MF_UNCHECKED };
            let s33 = if st.speed == SpeedPreset::Realistic { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | s6, CMD_SPEED_6, w!("6 RPM (Ambient)"));
            let _ = AppendMenuW(sub, MF_STRING | s12, CMD_SPEED_12, w!("12 RPM (Gentle)"));
            let _ = AppendMenuW(sub, MF_STRING | s33, CMD_SPEED_33, w!("33⅓ RPM (Real)"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Visual Speed"));
        }

        // Size submenu
        if let Ok(sub) = CreatePopupMenu() {
            let z200 = if st.size_logical == 200 { MF_CHECKED } else { MF_UNCHECKED };
            let z260 = if st.size_logical == 260 { MF_CHECKED } else { MF_UNCHECKED };
            let z360 = if st.size_logical == 360 { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | z200, CMD_SIZE_200, w!("S (200 px)"));
            let _ = AppendMenuW(sub, MF_STRING | z260, CMD_SIZE_260, w!("M (260 px)"));
            let _ = AppendMenuW(sub, MF_STRING | z360, CMD_SIZE_360, w!("L (360 px)"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Size"));
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let top_f = if st.always_on_top { MF_CHECKED } else { MF_UNCHECKED };
        let lock_f = if st.click_through_locked { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING | top_f, CMD_TOGGLE_TOPMOST, w!("Always on Top"));
        let _ = AppendMenuW(menu, MF_STRING | lock_f, CMD_TOGGLE_LOCK, w!("Lock Click-Through"));
        let auto_f = if st.autostart { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING | auto_f, CMD_TOGGLE_AUTOSTART, w!("Start with Windows"));
        if let Ok(sub) = CreatePopupMenu() {
            let hud_f = if st.show_hover_hud { MF_CHECKED } else { MF_UNCHECKED };
            let dyn_f = if st.hud_dynamic_accent { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(sub, MF_STRING | hud_f, CMD_TOGGLE_HOVER_HUD, w!("Show Hover HUD"));
            let _ = AppendMenuW(sub, MF_STRING | dyn_f, CMD_TOGGLE_DYNAMIC_ACCENT, w!("Dynamic Accent Color"));
            let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, w!("Hover HUD"));
        }
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN_STUDIO, w!("Open Studio..."));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Critical Win32 idiom: SetForegroundWindow before + WM_NULL after so outside click dismisses menu!
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        if cmd.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_MENU_ACTION, WPARAM(cmd.0 as usize), LPARAM(0));
        }
    }
}

extern "system" fn widget_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == crate::studio_ipc::sync_message_id() {
        if wparam.0 != unsafe { GetCurrentProcessId() } as usize {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CONFIG_SYNC_FWD, WPARAM(0), LPARAM(0));
            }
        }
        return LRESULT(0);
    }
    match msg {
        WM_NCHITTEST => {
            if CLICK_THROUGH_LOCKED.load(Ordering::Relaxed) {
                return LRESULT(HTTRANSPARENT as isize);
            }
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                let w = (rc.right - rc.left).max(1) as f32;
                let h = (rc.bottom - rc.top).max(1) as f32;
                let nx = ((sx - rc.left) as f32 / w) * 2.0 - 1.0;
                let ny = 1.0 - ((sy - rc.top) as f32 / h) * 2.0;
                let ang = f32::from_bits(ARM_ANGLE_BITS.load(Ordering::Relaxed));
                let has_plinth = HAS_PLINTH.load(Ordering::Relaxed);
                // Return HTCLIENT (NOT HTCAPTION) so double-click & right-click stay intact!
                if hit_test_ndc(nx, ny, ang, has_plinth) {
                    return LRESULT(HTCLIENT as isize);
                }
                return LRESULT(HTTRANSPARENT as isize);
            }
        }
        WM_CAPTURECHANGED => {
            // Match winit's guard: ignore self-retention when SetCapture targets this same HWND.
            if lparam.0 != hwnd.0 as isize {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CAPTURE_LOST, WPARAM(0), LPARAM(0));
                }
            }
        }
        WM_SETTINGCHANGE => {
            // Dynamically refresh Windows 11 light/dark menu themes on ImmersiveColorSet changes
            if lparam.0 != 0 {
                let wide = unsafe { PCWSTR(lparam.0 as *const u16).to_string().unwrap_or_default() };
                if wide.eq_ignore_ascii_case("ImmersiveColorSet") {
                    flush_menu_themes();
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_THEME_CHANGED, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
        WM_TRAY_CALLBACK => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                show_context_menu(hwnd);
                return LRESULT(0);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

pub fn install_subclass(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(widget_subclass_proc), 1, 0);
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
}

fn create_vinyl_hicon() -> HICON {
    let sz = 16usize;
    let mut color = vec![0u8; sz * sz * 4]; // BGRA
    let mut mask = vec![0u8; sz * sz / 8];
    for y in 0..sz {
        for x in 0..sz {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let r = dx.hypot(dy);
            let i = (y * sz + x) * 4;
            if r <= 7.2 {
                if r <= 2.3 {
                    // Warm amber center label
                    color[i] = 96;
                    color[i + 1] = 174;
                    color[i + 2] = 240;
                    color[i + 3] = 255;
                } else {
                    color[i] = 36;
                    color[i + 1] = 34;
                    color[i + 2] = 32;
                    color[i + 3] = 255;
                }
            } else {
                mask[y * (sz / 8) + x / 8] |= 1 << (7 - (x % 8));
            }
        }
    }
    unsafe { CreateIcon(None, sz as i32, sz as i32, 1, 32, mask.as_ptr(), color.as_ptr()).unwrap_or_default() }
}

impl TrayIcon {
    pub fn new(hwnd: HWND, tip: &str) -> Self {
        let hicon = create_vinyl_hicon();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            ..Default::default()
        };
        let t = truncate_utf16_safe(tip, 127);
        for (i, &u) in t.iter().take(128).enumerate() {
            nid.szTip[i] = u;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        Self { hwnd, hicon }
    }

    pub fn update_tooltip(&self, tip: &str) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        let t = truncate_utf16_safe(tip, 127);
        for (i, &u) in t.iter().take(128).enumerate() {
            nid.szTip[i] = u;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}
