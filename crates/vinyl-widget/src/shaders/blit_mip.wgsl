// Alpha-weighted linear-light 4-tap mipmap downsample for premultiplied sRGB `Rgba8Unorm`.
// Prevents BOTH darkening on downsampled grooves/strobe dots AND black fringes on transparent borders.
@group(0) @binding(0) var src_tex: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
  var p = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>( 3.0, -1.0),
    vec2<f32>(-1.0,  3.0),
  );
  return vec4<f32>(p[vid], 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  let dst = vec2<i32>(pos.xy);
  let src_dims = vec2<i32>(textureDimensions(src_tex, 0));
  let base = dst * 2;
  let max_coord = max(src_dims - vec2<i32>(1, 1), vec2<i32>(0, 0));

  var sum_lin = vec3<f32>(0.0);
  var sum_a = 0.0;

  for (var dy = 0; dy < 2; dy = dy + 1) {
    for (var dx = 0; dx < 2; dx = dx + 1) {
      let sc = clamp(base + vec2<i32>(dx, dy), vec2<i32>(0, 0), max_coord);
      let s = textureLoad(src_tex, sc, 0);
      let a = clamp(s.a, 0.0, 1.0);
      if (a > 1e-5) {
        let straight_srgb = clamp(s.rgb / a, vec3<f32>(0.0), vec3<f32>(1.0));
        let lin = srgb_to_linear_v3(straight_srgb);
        sum_lin = sum_lin + lin * a;
        sum_a = sum_a + a;
      }
    }
  }

  if (sum_a <= 1e-5) {
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
  }
  let out_a = sum_a * 0.25;
  let out_lin = sum_lin / sum_a;
  let out_srgb = linear_to_srgb_v3(out_lin);
  return vec4<f32>(out_srgb * out_a, out_a);
}
