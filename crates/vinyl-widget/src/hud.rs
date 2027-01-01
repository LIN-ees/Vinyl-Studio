//! Lazy-initialized companion hover HUD state machine & controller.
//! - Zero resources allocated until first hover (cold start +0 ms, `show_hover_hud=false` = 0 cost).
//! - Delegates windowing/upload to zero-allocation `enum HudBackend` (`Layered(HudLayered)`).
//! - Kills its 50ms bridge timer immediately when hidden (`alpha == 0`) for strict 0% idle CPU.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

use crate::hud_comp::{HudComp, ShadowKey};
use crate::hud_dx12::Dx12Error;
use crate::hud_effects::should_use_composition_live;
use crate::hud_layered::HudLayered;
pub use crate::hud_layout::{build_hud_data, HudPlacement, VisualLayoutMode};
use crate::hud_layout::{
    compute_hud_placement_for_mode, hit_test_hud_zone, is_cursor_in_hover_zone_for_mode,
    HudHitZone, HudSeekState,
};
use crate::hud_render::{HudRenderData, HudRenderer};

pub(crate) const TIMER_ID: usize = 1;
const TIMER_FADE_MS: u32 = 16;
const TIMER_STEADY_MS: u32 = 50;
const LEAVE_DELAY: Duration = Duration::from_millis(350);
const FADE_DURATION_SEC: f32 = 0.160;

pub(crate) enum HudBackend {
    Layered(HudLayered),
    Composition(HudComp),
}

impl HudBackend {
    #[inline]
    fn hwnd(&self) -> HWND {
        match self {
            Self::Layered(b) => b.hwnd(),
            Self::Composition(b) => b.hwnd(),
        }
    }

    #[inline]
    fn is_composition(&self) -> bool {
        matches!(self, Self::Composition(_))
    }

    #[inline]
    fn apply_alpha_only(&self, alpha: u8) {
        match self {
            Self::Layered(b) => b.apply_alpha_only(alpha),
            Self::Composition(b) => b.apply_alpha_only(alpha),
        }
    }

    #[inline]
    fn show_noactivate(&self) {
        match self {
            Self::Layered(b) => b.show_noactivate(),
            Self::Composition(b) => b.show_noactivate(),
        }
    }

    #[inline]
    fn hide_window(&mut self) {
        match self {
            Self::Layered(b) => b.hide_window(),
            Self::Composition(b) => b.hide_window(),
        }
    }

    #[inline]
    fn sync_topmost(&mut self, topmost: bool) {
        match self {
            Self::Layered(b) => b.sync_topmost(topmost),
            Self::Composition(b) => b.sync_topmost(topmost),
        }
    }

    #[inline]
    fn set_timer(&self, timer_id: usize, ms: u32) {
        match self {
            Self::Layered(b) => b.set_timer(timer_id, ms),
            Self::Composition(b) => b.set_timer(timer_id, ms),
        }
    }
}

pub(crate) struct HudRuntime {
    pub(crate) owner_hwnd: HWND,
    backend: HudBackend,
    renderer: HudRenderer,
    pub(crate) dpi: u32,
    layout_mode: VisualLayoutMode,
    placement: HudPlacement,
    alpha: u8,
    fade_from: u8,
    fade_start: Instant,
    target_alpha: u8,
    leave_since: Option<Instant>,
    timer_ms: u32,
    pub(crate) preview_pinned: bool,
    pub(crate) last_data: HudRenderData,
    pub(crate) last_progress_tick: Instant,
    pub(crate) seek: HudSeekState,
    last_zone: HudHitZone,
    device_lost: bool,
}

thread_local! {
    static HUD_RT: RefCell<Option<Rc<RefCell<HudRuntime>>>> = const { RefCell::new(None) };
}

impl HudRuntime {
    #[inline]
    pub(crate) fn hud_hwnd(&self) -> HWND {
        self.backend.hwnd()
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
        self.placement = compute_hud_placement_for_mode(wr, work, self.dpi, self.layout_mode);
    }

    pub(crate) fn paint_and_upload(&mut self, data: &HudRenderData) -> bool {
        let mut d = data.clone();
        let is_sleeve = matches!(self.layout_mode, VisualLayoutMode::Sleeve { .. });
        d.is_sleeve = is_sleeve;
        match &mut self.backend {
            HudBackend::Layered(layered) => {
                let Ok((w, h, pixels)) = self.renderer.render_pbgra(self.dpi, &d) else {
                    return false;
                };
                layered.upload_pbgra(self.placement, w, h, &pixels, self.alpha)
            }
            HudBackend::Composition(comp) => {
                let Ok((w, h, fg_px)) = self.renderer.render_foreground_pbgra(self.dpi, &d) else {
                    return false;
                };
                let sk = ShadowKey { w, h, dpi: self.dpi, is_sleeve, light_theme: d.light_theme };
                let sh_owned = if comp.needs_shadow_upload(sk) {
                    Some(self.renderer.render_shadow_pbgra(self.dpi, &d).2)
                } else {
                    None
                };
                let d2d = self.renderer.d2d_factory();
                match comp.upload_layers(
                    self.placement,
                    w,
                    h,
                    self.dpi,
                    is_sleeve,
                    d.light_theme,
                    d.accent_rgb,
                    sh_owned.as_deref(),
                    &fg_px,
                    self.alpha,
                    d2d,
                ) {
                    Ok(()) => true,
                    Err(Dx12Error::DeviceLost(e)) => {
                        eprintln!("HUD_DX12_DEVICE_LOST err={e}");
                        self.device_lost = true;
                        false
                    }
                    Err(Dx12Error::Other(e)) => {
                        eprintln!("HUD_COMP_UPLOAD_ERR err={e}");
                        self.device_lost = true;
                        false
                    }
                }
            }
        }
    }

    fn set_timer_ms(&mut self, ms: u32) {
        if self.timer_ms == ms {
            return;
        }
        self.backend.set_timer(TIMER_ID, ms);
        self.timer_ms = ms;
    }

    fn set_target_alpha(&mut self, next_target: u8) {
        if self.target_alpha != next_target {
            self.fade_from = self.alpha;
            self.fade_start = Instant::now();
            self.target_alpha = next_target;
        }
    }

    pub(crate) fn hide_now(&mut self) {
        if self.seek.is_seeking {
            self.seek.is_seeking = false;
            self.seek.preview_pct = None;
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        self.set_timer_ms(0);
        self.alpha = 0;
        self.fade_from = 0;
        self.target_alpha = 0;
        self.leave_since = None;
        self.last_zone = HudHitZone::None;
        self.last_data.hover_btn = None;
        self.last_data.hover_title = false;
        self.last_data.bar_expand = 0.0;
        self.last_data.seek_preview_pct = None;
        self.seek.bar_expand = 0.0;
        self.seek.bar_expand_target = 0.0;
        self.backend.hide_window();
    }

    pub(crate) fn hit_test_pill(&self, sx: i32, sy: i32) -> bool {
        let pl = self.placement;
        sx >= pl.pill_left && sx < pl.pill_right && sy >= pl.pill_top && sy < pl.pill_bottom
    }

    pub(crate) fn wants_hand_cursor(&self) -> bool {
        self.seek.is_seeking
            || matches!(
                self.last_zone,
                HudHitZone::TitleArea | HudHitZone::ProgressBar | HudHitZone::Button(_)
            )
    }

    pub(crate) fn on_dpi_changed(&mut self) {
        self.refresh_placement();
        self.last_data.pill_w = self.placement.pill_w_dip as f32;
        let d = self.last_data.clone();
        self.paint_and_upload(&d);
    }

    pub(crate) fn on_timer(&mut self) {
        if self.preview_pinned {
            return;
        }
        let now = Instant::now();
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err()
            || unsafe { GetWindowRect(self.owner_hwnd, &mut wr) }.is_err()
        {
            self.hide_now();
            return;
        }

        let mut dirty = false;
        if self.seek.is_seeking {
            // Freeze hide timer completely while user scrubs (even outside pill bounds).
            self.leave_since = None;
            self.set_target_alpha(255);
            self.seek.set_expand_target(1.0, now);
        } else {
            let inside = is_cursor_in_hover_zone_for_mode(
                (pt.x, pt.y),
                wr,
                &self.placement,
                self.dpi,
                self.layout_mode,
            );
            if inside {
                self.leave_since = None;
                self.set_target_alpha(255);
                let scale = self.dpi.max(96) as f32 / 96.0;
                let lx = (pt.x - self.placement.win_x) as f32 / scale;
                let ly = (pt.y - self.placement.win_y) as f32 / scale;
                let zone = hit_test_hud_zone(lx, ly, &self.last_data);
                self.last_zone = zone;
                let next_btn = match zone { HudHitZone::Button(b) => Some(b), _ => None };
                let next_title = matches!(zone, HudHitZone::TitleArea);
                if next_btn != self.last_data.hover_btn || next_title != self.last_data.hover_title {
                    self.last_data.hover_btn = next_btn;
                    self.last_data.hover_title = next_title;
                    dirty = true;
                }
                self.seek.set_expand_target(
                    if matches!(zone, HudHitZone::ProgressBar) { 1.0 } else { 0.0 },
                    now,
                );
            } else {
                self.last_zone = HudHitZone::None;
                if self.leave_since.is_none() {
                    self.leave_since = Some(now);
                }
                if let Some(since) = self.leave_since {
                    if since.elapsed() >= LEAVE_DELAY {
                        self.set_target_alpha(0);
                    }
                }
                if self.last_data.hover_btn.is_some() || self.last_data.hover_title {
                    self.last_data.hover_btn = None;
                    self.last_data.hover_title = false;
                    dirty = true;
                }
                self.seek.set_expand_target(0.0, now);
            }
        }

        if self.seek.step_expand(now) {
            self.last_data.bar_expand = self.seek.bar_expand;
            dirty = true;
        }
        if dirty {
            let data_clone = self.last_data.clone();
            self.paint_and_upload(&data_clone);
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
                self.backend.apply_alpha_only(self.alpha);
            }
        }

        if self.alpha == 0 && self.target_alpha == 0 {
            self.hide_now();
            return;
        }
        self.set_timer_ms(if self.alpha != self.target_alpha || self.seek.is_expanding() {
            TIMER_FADE_MS
        } else {
            TIMER_STEADY_MS
        });

        // Smooth live progress extrapolation only when visible, playing, not scrubbing, and unlocked.
        let lock_active = self.seek.lock_until.is_some_and(|u| now < u);
        if self.alpha > 0
            && !self.seek.is_seeking
            && !lock_active
            && self.last_data.has_session
            && self.last_data.is_playing
            && self.last_data.end_sec > 0.0
            && self.last_progress_tick.elapsed() >= Duration::from_millis(500)
        {
            if let Some(p) = self.last_data.progress {
                let dt = self.last_progress_tick.elapsed().as_secs_f64();
                self.last_progress_tick = now;
                let next_p = (p + (dt / self.last_data.end_sec) as f32).clamp(0.0, 1.0);
                if (next_p - p).abs() >= 0.001 {
                    self.last_data.progress = Some(next_p);
                    let data_clone = self.last_data.clone();
                    self.paint_and_upload(&data_clone);
                }
            }
        }
    }
}

impl Drop for HudRuntime {
    fn drop(&mut self) {
        // Kill timer BEFORE backend drops and destroys the HWND.
        self.set_timer_ms(0);
    }
}

pub(crate) fn with_hud_rt<R>(f: impl FnOnce(&mut HudRuntime) -> R) -> Option<R> {
    let rc = HUD_RT.with(|slot| slot.borrow().as_ref().cloned())?;
    let mut rt = rc.borrow_mut();
    Some(f(&mut rt))
}

pub(crate) fn with_hud_rt_ref<R>(f: impl FnOnce(&HudRuntime) -> R) -> Option<R> {
    let rc = HUD_RT.with(|slot| slot.borrow().as_ref().cloned())?;
    let rt = rc.borrow();
    Some(f(&rt))
}

pub struct HudController {
    owner_hwnd: HWND,
    always_on_top: bool,
    light_theme: bool,
    enabled: bool,
    layout_mode: VisualLayoutMode,
    wgpu_device: Option<wgpu::Device>,
    runtime: Option<Rc<RefCell<HudRuntime>>>,
}

impl HudController {
    pub fn new(
        owner_hwnd: HWND,
        always_on_top: bool,
        light_theme: bool,
        enabled: bool,
        layout_mode: VisualLayoutMode,
        wgpu_device: Option<wgpu::Device>,
    ) -> Self {
        Self {
            owner_hwnd,
            always_on_top,
            light_theme,
            enabled,
            layout_mode,
            wgpu_device,
            runtime: None,
        }
    }

    pub fn backend_label(&self) -> &'static str {
        match &self.runtime {
            Some(r) => {
                if r.borrow().backend.is_composition() { "composition" } else { "layered" }
            }
            None => "uninit",
        }
    }

    pub fn last_upload_ms(&self) -> f64 {
        self.runtime.as_ref().map_or(0.0, |r| match &r.borrow().backend {
            HudBackend::Composition(c) => c.last_upload_ms(),
            HudBackend::Layered(_) => 0.0,
        })
    }

    pub fn is_initialized(&self) -> bool {
        self.runtime.is_some()
    }

    pub fn is_visible(&self) -> bool {
        self.runtime.as_ref().is_some_and(|r| {
            let b = r.borrow();
            b.alpha > 0 || b.target_alpha > 0
        })
    }

    fn drop_runtime_safely(&mut self) {
        if let Some(rc) = self.runtime.take() {
            rc.borrow_mut().hide_now();
            HUD_RT.with(|slot| *slot.borrow_mut() = None);
            drop(rc);
        }
    }

    fn ensure_runtime(&mut self) -> Option<Rc<RefCell<HudRuntime>>> {
        if let Some(ref rt) = self.runtime {
            if !rt.borrow().device_lost {
                return Some(rt.clone());
            }
            self.drop_runtime_safely();
        }
        let renderer = match HudRenderer::new() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("HUD_INIT_ERR={e}");
                return None;
            }
        };
        let dpi = unsafe { GetDpiForWindow(self.owner_hwnd) }.max(96);
        let backend = if should_use_composition_live() {
            if let Some(ref dev) = self.wgpu_device {
                match HudComp::new(
                    self.owner_hwnd,
                    self.always_on_top,
                    Some(crate::hud_input::hud_wnd_proc),
                    dev,
                    dpi,
                    self.light_theme,
                    crate::palette::DARK_AMBER_RGB,
                ) {
                    Ok(c) => HudBackend::Composition(c),
                    Err(e) => {
                        eprintln!("HUD_COMP_FALLBACK err={e}");
                        HudBackend::Layered(HudLayered::new(
                            self.owner_hwnd,
                            self.always_on_top,
                            Some(crate::hud_input::hud_wnd_proc),
                        )?)
                    }
                }
            } else {
                HudBackend::Layered(HudLayered::new(
                    self.owner_hwnd,
                    self.always_on_top,
                    Some(crate::hud_input::hud_wnd_proc),
                )?)
            }
        } else {
            HudBackend::Layered(HudLayered::new(
                self.owner_hwnd,
                self.always_on_top,
                Some(crate::hud_input::hud_wnd_proc),
            )?)
        };
        let rc = Rc::new(RefCell::new(HudRuntime {
            owner_hwnd: self.owner_hwnd,
            backend,
            renderer,
            dpi,
            layout_mode: self.layout_mode,
            placement: HudPlacement {
                win_x: 0, win_y: 0, win_w: 1, win_h: 1,
                pill_left: 0, pill_top: 0, pill_right: 1, pill_bottom: 1,
                pill_w_dip: 260,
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
            seek: HudSeekState::default(),
            last_zone: HudHitZone::None,
            device_lost: false,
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
        data.pill_w = rt.placement.pill_w_dip as f32;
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
            rt.backend.show_noactivate();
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
        data.pill_w = rt.placement.pill_w_dip as f32;
        rt.alpha = 255;
        rt.target_alpha = 255;
        rt.last_data = data.clone();
        rt.paint_and_upload(&data);
        rt.backend.show_noactivate();
        Some(rt.placement)
    }

    pub fn update_data_if_visible(&mut self, mut data: HudRenderData, timeline_updated_ms: u64) {
        if !self.is_visible() {
            return;
        }
        data.light_theme = self.light_theme;
        if let Some(ref rc) = self.runtime {
            let mut rt = rc.borrow_mut();
            data.pill_w = rt.placement.pill_w_dip as f32;
            data.hover_btn = rt.last_data.hover_btn;
            data.hover_title = rt.last_data.hover_title;
            data.bar_expand = rt.seek.bar_expand;
            data.seek_preview_pct = rt.seek.preview_pct;
            if let Some(inc) = data.progress {
                data.progress = Some(rt.seek.resolve_incoming_progress(Instant::now(), inc, timeline_updated_ms));
            }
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
            rc.borrow_mut().backend.sync_topmost(topmost);
        }
    }

    /// Safe-point handler for `WM_SETTINGCHANGE` / `WM_THEMECHANGED` / `SPI_SETHIGHCONTRAST`.
    /// Never runs inside `WndProc`; respects `VINYL_HUD_BACKDROP=off` veto unconditionally.
    pub fn on_system_settings_changed(&mut self, light_theme: bool) {
        self.light_theme = light_theme;
        let want_comp = should_use_composition_live();
        let rebuild = self.runtime.as_ref().is_some_and(|rc| {
            let rt = rc.borrow();
            rt.backend.is_composition() != want_comp || rt.device_lost
        });
        if rebuild {
            self.drop_runtime_safely();
            return;
        }
        if self.is_visible() {
            if let Some(ref rc) = self.runtime {
                let mut rt = rc.borrow_mut();
                rt.last_data.light_theme = light_theme;
                let d = rt.last_data.clone();
                rt.paint_and_upload(&d);
            }
        }
    }

    /// Safe-point handler for `WM_DISPLAYCHANGE` and `PBT_APMRESUMEAUTOMATIC`.
    pub fn on_display_or_resume(&mut self) {
        self.hide_immediately();
        let lost = self.runtime.as_ref().is_some_and(|rc| {
            let rt = rc.borrow();
            if rt.device_lost {
                return true;
            }
            match &rt.backend {
                HudBackend::Composition(c) => !c.check_device_ok(),
                HudBackend::Layered(_) => false,
            }
        });
        if lost {
            self.drop_runtime_safely();
        }
    }

    #[allow(dead_code)]
    pub fn on_wgpu_device_replaced(&mut self, dev: Option<wgpu::Device>) {
        self.wgpu_device = dev;
        if self.runtime.as_ref().is_some_and(|rc| rc.borrow().backend.is_composition()) {
            self.drop_runtime_safely();
        }
    }

    pub fn sync_layout_mode(&mut self, mode: VisualLayoutMode) {
        if self.layout_mode == mode {
            return;
        }
        self.layout_mode = mode;
        if let Some(ref rc) = self.runtime {
            let mut rt = rc.borrow_mut();
            rt.layout_mode = mode;
            if rt.alpha > 0 || rt.target_alpha > 0 {
                let prev = rt.placement;
                rt.refresh_placement();
                if rt.placement != prev {
                    rt.last_data.pill_w = rt.placement.pill_w_dip as f32;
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
