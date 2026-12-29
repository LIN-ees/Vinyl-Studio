//! Pure geometry, visual-bounds anchoring, hover-zone bridge math, and HUD data builder.
//! Zero Win32 windowing, GDI, or Direct2D dependencies so layout invariants stay fast to test.

use windows::Win32::Foundation::RECT;

use crate::hud_render::{HudRenderData, HUD_PILL_H, HUD_PILL_W, HUD_SHADOW_PAD};
use crate::media_source::friendly_source_name;
use crate::physics::{PLATTER_OUTER, PLINTH_HALF};
use crate::smtc::SmtcSnapshot;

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
