//! Layered Win32 companion window backend (`WS_EX_LAYERED` + `UpdateLayeredWindow`) for the HUD.
//! Owns the window class registration, top-down 32bpp PBGRA DIB section, compositor alpha fades,
//! Z-order topmost sync, and timer lifecycle so `hud.rs` stays a pure state machine.

use std::cell::RefCell;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, KillTimer, RegisterClassW, SetTimer, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW, WNDPROC, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::hud_layout::HudPlacement;

const HUD_CLASS_NAME: windows::core::PCWSTR = w!("VinylStudioHudPill");

thread_local! {
    static HUD_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

pub(crate) fn ensure_hud_class_registered(wnd_proc: WNDPROC) -> windows::core::PCWSTR {
    HUD_CLASS_REGISTERED.with(|flag| {
        if *flag.borrow() {
            return;
        }
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let wc = WNDCLASSW {
            lpfnWndProc: wnd_proc,
            hInstance: hinst.into(),
            lpszClassName: HUD_CLASS_NAME,
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };
        *flag.borrow_mut() = true;
    });
    HUD_CLASS_NAME
}

pub(crate) struct HudLayered {
    hud_hwnd: HWND,
    mem_dc: HDC,
    hbmp: HBITMAP,
    dib_bits: *mut u8,
    dib_w: u32,
    dib_h: u32,
}

impl HudLayered {
    pub(crate) fn new(owner_hwnd: HWND, always_on_top: bool, wnd_proc: WNDPROC) -> Option<Self> {
        ensure_hud_class_registered(wnd_proc);
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let ex = WS_EX_LAYERED
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | if always_on_top { WS_EX_TOPMOST } else { Default::default() };
        let Ok(hud_hwnd) = (unsafe {
            CreateWindowExW(
                ex,
                HUD_CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(owner_hwnd), // Owned window tracks widget Z-order without taskbar icon.
                None,
                Some(hinst.into()),
                None,
            )
        }) else {
            eprintln!("HUD_CREATE_HWND_ERR");
            return None;
        };
        Some(Self {
            hud_hwnd,
            mem_dc: HDC::default(),
            hbmp: HBITMAP::default(),
            dib_bits: std::ptr::null_mut(),
            dib_w: 0,
            dib_h: 0,
        })
    }

    #[inline]
    pub(crate) fn hwnd(&self) -> HWND {
        self.hud_hwnd
    }

    fn free_dib(&mut self) {
        unsafe {
            if !self.hbmp.is_invalid() {
                let _ = DeleteObject(self.hbmp.into());
                self.hbmp = HBITMAP::default();
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
        self.dib_bits = std::ptr::null_mut();
        self.dib_w = 0;
        self.dib_h = 0;
    }

    fn ensure_dib(&mut self, w: u32, h: u32) -> bool {
        if !self.mem_dc.is_invalid() && !self.hbmp.is_invalid() && self.dib_w == w && self.dib_h == h
        {
            return true;
        }
        self.free_dib();
        unsafe {
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let Ok(hbmp) =
                CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return false;
            };
            let _ = SelectObject(mem_dc, hbmp.into());
            let _ = ReleaseDC(None, screen_dc);
            self.mem_dc = mem_dc;
            self.hbmp = hbmp;
            self.dib_bits = bits as *mut u8;
            self.dib_w = w;
            self.dib_h = h;
            true
        }
    }

    pub(crate) fn upload_pbgra(
        &mut self,
        placement: HudPlacement,
        w: u32,
        h: u32,
        pixels: &[u8],
        alpha: u8,
    ) -> bool {
        if !self.ensure_dib(w, h) {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.dib_bits, pixels.len());
            let pt_dst = POINT { x: placement.win_x, y: placement.win_y };
            let sz = SIZE { cx: w as i32, cy: h as i32 };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                self.hud_hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                Some(self.mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok()
        }
    }

    /// Zero-redraw DWM compositor fade tick (`hdcSrc = None`).
    pub(crate) fn apply_alpha_only(&self, alpha: u8) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hud_hwnd,
                None,
                None,
                None,
                None,
                None,
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    #[inline]
    pub(crate) fn show_noactivate(&self) {
        unsafe {
            let _ = ShowWindow(self.hud_hwnd, SW_SHOWNOACTIVATE);
        }
    }

    #[inline]
    pub(crate) fn hide_window(&self) {
        unsafe {
            let _ = ShowWindow(self.hud_hwnd, SW_HIDE);
        }
    }

    #[inline]
    pub(crate) fn sync_topmost(&self, topmost: bool) {
        unsafe {
            let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                self.hud_hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    #[inline]
    pub(crate) fn set_timer(&self, timer_id: usize, ms: u32) {
        unsafe {
            if ms == 0 {
                let _ = KillTimer(Some(self.hud_hwnd), timer_id);
            } else {
                SetTimer(Some(self.hud_hwnd), timer_id, ms, None);
            }
        }
    }
}

impl Drop for HudLayered {
    fn drop(&mut self) {
        self.free_dib();
        if !self.hud_hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hud_hwnd);
            }
        }
    }
}
