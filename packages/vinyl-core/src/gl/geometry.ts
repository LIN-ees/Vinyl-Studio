/**
 * Clipped WebGL2 geometry builders that eliminate wasted transparent fragment shading:
 * - Disc: tight 96-gon circular mesh (cuts ~43% corner overdraw vs fullscreen triangle)
 * - Shadow: tight 64-gon annulus mesh shifted bottom-right matching 10:30 studio light
 * - Tonearm: dynamic compact OBB quad enclosing J-arm, bottom-right 3-tier shadows,
 *   anti-skate dial, cueing lever, and rest clip.
 */

import {
  ANTI_SKATE_R,
  ANTI_SKATE_X,
  ANTI_SKATE_Y,
  ARM_L1,
  ARM_PHI,
  ARM_REAR,
  ARM_STYLUS_OFFSET,
  CUE_BASE_X,
  CUE_BASE_Y,
  DISC_MESH_R,
  GIMBAL_R,
  PIVOT_X,
  PIVOT_Y,
  PLATTER_OUTER,
} from '../state.ts';
import { TONEARM_REST_X, TONEARM_REST_Y } from '../physics/tonearm.ts';

export interface IndexedMesh {
  vao: WebGLVertexArrayObject;
  vbo: WebGLBuffer;
  ibo: WebGLBuffer;
  indexCount: number;
}

export interface DynamicQuad {
  vao: WebGLVertexArrayObject;
  vbo: WebGLBuffer;
  verts: Float32Array;
}

export function createDiscMesh(gl: WebGL2RenderingContext, segments = 96): IndexedMesh {
  const verts = new Float32Array((segments + 1) * 2);
  verts[0] = 0;
  verts[1] = 0;
  const outerR = DISC_MESH_R / Math.cos(Math.PI / segments);
  for (let i = 0; i < segments; i++) {
    const a = (i / segments) * Math.PI * 2;
    verts[(i + 1) * 2] = Math.cos(a) * outerR;
    verts[(i + 1) * 2 + 1] = Math.sin(a) * outerR;
  }

  const indices = new Uint16Array(segments * 3);
  for (let i = 0; i < segments; i++) {
    indices[i * 3] = 0;
    indices[i * 3 + 1] = i + 1;
    indices[i * 3 + 2] = ((i + 1) % segments) + 1;
  }

  const vao = gl.createVertexArray()!;
  const vbo = gl.createBuffer()!;
  const ibo = gl.createBuffer()!;
  gl.bindVertexArray(vao);
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
  gl.bufferData(gl.ARRAY_BUFFER, verts, gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices, gl.STATIC_DRAW);
  gl.bindVertexArray(null);

  return { vao, vbo, ibo, indexCount: indices.length };
}

export function createShadowAnnulusMesh(gl: WebGL2RenderingContext, segments = 64): IndexedMesh {
  const innerR = PLATTER_OUTER - 0.14;
  const outerR = PLATTER_OUTER + 0.19;
  const cx = 0.020; // bottom-right cast from 10:30 top-left light
  const cy = -0.034;

  const verts = new Float32Array(segments * 2 * 2);
  const indices = new Uint16Array(segments * 6);

  for (let i = 0; i < segments; i++) {
    const a = (i / segments) * Math.PI * 2;
    const ca = Math.cos(a);
    const sa = Math.sin(a);
    const vIdx = i * 4;
    verts[vIdx] = cx + ca * innerR;
    verts[vIdx + 1] = cy + sa * innerR;
    verts[vIdx + 2] = cx + ca * outerR;
    verts[vIdx + 3] = cy + sa * outerR;

    const next = ((i + 1) % segments) * 2;
    const cur = i * 2;
    const iIdx = i * 6;
    indices[iIdx] = cur;
    indices[iIdx + 1] = cur + 1;
    indices[iIdx + 2] = next + 1;
    indices[iIdx + 3] = cur;
    indices[iIdx + 4] = next + 1;
    indices[iIdx + 5] = next;
  }

  const vao = gl.createVertexArray()!;
  const vbo = gl.createBuffer()!;
  const ibo = gl.createBuffer()!;
  gl.bindVertexArray(vao);
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
  gl.bufferData(gl.ARRAY_BUFFER, verts, gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices, gl.STATIC_DRAW);
  gl.bindVertexArray(null);

  return { vao, vbo, ibo, indexCount: indices.length };
}

export function createTonearmQuad(gl: WebGL2RenderingContext): DynamicQuad {
  const verts = new Float32Array(8);
  const vao = gl.createVertexArray()!;
  const vbo = gl.createBuffer()!;
  gl.bindVertexArray(vao);
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
  gl.bufferData(gl.ARRAY_BUFFER, verts.byteLength, gl.DYNAMIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  gl.bindVertexArray(null);
  return { vao, vbo, verts };
}

export function updateTonearmOBB(
  out: Float32Array,
  armAngle: number,
  liftHeight: number,
  tiltX: number,
  tiltY: number,
): void {
  const dx = -Math.sin(armAngle);
  const dy = -Math.cos(armAngle);
  const px = -dy;
  const py = dx;

  const fa = armAngle + ARM_PHI;
  const fx = -Math.sin(fa);
  const fy = -Math.cos(fa);

  // Unified bottom-right (+x, -y) shadow vector from 10:30 top-left studio lamp
  const sx = 0.036 * (1 + liftHeight * 0.45) - tiltX * 0.012;
  const sy = -0.048 * (1 + liftHeight * 0.45) - tiltY * 0.012;
  const blurPad = 0.056;

  let minU = -ARM_REAR - 0.085;
  let maxU = ARM_L1 + 0.06;
  let minV = -GIMBAL_R - 0.04;
  let maxV = GIMBAL_R + 0.04;

  const testWorldPt = (wx: number, wy: number, pad: number): void => {
    const rx = wx - PIVOT_X;
    const ry = wy - PIVOT_Y;
    const u = rx * dx + ry * dy;
    const v = rx * px + ry * py;
    if (u - pad < minU) minU = u - pad;
    if (u + pad > maxU) maxU = u + pad;
    if (v - pad < minV) minV = v - pad;
    if (v + pad > maxV) maxV = v + pad;
  };

  const zScale = 1 + liftHeight * 0.016;
  const kneeX = PIVOT_X + dx * ARM_L1 * zScale;
  const kneeY = PIVOT_Y + dy * ARM_L1 * zScale;
  const tipX = kneeX + fx * (ARM_STYLUS_OFFSET + 0.05) * zScale;
  const tipY = kneeY + fy * (ARM_STYLUS_OFFSET + 0.05) * zScale;
  const liftX = tipX - fy * 0.095;
  const liftY = tipY + fx * 0.095;

  testWorldPt(tipX, tipY, 0.058);
  testWorldPt(liftX, liftY, 0.048);
  testWorldPt(tipX + sx, tipY + sy, blurPad);
  testWorldPt(kneeX + sx, kneeY + sy, blurPad);
  testWorldPt(PIVOT_X + sx, PIVOT_Y + sy, GIMBAL_R + blurPad);
  testWorldPt(PIVOT_X - dx * ARM_REAR * zScale + sx, PIVOT_Y - dy * ARM_REAR * zScale + sy, 0.055 + blurPad);

  // Include watch-scale plinth mechanical hardware anchors (anti-skate, cueing lever, rest clip)
  testWorldPt(ANTI_SKATE_X, ANTI_SKATE_Y, ANTI_SKATE_R + 0.045);
  testWorldPt(CUE_BASE_X, CUE_BASE_Y, 0.055);
  testWorldPt(CUE_BASE_X + 0.04, CUE_BASE_Y, 0.055);
  testWorldPt(TONEARM_REST_X, TONEARM_REST_Y, 0.065);

  out[0] = PIVOT_X + dx * minU + px * minV;
  out[1] = PIVOT_Y + dy * minU + py * minV;
  out[2] = PIVOT_X + dx * maxU + px * minV;
  out[3] = PIVOT_Y + dy * maxU + py * minV;
  out[4] = PIVOT_X + dx * minU + px * maxV;
  out[5] = PIVOT_Y + dy * minU + py * maxV;
  out[6] = PIVOT_X + dx * maxU + px * maxV;
  out[7] = PIVOT_Y + dy * maxU + py * maxV;
}
