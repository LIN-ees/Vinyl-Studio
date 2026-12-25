  if (cavity > 0.002) {
    let Nliq = normalize(vec3<f32>(-liq_grad * 14.0, 1.0));
    let fill_mask = smoothstep(0.16, 0.68, f0) * cavity;
    let depth = smoothstep(0.16, 0.88, f0);
    let mica = 0.88 + 0.24 * sin(f0 * 11.0 + p.x * 2.2 - p.y * 1.8);
    let luminous_edge = mix(u.swirl_accent.rgb * 1.12, u.rim_highlight.rgb * 1.18, 0.62);
    let rich_core = mix(u.swirl_accent.rgb * 1.05, u.swirl_accent.rgb * 0.62 + u.rim_highlight.rgb * 0.16, depth);
    let liq_col = mix(luminous_edge, rich_core, depth) * mica;

    let liq_diff = clamp(dot(Nliq, L1) * 0.72 + dot(Nliq, L2) * 0.28, 0.62, 1.18);
    let liq_spec = fast_pow32(max(0.0, dot(Nliq, H1))) * 0.42 +
                   fast_pow16(max(0.0, dot(Nliq, H2))) * 0.12;
    let meniscus = clamp(length(liq_grad) * 3.0, 0.0, 1.0) * max(0.0, dot(Nliq, L1)) * 0.26;

    col = mix(col, liq_col * liq_diff, fill_mask * (0.62 + 0.26 * depth));
    col = col + mix(u.rim_highlight.rgb, key_warm, 0.60) * (liq_spec + meniscus) * cavity * smoothstep(0.10, 0.40, f0);
  }
  let cc = max(0.0, dot(vec3<f32>(0.0, 0.0, 1.0), H1));
  var cc_pow = cc * cc;
  cc_pow = cc_pow * cc_pow;
  cc_pow = cc_pow * cc_pow;
  col = col + key_warm * cc_pow * 0.065 * in_groove_zone;
