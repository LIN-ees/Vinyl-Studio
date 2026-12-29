//! Adaptive high-DPI, theme-aware system tray icon & embedded multi-size window icon loader.
//! - Queries `Shell_TrayWnd` DPI (NOT the widget window's own monitor DPI).
//! - Renders straight (non-premultiplied) BGRA required by `CreateIconIndirect`.
//! - Reuses HUD brand amber tokens (`#E39945` / `#C67422`) and simplifies optics at `<= 20 px`.
//! - Destroys superseded `HICON` handles immediately on refresh / recreate (zero GDI leaks).

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, FindWindowW, LoadImageW, HICON, ICONINFO, IMAGE_ICON,
    LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON,
};

use crate::bench_runner::emit;
use crate::palette::{DARK_AMBER_RGB, LIGHT_AMBER_RGB};
use crate::win32_shell::{is_taskbar_light_theme, truncate_utf16_safe, WM_TRAY_CALLBACK};

/// Returns DPI of the primary taskbar (`Shell_TrayWnd`), NOT the widget window's own monitor DPI.
pub fn tray_dpi() -> u32 {
    unsafe {
        if let Ok(tray_wnd) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if !tray_wnd.0.is_null() {
                let d = GetDpiForWindow(tray_wnd);
                if d >= 96 {
                    return d;
                }
            }
        }
        GetDpiForSystem().max(96)
    }
}

/// Loads embedded multi-size Resource ID `1` icons separately for `ICON_SMALL` and `ICON_BIG`.
pub fn load_embedded_window_icons() -> (HICON, HICON) {
    let dpi = tray_dpi();
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let sm_sz = GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(16, 64);
        let bg_sz = GetSystemMetricsForDpi(SM_CXICON, dpi).clamp(32, 128);
        let res_id = PCWSTR(1usize as *const u16);
        let small = LoadImageW(Some(hinst.into()), res_id, IMAGE_ICON, sm_sz, sm_sz, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        let big = LoadImageW(Some(hinst.into()), res_id, IMAGE_ICON, bg_sz, bg_sz, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        (small, big)
    }
}

#[inline]
fn sstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Renders an adaptive tray icon in **non-premultiplied Straight BGRA** (required by
/// `CreateIconIndirect`). Uses optical simplification at `<= 20 px`, reuses HUD brand amber tokens
/// (`#E39945` / `#C67422`), and draws a centered `2x2` spindle dot on even sizes like `20x20`.
pub fn render_tray_icon_straight_bgra(sz: u32, light_taskbar: bool) -> Vec<u8> {
    let s = sz.max(16) as usize;
    let ss = 4usize;
    let inv_ss2 = 1.0 / ((ss * ss) as f32);
    let px_unit = 2.0 / s as f32;
    let outer_r = 0.94f32;
    let rim_inner = if s <= 20 { 0.78 } else { 0.85 };
    let label_r = if s <= 20 { 0.42 } else { 0.37 };
    let spindle_r = if s <= 20 { 0.11 } else { 0.09 };
    let (body_col, rim_lo, rim_hi, amber_col, sp_col) = if light_taskbar {
        (
            [0.141, 0.157, 0.188], // Deep graphite #242830 (high contrast on light taskbar)
            [0.24, 0.27, 0.32],
            [0.42, 0.46, 0.52],
            LIGHT_AMBER_RGB,       // #C67422
            [0.92, 0.94, 0.96],
        )
    } else {
        (
            [0.118, 0.133, 0.169], // Charcoal vinyl #1E222B
            [0.68, 0.72, 0.77],    // Bright brushed silver rim (never invisible on dark taskbar)
            [0.88, 0.91, 0.95],
            DARK_AMBER_RGB,        // #E39945
            [0.92, 0.94, 0.97],
        )
    };
    let lx = -0.682f32;
    let ly = 0.731f32;
    let mut out = vec![0u8; s * s * 4];
    for py in 0..s {
        for px in 0..s {
            let mut sum_a = 0.0f32;
            let mut sum_rgb = [0.0f32; 3];
            for sy in 0..ss {
                let v = 1.0 - 2.0 * ((py as f32 + (sy as f32 + 0.5) / ss as f32) / s as f32);
                for sx in 0..ss {
                    let u = 2.0 * ((px as f32 + (sx as f32 + 0.5) / ss as f32) / s as f32) - 1.0;
                    let r = u.hypot(v);
                    let a = 1.0 - sstep(outer_r - px_unit * 0.65, outer_r + px_unit * 0.65, r);
                    if a <= 0.0 {
                        continue;
                    }
                    let inv_r = 1.0 / r.max(1e-5);
                    let ld = (u * inv_r * lx + v * inv_r * ly).max(0.0);
                    let mut col = body_col;
                    if s > 20 {
                        let gz = sstep(label_r + 0.02, label_r + 0.08, r)
                            * (1.0 - sstep(rim_inner - 0.08, rim_inner - 0.02, r));
                        let tx = -v * inv_r;
                        let ty = u * inv_r;
                        let bow = (1.0 - (tx * lx + ty * ly).abs()).max(0.0).powi(8);
                        let sheen = bow * 0.16 * gz;
                        col = [col[0] + sheen, col[1] + sheen, col[2] + sheen * 1.04];
                    }
                    let rim_m = sstep(rim_inner - px_unit * 0.55, rim_inner + px_unit * 0.55, r);
                    col = mix3(col, mix3(rim_lo, rim_hi, 0.35 + 0.65 * ld), rim_m);
                    let lbl_m = 1.0 - sstep(label_r - px_unit * 0.55, label_r + px_unit * 0.55, r);
                    col = mix3(col, amber_col, lbl_m);
                    if s % 2 == 1 || s > 20 {
                        let sp_m = 1.0 - sstep(spindle_r - px_unit * 0.45, spindle_r + px_unit * 0.45, r);
                        col = mix3(col, sp_col, sp_m);
                    }
                    sum_a += a;
                    sum_rgb[0] += col[0] * a;
                    sum_rgb[1] += col[1] * a;
                    sum_rgb[2] += col[2] * a;
                }
            }
            let avg_a = sum_a * inv_ss2;
            if avg_a > 1e-5 {
                let i = (py * s + px) * 4;
                // Straight (non-premultiplied) BGRA order!
                out[i] = ((sum_rgb[2] / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[i + 1] = ((sum_rgb[1] / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[i + 2] = ((sum_rgb[0] / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[i + 3] = (avg_a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    // Centered 2x2 spindle dot on even small tray icons (e.g. 20x20 at 125% DPI)
    if s <= 20 && s % 2 == 0 {
        let c0 = s / 2 - 1;
        let b = (sp_col[2] * 255.0).round() as u8;
        let g = (sp_col[1] * 255.0).round() as u8;
        let r = (sp_col[0] * 255.0).round() as u8;
        for py in c0..=c0 + 1 {
            for px in c0..=c0 + 1 {
                let i = (py * s + px) * 4;
                out[i] = b;
                out[i + 1] = g;
                out[i + 2] = r;
                out[i + 3] = 255;
            }
        }
    }
    out
}

fn create_adaptive_tray_hicon(dpi: u32, light_taskbar: bool) -> HICON {
    let sz = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(16, 64) as u32 };
    let bgra = render_tray_icon_straight_bgra(sz, light_taskbar);
    unsafe {
        let screen_dc = GetDC(None);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sz as i32,
                biHeight: -(sz as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = ReleaseDC(None, screen_dc);
            return HICON::default();
        };
        let _ = ReleaseDC(None, screen_dc);
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        }
        let hbm_mask = CreateBitmap(sz as i32, sz as i32, 1, 1, None);
        let ii = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(hbm_color.into());
        if !hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_mask.into());
        }
        hicon
    }
}

fn fill_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
    let t = truncate_utf16_safe(tip, 127);
    for (i, &u) in t.iter().take(128).enumerate() {
        nid.szTip[i] = u;
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    last_tip: String,
    last_dpi: u32,
    last_light_taskbar: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, tip: &str) -> Self {
        let dpi = tray_dpi();
        let light = is_taskbar_light_theme();
        let hicon = create_adaptive_tray_hicon(dpi, light);
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            ..Default::default()
        };
        fill_tip(&mut nid, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        Self {
            hwnd,
            hicon,
            last_tip: tip.to_string(),
            last_dpi: dpi,
            last_light_taskbar: light,
        }
    }

    pub fn update_tooltip(&mut self, tip: &str) {
        self.last_tip = tip.to_string();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        fill_tip(&mut nid, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn refresh_theme_and_dpi(&mut self) {
        let dpi = tray_dpi();
        let light = is_taskbar_light_theme();
        if dpi == self.last_dpi && light == self.last_light_taskbar {
            return;
        }
        let next = create_adaptive_tray_hicon(dpi, light);
        if next.is_invalid() {
            return;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON,
            hIcon: next,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
        self.hicon = next;
        self.last_dpi = dpi;
        self.last_light_taskbar = light;
        emit(&format!("TRAY_ICON_REFRESHED dpi={dpi} light_taskbar={light}"));
    }

    /// Idempotent recreation after `TaskbarCreated` (Explorer restart).
    pub fn recreate(&mut self) {
        let del = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        let dpi = tray_dpi();
        let light = is_taskbar_light_theme();
        let next = create_adaptive_tray_hicon(dpi, light);
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: if next.is_invalid() { self.hicon } else { next },
            ..Default::default()
        };
        fill_tip(&mut nid, &self.last_tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &del);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            if !next.is_invalid() && !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
        if !next.is_invalid() {
            self.hicon = next;
        }
        self.last_dpi = dpi;
        self.last_light_taskbar = light;
        emit("TRAY_RECREATED=true");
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
