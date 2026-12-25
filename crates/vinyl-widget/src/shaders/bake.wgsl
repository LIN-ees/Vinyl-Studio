@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_cover: texture_2d<f32>;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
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
  out.ndc = xy;
  return out;
}

fn eval_base_vinyl(lp: vec2<f32>, r: f32) -> vec3<f32> {
  let ring_t = clamp((r - LABEL_R) / (DISC_R - LABEL_R), 0.0, 1.0);
  let wp = lp * 3.0;
  let warp = fbm4(wp + vec2<f32>(fbm4(wp + vec2<f32>(1.4, 3.8)), fbm4(wp + vec2<f32>(5.1, 2.3))));
  if (u.finish_id == 0) {
    let deep_wax = mix(vec3<f32>(0.032, 0.033, 0.038), u.base_tint.rgb * 0.28, 0.55);
    let warm_tone = mix(deep_wax, u.base_tint.rgb * 0.52, warp * 0.45);
    return mix(deep_wax, warm_tone, smoothstep(0.05, 0.65, ring_t));
  }
  if (u.finish_id == 1) {
    // Translucent smoked PVC backing for liquid-filled record (1:1 port of bake.ts)
    let cavity = mix(u.base_tint.rgb * 0.24, u.base_tint.rgb * 0.46, warp * 0.72);
    let inner_rim = smoothstep(0.0, 0.07, ring_t);
    let outer_rim = 1.0 - smoothstep(0.92, 1.0, ring_t);
    let clear_glass = inner_rim * outer_rim;
    return mix(u.base_tint.rgb * 0.58 + u.rim_highlight.rgb * 0.08, cavity, clear_glass);
  }
  if (u.finish_id == 2) {
    let velvet = mix(vec3<f32>(0.042, 0.040, 0.055), u.base_tint.rgb * 0.44, 0.62);
    let nebula = smoothstep(0.32, 0.78, warp);
    return mix(velvet, u.swirl_accent.rgb * 0.26 + u.base_tint.rgb * 0.34, nebula * 0.52);
  }
  // Finish 3: Pearl nacreous warm silk base
  let silk = fbm4(lp * 2.6 + vec2<f32>(warp * 2.1, -warp * 1.6));
  let base_p = mix(u.base_tint.rgb * 0.72, u.rim_highlight.rgb * 0.82, smoothstep(0.28, 0.78, silk));
  return mix(base_p, u.swirl_accent.rgb * 0.76, smoothstep(0.42, 0.85, warp) * 0.38);
}

fn eval_platter_rim(r: f32, a: f32) -> vec3<f32> {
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
}

struct BakeOut {
  @location(0) albedo: vec4<f32>,
  @location(1) groove: vec4<f32>,
};

@fragment
fn fs_main(in: VsOut) -> BakeOut {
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

  for (var i = 0; i < 4; i = i + 1) {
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

    if (r >= DISC_R) {
      col = eval_platter_rim(r, a);
    } else {
      col = eval_base_vinyl(lp, r);
      gi = compute_baked_track_info(r, u.track_bands);

      let rn = clamp((GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER), 0.0, 1.0);
      let band = track_band_mask(rn, u.track_bands);
      let in_groove = smoothstep(LABEL_R, LABEL_R + 0.022, r) * (1.0 - smoothstep(DISC_R - 0.018, DISC_R, r));
      col = col * mix(1.0, 0.80 + 0.20 * band, in_groove);

      let micro_scr = smoothstep(0.994, 0.999, hash11(floor(a * 420.0 + r * 3.0))) * in_groove;
      col = col + vec3<f32>(0.025) * micro_scr;
      extra = select(micro_scr, fbm4(lp * 3.4 + vec2<f32>(0.6, 1.1)), u.finish_id == 3);

      let outer_lip = smoothstep(DISC_R - 0.028, DISC_R - 0.002, r);
      ao = ao * (1.0 - 0.24 * outer_lip);
      let label_dist = (r - (LABEL_R + 0.016)) / 0.010;
      let label_lip = exp(-label_dist * label_dist);
      ao = ao * (1.0 - 0.26 * label_lip);

      if (r < LABEL_R + 0.004) {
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
      }

      let disc_edge = smoothstep(DISC_R - 0.004, DISC_R + 0.002, r);
      col = mix(col, eval_platter_rim(r, a), disc_edge);
    }

    sum_col = sum_col + col * ao * cov;
    sum_alpha = sum_alpha + cov;
    sum_groove = sum_groove + vec4<f32>(gi, ao, extra);
  }

  var out: BakeOut;
  out.albedo = vec4<f32>(sum_col * 0.25, sum_alpha * 0.25);
  out.groove = sum_groove * 0.25;
  return out;
}
