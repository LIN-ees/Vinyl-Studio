/**
 * High-speed 160x160 Curl-advection liquid vinyl Ping-Pong FBO shader.
 * Early-outs outside the sealed annular cavity (~55% pixels skipped!).
 * Keeps lush, balanced swirled liquid-filled ribbons (never collapses into a flat corner pancake!).
 */

import { COMMON_GLSL } from './common.ts';

export const FS_FLUID = `#version 300 es
precision highp float;
in vec2 vUv;
out vec4 fragColor;

uniform sampler2D uPrev;
uniform vec2 uTilt;
uniform float uTime;
uniform float uOmega;
uniform float uEnergy;
uniform int uInit;

${COMMON_GLSL}

// Smooth multi-lobe marbled equilibrium field so liquid stays gracefully distributed under sustained tilt
float marbleField(vec2 p, float t, vec2 tilt) {
  vec2 q = p - tilt * 0.14;
  float r = length(q);
  float a = atan(q.y, q.x);
  // Strictly integer angular frequencies (cos(k*a), sin(k*a)) -> ZERO polar seam!
  float w1 = sin(a * 2.0 + r * 6.5 - t * 0.55);
  float w2 = cos(a * 3.0 - r * 5.2 + t * 0.42 + w1 * 0.9);
  float w3 = sin(q.x * 4.4 - q.y * 3.6 + t * 0.35 + w2 * 0.85);
  return 0.5 + 0.5 * (w1 * 0.38 + w2 * 0.34 + w3 * 0.28);
}

void main() {
  vec2 p = vUv * 2.0 - 1.0;
  float r = length(p);
  float cavity = smoothstep(LABEL_R + 0.018, LABEL_R + 0.056, r) *
                 (1.0 - smoothstep(DISC_R - 0.054, DISC_R - 0.018, r));

  // Fast early exit outside liquid cavity (~55% of texels are pure zero!)
  if (cavity <= 0.001) {
    fragColor = vec4(0.0);
    return;
  }

  if (uInit == 1) {
    float initH = smoothstep(0.28, 0.78, marbleField(p, 0.0, vec2(0.0)));
    fragColor = vec4(initH * cavity, 0.5, 0.5, 1.0);
    return;
  }

  vec2 rad = p / r;
  vec2 tang = vec2(rad.y, -rad.x); // clockwise spin tangent

  // Bounded curl swirl + spring-damped inertial slosh (never drifts permanently into one wall!)
  float t = uTime * 0.28;
  vec2 swirlVec = vec2(
    sin(p.y * 5.0 + t) * cos(p.x * 3.8 - t * 0.5),
    -cos(p.x * 4.8 - t * 0.7) * sin(p.y * 4.1 + t * 0.45)
  ) * 0.0038 * (0.35 + uEnergy * 0.85);

  vec2 adv = swirlVec + uTilt * (0.0022 * uEnergy) + tang * (0.0012 + 0.0018 * uEnergy) + rad * (sin(t + r * 6.0) * 0.0006);
  vec2 srcUv = clamp(vUv - adv, vec2(0.006), vec2(0.994));

  // 2-tap diagonal capillary smooth + core sample
  float c0 = texture(uPrev, srcUv).r;
  float b1 = texture(uPrev, srcUv + vec2(0.009, 0.007)).r;
  float b2 = texture(uPrev, srcUv - vec2(0.009, 0.007)).r;
  float h = c0 * 0.88 + (b1 + b2) * 0.06;

  // Soft restoring marble ribbon field keeps swirled fluid luminous & evenly balanced indefinitely
  float target = smoothstep(0.26, 0.80, marbleField(p, uTime * 0.45, uTilt));
  h = mix(h, target, 0.055) * cavity;

  fragColor = vec4(h, 0.5, 0.5, 1.0);
}
`;
