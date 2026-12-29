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
    __VINYL_WIDGET_INIT__?: {
      finish?: VinylFinish;
      plinth?: string;
      speedPreset?: VisualSpeedPreset;
      hosted?: boolean;
    };
    chrome?: {
      webview?: {
        postMessage: (msg: string) => void;
        addEventListener: (type: 'message', listener: (ev: { data: unknown }) => void) => void;
      };
    };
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

const PREFS_KEY = 'vinyl-studio:prefs:v1';
const VALID_FINISHES = new Set<VinylFinish>(['classic', 'liquid', 'holo_glitter', 'pearl']);
const VALID_PLINTHS = new Set(['naked', 'walnut', 'aluminum', 'acrylic']);
const VALID_BACKDROPS = new Set(['studio', 'paper']);
const VALID_SPEEDS = new Set<VisualSpeedPreset>(['ambient', 'gentle', 'realistic']);

interface StudioPrefs {
  albumId: string;
  finish: VinylFinish;
  plinth: string;
  backdrop: string;
  speedPreset: VisualSpeedPreset;
  volume: number;
  crackle: number;
  hifiBypass: boolean;
}

const DEFAULT_PREFS: StudioPrefs = {
  albumId: DEMO_ALBUMS[3].id,
  finish: DEMO_ALBUMS[3].defaultFinish,
  plinth: 'naked',
  backdrop: 'studio',
  speedPreset: 'ambient',
  volume: 0.85,
  crackle: 0.38,
  hifiBypass: false,
};

const isBench = new URLSearchParams(window.location.search).has('bench');
const isHostedStudio = Boolean(window.__VINYL_WIDGET_INIT__?.hosted);
let hostedMuted = isHostedStudio;
if (isBench) {
  document.body.classList.add('bench-mode');
}

function loadPrefs(): StudioPrefs {
  if (isBench) return { ...DEFAULT_PREFS };
  try {
    const raw = window.localStorage.getItem(PREFS_KEY);
    if (!raw) return { ...DEFAULT_PREFS };
    const parsed = JSON.parse(raw) as Partial<StudioPrefs>;
    const albumOk = DEMO_ALBUMS.some((a) => a.id === parsed.albumId);
    const vol = typeof parsed.volume === 'number' && Number.isFinite(parsed.volume)
      ? Math.max(0, Math.min(1, parsed.volume))
      : DEFAULT_PREFS.volume;
    const crackle = typeof parsed.crackle === 'number' && Number.isFinite(parsed.crackle)
      ? Math.max(0, Math.min(1, parsed.crackle))
      : DEFAULT_PREFS.crackle;
    const loaded: StudioPrefs = {
      albumId: albumOk ? parsed.albumId! : DEFAULT_PREFS.albumId,
      finish: parsed.finish && VALID_FINISHES.has(parsed.finish) ? parsed.finish : DEFAULT_PREFS.finish,
      plinth: parsed.plinth && VALID_PLINTHS.has(parsed.plinth) ? parsed.plinth : DEFAULT_PREFS.plinth,
      backdrop: parsed.backdrop && VALID_BACKDROPS.has(parsed.backdrop) ? parsed.backdrop : DEFAULT_PREFS.backdrop,
      speedPreset: parsed.speedPreset && VALID_SPEEDS.has(parsed.speedPreset) ? parsed.speedPreset : DEFAULT_PREFS.speedPreset,
      volume: vol,
      crackle,
      hifiBypass: typeof parsed.hifiBypass === 'boolean' ? parsed.hifiBypass : DEFAULT_PREFS.hifiBypass,
    };
    const init = window.__VINYL_WIDGET_INIT__;
    if (init) {
      if (init.finish && VALID_FINISHES.has(init.finish)) loaded.finish = init.finish;
      if (init.plinth && VALID_PLINTHS.has(init.plinth)) loaded.plinth = init.plinth;
      if (init.speedPreset && VALID_SPEEDS.has(init.speedPreset)) loaded.speedPreset = init.speedPreset;
    }
    return loaded;
  } catch {
    const fallback = { ...DEFAULT_PREFS };
    const init = window.__VINYL_WIDGET_INIT__;
    if (init) {
      if (init.finish && VALID_FINISHES.has(init.finish)) fallback.finish = init.finish;
      if (init.plinth && VALID_PLINTHS.has(init.plinth)) fallback.plinth = init.plinth;
      if (init.speedPreset && VALID_SPEEDS.has(init.speedPreset)) fallback.speedPreset = init.speedPreset;
    }
    return fallback;
  }
}

const prefs: StudioPrefs = loadPrefs();
function savePrefs(): void {
  if (isBench) return;
  try {
    window.localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore quota / privacy mode failures
  }
}

function notifyStudioHost(): void {
  if (isBench) return;
  const wv = window.chrome?.webview;
  if (!wv) return;
  wv.postMessage(
    JSON.stringify({
      type: 'sync_config',
      finish: prefs.finish,
      plinth: prefs.plinth,
      speedPreset: prefs.speedPreset,
    }),
  );
}

const canvas = document.getElementById('vinyl-canvas') as HTMLCanvasElement;
const ecoImg = document.getElementById('eco-img') as HTMLImageElement;
const holder = document.getElementById('canvas-holder') as HTMLDivElement;

const turntable = new VinylTurntable(canvas);

function rgbCss(rgb: [number, number, number]): string {
  return `rgb(${Math.round(rgb[0] * 255)}, ${Math.round(rgb[1] * 255)}, ${Math.round(rgb[2] * 255)})`;
}

const swatchStrip = document.getElementById('swatch-strip')!;
function applyPaletteUi(palette: VinylPalette): void {
  const root = document.documentElement.style;
  root.setProperty('--ok-base', rgbCss(palette.baseTint));
  root.setProperty('--ok-accent', rgbCss(palette.swirlAccent));
  root.setProperty('--ok-rim', rgbCss(palette.rimHighlight));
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

// Track & album state
const trackTitle = document.getElementById('track-title')!;
const trackArtist = document.getElementById('track-artist')!;
const catalogMeta = document.getElementById('catalog-meta')!;
const albumGroup = document.getElementById('album-group')!;
let activeAlbumIndex = DEMO_ALBUMS.findIndex((a) => a.id === prefs.albumId);
if (activeAlbumIndex < 0) activeAlbumIndex = 3;
let customTrackLabel: string | null = null;

// Controls & drawer elements
const btnPrev = document.getElementById('btn-prev') as HTMLButtonElement;
const btnPlay = document.getElementById('btn-play') as HTMLButtonElement;
const btnNext = document.getElementById('btn-next') as HTMLButtonElement;
const iconPlay = document.getElementById('icon-play')!;
const iconPause = document.getElementById('icon-pause')!;
const progressHit = document.getElementById('progress-hit')!;
const progressFill = document.getElementById('progress-fill')!;
const immersionControls = document.getElementById('immersion-controls')!;
const powerLed = document.getElementById('power-led')!;

const studioToggle = document.getElementById('studio-toggle') as HTMLButtonElement;
const drawerClose = document.getElementById('drawer-close') as HTMLButtonElement;
const devSection = document.querySelector('.dev-section') as HTMLElement;
const devToggle = document.getElementById('dev-toggle') as HTMLButtonElement;

const finishBtns = Array.from(document.querySelectorAll('#finish-group .seg-btn')) as HTMLButtonElement[];
const btnShake = document.getElementById('btn-shake') as HTMLButtonElement;
const plinthBtns = Array.from(document.querySelectorAll('#plinth-group .mat-card')) as HTMLButtonElement[];
const backdropBtns = Array.from(document.querySelectorAll('#backdrop-group .mat-card')) as HTMLButtonElement[];
const speedBtns = Array.from(document.querySelectorAll('#speed-group .speed-btn')) as HTMLButtonElement[];
const volumeRange = document.getElementById('volume-range') as HTMLInputElement;
const volumeVal = document.getElementById('volume-val')!;
const crackleRange = document.getElementById('crackle-range') as HTMLInputElement;
const crackleVal = document.getElementById('crackle-val')!;
const toneBtns = Array.from(document.querySelectorAll('#tone-group .seg-btn')) as HTMLButtonElement[];
const tierBtns = Array.from(document.querySelectorAll('#tier-group .seg-btn')) as HTMLButtonElement[];

const telemetrySummary = document.getElementById('telemetry-summary')!;
const fluidDot = document.getElementById('fluid-dot')!;
const tRenderer = document.getElementById('t-renderer')!;
const tGpu = document.getElementById('t-gpu')!;
const tBake = document.getElementById('t-bake')!;
const tDraws = document.getElementById('t-draws')!;
const tFluid = document.getElementById('t-fluid')!;
const tArm = document.getElementById('t-arm')!;
const tFps = document.getElementById('t-fps')!;

function syncFinishButtons(finish: VinylFinish): void {
  for (const b of finishBtns) {
    b.classList.toggle('active', b.dataset.finish === finish);
  }
  btnShake.classList.toggle('hidden', finish !== 'liquid');
}

function syncPlinthButtons(plinth: string): void {
  for (const b of plinthBtns) {
    b.classList.toggle('active', b.dataset.plinth === plinth);
  }
}

function syncBackdropButtons(backdrop: string): void {
  for (const b of backdropBtns) {
    b.classList.toggle('active', b.dataset.backdrop === backdrop);
  }
}

function syncSpeedButtons(preset: VisualSpeedPreset): void {
  for (const b of speedBtns) {
    b.classList.toggle('active', b.dataset.preset === preset);
  }
}

function syncToneButtons(bypass: boolean): void {
  for (const b of toneBtns) {
    b.classList.toggle('active', (b.dataset.hifi === '1') === bypass);
  }
}

function syncTierButtons(tier: PerfTier): void {
  for (const b of tierBtns) {
    b.classList.toggle('active', b.dataset.tier === tier);
  }
}

function syncProgress(progress: number): void {
  const pct = Math.max(0, Math.min(100, progress * 100));
  progressFill.style.width = `${pct.toFixed(2)}%`;
  progressHit.setAttribute('aria-valuenow', String(Math.round(pct)));
}

function selectAlbum(album: DemoAlbum, applyFinish = true, crossfade = true, notify = false): void {
  const idx = DEMO_ALBUMS.findIndex((a) => a.id === album.id);
  if (idx >= 0) activeAlbumIndex = idx;
  prefs.albumId = album.id;

  const cover = renderAlbumCover(album, 512);
  turntable.renderer.setTrackBands(album.bands, false);
  const palette = turntable.applyCoverCanvas(cover, crossfade);
  applyPaletteUi(palette);

  if (applyFinish) {
    prefs.finish = album.defaultFinish;
    turntable.setFinish(album.defaultFinish);
    syncFinishButtons(album.defaultFinish);
  }

  trackTitle.textContent = album.title;
  trackArtist.textContent = album.artist;
  catalogMeta.textContent = customTrackLabel
    ? `${album.catalog} · ${customTrackLabel}`
    : hostedMuted
      ? `${album.catalog} · Appearance Preview · Muted`
      : `${album.catalog} · Built-in Rhodes Loop`;

  albumGroup.querySelectorAll('.album-chip').forEach((btn) => {
    btn.classList.toggle('active', (btn as HTMLElement).dataset.id === album.id);
  });
  savePrefs();
  if (applyFinish && notify) {
    notifyStudioHost();
  }
}

function stepAlbum(delta: number): void {
  const next = (activeAlbumIndex + delta + DEMO_ALBUMS.length) % DEMO_ALBUMS.length;
  selectAlbum(DEMO_ALBUMS[next], true, true, true);
}

// Populate circular vinyl album thumbnails
for (const album of DEMO_ALBUMS) {
  const thumb = renderAlbumCover(album, 96);
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'album-chip';
  btn.dataset.id = album.id;
  btn.title = `${album.title} — ${album.artist}`;
  const img = document.createElement('img');
  img.src = thumb.toDataURL('image/png');
  img.alt = album.title;
  btn.appendChild(img);
  btn.addEventListener('click', () => selectAlbum(album, true, true, true));
  albumGroup.appendChild(btn);
}

// Drawer & DEV accordion
function setDrawerOpen(open: boolean): void {
  document.body.classList.toggle('drawer-open', open);
  studioToggle.setAttribute('aria-expanded', String(open));
  resetIdleFadeTimer();
}

function setDevOpen(open: boolean): void {
  devSection.classList.toggle('open', open);
  devToggle.setAttribute('aria-expanded', String(open));
}

studioToggle.addEventListener('click', () => setDrawerOpen(!document.body.classList.contains('drawer-open')));
drawerClose.addEventListener('click', () => setDrawerOpen(false));
devToggle.addEventListener('click', () => setDevOpen(!devSection.classList.contains('open')));

// Controls auto-fade after 3s idle during playback (drawer closed)
let fadeTimer: number | null = null;
let playingNow = false;
function resetIdleFadeTimer(): void {
  immersionControls.classList.remove('controls-faded');
  if (fadeTimer !== null) {
    window.clearTimeout(fadeTimer);
    fadeTimer = null;
  }
  if (playingNow && !document.body.classList.contains('drawer-open')) {
    fadeTimer = window.setTimeout(() => {
      immersionControls.classList.add('controls-faded');
    }, 3000);
  }
}

window.addEventListener('pointermove', resetIdleFadeTimer, { passive: true });
window.addEventListener('pointerdown', resetIdleFadeTimer, { passive: true });

// Transport & scrubbable dotless progress line
btnPrev.addEventListener('click', () => stepAlbum(-1));
btnPlay.addEventListener('click', () => void turntable.togglePlay());
btnNext.addEventListener('click', () => stepAlbum(1));

let seeking = false;
function seekFromEvent(e: PointerEvent): void {
  const rect = progressHit.getBoundingClientRect();
  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
  turntable.seek(ratio);
  syncProgress(ratio);
}
progressHit.addEventListener('pointerdown', (e) => {
  seeking = true;
  progressHit.setPointerCapture(e.pointerId);
  seekFromEvent(e);
});
progressHit.addEventListener('pointermove', (e) => {
  if (seeking) seekFromEvent(e);
});
progressHit.addEventListener('pointerup', () => {
  seeking = false;
});
progressHit.addEventListener('pointercancel', () => {
  seeking = false;
});

// Finish & Liquid Shake
for (const b of finishBtns) {
  b.addEventListener('click', () => {
    const f = b.dataset.finish as VinylFinish;
    prefs.finish = f;
    turntable.setFinish(f);
    syncFinishButtons(f);
    savePrefs();
    notifyStudioHost();
  });
}
btnShake.addEventListener('click', () => turntable.shake());

// Stage plinth & backdrop cards
function applyPlinth(plinth: string, notify = true): void {
  prefs.plinth = plinth;
  document.body.dataset.plinth = plinth;
  turntable.setHasPlinth(plinth !== 'naked');
  syncPlinthButtons(plinth);
  savePrefs();
  if (notify) notifyStudioHost();
}
function applyBackdrop(backdrop: string): void {
  prefs.backdrop = backdrop;
  document.body.dataset.backdrop = backdrop;
  syncBackdropButtons(backdrop);
  savePrefs();
}
for (const b of plinthBtns) {
  b.addEventListener('click', () => applyPlinth(b.dataset.plinth || 'naked', true));
}
for (const b of backdropBtns) {
  b.addEventListener('click', () => applyBackdrop(b.dataset.backdrop || 'studio'));
}

// Motion 3-tier speed selector
for (const b of speedBtns) {
  b.addEventListener('click', () => {
    const p = b.dataset.preset as VisualSpeedPreset;
    prefs.speedPreset = p;
    turntable.setSpeedPreset(p);
    syncSpeedButtons(p);
    savePrefs();
    notifyStudioHost();
  });
}

// Sound volume, crackle & Warm | Hi-Fi toggle
function setSliderFill(el: HTMLInputElement, value: number): void {
  el.style.setProperty('--fill', `${(Math.max(0, Math.min(1, value)) * 100).toFixed(1)}%`);
}
volumeRange.addEventListener('input', () => {
  const v = parseFloat(volumeRange.value);
  prefs.volume = v;
  volumeVal.textContent = isHostedStudio && v <= 0 ? 'Muted' : `${Math.round(v * 100)}%`;
  setSliderFill(volumeRange, v);
  if (hostedMuted && v > 0) {
    hostedMuted = false;
    turntable.setAudioMuted(false);
    if (!customTrackLabel) {
      const a = DEMO_ALBUMS[activeAlbumIndex] ?? DEMO_ALBUMS[3];
      catalogMeta.textContent = `${a.catalog} · Built-in Rhodes Loop`;
    }
  }
  turntable.setVolume(v);
  savePrefs();
});
crackleRange.addEventListener('input', () => {
  const c = parseFloat(crackleRange.value);
  prefs.crackle = c;
  crackleVal.textContent = `${Math.round(c * 100)}%`;
  setSliderFill(crackleRange, c);
  turntable.setCrackle(c, prefs.hifiBypass);
  savePrefs();
});
for (const b of toneBtns) {
  b.addEventListener('click', () => {
    prefs.hifiBypass = b.dataset.hifi === '1';
    syncToneButtons(prefs.hifiBypass);
    turntable.setCrackle(prefs.crackle, prefs.hifiBypass);
    savePrefs();
  });
}

// DEV performance tier
for (const b of tierBtns) {
  b.addEventListener('click', () => {
    const tier = b.dataset.tier as PerfTier;
    turntable.setPerfTier(tier);
    syncTierButtons(tier);
  });
}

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

// State & honest telemetry listener
turntable.onStateChange = (snap) => {
  if (playingNow !== snap.isPlaying) {
    playingNow = snap.isPlaying;
    resetIdleFadeTimer();
  }
  document.body.classList.toggle('is-playing', snap.isPlaying);
  iconPlay.classList.toggle('hidden', snap.isPlaying);
  iconPause.classList.toggle('hidden', !snap.isPlaying);
  powerLed.classList.toggle('on', snap.isPlaying);
  syncSpeedButtons(snap.speedPreset);
  syncFinishButtons(snap.finish);
  syncTierButtons(snap.perfTier);
  if (!seeking) syncProgress(snap.progress);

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
      applyPaletteUi(palette);
      trackTitle.textContent = file.name.replace(/\.[^.]+$/, '');
    } else if (file.type.startsWith('audio/')) {
      if (hostedMuted) {
        hostedMuted = false;
        turntable.setAudioMuted(false);
        if (prefs.volume <= 0) {
          prefs.volume = 0.85;
          volumeRange.value = '0.85';
          volumeVal.textContent = '85%';
          setSliderFill(volumeRange, 0.85);
          turntable.setVolume(0.85);
        }
      }
      const info = await turntable.audio.loadAudioFile(file);
      customTrackLabel = `${info.name} (${info.durationSec.toFixed(0)}s)`;
      catalogMeta.textContent = customTrackLabel;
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
  if (isBench || e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement) {
    return;
  }
  resetIdleFadeTimer();
  const key = e.key.toLowerCase();
  if (e.code === 'Space') {
    e.preventDefault();
    void turntable.togglePlay();
  } else if (e.key === 'ArrowLeft') {
    e.preventDefault();
    stepAlbum(-1);
  } else if (e.key === 'ArrowRight') {
    e.preventDefault();
    stepAlbum(1);
  } else if (key === 'i') {
    setDrawerOpen(!document.body.classList.contains('drawer-open'));
  } else if (e.key === 'F3') {
    e.preventDefault();
    if (!document.body.classList.contains('drawer-open')) {
      setDrawerOpen(true);
      setDevOpen(true);
    } else {
      setDevOpen(!devSection.classList.contains('open'));
    }
  } else if (e.key === '1') {
    prefs.finish = 'classic';
    turntable.setFinish('classic');
    syncFinishButtons('classic');
    savePrefs();
    notifyStudioHost();
  } else if (e.key === '2') {
    prefs.finish = 'liquid';
    turntable.setFinish('liquid');
    syncFinishButtons('liquid');
    savePrefs();
    notifyStudioHost();
  } else if (e.key === '3') {
    prefs.finish = 'holo_glitter';
    turntable.setFinish('holo_glitter');
    syncFinishButtons('holo_glitter');
    savePrefs();
    notifyStudioHost();
  } else if (e.key === '4') {
    prefs.finish = 'pearl';
    turntable.setFinish('pearl');
    syncFinishButtons('pearl');
    savePrefs();
    notifyStudioHost();
  } else if (key === 's' && turntable.renderer.finish === 'liquid') {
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

  if (hostedMuted) {
    turntable.setAudioMuted(true);
    turntable.setVolume(0);
    volumeRange.value = '0';
    volumeVal.textContent = 'Muted';
    setSliderFill(volumeRange, 0);
  } else {
    volumeRange.value = String(prefs.volume);
    volumeVal.textContent = `${Math.round(prefs.volume * 100)}%`;
    setSliderFill(volumeRange, prefs.volume);
    turntable.setVolume(prefs.volume);
  }

  crackleRange.value = String(prefs.crackle);
  crackleVal.textContent = `${Math.round(prefs.crackle * 100)}%`;
  setSliderFill(crackleRange, prefs.crackle);
  turntable.setCrackle(prefs.crackle, prefs.hifiBypass);
  syncToneButtons(prefs.hifiBypass);

  document.body.dataset.backdrop = prefs.backdrop;
  syncBackdropButtons(prefs.backdrop);

  document.body.dataset.plinth = prefs.plinth;
  syncPlinthButtons(prefs.plinth);
  turntable.setHasPlinth(prefs.plinth !== 'naked');

  turntable.setSpeedPreset(prefs.speedPreset);
  syncSpeedButtons(prefs.speedPreset);

  const initialAlbum = DEMO_ALBUMS[activeAlbumIndex] ?? DEMO_ALBUMS[3];
  selectAlbum(initialAlbum, false, false, false);
  turntable.setFinish(prefs.finish);
  syncFinishButtons(prefs.finish);

  const wv = window.chrome?.webview;
  if (wv) {
    wv.addEventListener('message', (ev) => {
      const msg = (typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data) as {
        type?: string;
        finish?: VinylFinish;
        plinth?: string;
        speedPreset?: VisualSpeedPreset;
      };
      if (msg?.type !== 'widget_config') return;
      if (msg.finish && VALID_FINISHES.has(msg.finish) && msg.finish !== prefs.finish) {
        prefs.finish = msg.finish;
        turntable.setFinish(msg.finish);
        syncFinishButtons(msg.finish);
      }
      if (msg.plinth && VALID_PLINTHS.has(msg.plinth) && msg.plinth !== prefs.plinth) {
        applyPlinth(msg.plinth, false);
      }
      if (msg.speedPreset && VALID_SPEEDS.has(msg.speedPreset) && msg.speedPreset !== prefs.speedPreset) {
        prefs.speedPreset = msg.speedPreset;
        turntable.setSpeedPreset(msg.speedPreset);
        syncSpeedButtons(msg.speedPreset);
      }
      savePrefs();
      wv.postMessage(
        JSON.stringify({
          type: 'dom_synced',
          finish: prefs.finish,
          plinth: prefs.plinth,
          speedPreset: prefs.speedPreset,
        }),
      );
    });
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        wv.postMessage(JSON.stringify({ type: 'studio_ready' }));
      });
    });
  }
} else {
  turntable.setFrozenForBench(true);
  loadBenchAlbum(DEMO_ALBUMS[0].id);
  turntable.renderer.bakeStatic(false);
  turntable.renderer.initFluid(24);
}

// Expose production renderer strictly for automated Cut 1 / Cut 1.6 empirical hardware verification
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
    for (let i = 0; i < 12; i++) {
      await new Promise<void>((res) => requestAnimationFrame(() => res()));
      r.pollQueries();
    }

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
