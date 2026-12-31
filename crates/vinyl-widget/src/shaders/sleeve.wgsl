// Glass Sleeve (`B. Liquid Glass`) shader — pure sculpted optical album tile:
// - Gradient-normalized G2 Squircle SDF (`r = 22 DIP, n = 3.6`, zero notch / spine / paper grain!).
// - `7.5 DIP` inner liquid-glass bevel with `k_ref = 0.022` (`ClampToEdge`), `mip_bias = +2.4`
//   soft frost blur, and corner-ONLY `±0.35 px` R/B micro-dispersion (`0.0 px` on straight edges).
// - True vinyl-through-glass refraction when `disc_on_top == false`, gated by `smoothstep(0, 20, |dx|)`
//   so paused state is 100% pure cover artwork with zero ghost edge.
// - Offline pure-WGSL AMD FidelityFX CAS + low-res micro-grain (`upscale_ratio > 1.5`) for crisp
//   `135×135` SMTC covers without networking (`0.0` grain on HD covers).
// - `mip 6` low-frequency luminance-adaptive rim highlights & anti-melt-in contact AO for pure black
//   and pure white covers across dark `#12141A` and warm paper `#EFECE6`.
// - Smoothly interpolated floating-disc shadow onto sleeve face + subtle `0.5 DIP` hollow-hole AO.
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_cover: texture_2d<f32>;
@group(0) @binding(3) var tex_prev_cover: texture_2d<f32>;
@group(0) @binding(4) var tex_albedo: texture_2d<f32>;

const SLEEVE_HALF: f32 = 110.0 / 130.0; // 0.84615385 (220 DIP square)
const SLEEVE_CORNER_R: f32 = 22.0 / 130.0; // 0.16923077 (diagonal inset ~3.86 DIP @ n = 3.6)
const SQUIRCLE_N: f32 = 3.6;
const BEVEL_W: f32 = 7.5 / 130.0; // 0.0576923
const R_HOLE: f32 = 0.028;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {
  var out: VsOut;
  out.pos = vec4<f32>(pos, 0.0, 1.0);
  out.ndc = pos;
  return out;
}

// Gradient-normalized superellipse-corner Squircle SDF (exact Euclidean DIP distance at bevel edge).
fn sd_squircle(p: vec2<f32>, b: f32, r: f32, n: f32) -> f32 {
  let inner = b - r;
  let q = abs(p) - vec2<f32>(inner);
  let qp = max(q, vec2<f32>(0.0));
  let outside = pow(pow(qp.x, n) + pow(qp.y, n), 1.0 / n);
  let inside = min(max(q.x, q.y), 0.0);
  return outside + inside - r;
}

fn squircle_grad(p: vec2<f32>, b: f32, r: f32, n: f32) -> vec2<f32> {
  let e = 0.0018;
  let gx = sd_squircle(p + vec2<f32>(e, 0.0), b, r, n) - sd_squircle(p - vec2<f32>(e, 0.0), b, r, n);
  let gy = sd_squircle(p + vec2<f32>(0.0, e), b, r, n) - sd_squircle(p - vec2<f32>(0.0, e), b, r, n);
  let g = vec2<f32>(gx, gy);
  let len = length(g);
  return select(normalize(p + vec2<f32>(1e-5)), g / len, len > 1e-5);
}

fn catmull_rom_w(t: f32) -> vec4<f32> {
  let t2 = t * t;
  let t3 = t2 * t;
  return vec4<f32>(
    -0.5 * t + t2 - 0.5 * t3,
     1.0 - 2.5 * t2 + 1.5 * t3,
     0.5 * t + 2.0 * t2 - 1.5 * t3,
    -0.5 * t2 + 0.5 * t3
  );
}

fn sample_catmull_rom(tex: texture_2d<f32>, uv: vec2<f32>, dim: vec2<f32>) -> vec3<f32> {
  let coord = uv * dim - vec2<f32>(0.5);
  let base = floor(coord);
  let f = coord - base;
  let wx = catmull_rom_w(f.x);
  let wy = catmull_rom_w(f.y);
  let max_c = vec2<i32>(i32(dim.x) - 1, i32(dim.y) - 1);
  let wx_arr = array<f32, 4>(wx.x, wx.y, wx.z, wx.w);
  let wy_arr = array<f32, 4>(wy.x, wy.y, wy.z, wy.w);

  var acc = vec3<f32>(0.0);
  for (var j: i32 = -1; j <= 2; j = j + 1) {
    var row = vec3<f32>(0.0);
    let sy = clamp(i32(base.y) + j, 0, max_c.y);
    for (var i: i32 = -1; i <= 2; i = i + 1) {
      let sx = clamp(i32(base.x) + i, 0, max_c.x);
      row = row + textureLoad(tex, vec2<i32>(sx, sy), 0).rgb * wx_arr[i + 1];
    }
    acc = acc + row * wy_arr[j + 1];
  }
  return clamp(acc, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_cover_glass(
  tex: texture_2d<f32>,
  uv: vec2<f32>,
  base_lod: f32,
  bevel_t: f32,
  sleeve_px_w: f32,
) -> vec3<f32> {
  let dim = vec2<f32>(textureDimensions(tex, 0));
  let max_lod = max(0.0, floor(log2(max(dim.x, 1.0))));
  let target_lod = clamp(base_lod + 2.4 * bevel_t, 0.0, max_lod);
  let upscale_ratio = sleeve_px_w / max(dim.x, 1.0);
  // Low-res upsampling uses crisp Catmull-Rom + perceptual-Gamma AMD CAS in flat interior;
  // blends smoothly to mip frost on the `7.5 DIP` bevel.
  if (upscale_ratio > 1.02 && bevel_t < 0.35) {
    var c = sample_catmull_rom(tex, uv, dim);
    if (upscale_ratio > 1.25) {
      let step_uv = 1.0 / max(sleeve_px_w, 1.0);
      let n = textureSampleLevel(tex, samp, clamp(uv + vec2<f32>(0.0, -step_uv), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
      let s = textureSampleLevel(tex, samp, clamp(uv + vec2<f32>(0.0,  step_uv), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
      let w = textureSampleLevel(tex, samp, clamp(uv + vec2<f32>(-step_uv, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
      let e = textureSampleLevel(tex, samp, clamp(uv + vec2<f32>( step_uv, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
      // Perceptual Gamma/sRGB Y-CAS (tex_cover is non-sRGB Rgba8Unorm, already Gamma-encoded!).
      let luma_w = vec3<f32>(0.2126, 0.7152, 0.0722);
      let yc = dot(c, luma_w);
      let yn = dot(n, luma_w);
      let ys = dot(s, luma_w);
      let yw = dot(w, luma_w);
      let ye = dot(e, luma_w);
      let y_min = min(yc, min(min(yn, ys), min(yw, ye)));
      let y_max = max(yc, max(max(yn, ys), max(yw, ye)));
      // Preserve v0.5.0b flat-zone deblock so 8x8 NetEase JPEG artifacts are not amplified by CAS.
      let flat_mask = 1.0 - smoothstep(0.02, 0.08, y_max - y_min);
      let c_clean = mix(c, (n + s + w + e) * 0.25, 0.14 * flat_mask * smoothstep(1.4, 2.0, upscale_ratio));
      let y_clean = dot(c_clean, luma_w);
      let amp = sqrt(clamp(min(y_min, 1.0 - y_max) / max(y_max, 1e-4), 0.0, 1.0));
      let cas_str = clamp((upscale_ratio - 1.25) / 1.0, 0.0, 0.85) * (1.0 - smoothstep(0.0, 0.35, bevel_t));
      let peak = -1.0 / mix(8.0, 5.2, cas_str);
      let w_cas = amp * peak;
      let y_sharp = (y_clean + (yn + ys + yw + ye) * w_cas) / (1.0 + 4.0 * w_cas);
      let y_out = clamp(y_sharp, y_min, y_max);
      let sharp = clamp(c_clean + vec3<f32>(y_out - y_clean), vec3<f32>(0.0), vec3<f32>(1.0));
      c = mix(c_clean, sharp, smoothstep(1.25, 1.55, upscale_ratio));
    }
    let mip_c = textureSampleLevel(tex, samp, uv, target_lod).rgb;
    return mix(c, mip_c, smoothstep(0.0, 0.35, bevel_t));
  }
  return textureSampleLevel(tex, samp, uv, target_lod).rgb;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  if (u.plinth_id != 5) {
    return vec4<f32>(0.0);
  }
  let inv_aspect = max(u.rim_highlight.w, 1e-4);
  let aspect = 1.0 / inv_aspect;
  let p = vec2<f32>(in.ndc.x * aspect, in.ndc.y);

  let sleeve_cx = u.arm_angle;
  let disc_elev = clamp(u.lift_height, 0.0, 1.0);
  let disc_on_top = u.has_plinth > 0.0;
  let is_light = abs(u.has_plinth) > 1.5;
  let disc_cx = u.swirl_accent.w;
  // Negative `base_tint.w` in [-2.0, -1.0] encodes sleeve-only cover dissolve progress [0.0, 1.0].
  let cf_t = select(u.base_tint.w, -u.base_tint.w - 1.0, u.base_tint.w < 0.0);
  let dx_dip = abs(disc_cx - sleeve_cx) * 130.0;

  let local_p = p - vec2<f32>(sleeve_cx, 0.0);
  let d_sleeve = sd_squircle(local_p, SLEEVE_HALF, SLEEVE_CORNER_R, SQUIRCLE_N);
  let n_xy = squircle_grad(local_p, SLEEVE_HALF, SLEEVE_CORNER_R, SQUIRCLE_N);
  let px_w = max(fwidth(p.x), 0.002);

  // Uniform-control-flow UVs, LODs, and low-frequency brightness BEFORE any branch!
  let uv_raw = vec2<f32>(local_p.x / (2.0 * SLEEVE_HALF) + 0.5, 0.5 - local_p.y / (2.0 * SLEEVE_HALF));
  let uv = clamp(uv_raw, vec2<f32>(0.0), vec2<f32>(1.0));
  let duv_dx = dpdx(uv_raw);
  let duv_dy = dpdy(uv_raw);
  let sleeve_px_w = 1.0 / max(abs(duv_dx.x), 1e-4);
  let d_cov = max(length(duv_dx), length(duv_dy));
  let dim_cur = vec2<f32>(textureDimensions(tex_cover, 0));
  let dim_prev = vec2<f32>(textureDimensions(tex_prev_cover, 0));
  let base_lod_cur = max(0.0, log2(max(d_cov * dim_cur.x, 1e-4)));
  let base_lod_prev = max(0.0, log2(max(d_cov * dim_prev.x, 1e-4)));
  let low_c = textureSampleLevel(tex_cover, samp, uv, 6.0).rgb;
  let luma = dot(low_c, vec3<f32>(0.2126, 0.7152, 0.0722));

  if (d_sleeve > px_w * 1.1) {
    return vec4<f32>(0.0);
  }

  let mask = 1.0 - smoothstep(-px_w * 0.65, px_w * 0.65, d_sleeve);
  let bevel_t = smoothstep(-BEVEL_W, 0.0, d_sleeve);
  let bevel_curve = bevel_t * bevel_t;
  let ref_amt = 0.022 * bevel_curve;
  let uv_ref = clamp(uv - n_xy * ref_amt, vec2<f32>(0.0), vec2<f32>(1.0));

  // Corner-only micro-dispersion (±0.35 px along normal; strictly 0.0 on all 4 straight edges!).
  let inner_b = SLEEVE_HALF - SLEEVE_CORNER_R;
  let q_corner = abs(local_p) - vec2<f32>(inner_b);
  let corner_mask = smoothstep(0.0, SLEEVE_CORNER_R * 0.28, min(q_corner.x, q_corner.y)) * bevel_t;
  let disp_uv = n_xy * (0.35 / max(sleeve_px_w, 1.0)) * corner_mask;

  // Single-sample fast path across flat interior & straight edges (`3×` fewer `textureLoad`s).
  var col: vec3<f32>;
  if (corner_mask > 0.001) {
    let uv_r = clamp(uv_ref + disp_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let uv_b = clamp(uv_ref - disp_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let col_r = sample_cover_glass(tex_cover, uv_r, base_lod_cur, bevel_curve, sleeve_px_w).r;
    let col_g = sample_cover_glass(tex_cover, uv_ref, base_lod_cur, bevel_curve, sleeve_px_w).g;
    let col_b = sample_cover_glass(tex_cover, uv_b, base_lod_cur, bevel_curve, sleeve_px_w).b;
    col = vec3<f32>(col_r, col_g, col_b);
  } else {
    col = sample_cover_glass(tex_cover, uv_ref, base_lod_cur, bevel_curve, sleeve_px_w);
  }

  if (cf_t < 0.999) {
    var prev_c: vec3<f32>;
    if (corner_mask > 0.001) {
      let uv_r = clamp(uv_ref + disp_uv, vec2<f32>(0.0), vec2<f32>(1.0));
      let uv_b = clamp(uv_ref - disp_uv, vec2<f32>(0.0), vec2<f32>(1.0));
      let p_r = sample_cover_glass(tex_prev_cover, uv_r, base_lod_prev, bevel_curve, sleeve_px_w).r;
      let p_g = sample_cover_glass(tex_prev_cover, uv_ref, base_lod_prev, bevel_curve, sleeve_px_w).g;
      let p_b = sample_cover_glass(tex_prev_cover, uv_b, base_lod_prev, bevel_curve, sleeve_px_w).b;
      prev_c = vec3<f32>(p_r, p_g, p_b);
    } else {
      prev_c = sample_cover_glass(tex_prev_cover, uv_ref, base_lod_prev, bevel_curve, sleeve_px_w);
    }
    col = linear_to_srgb_v3(mix(srgb_to_linear_v3(prev_c), srgb_to_linear_v3(col), cf_t));
  }

  // Subtle zero-mean IGN micro-grain strictly in perceptual Gamma/sRGB space (`upscale_ratio > 1.5`).
  // HD / custom 512 covers (`<= 1.5`) stay at exact `0.0` grain.
  let active_dim = mix(dim_prev.x, dim_cur.x, cf_t);
  let upscale_ratio_px = sleeve_px_w / max(active_dim, 1.0);
  let grain_amt = smoothstep(1.5, 2.0, upscale_ratio_px) * (1.0 - bevel_t);
  if (grain_amt > 0.001) {
    let ign = fract(52.9829189 * fract(dot(floor(in.pos.xy), vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
    col = clamp(col + vec3<f32>(ign * 0.016 * grain_amt), vec3<f32>(0.0), vec3<f32>(1.0));
  }

  // True vinyl-through-glass refraction when disc slides behind the 7.5 DIP bevel!
  // Gated strictly by `smoothstep(0.0, 20.0, dx_dip)` so paused state stays 100% pure artwork.
  let extract_gate = smoothstep(0.0, 20.0, dx_dip);
  if (!disc_on_top && bevel_t > 0.01 && extract_gate > 0.001) {
    let p_ref = p - n_xy * (0.030 * bevel_t * 2.0 * SLEEVE_HALF);
    let disc_ndc = (p_ref - vec2<f32>(disc_cx, 0.0)) / max(u.plinth_scale, 1e-4);
    let dr_val = length(disc_ndc);
    if (dr_val < DISC_R) {
      let c = cos(u.theta);
      let s = sin(u.theta);
      let lp_d = vec2<f32>(c * disc_ndc.x - s * disc_ndc.y, s * disc_ndc.x + c * disc_ndc.y);
      let uv_d = vec2<f32>(lp_d.x * 0.5 + 0.5, 0.5 - lp_d.y * 0.5);
      let vinyl_mip = textureSampleLevel(tex_albedo, samp, uv_d, 1.6);
      let disc_a = (1.0 - smoothstep(DISC_R - 0.016, DISC_R, dr_val)) * vinyl_mip.a;
      let v_col = vinyl_mip.rgb / max(vinyl_mip.a, 1e-4);
      col = mix(col, v_col, 0.52 * bevel_t * extract_gate * disc_a);
    }
  }

  // Subtle sculpted thickness lighting across the 7.5 DIP bevel + luminance-adaptive rims.
  let key_xy = normalize(vec2<f32>(-0.56, 0.60));
  let fill_xy = normalize(vec2<f32>(0.62, -0.52));
  let k_dot = max(0.0, dot(n_xy, key_xy));
  let f_dot = max(0.0, dot(n_xy, fill_xy));

  let dark_cover = 1.0 - smoothstep(0.04, 0.25, luma);
  let bright_cover = smoothstep(0.72, 0.94, luma);

  // Subtle inner refraction groove suppressed on the lit `10:30` edge (avoids double-box rim).
  let groove_band = smoothstep(-BEVEL_W * 1.05, -BEVEL_W * 0.65, d_sleeve)
    * (1.0 - smoothstep(-BEVEL_W * 0.55, -BEVEL_W * 0.15, d_sleeve));
  col = col * (1.0 - (0.025 + 0.04 * bright_cover) * groove_band * (1.0 - 0.85 * k_dot));

  // Inner frost brightening on glass lip (`10:30` sculpted bevel + `4:30` counter-reflection).
  let drop_hover = clamp(u.is_playing - 2.0 * step(1.5, u.is_playing), 0.0, 1.0);
  let key_str = select(mix(0.46, 0.34, dark_cover), 0.62, is_light) + 0.58 * drop_hover;
  let fill_str = select(0.28, 0.18, is_light) + 0.28 * drop_hover;
  let bevel_rim = smoothstep(-px_w * 2.2, -px_w * 0.25, d_sleeve) * (1.0 - smoothstep(-px_w * 0.1, px_w * 0.5, d_sleeve));
  let bevel_band = pow(bevel_t, 1.35);
  let rim_col = vec3<f32>(0.97, 0.985, 1.0);
  let hover_tint = mix(rim_col, vec3<f32>(0.72, 0.82, 0.96), bright_cover * 0.85);
  col = col + rim_col * (bevel_band * (0.14 * k_dot + 0.06 * f_dot) + bevel_rim * (key_str * k_dot + fill_str * f_dot));
  col = col + hover_tint * (bevel_band * drop_hover * (0.28 * k_dot + 0.16 * f_dot + 0.11));
  col = mix(col, col + vec3<f32>(0.025) * (1.0 - bright_cover), drop_hover * (1.0 - bevel_t));

  // Soft interior contact AO biased away from the `10:30` lit edge so pure white covers
  // separate cleanly from `#EFECE6` warm paper without looking double-bordered.
  let ao_base = select(0.12, 0.14, is_light);
  let ao_str = mix(ao_base, 0.17, bright_cover) * (1.0 - 0.55 * k_dot);
  let edge_ao = smoothstep(-px_w * 1.55, -px_w * 0.1, d_sleeve);
  col = mix(col, vec3<f32>(0.11, 0.105, 0.10), edge_ao * ao_str);

  // Floating-state shadow cast onto the sleeve face + restrained 0.5 DIP hollow-hole AO.
  if (disc_on_top) {
    let sh_ox = mix(3.5, 4.5, clamp((1.0 - disc_elev) / 0.28, 0.0, 1.0)) / 130.0;
    let sh_oy = -sh_ox;
    let sh_sig = mix(6.0, 8.0, clamp((1.0 - disc_elev) / 0.28, 0.0, 1.0)) / 130.0;
    let sh_alpha = mix(0.14, 0.24, clamp((1.0 - disc_elev) / 0.28, 0.0, 1.0));
    let r_disc_world = DISC_R * u.plinth_scale;
    let d_sh = length(p - vec2<f32>(disc_cx + sh_ox, sh_oy)) - r_disc_world;
    // Distance cutoff + clamp prevents `tanh(arg > 88.72)` Inf/Inf = NaN black arc on HLSL/Intel.
    if (d_sh < sh_sig * 4.5) {
      let x = clamp(d_sh / sh_sig, -5.0, 5.0);
      let cdf = 0.5 * (1.0 - tanh(0.79788456 * x * (1.0 + 0.044715 * x * x)));
      let sa = clamp(sh_alpha * cdf, 0.0, 0.30);
      col = col * (1.0 - sa);
    }

    // Subtle 0.5 DIP offset hollow center-hole micro-shadow (`0.12` alpha <= 0.15!).
    let hole_r_w = R_HOLE * u.plinth_scale;
    let d_hole_sh = length(p - vec2<f32>(disc_cx + 0.5 / 130.0, -0.5 / 130.0)) - hole_r_w;
    let hole_ao = (1.0 - smoothstep(-0.002, 0.008, d_hole_sh)) * 0.12;
    col = col * (1.0 - hole_ao);
  }

  // Clamp before premultiplying alpha so anti-aliased bright corners never violate rgb <= a.
  col = clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(col * mask, mask);
}
