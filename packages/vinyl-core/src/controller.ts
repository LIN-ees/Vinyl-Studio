/**
 * Zero-framework VinylTurntable controller connecting renderer, decoupled motor physics,
 * tonearm kinematics (with subtle 0.11 deg eccentric breathing), audio worklet,
 * visibilitychange background sleep, and pointer interactions.
 */

import { VinylAudioEngine } from './audio/engine.ts';
import { extractVinylPalette } from './color/oklab.ts';
import { VinylRenderer, type GpuTelemetry } from './gl/renderer.ts';
import { VirtualGravity } from './physics/gravity.ts';
import { PlatterMotor } from './physics/motor.ts';
import {
  hitTestTonearm,
  stylusPosForAngle,
  TonearmKinematics,
} from './physics/tonearm.ts';
import {
  DISC_R,
  VISUAL_SPEED_PERIOD_SEC,
  type PerfTier,
  type VinylFinish,
  type VinylPalette,
  type VisualSpeedPreset,
} from './state.ts';

export interface TurntableStateSnapshot {
  isPlaying: boolean;
  isIdle: boolean;
  speedPreset: VisualSpeedPreset;
  finish: VinylFinish;
  perfTier: PerfTier;
  progress: number;
  armState: string;
  volume: number;
  crackle: number;
  hifiBypass: boolean;
  fps: number;
  telemetry: GpuTelemetry;
}

export function shouldSkipFrame(perfTier: PerfTier, nowMs: number, lastDrawMs: number): boolean {
  if (perfTier === 'eco_css') return true;
  const minInterval = perfTier === 'balanced30' ? 32.0 : 15.8;
  return lastDrawMs > 0 && nowMs - lastDrawMs < minInterval;
}

export class VinylTurntable {
  public readonly renderer: VinylRenderer;
  public readonly motor = new PlatterMotor();
  public readonly gravity = new VirtualGravity();
  public readonly audio = new VinylAudioEngine();
  public readonly tonearm: TonearmKinematics;

  private canvas: HTMLCanvasElement;
  private rafId: number | null = null;
  private lastFrameMs = 0;
  private lastDrawMs = 0;
  private accumTime = 0;
  private isPlaying = false;
  private progress = 0;
  private perfTier: PerfTier = 'high60';
  private audioMuted = false;
  private volume = 0.85;
  private crackle = 0.38;
  private hifiBypass = false;
  private fps = 0;
  private fpsCount = 0;
  private fpsWindowMs = 0;
  private manualFrozen = false;
  private pageHidden = false;
  private loopSleeping = true;
  private dirty = true;

  // Pointer interaction state
  private dragMode: 'none' | 'arm' | 'disc' = 'none';
  private lastDiscAngle = 0;
  private lastPointerMs = 0;
  private lastHoverX = 0;
  private lastHoverY = 0;

  public onStateChange?: (snap: TurntableStateSnapshot) => void;
  public onEcoSnapshot?: (dataUrl: string | null, spinning: boolean, periodSec: number) => void;

  private lastEmitMs = 0;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    this.renderer = new VinylRenderer(canvas);
    this.pageHidden = typeof document !== 'undefined' ? document.hidden : false;

    this.tonearm = new TonearmKinematics({
      onNeedleDrop: (p) => {
        this.progress = p;
        this.audio.seek(p);
        this.audio.setNeedleDown(true);
        this.motor.isPowered = true;
        this.isPlaying = true;
        this.gravity.injectShake(0.18, -0.22);
        this.wakeLoop();
        this.emitState(true);
      },
      onNeedleLift: () => {
        this.audio.setNeedleDown(false);
        this.gravity.wake(0.4);
      },
      onRunoutComplete: () => {
        this.isPlaying = false;
        this.motor.isPowered = false;
        this.emitState(true);
      },
    });

    this.audio.onProgress = (p) => {
      if (this.dragMode !== 'arm') {
        this.progress = p;
        this.tonearm.syncTrackProgress(p);
      }
    };

    this.syncUniforms(0);
    this.renderer.renderFrame(performance.now());
    this.bindEvents();
  }

  private bindEvents(): void {
    this.canvas.addEventListener('pointerdown', this.handlePointerDown);
    window.addEventListener('pointermove', this.handlePointerMove);
    window.addEventListener('pointerup', this.handlePointerUp);
    this.canvas.addEventListener('pointerleave', this.handlePointerLeave);
    if (typeof document !== 'undefined') {
      document.addEventListener('visibilitychange', this.handleVisibilityChange);
    }
  }

  private handleVisibilityChange = (): void => {
    this.pageHidden = document.hidden;
    if (this.pageHidden) {
      // Pause WebGL rAF completely while AudioWorklet continues uninterrupted!
      this.stopLoop();
      this.fps = 0;
    } else if (!this.manualFrozen && this.perfTier !== 'eco_css') {
      this.lastFrameMs = performance.now();
      this.dirty = true;
      this.wakeLoop();
    }
  };

  private toNormCoords(clientX: number, clientY: number): { x: number; y: number } {
    const rect = this.canvas.getBoundingClientRect();
    const nx = ((clientX - rect.left) / Math.max(1, rect.width)) * 2 - 1;
    const ny = 1 - ((clientY - rect.top) / Math.max(1, rect.height)) * 2;
    return { x: nx, y: ny };
  }

  private handlePointerDown = (e: PointerEvent): void => {
    if (this.manualFrozen || this.perfTier === 'eco_css') return;
    if (!this.audioMuted) {
      void this.audio.ensureInitialized();
    }
    const pt = this.toNormCoords(e.clientX, e.clientY);

    if (hitTestTonearm(pt.x, pt.y, this.tonearm.angle)) {
      this.dragMode = 'arm';
      this.tonearm.beginDrag();
      this.canvas.setPointerCapture(e.pointerId);
      this.canvas.style.cursor = 'grabbing';
      this.wakeLoop();
      return;
    }

    const r = Math.hypot(pt.x, pt.y);
    if (r <= DISC_R) {
      this.dragMode = 'disc';
      this.lastDiscAngle = Math.atan2(pt.y, pt.x);
      this.lastPointerMs = performance.now();
      this.motor.beginTouch();
      this.gravity.wake(0.75);
      this.canvas.setPointerCapture(e.pointerId);
      this.canvas.style.cursor = 'grabbing';
      this.wakeLoop();
    }
  };

  private handlePointerMove = (e: PointerEvent): void => {
    if (this.manualFrozen) return;
    const pt = this.toNormCoords(e.clientX, e.clientY);
    const now = performance.now();

    if (this.dragMode === 'arm') {
      this.tonearm.dragTo(pt.x, pt.y);
      this.dirty = true;
      this.wakeLoop();
      return;
    }

    if (this.dragMode === 'disc') {
      const ang = Math.atan2(pt.y, pt.x);
      let dAng = ang - this.lastDiscAngle;
      if (dAng > Math.PI) dAng -= Math.PI * 2;
      if (dAng < -Math.PI) dAng += Math.PI * 2;
      const dt = Math.max(0.004, (now - this.lastPointerMs) / 1000);
      // Y-up screen clockwise drag gives negative dAng -> negate so positive omega = CLOCKWISE!
      const omega = -dAng / dt;
      this.motor.setHandVelocity(omega);
      this.audio.setVelocity(this.motor.audioSpeedRatio);
      this.gravity.injectShake(omega * 0.015, Math.abs(omega) * 0.008);
      this.lastDiscAngle = ang;
      this.lastPointerMs = now;
      this.dirty = true;
      this.wakeLoop();
      return;
    }

    const dist = Math.hypot(pt.x, pt.y);
    if (dist <= 1.25) {
      const vx = pt.x - this.lastHoverX;
      const vy = pt.y - this.lastHoverY;
      this.lastHoverX = pt.x;
      this.lastHoverY = pt.y;
      this.gravity.setParallax(pt.x, pt.y);
      if (Math.hypot(vx, vy) > 0.08) {
        this.gravity.injectShake(vx * 0.35, vy * 0.35);
      }
      if (this.perfTier !== 'eco_css') {
        this.canvas.style.cursor = hitTestTonearm(pt.x, pt.y, this.tonearm.angle)
          ? 'grab'
          : dist <= DISC_R
            ? 'grab'
            : 'default';
      }
      this.dirty = true;
      this.wakeLoop();
    }
  };

  private handlePointerUp = (): void => {
    if (this.dragMode === 'arm') {
      const accepted = this.tonearm.endDrag();
      if (accepted !== null) {
        this.progress = accepted;
        this.isPlaying = true;
        this.motor.isPowered = true;
      } else {
        this.isPlaying = false;
        this.motor.isPowered = false;
      }
      this.dragMode = 'none';
      this.canvas.style.cursor = 'grab';
      this.wakeLoop();
      this.emitState(true);
    } else if (this.dragMode === 'disc') {
      this.motor.endTouch();
      this.dragMode = 'none';
      this.canvas.style.cursor = 'grab';
      this.wakeLoop();
    }
  };

  private handlePointerLeave = (): void => {
    if (this.dragMode === 'none') {
      this.gravity.setParallax(0, 0);
      this.dirty = true;
      this.wakeLoop();
    }
  };

  async togglePlay(): Promise<void> {
    if (!this.audioMuted) {
      await this.audio.ensureInitialized();
    }
    if (this.isPlaying) {
      this.isPlaying = false;
      this.motor.isPowered = false;
      this.tonearm.commandPark();
      this.audio.setNeedleDown(false);
    } else {
      this.isPlaying = true;
      this.motor.isPowered = true;
      this.tonearm.commandPlay(this.progress >= 0.98 ? 0 : this.progress);
    }
    this.gravity.wake(0.65);
    this.wakeLoop();
    this.emitState(true);
  }

  setSpeedPreset(preset: VisualSpeedPreset): void {
    this.motor.setPreset(preset);
    this.gravity.wake(0.45);
    this.dirty = true;
    if (this.perfTier === 'eco_css') {
      this.onEcoSnapshot?.(this.renderer.captureDataUrl(), this.isPlaying, VISUAL_SPEED_PERIOD_SEC[preset]);
    }
    this.wakeLoop();
    this.emitState(true);
  }

  setHasPlinth(hasPlinth: boolean): void {
    this.renderer.uniforms.hasPlinth = hasPlinth ? 1 : 0;
    this.dirty = true;
    if (!this.manualFrozen && this.perfTier !== 'eco_css') {
      this.renderer.renderFrame(performance.now());
    }
    this.wakeLoop();
  }

  setFinish(finish: VinylFinish): void {
    this.renderer.setFinish(finish, true);
    this.gravity.wake(0.9);
    this.dirty = true;
    if (this.perfTier === 'eco_css') {
      this.updateEcoSnapshot();
    }
    this.wakeLoop();
    this.emitState(true);
  }

  setPerfTier(tier: PerfTier): void {
    this.perfTier = tier;
    if (tier === 'eco_css') {
      this.stopLoop();
      this.updateEcoSnapshot();
    } else {
      this.onEcoSnapshot?.(null, false, VISUAL_SPEED_PERIOD_SEC[this.motor.preset]);
      this.dirty = true;
      this.wakeLoop();
    }
    this.emitState(true);
  }

  private updateEcoSnapshot(): void {
    this.syncUniforms(0);
    this.renderer.renderFrame(performance.now());
    this.onEcoSnapshot?.(
      this.renderer.captureDataUrl(),
      this.isPlaying,
      VISUAL_SPEED_PERIOD_SEC[this.motor.preset],
    );
  }

  setCrackle(level: number, bypass: boolean): void {
    this.crackle = Math.max(0, Math.min(1, level));
    this.hifiBypass = bypass;
    this.audio.setCrackle(this.crackle, this.hifiBypass);
    this.emitState(true);
  }

  setVolume(level: number): void {
    this.volume = Math.max(0, Math.min(1, level));
    this.audio.setVolume(this.volume);
    this.emitState(true);
  }

  setAudioMuted(muted: boolean): void {
    this.audioMuted = muted;
    if (!muted && this.isPlaying) {
      void this.audio.ensureInitialized().then(() => {
        if (this.isPlaying && !this.audioMuted) {
          this.audio.setNeedleDown(true);
          this.audio.setVelocity(this.motor.audioSpeedRatio);
        }
      });
    }
  }

  seek(progress: number): void {
    const p = Math.max(0, Math.min(1, progress));
    this.progress = p;
    this.audio.seek(p);
    if (this.tonearm.isTracking) {
      this.tonearm.syncTrackProgress(p);
    }
    this.dirty = true;
    this.wakeLoop();
    this.emitState(true);
  }

  shake(): void {
    this.gravity.injectShake(1.35 * (Math.random() > 0.5 ? 1 : -1), -0.95);
    this.dirty = true;
    this.wakeLoop();
  }

  applyCoverCanvas(coverCanvas: HTMLCanvasElement, crossfade = true): VinylPalette {
    const ctx = coverCanvas.getContext('2d')!;
    const imgData = ctx.getImageData(0, 0, coverCanvas.width, coverCanvas.height);
    const palette = extractVinylPalette(imgData.data, coverCanvas.width, coverCanvas.height);
    this.renderer.setCoverSource(coverCanvas);
    this.renderer.setPalette(palette, true, crossfade);
    this.gravity.wake(0.75);
    this.dirty = true;
    if (this.perfTier === 'eco_css') {
      this.updateEcoSnapshot();
    }
    this.wakeLoop();
    this.emitState(true);
    return palette;
  }

  setFrozenForBench(frozen: boolean): void {
    this.manualFrozen = frozen;
    if (frozen) this.stopLoop();
    else this.wakeLoop();
  }

  private syncUniforms(dt: number): void {
    this.accumTime += dt;
    const u = this.renderer.uniforms;
    u.theta = this.motor.theta;
    u.omega = this.motor.visualOmega;

    // Subtle 0.11 deg (~0.35px) eccentric center-hole breathing while tracking
    const wobble = this.tonearm.isTracking ? Math.sin(this.motor.theta) * 0.0019 : 0;
    u.armAngle = this.tonearm.angle + wobble;
    u.liftHeight = this.tonearm.liftHeight;
    u.tiltX = this.gravity.tiltX;
    u.tiltY = this.gravity.tiltY;
    u.time = this.accumTime;
    u.fluidEnergy = this.gravity.energy;
    u.scratchIntensity = this.motor.scratchLevel;
    u.crackleLevel = this.hifiBypass ? 0 : this.crackle;

    const pose = stylusPosForAngle(u.armAngle);
    u.stylusX = pose.x;
    u.stylusY = pose.y;
  }

  private wakeLoop(): void {
    if (this.manualFrozen || this.pageHidden || this.perfTier === 'eco_css') return;
    if (this.rafId === null) {
      this.loopSleeping = false;
      this.lastFrameMs = performance.now();
      this.rafId = requestAnimationFrame(this.tick);
    }
  }

  private stopLoop(): void {
    this.loopSleeping = true;
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
  }

  private tick = (nowMs: number): void => {
    this.rafId = null;
    if (this.manualFrozen || this.pageHidden || this.perfTier === 'eco_css') return;

    if (shouldSkipFrame(this.perfTier, nowMs, this.lastDrawMs)) {
      this.rafId = requestAnimationFrame(this.tick);
      return;
    }

    const dt = Math.min(0.05, Math.max(0.001, (nowMs - this.lastFrameMs) / 1000));
    this.lastFrameMs = nowMs;
    this.lastDrawMs = nowMs;

    this.motor.step(dt);
    this.tonearm.step(dt);
    this.gravity.step(dt, this.motor.visualOmega);

    if (this.tonearm.isTracking || this.dragMode === 'disc') {
      this.audio.setVelocity(this.motor.audioSpeedRatio);
    } else if (!this.isPlaying) {
      this.audio.setVelocity(0);
    }

    this.syncUniforms(dt);
    this.renderer.renderFrame(nowMs);
    this.dirty = false;

    this.fpsCount++;
    if (nowMs - this.fpsWindowMs >= 500) {
      this.fps = Math.round((this.fpsCount * 1000) / Math.max(1, nowMs - this.fpsWindowMs));
      this.fpsCount = 0;
      this.fpsWindowMs = nowMs;
    }

    if (nowMs - this.lastEmitMs >= 160) {
      this.emitState(false);
    }

    // Idle zero-rAF sleep when completely settled (0 GPU draws, 0 CPU wakeups!)
    // Non-liquid finishes skip the ~6s fluid energy decay once tilt spring settles.
    const crossfading = this.renderer.uniforms.crossfadeMix > 0.001;
    const fluidOrTiltActive =
      this.renderer.finish === 'liquid'
        ? this.gravity.shouldStepFluid
        : !this.gravity.isTiltSettled;
    const stillActive =
      this.isPlaying ||
      this.dragMode !== 'none' ||
      !this.motor.isSettled ||
      !this.tonearm.isSettled ||
      fluidOrTiltActive ||
      crossfading ||
      this.dirty;

    if (stillActive) {
      this.rafId = requestAnimationFrame(this.tick);
    } else {
      this.loopSleeping = true;
      this.fps = 0;
      this.emitState(true);
    }
  };

  getSnapshot(): TurntableStateSnapshot {
    return {
      isPlaying: this.isPlaying,
      isIdle: this.loopSleeping && !this.isPlaying && this.perfTier !== 'eco_css',
      speedPreset: this.motor.preset,
      finish: this.renderer.finish,
      perfTier: this.perfTier,
      progress: this.progress,
      armState: this.tonearm.state,
      volume: this.volume,
      crackle: this.crackle,
      hifiBypass: this.hifiBypass,
      fps: this.fps,
      telemetry: this.renderer.getTelemetry(),
    };
  }

  private emitState(force: boolean): void {
    if (!this.onStateChange) return;
    const now = performance.now();
    if (!force && now - this.lastEmitMs < 140) return;
    this.lastEmitMs = now;
    this.onStateChange(this.getSnapshot());
  }

  dispose(): void {
    this.stopLoop();
    this.canvas.removeEventListener('pointerdown', this.handlePointerDown);
    window.removeEventListener('pointermove', this.handlePointerMove);
    window.removeEventListener('pointerup', this.handlePointerUp);
    this.canvas.removeEventListener('pointerleave', this.handlePointerLeave);
    if (typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', this.handleVisibilityChange);
    }
    this.audio.dispose();
    this.renderer.dispose();
  }
}
