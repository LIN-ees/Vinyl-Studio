/**
 * Decoupled platter motor physics:
 * - `normSpeed` (0 stopped, 1 steady 1.0x audio, negative reverse) drives audio pitch cleanly.
 * - `visualTargetOmega` eases smoothly over ~0.5s across Ambient (6) / Gentle (12) / Realistic (33 1/3)
 *   so switching visual spin speed mid-song causes ZERO pitch dip or audio glitch.
 * - Active hand scratching maps pointer omega against fixed physical OMEGA_REALISTIC (3.49 rad/s)
 *   with smooth tanh soft clamping (+/-3.2x) so 6 RPM mode never screeches.
 */

import {
  OMEGA_AMBIENT,
  OMEGA_REALISTIC,
  VISUAL_SPEED_OMEGA,
  type VisualSpeedPreset,
} from '../state.ts';

export class PlatterMotor {
  public theta = 0; // positive = CLOCKWISE on screen
  public normSpeed = 0;
  public visualTargetOmega = OMEGA_AMBIENT;
  public visualOmega = 0;
  public isPowered = false;
  public preset: VisualSpeedPreset = 'ambient';

  private isHandTouching = false;
  private handOmega = 0;
  private scratchIntensity = 0;
  private visualBaseOmega = OMEGA_AMBIENT;

  private static readonly TAU_UP = 0.175;      // ~0.52s smooth start
  private static readonly TAU_DOWN = 0.315;    // ~0.95s weighted coast-down
  private static readonly TAU_PRESET = 0.155;  // ~0.5s eased visual speed transition
  private static readonly STOP_EPS = 0.004;
  private static readonly MAX_SCRATCH_RATE = 3.2;

  /** Audio playback rate: strictly decoupled from visual speed preset! */
  get audioSpeedRatio(): number {
    if (this.isHandTouching) {
      const raw = this.handOmega / OMEGA_REALISTIC;
      return PlatterMotor.MAX_SCRATCH_RATE * Math.tanh(raw / PlatterMotor.MAX_SCRATCH_RATE);
    }
    return this.normSpeed;
  }

  get scratchLevel(): number {
    return this.scratchIntensity;
  }

  get isSettled(): boolean {
    return (
      !this.isPowered &&
      !this.isHandTouching &&
      Math.abs(this.normSpeed) < PlatterMotor.STOP_EPS &&
      Math.abs(this.visualOmega) < PlatterMotor.STOP_EPS
    );
  }

  setPreset(preset: VisualSpeedPreset): void {
    this.preset = preset;
    this.visualTargetOmega = VISUAL_SPEED_OMEGA[preset];
  }

  beginTouch(): void {
    this.isHandTouching = true;
    this.handOmega = 0;
  }

  /** Positive omega = CLOCKWISE finger motion on screen. */
  setHandVelocity(omega: number): void {
    this.handOmega = Math.max(-18, Math.min(18, omega));
    const ref = this.isPowered ? OMEGA_REALISTIC : 0;
    const mag = Math.min(1, Math.abs(this.handOmega - ref) / 10);
    this.scratchIntensity = Math.max(this.scratchIntensity, mag);
  }

  endTouch(): void {
    this.isHandTouching = false;
  }

  step(dt: number): number {
    const safeDt = Math.max(0, Math.min(0.1, dt));

    // Smoothly glide base visual preset omega (~0.5s) without touching normSpeed / audio pitch!
    const presetAlpha = 1 - Math.exp(-safeDt / PlatterMotor.TAU_PRESET);
    this.visualBaseOmega += (this.visualTargetOmega - this.visualBaseOmega) * presetAlpha;

    if (this.isHandTouching) {
      // Visual stays 1:1 sticky to finger; audio maps smoothly via OMEGA_REALISTIC
      const touchAlpha = 1 - Math.exp(-safeDt / 0.018);
      this.visualOmega += (this.handOmega - this.visualOmega) * touchAlpha;
      const targetNorm = this.audioSpeedRatio;
      this.normSpeed += (targetNorm - this.normSpeed) * touchAlpha;
      // Decay hand velocity toward 0 when held still (true brake feel)
      this.handOmega *= Math.exp(-safeDt / 0.045);
    } else {
      const targetNorm = this.isPowered ? 1.0 : 0.0;
      const tau = this.isPowered ? PlatterMotor.TAU_UP : PlatterMotor.TAU_DOWN;
      const alpha = 1 - Math.exp(-safeDt / tau);
      this.normSpeed += (targetNorm - this.normSpeed) * alpha;
      if (!this.isPowered && Math.abs(this.normSpeed) < PlatterMotor.STOP_EPS) {
        this.normSpeed = 0;
      }
      this.visualOmega = this.normSpeed * this.visualBaseOmega;
    }

    const dTheta = this.visualOmega * safeDt;
    this.theta += dTheta;
    if (this.theta > 6283.185307 || this.theta < -6283.185307) {
      this.theta %= Math.PI * 2;
    }

    this.scratchIntensity *= Math.exp(-safeDt / 0.14);
    if (this.scratchIntensity < 0.001) this.scratchIntensity = 0;
    return dTheta;
  }
}
