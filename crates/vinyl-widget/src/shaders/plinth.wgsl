// Procedural turntable plinth shader (`Aluminum`, `Walnut`, `Smoked Acrylic`, `Space Gray`).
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
  if (u.plinth_id == 5) {
    // Unified 10:30 Squircle drop shadow for Glass Sleeve + smooth lifted-disc desktop shadow.
    // Fades disc shadow smoothly near dx = 0 and combines with max() to prevent double-darkening
    // at sleeve bottom-right corner. Peak lift bottom reach: 130 + 105.05 + 3.5 + 18.0 = 256.55 < 260 DIP!
    let inv_aspect = max(u.rim_highlight.w, 1e-4);
    let pw = vec2<f32>(in.ndc.x * (1.0 / inv_aspect), in.ndc.y);
    let sleeve_cx = u.arm_angle;
    let disc_cx = u.swirl_accent.w;
    let dx_dip = abs(disc_cx - sleeve_cx) * 130.0;

    // 1. Squircle sleeve shadow (n = 3.6, r = 22 DIP)
    let sh_off_s = vec2<f32>(3.0 / 130.0, -4.5 / 130.0);
    let qs = abs(pw - sh_off_s - vec2<f32>(sleeve_cx, 0.0)) - vec2<f32>((110.0 - 22.0) / 130.0);
    let qsp = max(qs, vec2<f32>(0.0));
    let d_sq = pow(pow(qsp.x, 3.6) + pow(qsp.y, 3.6), 1.0 / 3.6) + min(max(qs.x, qs.y), 0.0) - (22.0 / 130.0);
    let d_s = d_sq + (1.2 / 130.0);
    var sa_s = 0.0;
    let max_rs = 14.0 / 130.0;
    if (d_s < max_rs) {
      let wt = clamp((max_rs - d_s) / (4.5 / 130.0), 0.0, 1.0);
      let win = wt * wt * (3.0 - 2.0 * wt);
      let xs = clamp(d_s / (4.6 / 130.0), -5.0, 5.0);
      let cdf_s = 0.5 * (1.0 - tanh(0.79788456 * xs * (1.0 + 0.044715 * xs * xs)));
      sa_s = clamp(0.24 * cdf_s * win, 0.0, 1.0);
    }

    // 2. External lifted-disc desktop shadow (faded out near dx = 0 so steady float never doubles!)
    let ext_fade = smoothstep(4.0, 36.0, dx_dip);
    var sa_d = 0.0;
    if (ext_fade > 0.001) {
      let sh_off_d = vec2<f32>(3.5 / 130.0, -3.5 / 130.0);
      let r_disc_w = DISC_R * u.plinth_scale;
      let d_d = length(pw - sh_off_d - vec2<f32>(disc_cx, 0.0)) - r_disc_w;
      let max_rd = 18.0 / 130.0;
      if (d_d < max_rd) {
        let wt = clamp((max_rd - d_d) / (5.5 / 130.0), 0.0, 1.0);
        let win = wt * wt * (3.0 - 2.0 * wt);
        let xd = clamp(d_d / (6.0 / 130.0), -5.0, 5.0);
        let cdf_d = 0.5 * (1.0 - tanh(0.79788456 * xd * (1.0 + 0.044715 * xd * xd)));
        sa_d = clamp(0.14 * cdf_d * win * ext_fade, 0.0, 1.0);
      }
    }

    let sa = max(sa_s, sa_d);
    let sc = vec3<f32>(0.055, 0.047, 0.039); // warm charcoal rgb(14,12,10), safe on #12141A
    return vec4<f32>(sc * sa, sa);
  }
  let p = in.ndc;
  let half_ext = vec2<f32>(0.755, 0.755); // outer edge at 0.755 + 0.090 = 0.845
  let corner_r = 0.090;
  let d = sd_round_box(p, half_ext, corner_r);
  let px_ndc = max(fwidth(d), 0.002); // uniform control flow before branch!

  // Analytical 10:30 Gaussian CDF shadow matching HUD (max reach 0.845+0.032-0.012+0.088 = 0.953 < 1.0).
  // At HUD top border (11 DIP = 0.085 NDC below 0.845), residual alpha is < 1/255.
  let sh_off = vec2<f32>(0.020, -0.032);
  let sh_shrink = 0.012;
  let sh_sigma = 0.030;
  let sh_max_r = 0.088;
  let sh_win_span = 0.032;
  let d_sh = sd_round_box(p - sh_off, half_ext, corner_r) + sh_shrink;
  var sh_a = 0.0;
  if (d_sh < sh_max_r) {
    let wt = clamp((sh_max_r - d_sh) / sh_win_span, 0.0, 1.0);
    let win = wt * wt * (3.0 - 2.0 * wt);
    let x = clamp(d_sh / sh_sigma, -5.0, 5.0);
    let cdf = 0.5 * (1.0 - tanh(0.79788456 * x * (1.0 + 0.044715 * x * x)));
    let peak = select(
      select(select(0.26, 0.24, u.plinth_id == 4), 0.34, u.plinth_id == 2),
      0.24,
      u.plinth_id == 1
    );
    sh_a = clamp(peak * cdf * win, 0.0, 1.0);
  }
  // Dark-wallpaper-safe shadow tints (strictly <= #12141A so zero glow on dark desktops,
  // while preserving warm-umber tendency on #EFECE6 light paper):
  // Aluminum: rgb(18,14,10) | Walnut: rgb(16,11,8) | Space Gray: rgb(14,12,10) | Acrylic: rgb(6,7,9)
  let sh_col = select(
    select(
      select(vec3<f32>(0.024, 0.027, 0.035), vec3<f32>(0.055, 0.047, 0.039), u.plinth_id == 4),
      vec3<f32>(0.063, 0.043, 0.031),
      u.plinth_id == 2
    ),
    vec3<f32>(0.071, 0.055, 0.039),
    u.plinth_id == 1
  );
  var acc = vec4<f32>(sh_col * sh_a, sh_a);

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
      // Matte bead-blasted anodized Aluminum (peak ~0.91, never clips to #FFFFFF)
      let brush = 0.988 + 0.012 * sin(p.y * 420.0 + vnoise(p * vec2<f32>(18.0, 190.0)) * 2.0);
      let rim_soft = smoothstep(-0.028, -0.002, d);
      col = mix(vec3<f32>(0.858, 0.872, 0.892), vec3<f32>(0.728, 0.750, 0.785), diag) * brush + grain * 0.7;
      col = col + vec3<f32>(0.96, 0.97, 0.99) * rim_soft * tl_edge * 0.065;
      col = col * (1.0 - rim_soft * br_edge * 0.10);
      // Strictly interior ~0.5-1px warm-gray AO rim (never expands outside d=0 -> zero halo on dark walls)
      let inner_rim = smoothstep(-px_ndc * 1.65, -px_ndc * 0.18, d);
      col = mix(col, vec3<f32>(0.157, 0.137, 0.110), inner_rim * 0.145);
    } else if (u.plinth_id == 2) {
      // Satin oiled Walnut with domain-warped vertical grain
      let w_warp = fbm4(p * vec2<f32>(5.5, 1.6));
      let ring = 0.5 + 0.5 * sin(p.x * 26.0 + w_warp * 8.5);
      let wood = mix(vec3<f32>(0.16, 0.095, 0.058), vec3<f32>(0.34, 0.215, 0.135), ring * 0.65 + w_warp * 0.35);
      col = mix(wood * 1.14, wood * 0.76, diag) + grain * 0.7;
      col = col + vec3<f32>(0.95, 0.78, 0.58) * rim_mask * tl_edge * 0.18;
      col = col * (1.0 - rim_mask * br_edge * 0.22);
    } else if (u.plinth_id == 4) {
      // Brushed anodized Space Gray aluminum: bright 10:30 cool silver-gray (#797E87) -> #40444A shaded corner
      let br1 = vnoise(vec2<f32>(p.x * 11.0, p.y * 260.0)) - 0.5;
      let br2 = vnoise(vec2<f32>(p.x * 26.0, p.y * 540.0)) - 0.5;
      let brush = 1.0 + (br1 * 0.048 + br2 * 0.026);
      let sheen = exp(-pow((p.x + p.y) * 1.15 - 0.14, 2.0) * 1.9) * 0.055;
      col = (mix(vec3<f32>(0.475, 0.495, 0.528), vec3<f32>(0.245, 0.260, 0.285), diag) + vec3<f32>(sheen)) * brush + grain * 0.35;
      // Crisp ~1px CNC chamfer highlight along 10:30 (strictly interior, zero outer halo)
      let cnc_edge = smoothstep(-px_ndc * 2.2, -px_ndc * 0.45, d) * (1.0 - smoothstep(-px_ndc * 0.35, px_ndc * 0.15, d));
      let tl_sharp = pow(tl_edge, 1.35);
      col = mix(col, vec3<f32>(0.71, 0.735, 0.77), cnc_edge * tl_sharp * 0.84);
      let bevel_shade = smoothstep(-0.016, -0.0015, d);
      col = col * (1.0 - bevel_shade * br_edge * 0.24);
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
      if (ds < 0.0055) {
        if (u.plinth_id == 4) {
          // Crisp dark countersink pocket around machined screw head
          let pocket = (1.0 - smoothstep(0.0005, 0.0045, ds)) * smoothstep(-0.0025, 0.0008, ds);
          col = col * (1.0 - pocket * 0.52);
        }
        if (ds < 0.0035) {
          let sa = 1.0 - smoothstep(-0.002, 0.002, ds);
          let lit = 0.5 + 0.5 * dot(normalize(rel + vec2<f32>(1e-5)), key_xy);
          var sc = select(
            select(
              mix(vec3<f32>(0.16, 0.17, 0.20), vec3<f32>(0.42, 0.44, 0.48), lit),
              mix(vec3<f32>(0.24, 0.255, 0.28), vec3<f32>(0.72, 0.75, 0.79), lit),
              u.plinth_id == 4
            ),
            mix(vec3<f32>(0.42, 0.44, 0.48), vec3<f32>(0.78, 0.80, 0.84), lit),
            u.plinth_id == 1
          );
          let rot = vec2<f32>(rel.x * 0.707 + rel.y * 0.707, -rel.x * 0.707 + rel.y * 0.707);
          let slot = (1.0 - smoothstep(0.0018, 0.0032, abs(rot.y))) * step(abs(rot.x), 0.013);
          let slot_mul = select(0.34, 0.28, u.plinth_id == 4);
          sc = mix(sc, sc * slot_mul, slot);
          col = mix(col, sc, sa);
        }
      }
    }

    // Bottom-left miniature warm-amber status LED (physical recessed socket + zero-additive pinhole jewel)
    let led_pos = vec2<f32>(-0.675, -0.680);
    let led_rel = p - led_pos;
    let led_d = length(led_rel);
    let bezel_outer = 1.0 - smoothstep(0.0105, 0.0138, led_d);
    let bezel_inner = smoothstep(0.0062, 0.0092, led_d);
    let bezel = bezel_outer * bezel_inner;
    let br_rim = max(0.0, dot(normalize(led_rel + vec2<f32>(1e-5)), -key_xy));
    let bezel_col = col * 0.34 + vec3<f32>(0.16, 0.16, 0.17) * br_rim * 0.35;
    col = mix(col, bezel_col, bezel * 0.90);
    // Decode `is_playing` from `2.0 * playing_01 + hover_t` so paused drag-hover never lights LED!
    let playing_led = step(1.5, u.is_playing);
    let h_t = 1.0 - smoothstep(0.0085, 0.022, led_d);
    let halo_str = select(0.24, 0.13, u.plinth_id == 1);
    let halo_col = select(vec3<f32>(0.90, 0.48, 0.12), vec3<f32>(0.84, 0.42, 0.08), u.plinth_id == 1);
    col = mix(col, halo_col, h_t * h_t * playing_led * halo_str);
    let led_core = 1.0 - smoothstep(0.0068, 0.0092, led_d);
    let glint_d = length(led_rel - vec2<f32>(-0.0020, 0.0022));
    let glint = 1.0 - smoothstep(0.0015, 0.0048, glint_d);
    let off_pin = vec3<f32>(0.15, 0.145, 0.14);
    let on_jewel = mix(vec3<f32>(0.88, 0.44, 0.07), vec3<f32>(1.00, 0.78, 0.36), glint * 0.72);
    let led_col = mix(off_pin, on_jewel, playing_led);
    col = mix(col, led_col, led_core);

    let out_a = mask * body_a;
    acc = vec4<f32>(col * out_a, out_a) + acc * (1.0 - out_a);
  }

  return acc;
}
