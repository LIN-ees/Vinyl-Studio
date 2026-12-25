@group(0) @binding(0) var<uniform> u: Uniforms;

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let p = in.ndc;
  let off = vec2<f32>(0.025 - u.tilt_x * 0.014, -0.040 - u.tilt_y * 0.014);
  let d = length(p - off) - PLATTER_OUTER;
  let sh = (1.0 - smoothstep(-0.03, 0.125, d)) * 0.48;
  let contact = (1.0 - smoothstep(-0.015, 0.024, length(p - vec2<f32>(0.006, -0.008)) - PLATTER_OUTER)) * 0.28;
  let a = clamp(max(sh, contact), 0.0, 0.60);
  return vec4<f32>(0.0, 0.0, 0.0, a);
}
