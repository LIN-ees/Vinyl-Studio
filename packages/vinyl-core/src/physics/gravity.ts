/**
 * Desktop virtual gravity & energy-gated fluid sleep driver.
 * Synthesizes tilt from subtle pointer parallax, window/stage shake impulses, and spin.
 */

export class VirtualGravity {
  public tiltX = 0;
  public tiltY = 0;
  public energy = 1.0;

  private targetTiltX = 0;
  private targetTiltY = 0;
  private velX = 0;
  private velY = 0;
  private prevOmega = 0;

  public static readonly SLEEP_THRESHOLD = 0.004;

  setParallax(nx: number, ny: number): void {
    const cx = Math.max(-1, Math.min(1, nx)) * 0.42;
    const cy = Math.max(-1, Math.min(1, ny)) * 0.42;
    const delta = Math.hypot(cx - this.targetTiltX, cy - this.targetTiltY);
    this.targetTiltX = cx;
    this.targetTiltY = cy;
    if (delta > 0.01) {
      this.wake(Math.min(1, delta * 2.2));
    }
  }

  injectShake(ax: number, ay: number): void {
    const mag = Math.hypot(ax, ay);
    this.velX += Math.max(-4, Math.min(4, ax));
    this.velY += Math.max(-4, Math.min(4, ay));
    this.wake(Math.min(1.0, 0.45 + mag * 0.45));
  }

  wake(level = 1.0): void {
    this.energy = Math.max(this.energy, Math.min(1.0, level));
  }

  get shouldStepFluid(): boolean {
    return this.energy >= VirtualGravity.SLEEP_THRESHOLD;
  }

  get isTiltSettled(): boolean {
    return (
      Math.abs(this.tiltX - this.targetTiltX) < 0.002 &&
      Math.abs(this.tiltY - this.targetTiltY) < 0.002 &&
      Math.hypot(this.velX, this.velY) < 0.004
    );
  }

  step(dt: number, omega: number): void {
    const safeDt = Math.max(0, Math.min(0.05, dt));
    const dOmega = Math.abs(omega - this.prevOmega);
    this.prevOmega = omega;
    if (dOmega > 0.03) {
      this.wake(Math.min(1.0, dOmega * 0.85));
    }

    // Damped spring toward pointer parallax
    const k = 38.0;
    const c = 7.2;
    const ax = k * (this.targetTiltX - this.tiltX) - c * this.velX;
    const ay = k * (this.targetTiltY - this.tiltY) - c * this.velY;
    this.velX += ax * safeDt;
    this.velY += ay * safeDt;
    this.tiltX += this.velX * safeDt;
    this.tiltY += this.velY * safeDt;

    // Gentle clamp
    this.tiltX = Math.max(-0.95, Math.min(0.95, this.tiltX));
    this.tiltY = Math.max(-0.95, Math.min(0.95, this.tiltY));

    // Energy decay (~3.2s settle after last perturbation -> fluid FBO sleeps at 0 draws)
    const speed = Math.hypot(this.velX, this.velY);
    if (speed > 0.025) {
      this.energy = Math.max(this.energy, Math.min(1.0, speed * 0.7));
    } else {
      this.energy *= Math.exp(-safeDt / 1.15);
      if (this.energy < VirtualGravity.SLEEP_THRESHOLD) {
        this.energy = 0;
      }
    }
  }
}
