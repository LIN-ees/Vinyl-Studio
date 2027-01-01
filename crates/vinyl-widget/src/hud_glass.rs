//! Decoupled HUD surface appearance contract (`HudSurfaceStyle`), exact G2 Squircle (`n = 3.6`)
//! Direct2D geometry, dual `10:30` / `4:30` prism rim highlights, and fast analytical drop shadow.
//! Designed so `v0.6.0` can swap `UpdateLayeredWindow` for `Windows.UI.Composition`
//! `HostBackdropBrush` without rewriting layout or surface tokens.

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows_numerics::Vector2;

pub const SQUIRCLE_N: f32 = 3.6;
pub const SLEEVE_HUD_RADIUS: f32 = 22.0;
pub const TURNTABLE_HUD_RADIUS: f32 = 11.5;

#[derive(Debug, Clone, Copy)]
pub struct HudSurfaceStyle {
    pub corner_r: f32,
    pub squircle_n: f32,
    pub bg: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub hi_1030_peak: D2D1_COLOR_F,
    pub hi_1030_mid: D2D1_COLOR_F,
    pub hi_430_peak: D2D1_COLOR_F,
    #[allow(dead_code)]
    pub light_theme: bool,
}

#[inline]
fn col(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

impl HudSurfaceStyle {
    /// Builds the `v0.5.0` high-opacity matte dual-prism surface style (`#14161D @ 94%` dark,
    /// `#FAF8F5 @ 95%` light, each gently tinted by `3.5%` cover color).
    pub fn for_hud(is_sleeve: bool, light_theme: bool, tint_rgb: [f32; 3]) -> Self {
        let corner_r = if is_sleeve { SLEEVE_HUD_RADIUS } else { TURNTABLE_HUD_RADIUS };
        let k = 0.035f32;
        if light_theme {
            let r = 0.980 * (1.0 - k) + tint_rgb[0].clamp(0.0, 1.0) * k;
            let g = 0.973 * (1.0 - k) + tint_rgb[1].clamp(0.0, 1.0) * k;
            let b = 0.961 * (1.0 - k) + tint_rgb[2].clamp(0.0, 1.0) * k;
            Self {
                corner_r,
                squircle_n: SQUIRCLE_N,
                bg: col(r, g, b, 0.95),
                border: col(0.149, 0.125, 0.094, 0.115),
                hi_1030_peak: col(1.0, 1.0, 1.0, 0.86),
                hi_1030_mid: col(1.0, 1.0, 1.0, 0.28),
                hi_430_peak: col(1.0, 1.0, 1.0, 0.14),
                light_theme: true,
            }
        } else {
            let r = 0.078 * (1.0 - k) + tint_rgb[0].clamp(0.0, 1.0) * k;
            let g = 0.086 * (1.0 - k) + tint_rgb[1].clamp(0.0, 1.0) * k;
            let b = 0.114 * (1.0 - k) + tint_rgb[2].clamp(0.0, 1.0) * k;
            Self {
                corner_r,
                squircle_n: SQUIRCLE_N,
                bg: col(r, g, b, 0.94),
                border: col(1.0, 1.0, 1.0, 0.11),
                hi_1030_peak: col(1.0, 1.0, 1.0, 0.34),
                hi_1030_mid: col(1.0, 1.0, 1.0, 0.08),
                hi_430_peak: col(1.0, 1.0, 1.0, 0.13),
                light_theme: false,
            }
        }
    }
}

/// Generates a closed G2-continuous superellipse-corner (`n = 3.6`) `ID2D1PathGeometry` with configurable segments/corner.
pub fn build_squircle_path_steps(
    d2d: &ID2D1Factory,
    rect: D2D_RECT_F,
    radius: f32,
    n: f32,
    steps: usize,
) -> Option<ID2D1PathGeometry> {
    let w = (rect.right - rect.left).max(1.0);
    let h = (rect.bottom - rect.top).max(1.0);
    let r = radius.clamp(1.0, w.min(h) * 0.5);
    let inv_n = 1.0 / n.max(2.0);
    let segs = steps.max(4);
    let corners = [
        (rect.right - r, rect.top + r, 0.0f32, std::f32::consts::FRAC_PI_2),
        (rect.left + r, rect.top + r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (rect.left + r, rect.bottom - r, std::f32::consts::PI, std::f32::consts::PI * 1.5),
        (rect.right - r, rect.bottom - r, std::f32::consts::PI * 1.5, std::f32::consts::TAU),
    ];

    unsafe {
        let geom = d2d.CreatePathGeometry().ok()?;
        let sink = geom.Open().ok()?;
        let mut started = false;
        for (cx, cy, a0, a1) in corners {
            for s in 0..=segs {
                let a = a0 + (a1 - a0) * (s as f32 / segs as f32);
                let ca = a.cos();
                let sa = a.sin();
                let ox = ca.signum() * ca.abs().powf(2.0 * inv_n) * r;
                let oy = -sa.signum() * sa.abs().powf(2.0 * inv_n) * r;
                let pt = Vector2 { X: cx + ox, Y: cy + oy };
                if !started {
                    sink.BeginFigure(pt, D2D1_FIGURE_BEGIN_FILLED);
                    started = true;
                } else {
                    sink.AddLine(pt);
                }
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
        Some(geom)
    }
}

/// Generates a closed G2-continuous superellipse-corner (`n = 3.6`) `ID2D1PathGeometry` (10 segments/corner).
pub fn build_squircle_path(
    d2d: &ID2D1Factory,
    rect: D2D_RECT_F,
    radius: f32,
    n: f32,
) -> Option<ID2D1PathGeometry> {
    build_squircle_path_steps(d2d, rect, radius, n, 10)
}

fn inset_rect(r: D2D_RECT_F, d: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d }
}

/// Draws the matte tinted Squircle fill, dual `10:30` / `4:30` prism rim highlights, and perimeter border.
pub fn draw_hud_glass_surface(
    d2d: &ID2D1Factory,
    rt: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    style: &HudSurfaceStyle,
) {
    let pill_w = rect.right - rect.left;
    let Some(outer) = build_squircle_path(d2d, rect, style.corner_r, style.squircle_n) else {
        return;
    };
    let Some(inner_hi) = build_squircle_path(
        d2d,
        inset_rect(rect, 1.15),
        (style.corner_r - 1.15).max(1.0),
        style.squircle_n,
    ) else {
        return;
    };
    let Some(border_path) = build_squircle_path(
        d2d,
        inset_rect(rect, 0.5),
        (style.corner_r - 0.5).max(1.0),
        style.squircle_n,
    ) else {
        return;
    };

    unsafe {
        if let Ok(br_bg) = rt.CreateSolidColorBrush(&style.bg, None) {
            rt.FillGeometry(&outer, &br_bg, None);
        }
        // Primary 10:30 prism chamfer highlight wrapping smoothly across upper Squircle curvature.
        let s1 = [
            D2D1_GRADIENT_STOP { position: 0.0, color: style.hi_1030_peak },
            D2D1_GRADIENT_STOP { position: 0.28, color: style.hi_1030_mid },
            D2D1_GRADIENT_STOP { position: 0.56, color: col(1.0, 1.0, 1.0, 0.0) },
        ];
        if let Ok(gsc) = rt.CreateGradientStopCollection(&s1, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: rect.left + pill_w * 0.20, Y: rect.top + 0.5 },
                endPoint: Vector2 { X: rect.left + pill_w * 0.62, Y: rect.bottom - 0.5 },
            };
            if let Ok(br) = rt.CreateLinearGradientBrush(&props, None, &gsc) {
                rt.DrawGeometry(&inner_hi, &br, 1.0, None);
            }
        }
        // Secondary 4:30 counter-reflection rim (gives thick optical bevel presence).
        let s2 = [
            D2D1_GRADIENT_STOP { position: 0.0, color: style.hi_430_peak },
            D2D1_GRADIENT_STOP { position: 0.32, color: col(1.0, 1.0, 1.0, 0.0) },
        ];
        if let Ok(gsc2) = rt.CreateGradientStopCollection(&s2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
            let props2 = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: rect.right - pill_w * 0.14, Y: rect.bottom - 0.5 },
                endPoint: Vector2 { X: rect.left + pill_w * 0.45, Y: rect.top + 0.5 },
            };
            if let Ok(br2) = rt.CreateLinearGradientBrush(&props2, None, &gsc2) {
                rt.DrawGeometry(&inner_hi, &br2, 1.0, None);
            }
        }
        if let Ok(br_bd) = rt.CreateSolidColorBrush(&style.border, None) {
            rt.DrawGeometry(&border_path, &br_bd, 0.9, None);
        }
    }
}

/// Draws ONLY the dual `10:30` / `4:30` prism rim highlights and perimeter border (20 segs/corner),
/// leaving the interior strictly transparent for `HostBackdropBrush` composition underneath.
pub fn draw_hud_prism_rims_only(
    d2d: &ID2D1Factory,
    rt: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    style: &HudSurfaceStyle,
) {
    let pill_w = rect.right - rect.left;
    let Some(inner_hi) = build_squircle_path_steps(
        d2d,
        inset_rect(rect, 1.05),
        (style.corner_r - 1.05).max(1.0),
        style.squircle_n,
        20,
    ) else {
        return;
    };
    let Some(border_path) = build_squircle_path_steps(
        d2d,
        inset_rect(rect, 0.45),
        (style.corner_r - 0.45).max(1.0),
        style.squircle_n,
        20,
    ) else {
        return;
    };

    unsafe {
        // Primary 10:30 prism chamfer highlight wrapping smoothly across upper Squircle curvature.
        let s1 = [
            D2D1_GRADIENT_STOP { position: 0.0, color: style.hi_1030_peak },
            D2D1_GRADIENT_STOP { position: 0.28, color: style.hi_1030_mid },
            D2D1_GRADIENT_STOP { position: 0.56, color: col(1.0, 1.0, 1.0, 0.0) },
        ];
        if let Ok(gsc) = rt.CreateGradientStopCollection(&s1, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: rect.left + pill_w * 0.20, Y: rect.top + 0.5 },
                endPoint: Vector2 { X: rect.left + pill_w * 0.62, Y: rect.bottom - 0.5 },
            };
            if let Ok(br) = rt.CreateLinearGradientBrush(&props, None, &gsc) {
                rt.DrawGeometry(&inner_hi, &br, 1.05, None);
            }
        }
        // Secondary 4:30 counter-reflection rim.
        let s2 = [
            D2D1_GRADIENT_STOP { position: 0.0, color: style.hi_430_peak },
            D2D1_GRADIENT_STOP { position: 0.32, color: col(1.0, 1.0, 1.0, 0.0) },
        ];
        if let Ok(gsc2) = rt.CreateGradientStopCollection(&s2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
            let props2 = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: rect.right - pill_w * 0.14, Y: rect.bottom - 0.5 },
                endPoint: Vector2 { X: rect.left + pill_w * 0.45, Y: rect.top + 0.5 },
            };
            if let Ok(br2) = rt.CreateLinearGradientBrush(&props2, None, &gsc2) {
                rt.DrawGeometry(&inner_hi, &br2, 1.05, None);
            }
        }
        if let Ok(br_bd) = rt.CreateSolidColorBrush(&style.border, None) {
            rt.DrawGeometry(&border_path, &br_bd, 0.95, None);
        }
    }
}

/// Exact superellipse-corner squircle signed distance (`<= 0.0` strictly inside `n`-squircle).
/// Prevents the `1.112 DIP` corner shadow bleed of the `0.72 * corner_r` rounded-box approximation.
#[inline]
pub fn exact_squircle_sdf(
    lx: f32,
    ly: f32,
    cx: f32,
    cy: f32,
    pill_w: f32,
    pill_h: f32,
    corner_r: f32,
    n: f32,
) -> f32 {
    let r = corner_r.clamp(1.0, pill_w.min(pill_h) * 0.5);
    let ax = (lx - cx).abs();
    let ay = (ly - cy).abs();
    let bx = pill_w * 0.5 - r;
    let by = pill_h * 0.5 - r;
    if ax <= bx && ay <= by {
        (ax - pill_w * 0.5).max(ay - pill_h * 0.5)
    } else if ax <= bx {
        ay - pill_h * 0.5
    } else if ay <= by {
        ax - pill_w * 0.5
    } else {
        let ux = (ax - bx) / r;
        let uy = (ay - by) / r;
        let n_eff = n.max(2.0);
        let rho = (ux.powf(n_eff) + uy.powf(n_eff)).powf(1.0 / n_eff);
        (rho - 1.0) * r
    }
}

/// Renders a standalone hollow `10:30` Gaussian CDF drop shadow (`32bppPBGRA`).
/// Strictly enforces `alpha == 0` everywhere inside `exact_squircle_sdf <= 0.0` so `ContainerVisual`
/// group opacity fades never bleed dark interior shadow through semi-transparent `HostBackdropBrush`.
#[allow(clippy::too_many_arguments)]
pub fn render_hollow_squircle_shadow_pbgra(
    phys_w: u32,
    phys_h: u32,
    dpi: u32,
    pill_w: f32,
    pill_h: f32,
    shadow_pad: f32,
    corner_r: f32,
    squircle_n: f32,
    light_theme: bool,
) -> Vec<u8> {
    let mut pixels = vec![0u8; (phys_w * phys_h * 4) as usize];
    let scale = dpi.max(96) as f32 / 96.0;
    let cx = shadow_pad + pill_w * 0.5;
    let cy_pill = shadow_pad + pill_h * 0.5;
    let sigma = 4.6f32;
    let max_r = 16.5f32;
    let win_span = 5.5f32;

    let (off_x, off_y, shrink, peak_a, sh_r, sh_g, sh_b) = if light_theme {
        (3.0f32, 5.5f32, 1.5f32, 0.14f32, 50.0 / 255.0, 42.0 / 255.0, 32.0 / 255.0)
    } else {
        (2.4f32, 4.8f32, 1.2f32, 0.44f32, 0.0f32, 0.0f32, 0.0f32)
    };
    let cx_shadow = cx + off_x;
    let cy_shadow = cy_pill + off_y;

    for py in 0..phys_h {
        let ly = (py as f32 + 0.5) / scale;
        let row_off = (py * phys_w * 4) as usize;
        for px in 0..phys_w {
            let lx = (px as f32 + 0.5) / scale;
            let d_exact = exact_squircle_sdf(lx, ly, cx, cy_pill, pill_w, pill_h, corner_r, squircle_n);
            if d_exact <= 0.0 {
                continue;
            }
            let d_sh = exact_squircle_sdf(lx, ly, cx_shadow, cy_shadow, pill_w, pill_h, corner_r, squircle_n) + shrink;
            if d_sh >= max_r {
                continue;
            }
            let ot = (d_exact * scale).clamp(0.0, 1.0);
            let outside_mask = ot * ot * (3.0 - 2.0 * ot);
            let wt = ((max_r - d_sh) / win_span).clamp(0.0, 1.0);
            let win = wt * wt * (3.0 - 2.0 * wt);
            let x = (d_sh / sigma).clamp(-5.0, 5.0);
            let cdf = 0.5 * (1.0 - (0.797_884_56 * x * (1.0 + 0.044_715 * x * x)).tanh());
            let sa = (peak_a * cdf * win * outside_mask).clamp(0.0, 1.0);
            if sa <= 0.0 {
                continue;
            }
            let idx = row_off + (px * 4) as usize;
            pixels[idx] = (sh_b * sa * 255.0).round() as u8;
            pixels[idx + 1] = (sh_g * sa * 255.0).round() as u8;
            pixels[idx + 2] = (sh_r * sa * 255.0).round() as u8;
            pixels[idx + 3] = (sa * 255.0).round() as u8;
        }
    }
    pixels
}

/// Fast analytical 10:30 Gaussian CDF rounded-box shadow (`r_eff = corner_r * 0.72` approximates
/// `n = 3.6` Squircle at `sigma = 4.6 DIP` with zero CPU superellipse per-pixel cost!).
pub fn composite_squircle_shadow_under(
    pixels: &mut [u8],
    phys_w: u32,
    phys_h: u32,
    dpi: u32,
    pill_w: f32,
    pill_h: f32,
    shadow_pad: f32,
    corner_r: f32,
    light_theme: bool,
) {
    let scale = dpi.max(96) as f32 / 96.0;
    let rad = (corner_r * 0.72).min(pill_h * 0.5);
    let cx = shadow_pad + pill_w * 0.5;
    let cy_pill = shadow_pad + pill_h * 0.5;
    let hx = pill_w * 0.5 - rad;
    let hy = pill_h * 0.5 - rad;
    let sigma = 4.6f32;
    let max_r = 16.5f32;
    let win_span = 5.5f32;

    let (off_x, off_y, shrink, peak_a, sh_r, sh_g, sh_b) = if light_theme {
        (3.0f32, 5.5f32, 1.5f32, 0.14f32, 50.0 / 255.0, 42.0 / 255.0, 32.0 / 255.0)
    } else {
        (2.4f32, 4.8f32, 1.2f32, 0.44f32, 0.0f32, 0.0f32, 0.0f32)
    };
    let cx_shadow = cx + off_x;
    let cy_shadow = cy_pill + off_y;

    for py in 0..phys_h {
        let ly = (py as f32 + 0.5) / scale;
        let qy_pill = (ly - cy_pill).abs() - hy;
        let qy_sh = (ly - cy_shadow).abs() - hy;
        let row_off = (py * phys_w * 4) as usize;
        for px in 0..phys_w {
            let lx = (px as f32 + 0.5) / scale;
            let qx_pill = (lx - cx).abs() - hx;
            let pill_d = qx_pill.max(0.0).hypot(qy_pill.max(0.0)) + qx_pill.max(qy_pill).min(0.0) - rad;
            if pill_d <= -0.5 {
                continue;
            }
            let qx_sh = (lx - cx_shadow).abs() - hx;
            let d_sh = qx_sh.max(0.0).hypot(qy_sh.max(0.0)) + qx_sh.max(qy_sh).min(0.0) - rad + shrink;
            if d_sh >= max_r {
                continue;
            }
            let ot = (pill_d + 0.5).clamp(0.0, 1.0);
            let outside_mask = ot * ot * (3.0 - 2.0 * ot);
            let wt = ((max_r - d_sh) / win_span).clamp(0.0, 1.0);
            let win = wt * wt * (3.0 - 2.0 * wt);
            let x = d_sh / sigma;
            let cdf = 0.5 * (1.0 - (0.797_884_56 * x * (1.0 + 0.044_715 * x * x)).tanh());
            let sa = (peak_a * cdf * win * outside_mask).clamp(0.0, 1.0);
            if sa <= 0.0 {
                continue;
            }
            let idx = row_off + (px * 4) as usize;
            let fg_b = pixels[idx] as f32 / 255.0;
            let fg_g = pixels[idx + 1] as f32 / 255.0;
            let fg_r = pixels[idx + 2] as f32 / 255.0;
            let fg_a = pixels[idx + 3] as f32 / 255.0;
            let inv_fg = 1.0 - fg_a;
            let out_a = (fg_a + sa * inv_fg).clamp(0.0, 1.0);
            pixels[idx] = ((fg_b + sh_b * sa * inv_fg).clamp(0.0, out_a) * 255.0).round() as u8;
            pixels[idx + 1] = ((fg_g + sh_g * sa * inv_fg).clamp(0.0, out_a) * 255.0).round() as u8;
            pixels[idx + 2] = ((fg_r + sh_r * sa * inv_fg).clamp(0.0, out_a) * 255.0).round() as u8;
            pixels[idx + 3] = (out_a * 255.0).round() as u8;
        }
    }
}
