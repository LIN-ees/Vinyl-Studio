/**
 * Cut 1.5 Studio-grade 1-pass clipped disc shader (runs ONLY inside tight 96-gon platter mesh).
 * - Strict CLOCKWISE rotation (12 o'clock moves toward 3 o'clock as uTheta increases)
 * - Unified top-left 10:30 studio lighting + subtle +/-0.5 deg vinyl warp breathing
 * - Direct 512x512 uCover center-label sampling (~13.6x texel density, +0 MB VRAM!)
 * - World-space rotating holo glitter micro-flakes modulated by stationary prism bowtie
 * - High-speed (33 1/3 REAL only) tangential strobe anti-flicker smoothing
 */

import { COMMON_GLSL } from './common.ts';

export function buildDiscFragmentShader(finishId: number): string {
  const isLiquid = finishId === 1;
  const isHolo = finishId === 2;
  const isPearl = finishId === 3;

  return `#version 300 es
precision highp float;
in vec2 vPos;
out vec4 fragColor;

uniform sampler2D uBakedAlbedo;
uniform sampler2D uBakedGroove;
uniform sampler2D uPrevAlbedo;
uniform sampler2D uPrevGroove;
uniform sampler2D uFluid;
uniform sampler2D uCover;

uniform float uTheta;
uniform float uVisualOmega;
uniform vec2 uTilt;
uniform float uTime;
uniform float uCrossfade;
uniform vec3 uSwirlAccent;
uniform vec3 uRimHighlight;

${COMMON_GLSL}

float fastPow16(float x) { x = x * x; x = x * x; x = x * x; return x * x; }
float fastPow32(float x) { float p = fastPow16(x); return p * p; }

void main() {
  vec2 p = vPos;
  float r = length(p);
  float invR = 1.0 / max(r, 1e-4);
  vec2 dir2 = p * invR;
  vec2 T2 = vec2(-dir2.y, dir2.x);

  // Strict CLOCKWISE screen rotation: uTheta = +PI/2 maps 12 o'clock (0,+r) -> 3 o'clock (+r,0)
  float c = cos(uTheta);
  float s = sin(uTheta);
  vec2 localP = vec2(c * p.x - s * p.y, s * p.x + c * p.y);
  vec2 uvRot = localP * 0.5 + 0.5;

  ${
    isLiquid
      ? `
  float cavity = smoothstep(LABEL_R + 0.022, LABEL_R + 0.052, r) *
                 (1.0 - smoothstep(DISC_R - 0.048, DISC_R - 0.020, r));
  float f0 = 0.0;
  vec2 liqGrad = vec2(0.0);
  if (cavity > 0.002) {
    vec2 fUv = p * 0.5 + 0.5;
    const float fe = 0.018;
    f0 = texture(uFluid, fUv).r;
    float fx = texture(uFluid, fUv + vec2(fe, 0.0)).r;
    float fy = texture(uFluid, fUv + vec2(0.0, fe)).r;
    liqGrad = vec2(fx - f0, fy - f0);
  }
  vec2 sampleUv = clamp(uvRot + liqGrad * 0.026 * cavity, vec2(0.002), vec2(0.998));
  vec4 baked = texture(uBakedAlbedo, sampleUv);
  vec4 gInfo = texture(uBakedGroove, sampleUv);
  `
      : `
  vec4 baked = texture(uBakedAlbedo, uvRot);
  vec4 gInfo = texture(uBakedGroove, uvRot);
  `
  }

  float isPlatter = smoothstep(DISC_R - 0.003, DISC_R + 0.004, r);
  // Subtle tangential anti-flicker only on outer strobe ring at 33 1/3 RPM (0 cost in 6/12 RPM)
  if (isPlatter > 0.05 && abs(uVisualOmega) > 2.0) {
    vec2 blurStep = vec2(c * T2.x - s * T2.y, s * T2.x + c * T2.y) * 0.0045;
    vec4 b1 = texture(uBakedAlbedo, uvRot + blurStep);
    vec4 b2 = texture(uBakedAlbedo, uvRot - blurStep);
    baked = baked * 0.50 + (b1 + b2) * 0.25;
  }

  if (uCrossfade > 0.002) {
    baked = mix(texture(uPrevAlbedo, uvRot), baked, 1.0 - uCrossfade);
    gInfo = mix(texture(uPrevGroove, uvRot), gInfo, 1.0 - uCrossfade);
  }

  float alpha = baked.a;
  vec3 baseCol = baked.rgb / max(alpha, 1e-4);
  float trackBand = gInfo.r;
  float macroMod = gInfo.g * 2.0 - 1.0;
  float dr = fwidth(r);
  float attFine = 1.0 - smoothstep(0.18, 0.36, 160.0 * dr);
  float attMid = 1.0 - smoothstep(0.20, 0.38, 76.0 * dr);
  float fine = sin(r * 160.0 * TAU) * attFine;
  float mid = sin(r * 76.0 * TAU + 0.7) * attMid;
  float grooveMod = (fine * 0.36 + mid * 0.28 + macroMod * 0.36) * trackBand;

  // Unified top-left 10:30 studio lighting + subtle +/-0.5 deg vinyl warp breathing
  float warp = sin(uTheta) * 0.008;
  vec3 radDir = vec3(dir2, 0.0);
  // Keep concentric groove tangent planar (T.z = 0) so anisotropic bowtie never zigzags!
  vec3 T = vec3(T2, 0.0);
  vec3 N = normalize(vec3(0.0, 0.0, 1.0) + radDir * grooveMod * 0.065);
  vec3 V = normalize(vec3(-uTilt.x * 0.24, -uTilt.y * 0.24, 1.0));
  vec3 L1 = normalize(vec3(-0.56 + uTilt.x * 0.62 + warp, 0.60 + uTilt.y * 0.62 - warp, 0.78));
  vec3 L2 = normalize(vec3(0.62 + uTilt.x * 0.42, -0.52 + uTilt.y * 0.42, 0.72));
  vec3 H1 = normalize(L1 + V);
  vec3 H2 = normalize(L2 + V);

  float diff = clamp(dot(N, L1) * 0.68 + dot(N, L2) * 0.32, 0.44, 1.12);
  float inGrooveZone = smoothstep(LABEL_R, LABEL_R + 0.022, r) * (1.0 - smoothstep(DISC_R - 0.018, DISC_R, r));

  // Stationary world-space twin-lobe anisotropic bowtie specular
  float w1 = clamp(1.0 - abs(dot(T, H1)), 0.0, 1.0);
  float w2 = clamp(1.0 - abs(dot(T, H2)), 0.0, 1.0);
  float satin = (w1 * w1 * w1 * w1 * w1 * w1 * w1 * w1) * 0.24 +
                (w2 * w2 * w2 * w2 * w2 * w2 * w2 * w2) * 0.14;
  float core1 = fastPow32(w1);
  float core2 = fastPow16(w2) * 0.48;
  float grooveSheen = 0.90 + 0.10 * grooveMod;
  float bowCore = (core1 + core2) * grooveSheen * (0.74 + 0.26 * trackBand);

  vec3 keyWarm = vec3(1.0, 0.985, 0.955);
  vec3 fillCool = vec3(0.86, 0.92, 1.0);
  vec3 col = baseCol * mix(1.0, diff, inGrooveZone * 0.82 + isPlatter * 0.45);

  ${
    isLiquid
      ? `
  if (cavity > 0.002) {
    vec3 Nliq = normalize(vec3(-liqGrad * 14.0, 1.0));
    float fillMask = smoothstep(0.16, 0.68, f0) * cavity;
    float depth = smoothstep(0.16, 0.88, f0);
    float mica = 0.88 + 0.24 * sin(f0 * 11.0 + p.x * 2.2 - p.y * 1.8);
    vec3 luminousEdge = mix(uSwirlAccent * 1.12, uRimHighlight * 1.18, 0.62);
    vec3 richCore = mix(uSwirlAccent * 1.05, uSwirlAccent * 0.62 + uRimHighlight * 0.16, depth);
    vec3 liqColor = mix(luminousEdge, richCore, depth) * mica;

    float liqDiff = clamp(dot(Nliq, L1) * 0.72 + dot(Nliq, L2) * 0.28, 0.62, 1.18);
    float liqSpec = fastPow32(max(0.0, dot(Nliq, H1))) * 0.42 +
                    fastPow16(max(0.0, dot(Nliq, H2))) * 0.12;
    float meniscusCaustic = clamp(length(liqGrad) * 3.0, 0.0, 1.0) * max(0.0, dot(Nliq, L1)) * 0.26;

    col = mix(col, liqColor * liqDiff, fillMask * (0.62 + 0.26 * depth));
    col += mix(uRimHighlight, keyWarm, 0.60) * (liqSpec + meniscusCaustic) * cavity * smoothstep(0.10, 0.40, f0);
  }
  float cc = max(0.0, dot(vec3(0.0, 0.0, 1.0), H1));
  float ccPow = cc * cc; ccPow = ccPow * ccPow; ccPow = ccPow * ccPow;
  col += keyWarm * ccPow * 0.065 * inGrooveZone;
  `
      : ''
  }

  ${
    isHolo
      ? `
  // Stationary world-space prism diffraction gated inside bowtie bands
  float diffGate = clamp(satin * 2.1 + bowCore * 1.45, 0.0, 1.0) * inGrooveZone;
  float prismPhase = dot(T, H1) * 1.9 + r * 3.8 + uTilt.x * 0.55 + uTilt.y * 0.25 + warp * 1.5;
  vec3 prism = 0.5 + 0.5 * cos(TAU * (prismPhase + vec3(0.0, 0.33, 0.67)));
  col = mix(col, col + prism * 0.48, diffGate * 0.72);

  // Dynamic micro-flakes: rotate flake normal from disc space -> WORLD space so glints ignite while sweeping lights!
  float flakeGate = 0.34 + 1.25 * diffGate;

  vec2 fg1 = localP * 54.0;
  vec2 id1 = floor(fg1);
  vec2 r1 = hash22(id1) - 0.5;
  float d1 = length((fract(fg1) - 0.5) - r1 * 0.62);
  vec2 ln1 = (hash22(id1 + 19.7) - 0.5) * 1.9;
  vec3 n1 = normalize(vec3(c * ln1.x + s * ln1.y, -s * ln1.x + c * ln1.y, 1.0));
  float s1a = clamp((dot(n1, H1) - 0.85) / 0.15, 0.0, 1.0);
  float s1b = clamp((dot(n1, H2) - 0.85) / 0.15, 0.0, 1.0);
  float sp1 = s1a * s1a * s1a + s1b * s1b * s1b;
  float m1 = smoothstep(0.17, 0.02, d1) * step(0.54, hash12(id1 + 5.3));

  vec2 fg2 = vec2(localP.x * 0.71 - localP.y * 0.71, localP.x * 0.71 + localP.y * 0.71) * 90.0;
  vec2 id2 = floor(fg2);
  vec2 r2 = hash22(id2 + 41.2) - 0.5;
  float d2 = length((fract(fg2) - 0.5) - r2 * 0.62);
  vec2 ln2 = (hash22(id2 + 73.1) - 0.5) * 2.0;
  vec3 n2 = normalize(vec3(c * ln2.x + s * ln2.y, -s * ln2.x + c * ln2.y, 1.0));
  float s2a = clamp((dot(n2, H1) - 0.88) / 0.12, 0.0, 1.0);
  float s2b = clamp((dot(n2, H2) - 0.88) / 0.12, 0.0, 1.0);
  float sp2 = s2a * s2a * s2a + s2b * s2b * s2b;
  float m2 = smoothstep(0.16, 0.02, d2) * step(0.58, hash12(id2 + 11.7));

  col += (mix(uRimHighlight, prism, 0.48) * sp1 * m1 * 1.48 + mix(keyWarm, uRimHighlight, 0.28) * sp2 * m2 * 1.88) * flakeGate * inGrooveZone;
  `
      : ''
  }

  ${
    isPearl
      ? `
  float nWave = gInfo.a;
  float iridPhase = nWave * 0.90 + dot(radDir, H1) * 0.35 + uTilt.x * 0.25;
  vec3 nacre = 0.70 + 0.20 * cos(TAU * (iridPhase + vec3(0.02, 0.35, 0.68)));
  float fresnel = 1.0 - clamp(abs(dot(N, V)), 0.0, 1.0);
  fresnel *= fresnel;
  col = mix(col, mix(col, nacre * uRimHighlight, 0.38), inGrooveZone * (0.28 + 0.44 * fresnel + satin));
  col += mix(uRimHighlight, keyWarm, 0.55) * satin * inGrooveZone * 0.30;
  `
      : ''
  }

  // Studio bowtie anisotropic highlight
  vec3 specTint = mix(keyWarm, uRimHighlight, ${isLiquid ? '0.26' : isHolo ? '0.32' : isPearl ? '0.45' : '0.16'});
  col += specTint * bowCore * inGrooveZone * ${isLiquid ? '0.68' : isPearl ? '0.38' : isHolo ? '0.58' : '0.70'};
  col += mix(fillCool, specTint, 0.6) * satin * inGrooveZone * ${isLiquid ? '0.40' : isPearl ? '0.36' : isHolo ? '0.36' : '0.52'};

  // Brushed aluminum platter bevel world-space highlight (top-left 10:30 key)
  if (isPlatter > 0.01) {
    float ld1 = max(0.0, dot(radDir, L1));
    float ld2 = max(0.0, dot(radDir, L2));
    float pLit = 0.55 + 0.45 * ld1 + 0.24 * ld2 * ld2;
    float rimBevel = smoothstep(PLATTER_OUTER - 0.012, PLATTER_OUTER - 0.002, r);
    col = col * (0.68 + 0.42 * pLit) + keyWarm * rimBevel * (0.14 + 0.30 * ld1);
  }

  // Subtle disc outer edge key specular rim
  float discRim = smoothstep(DISC_R - 0.016, DISC_R - 0.003, r) * (1.0 - smoothstep(DISC_R - 0.003, DISC_R + 0.003, r));
  col += specTint * discRim * (0.22 + 0.34 * max(0.0, dot(radDir, L1)));

  // Zero-VRAM-bloat RAZOR-SHARP 512x512 center label direct sampling (~13.6x texel density!)
  if (r < LABEL_R + 0.005) {
    float lblMask = 1.0 - smoothstep(LABEL_R - 0.0025, LABEL_R + 0.0025, r);
    vec2 uvL = localP / (LABEL_R * 2.0) + 0.5;
    vec3 sharpCover = texture(uCover, uvL).rgb;
    float paper = 0.96 + 0.04 * hash12(floor(localP * 260.0));
    vec3 lblCol = sharpCover * paper;
    // Recessed LP pressing ring aligned to 10:30 top-left light
    float pressDist = (r - PRESS_RING_R) / 0.0068;
    float pressShadow = exp(-pressDist * pressDist);
    float pressSlope = -pressDist * pressShadow;
    float topLeftLit = dot(radDir, normalize(vec3(-0.56, 0.60, 0.0)));
    lblCol *= (1.0 - 0.16 * pressShadow + 0.055 * pressSlope * topLeftLit);
    // Outer label rim bevel + gentle top-left paper wash
    float lblRim = smoothstep(LABEL_R - 0.013, LABEL_R - 0.001, r);
    lblCol *= (1.0 - 0.17 * lblRim);
    lblCol *= (0.955 + 0.065 * max(0.0, dot(radDir, L1)) * (r / LABEL_R));
    // Darken hole edge cleanly under steel spindle
    lblCol *= mix(0.62, 1.0, smoothstep(SPINDLE_R - 0.002, SPINDLE_R + 0.005, r));
    col = mix(col, lblCol, lblMask);
  }

  // World-space machined stainless steel spindle (stationary 10:30 studio specular!)
  if (r < SPINDLE_R + 0.004) {
    float spMask = 1.0 - smoothstep(SPINDLE_R - 0.0025, SPINDLE_R + 0.0025, r);
    vec2 spN = p / SPINDLE_R;
    float spZ = sqrt(max(0.0, 1.0 - dot(spN, spN)));
    vec3 Nsp = normalize(vec3(spN * 0.85, spZ));
    float spSpec = fastPow32(max(0.0, dot(Nsp, H1))) * 0.90 + fastPow16(max(0.0, dot(Nsp, H2))) * 0.32;
    float spDiff = 0.45 + 0.55 * max(0.0, dot(Nsp, L1));
    vec3 steel = mix(vec3(0.24, 0.25, 0.28), vec3(0.86, 0.88, 0.92), spDiff) + keyWarm * spSpec;
    steel *= mix(1.0, 0.62, smoothstep(SPINDLE_R * 0.78, SPINDLE_R, r) * 0.55);
    col = mix(col, steel, spMask);
  }

  fragColor = vec4(col * alpha, alpha);
}
`;
}
