//! Perceptual OKLab color math & deterministic chroma-weighted K-Means++ palette extractor.
//! Exact 1:1 Rust port of `packages/vinyl-core/src/color/oklab.ts` (Björn Ottosson, 2020).
//! Stride-downsamples to <= 32x32 (<= 1,024 samples) so background extraction runs in < 0.25 ms.

pub const DARK_AMBER_RGB: [f32; 3] = [0.890, 0.600, 0.270]; // #E39945
pub const LIGHT_AMBER_RGB: [f32; 3] = [0.776, 0.455, 0.133]; // #C67422

fn oklab_to_linear_rgb(big_l: f32, a: f32, b: f32) -> [f32; 3] {
    let l_ = big_l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = big_l - 0.105_561_35 * a - 0.063_854_17 * b;
    let s_ = big_l - 0.089_484_18 * a - 1.291_485_5 * b;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
        -0.004_196_086_4 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn clamp_chroma_to_srgb_gamut(big_l: f32, a: f32, b: f32) -> [f32; 3] {
    let in_gamut = |rgb: [f32; 3]| rgb.iter().all(|&v| (0.0..=1.0).contains(&v));
    let full = oklab_to_linear_rgb(big_l, a, b);
    if in_gamut(full) {
        return [linear_to_srgb(full[0]), linear_to_srgb(full[1]), linear_to_srgb(full[2])];
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..10 {
        let mid = 0.5 * (lo + hi);
        if in_gamut(oklab_to_linear_rgb(big_l, a * mid, b * mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let safe = oklab_to_linear_rgb(big_l, a * lo, b * lo);
    [linear_to_srgb(safe[0]), linear_to_srgb(safe[1]), linear_to_srgb(safe[2])]
}

pub fn wcag_relative_luminance(srgb: [f32; 3]) -> f32 {
    0.2126 * srgb_to_linear(srgb[0])
        + 0.7152 * srgb_to_linear(srgb[1])
        + 0.0722 * srgb_to_linear(srgb[2])
}

pub fn wcag_contrast_ratio(c1: [f32; 3], c2: [f32; 3]) -> f32 {
    let l1 = wcag_relative_luminance(c1);
    let l2 = wcag_relative_luminance(c2);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Curates a HUD signal accent color from an album cover's OKLab accent:
/// - Preserves classic Braun amber on default `PRISM`, disabled toggle, or monochrome covers.
/// - Binary-searches chroma into the sRGB gamut (zero hue shift from hard RGB clamping).
/// - Enforces actual WCAG contrast ratio against dark (`#14161D`, >= 4.5:1) or light (`#FAF8F5`, >= 3.8:1).
/// - Nudges light-mode muddy yellows (`h in [80°, 115°]`) gracefully toward warm amber.
pub fn curate_hud_accent_rgb(
    accent_rgb: [f32; 3],
    light_theme: bool,
    has_external_cover: bool,
    dynamic_enabled: bool,
) -> [f32; 3] {
    let fallback = if light_theme { LIGHT_AMBER_RGB } else { DARK_AMBER_RGB };
    if !dynamic_enabled || !has_external_cover {
        return fallback;
    }
    let [l0, a0, b0] = rgb_to_oklab(accent_rgb[0], accent_rgb[1], accent_rgb[2]);
    let c0 = a0.hypot(b0);
    if c0 < 0.035 {
        return fallback;
    }
    let mut h_deg = b0.atan2(a0).to_degrees().rem_euclid(360.0);
    if light_theme && (80.0..=115.0).contains(&h_deg) {
        h_deg = 66.0 + (h_deg - 80.0) * 0.15;
    }
    let h_rad = h_deg.to_radians();
    let (bg, min_contrast, mut l, c, step_l) = if light_theme {
        ([0.980f32, 0.973, 0.961], 3.8f32, l0.clamp(0.47, 0.57), c0.clamp(0.10, 0.15), -0.025f32)
    } else {
        ([0.078f32, 0.086, 0.114], 4.5f32, l0.clamp(0.70, 0.80), c0.clamp(0.10, 0.16), 0.025f32)
    };
    let mut out = clamp_chroma_to_srgb_gamut(l, h_rad.cos() * c, h_rad.sin() * c);
    for _ in 0..8 {
        if wcag_contrast_ratio(out, bg) >= min_contrast {
            break;
        }
        l = (l + step_l).clamp(0.28, 0.92);
        out = clamp_chroma_to_srgb_gamut(l, h_rad.cos() * c, h_rad.sin() * c);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VinylPalette {
    pub base_tint: [f32; 3],
    pub swirl_accent: [f32; 3],
    pub rim_highlight: [f32; 3],
}

impl Default for VinylPalette {
    fn default() -> Self {
        Self {
            base_tint: [0.125, 0.19, 0.345],
            swirl_accent: [0.243, 0.447, 0.776],
            rim_highlight: [0.66, 0.808, 0.973],
        }
    }
}

impl VinylPalette {
    pub fn base_vec4(self) -> [f32; 4] {
        [self.base_tint[0], self.base_tint[1], self.base_tint[2], 1.0]
    }
    pub fn swirl_vec4(self) -> [f32; 4] {
        [
            self.swirl_accent[0],
            self.swirl_accent[1],
            self.swirl_accent[2],
            1.0,
        ]
    }
    pub fn rim_vec4(self) -> [f32; 4] {
        [
            self.rim_highlight[0],
            self.rim_highlight[1],
            self.rim_highlight[2],
            1.0,
        ]
    }

    pub fn lerp_oklab(from: Self, to: Self, t: f32) -> Self {
        let k = t.clamp(0.0, 1.0);
        if k <= 0.0 {
            return from;
        }
        if k >= 1.0 {
            return to;
        }
        Self {
            base_tint: lerp_oklab_srgb(from.base_tint, to.base_tint, k),
            swirl_accent: lerp_oklab_srgb(from.swirl_accent, to.swirl_accent, k),
            rim_highlight: lerp_oklab_srgb(from.rim_highlight, to.rim_highlight, k),
        }
    }
}

#[inline]
pub fn smoothstep01(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Perceptual OKLab interpolation between two sRGB triples with gamut-safe chroma clamping.
pub fn lerp_oklab_srgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let k = t.clamp(0.0, 1.0);
    if k <= 0.0 {
        return a;
    }
    if k >= 1.0 {
        return b;
    }
    let la = rgb_to_oklab(a[0], a[1], a[2]);
    let lb = rgb_to_oklab(b[0], b[1], b[2]);
    let big_l = la[0] + (lb[0] - la[0]) * k;
    let oa = la[1] + (lb[1] - la[1]) * k;
    let ob = la[2] + (lb[2] - la[2]) * k;
    clamp_chroma_to_srgb_gamut(big_l, oa, ob)
}

#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let x = c.clamp(0.0, 1.0);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

pub fn rgb_to_oklab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);

    let l = 0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb;
    let m = 0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb;
    let s = 0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_047 * s_,
        1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
        0.025_904_037 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
    ]
}

pub fn oklab_to_rgb(big_l: f32, a: f32, b: f32) -> [f32; 3] {
    let l_ = big_l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = big_l - 0.105_561_35 * a - 0.063_854_17 * b;
    let s_ = big_l - 0.089_484_18 * a - 1.291_485_5 * b;

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let lr = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s;
    let lg = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s;
    let lb = -0.004_196_086_4 * l - 0.703_418_6 * m + 1.707_614_7 * s;

    [linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb)]
}

#[inline]
fn chroma(lab: [f32; 3]) -> f32 {
    lab[1].hypot(lab[2])
}

#[inline]
fn hue(lab: [f32; 3]) -> f32 {
    lab[2].atan2(lab[1])
}

fn hue_diff_deg(h1: f32, h2: f32) -> f32 {
    let mut d = (h1 - h2).abs();
    if d > std::f32::consts::PI {
        d = std::f32::consts::TAU - d;
    }
    d.to_degrees()
}

fn clamp_lab_to_role(lab: [f32; 3], min_l: f32, max_l: f32, max_c: f32) -> [f32; 3] {
    let big_l = lab[0].clamp(min_l, max_l);
    let c = chroma(lab);
    if c > max_c && c > 1e-6 {
        let s = max_c / c;
        [big_l, lab[1] * s, lab[2] * s]
    } else {
        [big_l, lab[1], lab[2]]
    }
}

struct Mulberry32(u32);
impl Mulberry32 {
    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

#[derive(Clone, Copy)]
struct Sample {
    lab: [f32; 3],
    w: f64,
}

/// Extract 3 curated vinyl color roles from RGBA pixels.
/// Downsamples via stride to <= 32x32 (<= 1,024 samples) and runs deterministic K-Means++.
pub fn extract_vinyl_palette(rgba: &[u8], width: u32, height: u32) -> VinylPalette {
    let w_usize = width.max(1) as usize;
    let h_usize = height.max(1) as usize;
    let step_x = (w_usize / 32).max(1);
    let step_y = (h_usize / 32).max(1);
    let mut filtered = Vec::with_capacity(1024);
    let mut all = Vec::with_capacity(1024);

    let mut y = 0usize;
    while y < h_usize {
        let mut x = 0usize;
        while x < w_usize {
            let idx = (y * w_usize + x) * 4;
            if idx + 3 < rgba.len() && rgba[idx + 3] >= 128 {
                let lab = rgb_to_oklab(
                    rgba[idx] as f32 / 255.0,
                    rgba[idx + 1] as f32 / 255.0,
                    rgba[idx + 2] as f32 / 255.0,
                );
                let c = chroma(lab) as f64;
                let s = Sample { lab, w: 0.22 + c * 3.8 };
                all.push(s);
                if (0.08..=0.96).contains(&lab[0]) {
                    filtered.push(s);
                }
            }
            x += step_x;
        }
        y += step_y;
    }

    let samples = if filtered.len() >= 16 { &filtered } else { &all };
    if samples.is_empty() {
        return VinylPalette {
            base_tint: [0.15, 0.14, 0.16],
            swirl_accent: [0.72, 0.45, 0.32],
            rim_highlight: [0.92, 0.84, 0.72],
        };
    }

    let k = samples.len().min(5);
    let mut rng = Mulberry32(0x517c_c1b7);
    let mut centers: Vec<[f32; 3]> = Vec::with_capacity(k);

    let total_w: f64 = samples.iter().map(|s| s.w).sum();
    let mut pick = rng.next_f64() * total_w;
    let mut first = 0usize;
    for (i, s) in samples.iter().enumerate() {
        pick -= s.w;
        if pick <= 0.0 {
            first = i;
            break;
        }
    }
    centers.push(samples[first].lab);

    let mut d2 = vec![0.0f64; samples.len()];
    for ci in 1..k {
        let mut sum = 0.0f64;
        for (i, s) in samples.iter().enumerate() {
            let mut best = f64::INFINITY;
            for c in &centers {
                let dl = (s.lab[0] - c[0]) as f64;
                let da = (s.lab[1] - c[1]) as f64;
                let db = (s.lab[2] - c[2]) as f64;
                let dist = dl * dl + da * da + db * db;
                if dist < best {
                    best = dist;
                }
            }
            d2[i] = best * s.w;
            sum += d2[i];
        }
        let mut chosen = ci % samples.len();
        if sum > 1e-12 {
            let mut r = rng.next_f64() * sum;
            for (i, &val) in d2.iter().enumerate() {
                r -= val;
                if r <= 0.0 {
                    chosen = i;
                    break;
                }
            }
        }
        centers.push(samples[chosen].lab);
    }

    let mut sum_l = vec![0.0f64; k];
    let mut sum_a = vec![0.0f64; k];
    let mut sum_b = vec![0.0f64; k];
    let mut sum_w = vec![0.0f64; k];

    for _ in 0..10 {
        sum_l.fill(0.0);
        sum_a.fill(0.0);
        sum_b.fill(0.0);
        sum_w.fill(0.0);
        for s in samples {
            let mut best_idx = 0usize;
            let mut best_dist = f64::INFINITY;
            for (j, c) in centers.iter().enumerate() {
                let dl = (s.lab[0] - c[0]) as f64;
                let da = (s.lab[1] - c[1]) as f64;
                let db = (s.lab[2] - c[2]) as f64;
                let dist = dl * dl + da * da + db * db;
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = j;
                }
            }
            sum_l[best_idx] += s.lab[0] as f64 * s.w;
            sum_a[best_idx] += s.lab[1] as f64 * s.w;
            sum_b[best_idx] += s.lab[2] as f64 * s.w;
            sum_w[best_idx] += s.w;
        }
        for j in 0..k {
            if sum_w[j] > 1e-9 {
                centers[j] = [
                    (sum_l[j] / sum_w[j]) as f32,
                    (sum_a[j] / sum_w[j]) as f32,
                    (sum_b[j] / sum_w[j]) as f32,
                ];
            }
        }
    }

    let mut ranked: Vec<([f32; 3], f64, f32, f32)> = centers
        .into_iter()
        .zip(sum_w.into_iter())
        .filter(|(_, w)| *w > 0.0)
        .map(|(lab, w)| (lab, w, chroma(lab), hue(lab)))
        .collect();
    ranked.sort_by(|a, b| {
        let sa = a.1 * (0.65 + a.2 as f64 * 4.0);
        let sb = b.1 * (0.65 + b.2 as f64 * 4.0);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });

    let primary = ranked
        .first()
        .copied()
        .unwrap_or(([0.28, 0.02, -0.02], 1.0, 0.028, 0.0));
    let base_lab = clamp_lab_to_role(primary.0, 0.24, 0.62, 0.16);

    let accent_cand = ranked
        .iter()
        .skip(1)
        .find(|c| hue_diff_deg(c.3, primary.3) >= 35.0 && c.2 >= 0.045)
        .copied();
    let accent_lab = if let Some(cand) = accent_cand {
        let mut a = clamp_lab_to_role(cand.0, 0.50, 0.78, 0.22);
        let ac = chroma(a);
        if ac < 0.09 && ac > 1e-5 {
            let s = 0.095 / ac;
            a = [a[0], a[1] * s, a[2] * s];
        }
        a
    } else {
        let comp_hue = primary.3 + 2.356;
        let c_val = (primary.2 * 1.4 + 0.05).clamp(0.08, 0.16);
        [0.64, comp_hue.cos() * c_val, comp_hue.sin() * c_val]
    };

    let rim_hue = hue(accent_lab);
    let rim_c = (chroma(accent_lab) * 0.42).clamp(0.028, 0.075);
    let rim_lab = [0.87, rim_hue.cos() * rim_c, rim_hue.sin() * rim_c];

    VinylPalette {
        base_tint: oklab_to_rgb(base_lab[0], base_lab[1], base_lab[2]),
        swirl_accent: oklab_to_rgb(accent_lab[0], accent_lab[1], accent_lab[2]),
        rim_highlight: oklab_to_rgb(rim_lab[0], rim_lab[1], rim_lab[2]),
    }
}
