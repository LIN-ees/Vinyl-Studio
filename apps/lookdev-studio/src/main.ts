import {
  angleForProgress,
  extractVinylPalette,
  VinylTurntable,
  type PerfTier,
  type VinylFinish,
  type VinylPalette,
  type VisualSpeedPreset,
} from '@vinyl-studio/core';

import { DEMO_ALBUMS, renderAlbumCover, type DemoAlbum } from './albums.ts';

declare global {
  interface Window {
    __VINYL_BENCH__?: {
      getGpuInfo: () => { vendor: string; renderer: string; hasTimerQuery: boolean };
      runMode: (opts: {
        finish: VinylFinish;
        size: number;
        albumId?: string;
        hasPlinth?: boolean;
        visualOmega?: number;
        fluidActive?: boolean;
        eco?: boolean;
        idle?: boolean;
        frames?: number;
        warmup?: number;
        theta?: number;
        armProgress?: number;
        liftHeight?: number;
        tiltX?: number;
        tiltY?: number;
        capture?: boolean;
      }) => Promise<Record<string, unknown>>;
      capturePng: () => string;
    };
  }
}

const isBench = new URLSearchParams(window.location.search).has('bench');
if (isBench) {
  document.body.classList.add('bench-mode');
}

const canvas = document.getElementById('vinyl-canvas') as HTMLCanvasElement;
const ecoImg = document.getElementById('eco-img') as HTMLImageElement;
const holder = document.getElementById('canvas-holder') as HTMLDivElement;

const turntable = new VinylTurntable(canvas);

function rgbCss(rgb: [number, number, number]): string {
  return `rgb(${Math.round(rgb[0] * 255)}, ${Math.round(rgb[1] * 255)}, ${Math.round(rgb[2] * 255)})`;
}

const swatchStrip = document.getElementById('swatch-strip')!;
function renderSwatches(palette: VinylPalette): void {
  swatchStrip.innerHTML = '';
  for (const c of [palette.baseTint, palette.swirlAccent, palette.rimHighlight]) {
    const el = document.createElement('span');
    el.className = 'swatch';
    el.style.background = rgbCss(c);
    swatchStrip.appendChild(el);
  }
}

function resizeCanvas(): void {
  if (isBench) return;
  const r = holder.getBoundingClientRect();
  turntable.renderer.resize(r.width, r.height, window.devicePixelRatio || 1);
}

const trackTitle = document.getElementById('track-title')!;
const trackSub = document.getElementById('track-sub')!;
const albumGroup = document.getElementById('album-group')!;
let activeAlbumId = DEMO_ALBUMS[0].id;
let customTrackLabel: string | null = null;

function selectAlbum(album: DemoAlbum, applyFinish = true, crossfade = true): void {
  activeAlbumId = album.id;
  const cover = renderAlbumCover(album, 512);
  turntable.renderer.setTrackBands(album.bands, false);
  const palette = turntable.applyCoverCanvas(cover, crossfade);
  renderSwatches(palette);
  if (applyFinish) {
    turntable.setFinish(album.defaultFinish);
    syncFinishButtons(album.defaultFinish);
  }
  trackTitle.textContent = album.title;
  trackSub.textContent = customTrackLabel
    ? `${album.catalog} · ${customTrackLabel}`
    : `${album.catalog} · ${album.artist} · Built-in Rhodes Loop`;

  albumGroup.querySelectorAll('.album-chip').forEach((btn) => {
    btn.classList.toggle('active', (btn as HTMLElement).dataset.id === album.id);
  });
}

// Populate curated album chips
for (const album of DEMO_ALBUMS) {
  const thumb = renderAlbumCover(album, 64);
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'album-chip';
  btn.dataset.id = album.id;
  btn.title = `${album.title} — ${album.artist}`;
  const img = document.createElement('img');
  img.src = thumb.toDataURL('image/png');
  img.style.width = '100%';
  img.style.height = '100%';
  img.style.display = 'block';
  btn.appendChild(img);
  btn.addEventListener('click', () => selectAlbum(album, true, true));
  albumGroup.appendChild(btn);
}

// Finish controls
const finishBtns = Array.from(document.querySelectorAll('#finish-group .btn')) as HTMLButtonElement[];
function syncFinishButtons(finish: VinylFinish): void {
  for (const b of finishBtns) {
    b.classList.toggle('active', b.dataset.finish === finish);
  }
}
for (const b of finishBtns) {
  b.addEventListener('click', () => {
    const f = b.dataset.finish as VinylFinish;
    turntable.setFinish(f);
    syncFinishButtons(f);
  });
}

// Transport controls & Dieter Rams 3-tier visual speed capsule (audio stays 1.0x!)
const btnPlay = document.getElementById('btn-play') as HTMLButtonElement;
const speedBtns = Array.from(document.querySelectorAll('#speed-group .speed-btn')) as HTMLButtonElement[];
const btnShake = document.getElementById('btn-shake') as HTMLButtonElement;
const powerLed = document.getElementById('power-led')!;
const crackleRange = document.getElementById('crackle-range') as HTMLInputElement;
const btnHifi = document.getElementById('btn-hifi') as HTMLButtonElement;

function syncSpeedButtons(preset: VisualSpeedPreset): void {
  for (const b of speedBtns) {
    const active = b.dataset.preset === preset;
    b.classList.toggle('active', active);
    let led = b.querySelector('.speed-led') as HTMLElement | null;
    if (active && !led) {
      led = document.createElement('span');
      led.className = 'speed-led';
      b.prepend(led);
    }
  }
}

btnPlay.addEventListener('click', () => void turntable.togglePlay());
for (const b of speedBtns) {
  b.addEventListener('click', () => {
    const p = b.dataset.preset as VisualSpeedPreset;
    turntable.setSpeedPreset(p);
    syncSpeedButtons(p);
  });
}
btnShake.addEventListener('click', () => turntable.shake());

let hifiBypass = false;
crackleRange.addEventListener('input', () => {
  turntable.setCrackle(parseFloat(crackleRange.value), hifiBypass);
});
btnHifi.addEventListener('click', () => {
  hifiBypass = !hifiBypass;
  btnHifi.classList.toggle('active', hifiBypass);
  turntable.setCrackle(parseFloat(crackleRange.value), hifiBypass);
});

// Skins, backdrop & performance tier
const plinthSelect = document.getElementById('plinth-select') as HTMLSelectElement;
const backdropSelect = document.getElementById('backdrop-select') as HTMLSelectElement;
const tierSelect = document.getElementById('tier-select') as HTMLSelectElement;

plinthSelect.addEventListener('change', () => {
  document.body.dataset.plinth = plinthSelect.value;
  turntable.setHasPlinth(plinthSelect.value !== 'naked');
});
backdropSelect.addEventListener('change', () => {
  document.body.dataset.backdrop = backdropSelect.value;
});
tierSelect.addEventListener('change', () => {
  turntable.setPerfTier(tierSelect.value as PerfTier);
});

turntable.onEcoSnapshot = (dataUrl, spinning, periodSec) => {
  ecoImg.style.setProperty('--eco-period', `${periodSec}s`);
  if (dataUrl) {
    ecoImg.src = dataUrl;
    ecoImg.classList.add('active');
    ecoImg.classList.toggle('spinning', spinning);
    canvas.style.display = 'none';
  } else {
    ecoImg.classList.remove('active', 'spinning');
    canvas.style.display = 'block';
  }
};

// Live telemetry pill & drawer
const telemetryToggle = document.getElementById('telemetry-toggle')!;
const telemetryDrawer = document.getElementById('telemetry-drawer')!;
const telemetrySummary = document.getElementById('telemetry-summary')!;
const fluidDot = document.getElementById('fluid-dot')!;
telemetryToggle.addEventListener('click', () => telemetryDrawer.classList.toggle('hidden'));

const tRenderer = document.getElementById('t-renderer')!;
const tGpu = document.getElementById('t-gpu')!;
const tBake = document.getElementById('t-bake')!;
const tDraws = document.getElementById('t-draws')!;
const tFluid = document.getElementById('t-fluid')!;
const tArm = document.getElementById('t-arm')!;
const tFps = document.getElementById('t-fps')!;

turntable.onStateChange = (snap) => {
  btnPlay.textContent = snap.isPlaying ? '⏸ Pause' : '▶ Play';
  powerLed.classList.toggle('on', snap.isPlaying);
  syncSpeedButtons(snap.speedPreset);
  syncFinishButtons(snap.finish);
  if (snap.perfTier === 'eco_css') {
    ecoImg.classList.toggle('spinning', snap.isPlaying);
  }

  const tel = snap.telemetry;
  if (snap.perfTier === 'eco_css') {
    telemetrySummary.textContent = 'ECO · 0 µs · 0 draws';
    fluidDot.classList.add('sleep');
    tGpu.textContent = '0 µs (CSS compositor)';
    tDraws.textContent = '0';
    tFps.textContent = 'SLEEP (0)';
  } else if (snap.isIdle) {
    telemetrySummary.textContent = 'IDLE · 0 µs · 0 draws';
    fluidDot.classList.add('sleep');
    tGpu.textContent = '0 µs (rAF sleeping)';
    tDraws.textContent = '0';
    tFps.textContent = 'SLEEP (0)';
  } else {
    const gpuText = tel.gpuUsLast > 0 ? `${Math.round(tel.gpuUsLast)} µs` : '—';
    telemetrySummary.textContent = `GPU ${gpuText} · ${tel.drawCallsLastFrame} draws`;
    fluidDot.classList.toggle('sleep', !tel.fluidActive);
    tGpu.textContent = tel.hasTimerQuery
      ? `${tel.gpuUsLast.toFixed(1)} µs (avg ${tel.gpuUsMean.toFixed(1)} µs)`
      : 'Timer query unavailable';
    tDraws.textContent = String(tel.drawCallsLastFrame);
    tFps.textContent = snap.fps > 0 ? String(snap.fps) : 'SLEEP (0)';
  }

  tRenderer.textContent = tel.renderer;
  tBake.textContent = `${tel.bakeMsLast.toFixed(2)} ms`;
  tFluid.textContent =
    snap.finish !== 'liquid' ? 'OFF' : tel.fluidActive ? 'LIVE (160²)' : 'SLEEP (0 draws)';
  tArm.textContent = snap.armState;
};

// Drag & drop local audio / cover art
async function handleFiles(files: FileList | null): Promise<void> {
  if (!files) return;
  for (const file of Array.from(files)) {
    if (file.type.startsWith('image/')) {
      const bmp = await createImageBitmap(file, { resizeWidth: 512, resizeHeight: 512 });
      const off = document.createElement('canvas');
      off.width = 512;
      off.height = 512;
      off.getContext('2d')!.drawImage(bmp, 0, 0, 512, 512);
      bmp.close();
      const palette = turntable.applyCoverCanvas(off, true);
      renderSwatches(palette);
      trackTitle.textContent = file.name.replace(/\.[^.]+$/, '');
    } else if (file.type.startsWith('audio/')) {
      const info = await turntable.audio.loadAudioFile(file);
      customTrackLabel = `${info.name} (${info.durationSec.toFixed(0)}s)`;
      trackSub.textContent = customTrackLabel;
      if (!turntable.motor.isPowered) {
        void turntable.togglePlay();
      }
    }
  }
}

const dropOverlay = document.getElementById('drop-overlay')!;
const fileInput = document.getElementById('file-input') as HTMLInputElement;
fileInput.addEventListener('change', () => void handleFiles(fileInput.files));

let dragDepth = 0;
window.addEventListener('dragenter', (e) => {
  e.preventDefault();
  dragDepth++;
  dropOverlay.classList.add('show');
});
window.addEventListener('dragover', (e) => e.preventDefault());
window.addEventListener('dragleave', () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) dropOverlay.classList.remove('show');
});
window.addEventListener('drop', (e) => {
  e.preventDefault();
  dragDepth = 0;
  dropOverlay.classList.remove('show');
  void handleFiles(e.dataTransfer?.files ?? null);
});

// Keyboard shortcuts
window.addEventListener('keydown', (e) => {
  if (isBench || e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return;
  if (e.code === 'Space') {
    e.preventDefault();
    void turntable.togglePlay();
  } else if (e.key === '1') {
    turntable.setFinish('classic');
  } else if (e.key === '2') {
    turntable.setFinish('liquid');
  } else if (e.key === '3') {
    turntable.setFinish('holo_glitter');
  } else if (e.key === '4') {
    turntable.setFinish('pearl');
  } else if (e.key.toLowerCase() === 's') {
    turntable.shake();
  }
});

// Initial setup
let currentBenchAlbumId = '';
function loadBenchAlbum(albumId: string): void {
  if (currentBenchAlbumId === albumId) return;
  const album = DEMO_ALBUMS.find((a) => a.id === albumId) ?? DEMO_ALBUMS[0];
  currentBenchAlbumId = album.id;
  const cover = renderAlbumCover(album, 512);
  turntable.renderer.setTrackBands(album.bands, false);
  const ctx = cover.getContext('2d')!;
  const img = ctx.getImageData(0, 0, cover.width, cover.height);
  const palette = extractVinylPalette(img.data, cover.width, cover.height);
  turntable.renderer.setCoverSource(cover);
  turntable.renderer.setPalette(palette, false, false);
}

if (!isBench) {
  resizeCanvas();
  window.addEventListener('resize', resizeCanvas);
  turntable.setHasPlinth(plinthSelect.value !== 'naked');
  selectAlbum(DEMO_ALBUMS[3], true, false); // Start on PRISM VS-004 showcase
} else {
  turntable.setFrozenForBench(true);
  loadBenchAlbum(DEMO_ALBUMS[0].id);
  turntable.renderer.bakeStatic(false);
  turntable.renderer.initFluid(24);
}

// Keep unused-var check satisfied for activeAlbumId
void activeAlbumId;

// Expose production renderer strictly for automated Cut 1 empirical hardware verification
function quantile(sorted: number[], q: number): number {
  if (sorted.length === 0) return 0;
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.floor((sorted.length - 1) * q)));
  return sorted[idx];
}

window.__VINYL_BENCH__ = {
  getGpuInfo() {
    const t = turntable.renderer.getTelemetry();
    return { vendor: t.vendor, renderer: t.renderer, hasTimerQuery: t.hasTimerQuery };
  },
  async runMode(opts) {
    const r = turntable.renderer;
    r.resize(opts.size, opts.size, 1);
    canvas.style.width = `${opts.size}px`;
    canvas.style.height = `${opts.size}px`;
    if (opts.albumId) {
      loadBenchAlbum(opts.albumId);
    }
    r.uniforms.hasPlinth = opts.hasPlinth ? 1 : 0;
    r.setFinish(opts.finish, false);
    r.uniforms.theta = opts.theta ?? 0.42;
    r.uniforms.omega = opts.idle ? 0 : (opts.visualOmega ?? 0.6283185);
    r.uniforms.armAngle = angleForProgress(opts.armProgress ?? 0.34);
    r.uniforms.liftHeight = opts.liftHeight ?? 0.0;
    r.uniforms.tiltX = opts.tiltX ?? 0.0;
    r.uniforms.tiltY = opts.tiltY ?? 0.0;
    r.uniforms.time = 1.25;
    r.uniforms.crossfadeMix = 0;
    r.uniforms.fluidEnergy = opts.fluidActive ? 0.92 : 0.0;
    r.setForceFluidStep(Boolean(opts.fluidActive));

    if (opts.idle || opts.eco) {
      r.renderFrame(performance.now());
      const tel = r.getTelemetry();
      return {
        finish: opts.finish,
        size: opts.size,
        mode: opts.idle ? 'idle_paused' : 'eco_css',
        drawCallsPerFrame: 0,
        gpuUsMean: 0,
        gpuUsP50: 0,
        gpuUsP95: 0,
        gpuUsP99: 0,
        validQueries: 0,
        disjointCount: 0,
        vendor: tel.vendor,
        renderer: tel.renderer,
        hasTimerQuery: tel.hasTimerQuery,
        bakeMs: Number(tel.bakeMsLast.toFixed(2)),
      };
    }

    const warmup = opts.warmup ?? 24;
    const target = opts.frames ?? 300;
    r.resetTelemetry(false);

    for (let i = 0; i < warmup; i++) {
      await new Promise<void>((res) => requestAnimationFrame(() => res()));
      r.uniforms.theta += 0.058;
      r.uniforms.time += 1 / 60;
      r.renderFrame(performance.now());
    }

    r.resetTelemetry(true);
    let lastDraws = 0;
    let submitted = 0;
    const maxIters = target + 80;
    while (r.getTelemetry().validQueries < target && submitted < maxIters) {
      await new Promise<void>((res) => requestAnimationFrame(() => res()));
      r.uniforms.theta += 0.058;
      r.uniforms.time += 1 / 60;
      lastDraws = r.renderFrame(performance.now());
      submitted++;
    }
    // Drain in-flight timer queries
    for (let i = 0; i < 12; i++) {
      await new Promise<void>((res) => requestAnimationFrame(() => res()));
      r.pollQueries();
    }

    // Render one deterministic hero pose and capture synchronously (preserveDrawingBuffer: false)
    r.uniforms.theta = opts.theta ?? 0.42;
    r.uniforms.omega = opts.idle ? 0 : (opts.visualOmega ?? 0.6283185);
    r.uniforms.armAngle = angleForProgress(opts.armProgress ?? 0.34);
    r.uniforms.liftHeight = opts.liftHeight ?? 0.0;
    r.uniforms.tiltX = opts.tiltX ?? 0.0;
    r.uniforms.tiltY = opts.tiltY ?? 0.0;
    r.renderFrame(performance.now());
    const dataUrl = opts.capture ? r.captureDataUrl() : undefined;

    const samples = r.getGpuSamplesCopy().slice(0, target).sort((a, b) => a - b);
    const mean = samples.length ? samples.reduce((a, b) => a + b, 0) / samples.length : 0;
    const tel = r.getTelemetry();
    return {
      finish: opts.finish,
      size: opts.size,
      fluidActive: Boolean(opts.fluidActive),
      drawCallsPerFrame: lastDraws,
      gpuUsMean: Number(mean.toFixed(2)),
      gpuUsP50: Number(quantile(samples, 0.5).toFixed(2)),
      gpuUsP95: Number(quantile(samples, 0.95).toFixed(2)),
      gpuUsP99: Number(quantile(samples, 0.99).toFixed(2)),
      validQueries: samples.length,
      disjointCount: tel.disjointCount,
      vendor: tel.vendor,
      renderer: tel.renderer,
      hasTimerQuery: tel.hasTimerQuery,
      bakeMs: Number(tel.bakeMsLast.toFixed(2)),
      dataUrl,
    };
  },
  capturePng() {
    return turntable.renderer.captureDataUrl();
  },
};
