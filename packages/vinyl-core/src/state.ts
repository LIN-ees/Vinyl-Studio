/**
 * Shared geometry constants and std140-aligned uniform block.
 * Single source of truth mirrored verbatim into GLSL and portable to WGSL.
 */

// Calibrated for ~15.1px breathing room between gimbal housing and platter strobe rim at 512px
export const DISC_R = 0.745;
export const PLATTER_OUTER = 0.794;
export const DISC_MESH_R = PLATTER_OUTER + 0.012; // 0.806 tight 96-gon bound
export const GROOVE_OUTER = 0.716;
export const GROOVE_INNER = 0.288;
export const LABEL_R = 0.258;
export const PRESS_RING_R = 0.138;
export const SPINDLE_R = 0.022;

// Exact tonearm kinematics (Law-of-Cosines calibrated, inward clockwise J-curve bend)
export const PIVOT_X = 0.765;
export const PIVOT_Y = 0.585;
export const GIMBAL_R = 0.110;
export const ARM_REAR = 0.165;
export const ARM_L1 = 0.535;
export const ARM_L2 = 0.235;
/** Forearm bend offset in radians (+phi rotates arm clockwise inward over grooves). */
export const ARM_PHI = 0.32;
/** Smooth C1 circular fillet radius at tonearm knee. */
export const ARM_FILLET_R = 0.28;
export const HEADSHELL_COLLAR_OFFSET = 0.162; // along forearm from knee
export const HEADSHELL_CENTER_OFFSET = 0.205; // along forearm from knee
export const ARM_STYLUS_OFFSET = ARM_L2;      // stylus sits near front tip of cartridge

// Watch-scale secondary mechanical anchors (clear of platter 0.794 & inside [-1, 1])
export const ANTI_SKATE_X = 0.892;
export const ANTI_SKATE_Y = 0.492;
export const ANTI_SKATE_R = 0.036;
export const CUE_BASE_X = 0.858;
export const CUE_BASE_Y = 0.392;

const _effU = ARM_L1 + ARM_L2 * Math.cos(ARM_PHI);
const _effV = ARM_L2 * Math.sin(ARM_PHI);
export const ARM_LEFF = Math.hypot(_effU, _effV);
export const ARM_DELTA = Math.atan2(_effV, _effU);

// Decoupled semantic visual speed presets (audio speed stays 1.0x via normSpeed!)
export type VisualSpeedPreset = 'ambient' | 'gentle' | 'realistic';

export const OMEGA_AMBIENT = (6.0 * 2 * Math.PI) / 60;          // 10.0s/rev (default soothing)
export const OMEGA_GENTLE = (12.0 * 2 * Math.PI) / 60;          // 5.0s/rev (work/reading)
export const OMEGA_REALISTIC = (33.3333333333 * 2 * Math.PI) / 60; // 1.8s/rev (classic LP + scratch ref)
export const OMEGA_33 = OMEGA_REALISTIC;

export const VISUAL_SPEED_OMEGA: Record<VisualSpeedPreset, number> = {
  ambient: OMEGA_AMBIENT,
  gentle: OMEGA_GENTLE,
  realistic: OMEGA_REALISTIC,
};

export const VISUAL_SPEED_PERIOD_SEC: Record<VisualSpeedPreset, number> = {
  ambient: 10.0,
  gentle: 5.0,
  realistic: 1.8,
};

export type VinylFinish = 'classic' | 'liquid' | 'holo_glitter' | 'pearl';
export type PlinthSkin = 'naked' | 'walnut' | 'aluminum' | 'acrylic';
export type PerfTier = 'high60' | 'balanced30' | 'eco_css';

export const FINISH_IDS: Record<VinylFinish, number> = {
  classic: 0,
  liquid: 1,
  holo_glitter: 2,
  pearl: 3,
};

export type RGBTuple = [number, number, number];

export interface VinylPalette {
  baseTint: RGBTuple;
  swirlAccent: RGBTuple;
  rimHighlight: RGBTuple;
}

export const DEFAULT_PALETTE: VinylPalette = {
  baseTint: [0.16, 0.11, 0.14],
  swirlAccent: [0.76, 0.36, 0.24],
  rimHighlight: [0.95, 0.78, 0.58],
};

export const DEFAULT_TRACK_BANDS: [number, number, number, number] = [0.20, 0.41, 0.62, 0.82];

/**
 * std140-aligned uniform block: 8 vec4 slots = 32 float32 values = 128 bytes.
 * Zero-GC mutation on the 60fps hot path. Directly maps to a WebGL2 UBO or WGSL struct.
 */
export class VinylUniformBlock {
  public readonly data = new Float32Array(32);

  constructor() {
    this.setPalette(DEFAULT_PALETTE);
    this.setTrackBands(DEFAULT_TRACK_BANDS);
    this.finishId = 1;
    this.hasPlinth = 0;
    this.fluidEnergy = 1.0;
    this.dpr = 1.0;
    this.width = 512;
    this.height = 512;
  }

  // Slot 0: [theta, visualOmega, armAngle, liftHeight]
  get theta(): number { return this.data[0]; }
  set theta(v: number) { this.data[0] = v; }
  get omega(): number { return this.data[1]; }
  set omega(v: number) { this.data[1] = v; }
  get armAngle(): number { return this.data[2]; }
  set armAngle(v: number) { this.data[2] = v; }
  get liftHeight(): number { return this.data[3]; }
  set liftHeight(v: number) { this.data[3] = v; }

  // Slot 1: [tiltX, tiltY, time, crossfadeMix]
  get tiltX(): number { return this.data[4]; }
  set tiltX(v: number) { this.data[4] = v; }
  get tiltY(): number { return this.data[5]; }
  set tiltY(v: number) { this.data[5] = v; }
  get time(): number { return this.data[6]; }
  set time(v: number) { this.data[6] = v; }
  get crossfadeMix(): number { return this.data[7]; }
  set crossfadeMix(v: number) { this.data[7] = v; }

  // Slot 2: [baseR, baseG, baseB, finishId]
  get baseR(): number { return this.data[8]; }
  get baseG(): number { return this.data[9]; }
  get baseB(): number { return this.data[10]; }
  get finishId(): number { return this.data[11]; }
  set finishId(v: number) { this.data[11] = v; }

  // Slot 3: [accentR, accentG, accentB, fluidEnergy]
  get accentR(): number { return this.data[12]; }
  get accentG(): number { return this.data[13]; }
  get accentB(): number { return this.data[14]; }
  get fluidEnergy(): number { return this.data[15]; }
  set fluidEnergy(v: number) { this.data[15] = v; }

  // Slot 4: [rimR, rimG, rimB, hasPlinth]
  get rimR(): number { return this.data[16]; }
  get rimG(): number { return this.data[17]; }
  get rimB(): number { return this.data[18]; }
  get hasPlinth(): number { return this.data[19]; }
  set hasPlinth(v: number) { this.data[19] = v; }

  // Slot 5: [band0, band1, band2, band3]
  setTrackBands(bands: [number, number, number, number]): void {
    this.data[20] = bands[0];
    this.data[21] = bands[1];
    this.data[22] = bands[2];
    this.data[23] = bands[3];
  }

  // Slot 6: [stylusX, stylusY, scratchIntensity, crackleLevel]
  get stylusX(): number { return this.data[24]; }
  set stylusX(v: number) { this.data[24] = v; }
  get stylusY(): number { return this.data[25]; }
  set stylusY(v: number) { this.data[25] = v; }
  get scratchIntensity(): number { return this.data[26]; }
  set scratchIntensity(v: number) { this.data[26] = v; }
  get crackleLevel(): number { return this.data[27]; }
  set crackleLevel(v: number) { this.data[27] = v; }

  // Slot 7: [dpr, width, height, flags]
  get dpr(): number { return this.data[28]; }
  set dpr(v: number) { this.data[28] = v; }
  get width(): number { return this.data[29]; }
  set width(v: number) { this.data[29] = v; }
  get height(): number { return this.data[30]; }
  set height(v: number) { this.data[30] = v; }
  get flags(): number { return this.data[31]; }
  set flags(v: number) { this.data[31] = v; }

  setPalette(p: VinylPalette): void {
    this.data[8] = p.baseTint[0];
    this.data[9] = p.baseTint[1];
    this.data[10] = p.baseTint[2];
    this.data[12] = p.swirlAccent[0];
    this.data[13] = p.swirlAccent[1];
    this.data[14] = p.swirlAccent[2];
    this.data[16] = p.rimHighlight[0];
    this.data[17] = p.rimHighlight[1];
    this.data[18] = p.rimHighlight[2];
  }
}
