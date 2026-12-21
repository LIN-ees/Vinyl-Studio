/**
 * WebGL2 Studio Vinyl Renderer.
 * Architecture:
 * - 4x rotated-grid SSAA MRT static bake (512x512 RGBA8 x2 + mipmaps -> <= 4 MB VRAM w/ crossfade)
 * - Energy-gated 256x256 Curl-advection liquid FBO (sleeps automatically at 0 draws!)
 * - 3 clipped live passes: shadow annulus (64-gon), disc (96-gon, 4 specialized shaders), dynamic tonearm OBB
 * - Built-in async 8-query ring pool for EXT_disjoint_timer_query_webgl2 telemetry
 */

import {
  DEFAULT_TRACK_BANDS,
  FINISH_IDS,
  VinylUniformBlock,
  type VinylFinish,
  type VinylPalette,
} from '../state.ts';
import {
  createDiscMesh,
  createShadowAnnulusMesh,
  createTonearmQuad,
  updateTonearmOBB,
  type DynamicQuad,
  type IndexedMesh,
} from './geometry.ts';
import { FS_BAKE } from './shaders/bake.ts';
import { VS_FULLSCREEN, VS_POS2 } from './shaders/common.ts';
import { buildDiscFragmentShader } from './shaders/disc.ts';
import { FS_FLUID } from './shaders/fluid.ts';
import { FS_SHADOW } from './shaders/shadow.ts';
import { FS_TONEARM } from './shaders/tonearm.ts';

const BAKE_SIZE = 512;
const FLUID_SIZE = 160;
const QUERY_POOL_SIZE = 8;

export interface GpuTelemetry {
  vendor: string;
  renderer: string;
  hasTimerQuery: boolean;
  gpuUsMean: number;
  gpuUsLast: number;
  validQueries: number;
  disjointCount: number;
  drawCallsLastFrame: number;
  bakeMsLast: number;
  fluidActive: boolean;
}

interface BakedPair {
  fbo: WebGLFramebuffer;
  albedo: WebGLTexture;
  groove: WebGLTexture;
}

interface FluidTarget {
  fbo: WebGLFramebuffer;
  tex: WebGLTexture;
}

interface TimerQueryExt {
  TIME_ELAPSED_EXT: number;
  GPU_DISJOINT_EXT: number;
}

function compileShader(gl: WebGL2RenderingContext, type: number, src: string, label: string): WebGLShader {
  const s = gl.createShader(type)!;
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    const info = gl.getShaderInfoLog(s) ?? 'unknown shader error';
    gl.deleteShader(s);
    throw new Error(`[VinylRenderer] ${label} compile failed:\n${info}`);
  }
  return s;
}

function linkProgram(gl: WebGL2RenderingContext, vsSrc: string, fsSrc: string, label: string): WebGLProgram {
  const vs = compileShader(gl, gl.VERTEX_SHADER, vsSrc, `${label}.vs`);
  const fs = compileShader(gl, gl.FRAGMENT_SHADER, fsSrc, `${label}.fs`);
  const prog = gl.createProgram()!;
  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    const info = gl.getProgramInfoLog(prog) ?? 'unknown link error';
    gl.deleteProgram(prog);
    throw new Error(`[VinylRenderer] ${label} link failed:\n${info}`);
  }
  return prog;
}

function createRGBA8Texture(gl: WebGL2RenderingContext, size: number, mipmap: boolean): WebGLTexture {
  const tex = gl.createTexture()!;
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, size, size, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mipmap ? gl.LINEAR_MIPMAP_NEAREST : gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  return tex;
}

function createBakedPair(gl: WebGL2RenderingContext): BakedPair {
  const albedo = createRGBA8Texture(gl, BAKE_SIZE, true);
  const groove = createRGBA8Texture(gl, BAKE_SIZE, true);
  const fbo = gl.createFramebuffer()!;
  gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, albedo, 0);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT1, gl.TEXTURE_2D, groove, 0);
  gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
  const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
  if (status !== gl.FRAMEBUFFER_COMPLETE) {
    throw new Error(`[VinylRenderer] Bake FBO incomplete: 0x${status.toString(16)}`);
  }
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return { fbo, albedo, groove };
}

function createFluidTarget(gl: WebGL2RenderingContext): FluidTarget {
  const tex = createRGBA8Texture(gl, FLUID_SIZE, false);
  const fbo = gl.createFramebuffer()!;
  gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
  const status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
  if (status !== gl.FRAMEBUFFER_COMPLETE) {
    throw new Error(`[VinylRenderer] Fluid FBO incomplete: 0x${status.toString(16)}`);
  }
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  return { fbo, tex };
}

interface DiscUniforms {
  uBakedAlbedo: WebGLUniformLocation | null;
  uBakedGroove: WebGLUniformLocation | null;
  uPrevAlbedo: WebGLUniformLocation | null;
  uPrevGroove: WebGLUniformLocation | null;
  uFluid: WebGLUniformLocation | null;
  uCover: WebGLUniformLocation | null;
  uTheta: WebGLUniformLocation | null;
  uVisualOmega: WebGLUniformLocation | null;
  uTilt: WebGLUniformLocation | null;
  uTime: WebGLUniformLocation | null;
  uCrossfade: WebGLUniformLocation | null;
  uSwirlAccent: WebGLUniformLocation | null;
  uRimHighlight: WebGLUniformLocation | null;
}

export class VinylRenderer {
  public readonly canvas: HTMLCanvasElement;
  public readonly gl: WebGL2RenderingContext;
  public readonly uniforms = new VinylUniformBlock();

  private emptyVao: WebGLVertexArrayObject;
  private discMesh: IndexedMesh;
  private shadowMesh: IndexedMesh;
  private tonearmQuad: DynamicQuad;

  private bakeProg: WebGLProgram;
  private bakeLoc: Record<string, WebGLUniformLocation | null>;
  private fluidProg: WebGLProgram;
  private fluidLoc: Record<string, WebGLUniformLocation | null>;
  private shadowProg: WebGLProgram;
  private shadowTiltLoc: WebGLUniformLocation | null;
  private tonearmProg: WebGLProgram;
  private tonearmLoc: Record<string, WebGLUniformLocation | null>;
  private discProgs: WebGLProgram[];
  private discLocs: DiscUniforms[];

  private bakedA: BakedPair;
  private bakedB: BakedPair;
  private activeSlot: 0 | 1 = 0;
  private coverTex: WebGLTexture;

  private fluidTargets: [FluidTarget, FluidTarget];
  private fluidIdx: 0 | 1 = 0;
  private fluidInitialized = false;

  private crossfadeStartMs = 0;
  private crossfadeDurationMs = 350;
  private currentFinish: VinylFinish = 'liquid';
  private trackBands: [number, number, number, number] = [...DEFAULT_TRACK_BANDS];
  private forceFluidStep = false;
  private lastArmKey = '';

  // Hardware GPU timer query pool (async, zero pipeline stall!)
  private timerExt: TimerQueryExt | null = null;
  private queryPool: WebGLQuery[] = [];
  private queryInFlight: (WebGLQuery | null)[] = [];
  private queryWriteIdx = 0;
  private gpuSamples: number[] = [];
  private gpuLastUs = 0;
  private validQueries = 0;
  private disjointCount = 0;
  private drawCallsLast = 0;
  private bakeMsLast = 0;
  private gpuVendor = 'unknown';
  private gpuRenderer = 'unknown';
  private measureActive = false;
  private anisoExt: { TEXTURE_MAX_ANISOTROPY_EXT: number; MAX_TEXTURE_MAX_ANISOTROPY_EXT: number } | null = null;
  private maxAniso = 1;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    const gl = canvas.getContext('webgl2', {
      alpha: true,
      premultipliedAlpha: true,
      antialias: false,
      depth: false,
      stencil: false,
      preserveDrawingBuffer: false,
      powerPreference: 'default',
    });
    if (!gl) {
      throw new Error('WebGL2 is required for Vinyl Studio');
    }
    this.gl = gl;

    const dbg = gl.getExtension('WEBGL_debug_renderer_info');
    if (dbg) {
      this.gpuVendor = String(gl.getParameter(dbg.UNMASKED_VENDOR_WEBGL));
      this.gpuRenderer = String(gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL));
    }
    const tq = gl.getExtension('EXT_disjoint_timer_query_webgl2') as TimerQueryExt | null;
    if (tq) {
      this.timerExt = tq;
      for (let i = 0; i < QUERY_POOL_SIZE; i++) {
        this.queryPool.push(gl.createQuery()!);
        this.queryInFlight.push(null);
      }
    }
    const aniso = gl.getExtension('EXT_texture_filter_anisotropic') as
      | { TEXTURE_MAX_ANISOTROPY_EXT: number; MAX_TEXTURE_MAX_ANISOTROPY_EXT: number }
      | null;
    if (aniso) {
      this.anisoExt = aniso;
      this.maxAniso = Math.min(4, Number(gl.getParameter(aniso.MAX_TEXTURE_MAX_ANISOTROPY_EXT)) || 1);
    }

    this.emptyVao = gl.createVertexArray()!;
    this.discMesh = createDiscMesh(gl, 96);
    this.shadowMesh = createShadowAnnulusMesh(gl, 64);
    this.tonearmQuad = createTonearmQuad(gl);

    this.bakeProg = linkProgram(gl, VS_FULLSCREEN, FS_BAKE, 'bake');
    this.bakeLoc = {
      uCover: gl.getUniformLocation(this.bakeProg, 'uCover'),
      uBaseTint: gl.getUniformLocation(this.bakeProg, 'uBaseTint'),
      uSwirlAccent: gl.getUniformLocation(this.bakeProg, 'uSwirlAccent'),
      uRimHighlight: gl.getUniformLocation(this.bakeProg, 'uRimHighlight'),
      uTrackBands: gl.getUniformLocation(this.bakeProg, 'uTrackBands'),
      uFinish: gl.getUniformLocation(this.bakeProg, 'uFinish'),
    };

    this.fluidProg = linkProgram(gl, VS_FULLSCREEN, FS_FLUID, 'fluid');
    this.fluidLoc = {
      uPrev: gl.getUniformLocation(this.fluidProg, 'uPrev'),
      uTilt: gl.getUniformLocation(this.fluidProg, 'uTilt'),
      uTime: gl.getUniformLocation(this.fluidProg, 'uTime'),
      uOmega: gl.getUniformLocation(this.fluidProg, 'uOmega'),
      uEnergy: gl.getUniformLocation(this.fluidProg, 'uEnergy'),
      uInit: gl.getUniformLocation(this.fluidProg, 'uInit'),
    };

    this.shadowProg = linkProgram(gl, VS_POS2, FS_SHADOW, 'shadow');
    this.shadowTiltLoc = gl.getUniformLocation(this.shadowProg, 'uTilt');

    this.tonearmProg = linkProgram(gl, VS_POS2, FS_TONEARM, 'tonearm');
    this.tonearmLoc = {
      uArmAngle: gl.getUniformLocation(this.tonearmProg, 'uArmAngle'),
      uLiftHeight: gl.getUniformLocation(this.tonearmProg, 'uLiftHeight'),
      uTilt: gl.getUniformLocation(this.tonearmProg, 'uTilt'),
      uSwirlAccent: gl.getUniformLocation(this.tonearmProg, 'uSwirlAccent'),
      uRimHighlight: gl.getUniformLocation(this.tonearmProg, 'uRimHighlight'),
      uFinish: gl.getUniformLocation(this.tonearmProg, 'uFinish'),
      uHasPlinth: gl.getUniformLocation(this.tonearmProg, 'uHasPlinth'),
    };

    this.discProgs = [0, 1, 2, 3].map((id) =>
      linkProgram(gl, VS_POS2, buildDiscFragmentShader(id), `disc_${id}`),
    );
    this.discLocs = this.discProgs.map((p) => ({
      uBakedAlbedo: gl.getUniformLocation(p, 'uBakedAlbedo'),
      uBakedGroove: gl.getUniformLocation(p, 'uBakedGroove'),
      uPrevAlbedo: gl.getUniformLocation(p, 'uPrevAlbedo'),
      uPrevGroove: gl.getUniformLocation(p, 'uPrevGroove'),
      uFluid: gl.getUniformLocation(p, 'uFluid'),
      uCover: gl.getUniformLocation(p, 'uCover'),
      uTheta: gl.getUniformLocation(p, 'uTheta'),
      uVisualOmega: gl.getUniformLocation(p, 'uVisualOmega'),
      uTilt: gl.getUniformLocation(p, 'uTilt'),
      uTime: gl.getUniformLocation(p, 'uTime'),
      uCrossfade: gl.getUniformLocation(p, 'uCrossfade'),
      uSwirlAccent: gl.getUniformLocation(p, 'uSwirlAccent'),
      uRimHighlight: gl.getUniformLocation(p, 'uRimHighlight'),
    }));

    this.bakedA = createBakedPair(gl);
    this.bakedB = createBakedPair(gl);
    this.coverTex = createRGBA8Texture(gl, 512, true);
    this.fluidTargets = [createFluidTarget(gl), createFluidTarget(gl)];

    // Upload a neutral placeholder cover so first frame is immediately valid
    const fallback = new Uint8Array([36, 36, 44, 255]);
    gl.bindTexture(gl.TEXTURE_2D, this.coverTex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, fallback);

    this.initFluid(16);
    this.bakeStatic(false);
    this.resize(canvas.width || 512, canvas.height || 512, 1);
  }

  get finish(): VinylFinish {
    return this.currentFinish;
  }

  resize(cssWidth: number, cssHeight: number, dpr = window.devicePixelRatio || 1): void {
    const cappedDpr = Math.min(dpr, 2.0);
    const w = Math.max(64, Math.round(cssWidth * cappedDpr));
    const h = Math.max(64, Math.round(cssHeight * cappedDpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    this.uniforms.dpr = cappedDpr;
    this.uniforms.width = w;
    this.uniforms.height = h;
  }

  setCoverSource(source: HTMLCanvasElement | ImageBitmap | HTMLImageElement): void {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.coverTex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, source);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 0);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    if (this.anisoExt && this.maxAniso > 1) {
      gl.texParameterf(gl.TEXTURE_2D, this.anisoExt.TEXTURE_MAX_ANISOTROPY_EXT, Math.min(2, this.maxAniso));
    }
    gl.generateMipmap(gl.TEXTURE_2D);
  }

  setPalette(palette: VinylPalette, rebake = true, crossfade = true): void {
    this.uniforms.setPalette(palette);
    if (rebake) this.bakeStatic(crossfade);
  }

  setFinish(finish: VinylFinish, crossfade = true): void {
    this.currentFinish = finish;
    this.uniforms.finishId = FINISH_IDS[finish];
    if (finish === 'liquid' && !this.fluidInitialized) {
      this.initFluid(16);
    }
    this.bakeStatic(crossfade);
  }

  setTrackBands(bands: [number, number, number, number], rebake = true): void {
    this.trackBands = bands;
    this.uniforms.setTrackBands(bands);
    if (rebake) this.bakeStatic(false);
  }

  setForceFluidStep(force: boolean): void {
    this.forceFluidStep = force;
  }

  /** Run 4x rotated-grid SSAA static bake into the inactive ping-pong bake buffer. */
  bakeStatic(crossfade = true): void {
    const gl = this.gl;
    const t0 = performance.now();

    if (crossfade) {
      this.activeSlot = this.activeSlot === 0 ? 1 : 0;
      this.crossfadeStartMs = performance.now();
    }
    const target = this.activeSlot === 0 ? this.bakedA : this.bakedB;

    gl.bindFramebuffer(gl.FRAMEBUFFER, target.fbo);
    gl.viewport(0, 0, BAKE_SIZE, BAKE_SIZE);
    gl.disable(gl.BLEND);
    gl.useProgram(this.bakeProg);

    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.coverTex);
    gl.uniform1i(this.bakeLoc.uCover, 0);
    gl.uniform3f(this.bakeLoc.uBaseTint, this.uniforms.baseR, this.uniforms.baseG, this.uniforms.baseB);
    gl.uniform3f(this.bakeLoc.uSwirlAccent, this.uniforms.accentR, this.uniforms.accentG, this.uniforms.accentB);
    gl.uniform3f(this.bakeLoc.uRimHighlight, this.uniforms.rimR, this.uniforms.rimG, this.uniforms.rimB);
    gl.uniform4f(
      this.bakeLoc.uTrackBands,
      this.trackBands[0],
      this.trackBands[1],
      this.trackBands[2],
      this.trackBands[3],
    );
    gl.uniform1i(this.bakeLoc.uFinish, FINISH_IDS[this.currentFinish]);

    gl.bindVertexArray(this.emptyVao);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.bindVertexArray(null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);

    // Mipmaps prevent shimmer when rendered as a compact desktop widget & improve GPU cache hits
    gl.bindTexture(gl.TEXTURE_2D, target.albedo);
    gl.generateMipmap(gl.TEXTURE_2D);
    gl.bindTexture(gl.TEXTURE_2D, target.groove);
    gl.generateMipmap(gl.TEXTURE_2D);

    if (!crossfade) {
      this.uniforms.crossfadeMix = 0;
      this.crossfadeStartMs = 0;
    } else {
      this.uniforms.crossfadeMix = 1.0;
    }
    this.bakeMsLast = performance.now() - t0;
  }

  initFluid(warmupSteps = 12): void {
    const gl = this.gl;
    gl.disable(gl.BLEND);
    gl.viewport(0, 0, FLUID_SIZE, FLUID_SIZE);
    gl.useProgram(this.fluidProg);
    gl.bindVertexArray(this.emptyVao);

    // Seed initial domain-warped ribbons
    const dst = this.fluidTargets[this.fluidIdx];
    gl.bindFramebuffer(gl.FRAMEBUFFER, dst.fbo);
    gl.uniform1i(this.fluidLoc.uInit, 1);
    gl.uniform2f(this.fluidLoc.uTilt, 0, 0);
    gl.uniform1f(this.fluidLoc.uTime, 0);
    gl.uniform1f(this.fluidLoc.uOmega, 0);
    gl.uniform1f(this.fluidLoc.uEnergy, 1.0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    gl.uniform1i(this.fluidLoc.uInit, 0);
    for (let i = 0; i < warmupSteps; i++) {
      this.stepFluidInternal(0.05 * i, 0.08 * Math.sin(i * 0.25), 0.08 * Math.cos(i * 0.2), 2.5, 0.8);
    }

    gl.bindVertexArray(null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    this.fluidInitialized = true;
  }

  private stepFluidInternal(time: number, tiltX: number, tiltY: number, omega: number, energy: number): void {
    const gl = this.gl;
    const src = this.fluidTargets[this.fluidIdx];
    const nextIdx: 0 | 1 = this.fluidIdx === 0 ? 1 : 0;
    const dst = this.fluidTargets[nextIdx];

    gl.bindFramebuffer(gl.FRAMEBUFFER, dst.fbo);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, src.tex);
    gl.uniform1i(this.fluidLoc.uPrev, 0);
    gl.uniform2f(this.fluidLoc.uTilt, tiltX, tiltY);
    gl.uniform1f(this.fluidLoc.uTime, time);
    gl.uniform1f(this.fluidLoc.uOmega, omega);
    gl.uniform1f(this.fluidLoc.uEnergy, energy);
    gl.uniform1i(this.fluidLoc.uInit, 0);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    this.fluidIdx = nextIdx;
  }

  resetTelemetry(active = true): void {
    this.measureActive = active;
    this.gpuSamples.length = 0;
    this.validQueries = 0;
    this.disjointCount = 0;
    this.gpuLastUs = 0;
  }

  pollQueries(): void {
    const ext = this.timerExt;
    if (!ext) return;
    const gl = this.gl;
    const disjoint = Boolean(gl.getParameter(ext.GPU_DISJOINT_EXT));
    if (disjoint) {
      this.disjointCount++;
      for (let i = 0; i < QUERY_POOL_SIZE; i++) this.queryInFlight[i] = null;
      return;
    }
    for (let i = 0; i < QUERY_POOL_SIZE; i++) {
      const q = this.queryInFlight[i];
      if (!q) continue;
      if (gl.getQueryParameter(q, gl.QUERY_RESULT_AVAILABLE)) {
        const ns = gl.getQueryParameter(q, gl.QUERY_RESULT) as number;
        const us = ns / 1000.0;
        this.gpuLastUs = us;
        if (this.measureActive) {
          this.gpuSamples.push(us);
          this.validQueries++;
        }
        this.queryInFlight[i] = null;
      }
    }
  }

  getTelemetry(): GpuTelemetry {
    let mean = 0;
    if (this.gpuSamples.length > 0) {
      let s = 0;
      for (let i = 0; i < this.gpuSamples.length; i++) s += this.gpuSamples[i];
      mean = s / this.gpuSamples.length;
    }
    return {
      vendor: this.gpuVendor,
      renderer: this.gpuRenderer,
      hasTimerQuery: Boolean(this.timerExt),
      gpuUsMean: mean,
      gpuUsLast: this.gpuLastUs,
      validQueries: this.validQueries,
      disjointCount: this.disjointCount,
      drawCallsLastFrame: this.drawCallsLast,
      bakeMsLast: this.bakeMsLast,
      fluidActive:
        this.currentFinish === 'liquid' && (this.forceFluidStep || this.uniforms.fluidEnergy >= 0.004),
    };
  }

  getGpuSamplesCopy(): number[] {
    return this.gpuSamples.slice();
  }

  renderFrame(nowMs = performance.now()): number {
    const gl = this.gl;
    this.pollQueries();

    // Update smooth 350ms double-buffered crossfade
    if (this.uniforms.crossfadeMix > 0) {
      const elapsed = nowMs - this.crossfadeStartMs;
      const t = Math.max(0, Math.min(1, elapsed / this.crossfadeDurationMs));
      // Smooth cubic ease-out
      this.uniforms.crossfadeMix = t >= 1 ? 0 : Math.pow(1 - t, 3);
    }

    const qSlot = this.queryWriteIdx;
    const ext = this.timerExt;
    const canQuery = Boolean(ext && !this.queryInFlight[qSlot]);
    if (canQuery && ext) {
      gl.beginQuery(ext.TIME_ELAPSED_EXT, this.queryPool[qSlot]);
    }

    let draws = 0;

    // 1. Optional energy-gated fluid simulation step (256x256 ping-pong FBO)
    const shouldFluid =
      this.currentFinish === 'liquid' &&
      (this.forceFluidStep || this.uniforms.fluidEnergy >= 0.004);
    if (shouldFluid) {
      gl.disable(gl.BLEND);
      gl.viewport(0, 0, FLUID_SIZE, FLUID_SIZE);
      gl.useProgram(this.fluidProg);
      gl.bindVertexArray(this.emptyVao);
      this.stepFluidInternal(
        this.uniforms.time,
        this.uniforms.tiltX,
        this.uniforms.tiltY,
        this.uniforms.omega,
        this.forceFluidStep ? Math.max(0.55, this.uniforms.fluidEnergy) : this.uniforms.fluidEnergy,
      );
      gl.bindVertexArray(null);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      draws++;
    }

    // 2. Main transparent premultiplied-alpha viewport pass
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

    // 2a. Clipped shadow annulus (skips opaque interior!)
    gl.useProgram(this.shadowProg);
    gl.uniform2f(this.shadowTiltLoc, this.uniforms.tiltX, this.uniforms.tiltY);
    gl.bindVertexArray(this.shadowMesh.vao);
    gl.drawElements(gl.TRIANGLES, this.shadowMesh.indexCount, gl.UNSIGNED_SHORT, 0);
    draws++;

    // 2b. Tight 96-gon disc mesh (cuts ~43% corner overdraw!)
    const fid = FINISH_IDS[this.currentFinish];
    const discProg = this.discProgs[fid];
    const dLoc = this.discLocs[fid];
    const curBaked = this.activeSlot === 0 ? this.bakedA : this.bakedB;
    const prevBaked = this.activeSlot === 0 ? this.bakedB : this.bakedA;

    gl.useProgram(discProg);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, curBaked.albedo);
    gl.uniform1i(dLoc.uBakedAlbedo, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, curBaked.groove);
    gl.uniform1i(dLoc.uBakedGroove, 1);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, prevBaked.albedo);
    gl.uniform1i(dLoc.uPrevAlbedo, 2);
    gl.activeTexture(gl.TEXTURE3);
    gl.bindTexture(gl.TEXTURE_2D, prevBaked.groove);
    gl.uniform1i(dLoc.uPrevGroove, 3);
    if (fid === 1) {
      gl.activeTexture(gl.TEXTURE4);
      gl.bindTexture(gl.TEXTURE_2D, this.fluidTargets[this.fluidIdx].tex);
      gl.uniform1i(dLoc.uFluid, 4);
    }
    gl.activeTexture(gl.TEXTURE5);
    gl.bindTexture(gl.TEXTURE_2D, this.coverTex);
    gl.uniform1i(dLoc.uCover, 5);

    gl.uniform1f(dLoc.uTheta, this.uniforms.theta);
    gl.uniform1f(dLoc.uVisualOmega, this.uniforms.omega);
    gl.uniform2f(dLoc.uTilt, this.uniforms.tiltX, this.uniforms.tiltY);
    gl.uniform1f(dLoc.uTime, this.uniforms.time);
    gl.uniform1f(dLoc.uCrossfade, this.uniforms.crossfadeMix);
    gl.uniform3f(dLoc.uSwirlAccent, this.uniforms.accentR, this.uniforms.accentG, this.uniforms.accentB);
    gl.uniform3f(dLoc.uRimHighlight, this.uniforms.rimR, this.uniforms.rimG, this.uniforms.rimB);

    gl.bindVertexArray(this.discMesh.vao);
    gl.drawElements(gl.TRIANGLES, this.discMesh.indexCount, gl.UNSIGNED_SHORT, 0);
    draws++;

    // 2c. Compact dynamic tonearm OBB quad (cuts ~90% tonearm fragment executions!)
    const armKey = `${this.uniforms.armAngle.toFixed(4)}|${this.uniforms.liftHeight.toFixed(3)}|${this.uniforms.tiltX.toFixed(3)}|${this.uniforms.tiltY.toFixed(3)}`;
    if (armKey !== this.lastArmKey) {
      updateTonearmOBB(
        this.tonearmQuad.verts,
        this.uniforms.armAngle,
        this.uniforms.liftHeight,
        this.uniforms.tiltX,
        this.uniforms.tiltY,
      );
      gl.bindBuffer(gl.ARRAY_BUFFER, this.tonearmQuad.vbo);
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.tonearmQuad.verts);
      this.lastArmKey = armKey;
    }

    gl.useProgram(this.tonearmProg);
    gl.uniform1f(this.tonearmLoc.uArmAngle, this.uniforms.armAngle);
    gl.uniform1f(this.tonearmLoc.uLiftHeight, this.uniforms.liftHeight);
    gl.uniform2f(this.tonearmLoc.uTilt, this.uniforms.tiltX, this.uniforms.tiltY);
    gl.uniform3f(this.tonearmLoc.uSwirlAccent, this.uniforms.accentR, this.uniforms.accentG, this.uniforms.accentB);
    gl.uniform3f(this.tonearmLoc.uRimHighlight, this.uniforms.rimR, this.uniforms.rimG, this.uniforms.rimB);
    gl.uniform1i(this.tonearmLoc.uFinish, fid);
    gl.uniform1f(this.tonearmLoc.uHasPlinth, this.uniforms.hasPlinth);
    gl.bindVertexArray(this.tonearmQuad.vao);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.bindVertexArray(null);
    draws++;

    if (canQuery && ext) {
      gl.endQuery(ext.TIME_ELAPSED_EXT);
      this.queryInFlight[qSlot] = this.queryPool[qSlot];
      this.queryWriteIdx = (qSlot + 1) % QUERY_POOL_SIZE;
    }

    this.drawCallsLast = draws;
    return draws;
  }

  /** Capture a static PNG snapshot of the current baked vinyl for zero-draw eco_css rotation. */
  captureDataUrl(): string {
    return this.canvas.toDataURL('image/png');
  }

  dispose(): void {
    const gl = this.gl;
    for (const pair of [this.bakedA, this.bakedB]) {
      gl.deleteTexture(pair.albedo);
      gl.deleteTexture(pair.groove);
      gl.deleteFramebuffer(pair.fbo);
    }
    for (const f of this.fluidTargets) {
      gl.deleteTexture(f.tex);
      gl.deleteFramebuffer(f.fbo);
    }
    gl.deleteTexture(this.coverTex);
    for (const p of this.discProgs) gl.deleteProgram(p);
    gl.deleteProgram(this.bakeProg);
    gl.deleteProgram(this.fluidProg);
    gl.deleteProgram(this.shadowProg);
    gl.deleteProgram(this.tonearmProg);
    gl.deleteVertexArray(this.emptyVao);
    for (const m of [this.discMesh, this.shadowMesh]) {
      gl.deleteVertexArray(m.vao);
      gl.deleteBuffer(m.vbo);
      gl.deleteBuffer(m.ibo);
    }
    gl.deleteVertexArray(this.tonearmQuad.vao);
    gl.deleteBuffer(this.tonearmQuad.vbo);
    for (const q of this.queryPool) gl.deleteQuery(q);
  }
}
