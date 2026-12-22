/**
 * Web Audio host for the Hermite varispeed + procedural vinyl foley AudioWorklet.
 * Includes a warm procedural 24s stereo lo-fi Rhodes chord track so users can test
 * needle drop, brake, and reverse scratch immediately without external audio files.
 */

import { VINYL_WORKLET_CODE } from './workletCode.ts';

export class VinylAudioEngine {
  private ctx: AudioContext | null = null;
  private node: AudioWorkletNode | null = null;
  private gainNode: GainNode | null = null;
  private initPromise: Promise<void> | null = null;
  private progress = 0;
  private crackleLevel = 0.38;
  private volume = 0.85;
  private hifiBypass = false;
  private hasCustomTrack = false;
  private pendingTrack: { left: Float32Array; right: Float32Array; sampleRate: number } | null = null;

  public onProgress?: (progress: number) => void;

  async ensureInitialized(): Promise<void> {
    if (this.node) {
      if (this.ctx && this.ctx.state === 'suspended') {
        await this.ctx.resume();
      }
      return;
    }
    if (this.initPromise) return this.initPromise;

    this.initPromise = (async () => {
      const ctx = new AudioContext({ latencyHint: 'interactive' });
      const blob = new Blob([VINYL_WORKLET_CODE], { type: 'application/javascript' });
      const url = URL.createObjectURL(blob);
      try {
        await ctx.audioWorklet.addModule(url);
      } finally {
        URL.revokeObjectURL(url);
      }

      const node = new AudioWorkletNode(ctx, 'vinyl-processor', {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [2],
      });
      const gain = ctx.createGain();
      gain.gain.value = this.volume;
      node.connect(gain);
      gain.connect(ctx.destination);

      node.port.onmessage = (e) => {
        if (e.data?.type === 'pos' && typeof e.data.progress === 'number') {
          this.progress = e.data.progress;
          this.onProgress?.(this.progress);
        }
      };

      this.ctx = ctx;
      this.node = node;
      this.gainNode = gain;
      this.setCrackle(this.crackleLevel, this.hifiBypass);

      if (this.pendingTrack) {
        const t = this.pendingTrack;
        this.pendingTrack = null;
        this.postTrack(t.left, t.right, t.sampleRate);
      } else if (!this.hasCustomTrack) {
        const demo = synthesizeRhodesLoop(ctx.sampleRate, 20.0);
        this.postTrack(demo.left, demo.right, ctx.sampleRate);
      }

      if (ctx.state === 'suspended') {
        await ctx.resume();
      }
    })();

    return this.initPromise;
  }

  private postTrack(left: Float32Array, right: Float32Array, sampleRate: number): void {
    if (!this.node) {
      this.pendingTrack = { left, right, sampleRate };
      return;
    }
    this.node.port.postMessage(
      { type: 'load', left, right, sampleRate },
      [left.buffer, right.buffer],
    );
  }

  async loadAudioFile(file: File): Promise<{ durationSec: number; name: string }> {
    await this.ensureInitialized();
    const arr = await file.arrayBuffer();
    const decoded = await this.ctx!.decodeAudioData(arr);
    // Copy channels cleanly into transferable Float32Arrays
    const left = new Float32Array(decoded.getChannelData(0));
    const right =
      decoded.numberOfChannels > 1
        ? new Float32Array(decoded.getChannelData(1))
        : new Float32Array(left);
    this.hasCustomTrack = true;
    this.postTrack(left, right, decoded.sampleRate);
    this.seek(0);
    return { durationSec: decoded.duration, name: file.name };
  }

  setVelocity(speedRatio: number): void {
    this.node?.port.postMessage({ type: 'vel', value: speedRatio });
  }

  setNeedleDown(down: boolean): void {
    this.node?.port.postMessage({ type: 'needle', down });
  }

  seek(progress: number): void {
    const p = Math.max(0, Math.min(1, progress));
    this.progress = p;
    this.node?.port.postMessage({ type: 'seek', progress: p });
  }

  setCrackle(level: number, bypass: boolean): void {
    this.crackleLevel = Math.max(0, Math.min(1, level));
    this.hifiBypass = bypass;
    this.node?.port.postMessage({ type: 'crackle', level: this.crackleLevel, bypass });
  }

  setVolume(vol: number): void {
    this.volume = Math.max(0, Math.min(1, vol));
    if (this.gainNode) {
      this.gainNode.gain.value = this.volume;
    }
  }

  dispose(): void {
    this.node?.disconnect();
    this.gainNode?.disconnect();
    void this.ctx?.close();
    this.node = null;
    this.gainNode = null;
    this.ctx = null;
  }
}

/** Synthesize a lush stereo late-night lo-fi electric piano progression for instant playability. */
function synthesizeRhodesLoop(
  sampleRate: number,
  durationSec: number,
): { left: Float32Array; right: Float32Array } {
  const frames = Math.floor(sampleRate * durationSec);
  const left = new Float32Array(frames);
  const right = new Float32Array(frames);

  // Warm jazz-lo-fi chord progression (Dm9 -> G13 -> Cmaj9 -> A7alt)
  const chords = [
    [146.83, 220.0, 261.63, 329.63, 392.0],
    [196.0, 246.94, 293.66, 329.63, 440.0],
    [130.81, 196.0, 246.94, 293.66, 392.0],
    [110.0, 164.81, 196.0, 261.63, 311.13],
  ];
  const barFrames = Math.floor(frames / chords.length);
  const twoPi = Math.PI * 2;

  for (let c = 0; c < chords.length; c++) {
    const chord = chords[c];
    const start = c * barFrames;
    for (let i = 0; i < barFrames; i++) {
      const idx = start + i;
      if (idx >= frames) break;
      const t = i / sampleRate;
      const barT = i / barFrames;
      const env = Math.min(1, t / 0.04) * Math.exp(-t * 0.42) * (1 - Math.pow(barT, 12));
      // Subtle stereo autopan tremolo
      const tremL = 0.78 + 0.22 * Math.sin(twoPi * 2.15 * (idx / sampleRate));
      const tremR = 0.78 + 0.22 * Math.cos(twoPi * 2.15 * (idx / sampleRate));

      let sumL = 0;
      let sumR = 0;
      for (let k = 0; k < chord.length; k++) {
        const freq = chord[k];
        const phase = twoPi * freq * (idx / sampleRate);
        // Rhodes tine bell + warm fundamental
        const bell = Math.exp(-t * 3.8) * 0.22 * Math.sin(phase * 2.0 + k);
        const body = Math.sin(phase + Math.sin(phase * 0.5) * 0.14) + bell;
        const pan = (k / (chord.length - 1)) * 0.55 - 0.275;
        sumL += body * (0.5 - pan);
        sumR += body * (0.5 + pan);
      }

      // Gentle bass pulse on beats
      const bassPhase = twoPi * (chord[0] * 0.5) * (idx / sampleRate);
      const bassEnv = Math.min(1, t / 0.02) * Math.exp(-t * 0.9);
      const bass = Math.sin(bassPhase) * bassEnv * 0.24;

      left[idx] = Math.tanh((sumL * env * 0.21 * tremL + bass) * 1.15);
      right[idx] = Math.tanh((sumR * env * 0.21 * tremR + bass) * 1.15);
    }
  }
  return { left, right };
}
