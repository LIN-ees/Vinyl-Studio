/**
 * Perceptual OKLab color math & deterministic chroma-weighted K-Means++ palette extractor.
 * Based on Björn Ottosson's OKLab specification (2020).
 */

import type { RGBTuple, VinylPalette } from '../state.ts';

export type OKLab = [number, number, number];

function clamp01(x: number): number {
  return x < 0 ? 0 : x > 1 ? 1 : x;
}

export function srgbToLinear(c: number): number {
  const x = clamp01(c);
  return x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
}

export function linearToSrgb(c: number): number {
  const x = clamp01(c);
  return x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;
}

export function rgbToOklab(r: number, g: number, b: number): OKLab {
  const lr = srgbToLinear(r);
  const lg = srgbToLinear(g);
  const lb = srgbToLinear(b);

  const l = 0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb;
  const m = 0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb;
  const s = 0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb;

  const l_ = Math.cbrt(l);
  const m_ = Math.cbrt(m);
  const s_ = Math.cbrt(s);

  return [
    0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
    1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
    0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
  ];
}

export function oklabToRgb(L: number, a: number, b: number): RGBTuple {
  const l_ = L + 0.3963377774 * a + 0.2158037573 * b;
  const m_ = L - 0.1055613458 * a - 0.0638541728 * b;
  const s_ = L - 0.0894841775 * a - 1.2914855480 * b;

  const l = l_ * l_ * l_;
  const m = m_ * m_ * m_;
  const s = s_ * s_ * s_;

  const lr = +4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
  const lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
  const lb = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;

  return [linearToSrgb(lr), linearToSrgb(lg), linearToSrgb(lb)];
}

function oklabChroma(lab: OKLab): number {
  return Math.hypot(lab[1], lab[2]);
}

function oklabHue(lab: OKLab): number {
  return Math.atan2(lab[2], lab[1]);
}

function hueDiffDeg(h1: number, h2: number): number {
  let d = Math.abs(h1 - h2);
  if (d > Math.PI) d = 2 * Math.PI - d;
  return (d * 180) / Math.PI;
}

function clampLabToRole(lab: OKLab, minL: number, maxL: number, maxC: number): OKLab {
  const L = Math.max(minL, Math.min(maxL, lab[0]));
  const c = oklabChroma(lab);
  if (c > maxC && c > 1e-6) {
    const scale = maxC / c;
    return [L, lab[1] * scale, lab[2] * scale];
  }
  return [L, lab[1], lab[2]];
}

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

interface Sample {
  L: number;
  a: number;
  b: number;
  w: number;
}

/**
 * Extract 3 curated vinyl color roles from RGBA image pixels.
 * Downsamples cleanly via stride to <= 64x64 and runs deterministic chroma-weighted K-Means++.
 */
export function extractVinylPalette(
  rgba: Uint8ClampedArray | Uint8Array,
  width: number,
  height: number,
): VinylPalette {
  const stepX = Math.max(1, Math.floor(width / 64));
  const stepY = Math.max(1, Math.floor(height / 64));
  const filtered: Sample[] = [];
  const allSamples: Sample[] = [];

  for (let y = 0; y < height; y += stepY) {
    for (let x = 0; x < width; x += stepX) {
      const idx = (y * width + x) * 4;
      const alpha = rgba[idx + 3];
      if (alpha < 128) continue;
      const lab = rgbToOklab(rgba[idx] / 255, rgba[idx + 1] / 255, rgba[idx + 2] / 255);
      const chroma = Math.hypot(lab[1], lab[2]);
      const sample: Sample = { L: lab[0], a: lab[1], b: lab[2], w: 0.22 + chroma * 3.8 };
      allSamples.push(sample);
      if (lab[0] >= 0.08 && lab[0] <= 0.96) {
        filtered.push(sample);
      }
    }
  }

  const samples = filtered.length >= 16 ? filtered : allSamples;
  if (samples.length === 0) {
    return {
      baseTint: [0.15, 0.14, 0.16],
      swirlAccent: [0.72, 0.45, 0.32],
      rimHighlight: [0.92, 0.84, 0.72],
    };
  }

  const k = Math.min(5, samples.length);
  const rng = mulberry32(0x517cc1b7);
  const centers: OKLab[] = [];

  // Weighted K-Means++ initialization (deterministic)
  let totalW = 0;
  for (let i = 0; i < samples.length; i++) totalW += samples[i].w;
  let pick = rng() * totalW;
  let first = 0;
  for (let i = 0; i < samples.length; i++) {
    pick -= samples[i].w;
    if (pick <= 0) {
      first = i;
      break;
    }
  }
  centers.push([samples[first].L, samples[first].a, samples[first].b]);

  const d2 = new Float64Array(samples.length);
  for (let ci = 1; ci < k; ci++) {
    let sum = 0;
    for (let i = 0; i < samples.length; i++) {
      const s = samples[i];
      let best = Infinity;
      for (let j = 0; j < centers.length; j++) {
        const c = centers[j];
        const dl = s.L - c[0];
        const da = s.a - c[1];
        const db = s.b - c[2];
        const dist = dl * dl + da * da + db * db;
        if (dist < best) best = dist;
      }
      d2[i] = best * s.w;
      sum += d2[i];
    }
    let chosen = ci % samples.length;
    if (sum > 1e-12) {
      let r = rng() * sum;
      for (let i = 0; i < samples.length; i++) {
        r -= d2[i];
        if (r <= 0) {
          chosen = i;
          break;
        }
      }
    }
    centers.push([samples[chosen].L, samples[chosen].a, samples[chosen].b]);
  }

  const sumsL = new Float64Array(k);
  const sumsA = new Float64Array(k);
  const sumsB = new Float64Array(k);
  const sumsW = new Float64Array(k);

  for (let iter = 0; iter < 10; iter++) {
    sumsL.fill(0);
    sumsA.fill(0);
    sumsB.fill(0);
    sumsW.fill(0);

    for (let i = 0; i < samples.length; i++) {
      const s = samples[i];
      let bestIdx = 0;
      let bestDist = Infinity;
      for (let j = 0; j < k; j++) {
        const c = centers[j];
        const dl = s.L - c[0];
        const da = s.a - c[1];
        const db = s.b - c[2];
        const dist = dl * dl + da * da + db * db;
        if (dist < bestDist) {
          bestDist = dist;
          bestIdx = j;
        }
      }
      sumsL[bestIdx] += s.L * s.w;
      sumsA[bestIdx] += s.a * s.w;
      sumsB[bestIdx] += s.b * s.w;
      sumsW[bestIdx] += s.w;
    }

    for (let j = 0; j < k; j++) {
      if (sumsW[j] > 1e-9) {
        centers[j][0] = sumsL[j] / sumsW[j];
        centers[j][1] = sumsA[j] / sumsW[j];
        centers[j][2] = sumsB[j] / sumsW[j];
      }
    }
  }

  const ranked = centers
    .map((lab, idx) => ({ lab, weight: sumsW[idx], chroma: oklabChroma(lab), hue: oklabHue(lab) }))
    .filter((c) => c.weight > 0)
    .sort((a, b) => b.weight * (0.65 + b.chroma * 4.0) - a.weight * (0.65 + a.chroma * 4.0));

  const primary = ranked[0] ?? { lab: [0.28, 0.02, -0.02] as OKLab, weight: 1, chroma: 0.028, hue: 0 };
  const baseLab = clampLabToRole(primary.lab, 0.24, 0.62, 0.16);

  // Accent must be hue-separated >= 35 deg with richer chroma; fallback to tasteful warm/cool complement
  let accentCandidate = ranked.find(
    (c, i) => i > 0 && hueDiffDeg(c.hue, primary.hue) >= 35 && c.chroma >= 0.045,
  );
  let accentLab: OKLab;
  if (accentCandidate) {
    accentLab = clampLabToRole(accentCandidate.lab, 0.50, 0.78, 0.22);
    // Lift dull accent slightly
    const ac = oklabChroma(accentLab);
    if (ac < 0.09 && ac > 1e-5) {
      const s = 0.095 / ac;
      accentLab = [accentLab[0], accentLab[1] * s, accentLab[2] * s];
    }
  } else {
    const compHue = primary.hue + (2.356); // ~135 deg tasteful analog/split complement
    const cVal = Math.max(0.08, Math.min(0.16, primary.chroma * 1.4 + 0.05));
    accentLab = [0.64, Math.cos(compHue) * cVal, Math.sin(compHue) * cVal];
  }

  // Rim highlight: luminous, gently tinted by accent hue
  const rimHue = oklabHue(accentLab);
  const rimChroma = Math.min(0.075, Math.max(0.028, oklabChroma(accentLab) * 0.42));
  const rimLab: OKLab = [0.87, Math.cos(rimHue) * rimChroma, Math.sin(rimHue) * rimChroma];

  return {
    baseTint: oklabToRgb(baseLab[0], baseLab[1], baseLab[2]),
    swirlAccent: oklabToRgb(accentLab[0], accentLab[1], accentLab[2]),
    rimHighlight: oklabToRgb(rimLab[0], rimLab[1], rimLab[2]),
  };
}
