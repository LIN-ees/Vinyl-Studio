@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex_albedo: texture_2d<f32>;
@group(0) @binding(3) var tex_groove: texture_2d<f32>;
@group(0) @binding(4) var tex_cover: texture_2d<f32>;
@group(0) @binding(5) var cover_samp: sampler;
@group(0) @binding(6) var tex_fluid: texture_2d<f32>;
@group(0) @binding(7) var tex_prev_albedo: texture_2d<f32>;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {
  var out: VsOut;
  let inv_aspect = select(1.0, u.rim_highlight.w, u.plinth_id == 5);
  let offset_x = select(0.0, u.swirl_accent.w, u.plinth_id == 5);
  out.pos = vec4<f32>((pos.x * u.plinth_scale + offset_x) * inv_aspect, pos.y * u.plinth_scale, 0.0, 1.0);
  out.ndc = pos;
  return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let p = in.ndc;
  let r = length(p);
  let dr = fwidth(r); // uniform control flow
  let inv_r = 1.0 / max(r, 1e-4);
  let dir2 = p * inv_r;
  let T2 = vec2<f32>(-dir2.y, dir2.x);

  // Strict CLOCKWISE screen rotation: +theta moves 12 o'clock -> 3 o'clock
  let c = cos(u.theta);
  let s = sin(u.theta);
  let local_p = vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
  let uv_rot = vec2<f32>(local_p.x * 0.5 + 0.5, 0.5 - local_p.y * 0.5);

  // Center-label UV & gradients computed STRICTLY in uniform control flow (BEFORE branch!)
  let uv_l = vec2<f32>(local_p.x / (LABEL_R * 2.0) + 0.5, 0.5 - local_p.y / (LABEL_R * 2.0));
  let duv_dx = dpdx(uv_l);
  let duv_dy = dpdy(uv_l);

  // Outer platter/groove sample uses zero-bias trilinear `tex_albedo` (preserves strobe AA!)
  // Negative `base_tint.w` signals sleeve-only cover dissolve (e.g. HD upgrade): never sample `tex_prev_albedo`!
  let cf_t = select(u.base_tint.w, 1.0, u.base_tint.w < 0.0);
  /*__SAMPLE_BLOCK__*/

  let is_platter = smoothstep(DISC_R - 0.003, DISC_R + 0.004, r);
  if (is_platter > 0.05 && abs(u.visual_omega) > 2.0) {
    let bt_world = vec2<f32>(c * T2.x - s * T2.y, s * T2.x + c * T2.y);
    let blur_step = vec2<f32>(bt_world.x, -bt_world.y) * 0.0045;
    let b1 = textureSampleLevel(tex_albedo, samp, uv_rot + blur_step, 0.0);
    let b2 = textureSampleLevel(tex_albedo, samp, uv_rot - blur_step, 0.0);
    baked = baked * 0.50 + (b1 + b2) * 0.25;
  }

  let is_sleeve = u.plinth_id == 5;
  let alpha_raw = baked.a;
  var alpha = select(alpha_raw, alpha_raw * (1.0 - smoothstep(DISC_R - 0.005, DISC_R - 0.001, r)), is_sleeve);
  let base_col = baked.rgb / max(alpha_raw, 1e-4);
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

  /*__FINISH_BLOCK__*/

  let spec_tint = mix(key_warm, u.rim_highlight.rgb, __RIM_MIX__);
  col = col + spec_tint * bow_core * in_groove_zone * __BOW_MUL__;
  col = col + mix(fill_cool, spec_tint, 0.6) * satin * in_groove_zone * __SAT_MUL__;

  if (is_platter > 0.01) {
    let ld1 = max(0.0, dot(rad_dir, L1));
    let ld2 = max(0.0, dot(rad_dir, L2));
    let p_lit = 0.55 + 0.45 * ld1 + 0.24 * ld2 * ld2;
    let rim_bevel = smoothstep(PLATTER_OUTER - 0.012, PLATTER_OUTER - 0.002, r);
    col = col * (0.68 + 0.42 * p_lit) + key_warm * rim_bevel * (0.14 + 0.30 * ld1);
  }

  let drop_hover = clamp(u.is_playing - 2.0 * step(1.5, u.is_playing), 0.0, 1.0);
  let disc_rim = smoothstep(DISC_R - 0.016, DISC_R - 0.003, r) * (1.0 - smoothstep(DISC_R - 0.003, DISC_R + 0.003, r));
  let hover_lip = select(0.38 * drop_hover, 0.0, is_sleeve);
  col = col + spec_tint * disc_rim * (0.22 + hover_lip + 0.34 * max(0.0, dot(rad_dir, L1)));
  /*__CLASSIC_RIM__*/
  if (!is_sleeve && drop_hover > 0.001) {
    let lbl_halo = smoothstep(LABEL_R - 0.008, LABEL_R + 0.004, r) * (1.0 - smoothstep(LABEL_R + 0.004, LABEL_R + 0.036, r));
    col = col + vec3<f32>(0.96, 0.98, 1.0) * lbl_halo * drop_hover * 0.40;
  }

  // Negative LOD bias (0.72x gradient) is STRICTLY isolated to the center label!
  if (r < LABEL_R + 0.005) {
    let lbl_mask = 1.0 - smoothstep(LABEL_R - 0.0025, LABEL_R + 0.0025, r);
    let sharp_cover = textureSampleGrad(tex_cover, cover_samp, uv_l, duv_dx * 0.72, duv_dy * 0.72).rgb;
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
    if (cf_t < 0.999) {
      lbl_col = linear_to_srgb_v3(mix(srgb_to_linear_v3(prev_lbl_srgb), srgb_to_linear_v3(lbl_col), cf_t));
    }
    if (!is_sleeve && drop_hover > 0.001) {
      lbl_col = lbl_col + vec3<f32>(0.035) * drop_hover;
    }
    col = mix(col, lbl_col, lbl_mask);
  }

  let r_hole = 0.028;
  if (is_sleeve) {
    // True hollow center hole revealing the stationary cover below + 0.5 DIP inner wall chamfer!
    let hole_cut = smoothstep(r_hole - 0.003, r_hole + 0.0025, r);
    alpha = alpha * hole_cut;
    if (r < r_hole + 0.011) {
      let wall = smoothstep(r_hole - 0.0005, r_hole + 0.0025, r) * (1.0 - smoothstep(r_hole + 0.004, r_hole + 0.0095, r));
      let tl_w = max(0.0, dot(dir2, normalize(vec2<f32>(-0.56, 0.60))));
      col = mix(col, vec3<f32>(0.14, 0.14, 0.16) + vec3<f32>(0.24) * tl_w, wall * 0.38);
    }
  } else if (r < SPINDLE_R + 0.004) {
    let sp_mask = 1.0 - smoothstep(SPINDLE_R - 0.0025, SPINDLE_R + 0.0025, r);
    let sp_n = p / SPINDLE_R;
    let sp_z = sqrt(max(0.0, 1.0 - dot(sp_n, sp_n)));
    let Nsp = normalize(vec3<f32>(sp_n * 0.85, sp_z));
    let sp_spec = fast_pow32(max(0.0, dot(Nsp, H1))) * 0.90 + fast_pow16(max(0.0, dot(Nsp, H2))) * 0.32;
    let sp_diff = 0.45 + 0.55 * max(0.0, dot(Nsp, L1));
    var steel = mix(vec3<f32>(0.24, 0.25, 0.28), vec3<f32>(0.86, 0.88, 0.92), sp_diff) + key_warm * sp_spec;
    steel = steel * mix(1.0, 0.62, smoothstep(SPINDLE_R * 0.78, SPINDLE_R, r) * 0.55);
    col = mix(col, steel, sp_mask);
  }

  return vec4<f32>(col * alpha, alpha);
}
