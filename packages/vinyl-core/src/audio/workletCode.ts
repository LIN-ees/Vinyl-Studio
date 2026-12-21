/**
 * Zero-allocation AudioWorklet processor running the Bench-3 verified kernel:
 * - 4-point Catmull-Rom / Hermite cubic varispeed interpolation (smooth zero-crossing & reverse!)
 * - 1st-order smoothed playback velocity (tau = 8ms)
 * - Procedural vinyl foley: filtered pink floor, Poisson dust crackle, 33 1/3 RPM periodic ticks,
 *   plus resonant needle-drop thump & mechanical lift click.
 */

export const VINYL_WORKLET_CODE = `
class VinylProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.bufL = null;
    this.bufR = null;
    this.bufLen = 0;
    this.srcRate = sampleRate;
    this.playhead = 0;
    this.targetVel = 0;
    this.smoothVel = 0;
    this.crackleLevel = 0.35;
    this.hifiBypass = false;
    this.isNeedleDown = false;
    this.tauAlpha = 1.0 - Math.exp(-1.0 / (sampleRate * 0.008));

    // Foley synthesis state
    this.rng = 0x9e3779b9;
    this.pink0 = 0;
    this.pink1 = 0;
    this.pink2 = 0;
    this.revPhase = 0;
    this.tickEnv = 0;
    this.dropEnv = 0;
    this.dropPhase = 0;
    this.liftEnv = 0;
    this.dustA = 0.21;
    this.dustB = 0.73;
    this.reportCounter = 0;

    this.port.onmessage = (e) => {
      const m = e.data;
      if (m.type === 'load') {
        this.bufL = m.left;
        this.bufR = m.right;
        this.bufLen = m.left.length;
        this.srcRate = m.sampleRate || sampleRate;
        this.playhead = Math.min(this.playhead, Math.max(0, this.bufLen - 4));
      } else if (m.type === 'vel') {
        this.targetVel = m.value;
      } else if (m.type === 'seek') {
        if (this.bufLen > 4) {
          this.playhead = Math.max(2, Math.min(this.bufLen - 4, m.progress * (this.bufLen - 6)));
        }
      } else if (m.type === 'needle') {
        this.isNeedleDown = !!m.down;
        if (m.down) {
          this.dropEnv = 1.0;
          this.dropPhase = 0;
        } else {
          this.liftEnv = 1.0;
        }
      } else if (m.type === 'crackle') {
        this.crackleLevel = m.level;
        this.hifiBypass = !!m.bypass;
      }
    };
  }

  rand() {
    let x = this.rng;
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    this.rng = x >>> 0;
    return this.rng / 4294967296.0;
  }

  process(_inputs, outputs) {
    const out = outputs[0];
    if (!out || out.length === 0) return true;
    const outL = out[0];
    const outR = out.length > 1 ? out[1] : out[0];
    const frames = outL.length;
    const bufL = this.bufL;
    const bufR = this.bufR;
    const n = this.bufLen;
    const rateScale = this.srcRate / sampleRate;
    const revInc = 1.0 / (sampleRate * 1.8); // 33 1/3 RPM = 1.8s/rev
    const foleyGain = this.hifiBypass ? 0.0 : this.crackleLevel;

    for (let i = 0; i < frames; i++) {
      this.smoothVel += this.tauAlpha * (this.targetVel - this.smoothVel);
      let sL = 0.0;
      let sR = 0.0;

      if (this.isNeedleDown && n > 8) {
        const vel = this.smoothVel * rateScale;
        this.playhead += vel;
        if (this.playhead >= n - 4) this.playhead -= (n - 8);
        if (this.playhead < 2) this.playhead += (n - 8);

        const i1 = this.playhead | 0;
        const t = this.playhead - i1;

        // 4-point Catmull-Rom / Hermite cubic interpolation (L + R)
        const l0 = bufL[i1 - 1], l1 = bufL[i1], l2 = bufL[i1 + 1], l3 = bufL[i1 + 2];
        const la0 = -0.5 * l0 + 1.5 * l1 - 1.5 * l2 + 0.5 * l3;
        const la1 = l0 - 2.5 * l1 + 2.0 * l2 - 0.5 * l3;
        const la2 = -0.5 * l0 + 0.5 * l2;
        sL = ((la0 * t + la1) * t + la2) * t + l1;

        const r0 = bufR[i1 - 1], r1 = bufR[i1], r2 = bufR[i1 + 1], r3 = bufR[i1 + 2];
        const ra0 = -0.5 * r0 + 1.5 * r1 - 1.5 * r2 + 0.5 * r3;
        const ra1 = r0 - 2.5 * r1 + 2.0 * r2 - 0.5 * r3;
        const ra2 = -0.5 * r0 + 0.5 * r2;
        sR = ((ra0 * t + ra1) * t + ra2) * t + r1;

        // Gentle level fade when nearly stopped (prevents DC bias)
        const velFade = Math.min(1.0, Math.abs(this.smoothVel) * 4.5);
        sL *= velFade * 0.78;
        sR *= velFade * 0.78;
      }

      // Independent vinyl mechanical & surface foley bus
      if (foleyGain > 0.001) {
        let foley = 0.0;

        if (this.isNeedleDown && Math.abs(this.smoothVel) > 0.02) {
          const white = this.rand() * 2.0 - 1.0;
          this.pink0 = 0.996 * this.pink0 + white * 0.029;
          this.pink1 = 0.960 * this.pink1 + white * 0.052;
          this.pink2 = 0.760 * this.pink2 + white * 0.085;
          const surface = (this.pink0 + this.pink1 + this.pink2) * 0.0095;

          const u = this.rand();
          let pop = 0.0;
          if (u > 0.99935) pop = (this.rand() - 0.5) * 0.22;
          else if (u < 0.00018) pop = (this.rand() - 0.5) * 0.48;

          const prevPhase = this.revPhase;
          this.revPhase = (this.revPhase + revInc * this.smoothVel + 1.0) % 1.0;
          if (
            (prevPhase < this.dustA && this.revPhase >= this.dustA) ||
            (prevPhase < this.dustB && this.revPhase >= this.dustB)
          ) {
            this.tickEnv = 0.28 + this.rand() * 0.20;
          }
          this.tickEnv *= 0.986;
          foley += (surface + pop + this.tickEnv * white * 0.24) * foleyGain;
        }

        // One-shot warm needle-drop thump
        if (this.dropEnv > 0.0005) {
          this.dropPhase += (68.0 / sampleRate) * 6.2831853;
          const thump = Math.sin(this.dropPhase) * this.dropEnv * 0.36;
          const scrape = (this.rand() * 2.0 - 1.0) * this.dropEnv * this.dropEnv * 0.14;
          foley += (thump + scrape) * Math.max(0.35, foleyGain);
          this.dropEnv *= 0.9987;
        }

        // One-shot subtle mechanical lift click
        if (this.liftEnv > 0.0005) {
          const clk = (this.rand() * 2.0 - 1.0) * this.liftEnv * 0.12;
          foley += clk * Math.max(0.3, foleyGain);
          this.liftEnv *= 0.994;
        }

        sL += foley;
        sR += foley * 0.94;
      }

      outL[i] = sL;
      outR[i] = sR;
    }

    this.reportCounter++;
    if (this.reportCounter >= 8 && n > 8) {
      this.reportCounter = 0;
      this.port.postMessage({ type: 'pos', progress: this.playhead / (n - 6) });
    }
    return true;
  }
}

registerProcessor('vinyl-processor', VinylProcessor);
`;
