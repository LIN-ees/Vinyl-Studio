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
  plinth_id: i32,
  plinth_scale: f32,
  is_playing: f32,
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

fn srgb_to_linear_v3(c_in: vec3<f32>) -> vec3<f32> {
  let c = clamp(c_in, vec3<f32>(0.0), vec3<f32>(1.0));
  let lo = c / 12.92;
  let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
  return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb_v3(c_in: vec3<f32>) -> vec3<f32> {
  let c = clamp(c_in, vec3<f32>(0.0), vec3<f32>(1.0));
  let lo = c * 12.92;
  let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
  return select(hi, lo, c <= vec3<f32>(0.0031308));
}
