  let diff_gate = clamp(satin * 2.1 + bow_core * 1.45, 0.0, 1.0) * in_groove_zone;
  let prism_phase = dot(T, H1) * 1.9 + r * 3.8 + u.tilt_x * 0.55 + u.tilt_y * 0.25 + warp * 1.5;
  let prism = vec3<f32>(0.5) + 0.5 * cos(TAU * (prism_phase + vec3<f32>(0.0, 0.33, 0.67)));
  col = mix(col, col + prism * 0.48, diff_gate * 0.72);

  let flake_gate = 0.34 + 1.25 * diff_gate;
  let fg1 = local_p * 54.0;
  let id1 = floor(fg1);
  let r1 = hash22(id1) - 0.5;
  let d1 = length((fract(fg1) - 0.5) - r1 * 0.62);
  let ln1 = (hash22(id1 + 19.7) - 0.5) * 1.9;
  let n1 = normalize(vec3<f32>(c * ln1.x + s * ln1.y, -s * ln1.x + c * ln1.y, 1.0));
  let s1a = clamp((dot(n1, H1) - 0.85) / 0.15, 0.0, 1.0);
  let s1b = clamp((dot(n1, H2) - 0.85) / 0.15, 0.0, 1.0);
  let sp1 = s1a * s1a * s1a + s1b * s1b * s1b;
  let m1 = smoothstep(0.17, 0.02, d1) * step(0.54, hash12(id1 + 5.3));

  let fg2 = vec2<f32>(local_p.x * 0.71 - local_p.y * 0.71, local_p.x * 0.71 + local_p.y * 0.71) * 90.0;
  let id2 = floor(fg2);
  let r2 = hash22(id2 + 41.2) - 0.5;
  let d2 = length((fract(fg2) - 0.5) - r2 * 0.62);
  let ln2 = (hash22(id2 + 73.1) - 0.5) * 2.0;
  let n2 = normalize(vec3<f32>(c * ln2.x + s * ln2.y, -s * ln2.x + c * ln2.y, 1.0));
  let s2a = clamp((dot(n2, H1) - 0.88) / 0.12, 0.0, 1.0);
  let s2b = clamp((dot(n2, H2) - 0.88) / 0.12, 0.0, 1.0);
  let sp2 = s2a * s2a * s2a + s2b * s2b * s2b;
  let m2 = smoothstep(0.16, 0.02, d2) * step(0.58, hash12(id2 + 11.7));

  col = col + (mix(u.rim_highlight.rgb, prism, 0.48) * sp1 * m1 * 1.48 + mix(key_warm, u.rim_highlight.rgb, 0.28) * sp2 * m2 * 1.88) * flake_gate * in_groove_zone;
