/**
 * Ultra-lightweight ambient studio drop shadow cast to BOTTOM-RIGHT (+x, -y)
 * matching unified top-left 10:30 studio lighting.
 */

import { COMMON_GLSL } from './common.ts';

export const FS_SHADOW = `#version 300 es
precision highp float;
in vec2 vPos;
out vec4 fragColor;

uniform vec2 uTilt;

${COMMON_GLSL}

void main() {
  vec2 offset = vec2(0.024, -0.038) - uTilt * 0.018;
  float d = length(vPos - offset);
  float soft = 1.0 - smoothstep(PLATTER_OUTER - 0.04, PLATTER_OUTER + 0.155, d);
  float contact = 1.0 - smoothstep(PLATTER_OUTER - 0.015, PLATTER_OUTER + 0.032, length(vPos - vec2(0.005, -0.008)));
  float a = clamp(soft * 0.42 + contact * 0.28, 0.0, 0.62);
  fragColor = vec4(0.0, 0.0, 0.0, a);
}
`;
