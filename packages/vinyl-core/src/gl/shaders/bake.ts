/**
 * Static 4x rotated-grid SSAA MRT baker (runs ONCE per track / finish change).
 * Bakes:
 *   location 0 (outAlbedo): premultiplied RGBA (vinyl base, track bands, label, pressing ring, brushed aluminum strobe platter)
 *   location 1 (outGroove): R (trackBandMask), G (low-freq macro density), B (pressing/bevel AO), A (extra)
 * Zero polar seams: all procedural patterns use 2D Cartesian coordinates or exact integer periodic angles.
 */

import { COMMON_GLSL } from './common.ts';

export const FS_BAKE = `#version 300 es
precision highp float;
in vec2 vUv;
layout(location = 0) out vec4 outAlbedo;
layout(location = 1) out vec4 outGroove;

uniform sampler2D uCover;
uniform vec3 uBaseTint;
uniform vec3 uSwirlAccent;
uniform vec3 uRimHighlight;
uniform vec4 uTrackBands;
uniform int uFinish;

${COMMON_GLSL}

// Strictly seam-free 2D Cartesian marble/splatter vinyl base
vec3 evalBaseVinyl(vec2 lp, float r) {
  float ringT = clamp((r - LABEL_R) / (DISC_R - LABEL_R), 0.0, 1.0);
  vec2 wp = lp * 3.0;
  float warp = fbm4(wp + vec2(fbm4(wp + vec2(1.4, 3.8)), fbm4(wp + vec2(5.1, 2.3))));

  if (uFinish == 0) {
    // Classic audiophile deep obsidian/tinted wax with barely perceptible marble depth
    vec3 deepWax = mix(vec3(0.032, 0.033, 0.038), uBaseTint * 0.28, 0.55);
    vec3 warmTone = mix(deepWax, uBaseTint * 0.52, warp * 0.45);
    return mix(deepWax, warmTone, smoothstep(0.05, 0.65, ringT));
  }
  if (uFinish == 1) {
    // Translucent smoked PVC backing for liquid-filled record (no hard painted blobs)
    vec3 cavity = mix(uBaseTint * 0.24, uBaseTint * 0.46, warp * 0.72);
    float innerRim = smoothstep(0.0, 0.07, ringT);
    float outerRim = 1.0 - smoothstep(0.92, 1.0, ringT);
    float clearGlass = innerRim * outerRim;
    return mix(uBaseTint * 0.58 + uRimHighlight * 0.08, cavity, clearGlass);
  }
  if (uFinish == 2) {
    // Deep velvet midnight base so holo diffraction & micro-flakes sparkle cleanly without rainbow mud
    vec3 velvet = mix(vec3(0.042, 0.040, 0.055), uBaseTint * 0.44, 0.62);
    float nebula = smoothstep(0.32, 0.78, warp);
    return mix(velvet, uSwirlAccent * 0.26 + uBaseTint * 0.34, nebula * 0.52);
  }
  // Finish 3: Pearl nacreous warm silk base (continuous 2D domain-warped ribbons)
  float silk = fbm4(lp * 2.6 + vec2(warp * 2.1, -warp * 1.6));
  vec3 baseP = mix(uBaseTint * 0.72, uRimHighlight * 0.82, smoothstep(0.28, 0.78, silk));
  return mix(baseP, uSwirlAccent * 0.76, smoothstep(0.42, 0.85, warp) * 0.38);
}

// Precision brushed anodized aluminum platter rim with 3-row Technics-style staggered circular micro strobe dots
vec3 evalPlatterRim(vec2 lp, float r, float a) {
  float t = clamp((r - DISC_R) / (PLATTER_OUTER - DISC_R), 0.0, 1.0);
  // Subtle concentric brushed lathe lines
  float brush = 0.94 + 0.06 * sin(r * 720.0);
  vec3 aluDark = vec3(0.075, 0.078, 0.086) * brush;
  vec3 aluLight = vec3(0.56, 0.58, 0.62) * brush;

  // Inner lip shadow where record rests on platter
  float lip = smoothstep(0.0, 0.16, t);
  vec3 col = mix(aluDark * 0.55, aluDark * 1.18, lip);

  // Recessed machined strobe band channel
  float bandMask = smoothstep(0.18, 0.24, t) * (1.0 - smoothstep(0.82, 0.88, t));
  col = mix(col, vec3(0.042, 0.044, 0.050), bandMask * 0.78);

  // Staggered 2-row crisp circular micro strobe dots (exact integer counts -> seamless 2*PI!)
  float uCenter = fract(a * (60.0 / TAU));
  float dC = length(vec2((uCenter - 0.5) * 2.0, (t - 0.58) * 7.2));
  float dotC = 1.0 - smoothstep(0.30, 0.48, dC);

  float uUpper = fract(a * (84.0 / TAU) + 0.5);
  float dU = length(vec2((uUpper - 0.5) * 2.2, (t - 0.30) * 10.2));
  float dotU = 1.0 - smoothstep(0.28, 0.46, dU);

  float dots = max(dotC, dotU * 0.85) * bandMask;
  col = mix(col, vec3(0.80, 0.83, 0.87), dots * 0.92);

  // Machined chamfered outer edge bezel
  float chamfer = smoothstep(0.86, 0.95, t) * (1.0 - smoothstep(0.97, 1.01, t));
  col = mix(col, aluLight * 1.08, chamfer * 0.85);
  return col;
}

void main() {
  vec2 baseP = vUv * 2.0 - 1.0;
  float px = 2.0 / 512.0;

  // 4x rotated-grid SSAA offsets for razor-sharp concentric rings, dots & edges
  vec2 offs[4] = vec2[4](
    vec2(-0.375, -0.125),
    vec2( 0.125, -0.375),
    vec2( 0.375,  0.125),
    vec2(-0.125,  0.375)
  );

  vec3 sumCol = vec3(0.0);
  float sumAlpha = 0.0;
  vec4 sumGroove = vec4(0.0);

  for (int i = 0; i < 4; i++) {
    vec2 lp = baseP + offs[i] * px;
    float r = length(lp);
    float a = atan(lp.y, lp.x);

    float platAlpha = 1.0 - smoothstep(PLATTER_OUTER - 0.003, PLATTER_OUTER + 0.003, r);
    float holeMask = smoothstep(SPINDLE_R - 0.003, SPINDLE_R + 0.002, r);
    float cov = platAlpha;

    vec3 col = vec3(0.0);
    vec2 gi = vec2(0.0, 0.5);
    float ao = 1.0;
    float extra = 0.5;

    if (r >= DISC_R) {
      col = evalPlatterRim(lp, r, a);
    } else {
      col = evalBaseVinyl(lp, r);
      gi = computeBakedTrackInfo(r, uTrackBands);

      float rn = clamp((GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER), 0.0, 1.0);
      float band = trackBandMask(rn, uTrackBands);
      float inGroove = smoothstep(LABEL_R, LABEL_R + 0.022, r) * (1.0 - smoothstep(DISC_R - 0.018, DISC_R, r));

      // Subtle track-band darkness variation (reads immediately like real LP pressings)
      col *= mix(1.0, 0.80 + 0.20 * band, inGroove);

      // Bake subtle radial micro-scratches into albedo/extra (eliminates per-frame atan in disc.frag!)
      float microScr = smoothstep(0.994, 0.999, hash11(floor(a * 420.0 + r * 3.0))) * inGroove;
      col += vec3(0.025) * microScr;
      extra = uFinish == 3 ? fbm4(lp * 3.4 + vec2(0.6, 1.1)) : microScr;

      // Lead-out outer vinyl chamfer darkening
      float outerLip = smoothstep(DISC_R - 0.028, DISC_R - 0.002, r);
      ao *= (1.0 - 0.24 * outerLip);

      // Subtle run-out seam shadow around center label
      float labelLip = exp(-pow((r - (LABEL_R + 0.016)) / 0.010, 2.0));
      ao *= (1.0 - 0.26 * labelLip);

      // Matte paper center label with recessed pressing ring
      if (r < LABEL_R + 0.004) {
        float lblMask = 1.0 - smoothstep(LABEL_R - 0.0025, LABEL_R + 0.0025, r);
        vec2 uvL = lp / (LABEL_R * 2.0) + 0.5;
        vec3 cover = texture(uCover, uvL).rgb;
        // Organic cotton paper fiber micro-grain
        float fiber = 0.945 + 0.055 * vnoise(lp * 210.0) * 0.7 + 0.022 * vnoise(lp * 460.0);
        vec3 lblCol = cover * fiber;
        // Authentic LP recessed pressing ring groove aligned to 10:30 top-left light
        float pressDist = (r - PRESS_RING_R) / 0.0075;
        float pressShadow = exp(-pressDist * pressDist);
        float pressSlope = -pressDist * pressShadow;
        lblCol *= (1.0 - 0.16 * pressShadow + 0.05 * pressSlope * sign(-lp.x + lp.y * 0.8 + 0.001));
        // Subtle outer label bevel rim
        float lblRim = smoothstep(LABEL_R - 0.014, LABEL_R - 0.002, r);
        lblCol *= (1.0 - 0.18 * lblRim);
        // Darken hole edge cleanly under steel spindle
        lblCol *= mix(0.65, 1.0, holeMask);
        col = mix(col, lblCol, lblMask);
      }

      // Slight smooth seam between vinyl edge and aluminum platter lip
      float discEdge = smoothstep(DISC_R - 0.004, DISC_R + 0.002, r);
      vec3 platCol = evalPlatterRim(lp, r, a);
      col = mix(col, platCol, discEdge);
    }

    sumCol += col * ao * cov;
    sumAlpha += cov;
    sumGroove += vec4(gi, ao, extra);
  }

  float finalA = sumAlpha * 0.25;
  // Premultiplied RGB so bilinear mipmapping never produces dark fringe halos
  vec3 finalCol = (sumCol * 0.25);
  vec4 finalG = sumGroove * 0.25;
  outAlbedo = vec4(finalCol, finalA);
  outGroove = finalG;
}
`;
