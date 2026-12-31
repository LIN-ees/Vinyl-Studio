//! Pure geometry, visual-bounds anchoring, hover-zone bridge math, and HUD data builder.
//! Zero Win32 windowing, GDI, or Direct2D dependencies so layout invariants stay fast to test.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;

use crate::hud_render::{HudRenderData, HUD_PILL_H, HUD_PILL_W, HUD_SHADOW_PAD};
pub use crate::media_source::compact_source_name;
use crate::media_source::friendly_source_name;
use crate::palette::curate_hud_accent_rgb;
use crate::physics::{PLATTER_OUTER, PLINTH_HALF};
use crate::smtc::SmtcSnapshot;

pub const HUD_PILL_MIN_W: f32 = 220.0;
pub const HUD_PILL_MAX_W: f32 = 300.0;
pub const BAR_EXPAND_SEC: f32 = 0.090;
pub const SEEK_OPTIMISTIC_LOCK: Duration = Duration::from_millis(750);
pub const SEEK_DRAG_MIN_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudButton {
    Prev,
    PlayPause,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudHitZone {
    Button(HudButton),
    ProgressBar,
    TitleArea,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudVerticalLayout {
    pub title_top: f32,
    pub title_bottom: f32,
    pub sub_top: f32,
    pub sub_bottom: f32,
    pub dot_cy: f32,
    pub btn_cy: f32,
}

pub fn hud_btn_centers(pill_w: f32) -> (f32, f32, f32) {
    let pr = HUD_SHADOW_PAD + pill_w;
    (pr - 68.0, pr - 42.0, pr - 16.0) // 26 DIP center-to-center spacing
}

pub fn hud_vertical_layout(has_progress: bool) -> HudVerticalLayout {
    let pt = HUD_SHADOW_PAD;
    if has_progress {
        HudVerticalLayout {
            title_top: pt + 10.0,
            title_bottom: pt + 29.0,
            sub_top: pt + 29.0,
            sub_bottom: pt + 46.0,
            dot_cy: pt + 37.5,
            btn_cy: pt + 28.0,
        }
    } else {
        // Exact geometric midpoint for buttons (pt + 29.0); +2.0 optical recenter for text.
        HudVerticalLayout {
            title_top: pt + 12.0,
            title_bottom: pt + 31.0,
            sub_top: pt + 31.0,
            sub_bottom: pt + 48.0,
            dot_cy: pt + 39.5,
            btn_cy: pt + 29.0,
        }
    }
}

pub fn hit_test_hud_button(logical_x: f32, logical_y: f32, data: &HudRenderData) -> Option<HudButton> {
    let btn_cy = hud_vertical_layout(data.progress.is_some()).btn_cy;
    if (logical_y - btn_cy).abs() > 18.0 {
        return None;
    }
    let pr = HUD_SHADOW_PAD + data.pill_w;
    if logical_x >= pr - 81.0 && logical_x < pr - 55.0 {
        data.can_prev.then_some(HudButton::Prev)
    } else if logical_x >= pr - 55.0 && logical_x < pr - 29.0 {
        data.can_toggle.then_some(HudButton::PlayPause)
    } else if logical_x >= pr - 29.0 && logical_x <= pr - 3.0 {
        data.can_next.then_some(HudButton::Next)
    } else {
        None
    }
}

/// Non-overlapping zone hit test:
/// - `ProgressBar` is strictly asymmetric (`pt + 47.0..pb + 1.0`, >= 2.5 DIP below subtitle descenders).
/// - `TitleArea` stops strictly at `pt + 46.0`, never colliding with the scrub bar.
pub fn hit_test_hud_zone(logical_x: f32, logical_y: f32, data: &HudRenderData) -> HudHitZone {
    let pl = HUD_SHADOW_PAD;
    let pt = HUD_SHADOW_PAD;
    let pr = pl + data.pill_w;
    let pb = pt + HUD_PILL_H;

    if data.can_seek
        && data.progress.is_some()
        && logical_x >= pl + 10.0
        && logical_x <= pr - 10.0
        && logical_y >= pt + 47.0
        && logical_y <= pb + 1.0
    {
        return HudHitZone::ProgressBar;
    }
    if let Some(btn) = hit_test_hud_button(logical_x, logical_y, data) {
        return HudHitZone::Button(btn);
    }
    if data.has_session
        && logical_x >= pl + 10.0
        && logical_x <= pr - 85.0
        && logical_y >= pt + 4.0
        && logical_y <= pt + 46.0
    {
        return HudHitZone::TitleArea;
    }
    HudHitZone::None
}

pub fn seek_pct_from_x(logical_x: f32, pill_w: f32) -> f32 {
    let tx0 = HUD_SHADOW_PAD + 14.0;
    let tx1 = HUD_SHADOW_PAD + pill_w - 14.0;
    ((logical_x - tx0) / (tx1 - tx0).max(1.0)).clamp(0.0, 1.0)
}

pub fn format_timecode(cur_sec: f64, end_sec: f64) -> String {
    let total = end_sec.max(0.0).round() as u64;
    let cur = cur_sec.clamp(0.0, end_sec.max(0.0)).round() as u64;
    if total >= 3600 {
        format!(
            "{}:{:02}:{:02} / {}:{:02}:{:02}",
            cur / 3600, (cur % 3600) / 60, cur % 60,
            total / 3600, (total % 3600) / 60, total % 60
        )
    } else {
        format!("{:02}:{:02} / {:02}:{:02}", cur / 60, cur % 60, total / 60, total % 60)
    }
}

/// Pure seek interaction + 90ms bar expand + 16ms drag throttle + 750ms rubberband lock state.
pub struct HudSeekState {
    pub is_seeking: bool,
    pub preview_pct: Option<f32>,
    pub last_drag_paint: Option<Instant>,
    pub last_drag_x: i32,
    pub bar_expand: f32,
    pub bar_expand_target: f32,
    pub bar_expand_from: f32,
    pub bar_expand_start: Instant,
    pub lock_until: Option<Instant>,
    pub lock_epoch_ms: u64,
    pub locked_pct: f32,
}

impl Default for HudSeekState {
    fn default() -> Self {
        Self {
            is_seeking: false,
            preview_pct: None,
            last_drag_paint: None,
            last_drag_x: i32::MIN,
            bar_expand: 0.0,
            bar_expand_target: 0.0,
            bar_expand_from: 0.0,
            bar_expand_start: Instant::now(),
            lock_until: None,
            lock_epoch_ms: 0,
            locked_pct: 0.0,
        }
    }
}

impl HudSeekState {
    pub fn should_repaint_drag(&mut self, now: Instant, phys_x: i32) -> bool {
        let moved = (phys_x - self.last_drag_x).abs() >= 1;
        let elapsed_ok = self
            .last_drag_paint
            .is_none_or(|prev| now.duration_since(prev) >= SEEK_DRAG_MIN_INTERVAL);
        if moved && elapsed_ok {
            self.last_drag_x = phys_x;
            self.last_drag_paint = Some(now);
            true
        } else {
            false
        }
    }

    pub fn set_expand_target(&mut self, target: f32, now: Instant) {
        let clamped = target.clamp(0.0, 1.0);
        if (self.bar_expand_target - clamped).abs() > 1e-4 {
            self.bar_expand_from = self.bar_expand;
            self.bar_expand_target = clamped;
            self.bar_expand_start = now;
        }
    }

    pub fn step_expand(&mut self, now: Instant) -> bool {
        if (self.bar_expand - self.bar_expand_target).abs() <= 1e-4 {
            return false;
        }
        let t = (now.duration_since(self.bar_expand_start).as_secs_f32() / BAR_EXPAND_SEC).clamp(0.0, 1.0);
        let ease = t * t * (3.0 - 2.0 * t);
        let next = if t >= 1.0 {
            self.bar_expand_target
        } else {
            self.bar_expand_from + (self.bar_expand_target - self.bar_expand_from) * ease
        };
        if (next - self.bar_expand).abs() > 0.004 || t >= 1.0 {
            self.bar_expand = next;
            true
        } else {
            false
        }
    }

    pub fn is_expanding(&self) -> bool {
        (self.bar_expand - self.bar_expand_target).abs() > 1e-4
    }

    pub fn arm_lock(&mut self, pct: f32, now: Instant, epoch_ms: u64) {
        self.locked_pct = pct.clamp(0.0, 1.0);
        self.lock_until = Some(now + SEEK_OPTIMISTIC_LOCK);
        self.lock_epoch_ms = epoch_ms;
    }

    pub fn resolve_incoming_progress(&mut self, now: Instant, incoming_pct: f32, incoming_epoch_ms: u64) -> f32 {
        if let Some(until) = self.lock_until {
            if now < until && incoming_epoch_ms <= self.lock_epoch_ms {
                return self.locked_pct;
            }
            self.lock_until = None;
        }
        incoming_pct.clamp(0.0, 1.0)
    }
}

/// Responsive HUD pill width:
/// - Plinth: flush-aligned to plinth visual width `clamp(w * 0.845, 220, 300)` (`260px` -> exact `220 DIP`).
/// - Naked: S-size (`<= 200 DIP`) uses compact `220 DIP`; M/L (`> 200 DIP`) uses `clamp(w * 0.92, 240, 300)`
///   so default `260px` naked keeps generous `240 DIP` typography while L-size (`360px`) scales to `300 DIP`.
pub fn compute_hud_pill_width_dip(widget_w_dip: f32, has_plinth: bool) -> f32 {
    if has_plinth {
        (widget_w_dip * PLINTH_HALF).round().clamp(HUD_PILL_MIN_W, HUD_PILL_MAX_W)
    } else if widget_w_dip <= 200.0 {
        HUD_PILL_MIN_W
    } else {
        (widget_w_dip * 0.92).round().clamp(240.0, HUD_PILL_MAX_W)
    }
}

pub fn build_hud_data(
    smtc: &SmtcSnapshot,
    local_playing: bool,
    light_theme: bool,
    raw_accent_rgb: [f32; 3],
    has_external_cover: bool,
    dynamic_accent: bool,
) -> HudRenderData {
    let accent_rgb = curate_hud_accent_rgb(raw_accent_rgb, light_theme, has_external_cover, dynamic_accent);
    if smtc.has_session {
        let src = friendly_source_name(&smtc.app_id);
        let artist = smtc.artist.trim().to_string();
        let progress = (smtc.end_sec > 0.0).then_some(smtc.progress);
        HudRenderData {
            title: if smtc.title.is_empty() { "Untitled".to_string() } else { smtc.title.clone() },
            artist,
            source: src,
            app_id: smtc.app_id.clone(),
            pill_w: HUD_PILL_W,
            has_session: true,
            is_playing: smtc.is_playing,
            can_toggle: smtc.can_toggle,
            can_prev: smtc.can_prev,
            can_next: smtc.can_next,
            can_seek: smtc.can_seek && smtc.end_sec > 0.0,
            progress,
            end_sec: smtc.end_sec,
            light_theme,
            is_sleeve: false,
            accent_rgb,
            hover_btn: None,
            hover_title: false,
            bar_expand: 0.0,
            seek_preview_pct: None,
        }
    } else {
        HudRenderData {
            title: "Vinyl Studio".to_string(),
            artist: if local_playing { "Visual Spin" } else { "Ready" }.to_string(),
            source: "No active player".to_string(),
            app_id: String::new(),
            pill_w: HUD_PILL_W,
            has_session: false,
            is_playing: local_playing,
            can_toggle: true,
            can_prev: false,
            can_next: false,
            can_seek: false,
            progress: None,
            end_sec: 0.0,
            light_theme,
            is_sleeve: false,
            accent_rgb,
            hover_btn: None,
            hover_title: false,
            bar_expand: 0.0,
            seek_preview_pct: None,
        }
    }
}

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
    pub pill_w_dip: u32,
    pub flipped_above: bool,
}

/// Visual anchor geometry for the companion hover HUD pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualLayoutMode {
    Naked,
    Plinth,
    Sleeve { flipped: bool },
}

impl VisualLayoutMode {
    #[cfg(test)]
    pub fn from_bool(has_plinth: bool) -> Self {
        if has_plinth { Self::Plinth } else { Self::Naked }
    }
    pub fn from_plinth(plinth: crate::config::PlinthKind, flipped: bool) -> Self {
        if plinth.is_sleeve() {
            Self::Sleeve { flipped }
        } else if plinth.has_plinth() {
            Self::Plinth
        } else {
            Self::Naked
        }
    }
}

/// Computes the rendered visual bounding box inside the transparent widget HWND
/// (`PLATTER_OUTER = 0.794` for naked disc, `PLINTH_HALF = 0.845` for plinth, or the exact
/// stationary square cardboard sleeve inside the `1.44×` wide Sleeve window).
pub fn visual_bounds_rect_for_mode(widget: RECT, mode: VisualLayoutMode) -> RECT {
    match mode {
        VisualLayoutMode::Sleeve { flipped } => {
            let w = widget.right - widget.left;
            let h = widget.bottom - widget.top;
            let sleeve_w = ((h as f32) * crate::sleeve::SLEEVE_HALF).round() as i32;
            let left_off = crate::sleeve::sleeve_left_offset_px(w, h, flipped);
            let inset_y = ((h as f32) * (1.0 - crate::sleeve::SLEEVE_HALF) * 0.5).round() as i32;
            RECT {
                left: widget.left + left_off,
                top: widget.top + inset_y,
                right: widget.left + left_off + sleeve_w,
                bottom: widget.bottom - inset_y,
            }
        }
        VisualLayoutMode::Plinth | VisualLayoutMode::Naked => {
            let extent = if mode == VisualLayoutMode::Plinth { PLINTH_HALF } else { PLATTER_OUTER };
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
    }
}

#[cfg(test)]
pub fn visual_bounds_rect(widget: RECT, has_plinth: bool) -> RECT {
    visual_bounds_rect_for_mode(widget, VisualLayoutMode::from_bool(has_plinth))
}

/// Anchors the responsive `220..=300 × 58` HUD pill body to the widget's *visual* bounding box
/// (never counting the `22 DIP` transparent shadow padding for flip or `rcWork` clamp checks).
pub fn compute_hud_placement_for_mode(
    widget: RECT,
    work: RECT,
    dpi: u32,
    mode: VisualLayoutMode,
) -> HudPlacement {
    let scale = dpi.max(96) as f32 / 96.0;
    let is_solid = mode != VisualLayoutMode::Naked;
    let widget_h_dip = (widget.bottom - widget.top) as f32 / scale;
    let pill_w_dip = match mode {
        VisualLayoutMode::Sleeve { .. } => {
            (widget_h_dip * crate::sleeve::SLEEVE_HALF).round().clamp(HUD_PILL_MIN_W, HUD_PILL_MAX_W)
        }
        _ => compute_hud_pill_width_dip((widget.right - widget.left) as f32 / scale, is_solid),
    };
    let pill_w = (pill_w_dip * scale).round() as i32;
    let pill_h = (HUD_PILL_H * scale).round() as i32;
    let pad = (HUD_SHADOW_PAD * scale).round() as i32;
    let gap = ((if is_solid { 11.0 } else { 13.0 }) * scale).round() as i32;
    let margin = (12.0 * scale).round() as i32;
    let vis = visual_bounds_rect_for_mode(widget, mode);

    let optical_dx = if is_solid {
        0
    } else {
        ((widget_h_dip * 0.012).round() * scale).round() as i32
    };
    let center_x = (vis.left + vis.right) / 2 + optical_dx;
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
        pill_w_dip: pill_w_dip.round() as u32,
        flipped_above,
    }
}

#[cfg(test)]
pub fn compute_hud_placement(widget: RECT, work: RECT, dpi: u32, has_plinth: bool) -> HudPlacement {
    compute_hud_placement_for_mode(widget, work, dpi, VisualLayoutMode::from_bool(has_plinth))
}

/// Union hit test covering the widget, the HUD pill, and a normalized union bridge between the
/// visual edge and the pill so diagonal entry on flipped 160px widgets never dismisses prematurely.
pub fn is_cursor_in_hover_zone_for_mode(
    pt: (i32, i32),
    widget: RECT,
    placement: &HudPlacement,
    dpi: u32,
    mode: VisualLayoutMode,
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
    let vis = visual_bounds_rect_for_mode(widget, mode);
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

#[cfg(test)]
pub fn is_cursor_in_hover_zone(
    pt: (i32, i32),
    widget: RECT,
    placement: &HudPlacement,
    dpi: u32,
    has_plinth: bool,
) -> bool {
    is_cursor_in_hover_zone_for_mode(pt, widget, placement, dpi, VisualLayoutMode::from_bool(has_plinth))
}
