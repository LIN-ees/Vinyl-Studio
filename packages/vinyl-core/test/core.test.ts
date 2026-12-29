import assert from 'node:assert/strict';
import test from 'node:test';

import { VinylAudioEngine } from '../src/audio/engine.ts';
import { extractVinylPalette, oklabToRgb, rgbToOklab } from '../src/color/oklab.ts';
import { shouldSkipFrame } from '../src/controller.ts';
import { VirtualGravity } from '../src/physics/gravity.ts';
import { PlatterMotor } from '../src/physics/motor.ts';
import {
  angleForProgress,
  angleForRadius,
  ARM_ANGLE_PARK,
  progressForRadius,
  stylusPosForAngle,
  TonearmKinematics,
  tonearmKeypoints,
} from '../src/physics/tonearm.ts';
import {
  ARM_L1,
  ARM_L2,
  GIMBAL_R,
  GROOVE_INNER,
  GROOVE_OUTER,
  OMEGA_AMBIENT,
  OMEGA_GENTLE,
  OMEGA_REALISTIC,
  PIVOT_X,
  PIVOT_Y,
  PLATTER_OUTER,
  VinylUniformBlock,
} from '../src/state.ts';

test('OKLab round-trip accuracy < 1e-3 across primaries and grays', () => {
  const colors: [number, number, number][] = [
    [0, 0, 0],
    [1, 1, 1],
    [0.5, 0.5, 0.5],
    [0.85, 0.22, 0.18],
    [0.12, 0.65, 0.42],
    [0.18, 0.34, 0.88],
    [0.92, 0.78, 0.25],
  ];
  for (const [r, g, b] of colors) {
    const [L, a, lb] = rgbToOklab(r, g, b);
    const [rr, gg, bb] = oklabToRgb(L, a, lb);
    assert.ok(Math.abs(rr - r) < 1e-3, `R mismatch ${rr} vs ${r}`);
    assert.ok(Math.abs(gg - g) < 1e-3, `G mismatch ${gg} vs ${g}`);
    assert.ok(Math.abs(bb - b) < 1e-3, `B mismatch ${bb} vs ${b}`);
  }
});

test('extractVinylPalette is deterministic and keeps curated contrast invariants', () => {
  const w = 64;
  const h = 64;
  const rgba = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const i = (y * w + x) * 4;
      if (x < w * 0.65) {
        rgba[i] = 28; rgba[i + 1] = 44; rgba[i + 2] = 98; rgba[i + 3] = 255;
      } else {
        rgba[i] = 228; rgba[i + 1] = 112; rgba[i + 2] = 56; rgba[i + 3] = 255;
      }
    }
  }
  const p1 = extractVinylPalette(rgba, w, h);
  const p2 = extractVinylPalette(rgba, w, h);
  assert.deepEqual(p1, p2);
  const [rimL] = rgbToOklab(...p1.rimHighlight);
  assert.ok(rimL >= 0.78 && rimL <= 0.94, `rim L out of range: ${rimL}`);
});

test('Tonearm Law-of-Cosines exact round-trip & continuous knee-to-stylus segment lengths', () => {
  for (let i = 0; i <= 20; i++) {
    const r = GROOVE_INNER + (i / 20) * (GROOVE_OUTER - GROOVE_INNER);
    const a = angleForRadius(r);
    const pose = stylusPosForAngle(a);
    assert.ok(Math.abs(pose.r - r) < 1e-5, `r round-trip failed: ${pose.r} vs ${r}`);

    const kp = tonearmKeypoints(a);
    const l1 = Math.hypot(kp.knee.x - kp.pivot.x, kp.knee.y - kp.pivot.y);
    const l2 = Math.hypot(kp.stylus.x - kp.knee.x, kp.stylus.y - kp.knee.y);
    assert.ok(Math.abs(l1 - ARM_L1) < 1e-5, `L1 mismatch: ${l1}`);
    assert.ok(Math.abs(l2 - ARM_L2) < 1e-5, `L2 mismatch: ${l2}`);
    assert.ok(Math.hypot(kp.stylus.x - pose.x, kp.stylus.y - pose.y) < 1e-5);
  }

  const p0 = stylusPosForAngle(angleForProgress(0));
  const p1 = stylusPosForAngle(angleForProgress(1));
  assert.ok(Math.abs(progressForRadius(p0.r) - 0) < 1e-4);
  assert.ok(Math.abs(progressForRadius(p1.r) - 1) < 1e-4);
  assert.ok(stylusPosForAngle(ARM_ANGLE_PARK).r > GROOVE_OUTER + 0.05);
});

test('Tonearm critically-damped state machine transitions cleanly PARKED -> TRACKING -> PARKED', () => {
  let dropped = -1;
  let lifted = 0;
  const arm = new TonearmKinematics({
    onNeedleDrop: (p) => { dropped = p; },
    onNeedleLift: () => { lifted++; },
  });
  assert.equal(arm.state, 'PARKED');
  arm.commandPlay(0.25);
  for (let i = 0; i < 120; i++) arm.step(1 / 60);
  assert.equal(arm.state, 'TRACKING');
  assert.ok(Math.abs(dropped - 0.25) < 1e-4);
  assert.equal(arm.liftHeight, 0);

  arm.commandPark();
  assert.equal(lifted, 1);
  for (let i = 0; i < 180; i++) arm.step(1 / 60);
  assert.equal(arm.state, 'PARKED');
  assert.ok(arm.isSettled);
});

test('PlatterMotor decouples normSpeed (audio 1.0x) from eased visual speed presets', () => {
  const m = new PlatterMotor();
  assert.equal(m.preset, 'ambient');
  m.isPowered = true;
  for (let i = 0; i < 120; i++) m.step(1 / 60); // 2s spin-up
  assert.ok(Math.abs(m.audioSpeedRatio - 1.0) < 0.005);
  assert.ok(Math.abs(m.visualOmega - OMEGA_AMBIENT) < 0.01);

  // Mid-song preset transitions MUST leave audioSpeedRatio rock-steady at 1.0x!
  m.setPreset('gentle');
  for (let i = 0; i < 90; i++) {
    m.step(1 / 60);
    assert.ok(Math.abs(m.audioSpeedRatio - 1.0) < 0.005, `pitch dipped: ${m.audioSpeedRatio}`);
  }
  assert.ok(Math.abs(m.visualOmega - OMEGA_GENTLE) < 0.02);

  m.setPreset('realistic');
  for (let i = 0; i < 90; i++) {
    m.step(1 / 60);
    assert.ok(Math.abs(m.audioSpeedRatio - 1.0) < 0.005, `pitch dipped: ${m.audioSpeedRatio}`);
  }
  assert.ok(Math.abs(m.visualOmega - OMEGA_REALISTIC) < 0.04);

  m.isPowered = false;
  for (let i = 0; i < 240; i++) m.step(1 / 60); // 4s coast-down
  assert.equal(m.normSpeed, 0);
  assert.ok(m.isSettled);
});

test('Slow 6 RPM scratch uses physical 33 1/3 reference with smooth soft clamp', () => {
  const m = new PlatterMotor();
  m.setPreset('ambient');
  m.isPowered = true;
  for (let i = 0; i < 120; i++) m.step(1 / 60);

  m.beginTouch();
  m.setHandVelocity(18.0); // very fast flick in 6 RPM ambient mode
  assert.ok(m.audioSpeedRatio > 0 && m.audioSpeedRatio <= 3.25, `unclamped scratch: ${m.audioSpeedRatio}`);
  m.setHandVelocity(-18.0);
  assert.ok(m.audioSpeedRatio < 0 && m.audioSpeedRatio >= -3.25, `unclamped reverse: ${m.audioSpeedRatio}`);
  m.endTouch();
});

test('Gimbal-to-platter breathing gap >= 14px equivalent at 512px', () => {
  const gapNdc = Math.hypot(PIVOT_X, PIVOT_Y) - GIMBAL_R - PLATTER_OUTER;
  const gapPx512 = gapNdc * 256;
  assert.ok(gapNdc >= 0.055 && gapPx512 >= 14, `breathing gap too tight: ${gapPx512.toFixed(1)}px`);
});

test('std140 uniform block is 128-byte aligned Float32Array(32) with zero reallocation', () => {
  const u = new VinylUniformBlock();
  const ref = u.data;
  assert.equal(ref.length, 32);
  assert.equal(ref.byteLength, 128);
  u.theta = 1.25;
  u.setTrackBands([0.1, 0.3, 0.5, 0.7]);
  assert.equal(u.data, ref);
  assert.equal(u.data[0], 1.25);
  assert.ok(Math.abs(u.data[20] - 0.1) < 1e-6);
  assert.ok(Math.abs(u.data[23] - 0.7) < 1e-6);
});

test('VirtualGravity energy gate decays cleanly to FBO sleep', () => {
  const g = new VirtualGravity();
  g.injectShake(1.2, -0.8);
  assert.ok(g.shouldStepFluid);
  for (let i = 0; i < 600; i++) g.step(1 / 60, OMEGA_REALISTIC); // 10s steady
  assert.equal(g.shouldStepFluid, false);
  assert.equal(g.energy, 0);
});

test('VirtualGravity isTiltSettled sleeps quickly for non-liquid finishes', () => {
  const g = new VirtualGravity();
  assert.equal(g.isTiltSettled, true);
  g.setParallax(0.5, -0.35);
  g.step(1 / 60, 0);
  assert.equal(g.isTiltSettled, false);
  for (let i = 0; i < 150; i++) g.step(1 / 60, 0); // 2.5s
  assert.equal(g.isTiltSettled, true);
  assert.equal(g.shouldStepFluid, true); // fluid energy still decaying (~6s)
});

test('shouldSkipFrame caps high60 (~60fps) and balanced30 (~30fps) on 240Hz displays', () => {
  const simulate = (tier: 'high60' | 'balanced30'): { draws: number; dtSumSec: number } => {
    let lastDrawMs = 0;
    let draws = 0;
    let dtSumSec = 0;
    for (let i = 0; i < 240; i++) {
      const nowMs = 1000 + i * (1000 / 240);
      if (shouldSkipFrame(tier, nowMs, lastDrawMs)) continue;
      if (lastDrawMs > 0) {
        dtSumSec += (nowMs - lastDrawMs) / 1000;
      }
      lastDrawMs = nowMs;
      draws++;
    }
    return { draws, dtSumSec };
  };
  const s60 = simulate('high60');
  const s30 = simulate('balanced30');
  assert.ok(s60.draws >= 58 && s60.draws <= 63, `high60 drew ${s60.draws} times in 1s @ 240Hz`);
  assert.ok(s30.draws >= 29 && s30.draws <= 32, `balanced30 drew ${s30.draws} times in 1s @ 240Hz`);
  assert.ok(s60.dtSumSec >= 0.95 && s60.dtSumSec <= 1.05, `high60 dtSum=${s60.dtSumSec}`);
  assert.ok(s30.dtSumSec >= 0.95 && s30.dtSumSec <= 1.05, `balanced30 dtSum=${s30.dtSumSec}`);
  assert.equal(shouldSkipFrame('eco_css', 2000, 0), true);
});

test('VinylAudioEngine never instantiates AudioContext when muted/uninitialized', () => {
  const prev = (globalThis as Record<string, unknown>).AudioContext;
  let constructed = 0;
  (globalThis as Record<string, unknown>).AudioContext = class {
    constructor() {
      constructed++;
    }
  };
  try {
    const engine = new VinylAudioEngine();
    engine.setVolume(0);
    engine.setCrackle(0.38, false);
    engine.setVelocity(1.0);
    engine.setNeedleDown(true);
    engine.seek(0.25);
    assert.equal(constructed, 0, 'AudioContext must not be instantiated before explicit unmute/init');
    engine.dispose();
  } finally {
    if (prev === undefined) {
      delete (globalThis as Record<string, unknown>).AudioContext;
    } else {
      (globalThis as Record<string, unknown>).AudioContext = prev;
    }
  }
});
