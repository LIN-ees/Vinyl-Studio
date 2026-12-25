  let n_wave = g_info.a;
  let irid_phase = n_wave * 0.90 + dot(rad_dir, H1) * 0.35 + u.tilt_x * 0.25;
  let nacre = vec3<f32>(0.70) + vec3<f32>(0.20) * cos(TAU * (irid_phase + vec3<f32>(0.02, 0.35, 0.68)));
  var fresnel = 1.0 - clamp(abs(dot(N, V)), 0.0, 1.0);
  fresnel = fresnel * fresnel;
  col = mix(col, mix(col, nacre * u.rim_highlight.rgb, 0.38), in_groove_zone * (0.28 + 0.44 * fresnel + satin));
  col = col + mix(u.rim_highlight.rgb, key_warm, 0.55) * satin * in_groove_zone * 0.30;
