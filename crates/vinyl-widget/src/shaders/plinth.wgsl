// Procedural turntable plinth shader (`Aluminum`, `Walnut`, `Smoked Acrylic`).
// Sized to half_extents = 0.845, corner_r = 0.090 with natural bottom-right 10:30 drop shadow
// fading to alpha = 0 by 0.958 (< 1.0 -> ~7px zero-alpha safety margin at 325x325!).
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
  if (u.plinth_id == 0) {
    return vec4<f32>(0.0);
  }
  let p = in.ndc;
  let half_ext = vec2<f32>(0.755, 0.755); // outer edge at 0.755 + 0.090 = 0.845
  let corner_r = 0.090;
  let d = sd_round_box(p, half_ext, corner_r);

  // Natural bottom-right drop shadow (max reach 0.845 + 0.028 + 0.085 = 0.958 < 1.0!)
  let sh_off = vec2<f32>(0.018, -0.028);
  let d_sh = sd_round_box(p - sh_off, half_ext, corner_r);
  let sh_soft = (1.0 - smoothstep(-0.018, 0.085, d_sh)) * 0.44;
  let d_cnt = sd_round_box(p - vec2<f32>(0.005, -0.008), half_ext, corner_r);
  let sh_cnt = (1.0 - smoothstep(-0.008, 0.022, d_cnt)) * 0.24;
  let sh_a = clamp(max(sh_soft, sh_cnt), 0.0, 0.56);
  var acc = vec4<f32>(0.0, 0.0, 0.0, sh_a);

  if (d < 0.004) {
    let mask = 1.0 - smoothstep(-0.0028, 0.0028, d);
    let diag = clamp((p.x - p.y) * 0.42 + 0.5, 0.0, 1.0); // 0=top-left lit, 1=bottom-right shaded
    let grain = (hash12(in.pos.xy) - 0.5) * 0.016;
    let key_xy = normalize(vec2<f32>(-0.56, 0.60));
    let rim_mask = smoothstep(-0.022, -0.001, d);
    let tl_edge = max(0.0, dot(normalize(p + vec2<f32>(1e-5)), key_xy));
    let br_edge = max(0.0, dot(normalize(p + vec2<f32>(1e-5)), -key_xy));

    var col = vec3<f32>(0.0);
    var body_a = 1.0;

    if (u.plinth_id == 1) {
      // Matte anodized brushed Aluminum (softened top-left chamfer to avoid plastic glare)
      let brush = 0.985 + 0.015 * sin(p.y * 420.0 + vnoise(p * vec2<f32>(18.0, 190.0)) * 2.0);
      col = mix(vec3<f32>(0.89, 0.905, 0.925), vec3<f32>(0.73, 0.755, 0.795), diag) * brush + grain * 0.8;
      col = col + vec3<f32>(0.98, 0.99, 1.0) * rim_mask * tl_edge * 0.14;
      col = col * (1.0 - rim_mask * br_edge * 0.12);
    } else if (u.plinth_id == 2) {
      // Satin oiled Walnut with domain-warped vertical grain
      let w_warp = fbm4(p * vec2<f32>(5.5, 1.6));
      let ring = 0.5 + 0.5 * sin(p.x * 26.0 + w_warp * 8.5);
      let wood = mix(vec3<f32>(0.16, 0.095, 0.058), vec3<f32>(0.34, 0.215, 0.135), ring * 0.65 + w_warp * 0.35);
      col = mix(wood * 1.14, wood * 0.76, diag) + grain * 0.7;
      col = col + vec3<f32>(0.95, 0.78, 0.58) * rim_mask * tl_edge * 0.18;
      col = col * (1.0 - rim_mask * br_edge * 0.22);
    } else {
      // Restrained Smoked Translucent Acrylic (no DComp backdrop blur -> clean low-cost glass edge)
      col = mix(vec3<f32>(0.19, 0.21, 0.26), vec3<f32>(0.08, 0.095, 0.125), diag) + grain * 1.1;
      col = col + vec3<f32>(0.85, 0.90, 1.0) * rim_mask * (0.20 + 0.18 * tl_edge);
      body_a = 0.64 + rim_mask * 0.18;
    }

    // Subtle recessed circular well shadow beneath the platter
    let well_r = 0.794 * u.plinth_scale;
    let well_d = length(p) - well_r;
    if (well_d < 0.028) {
      let well_sh = (1.0 - smoothstep(-0.008, 0.026, well_d)) * 0.28;
      col = col * (1.0 - well_sh);
    }

    // 4 machined recessed corner micro-screws
    let sp = 0.742;
    let corners = array<vec2<f32>, 4>(
      vec2<f32>(-sp,  sp),
      vec2<f32>( sp,  sp),
      vec2<f32>(-sp, -sp),
      vec2<f32>( sp, -sp),
    );
    for (var i = 0; i < 4; i = i + 1) {
      let rel = p - corners[i];
      let ds = length(rel) - 0.020;
      if (ds < 0.004) {
        let sa = 1.0 - smoothstep(-0.002, 0.002, ds);
        let lit = 0.5 + 0.5 * dot(normalize(rel + vec2<f32>(1e-5)), key_xy);
        var sc = select(
          mix(vec3<f32>(0.16, 0.17, 0.20), vec3<f32>(0.42, 0.44, 0.48), lit),
          mix(vec3<f32>(0.42, 0.44, 0.48), vec3<f32>(0.78, 0.80, 0.84), lit),
          u.plinth_id == 1
        );
        let rot = vec2<f32>(rel.x * 0.707 + rel.y * 0.707, -rel.x * 0.707 + rel.y * 0.707);
        let slot = (1.0 - smoothstep(0.0018, 0.0032, abs(rot.y))) * step(abs(rot.x), 0.013);
        sc = mix(sc, sc * 0.34, slot);
        col = mix(col, sc, sa);
      }
    }

    // Bottom-left miniature warm-amber status LED (aligned with Dieter Rams / TE industrial cue)
    let led_pos = vec2<f32>(-0.675, -0.680);
    let led_d = length(p - led_pos);
    let led_core = 1.0 - smoothstep(0.009, 0.014, led_d);
    let led_halo = (1.0 - smoothstep(0.010, 0.044, led_d)) * u.is_playing * 0.42;
    let led_col = mix(vec3<f32>(0.26, 0.24, 0.22), vec3<f32>(0.98, 0.66, 0.28), u.is_playing);
    col = col + vec3<f32>(0.98, 0.62, 0.22) * led_halo;
    col = mix(col, led_col, led_core);

    let out_a = mask * body_a;
    acc = vec4<f32>(col * out_a, out_a) + acc * (1.0 - out_a);
  }

  return acc;
}
