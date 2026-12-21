/**
 * Shared GLSL 300 es constants, noise (strictly seam-free 2D Cartesian / periodic polar),
 * groove math, and SDF primitives. Portable 1:1 to WGSL.
 */

import {
  ANTI_SKATE_R,
  ANTI_SKATE_X,
  ANTI_SKATE_Y,
  ARM_FILLET_R,
  ARM_L1,
  ARM_L2,
  ARM_PHI,
  ARM_REAR,
  ARM_STYLUS_OFFSET,
  CUE_BASE_X,
  CUE_BASE_Y,
  DISC_R,
  GIMBAL_R,
  GROOVE_INNER,
  GROOVE_OUTER,
  HEADSHELL_CENTER_OFFSET,
  HEADSHELL_COLLAR_OFFSET,
  LABEL_R,
  PIVOT_X,
  PIVOT_Y,
  PLATTER_OUTER,
  PRESS_RING_R,
  SPINDLE_R,
} from '../../state.ts';
import { TONEARM_REST_X, TONEARM_REST_Y } from '../../physics/tonearm.ts';

function f(n: number): string {
  return Number.isInteger(n) ? `${n}.0` : n.toFixed(6).replace(/0+$/, '').replace(/\.$/, '.0');
}

export const VS_FULLSCREEN = `#version 300 es
precision highp float;
const vec2 POS[3] = vec2[3](
  vec2(-1.0, -1.0),
  vec2( 3.0, -1.0),
  vec2(-1.0,  3.0)
);
out vec2 vUv;
void main() {
  vec2 p = POS[gl_VertexID];
  vUv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}`;

export const VS_POS2 = `#version 300 es
precision highp float;
layout(location = 0) in vec2 aPos;
out vec2 vPos;
void main() {
  vPos = aPos;
  gl_Position = vec4(aPos, 0.0, 1.0);
}`;

export const COMMON_GLSL = `
const float PI = 3.14159265359;
const float TAU = 6.28318530718;

const float DISC_R = ${f(DISC_R)};
const float PLATTER_OUTER = ${f(PLATTER_OUTER)};
const float GROOVE_OUTER = ${f(GROOVE_OUTER)};
const float GROOVE_INNER = ${f(GROOVE_INNER)};
const float LABEL_R = ${f(LABEL_R)};
const float PRESS_RING_R = ${f(PRESS_RING_R)};
const float SPINDLE_R = ${f(SPINDLE_R)};

const vec2 ARM_PIVOT = vec2(${f(PIVOT_X)}, ${f(PIVOT_Y)});
const float GIMBAL_R = ${f(GIMBAL_R)};
const float ARM_REAR = ${f(ARM_REAR)};
const float ARM_L1 = ${f(ARM_L1)};
const float ARM_L2 = ${f(ARM_L2)};
const float ARM_PHI = ${f(ARM_PHI)};
const float ARM_FILLET_R = ${f(ARM_FILLET_R)};
const float HEADSHELL_COLLAR_OFF = ${f(HEADSHELL_COLLAR_OFFSET)};
const float HEADSHELL_CENTER_OFF = ${f(HEADSHELL_CENTER_OFFSET)};
const float ARM_STYLUS_OFF = ${f(ARM_STYLUS_OFFSET)};

const vec2 ANTI_SKATE_POS = vec2(${f(ANTI_SKATE_X)}, ${f(ANTI_SKATE_Y)});
const float ANTI_SKATE_R = ${f(ANTI_SKATE_R)};
const vec2 CUE_BASE_POS = vec2(${f(CUE_BASE_X)}, ${f(CUE_BASE_Y)});
const vec2 REST_POS = vec2(${f(TONEARM_REST_X)}, ${f(TONEARM_REST_Y)});

float hash11(float p) {
  p = fract(p * 0.1031);
  p *= p + 33.33;
  p *= p + p;
  return fract(p);
}

float hash12(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * 0.1031);
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}

vec2 hash22(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.xx + p3.yz) * p3.zy);
}

float vnoise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash12(i), hash12(i + vec2(1.0, 0.0)), u.x),
    mix(hash12(i + vec2(0.0, 1.0)), hash12(i + vec2(1.0, 1.0)), u.x),
    u.y
  );
}

float fbm4(vec2 p) {
  float v = 0.0;
  float a = 0.5;
  mat2 rot = mat2(0.80, 0.60, -0.60, 0.80);
  for (int i = 0; i < 4; i++) {
    v += a * vnoise(p);
    p = rot * p * 2.04 + vec2(1.7, 9.2);
    a *= 0.5;
  }
  return v;
}

vec2 rot2(vec2 p, float a) {
  float c = cos(a), s = sin(a);
  return vec2(c * p.x - s * p.y, s * p.x + c * p.y);
}

float sdSegment(vec2 p, vec2 a, vec2 b) {
  vec2 pa = p - a, ba = b - a;
  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

float sdRoundBox(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float trackBandMask(float rn, vec4 bands) {
  float g = 1.0;
  g *= 1.0 - 0.78 * exp(-pow((rn - bands.x) / 0.011, 2.0));
  g *= 1.0 - 0.78 * exp(-pow((rn - bands.y) / 0.010, 2.0));
  g *= 1.0 - 0.78 * exp(-pow((rn - bands.z) / 0.012, 2.0));
  g *= 1.0 - 0.78 * exp(-pow((rn - bands.w) / 0.011, 2.0));
  g *= 1.0 - 0.72 * smoothstep(0.895, 0.945, rn);
  g *= smoothstep(0.0, 0.032, rn);
  return g;
}

vec2 computeBakedTrackInfo(float r, vec4 bands) {
  float rn = clamp((GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER), 0.0, 1.0);
  float band = trackBandMask(rn, bands);
  float macroDensity = 0.5 + 0.5 * (sin(r * 36.0 * TAU) * 0.65 + sin(r * 19.0 * TAU + 1.2) * 0.35);
  return vec2(band, macroDensity);
}
`;
