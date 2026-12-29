//! Pure-software Direct2D + Grayscale DirectWrite + WIC renderer for the companion hover HUD pill.
//! - Forces `D2D1_RENDER_TARGET_TYPE_SOFTWARE` (zero D3D11/DXGI hardware device, zero dGPU wake).
//! - Forces `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` so ClearType never punches holes in layered Alpha.
//! - Reserves 22 logical px shadow padding on all 4 sides so 10:30 soft drop shadow never clips.

use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteInlineObject, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use crate::hud_layout::{compact_source_name, format_timecode};
pub use crate::hud_layout::{hud_btn_centers, hud_vertical_layout, HudButton};
#[cfg(test)]
pub use crate::hud_layout::hit_test_hud_button;
use crate::palette::{curate_hud_accent_rgb, DARK_AMBER_RGB, LIGHT_AMBER_RGB};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

pub const HUD_PILL_W: f32 = 260.0;
pub const HUD_PILL_H: f32 = 58.0;
pub const HUD_SHADOW_PAD: f32 = 22.0;
pub const HUD_TOTAL_H: f32 = HUD_PILL_H + HUD_SHADOW_PAD * 2.0; // 102.0

#[derive(Debug, Clone, PartialEq)]
pub struct HudRenderData {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub app_id: String,
    pub pill_w: f32,
    pub has_session: bool,
    pub is_playing: bool,
    pub can_toggle: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_seek: bool,
    /// `Some(0.0..=1.0)` only when `has_session && end_sec > 0.0`.
    pub progress: Option<f32>,
    pub end_sec: f64,
    pub light_theme: bool,
    pub accent_rgb: [f32; 3],
    pub hover_btn: Option<HudButton>,
    pub hover_title: bool,
    pub bar_expand: f32,
    pub seek_preview_pct: Option<f32>,
}

impl HudRenderData {
    #[cfg(test)]
    pub fn formatted_subtitle(&self) -> String {
        let src = if self.pill_w <= 225.0 {
            compact_source_name(&self.source)
        } else {
            self.source.as_str()
        };
        let artist = self.artist.trim();
        if artist.is_empty() {
            src.to_string()
        } else if src.is_empty() {
            artist.to_string()
        } else {
            format!("{artist} · {src}")
        }
    }
}

impl Default for HudRenderData {
    fn default() -> Self {
        Self {
            title: "Vinyl Studio".to_string(),
            artist: "Ready".to_string(),
            source: "No active player".to_string(),
            app_id: String::new(),
            pill_w: HUD_PILL_W,
            has_session: false,
            is_playing: false,
            can_toggle: true,
            can_prev: false,
            can_next: false,
            can_seek: false,
            progress: None,
            end_sec: 0.0,
            light_theme: false,
            accent_rgb: DARK_AMBER_RGB,
            hover_btn: None,
            hover_title: false,
            bar_expand: 0.0,
            seek_preview_pct: None,
        }
    }
}

#[allow(dead_code)]
pub fn sample_preview_hud_data(light_theme: bool) -> HudRenderData {
    sample_preview_hud_data_custom(light_theme, false, false, false, false)
}

pub fn sample_preview_hud_data_custom(
    light_theme: bool,
    no_progress: bool,
    long_artist: bool,
    seek_preview: bool,
    accent_demo: bool,
) -> HudRenderData {
    let raw_accent = if accent_demo || seek_preview {
        [0.14, 0.72, 0.62] // Curated OKLab teal-emerald demo cover accent
    } else {
        DARK_AMBER_RGB
    };
    let accent_rgb = curate_hud_accent_rgb(raw_accent, light_theme, accent_demo || seek_preview, true);
    let end_sec = if no_progress { 0.0 } else { 226.0 };
    let prog = (!no_progress).then_some(0.42);
    HudRenderData {
        title: if long_artist {
            "千里之外 (Live Extended)".to_string()
        } else {
            "夜曲 ☾".to_string()
        },
        artist: if long_artist {
            "周杰伦 / 费玉清 feat. 极长联名艺术家".to_string()
        } else {
            "周杰伦".to_string()
        },
        source: if seek_preview { "Spotify" } else { "NetEase Music" }.to_string(),
        app_id: String::new(),
        pill_w: HUD_PILL_W,
        has_session: true,
        is_playing: true,
        can_toggle: true,
        can_prev: true,
        can_next: true,
        can_seek: seek_preview && !no_progress,
        progress: prog,
        end_sec,
        light_theme,
        accent_rgb,
        hover_btn: None,
        hover_title: false,
        bar_expand: if seek_preview && !no_progress { 1.0 } else { 0.0 },
        seek_preview_pct: (seek_preview && !no_progress).then_some(0.42),
    }
}

/// Composites an analytical 10:30 Gaussian CDF (`1 - Phi(d / sigma)`) rounded-box SDF drop shadow
/// *under* the premultiplied BGRA foreground (`DST_OVER`). Uses a warm brown-gray tint in light
/// mode (`rgb(50, 42, 32)`), a smooth `smoothstep(-0.5, 0.5, pill_d)` inner edge mask to prevent
/// 1px dark seams on D2D anti-aliased corners, and a smooth outer window forcing strict zero alpha
/// on all 4 outer borders (`max_r = 16.5` inside `HUD_SHADOW_PAD = 22.0`).
pub fn composite_sdf_shadow_under(
    pixels: &mut [u8],
    phys_w: u32,
    phys_h: u32,
    dpi: u32,
    pill_w: f32,
    light_theme: bool,
) {
    let scale = dpi.max(96) as f32 / 96.0;
    let rad = 14.0f32;
    let cx = HUD_SHADOW_PAD + pill_w * 0.5;
    let cy_pill = HUD_SHADOW_PAD + HUD_PILL_H * 0.5;
    let hx = pill_w * 0.5 - rad;
    let hy = HUD_PILL_H * 0.5 - rad;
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
                continue; // Never darken through the matte pill interior.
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
            let out_b = (fg_b + sh_b * sa * inv_fg).clamp(0.0, out_a);
            let out_g = (fg_g + sh_g * sa * inv_fg).clamp(0.0, out_a);
            let out_r = (fg_r + sh_r * sa * inv_fg).clamp(0.0, out_a);
            pixels[idx] = (out_b * 255.0).round() as u8;
            pixels[idx + 1] = (out_g * 255.0).round() as u8;
            pixels[idx + 2] = (out_r * 255.0).round() as u8;
            pixels[idx + 3] = (out_a * 255.0).round() as u8;
        }
    }
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub struct HudRenderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    fmt_title: IDWriteTextFormat,
    fmt_sub: IDWriteTextFormat,
    ellipsis_sub: IDWriteInlineObject,
    _ellipsis_title: IDWriteInlineObject,
}

impl HudRenderer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("WIC factory failed: {e}"))?;

            let fmt_title = dwrite
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!(""),
                )
                .map_err(|e| format!("CreateTextFormat title failed: {e}"))?;
            let _ = fmt_title.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = fmt_title.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt_title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let ellipsis_title = dwrite
                .CreateEllipsisTrimmingSign(&fmt_title)
                .map_err(|e| format!("CreateEllipsisTrimmingSign title failed: {e}"))?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt_title.SetTrimming(&trim, Some(&ellipsis_title));

            let fmt_sub = dwrite
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    10.5,
                    w!(""),
                )
                .map_err(|e| format!("CreateTextFormat sub failed: {e}"))?;
            let _ = fmt_sub.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = fmt_sub.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt_sub.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let ellipsis_sub = dwrite
                .CreateEllipsisTrimmingSign(&fmt_sub)
                .map_err(|e| format!("CreateEllipsisTrimmingSign sub failed: {e}"))?;
            let _ = fmt_sub.SetTrimming(&trim, Some(&ellipsis_sub));

            Ok(Self {
                d2d,
                dwrite,
                wic,
                fmt_title,
                fmt_sub,
                ellipsis_sub,
                _ellipsis_title: ellipsis_title,
            })
        }
    }

    fn make_triangle(&self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) -> Option<ID2D1PathGeometry> {
        unsafe {
            let geom = self.d2d.CreatePathGeometry().ok()?;
            let sink = geom.Open().ok()?;
            sink.BeginFigure(v2(p0.0, p0.1), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(v2(p1.0, p1.1));
            sink.AddLine(v2(p2.0, p2.1));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            Some(geom)
        }
    }

    /// Renders the responsive pill + soft drop shadow into a premultiplied BGRA byte buffer (`32bppPBGRA`).
    pub fn render_pbgra(&self, dpi: u32, data: &HudRenderData) -> Result<(u32, u32, Vec<u8>), String> {
        let dpi_clamped = dpi.max(96);
        let scale = dpi_clamped as f32 / 96.0;
        let pill_w = data.pill_w.clamp(220.0, 300.0);
        let phys_w = ((pill_w + HUD_SHADOW_PAD * 2.0) * scale).round() as u32;
        let phys_h = (HUD_TOTAL_H * scale).round() as u32;

        unsafe {
            let bmp = self
                .wic
                .CreateBitmap(
                    phys_w,
                    phys_h,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnDemand,
                )
                .map_err(|e| format!("WIC CreateBitmap failed: {e}"))?;

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi_clamped as f32,
                dpiY: dpi_clamped as f32,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt: ID2D1RenderTarget = self
                .d2d
                .CreateWicBitmapRenderTarget(&bmp, &props)
                .map_err(|e| format!("CreateWicBitmapRenderTarget failed: {e}"))?;
            // Mandatory: prevent ClearType from corrupting layered window alpha channel.
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            rt.BeginDraw();
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));

            let pl = HUD_SHADOW_PAD;
            let pt = HUD_SHADOW_PAD;
            let pr = HUD_SHADOW_PAD + pill_w;
            let pb = HUD_SHADOW_PAD + HUD_PILL_H;
            let rad = 14.0;

            // High-opacity matte pill surface (honest finish without fake Backdrop blur).
            let (bg, border, hi_peak, hi_mid, fg_main, fg_sub, hover_bg, track_bg) = if data.light_theme {
                (
                    color(0.980, 0.973, 0.961, 0.95), // #FAF8F5 @ 95%
                    color(0.149, 0.125, 0.094, 0.10),
                    color(1.0, 1.0, 1.0, 0.84),
                    color(1.0, 1.0, 1.0, 0.24),
                    color(0.110, 0.106, 0.098, 0.96), // #1C1B19
                    color(0.420, 0.396, 0.365, 0.92), // #6B655D
                    color(0.0, 0.0, 0.0, 0.075),
                    color(0.0, 0.0, 0.0, 0.095),
                )
            } else {
                (
                    color(0.078, 0.086, 0.114, 0.91), // #14161D @ 91%
                    color(1.0, 1.0, 1.0, 0.11),
                    color(1.0, 1.0, 1.0, 0.11),
                    color(1.0, 1.0, 1.0, 0.025),
                    color(0.949, 0.957, 0.973, 0.96), // #F2F4F8
                    color(0.604, 0.635, 0.698, 0.90), // #9AA2B2
                    color(1.0, 1.0, 1.0, 0.105),
                    color(1.0, 1.0, 1.0, 0.105),
                )
            };

            let pill_rr = D2D1_ROUNDED_RECT {
                rect: rect(pl, pt, pr, pb),
                radiusX: rad,
                radiusY: rad,
            };
            if let Ok(br_bg) = rt.CreateSolidColorBrush(&bg, None) {
                rt.FillRoundedRectangle(&pill_rr, &br_bg);
            }
            // CNC angled 10:30 inner chamfer highlight wrapping smoothly around upper rounded corners.
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: hi_peak },
                D2D1_GRADIENT_STOP { position: 0.26, color: hi_mid },
                D2D1_GRADIENT_STOP { position: 0.58, color: color(1.0, 1.0, 1.0, 0.0) },
            ];
            if let Ok(gsc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: v2(pl + pill_w * 0.32, pt + 1.0),
                    endPoint: v2(pl + pill_w * 0.54, pb - 1.0),
                };
                if let Ok(br_hi) = rt.CreateLinearGradientBrush(&props, None, &gsc) {
                    let hi_rr = D2D1_ROUNDED_RECT {
                        rect: rect(pl + 1.25, pt + 1.25, pr - 1.25, pb - 1.25),
                        radiusX: rad - 1.25,
                        radiusY: rad - 1.25,
                    };
                    rt.DrawRoundedRectangle(&hi_rr, &br_hi, 1.0, None);
                }
            }
            if let Ok(br_bd) = rt.CreateSolidColorBrush(&border, None) {
                let bd_rr = D2D1_ROUNDED_RECT {
                    rect: rect(pl + 0.5, pt + 0.5, pr - 0.5, pb - 0.5),
                    radiusX: rad - 0.5,
                    radiusY: rad - 0.5,
                };
                rt.DrawRoundedRectangle(&bd_rr, &br_bd, 1.0, None);
            }

            // Left text column (8.0 DIP strict breathing gap before Prev hitbox at pr - 81.0).
            let v = hud_vertical_layout(data.progress.is_some());
            let btn_cy = v.btn_cy;
            let (prev_cx, play_cx, next_cx) = hud_btn_centers(pill_w);
            let text_left = pl + 13.0;
            let text_right = pr - 89.0;
            let title_str = if data.title.trim().is_empty() {
                "Vinyl Studio"
            } else {
                data.title.as_str()
            };
            let title_u16: Vec<u16> = title_str.encode_utf16().collect();
            let title_col = if data.has_session && data.hover_title {
                if data.light_theme {
                    color(0.05, 0.045, 0.04, 1.0)
                } else {
                    color(1.0, 1.0, 1.0, 1.0)
                }
            } else {
                fg_main
            };
            if let Ok(br_main) = rt.CreateSolidColorBrush(&title_col, None) {
                rt.DrawText(
                    &title_u16,
                    &self.fmt_title,
                    &rect(text_left, v.title_top, text_right, v.title_bottom),
                    &br_main,
                    Default::default(),
                    Default::default(),
                );
            }

            let avail_full = (text_right - text_left).max(0.0);
            if let Some(sp) = data.seek_preview_pct.filter(|_| data.end_sec > 0.0) {
                let tc = format_timecode(sp as f64 * data.end_sec, data.end_sec);
                let tc_u16: Vec<u16> = tc.encode_utf16().collect();
                if let Ok(br_sub) = rt.CreateSolidColorBrush(&fg_main, None) {
                    rt.DrawText(
                        &tc_u16,
                        &self.fmt_sub,
                        &rect(text_left, v.sub_top, text_left + avail_full, v.sub_bottom),
                        &br_sub,
                        Default::default(),
                        Default::default(),
                    );
                }
            } else {
                let mut sub_left = text_left;
                if data.has_session && data.is_playing {
                    let dot_col = color(data.accent_rgb[0], data.accent_rgb[1], data.accent_rgb[2], 0.96);
                    if let Ok(br_dot) = rt.CreateSolidColorBrush(&dot_col, None) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: v2(text_left + 2.8, v.dot_cy),
                                radiusX: 2.5,
                                radiusY: 2.5,
                            },
                            &br_dot,
                        );
                    }
                    sub_left += 9.0;
                }
                // Two-segment subtitle: explicit NO_WRAP + trimmed metrics flush-mounts `· source` right after `…`.
                let display_source = if pill_w <= 225.0 {
                    compact_source_name(&data.source)
                } else {
                    data.source.as_str()
                };
                let artist_trim = data.artist.trim();
                let avail_w = (text_right - sub_left).max(0.0);
                if let Ok(br_sub) = rt.CreateSolidColorBrush(&fg_sub, None) {
                    if artist_trim.is_empty() {
                        let src_u16: Vec<u16> = display_source.encode_utf16().collect();
                        rt.DrawText(&src_u16, &self.fmt_sub, &rect(sub_left, v.sub_top, text_right, v.sub_bottom), &br_sub, Default::default(), Default::default());
                    } else if display_source.is_empty() {
                        let art_u16: Vec<u16> = artist_trim.encode_utf16().collect();
                        rt.DrawText(&art_u16, &self.fmt_sub, &rect(sub_left, v.sub_top, text_right, v.sub_bottom), &br_sub, Default::default(), Default::default());
                    } else {
                        let badge = format!(" · {display_source}");
                        let badge_u16: Vec<u16> = badge.encode_utf16().collect();
                        let artist_u16: Vec<u16> = artist_trim.encode_utf16().collect();
                        let measure_trimmed_w = |u16s: &[u16], max_w: f32| -> f32 {
                            let Ok(layout) = self.dwrite.CreateTextLayout(u16s, &self.fmt_sub, max_w.max(1.0), 24.0) else {
                                return 0.0;
                            };
                            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                            let trim = DWRITE_TRIMMING {
                                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                                delimiter: 0,
                                delimiterCount: 0,
                            };
                            let _ = layout.SetTrimming(&trim, Some(&self.ellipsis_sub));
                            let mut m = DWRITE_TEXT_METRICS::default();
                            if layout.GetMetrics(&mut m).is_ok() {
                                m.width.min(max_w).ceil()
                            } else {
                                0.0
                            }
                        };
                        let badge_nat = measure_trimmed_w(&badge_u16, 1000.0);
                        let min_artist_w = 32.0f32.min(avail_w * 0.45);
                        let max_badge_w = (avail_w - min_artist_w).max(0.0).min(avail_w * 0.62);
                        let badge_draw_w = badge_nat.min(max_badge_w);
                        let max_artist_w = (avail_w - badge_draw_w).max(0.0);
                        let artist_draw_w = measure_trimmed_w(&artist_u16, max_artist_w);
                        rt.DrawText(
                            &artist_u16,
                            &self.fmt_sub,
                            &rect(sub_left, v.sub_top, sub_left + max_artist_w, v.sub_bottom),
                            &br_sub,
                            Default::default(),
                            Default::default(),
                        );
                        let bx0 = (sub_left + artist_draw_w).min(sub_left + max_artist_w);
                        let bx1 = (bx0 + badge_draw_w + 2.0).min(text_right);
                        rt.DrawText(
                            &badge_u16,
                            &self.fmt_sub,
                            &rect(bx0, v.sub_top, bx1, v.sub_bottom),
                            &br_sub,
                            Default::default(),
                            Default::default(),
                        );
                    }
                }
            }

            // Right vector transport controls (Prev | Play/Pause | Next, 26 DIP pitch).
            let draw_hover = |btn: HudButton, cx: f32, enabled: bool| {
                if enabled && data.hover_btn == Some(btn) {
                    if let Ok(br_hv) = rt.CreateSolidColorBrush(&hover_bg, None) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: v2(cx, btn_cy), radiusX: 11.5, radiusY: 11.5 },
                            &br_hv,
                        );
                    }
                }
            };
            let btn_brush = |enabled: bool, strong: bool| {
                let alpha = if !enabled {
                    0.26
                } else if strong {
                    0.95
                } else {
                    0.72
                };
                let c = if data.light_theme {
                    color(0.110, 0.106, 0.098, alpha)
                } else {
                    color(0.949, 0.957, 0.973, alpha)
                };
                rt.CreateSolidColorBrush(&c, None)
            };

            // Prev icon
            draw_hover(HudButton::Prev, prev_cx, data.can_prev);
            if let Ok(br) = btn_brush(data.can_prev, false) {
                let bar = D2D1_ROUNDED_RECT {
                    rect: rect(prev_cx - 5.2, btn_cy - 4.8, prev_cx - 3.6, btn_cy + 4.8),
                    radiusX: 0.7,
                    radiusY: 0.7,
                };
                rt.FillRoundedRectangle(&bar, &br);
                if let Some(tri) = self.make_triangle(
                    (prev_cx - 3.2, btn_cy),
                    (prev_cx + 4.4, btn_cy - 4.8),
                    (prev_cx + 4.4, btn_cy + 4.8),
                ) {
                    rt.FillGeometry(&tri, &br, None);
                }
            }

            // Play / Pause icon
            draw_hover(HudButton::PlayPause, play_cx, data.can_toggle);
            if let Ok(br) = btn_brush(data.can_toggle, true) {
                if data.is_playing {
                    for dx in [-4.0f32, 1.4f32] {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: rect(play_cx + dx, btn_cy - 5.8, play_cx + dx + 2.6, btn_cy + 5.8),
                            radiusX: 0.9,
                            radiusY: 0.9,
                        };
                        rt.FillRoundedRectangle(&rr, &br);
                    }
                } else if let Some(tri) = self.make_triangle(
                    (play_cx - 3.8, btn_cy - 6.0),
                    (play_cx + 5.6, btn_cy),
                    (play_cx - 3.8, btn_cy + 6.0),
                ) {
                    rt.FillGeometry(&tri, &br, None);
                }
            }

            // Next icon
            draw_hover(HudButton::Next, next_cx, data.can_next);
            if let Ok(br) = btn_brush(data.can_next, false) {
                let bar = D2D1_ROUNDED_RECT {
                    rect: rect(next_cx + 3.6, btn_cy - 4.8, next_cx + 5.2, btn_cy + 4.8),
                    radiusX: 0.7,
                    radiusY: 0.7,
                };
                rt.FillRoundedRectangle(&bar, &br);
                if let Some(tri) = self.make_triangle(
                    (next_cx + 3.2, btn_cy),
                    (next_cx - 4.4, btn_cy - 4.8),
                    (next_cx - 4.4, btn_cy + 4.8),
                ) {
                    rt.FillGeometry(&tri, &br, None);
                }
            }

            // Bottom progress line (2.0 DIP rest -> 4.5 DIP expanded + 3.5 DIP thumb when seekable & hovered).
            if let Some(p) = data.progress {
                let pct = data.seek_preview_pct.unwrap_or(p).clamp(0.0, 1.0);
                let exp = if data.can_seek { data.bar_expand.clamp(0.0, 1.0) } else { 0.0 };
                let tx0 = pl + 14.0;
                let tx1 = pr - 14.0;
                let bar_h = 2.0 + 2.5 * exp;
                let track_bot = pb - 4.5;
                let ty = track_bot - bar_h;
                let r_tr = bar_h * 0.5;
                if let Ok(br_tr) = rt.CreateSolidColorBrush(&track_bg, None) {
                    let tr_rr = D2D1_ROUNDED_RECT {
                        rect: rect(tx0, ty, tx1, track_bot),
                        radiusX: r_tr,
                        radiusY: r_tr,
                    };
                    rt.FillRoundedRectangle(&tr_rr, &br_tr);
                }
                let fx = tx0 + (tx1 - tx0) * pct;
                let fill_col = color(data.accent_rgb[0], data.accent_rgb[1], data.accent_rgb[2], 0.94);
                if pct > 0.002 {
                    if let Ok(br_fl) = rt.CreateSolidColorBrush(&fill_col, None) {
                        let fl_rr = D2D1_ROUNDED_RECT {
                            rect: rect(tx0, ty, fx.max(tx0 + bar_h), track_bot),
                            radiusX: r_tr,
                            radiusY: r_tr,
                        };
                        rt.FillRoundedRectangle(&fl_rr, &br_fl);
                    }
                }
                if exp > 0.05 {
                    let thumb_r = 3.5 * exp;
                    let tcx = fx.clamp(tx0 + thumb_r, tx1 - thumb_r);
                    let tcy = ty + bar_h * 0.5;
                    let halo_c = if data.light_theme {
                        color(0.980, 0.973, 0.961, 0.96)
                    } else {
                        color(0.078, 0.086, 0.114, 0.96)
                    };
                    if let Ok(br_hl) = rt.CreateSolidColorBrush(&halo_c, None) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: v2(tcx, tcy), radiusX: thumb_r + 1.1, radiusY: thumb_r + 1.1 },
                            &br_hl,
                        );
                    }
                    if let Ok(br_th) = rt.CreateSolidColorBrush(&fill_col, None) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE { point: v2(tcx, tcy), radiusX: thumb_r, radiusY: thumb_r },
                            &br_th,
                        );
                    }
                }
                let _ = LIGHT_AMBER_RGB;
            }

            rt.EndDraw(None, None)
                .map_err(|e| format!("D2D EndDraw failed: {e}"))?;

            let stride = phys_w * 4;
            let mut pixels = vec![0u8; (stride * phys_h) as usize];
            bmp.CopyPixels(std::ptr::null(), stride, &mut pixels)
                .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;
            composite_sdf_shadow_under(&mut pixels, phys_w, phys_h, dpi_clamped, pill_w, data.light_theme);

            Ok((phys_w, phys_h, pixels))
        }
    }
}
