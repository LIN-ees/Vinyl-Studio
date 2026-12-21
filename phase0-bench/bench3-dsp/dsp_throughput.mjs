// Phase 0 Bench 3: Real-time 256-frame stereo Hermite varispeed + vinyl crackle/dust-tick DSP throughput
// Zero per-block heap allocation hot loop (AudioWorklet / Rust-equivalent architecture)
const SR = 44100;
const BLOCK = 256;
const BLOCKS = 10000;
const WIN_FRAMES = 8 * SR; // +-4s sliding window

const winL = new Float32Array(WIN_FRAMES);
const winR = new Float32Array(WIN_FRAMES);
for (let i = 0; i < WIN_FRAMES; i++) {
  const t = i / SR;
  winL[i] = 0.4 * Math.sin(6.2831853 * 220 * t) + 0.2 * Math.sin(6.2831853 * 440 * t);
  winR[i] = 0.4 * Math.sin(6.2831853 * 261.63 * t) + 0.2 * Math.sin(6.2831853 * 523.25 * t);
}

// Pre-allocated output buffers (zero GC churn inside real-time callback)
const outL = new Float32Array(BLOCK);
const outR = new Float32Array(BLOCK);

let playhead = 4 * SR;
let smoothVel = 1.0;
let pinkState = 0.0;
let rngState = 0x12345678;
let revPhase = 0.0;
const tauAlpha = 1.0 - Math.exp(-1.0 / (SR * 0.008));

function nextRand() {
  // xorshift32
  let x = rngState;
  x ^= x << 13;
  x ^= x >>> 17;
  x ^= x << 5;
  rngState = x >>> 0;
  return rngState / 4294967296.0;
}

function processBlock(targetVel) {
  const n = WIN_FRAMES;
  const revInc = 1.0 / (SR * 1.8); // 33 1/3 RPM = 1.8s per revolution
  for (let i = 0; i < BLOCK; i++) {
    smoothVel += tauAlpha * (targetVel - smoothVel);
    playhead += smoothVel;
    if (playhead >= n - 4) playhead -= (n - 8);
    if (playhead < 2) playhead += (n - 8);

    const i1 = playhead | 0;
    const t = playhead - i1;

    // Left 4-point Hermite
    const l0 = winL[i1 - 1], l1 = winL[i1], l2 = winL[i1 + 1], l3 = winL[i1 + 2];
    const la0 = -0.5 * l0 + 1.5 * l1 - 1.5 * l2 + 0.5 * l3;
    const la1 = l0 - 2.5 * l1 + 2.0 * l2 - 0.5 * l3;
    const la2 = -0.5 * l0 + 0.5 * l2;
    let sL = ((la0 * t + la1) * t + la2) * t + l1;

    // Right 4-point Hermite
    const r0 = winR[i1 - 1], r1 = winR[i1], r2 = winR[i1 + 1], r3 = winR[i1 + 2];
    const ra0 = -0.5 * r0 + 1.5 * r1 - 1.5 * r2 + 0.5 * r3;
    const ra1 = r0 - 2.5 * r1 + 2.0 * r2 - 0.5 * r3;
    const ra2 = -0.5 * r0 + 0.5 * r2;
    let sR = ((ra0 * t + ra1) * t + ra2) * t + r1;

    // Procedural vinyl noise floor (-54 dB) + Poisson crackle + cyclical dust tick at 0.37 & 0.81 rev
    const white = nextRand() * 2.0 - 1.0;
    pinkState = 0.985 * pinkState + 0.015 * white;
    let noise = pinkState * 0.002;
    if (nextRand() > 0.99965) noise += (nextRand() - 0.5) * 0.045;
    revPhase += revInc * Math.abs(smoothVel);
    if (revPhase >= 1.0) revPhase -= 1.0;
    if ((revPhase > 0.3700 && revPhase < 0.3703) || (revPhase > 0.8100 && revPhase < 0.8103)) {
      noise += 0.032;
    }
    outL[i] = sL + noise;
    outR[i] = sR + noise;
  }
}

// Warmup JIT
for (let b = 0; b < 500; b++) processBlock(b % 20 < 10 ? 1.0 : -0.8);

const timesUs = new Float64Array(BLOCKS);
const memBefore = process.memoryUsage().heapUsed;
for (let b = 0; b < BLOCKS; b++) {
  const tv = Math.sin(b * 0.04) * 1.4;
  const t0 = process.hrtime.bigint();
  processBlock(tv);
  const t1 = process.hrtime.bigint();
  timesUs[b] = Number(t1 - t0) / 1000.0;
}
const memAfter = process.memoryUsage().heapUsed;

const sorted = Array.from(timesUs).sort((a, b) => a - b);
const mean = sorted.reduce((a, b) => a + b, 0) / sorted.length;
const p = q => sorted[Math.min(sorted.length - 1, Math.floor(q * (sorted.length - 1)))];
const budgetUs = (BLOCK / SR) * 1e6;

console.log(JSON.stringify({
  blocks: BLOCKS,
  blockFrames: BLOCK,
  sampleRate: SR,
  budgetUs: Number(budgetUs.toFixed(1)),
  meanUs: Number(mean.toFixed(2)),
  p50Us: Number(p(0.50).toFixed(2)),
  p95Us: Number(p(0.95).toFixed(2)),
  p999Us: Number(p(0.999).toFixed(2)),
  realtimeHeadroomX: Number((budgetUs / p(0.999)).toFixed(1)),
  heapDeltaBytes: memAfter - memBefore,
  sinkCheck: Number((outL[0] + outR[BLOCK - 1]).toFixed(6)),
}));
