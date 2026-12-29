//! Lazy-initialized companion layered Win32 window for the hover HUD pill.
//! - Zero resources allocated until first hover (cold start +0 ms, `show_hover_hud=false` = 0 cost).
//! - Owned by widget HWND (`hWndParent`) so Z-order tracks naturally without taskbar entries.
//! - `WS_EX_NOACTIVATE` + `MA_NOACTIVATE` prevents stealing editor focus on play/pause/skip clicks.
//! - Fades via `UpdateLayeredWindow(SourceConstantAlpha)` with `hdcSrc = None` (zero D2D redraws).
//! - Kills its 50ms bridge timer immediately when hidden (`alpha == 0`) for strict 0% idle CPU.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromWindow, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, KillTimer,
    PostMessageW, RegisterClassW, SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, HTTRANSPARENT, MA_NOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_DPICHANGED, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::hud_render::{
    hit_test_hud_button, HudButton, HudRenderData, HudRenderer, HUD_PILL_H, HUD_PILL_W,
    HUD_SHADOW_PAD,
};
use crate::media_source::friendly_source_name;
use crate::physics::{PLATTER_OUTER, PLINTH_HALF};
use crate::smtc::SmtcSnapshot;
use crate::win32_shell::{CMD_NEXT, CMD_PLAY_PAUSE, CMD_PREV, WM_MENU_ACTION};

pub fn build_hud_data(
    smtc: &SmtcSnapshot,
    local_playing: bool,
    light_theme: bool,
    accent_rgb: [f32; 3],
) -> HudRenderData {
    if smtc.has_session {
        let src = friendly_source_name(&smtc.app_id);
        let artist = smtc.artist.trim();
        let subtitle = if artist.is_empty() {
            src
        } else {
            format!("{artist} · {src}")
        };
        let progress = (smtc.end_sec > 0.0).then_some(smtc.progress);
        HudRenderData {
            title: if smtc.title.is_empty() { "Untitled".to_string() } else { smtc.title.clone() },
            subtitle,
            has_session: true,
            is_playing: smtc.is_playing,
            can_toggle: smtc.can_toggle,
            can_prev: smtc.can_prev,
            can_next: smtc.can_next,
            progress,
            end_sec: smtc.end_sec,
            light_theme,
            accent_rgb,
            hover_btn: None,
        }
    } else {
        HudRenderData {
            title: "Vinyl Studio".to_string(),
            subtitle: if local_playing {
                "Visual Spin · No active player"
            } else {
                "Ready · No active player"
            }
            .to_string(),
            has_session: false,
            is_playing: local_playing,
            can_toggle: true,
            can_prev: false,
            can_next: false,
            progress: None,
            end_sec: 0.0,
            light_theme,
            accent_rgb,
            hover_btn: None,
        }
    }
}

const HUD_CLASS_NAME: windows::core::PCWSTR = w!("VinylStudioHudPill");
const TIMER_ID: usize = 1;
const TIMER_FADE_MS: u32 = 16;
const TIMER_STEADY_MS: u32 = 50;
const LEAVE_DELAY: Duration = Duration::from_millis(350);
const FADE_DURATION_SEC: f32 = 0.160;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HudPlacement {
    pub win_x: i32,
    pub win_y: i32,
    pub win_w: i32,
    pub win_h: i32,
    pub pill_left: i32,
    pub pill_top: i32,
    pub pill_right: i32,
    pub pill_bottom: i32,
    pub flipped_above: bool,
}

/// Computes the rendered visual bounding box inside the transparent widget HWND
/// (`PLATTER_OUTER = 0.794` for naked disc, `PLINTH_HALF = 0.845` for plinth).
pub fn visual_bounds_rect(widget: RECT, has_plinth: bool) -> RECT {
    let extent = if has_plinth { PLINTH_HALF } else { PLATTER_OUTER };
    let inset_frac = (1.0 - extent) * 0.5;
    let inset_x = ((widget.right - widget.left) as f32 * inset_frac).round() as i32;
    let inset_y = ((widget.bottom - widget.top) as f32 * inset_frac).round() as i32;
    RECT {
        left: widget.left + inset_x,
        top: widget.top + inset_y,
        right: widget.right - inset_x,
        bottom: widget.bottom - inset_y,
    }
}

/// Anchors the `260×58` HUD pill body to the widget's *visual* bounding box (never counting the
/// `22 DIP` transparent shadow padding for flip or `rcWork` clamp checks).
pub fn compute_hud_placement(widget: RECT, work: RECT, dpi: u32, has_plinth: bool) -> HudPlacement {
    let scale = dpi.max(96) as f32 / 96.0;
    let pill_w = (HUD_PILL_W * scale).round() as i32;
    let pill_h = (HUD_PILL_H * scale).round() as i32;
    let pad = (HUD_SHADOW_PAD * scale).round() as i32;
    let gap = ((if has_plinth { 11.0 } else { 13.0 }) * scale).round() as i32;
    let margin = (12.0 * scale).round() as i32;
    let vis = visual_bounds_rect(widget, has_plinth);

    let center_x = (vis.left + vis.right) / 2;
    let min_x = work.left + margin;
    let max_x = (work.right - pill_w - margin).max(min_x);
    let pill_left = (center_x - pill_w / 2).clamp(min_x, max_x);

    let below_y = vis.bottom + gap;
    let (pill_top, flipped_above) = if below_y + pill_h + margin <= work.bottom {
        (below_y, false)
    } else {
        ((vis.top - gap - pill_h).max(work.top + margin), true)
    };

    HudPlacement {
        win_x: pill_left - pad,
        win_y: pill_top - pad,
        win_w: pill_w + pad * 2,
        win_h: pill_h + pad * 2,
        pill_left,
        pill_top,
        pill_right: pill_left + pill_w,
        pill_bottom: pill_top + pill_h,
        flipped_above,
    }
}

/// Union hit test covering the widget, the HUD pill, and a normalized union bridge between the
/// visual edge and the pill so diagonal entry on flipped 160px widgets never dismisses prematurely.
pub fn is_cursor_in_hover_zone(
    pt: (i32, i32),
    widget: RECT,
    placement: &HudPlacement,
    dpi: u32,
    has_plinth: bool,
) -> bool {
    let scale = dpi.max(96) as f32 / 96.0;
    let extra = (4.0 * scale).round() as i32;
    let (x, y) = pt;
    let in_widget = x >= widget.left - extra
        && x <= widget.right + extra
        && y >= widget.top - extra
        && y <= widget.bottom + extra;
    if in_widget {
        return true;
    }
    let in_pill = x >= placement.pill_left - extra
        && x <= placement.pill_right + extra
        && y >= placement.pill_top - extra
        && y <= placement.pill_bottom + extra;
    if in_pill {
        return true;
    }
    let vis = visual_bounds_rect(widget, has_plinth);
    let bridge_left = vis.left.min(placement.pill_left) - extra;
    let bridge_right = vis.right.max(placement.pill_right) + extra;
    let (bridge_top, bridge_bottom) = if placement.flipped_above {
        (
            placement.pill_bottom.min(vis.top) - extra,
            placement.pill_bottom.max(vis.top) + extra,
        )
    } else {
        (
            vis.bottom.min(placement.pill_top) - extra,
            vis.bottom.max(placement.pill_top) + extra,
        )
    };
    x >= bridge_left && x <= bridge_right && y >= bridge_top && y <= bridge_bottom
}

struct HudRuntime {
    owner_hwnd: HWND,
    hud_hwnd: HWND,
    renderer: HudRenderer,
    dpi: u32,
    has_plinth: bool,
    placement: HudPlacement,
    alpha: u8,
    fade_from: u8,
    fade_start: Instant,
    target_alpha: u8,
    leave_since: Option<Instant>,
    timer_ms: u32,
    preview_pinned: bool,
    last_data: HudRenderData,
    last_progress_tick: Instant,
    mem_dc: HDC,
    hbmp: HBITMAP,
    dib_bits: *mut u8,
    dib_w: u32,
    dib_h: u32,
}

thread_local! {
    static HUD_RT: RefCell<Option<Rc<RefCell<HudRuntime>>>> = const { RefCell::new(None) };
    static HUD_CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

impl HudRuntime {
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
            let Ok(hbmp) = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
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

    fn refresh_placement(&mut self) {
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(self.owner_hwnd, &mut wr) }.is_err() {
            return;
        }
        self.dpi = unsafe { GetDpiForWindow(self.owner_hwnd) }.max(96);
        let mon = unsafe { MonitorFromWindow(self.owner_hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            mi.rcWork
        } else {
            RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
        };
        self.placement = compute_hud_placement(wr, work, self.dpi, self.has_plinth);
    }

    fn paint_and_upload(&mut self, data: &HudRenderData) -> bool {
        let Ok((w, h, pixels)) = self.renderer.render_pbgra(self.dpi, data) else {
            return false;
        };
        if !self.ensure_dib(w, h) {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.dib_bits, pixels.len());
            let pt_dst = POINT { x: self.placement.win_x, y: self.placement.win_y };
            let sz = SIZE { cx: w as i32, cy: h as i32 };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: self.alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                self.hud_hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                Some(self.mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ok.is_ok()
        }
    }

    /// Zero-redraw DWM compositor fade tick (`hdcSrc = None`).
    fn apply_alpha_only(&self) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: self.alpha,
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

    fn set_timer_ms(&mut self, ms: u32) {
        if self.timer_ms == ms {
            return;
        }
        if ms == 0 {
            unsafe {
                let _ = KillTimer(Some(self.hud_hwnd), TIMER_ID);
            }
        } else {
            unsafe {
                SetTimer(Some(self.hud_hwnd), TIMER_ID, ms, None);
            }
        }
        self.timer_ms = ms;
    }

    fn set_target_alpha(&mut self, next_target: u8) {
        if self.target_alpha != next_target {
            self.fade_from = self.alpha;
            self.fade_start = Instant::now();
            self.target_alpha = next_target;
        }
    }

    fn hide_now(&mut self) {
        self.set_timer_ms(0);
        self.alpha = 0;
        self.fade_from = 0;
        self.target_alpha = 0;
        self.leave_since = None;
        self.last_data.hover_btn = None;
        unsafe {
            let _ = ShowWindow(self.hud_hwnd, SW_HIDE);
        }
    }

    fn on_timer(&mut self) {
        if self.preview_pinned {
            return;
        }
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err()
            || unsafe { GetWindowRect(self.owner_hwnd, &mut wr) }.is_err()
        {
            self.hide_now();
            return;
        }

        let inside = is_cursor_in_hover_zone((pt.x, pt.y), wr, &self.placement, self.dpi, self.has_plinth);
        if inside {
            self.leave_since = None;
            self.set_target_alpha(255);
            let scale = self.dpi.max(96) as f32 / 96.0;
            let lx = (pt.x - self.placement.win_x) as f32 / scale;
            let ly = (pt.y - self.placement.win_y) as f32 / scale;
            let next_hover = hit_test_hud_button(lx, ly, &self.last_data);
            if next_hover != self.last_data.hover_btn {
                self.last_data.hover_btn = next_hover;
                let data_clone = self.last_data.clone();
                self.paint_and_upload(&data_clone);
            }
        } else {
            if self.leave_since.is_none() {
                self.leave_since = Some(Instant::now());
            }
            if let Some(since) = self.leave_since {
                if since.elapsed() >= LEAVE_DELAY {
                    self.set_target_alpha(0);
                }
            }
            if self.last_data.hover_btn.is_some() {
                self.last_data.hover_btn = None;
                let data_clone = self.last_data.clone();
                self.paint_and_upload(&data_clone);
            }
        }

        if self.alpha != self.target_alpha {
            let span = (self.target_alpha as f32 - self.fade_from as f32).abs() / 255.0;
            let dur = (FADE_DURATION_SEC * span).max(0.016);
            let t = (self.fade_start.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0);
            let ease = t * t * (3.0 - 2.0 * t);
            let next_a = if t >= 1.0 {
                self.target_alpha
            } else {
                (self.fade_from as f32 + (self.target_alpha as f32 - self.fade_from as f32) * ease)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            if next_a != self.alpha {
                self.alpha = next_a;
                self.apply_alpha_only();
            }
        }

        if self.alpha == 0 && self.target_alpha == 0 {
            self.hide_now();
            return;
        }
        self.set_timer_ms(if self.alpha != self.target_alpha {
            TIMER_FADE_MS
        } else {
            TIMER_STEADY_MS
        });

        // Smooth live progress extrapolation only when visible, playing, and real duration > 0.
        if self.alpha > 0
            && self.last_data.has_session
            && self.last_data.is_playing
            && self.last_data.end_sec > 0.0
            && self.last_progress_tick.elapsed() >= Duration::from_millis(500)
        {
            if let Some(p) = self.last_data.progress {
                let dt = self.last_progress_tick.elapsed().as_secs_f64();
                self.last_progress_tick = Instant::now();
                let next_p = (p + (dt / self.last_data.end_sec) as f32).clamp(0.0, 1.0);
                if (next_p - p).abs() >= 0.001 {
                    self.last_data.progress = Some(next_p);
                    let data_clone = self.last_data.clone();
                    self.paint_and_upload(&data_clone);
                }
            }
        }
    }

    fn on_left_click(&self, lparam: LPARAM) {
        let sx = (lparam.0 & 0xFFFF) as i16 as f32;
        let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi.max(96) as f32 / 96.0;
        let cmd = match hit_test_hud_button(sx / scale, sy / scale, &self.last_data) {
            Some(HudButton::Prev) => CMD_PREV,
            Some(HudButton::PlayPause) => CMD_PLAY_PAUSE,
            Some(HudButton::Next) => CMD_NEXT,
            None => return,
        };
        unsafe {
            let _ = PostMessageW(Some(self.owner_hwnd), WM_MENU_ACTION, WPARAM(cmd), LPARAM(0));
        }
    }
}

impl Drop for HudRuntime {
    fn drop(&mut self) {
        self.set_timer_ms(0);
        self.free_dib();
        if !self.hud_hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hud_hwnd);
            }
        }
    }
}

extern "system" fn hud_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            // Physical screen coords; pass outer 22 DIP shadow margin straight through to same-thread widget.
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = HUD_RT.with(|slot| {
                slot.borrow().as_ref().is_some_and(|rc| {
                    let rt = rc.borrow();
                    let pl = rt.placement;
                    sx >= pl.pill_left && sx < pl.pill_right && sy >= pl.pill_top && sy < pl.pill_bottom
                })
            });
            return LRESULT(if hit { HTCLIENT as isize } else { HTTRANSPARENT as isize });
        }
        WM_TIMER if wparam.0 == TIMER_ID => {
            HUD_RT.with(|slot| {
                if let Some(rc) = slot.borrow().as_ref().cloned() {
                    rc.borrow_mut().on_timer();
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            HUD_RT.with(|slot| {
                if let Some(rc) = slot.borrow().as_ref().cloned() {
                    rc.borrow().on_left_click(lparam);
                }
            });
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            HUD_RT.with(|slot| {
                if let Some(rc) = slot.borrow().as_ref().cloned() {
                    let mut rt = rc.borrow_mut();
                    rt.refresh_placement();
                    let d = rt.last_data.clone();
                    rt.paint_and_upload(&d);
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn ensure_class_registered() {
    HUD_CLASS_REGISTERED.with(|flag| {
        if *flag.borrow() {
            return;
        }
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(hud_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: HUD_CLASS_NAME,
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };
        *flag.borrow_mut() = true;
    });
}

pub struct HudController {
    owner_hwnd: HWND,
    always_on_top: bool,
    light_theme: bool,
    enabled: bool,
    has_plinth: bool,
    runtime: Option<Rc<RefCell<HudRuntime>>>,
}

impl HudController {
    pub fn new(
        owner_hwnd: HWND,
        always_on_top: bool,
        light_theme: bool,
        enabled: bool,
        has_plinth: bool,
    ) -> Self {
        Self {
            owner_hwnd,
            always_on_top,
            light_theme,
            enabled,
            has_plinth,
            runtime: None,
        }
    }

    pub fn is_initialized(&self) -> bool {
        self.runtime.is_some()
    }

    pub fn is_visible(&self) -> bool {
        self.runtime
            .as_ref()
            .is_some_and(|r| {
                let b = r.borrow();
                b.alpha > 0 || b.target_alpha > 0
            })
    }

    fn ensure_runtime(&mut self) -> Option<Rc<RefCell<HudRuntime>>> {
        if let Some(ref rt) = self.runtime {
            return Some(rt.clone());
        }
        ensure_class_registered();
        let renderer = match HudRenderer::new() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("HUD_INIT_ERR={e}");
                return None;
            }
        };
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let ex = WS_EX_LAYERED
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | if self.always_on_top { WS_EX_TOPMOST } else { Default::default() };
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
                Some(self.owner_hwnd), // Owned window tracks widget Z-order without taskbar icon!
                None,
                Some(hinst.into()),
                None,
            )
        }) else {
            eprintln!("HUD_CREATE_HWND_ERR");
            return None;
        };
        let dpi = unsafe { GetDpiForWindow(self.owner_hwnd) }.max(96);
        let rc = Rc::new(RefCell::new(HudRuntime {
            owner_hwnd: self.owner_hwnd,
            hud_hwnd,
            renderer,
            dpi,
            has_plinth: self.has_plinth,
            placement: HudPlacement {
                win_x: 0, win_y: 0, win_w: 1, win_h: 1,
                pill_left: 0, pill_top: 0, pill_right: 1, pill_bottom: 1,
                flipped_above: false,
            },
            alpha: 0,
            fade_from: 0,
            fade_start: Instant::now(),
            target_alpha: 0,
            leave_since: None,
            timer_ms: 0,
            preview_pinned: false,
            last_data: HudRenderData::default(),
            last_progress_tick: Instant::now(),
            mem_dc: HDC::default(),
            hbmp: HBITMAP::default(),
            dib_bits: std::ptr::null_mut(),
            dib_w: 0,
            dib_h: 0,
        }));
        HUD_RT.with(|slot| *slot.borrow_mut() = Some(rc.clone()));
        self.runtime = Some(rc.clone());
        Some(rc)
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.hide_immediately();
        }
    }

    pub fn on_widget_hover(&mut self, mut data: HudRenderData) {
        if !self.enabled {
            return;
        }
        data.light_theme = self.light_theme;
        let Some(rc) = self.ensure_runtime() else { return };
        let mut rt = rc.borrow_mut();
        rt.preview_pinned = false;
        rt.leave_since = None;
        let was_hidden = rt.alpha == 0 && rt.target_alpha == 0;
        let prev_pl = rt.placement;
        rt.refresh_placement();
        data.hover_btn = rt.last_data.hover_btn;
        let dirty = was_hidden || rt.placement != prev_pl || rt.last_data != data;
        rt.last_data = data.clone();
        if was_hidden {
            // Symmetric time-based fade-in: upload once at alpha=0, timer fades via SourceConstantAlpha.
            rt.alpha = 0;
            rt.fade_from = 0;
            rt.fade_start = Instant::now();
            rt.target_alpha = 255;
        } else {
            rt.set_target_alpha(255);
        }
        if dirty {
            rt.last_progress_tick = Instant::now();
            rt.paint_and_upload(&data);
        }
        if was_hidden {
            unsafe {
                let _ = ShowWindow(rt.hud_hwnd, SW_SHOWNOACTIVATE);
            }
        }
        let next_ms = if rt.alpha != rt.target_alpha {
            TIMER_FADE_MS
        } else {
            TIMER_STEADY_MS
        };
        rt.set_timer_ms(next_ms);
    }

    pub fn show_preview_pinned(&mut self, mut data: HudRenderData, light_theme: bool) -> Option<HudPlacement> {
        self.light_theme = light_theme;
        data.light_theme = light_theme;
        let rc = self.ensure_runtime()?;
        let mut rt = rc.borrow_mut();
        rt.preview_pinned = true;
        rt.leave_since = None;
        rt.refresh_placement();
        rt.alpha = 255;
        rt.target_alpha = 255;
        rt.last_data = data.clone();
        rt.paint_and_upload(&data);
        unsafe {
            let _ = ShowWindow(rt.hud_hwnd, SW_SHOWNOACTIVATE);
        }
        Some(rt.placement)
    }

    pub fn update_data_if_visible(&mut self, mut data: HudRenderData) {
        if !self.is_visible() {
            return;
        }
        data.light_theme = self.light_theme;
        if let Some(ref rc) = self.runtime {
            let mut rt = rc.borrow_mut();
            data.hover_btn = rt.last_data.hover_btn;
            if rt.last_data != data {
                rt.last_data = data.clone();
                rt.last_progress_tick = Instant::now();
                rt.paint_and_upload(&data);
            }
        }
    }

    pub fn hide_immediately(&mut self) {
        if let Some(ref rc) = self.runtime {
            rc.borrow_mut().hide_now();
        }
    }

    pub fn sync_topmost(&mut self, topmost: bool) {
        self.always_on_top = topmost;
        if let Some(ref rc) = self.runtime {
            let h = rc.borrow().hud_hwnd;
            unsafe {
                let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                let _ = SetWindowPos(h, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    pub fn sync_theme(&mut self, light_theme: bool) {
        if self.light_theme == light_theme {
            return;
        }
        self.light_theme = light_theme;
        if self.is_visible() {
            if let Some(ref rc) = self.runtime {
                let mut rt = rc.borrow_mut();
                rt.last_data.light_theme = light_theme;
                let d = rt.last_data.clone();
                rt.paint_and_upload(&d);
            }
        }
    }

    pub fn sync_plinth(&mut self, has_plinth: bool) {
        if self.has_plinth == has_plinth {
            return;
        }
        self.has_plinth = has_plinth;
        if let Some(ref rc) = self.runtime {
            let mut rt = rc.borrow_mut();
            rt.has_plinth = has_plinth;
            if rt.alpha > 0 || rt.target_alpha > 0 {
                let prev = rt.placement;
                rt.refresh_placement();
                if rt.placement != prev {
                    let d = rt.last_data.clone();
                    rt.paint_and_upload(&d);
                }
            }
        }
    }
}

impl Drop for HudController {
    fn drop(&mut self) {
        HUD_RT.with(|slot| *slot.borrow_mut() = None);
        self.runtime = None;
    }
}
