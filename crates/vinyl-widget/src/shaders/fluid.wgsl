// 160x160 R16Float Curl-advection liquid vinyl Ping-Pong shader (1:1 port of fluid.ts).
// CRITICAL: R16Float is signed half-float without Unorm [0, 1] clamping — clamp01_safe()
// guards BOTH inputs and output against overflow and NaN propagation!
struct FluidUniforms {
  tilt_x: f32,
  tilt_y: f32,
  time: f32,
  omega: f32,
  energy: f32,
  init_flag: i32,
  _pad0: i32,
  _pad1: i32,
};

@group(0) @binding(0) var<uniform> fu: FluidUniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_prev: texture_2d<f32>;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
  var p = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>( 3.0, -1.0),
    vec2<f32>(-1.0,  3.0),
  );
  var out: VsOut;
  let xy = p[vid];
  out.pos = vec4<f32>(xy, 0.0, 1.0);
  out.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
  return out;
}

fn clamp01_safe(v: f32) -> f32 {
  // NaN >= 0.0 evaluates false -> 0.0; negatives -> 0.0; >1.0 -> 1.0
  return min(select(0.0, v, v >= 0.0), 1.0);
}

fn marble_field(p: vec2<f32>, t: f32, tilt: vec2<f32>) -> f32 {
  let q = p - tilt * 0.14;
  let r = length(q);
  let a = atan2(q.y, q.x);
  let w1 = sin(a * 2.0 + r * 6.5 - t * 0.55);
  let w2 = cos(a * 3.0 - r * 5.2 + t * 0.42 + w1 * 0.9);
  let w3 = sin(q.x * 4.4 - q.y * 3.6 + t * 0.35 + w2 * 0.85);
  return 0.5 + 0.5 * (w1 * 0.38 + w2 * 0.34 + w3 * 0.28);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let p = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
  let r = length(p);
  let cavity = smoothstep(LABEL_R + 0.018, LABEL_R + 0.056, r) *
               (1.0 - smoothstep(DISC_R - 0.054, DISC_R - 0.018, r));

  // Resting baseline outside cavity is strictly 0.0 (matches fluid.ts line 41)
  if (cavity <= 0.001) {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
  }

  let tilt = vec2<f32>(fu.tilt_x, fu.tilt_y);
  if (fu.init_flag == 1) {
    let init_h = smoothstep(0.28, 0.78, marble_field(p, 0.0, vec2<f32>(0.0)));
    return vec4<f32>(clamp01_safe(init_h * cavity), 0.0, 0.0, 1.0);
  }

  let rad = p / max(r, 1e-4);
  let tang = vec2<f32>(rad.y, -rad.x);

  let t = fu.time * 0.28;
  let swirl = vec2<f32>(
    sin(p.y * 5.0 + t) * cos(p.x * 3.8 - t * 0.5),
    -cos(p.x * 4.8 - t * 0.7) * sin(p.y * 4.1 + t * 0.45)
  ) * 0.0038 * (0.35 + fu.energy * 0.85);

  let adv = swirl + tilt * (0.0022 * fu.energy) + tang * (0.0012 + 0.0018 * fu.energy) + rad * (sin(t + r * 6.0) * 0.0006);
  let src_uv = clamp(vec2<f32>(in.uv.x - adv.x, in.uv.y + adv.y), vec2<f32>(0.006), vec2<f32>(0.994));

  let c0 = clamp01_safe(textureSampleLevel(tex_prev, samp, src_uv, 0.0).r);
  let b1 = clamp01_safe(textureSampleLevel(tex_prev, samp, src_uv + vec2<f32>(0.009, 0.007), 0.0).r);
  let b2 = clamp01_safe(textureSampleLevel(tex_prev, samp, src_uv - vec2<f32>(0.009, 0.007), 0.0).r);
  var h = c0 * 0.88 + (b1 + b2) * 0.06;

  let target_h = smoothstep(0.26, 0.80, marble_field(p, fu.time * 0.45, tilt));
  h = mix(h, target_h, 0.055) * cavity;

  return vec4<f32>(clamp01_safe(h), 0.0, 0.0, 1.0);
}
