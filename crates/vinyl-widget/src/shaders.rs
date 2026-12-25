//! Exact 1:1 WGSL port of Cut 1.6b shaders for Stage 2A MVP (naked Classic & Holo + full tonearm).
//! Note on Y-axis: NDC is Y-up (+1 top). Top-down RGBA images & baked MRT textures have v=0 at top,
//! so world/local Y-up maps to texture UV via `vec2(x * 0.5 + 0.5, 0.5 - y * 0.5)`.

pub const COMMON_WGSL: &str = r#"
const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;

const DISC_R: f32 = 0.745;
const PLATTER_OUTER: f32 = 0.794;
const GROOVE_OUTER: f32 = 0.716;
const GROOVE_INNER: f32 = 0.288;
const LABEL_R: f32 = 0.258;
const PRESS_RING_R: f32 = 0.138;
const SPINDLE_R: f32 = 0.022;

const ARM_PIVOT: vec2<f32> = vec2<f32>(0.765, 0.585);
const GIMBAL_R: f32 = 0.110;
const ARM_REAR: f32 = 0.165;
const ARM_L1: f32 = 0.535;
const ARM_L2: f32 = 0.235;
const ARM_PHI: f32 = 0.32;
const ARM_FILLET_R: f32 = 0.28;
const HEADSHELL_COLLAR_OFF: f32 = 0.162;
const HEADSHELL_CENTER_OFF: f32 = 0.205;
const ARM_STYLUS_OFF: f32 = 0.235;

const ANTI_SKATE_POS: vec2<f32> = vec2<f32>(0.892, 0.492);
const ANTI_SKATE_R: f32 = 0.036;
const CUE_BASE_POS: vec2<f32> = vec2<f32>(0.858, 0.392);
const REST_POS: vec2<f32> = vec2<f32>(0.814275, 0.289075);

struct Uniforms {
  theta: f32,
  visual_omega: f32,
  arm_angle: f32,
  lift_height: f32,
  tilt_x: f32,
  tilt_y: f32,
  time: f32,
  has_plinth: f32,
  base_tint: vec4<f32>,
  swirl_accent: vec4<f32>,
  rim_highlight: vec4<f32>,
  track_bands: vec4<f32>,
  finish_id: i32,
  _pad0: i32,
  _pad1: i32,
  _pad2: i32,
};

fn hash11(p_in: f32) -> f32 {
  var p = fract(p_in * 0.1031);
  p = p * (p + 33.33);
  p = p * (p + p);
  return fract(p);
}

fn hash12(p: vec2<f32>) -> f32 {
  var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
  p3 = p3 + dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
  var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
  p3 = p3 + dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + 33.33);
  return fract((vec2<f32>(p3.x, p3.x) + vec2<f32>(p3.y, p3.z)) * vec2<f32>(p3.z, p3.y));
}

fn vnoise(p: vec2<f32>) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash12(i), hash12(i + vec2<f32>(1.0, 0.0)), u.x),
    mix(hash12(i + vec2<f32>(0.0, 1.0)), hash12(i + vec2<f32>(1.0, 1.0)), u.x),
    u.y
  );
}

fn fbm4(p_in: vec2<f32>) -> f32 {
  var p = p_in;
  var v = 0.0;
  var a = 0.5;
  let rot = mat2x2<f32>(0.80, 0.60, -0.60, 0.80);
  for (var i = 0; i < 4; i = i + 1) {
    v = v + a * vnoise(p);
    p = rot * p * 2.04 + vec2<f32>(1.7, 9.2);
    a = a * 0.5;
  }
  return v;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

fn sd_round_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - b;
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn track_band_mask(rn: f32, bands: vec4<f32>) -> f32 {
  var g = 1.0;
  let d0 = (rn - bands.x) / 0.011;
  let d1 = (rn - bands.y) / 0.010;
  let d2 = (rn - bands.z) / 0.012;
  let d3 = (rn - bands.w) / 0.011;
  g = g * (1.0 - 0.78 * exp(-d0 * d0));
  g = g * (1.0 - 0.78 * exp(-d1 * d1));
  g = g * (1.0 - 0.78 * exp(-d2 * d2));
  g = g * (1.0 - 0.78 * exp(-d3 * d3));
  g = g * (1.0 - 0.72 * smoothstep(0.895, 0.945, rn));
  g = g * smoothstep(0.0, 0.032, rn);
  return g;
}

fn compute_baked_track_info(r: f32, bands: vec4<f32>) -> vec2<f32> {
  let rn = clamp((GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER), 0.0, 1.0);
  let band = track_band_mask(rn, bands);
  let macro_density = 0.5 + 0.5 * (sin(r * 36.0 * TAU) * 0.65 + sin(r * 19.0 * TAU + 1.2) * 0.35);
  return vec2<f32>(band, macro_density);
}

fn fast_pow16(x_in: f32) -> f32 {
  var x = x_in * x_in;
  x = x * x;
  x = x * x;
  return x * x;
}

fn fast_pow32(x: f32) -> f32 {
  let p = fast_pow16(x);
  return p * p;
}
"#;

pub fn bake_wgsl() -> String {
    format!(
        r#"
{COMMON_WGSL}

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_cover: texture_2d<f32>;

struct VsOut {{
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
}};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {{
  var p = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>( 3.0, -1.0),
    vec2<f32>(-1.0,  3.0),
  );
  var out: VsOut;
  let xy = p[vid];
  out.pos = vec4<f32>(xy, 0.0, 1.0);
  out.ndc = xy;
  return out;
}}

fn eval_base_vinyl(lp: vec2<f32>, r: f32) -> vec3<f32> {{
  let ring_t = clamp((r - LABEL_R) / (DISC_R - LABEL_R), 0.0, 1.0);
  let wp = lp * 3.0;
  let warp = fbm4(wp + vec2<f32>(fbm4(wp + vec2<f32>(1.4, 3.8)), fbm4(wp + vec2<f32>(5.1, 2.3))));
  if (u.finish_id == 0) {{
    let deep_wax = mix(vec3<f32>(0.032, 0.033, 0.038), u.base_tint.rgb * 0.28, 0.55);
    let warm_tone = mix(deep_wax, u.base_tint.rgb * 0.52, warp * 0.45);
    return mix(deep_wax, warm_tone, smoothstep(0.05, 0.65, ring_t));
  }}
  // Holo velvet midnight base
  let velvet = mix(vec3<f32>(0.042, 0.040, 0.055), u.base_tint.rgb * 0.44, 0.62);
  let nebula = smoothstep(0.32, 0.78, warp);
  return mix(velvet, u.swirl_accent.rgb * 0.26 + u.base_tint.rgb * 0.34, nebula * 0.52);
}}

fn eval_platter_rim(r: f32, a: f32) -> vec3<f32> {{
  let t = clamp((r - DISC_R) / (PLATTER_OUTER - DISC_R), 0.0, 1.0);
  let brush = 0.94 + 0.06 * sin(r * 720.0);
  let alu_dark = vec3<f32>(0.075, 0.078, 0.086) * brush;
  let alu_light = vec3<f32>(0.56, 0.58, 0.62) * brush;

  let lip = smoothstep(0.0, 0.16, t);
  var col = mix(alu_dark * 0.55, alu_dark * 1.18, lip);

  let band_mask = smoothstep(0.18, 0.24, t) * (1.0 - smoothstep(0.82, 0.88, t));
  col = mix(col, vec3<f32>(0.042, 0.044, 0.050), band_mask * 0.78);

  let u_c = fract(a * (60.0 / TAU));
  let d_c = length(vec2<f32>((u_c - 0.5) * 2.0, (t - 0.58) * 7.2));
  let dot_c = 1.0 - smoothstep(0.30, 0.48, d_c);

  let u_u = fract(a * (84.0 / TAU) + 0.5);
  let d_u = length(vec2<f32>((u_u - 0.5) * 2.2, (t - 0.30) * 10.2));
  let dot_u = 1.0 - smoothstep(0.28, 0.46, d_u);

  let dots = max(dot_c, dot_u * 0.85) * band_mask;
  col = mix(col, vec3<f32>(0.80, 0.83, 0.87), dots * 0.92);

  let chamfer = smoothstep(0.86, 0.95, t) * (1.0 - smoothstep(0.97, 1.01, t));
  col = mix(col, alu_light * 1.08, chamfer * 0.85);
  return col;
}}

struct BakeOut {{
  @location(0) albedo: vec4<f32>,
  @location(1) groove: vec4<f32>,
}};

@fragment
fn fs_main(in: VsOut) -> BakeOut {{
  let base_p = in.ndc;
  let px = 2.0 / 512.0;
  var offs = array<vec2<f32>, 4>(
    vec2<f32>(-0.375, -0.125),
    vec2<f32>( 0.125, -0.375),
    vec2<f32>( 0.375,  0.125),
    vec2<f32>(-0.125,  0.375),
  );

  var sum_col = vec3<f32>(0.0);
  var sum_alpha = 0.0;
  var sum_groove = vec4<f32>(0.0);

  for (var i = 0; i < 4; i = i + 1) {{
    let lp = base_p + offs[i] * px;
    let r = length(lp);
    let a = atan2(lp.y, lp.x);
    let plat_a = 1.0 - smoothstep(PLATTER_OUTER - 0.003, PLATTER_OUTER + 0.003, r);
    let hole_mask = smoothstep(SPINDLE_R - 0.003, SPINDLE_R + 0.002, r);
    let cov = plat_a;

    var col = vec3<f32>(0.0);
    var gi = vec2<f32>(0.0, 0.5);
    var ao = 1.0;
    var extra = 0.5;

    if (r >= DISC_R) {{
      col = eval_platter_rim(r, a);
    }} else {{
      col = eval_base_vinyl(lp, r);
      gi = compute_baked_track_info(r, u.track_bands);

      let rn = clamp((GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER), 0.0, 1.0);
      let band = track_band_mask(rn, u.track_bands);
      let in_groove = smoothstep(LABEL_R, LABEL_R + 0.022, r) * (1.0 - smoothstep(DISC_R - 0.018, DISC_R, r));
      col = col * mix(1.0, 0.80 + 0.20 * band, in_groove);

      let micro_scr = smoothstep(0.994, 0.999, hash11(floor(a * 420.0 + r * 3.0))) * in_groove;
      col = col + vec3<f32>(0.025) * micro_scr;
      extra = micro_scr;

      let outer_lip = smoothstep(DISC_R - 0.028, DISC_R - 0.002, r);
      ao = ao * (1.0 - 0.24 * outer_lip);
      let label_dist = (r - (LABEL_R + 0.016)) / 0.010;
      let label_lip = exp(-label_dist * label_dist);
      ao = ao * (1.0 - 0.26 * label_lip);

      if (r < LABEL_R + 0.004) {{
        let lbl_mask = 1.0 - smoothstep(LABEL_R - 0.0025, LABEL_R + 0.0025, r);
        let uv_l = vec2<f32>(lp.x / (LABEL_R * 2.0) + 0.5, 0.5 - lp.y / (LABEL_R * 2.0));
        let cover = textureSampleLevel(tex_cover, samp, uv_l, 0.0).rgb;
        let fiber = 0.945 + 0.055 * vnoise(lp * 210.0) * 0.7 + 0.022 * vnoise(lp * 460.0);
        var lbl_col = cover * fiber;
        let press_d = (r - PRESS_RING_R) / 0.0075;
        let press_sh = exp(-press_d * press_d);
        lbl_col = lbl_col * (1.0 - 0.16 * press_sh);
        let lbl_rim = smoothstep(LABEL_R - 0.014, LABEL_R - 0.002, r);
        lbl_col = lbl_col * (1.0 - 0.18 * lbl_rim);
        lbl_col = lbl_col * mix(0.65, 1.0, hole_mask);
        col = mix(col, lbl_col, lbl_mask);
      }}

      let disc_edge = smoothstep(DISC_R - 0.004, DISC_R + 0.002, r);
      col = mix(col, eval_platter_rim(r, a), disc_edge);
    }}

    sum_col = sum_col + col * ao * cov;
    sum_alpha = sum_alpha + cov;
    sum_groove = sum_groove + vec4<f32>(gi, ao, extra);
  }}

  var out: BakeOut;
  out.albedo = vec4<f32>(sum_col * 0.25, sum_alpha * 0.25);
  out.groove = sum_groove * 0.25;
  return out;
}}
"#
    )
}

pub fn shadow_wgsl() -> String {
    format!(
        r#"
{COMMON_WGSL}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {{
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
}};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {{
  var out: VsOut;
  out.pos = vec4<f32>(pos, 0.0, 1.0);
  out.ndc = pos;
  return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
  let p = in.ndc;
  let off = vec2<f32>(0.025 - u.tilt_x * 0.014, -0.040 - u.tilt_y * 0.014);
  let d = length(p - off) - PLATTER_OUTER;
  let sh = (1.0 - smoothstep(-0.03, 0.125, d)) * 0.48;
  let contact = (1.0 - smoothstep(-0.015, 0.024, length(p - vec2<f32>(0.006, -0.008)) - PLATTER_OUTER)) * 0.28;
  let a = clamp(max(sh, contact), 0.0, 0.60);
  return vec4<f32>(0.0, 0.0, 0.0, a);
}}
"#
    )
}

pub fn disc_wgsl(is_holo: bool) -> String {
    let holo_block = if is_holo {
        r#"
  let diff_gate = clamp(satin * 2.1 + bow_core * 1.45, 0.0, 1.0) * in_groove_zone;
  let prism_phase = dot(T, H1) * 1.9 + r * 3.8 + u.tilt_x * 0.55 + u.tilt_y * 0.25 + warp * 1.5;
  let prism = vec3<f32>(0.5) + 0.5 * cos(TAU * (prism_phase + vec3<f32>(0.0, 0.33, 0.67)));
  col = mix(col, col + prism * 0.48, diff_gate * 0.72);

  let flake_gate = 0.34 + 1.25 * diff_gate;
  let fg1 = local_p * 54.0;
  let id1 = floor(fg1);
  let r1 = hash22(id1) - 0.5;
  let d1 = length((fract(fg1) - 0.5) - r1 * 0.62);
  let ln1 = (hash22(id1 + 19.7) - 0.5) * 1.9;
  let n1 = normalize(vec3<f32>(c * ln1.x + s * ln1.y, -s * ln1.x + c * ln1.y, 1.0));
  let s1a = clamp((dot(n1, H1) - 0.85) / 0.15, 0.0, 1.0);
  let s1b = clamp((dot(n1, H2) - 0.85) / 0.15, 0.0, 1.0);
  let sp1 = s1a * s1a * s1a + s1b * s1b * s1b;
  let m1 = smoothstep(0.17, 0.02, d1) * step(0.54, hash12(id1 + 5.3));

  let fg2 = vec2<f32>(local_p.x * 0.71 - local_p.y * 0.71, local_p.x * 0.71 + local_p.y * 0.71) * 90.0;
  let id2 = floor(fg2);
  let r2 = hash22(id2 + 41.2) - 0.5;
  let d2 = length((fract(fg2) - 0.5) - r2 * 0.62);
  let ln2 = (hash22(id2 + 73.1) - 0.5) * 2.0;
  let n2 = normalize(vec3<f32>(c * ln2.x + s * ln2.y, -s * ln2.x + c * ln2.y, 1.0));
  let s2a = clamp((dot(n2, H1) - 0.88) / 0.12, 0.0, 1.0);
  let s2b = clamp((dot(n2, H2) - 0.88) / 0.12, 0.0, 1.0);
  let sp2 = s2a * s2a * s2a + s2b * s2b * s2b;
  let m2 = smoothstep(0.16, 0.02, d2) * step(0.58, hash12(id2 + 11.7));

  col = col + (mix(u.rim_highlight.rgb, prism, 0.48) * sp1 * m1 * 1.48 + mix(key_warm, u.rim_highlight.rgb, 0.28) * sp2 * m2 * 1.88) * flake_gate * in_groove_zone;
"#
    } else {
        ""
    };
    let rim_mix = if is_holo { "0.32" } else { "0.16" };
    let bow_mul = if is_holo { "0.58" } else { "0.70" };
    let sat_mul = if is_holo { "0.36" } else { "0.52" };

    format!(
        r#"
{COMMON_WGSL}

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_albedo: texture_2d<f32>;
@group(0) @binding(3) var tex_groove: texture_2d<f32>;
@group(0) @binding(4) var tex_cover: texture_2d<f32>;
@group(0) @binding(5) var cover_samp: sampler;

struct VsOut {{
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
}};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {{
  var out: VsOut;
  out.pos = vec4<f32>(pos, 0.0, 1.0);
  out.ndc = pos;
  return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
  let p = in.ndc;
  let r = length(p);
  let dr = fwidth(r); // kept in uniform control flow
  let inv_r = 1.0 / max(r, 1e-4);
  let dir2 = p * inv_r;
  let T2 = vec2<f32>(-dir2.y, dir2.x);

  // Strict CLOCKWISE screen rotation: +theta moves 12 o'clock -> 3 o'clock
  let c = cos(u.theta);
  let s = sin(u.theta);
  let local_p = vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
  let uv_rot = vec2<f32>(local_p.x * 0.5 + 0.5, 0.5 - local_p.y * 0.5);

  var baked = textureSample(tex_albedo, samp, uv_rot);
  let g_info = textureSample(tex_groove, samp, uv_rot);

  let is_platter = smoothstep(DISC_R - 0.003, DISC_R + 0.004, r);
  if (is_platter > 0.05 && abs(u.visual_omega) > 2.0) {{
    let bt_world = vec2<f32>(c * T2.x - s * T2.y, s * T2.x + c * T2.y);
    let blur_step = vec2<f32>(bt_world.x, -bt_world.y) * 0.0045;
    let b1 = textureSampleLevel(tex_albedo, samp, uv_rot + blur_step, 0.0);
    let b2 = textureSampleLevel(tex_albedo, samp, uv_rot - blur_step, 0.0);
    baked = baked * 0.50 + (b1 + b2) * 0.25;
  }}

  let alpha = baked.a;
  let base_col = baked.rgb / max(alpha, 1e-4);
  let track_band = g_info.r;
  let macro_mod = g_info.g * 2.0 - 1.0;

  let att_fine = 1.0 - smoothstep(0.18, 0.36, 160.0 * dr);
  let att_mid = 1.0 - smoothstep(0.20, 0.38, 76.0 * dr);
  let fine = sin(r * 160.0 * TAU) * att_fine;
  let mid = sin(r * 76.0 * TAU + 0.7) * att_mid;
  let groove_mod = (fine * 0.36 + mid * 0.28 + macro_mod * 0.36) * track_band;

  // Unified top-left 10:30 studio lighting + planar tangent (zero bowtie zigzag!)
  let warp = sin(u.theta) * 0.008;
  let rad_dir = vec3<f32>(dir2, 0.0);
  let T = vec3<f32>(T2, 0.0);
  let N = normalize(vec3<f32>(0.0, 0.0, 1.0) + rad_dir * groove_mod * 0.065);
  let V = normalize(vec3<f32>(-u.tilt_x * 0.24, -u.tilt_y * 0.24, 1.0));
  let L1 = normalize(vec3<f32>(-0.56 + u.tilt_x * 0.62 + warp, 0.60 + u.tilt_y * 0.62 - warp, 0.78));
  let L2 = normalize(vec3<f32>(0.62 + u.tilt_x * 0.42, -0.52 + u.tilt_y * 0.42, 0.72));
  let H1 = normalize(L1 + V);
  let H2 = normalize(L2 + V);

  let diff = clamp(dot(N, L1) * 0.68 + dot(N, L2) * 0.32, 0.44, 1.12);
  let in_groove_zone = smoothstep(LABEL_R, LABEL_R + 0.022, r) * (1.0 - smoothstep(DISC_R - 0.018, DISC_R, r));

  let w1 = clamp(1.0 - abs(dot(T, H1)), 0.0, 1.0);
  let w2 = clamp(1.0 - abs(dot(T, H2)), 0.0, 1.0);
  let w1_8 = w1 * w1 * w1 * w1 * w1 * w1 * w1 * w1;
  let w2_8 = w2 * w2 * w2 * w2 * w2 * w2 * w2 * w2;
  let satin = w1_8 * 0.24 + w2_8 * 0.14;
  let core1 = fast_pow32(w1);
  let core2 = fast_pow16(w2) * 0.48;
  let groove_sheen = 0.90 + 0.10 * groove_mod;
  let bow_core = (core1 + core2) * groove_sheen * (0.74 + 0.26 * track_band);

  let key_warm = vec3<f32>(1.0, 0.985, 0.955);
  let fill_cool = vec3<f32>(0.86, 0.92, 1.0);
  var col = base_col * mix(1.0, diff, in_groove_zone * 0.82 + is_platter * 0.45);

{holo_block}

  let spec_tint = mix(key_warm, u.rim_highlight.rgb, {rim_mix});
  col = col + spec_tint * bow_core * in_groove_zone * {bow_mul};
  col = col + mix(fill_cool, spec_tint, 0.6) * satin * in_groove_zone * {sat_mul};

  if (is_platter > 0.01) {{
    let ld1 = max(0.0, dot(rad_dir, L1));
    let ld2 = max(0.0, dot(rad_dir, L2));
    let p_lit = 0.55 + 0.45 * ld1 + 0.24 * ld2 * ld2;
    let rim_bevel = smoothstep(PLATTER_OUTER - 0.012, PLATTER_OUTER - 0.002, r);
    col = col * (0.68 + 0.42 * p_lit) + key_warm * rim_bevel * (0.14 + 0.30 * ld1);
  }}

  let disc_rim = smoothstep(DISC_R - 0.016, DISC_R - 0.003, r) * (1.0 - smoothstep(DISC_R - 0.003, DISC_R + 0.003, r));
  col = col + spec_tint * disc_rim * (0.22 + 0.34 * max(0.0, dot(rad_dir, L1)));

  // Compute label UV & gradients in uniform control flow so hardware trilinear/aniso mipmaps work inside branch
  let uv_l = vec2<f32>(local_p.x / (LABEL_R * 2.0) + 0.5, 0.5 - local_p.y / (LABEL_R * 2.0));
  let duv_dx = dpdx(uv_l);
  let duv_dy = dpdy(uv_l);

  // Direct center label sampling with full mipmap chain (zero shimmer on 512->84px minification)
  if (r < LABEL_R + 0.005) {{
    let lbl_mask = 1.0 - smoothstep(LABEL_R - 0.0025, LABEL_R + 0.0025, r);
    let sharp_cover = textureSampleGrad(tex_cover, cover_samp, uv_l, duv_dx, duv_dy).rgb;
    let paper = 0.96 + 0.04 * hash12(floor(local_p * 260.0));
    var lbl_col = sharp_cover * paper;
    let press_d = (r - PRESS_RING_R) / 0.0068;
    let press_sh = exp(-press_d * press_d);
    let press_sl = -press_d * press_sh;
    let tl_lit = dot(rad_dir, normalize(vec3<f32>(-0.56, 0.60, 0.0)));
    lbl_col = lbl_col * (1.0 - 0.16 * press_sh + 0.072 * press_sl * tl_lit);
    let lbl_rim = smoothstep(LABEL_R - 0.013, LABEL_R - 0.001, r);
    lbl_col = lbl_col * (1.0 - 0.17 * lbl_rim);
    lbl_col = lbl_col * (0.955 + 0.065 * max(0.0, dot(rad_dir, L1)) * (r / LABEL_R));
    lbl_col = lbl_col * mix(0.62, 1.0, smoothstep(SPINDLE_R - 0.002, SPINDLE_R + 0.005, r));
    col = mix(col, lbl_col, lbl_mask);
  }}

  if (r < SPINDLE_R + 0.004) {{
    let sp_mask = 1.0 - smoothstep(SPINDLE_R - 0.0025, SPINDLE_R + 0.0025, r);
    let sp_n = p / SPINDLE_R;
    let sp_z = sqrt(max(0.0, 1.0 - dot(sp_n, sp_n)));
    let Nsp = normalize(vec3<f32>(sp_n * 0.85, sp_z));
    let sp_spec = fast_pow32(max(0.0, dot(Nsp, H1))) * 0.90 + fast_pow16(max(0.0, dot(Nsp, H2))) * 0.32;
    let sp_diff = 0.45 + 0.55 * max(0.0, dot(Nsp, L1));
    var steel = mix(vec3<f32>(0.24, 0.25, 0.28), vec3<f32>(0.86, 0.88, 0.92), sp_diff) + key_warm * sp_spec;
    steel = steel * mix(1.0, 0.62, smoothstep(SPINDLE_R * 0.78, SPINDLE_R, r) * 0.55);
    col = mix(col, steel, sp_mask);
  }}

  return vec4<f32>(col * alpha, alpha);
}}
"#
    )
}

pub fn tonearm_wgsl() -> String {
    format!(
        r#"
{COMMON_WGSL}

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {{
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
}};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {{
  var out: VsOut;
  out.pos = vec4<f32>(pos, 0.0, 1.0);
  out.ndc = pos;
  return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
  let p = in.ndc;
  let pivot = ARM_PIVOT;
  let dir = vec2<f32>(-sin(u.arm_angle), -cos(u.arm_angle));
  let perp = vec2<f32>(-dir.y, dir.x);

  let fore_ang = u.arm_angle + ARM_PHI;
  let f_dir = vec2<f32>(-sin(fore_ang), -cos(fore_ang));
  let f_perp = vec2<f32>(-f_dir.y, f_dir.x);

  let z_scale = 1.0 + u.lift_height * 0.016;
  let pa = pivot + (p - pivot) / z_scale;

  let p_rear = pivot - dir * ARM_REAR;
  let p_knee = pivot + dir * ARM_L1;
  let t_fillet = ARM_FILLET_R * tan(ARM_PHI * 0.5);
  let p_t1 = p_knee - dir * t_fillet;
  let p_t2 = p_knee + f_dir * t_fillet;
  let p_arc_c = p_t1 - perp * ARM_FILLET_R;
  let p_collar = p_knee + f_dir * HEADSHELL_COLLAR_OFF;
  let p_head = p_knee + f_dir * HEADSHELL_CENTER_OFF;
  let p_stylus = p_knee + f_dir * ARM_STYLUS_OFF;

  let key_xy = normalize(vec2<f32>(-0.56 + u.tilt_x * 0.35, 0.60 + u.tilt_y * 0.35));
  let cw_center = pivot - dir * (ARM_REAR - 0.032);
  let tilt = vec2<f32>(u.tilt_x, u.tilt_y);

  // --- 3-Tier Elevation Shadows (bottom-right +x, -y) ---
  let ao_off = vec2<f32>(0.006, -0.008);
  var d_ao_base = length(p - ao_off - pivot) - (GIMBAL_R * 0.99);
  if (u.has_plinth > 0.5) {{
    d_ao_base = min(d_ao_base, length(p - ao_off - ANTI_SKATE_POS) - ANTI_SKATE_R);
    d_ao_base = min(d_ao_base, length(p - ao_off - CUE_BASE_POS) - 0.019);
    d_ao_base = min(d_ao_base, length(p - ao_off - REST_POS) - 0.024);
  }}
  let ao_a = (1.0 - smoothstep(-0.004, 0.017, d_ao_base)) * 0.56;

  let tube_sh_off = vec2<f32>(0.034, -0.044) * (1.0 + u.lift_height * 0.25) - tilt * 0.012;
  let st = pa - tube_sh_off;
  let ds_main = sd_segment(st, p_rear, p_t1) - 0.0145;
  let ds_fore = sd_segment(st, p_t2, p_collar) - 0.0138;
  let q_sh = st - p_arc_c;
  var ds_arc = 10.0;
  if (dot(q_sh, dir) >= 0.0 && dot(q_sh, f_dir) <= 0.0) {{
    ds_arc = abs(length(q_sh) - ARM_FILLET_R) - 0.0140;
  }}
  let ds_tube = min(min(ds_main, ds_fore), ds_arc);
  let cw_sh_loc = vec2<f32>(dot(st - cw_center, dir), dot(st - cw_center, perp));
  let ds_cw = sd_round_box(cw_sh_loc, vec2<f32>(0.046, 0.040), 0.008);
  let tube_sh_a = (1.0 - smoothstep(-0.004, 0.038, min(ds_tube, ds_cw))) * 0.28;

  let head_sh_off = mix(vec2<f32>(0.009, -0.012), vec2<f32>(0.036, -0.048), u.lift_height) - tilt * 0.010;
  let sh = pa - head_sh_off;
  let sh_loc = vec2<f32>(dot(sh - p_head, f_dir), dot(sh - p_head, f_perp));
  let ds_head = sd_round_box(sh_loc, vec2<f32>(0.055, 0.024), 0.007);
  let fl_s0 = p_head + f_dir * 0.010 + f_perp * 0.021;
  let fl_sm = p_head + f_dir * 0.028 + f_perp * 0.052;
  let fl_s1 = p_head + f_dir * 0.016 + f_perp * 0.072;
  let ds_lift = min(sd_segment(sh, fl_s0, fl_sm), sd_segment(sh, fl_sm, fl_s1)) - 0.0048;
  let head_blur = mix(0.014, 0.046, u.lift_height);
  let head_sh_a = (1.0 - smoothstep(-0.003, head_blur, min(ds_head, ds_lift))) * mix(0.48, 0.24, u.lift_height);

  let d_contact = length(pa - p_stylus - vec2<f32>(0.004, -0.006) * u.lift_height);
  let contact_a = (1.0 - smoothstep(0.003, mix(0.019, 0.042, u.lift_height), d_contact)) * mix(0.54, 0.05, u.lift_height);

  let shadow_a = clamp(max(max(ao_a, tube_sh_a), max(head_sh_a, contact_a)) + 0.14 * min(tube_sh_a, head_sh_a), 0.0, 0.68);
  var acc = vec4<f32>(0.0, 0.0, 0.0, shadow_a);
  let matte_grain = (hash12(in.pos.xy) - 0.5) * 0.022;

  // Stage 2A naked widget keeps u.has_plinth = 0.0 -> anti-skate / cueing lever / U-cradle rest strictly hidden!

  // 1. Machined Gimbal Housing Base
  let d_base = length(p - pivot) - GIMBAL_R;
  if (d_base < 0.006) {{
    let a = 1.0 - smoothstep(-0.0025, 0.0025, d_base);
    let rel = p - pivot;
    let rn = length(rel) / GIMBAL_R;
    let nr = normalize(rel + vec2<f32>(1e-5, 0.0));
    let grad = 0.5 + 0.5 * dot(nr, key_xy);
    let lathe = 0.96 + 0.04 * sin(rn * 92.0);
    var ring = mix(vec3<f32>(0.085, 0.09, 0.102), vec3<f32>(0.54, 0.56, 0.61), pow(max(grad, 0.0), 1.45)) * lathe + matte_grain;
    let moat = smoothstep(0.66, 0.72, rn) * (1.0 - smoothstep(0.84, 0.90, rn));
    ring = mix(ring, vec3<f32>(0.036, 0.038, 0.044) + matte_grain * 0.8, moat * 0.90);
    let bd = (rn - 0.54) / 0.045;
    let bevel = exp(-bd * bd);
    ring = ring + vec3<f32>(0.18, 0.19, 0.21) * bevel * (0.35 + 0.65 * grad);
    let outer_ch = smoothstep(0.92, 0.985, rn);
    ring = ring + vec3<f32>(0.30) * outer_ch * max(0.0, dot(nr, key_xy));
    acc = vec4<f32>(ring * a, a) + acc * (1.0 - a);
  }}

  // 2. Smooth C1 Fillet Arc J-Curve Brushed Aluminum Tube
  let d_main = sd_segment(pa, p_rear + dir * 0.015, p_t1) - 0.0142;
  let d_fore = sd_segment(pa, p_t2, p_collar) - 0.0136;
  let q_arc = pa - p_arc_c;
  var d_arc = 10.0;
  if (dot(q_arc, dir) >= 0.0 && dot(q_arc, f_dir) <= 0.0) {{
    d_arc = abs(length(q_arc) - ARM_FILLET_R) - 0.0139;
  }}
  let d_tube = min(min(d_main, d_fore), d_arc);
  if (d_tube < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_tube);
    var cyl = 0.0;
    if (d_arc <= d_main && d_arc <= d_fore) {{
      cyl = clamp((length(q_arc) - ARM_FILLET_R) / 0.0139, -1.0, 1.0);
    }} else if (d_main <= d_fore) {{
      cyl = clamp(dot(pa - p_t1, perp) / 0.0142, -1.0, 1.0);
    }} else {{
      cyl = clamp(dot(pa - p_t2, f_perp) / 0.0136, -1.0, 1.0);
    }}
    let h1 = (cyl + 0.34) / 0.28;
    let hi_band = exp(-h1 * h1);
    let r1 = (cyl - 0.68) / 0.28;
    let rim_back = exp(-r1 * r1) * 0.26;
    var tm = mix(vec3<f32>(0.16, 0.17, 0.20), vec3<f32>(0.95, 0.96, 0.99), hi_band) + vec3<f32>(0.45) * rim_back;
    let over_disc = 1.0 - smoothstep(DISC_R - 0.08, DISC_R + 0.02, length(pa));
    var bounce_col = mix(u.swirl_accent.rgb, u.rim_highlight.rgb, 0.45);
    if (u.finish_id == 2) {{
      bounce_col = mix(bounce_col, vec3<f32>(0.55) + 0.35 * cos(TAU * (length(pa) * 2.4 + vec3<f32>(0.0, 0.33, 0.67))), 0.42);
    }}
    tm = mix(tm, tm + bounce_col * 0.45, over_disc * smoothstep(-0.1, 0.8, cyl) * 0.14);
    let under_yoke = 1.0 - smoothstep(0.052, 0.105, length(pa - pivot));
    tm = tm * (1.0 - 0.24 * under_yoke);
    acc = vec4<f32>(tm * a, a) + acc * (1.0 - a);
  }}

  // 3. Knurled Rear Counterweight w/ 1px Calibration Ticks
  let cw_loc = vec2<f32>(dot(pa - cw_center, dir), dot(pa - cw_center, perp));
  let d_cw = sd_round_box(cw_loc, vec2<f32>(0.046, 0.040), 0.007);
  if (d_cw < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_cw);
    let cyl = clamp(cw_loc.y / 0.040, -1.0, 1.0);
    let lit_cyl = sqrt(max(0.0, 1.0 - cyl * cyl)) * (0.48 + 0.52 * (-cyl));
    let knurl = 0.89 + 0.11 * sin(cw_loc.x * 520.0) * (1.0 - smoothstep(0.012, 0.022, cw_loc.x));
    var cw_col = mix(vec3<f32>(0.09, 0.094, 0.106), vec3<f32>(0.76, 0.78, 0.82), pow(max(lit_cyl, 0.0), 1.25)) * knurl + matte_grain;
    let dial = smoothstep(0.022, 0.026, cw_loc.x) * (1.0 - smoothstep(0.040, 0.044, cw_loc.x));
    cw_col = mix(cw_col, vec3<f32>(0.052, 0.055, 0.062) + matte_grain * 0.8, dial * 0.94);
    let tick_mark = (1.0 - smoothstep(0.0012, 0.0028, abs(fract(cw_loc.y * 85.0) - 0.5) * 0.012)) *
                    smoothstep(0.027, 0.030, cw_loc.x) * (1.0 - smoothstep(0.038, 0.041, cw_loc.x));
    cw_col = mix(cw_col, vec3<f32>(0.88, 0.88, 0.84), tick_mark * 0.72 * smoothstep(-0.85, 0.4, -cyl));
    cw_col = cw_col + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.006, -0.001, d_cw) * 0.12;
    acc = vec4<f32>(cw_col * a, a) + acc * (1.0 - a);
  }}

  // 4. Knurled Metallic Bayonet Locking Collar
  let col_loc = vec2<f32>(dot(pa - p_collar, f_dir), dot(pa - p_collar, f_perp));
  let d_collar = sd_round_box(col_loc, vec2<f32>(0.020, 0.021), 0.004);
  if (d_collar < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_collar);
    let cyl = clamp(col_loc.y / 0.021, -1.0, 1.0);
    let knurl = 0.88 + 0.12 * sin(col_loc.x * 640.0);
    let cd = (cyl + 0.30) / 0.36;
    var cm = mix(vec3<f32>(0.11, 0.116, 0.130), vec3<f32>(0.88, 0.90, 0.93), exp(-cd * cd)) * knurl;
    let end_line = smoothstep(0.014, 0.019, abs(col_loc.x));
    cm = cm * (1.0 - 0.45 * end_line);
    acc = vec4<f32>(cm * a, a) + acc * (1.0 - a);
  }}

  // 5. Brushed-Silver Curved J-Hook Finger Lift
  let fl0 = p_head + f_dir * 0.010 + f_perp * 0.020;
  let fl1 = p_head + f_dir * 0.028 + f_perp * 0.052;
  let fl2 = p_head + f_dir * 0.016 + f_perp * 0.072;
  let d_seg1 = sd_segment(pa, fl0, fl1) - 0.0048;
  let d_seg2 = sd_segment(pa, fl1, fl2) - 0.0048;
  let d_lift = min(d_seg1, d_seg2);
  let d_knob = length(pa - fl2) - 0.0068;
  let d_fl = min(d_lift, d_knob);
  if (d_fl < 0.0045) {{
    let a = 1.0 - smoothstep(-0.0028, 0.0028, d_fl);
    let fl_t = select(normalize(fl2 - fl1), normalize(fl1 - fl0), d_seg1 <= d_seg2);
    let fl_n = vec2<f32>(-fl_t.y, fl_t.x);
    let fl_ref = select(fl1, fl0, d_seg1 <= d_seg2);
    let fl_cyl = clamp(dot(pa - fl_ref, fl_n) / 0.0048, -1.0, 1.0);
    let lit_side = dot(fl_n * fl_cyl, key_xy);
    let fd = (lit_side - 0.38) / 0.56;
    var lm = mix(vec3<f32>(0.18, 0.19, 0.22), vec3<f32>(0.76, 0.78, 0.82), exp(-fd * fd));
    if (d_knob < d_lift) {{
      let kr = (pa - fl2) / 0.0068;
      let k_lit = 0.5 + 0.5 * dot(kr, key_xy);
      lm = mix(vec3<f32>(0.20, 0.21, 0.25), vec3<f32>(0.74, 0.76, 0.80), k_lit);
    }}
    lm = lm * mix(0.68, 1.0, smoothstep(0.0, 0.016, length(pa - fl0)));
    acc = vec4<f32>(lm * a, a) + acc * (1.0 - a);
  }}

  // 6. De-Robotized Matte-Obsidian Headshell w/ Oblong Slots & Bevelled Copper Ring
  let h_loc = vec2<f32>(dot(pa - p_head, f_dir), dot(pa - p_head, f_perp));
  let d_head = sd_round_box(h_loc, vec2<f32>(0.055, 0.024), 0.0065);
  if (d_head < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_head);
    let cyl_h = clamp(h_loc.y / 0.024, -1.0, 1.0);
    let top_grad = 0.5 + 0.5 * (-cyl_h);
    var hm = mix(vec3<f32>(0.068, 0.071, 0.082), vec3<f32>(0.22, 0.23, 0.27), pow(max(top_grad, 0.0), 1.15)) + matte_grain;
    let edge_hi = smoothstep(-0.024, -0.017, h_loc.y) * (1.0 - smoothstep(-0.017, -0.010, h_loc.y));
    hm = hm + vec3<f32>(0.24, 0.25, 0.29) * edge_hi;
    let slot1 = 1.0 - smoothstep(0.0026, 0.0040, sd_round_box(h_loc - vec2<f32>(-0.014, -0.011), vec2<f32>(0.012, 0.0012), 0.001));
    let slot2 = 1.0 - smoothstep(0.0026, 0.0040, sd_round_box(h_loc - vec2<f32>(-0.014,  0.011), vec2<f32>(0.012, 0.0012), 0.001));
    hm = mix(hm, vec3<f32>(0.028, 0.030, 0.036), max(slot1, slot2) * 0.90);
    let screw1 = 1.0 - smoothstep(0.0024, 0.0038, length(h_loc - vec2<f32>(-0.012, -0.011)));
    let screw2 = 1.0 - smoothstep(0.0024, 0.0038, length(h_loc - vec2<f32>(-0.012,  0.011)));
    hm = mix(hm, vec3<f32>(0.32, 0.34, 0.38) * (0.65 + 0.55 * top_grad), max(screw1, screw2) * 0.82);

    let stripe = smoothstep(0.015, 0.0185, h_loc.x) * (1.0 - smoothstep(0.031, 0.0345, h_loc.x));
    let copper_lit = 0.50 + 0.50 * sqrt(max(0.0, 1.0 - cyl_h * cyl_h)) * (0.45 + 0.55 * (-cyl_h));
    let cpd = (cyl_h + 0.32) / 0.26;
    let copper = vec3<f32>(0.84, 0.48, 0.27) * copper_lit + vec3<f32>(0.18, 0.09, 0.03) * exp(-cpd * cpd);
    hm = mix(hm, copper, stripe);
    let groove_line = (1.0 - smoothstep(0.0005, 0.0022, abs(h_loc.x - 0.015))) +
                      (1.0 - smoothstep(0.0005, 0.0022, abs(h_loc.x - 0.0345)));
    hm = hm * (1.0 - 0.55 * clamp(groove_line, 0.0, 1.0));
    let tip_notch = 1.0 - smoothstep(0.0018, 0.0032, sd_segment(h_loc, vec2<f32>(0.044, 0.0), vec2<f32>(0.054, 0.0)));
    hm = mix(hm, vec3<f32>(0.68, 0.65, 0.58), tip_notch * 0.72);
    hm = hm + vec3<f32>(0.75, 0.80, 0.88) * (smoothstep(0.016, 0.024, h_loc.y) + smoothstep(0.046, 0.055, h_loc.x)) * 0.11;
    acc = vec4<f32>(hm * a, a) + acc * (1.0 - a);
  }}

  // 7. U-Shaped Gimbal Yoke Bridge, Bearing Pins & Machined Pivot Cap
  let y_loc = vec2<f32>(dot(p - pivot, dir), dot(p - pivot, perp));
  let d_yoke = sd_round_box(y_loc, vec2<f32>(0.036, 0.068), 0.010);
  if (d_yoke < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_yoke);
    let lit = 0.5 + 0.5 * (-y_loc.y / 0.068);
    var ym = mix(vec3<f32>(0.08, 0.084, 0.096), vec3<f32>(0.26, 0.27, 0.31), lit) + matte_grain;
    let p_l = 1.0 - smoothstep(0.006, 0.009, length(y_loc - vec2<f32>(0.0, -0.052)));
    let p_r = 1.0 - smoothstep(0.006, 0.009, length(y_loc - vec2<f32>(0.0,  0.052)));
    ym = mix(ym, vec3<f32>(0.62, 0.64, 0.68) * (0.65 + 0.45 * lit), max(p_l, p_r) * 0.85);
    ym = ym + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, d_yoke) * 0.09;
    acc = vec4<f32>(ym * a, a) + acc * (1.0 - a);
  }}

  let d_cap = length(p - pivot) - 0.036;
  if (d_cap < 0.005) {{
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_cap);
    let rel = (p - pivot) / 0.036;
    let r_c = length(rel);
    let light = 0.52 + 0.48 * dot(rel, key_xy);
    var cm = mix(vec3<f32>(0.28, 0.29, 0.33), vec3<f32>(0.86, 0.88, 0.91), clamp(light, 0.0, 1.0));
    let groove = smoothstep(0.55, 0.62, r_c) * (1.0 - smoothstep(0.70, 0.78, r_c));
    cm = cm * (1.0 - 0.38 * groove);
    let inner = 1.0 - smoothstep(0.28, 0.34, r_c);
    cm = mix(cm, vec3<f32>(0.54, 0.56, 0.60) + vec3<f32>(0.24) * max(0.0, light - 0.5), inner);
    acc = vec4<f32>(cm * a, a) + acc * (1.0 - a);
  }}

  return acc;
}}
"#
    )
}
