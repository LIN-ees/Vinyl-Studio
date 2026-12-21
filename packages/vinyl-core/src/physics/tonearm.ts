/**
 * Exact Law-of-Cosines tonearm kinematics & critically-damped state machine.
 * Single geometry source mirrored in tonearm.frag and dynamic OBB builder.
 */

import {
  ARM_DELTA,
  ARM_L1,
  ARM_LEFF,
  ARM_PHI,
  ARM_REAR,
  ARM_STYLUS_OFFSET,
  GROOVE_INNER,
  GROOVE_OUTER,
  HEADSHELL_CENTER_OFFSET,
  PIVOT_X,
  PIVOT_Y,
} from '../state.ts';

export type TonearmState =
  | 'PARKED'
  | 'LIFTING'
  | 'SLEWING'
  | 'DROPPING'
  | 'TRACKING'
  | 'RUNOUT_LIFT'
  | 'RETURNING'
  | 'DRAGGING';

export interface Vec2 {
  x: number;
  y: number;
}

export interface StylusPose {
  x: number;
  y: number;
  r: number;
}

export const PIVOT_DIST = Math.hypot(PIVOT_X, PIVOT_Y);
export const PIVOT_CENTER_ANGLE = Math.atan2(PIVOT_X, PIVOT_Y);

export const ARM_ANGLE_OUTER = angleForRadius(GROOVE_OUTER);
export const ARM_ANGLE_INNER = angleForRadius(GROOVE_INNER);
export const ARM_ANGLE_PARK = -0.165;

// Exact tonearm rest clip coordinate centered under the parked tube (r ~ 0.864 > PLATTER_OUTER 0.794)
export const TONEARM_REST_X = PIVOT_X - Math.sin(ARM_ANGLE_PARK) * 0.30;
export const TONEARM_REST_Y = PIVOT_Y - Math.cos(ARM_ANGLE_PARK) * 0.30;

export function armDir(angle: number): Vec2 {
  return { x: -Math.sin(angle), y: -Math.cos(angle) };
}

export function armForeDir(angle: number): Vec2 {
  const a = angle + ARM_PHI;
  return { x: -Math.sin(a), y: -Math.cos(a) };
}

export function tonearmKeypoints(angle: number): {
  pivot: Vec2;
  rear: Vec2;
  knee: Vec2;
  headshell: Vec2;
  stylus: Vec2;
} {
  const d = armDir(angle);
  const f = armForeDir(angle);
  const knee = { x: PIVOT_X + d.x * ARM_L1, y: PIVOT_Y + d.y * ARM_L1 };
  return {
    pivot: { x: PIVOT_X, y: PIVOT_Y },
    rear: { x: PIVOT_X - d.x * ARM_REAR, y: PIVOT_Y - d.y * ARM_REAR },
    knee,
    headshell: {
      x: knee.x + f.x * HEADSHELL_CENTER_OFFSET,
      y: knee.y + f.y * HEADSHELL_CENTER_OFFSET,
    },
    stylus: {
      x: knee.x + f.x * ARM_STYLUS_OFFSET,
      y: knee.y + f.y * ARM_STYLUS_OFFSET,
    },
  };
}

export function stylusPosForAngle(angle: number): StylusPose {
  const eff = angle + ARM_DELTA;
  const x = PIVOT_X - Math.sin(eff) * ARM_LEFF;
  const y = PIVOT_Y - Math.cos(eff) * ARM_LEFF;
  return { x, y, r: Math.hypot(x, y) };
}

export function angleForRadius(r: number): number {
  const cosG =
    (PIVOT_DIST * PIVOT_DIST + ARM_LEFF * ARM_LEFF - r * r) /
    (2 * PIVOT_DIST * ARM_LEFF);
  const clamped = Math.max(-1, Math.min(1, cosG));
  const gamma = Math.acos(clamped);
  return PIVOT_CENTER_ANGLE - gamma - ARM_DELTA;
}

export function progressForRadius(r: number): number {
  const p = (GROOVE_OUTER - r) / (GROOVE_OUTER - GROOVE_INNER);
  return Math.max(0, Math.min(1, p));
}

export function angleForProgress(progress: number): number {
  const p = Math.max(0, Math.min(1, progress));
  const r = GROOVE_OUTER - p * (GROOVE_OUTER - GROOVE_INNER);
  return angleForRadius(r);
}

export function angleForPointer(px: number, py: number): number {
  const dx = px - PIVOT_X;
  const dy = py - PIVOT_Y;
  const eff = Math.atan2(-dx, -dy);
  const angle = eff - ARM_DELTA;
  return Math.max(ARM_ANGLE_PARK - 0.04, Math.min(ARM_ANGLE_INNER + 0.06, angle));
}

function distToSegment(px: number, py: number, ax: number, ay: number, bx: number, by: number): number {
  const vx = bx - ax;
  const vy = by - ay;
  const wx = px - ax;
  const wy = py - ay;
  const lenSq = vx * vx + vy * vy;
  const t = lenSq > 1e-8 ? Math.max(0, Math.min(1, (wx * vx + wy * vy) / lenSq)) : 0;
  return Math.hypot(px - (ax + vx * t), py - (ay + vy * t));
}

export function hitTestTonearm(px: number, py: number, angle: number): boolean {
  const kp = tonearmKeypoints(angle);
  const dHead = Math.hypot(px - kp.headshell.x, py - kp.headshell.y);
  if (dHead < 0.11) return true;
  const dFore = distToSegment(px, py, kp.knee.x, kp.knee.y, kp.stylus.x, kp.stylus.y);
  if (dFore < 0.07) return true;
  const dMain = distToSegment(px, py, kp.pivot.x, kp.pivot.y, kp.knee.x, kp.knee.y);
  return dMain < 0.055;
}

export interface TonearmCallbacks {
  onNeedleDrop?: (progress: number) => void;
  onNeedleLift?: () => void;
  onRunoutComplete?: () => void;
}

export class TonearmKinematics {
  public state: TonearmState = 'PARKED';
  public angle = ARM_ANGLE_PARK;
  public angleVel = 0;
  public liftHeight = 1.0; // 0 = seated on vinyl, 1 = fully lifted
  public liftVel = 0;

  private targetAngle = ARM_ANGLE_PARK;
  private targetProgress = 0;
  private callbacks: TonearmCallbacks;

  constructor(callbacks: TonearmCallbacks = {}) {
    this.callbacks = callbacks;
  }

  get isTracking(): boolean {
    return this.state === 'TRACKING';
  }

  get isSettled(): boolean {
    return (
      this.state === 'PARKED' &&
      Math.abs(this.angle - ARM_ANGLE_PARK) < 0.001 &&
      Math.abs(this.liftHeight - 1.0) < 0.002
    );
  }

  commandPlay(progress: number): void {
    this.targetProgress = Math.max(0, Math.min(1, progress));
    this.targetAngle = angleForProgress(this.targetProgress);
    if (this.state === 'TRACKING') return;
    if (this.liftHeight < 0.82) {
      this.state = 'LIFTING';
    } else {
      this.state = 'SLEWING';
    }
  }

  commandPark(): void {
    if (this.state === 'PARKED') return;
    if (this.state === 'TRACKING') {
      this.callbacks.onNeedleLift?.();
    }
    this.targetAngle = ARM_ANGLE_PARK;
    this.state = this.liftHeight < 0.82 ? 'RUNOUT_LIFT' : 'RETURNING';
  }

  beginDrag(): void {
    if (this.state === 'TRACKING') {
      this.callbacks.onNeedleLift?.();
    }
    this.state = 'DRAGGING';
  }

  dragTo(px: number, py: number): void {
    if (this.state !== 'DRAGGING') return;
    this.targetAngle = angleForPointer(px, py);
  }

  endDrag(): number | null {
    const pose = stylusPosForAngle(this.angle);
    if (pose.r <= GROOVE_OUTER + 0.025 && pose.r >= GROOVE_INNER - 0.025) {
      const progress = progressForRadius(pose.r);
      this.targetProgress = progress;
      this.targetAngle = angleForProgress(progress);
      this.state = 'DROPPING';
      return progress;
    }
    this.targetAngle = ARM_ANGLE_PARK;
    this.state = 'RETURNING';
    return null;
  }

  syncTrackProgress(progress: number): void {
    if (this.state === 'TRACKING') {
      this.targetProgress = Math.max(0, Math.min(1, progress));
      this.targetAngle = angleForProgress(this.targetProgress);
    }
  }

  private springStep(pos: number, vel: number, target: number, omegaN: number, dt: number): [number, number] {
    const x = pos - target;
    const exp = Math.exp(-omegaN * dt);
    const temp = (vel + omegaN * x) * dt;
    const newVel = (vel - omegaN * temp) * exp;
    const newPos = target + (x + temp) * exp;
    return [newPos, newVel];
  }

  step(dt: number): void {
    const safeDt = Math.max(0, Math.min(0.05, dt));

    switch (this.state) {
      case 'PARKED': {
        this.angle = ARM_ANGLE_PARK;
        this.angleVel = 0;
        this.liftHeight = 1.0;
        this.liftVel = 0;
        break;
      }
      case 'LIFTING': {
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 1.0, 26, safeDt);
        if (this.liftHeight >= 0.94) {
          this.liftHeight = 1.0;
          this.liftVel = 0;
          this.state = 'SLEWING';
        }
        break;
      }
      case 'SLEWING': {
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 1.0, 20, safeDt);
        [this.angle, this.angleVel] = this.springStep(this.angle, this.angleVel, this.targetAngle, 14, safeDt);
        if (Math.abs(this.angle - this.targetAngle) < 0.004 && Math.abs(this.angleVel) < 0.02) {
          this.angle = this.targetAngle;
          this.angleVel = 0;
          this.state = 'DROPPING';
        }
        break;
      }
      case 'DROPPING': {
        [this.angle, this.angleVel] = this.springStep(this.angle, this.angleVel, this.targetAngle, 18, safeDt);
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 0.0, 21, safeDt);
        if (this.liftHeight <= 0.025) {
          this.liftHeight = 0.0;
          this.liftVel = 0;
          this.angle = this.targetAngle;
          this.angleVel = 0;
          this.state = 'TRACKING';
          this.callbacks.onNeedleDrop?.(this.targetProgress);
        }
        break;
      }
      case 'TRACKING': {
        this.liftHeight = 0.0;
        const alpha = 1 - Math.exp(-safeDt / 0.08);
        this.angle += (this.targetAngle - this.angle) * alpha;
        break;
      }
      case 'RUNOUT_LIFT': {
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 1.0, 24, safeDt);
        if (this.liftHeight >= 0.94) {
          this.liftHeight = 1.0;
          this.liftVel = 0;
          this.state = 'RETURNING';
        }
        break;
      }
      case 'RETURNING': {
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 1.0, 20, safeDt);
        [this.angle, this.angleVel] = this.springStep(this.angle, this.angleVel, ARM_ANGLE_PARK, 12, safeDt);
        if (Math.abs(this.angle - ARM_ANGLE_PARK) < 0.004 && Math.abs(this.angleVel) < 0.02) {
          this.angle = ARM_ANGLE_PARK;
          this.angleVel = 0;
          this.liftHeight = 1.0;
          this.liftVel = 0;
          this.state = 'PARKED';
          this.callbacks.onRunoutComplete?.();
        }
        break;
      }
      case 'DRAGGING': {
        [this.liftHeight, this.liftVel] = this.springStep(this.liftHeight, this.liftVel, 1.0, 28, safeDt);
        [this.angle, this.angleVel] = this.springStep(this.angle, this.angleVel, this.targetAngle, 32, safeDt);
        break;
      }
    }
  }
}
