/**
 * Braun / Teenage Engineering watch-grade precision tonearm & mechanical base shader.
 * Runs ONLY inside the tight dynamic OBB quad (~9% of screen pixels).
 * Features:
 * - Unified top-left 10:30 key light with 3-tier bottom-right elevation shadows
 * - Smooth C1 circular fillet arc J-curve aluminum tube (zero kink!)
 * - Z-lift micro-scale (1.0 -> 1.016) & subtle vinyl environment bounce light
 * - De-robotized matte-anodized headshell (oblong slots, hex screws, cylindrical copper ring w/ bevels)
 * - Curved J-shaped finger-lift lever w/ rounded knob & knurled bayonet locking collar
 * - 1.5% pixel micro-grain on all black anodized metal parts
 * - Plinth ecosystem: watch-scale anti-skate dial (0-1-2-3), dynamic cueing lever, & tonearm rest clip
 */

import { COMMON_GLSL } from './common.ts';

export const FS_TONEARM = `#version 300 es
precision highp float;
in vec2 vPos;
out vec4 fragColor;

uniform float uArmAngle;
uniform float uLiftHeight;
uniform vec2 uTilt;
uniform vec3 uSwirlAccent;
uniform vec3 uRimHighlight;
uniform int uFinish;
uniform float uHasPlinth;

${COMMON_GLSL}

void main() {
  vec2 p = vPos;
  vec2 pivot = ARM_PIVOT;
  vec2 dir = vec2(-sin(uArmAngle), -cos(uArmAngle));
  vec2 perp = vec2(-dir.y, dir.x);

  float foreAng = uArmAngle + ARM_PHI;
  vec2 fDir = vec2(-sin(foreAng), -cos(foreAng));
  vec2 fPerp = vec2(-fDir.y, fDir.x);

  // Subtle Z-lift micro-scale on moving upper arm assembly
  float zScale = 1.0 + uLiftHeight * 0.016;
  vec2 pa = pivot + (p - pivot) / zScale;

  vec2 pRear = pivot - dir * ARM_REAR;
  vec2 pKnee = pivot + dir * ARM_L1;
  float tFillet = ARM_FILLET_R * tan(ARM_PHI * 0.5);
  vec2 pT1 = pKnee - dir * tFillet;
  vec2 pT2 = pKnee + fDir * tFillet;
  vec2 pArcC = pT1 - perp * ARM_FILLET_R;
  vec2 pCollar = pKnee + fDir * HEADSHELL_COLLAR_OFF;
  vec2 pHead = pKnee + fDir * HEADSHELL_CENTER_OFF;
  vec2 pStylus = pKnee + fDir * ARM_STYLUS_OFF;

  // Unified top-left 10:30 key light direction (bottom-right shadows)
  vec2 keyXY = normalize(vec2(-0.56 + uTilt.x * 0.35, 0.60 + uTilt.y * 0.35));
  vec2 cwCenter = pivot - dir * (ARM_REAR - 0.032);

  // --- 3-Tier Elevation Shadows (ALL cast bottom-right +x, -y) ---
  // Tier 1: Grounded Base AO (z = 0, tight & deep)
  vec2 aoOff = vec2(0.006, -0.008);
  float dAoBase = length(p - aoOff - pivot) - (GIMBAL_R * 0.99);
  if (uHasPlinth > 0.5) {
    dAoBase = min(dAoBase, length(p - aoOff - ANTI_SKATE_POS) - ANTI_SKATE_R);
    dAoBase = min(dAoBase, length(p - aoOff - CUE_BASE_POS) - 0.019);
    float cueAngSh = mix(-0.42, 0.22, uLiftHeight);
    vec2 cueEndSh = CUE_BASE_POS + vec2(cos(cueAngSh), sin(cueAngSh)) * 0.044;
    dAoBase = min(dAoBase, sdSegment(p - aoOff, CUE_BASE_POS, cueEndSh) - 0.006);
    dAoBase = min(dAoBase, length(p - aoOff - REST_POS) - 0.024);
  }
  float aoA = (1.0 - smoothstep(-0.004, 0.017, dAoBase)) * 0.56;

  // Tier 2: High suspended tube & counterweight shadow (soft & wide)
  vec2 tubeShOff = vec2(0.034, -0.044) * (1.0 + uLiftHeight * 0.25) - uTilt * 0.012;
  vec2 st = pa - tubeShOff;
  float dsMain = sdSegment(st, pRear, pT1) - 0.0145;
  float dsFore = sdSegment(st, pT2, pCollar) - 0.0138;
  vec2 qSh = st - pArcC;
  float dsArc = (dot(qSh, dir) >= 0.0 && dot(qSh, fDir) <= 0.0)
    ? abs(length(qSh) - ARM_FILLET_R) - 0.0140
    : 10.0;
  float dsTube = min(min(dsMain, dsFore), dsArc);
  vec2 cwShLoc = vec2(dot(st - cwCenter, dir), dot(st - cwCenter, perp));
  float dsCW = sdRoundBox(cwShLoc, vec2(0.046, 0.040), 0.008);
  float tubeShA = (1.0 - smoothstep(-0.004, 0.038, min(dsTube, dsCW))) * 0.28;

  // Tier 3: Headshell & J-lift dynamic elevation shadow (tight when seated, soft when lifted!)
  vec2 headShOff = mix(vec2(0.009, -0.012), vec2(0.036, -0.048), uLiftHeight) - uTilt * 0.010;
  vec2 sh = pa - headShOff;
  vec2 shLoc = vec2(dot(sh - pHead, fDir), dot(sh - pHead, fPerp));
  float dsHead = sdRoundBox(shLoc, vec2(0.055, 0.024), 0.007);
  vec2 flS0 = pHead + fDir * 0.010 + fPerp * 0.021;
  vec2 flSM = pHead + fDir * 0.028 + fPerp * 0.052;
  vec2 flS1 = pHead + fDir * 0.016 + fPerp * 0.072;
  float dsLift = min(sdSegment(sh, flS0, flSM), sdSegment(sh, flSM, flS1)) - 0.0048;
  float headBlur = mix(0.014, 0.046, uLiftHeight);
  float headShA = (1.0 - smoothstep(-0.003, headBlur, min(dsHead, dsLift))) * mix(0.48, 0.24, uLiftHeight);

  // Tight stylus contact AO
  float dContact = length(pa - pStylus - vec2(0.004, -0.006) * uLiftHeight);
  float contactA = (1.0 - smoothstep(0.003, mix(0.019, 0.042, uLiftHeight), dContact)) * mix(0.54, 0.05, uLiftHeight);

  float shadowA = clamp(max(max(aoA, tubeShA), max(headShA, contactA)) + 0.14 * min(tubeShA, headShA), 0.0, 0.68);
  vec4 acc = vec4(0.0, 0.0, 0.0, shadowA);

  // --- Plinth Secondary Hardware (Anti-skate dial, Cueing lever, Tonearm Rest Clip) ---
  if (uHasPlinth > 0.5) {
    float matteGrain = (hash12(gl_FragCoord.xy) - 0.5) * 0.022;
    // U-shaped Tonearm Rest Cradle aligned to parked arm axis (parkAng = -0.165)
    float parkAng = -0.165;
    vec2 pDir = vec2(-sin(parkAng), -cos(parkAng));
    vec2 pPerp = vec2(-pDir.y, pDir.x);
    vec2 rLoc = vec2(dot(p - REST_POS, pDir), dot(p - REST_POS, pPerp));
    float dRestBase = length(rLoc) - 0.022;
    float dProngs = sdRoundBox(vec2(rLoc.x, abs(rLoc.y) - 0.0185), vec2(0.0115, 0.0056), 0.0024);
    float dClasp = sdRoundBox(rLoc - vec2(0.004, 0.0225), vec2(0.0045, 0.0032), 0.0014);
    float dRestShape = min(min(dRestBase, dProngs), dClasp);
    if (dRestShape < 0.005) {
      float a = 1.0 - smoothstep(-0.002, 0.002, dRestShape);
      vec2 rel = rLoc / 0.022;
      float lit = 0.5 + 0.5 * dot(p - REST_POS, keyXY) / 0.024;
      vec3 rc = mix(vec3(0.055, 0.058, 0.066), vec3(0.20, 0.21, 0.24), clamp(lit, 0.0, 1.0)) + matteGrain;
      // Recessed dark U-channel trough awaiting parked arm tube
      float trough = (1.0 - smoothstep(0.010, 0.0135, abs(rLoc.y))) *
                     (1.0 - smoothstep(0.012, 0.018, abs(rLoc.x)));
      rc = mix(rc, vec3(0.022, 0.024, 0.029) + matteGrain * 0.5, trough * 0.92);
      // Raised machined twin prongs + outer clasp highlight
      float prongMask = 1.0 - smoothstep(-0.0012, 0.0018, min(dProngs, dClasp));
      vec3 pc = mix(vec3(0.14, 0.15, 0.17), vec3(0.56, 0.58, 0.62), clamp(0.35 + 0.65 * (0.5 - rLoc.y * 18.0), 0.0, 1.0));
      float bevelP = exp(-pow((abs(rLoc.y) - 0.0155) / 0.0032, 2.0)) * (1.0 - smoothstep(0.010, 0.014, abs(rLoc.x)));
      pc += vec3(0.26) * bevelP * max(0.2, 0.6 - rLoc.y * 14.0);
      rc = mix(rc, pc, prongMask * 0.92);
      // Subtle cool-steel rim separation
      rc += vec3(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, dRestShape) * 0.09;
      float ring = smoothstep(0.78, 0.94, length(rel));
      rc += vec3(0.10) * ring * max(0.0, dot(normalize(p - REST_POS + 1e-5), keyXY));
      acc = vec4(rc * a, a) + acc * (1.0 - a);
    }

    // Watch-scale Anti-Skate Dial (~18px diameter) with knurled bezel & etched 0·1·2·3 ticks
    float dAS = length(p - ANTI_SKATE_POS) - ANTI_SKATE_R;
    if (dAS < 0.005) {
      float a = 1.0 - smoothstep(-0.002, 0.002, dAS);
      vec2 rel = p - ANTI_SKATE_POS;
      float rn = length(rel) / ANTI_SKATE_R;
      float ang = atan(rel.y, rel.x);
      float lit = 0.5 + 0.5 * dot(normalize(rel + 1e-5), keyXY);
      float knurl = 0.90 + 0.10 * sin(ang * 28.0) * smoothstep(0.76, 0.84, rn);
      vec3 asCol = mix(vec3(0.075, 0.078, 0.088), vec3(0.32, 0.34, 0.38), lit) * knurl + matteGrain;
      // Inner brushed face
      float face = 1.0 - smoothstep(0.68, 0.74, rn);
      asCol = mix(asCol, mix(vec3(0.10, 0.105, 0.118), vec3(0.26, 0.27, 0.31), lit) + matteGrain, face);
      // 1px laser-etched micro radial scale ticks (0-1-2-3)
      float tickAng = fract((ang + 2.356) / (TAU / 12.0));
      float tick = (1.0 - smoothstep(0.05, 0.12, abs(tickAng - 0.5))) *
                   smoothstep(0.46, 0.50, rn) * (1.0 - smoothstep(0.64, 0.68, rn)) *
                   step(-1.4, sin(ang - 0.3));
      asCol = mix(asCol, vec3(0.86, 0.86, 0.82), tick * 0.78);
      // Warm amber index pointer dot
      vec2 ptrPos = vec2(-0.42, 0.32) * ANTI_SKATE_R;
      float ptr = 1.0 - smoothstep(0.0025, 0.0055, length(rel - ptrPos));
      asCol = mix(asCol, vec3(0.92, 0.62, 0.34), ptr);
      // Machined 1px top-left bezel rim
      float rim = smoothstep(0.88, 0.97, rn);
      asCol += vec3(0.28) * rim * max(0.0, dot(normalize(rel + 1e-5), keyXY));
      acc = vec4(asCol * a, a) + acc * (1.0 - a);
    }

    // Unobstructed Miniature Cueing Lever in clear right negative space (swings with uLiftHeight!)
    float dCueBase = length(p - CUE_BASE_POS) - 0.017;
    if (dCueBase < 0.004) {
      float a = 1.0 - smoothstep(-0.002, 0.002, dCueBase);
      vec2 rel = (p - CUE_BASE_POS) / 0.017;
      float lit = 0.5 + 0.5 * dot(rel, keyXY);
      vec3 cb = mix(vec3(0.075, 0.079, 0.090), vec3(0.32, 0.34, 0.38), lit) + matteGrain;
      cb += vec3(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, dCueBase) * 0.10;
      acc = vec4(cb * a, a) + acc * (1.0 - a);
    }
    float cueAng = mix(-0.42, 0.22, uLiftHeight);
    vec2 cDir = vec2(cos(cueAng), sin(cueAng));
    vec2 cPerp = vec2(-cDir.y, cDir.x);
    vec2 cueEnd = CUE_BASE_POS + cDir * 0.044;
    float dCueArm = sdSegment(p, CUE_BASE_POS, cueEnd) - 0.0044;
    vec2 padLoc = vec2(dot(p - cueEnd, cDir), dot(p - cueEnd, cPerp));
    float dCuePad = sdRoundBox(padLoc, vec2(0.0105, 0.0062), 0.0038);
    float dCue = min(dCueArm, dCuePad);
    if (dCue < 0.004) {
      float a = 1.0 - smoothstep(-0.002, 0.002, dCue);
      float cCyl = clamp(dot(p - CUE_BASE_POS, cPerp) / 0.0044, -1.0, 1.0);
      vec3 armCol = mix(vec3(0.24, 0.25, 0.29), vec3(0.78, 0.80, 0.84), exp(-pow((cCyl - 0.28) / 0.55, 2.0)));
      float padLit = 0.5 + 0.5 * dot(normalize(p - cueEnd + 1e-5), keyXY);
      vec3 padCol = mix(vec3(0.055, 0.058, 0.066), vec3(0.20, 0.21, 0.24), padLit) + matteGrain;
      padCol += vec3(0.75, 0.80, 0.88) * smoothstep(-0.0035, -0.0008, dCuePad) * 0.12;
      vec3 ca = dCuePad < dCueArm ? padCol : armCol;
      acc = vec4(ca * a, a) + acc * (1.0 - a);
    }
  }

  // --- 1. Precision Machined Gimbal Housing Base ---
  float matteGrain = (hash12(gl_FragCoord.xy) - 0.5) * 0.022;
  float dBase = length(p - pivot) - GIMBAL_R;
  if (dBase < 0.006) {
    float a = 1.0 - smoothstep(-0.0025, 0.0025, dBase);
    vec2 rel = p - pivot;
    float rn = length(rel) / GIMBAL_R;
    vec2 nr = normalize(rel + 1e-5);
    float grad = 0.5 + 0.5 * dot(nr, keyXY);
    // Concentric lathe brushing lines
    float lathe = 0.96 + 0.04 * sin(rn * 92.0);
    vec3 ring = mix(vec3(0.085, 0.09, 0.102), vec3(0.54, 0.56, 0.61), pow(grad, 1.45)) * lathe + matteGrain;
    // Recessed matte anodized moat
    float moat = smoothstep(0.66, 0.72, rn) * (1.0 - smoothstep(0.84, 0.90, rn));
    ring = mix(ring, vec3(0.036, 0.038, 0.044) + matteGrain * 0.8, moat * 0.90);
    float bevel = exp(-pow((rn - 0.54) / 0.045, 2.0));
    ring += vec3(0.18, 0.19, 0.21) * bevel * (0.35 + 0.65 * grad);
    // Crisp 1px top-left machined chamfer bevel
    float outerCh = smoothstep(0.92, 0.985, rn);
    ring += vec3(0.30) * outerCh * max(0.0, dot(nr, keyXY));
    acc = vec4(ring * a, a) + acc * (1.0 - a);
  }

  // --- 2. Smooth C1 Circular Fillet Arc J-Curve Brushed Aluminum Tube ---
  float dMain = sdSegment(pa, pRear + dir * 0.015, pT1) - 0.0142;
  float dFore = sdSegment(pa, pT2, pCollar) - 0.0136;
  vec2 qArc = pa - pArcC;
  bool inArc = dot(qArc, dir) >= 0.0 && dot(qArc, fDir) <= 0.0;
  float dArc = inArc ? abs(length(qArc) - ARM_FILLET_R) - 0.0139 : 10.0;
  float dTube = min(min(dMain, dFore), dArc);
  if (dTube < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dTube);
    float cyl;
    if (dArc <= dMain && dArc <= dFore) {
      cyl = clamp((length(qArc) - ARM_FILLET_R) / 0.0139, -1.0, 1.0);
    } else if (dMain <= dFore) {
      cyl = clamp(dot(pa - pT1, perp) / 0.0142, -1.0, 1.0);
    } else {
      cyl = clamp(dot(pa - pT2, fPerp) / 0.0136, -1.0, 1.0);
    }
    // Tightened crisp brushed metal specular ridge aligned to 10:30 top-left light (-perp side!)
    float hiBand = exp(-pow((cyl + 0.34) / 0.28, 2.0));
    float rimBack = exp(-pow((cyl - 0.68) / 0.28, 2.0)) * 0.26;
    vec3 tm = mix(vec3(0.16, 0.17, 0.20), vec3(0.95, 0.96, 0.99), hiBand) + vec3(0.45) * rimBack;

    // Subtle 8% environment bounce light from the spinning record underneath!
    float overDisc = 1.0 - smoothstep(DISC_R - 0.08, DISC_R + 0.02, length(pa));
    vec3 bounceCol = mix(uSwirlAccent, uRimHighlight, 0.45);
    if (uFinish == 2) {
      bounceCol = mix(bounceCol, 0.55 + 0.35 * cos(TAU * (length(pa) * 2.4 + vec3(0.0, 0.33, 0.67))), 0.42);
    }
    tm = mix(tm, tm + bounceCol * 0.45, overDisc * smoothstep(-0.1, 0.8, cyl) * 0.14);

    // Contact shadow passing beneath gimbal yoke bridge
    float underYoke = 1.0 - smoothstep(0.052, 0.105, length(pa - pivot));
    tm *= (1.0 - 0.24 * underYoke);
    acc = vec4(tm * a, a) + acc * (1.0 - a);
  }

  // --- 3. Knurled Rear Counterweight Cylinder (wraps around rear shaft w/ 1px scale ticks) ---
  vec2 cwLoc = vec2(dot(pa - cwCenter, dir), dot(pa - cwCenter, perp));
  float dCW = sdRoundBox(cwLoc, vec2(0.046, 0.040), 0.007);
  if (dCW < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dCW);
    float cyl = clamp(cwLoc.y / 0.040, -1.0, 1.0);
    float litCyl = sqrt(max(0.0, 1.0 - cyl * cyl)) * (0.48 + 0.52 * (-cyl));
    float knurl = 0.89 + 0.11 * sin(cwLoc.x * 520.0) * (1.0 - smoothstep(0.012, 0.022, cwLoc.x));
    vec3 cwCol = mix(vec3(0.09, 0.094, 0.106), vec3(0.76, 0.78, 0.82), pow(litCyl, 1.25)) * knurl + matteGrain;
    // Matte anodized tracking-force dial collar facing pivot
    float dial = smoothstep(0.022, 0.026, cwLoc.x) * (1.0 - smoothstep(0.040, 0.044, cwLoc.x));
    cwCol = mix(cwCol, vec3(0.052, 0.055, 0.062) + matteGrain * 0.8, dial * 0.94);
    // Crisp 1px white tracking-force calibration ticks
    float tickMark = (1.0 - smoothstep(0.0012, 0.0028, abs(fract(cwLoc.y * 85.0) - 0.5) * 0.012)) *
                     smoothstep(0.027, 0.030, cwLoc.x) * (1.0 - smoothstep(0.038, 0.041, cwLoc.x));
    cwCol = mix(cwCol, vec3(0.88, 0.88, 0.84), tickMark * 0.72 * smoothstep(-0.85, 0.4, -cyl));
    // Cool-steel outer rim separation against Studio Dark
    cwCol += vec3(0.75, 0.80, 0.88) * smoothstep(-0.006, -0.001, dCW) * 0.12;
    acc = vec4(cwCol * a, a) + acc * (1.0 - a);
  }

  // --- 4. Thicker Knurled Metallic Bayonet Locking Collar ---
  vec2 colLoc = vec2(dot(pa - pCollar, fDir), dot(pa - pCollar, fPerp));
  float dCollar = sdRoundBox(colLoc, vec2(0.020, 0.021), 0.004);
  if (dCollar < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dCollar);
    float cyl = clamp(colLoc.y / 0.021, -1.0, 1.0);
    float knurl = 0.88 + 0.12 * sin(colLoc.x * 640.0);
    vec3 cm = mix(vec3(0.11, 0.116, 0.130), vec3(0.88, 0.90, 0.93), exp(-pow((cyl + 0.30) / 0.36, 2.0))) * knurl;
    // Crisp dark end-grooves separating collar from tube & headshell
    float endLine = smoothstep(0.014, 0.019, abs(colLoc.x));
    cm *= (1.0 - 0.45 * endLine);
    acc = vec4(cm * a, a) + acc * (1.0 - a);
  }

  // --- 5. Brushed-Silver Curved J-Shaped Finger-Lift Lever w/ Rounded Fingertip Knob ---
  vec2 fl0 = pHead + fDir * 0.010 + fPerp * 0.020;
  vec2 fl1 = pHead + fDir * 0.028 + fPerp * 0.052;
  vec2 fl2 = pHead + fDir * 0.016 + fPerp * 0.072;
  float dSeg1 = sdSegment(pa, fl0, fl1) - 0.0048;
  float dSeg2 = sdSegment(pa, fl1, fl2) - 0.0048;
  float dLift = min(dSeg1, dSeg2);
  float dKnob = length(pa - fl2) - 0.0068;
  float dFL = min(dLift, dKnob);
  if (dFL < 0.0045) {
    float a = 1.0 - smoothstep(-0.0028, 0.0028, dFL);
    vec2 flT = dSeg1 <= dSeg2 ? normalize(fl1 - fl0) : normalize(fl2 - fl1);
    vec2 flN = vec2(-flT.y, flT.x);
    vec2 flRef = dSeg1 <= dSeg2 ? fl0 : fl1;
    float flCyl = clamp(dot(pa - flRef, flN) / 0.0048, -1.0, 1.0);
    float litSide = dot(flN * flCyl, keyXY);
    vec3 lm = mix(vec3(0.18, 0.19, 0.22), vec3(0.76, 0.78, 0.82), exp(-pow((litSide - 0.38) / 0.56, 2.0)));
    if (dKnob < dLift) {
      vec2 kr = (pa - fl2) / 0.0068;
      float kLit = 0.5 + 0.5 * dot(kr, keyXY);
      lm = mix(vec3(0.20, 0.21, 0.25), vec3(0.74, 0.76, 0.80), kLit);
    }
    // Subtle dark junction shadow where finger lift joins headshell
    lm *= mix(0.68, 1.0, smoothstep(0.0, 0.016, length(pa - fl0)));
    acc = vec4(lm * a, a) + acc * (1.0 - a);
  }

  // --- 6. De-Robotized Matte-Obsidian Headshell (oblong slots, hex screws, bevelled copper ring) ---
  vec2 hLoc = vec2(dot(pa - pHead, fDir), dot(pa - pHead, fPerp));
  float dHead = sdRoundBox(hLoc, vec2(0.055, 0.024), 0.0065);
  if (dHead < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dHead);
    float cylH = clamp(hLoc.y / 0.024, -1.0, 1.0);
    float topGrad = 0.5 + 0.5 * (-cylH);
    vec3 hm = mix(vec3(0.068, 0.071, 0.082), vec3(0.22, 0.23, 0.27), pow(topGrad, 1.15)) + matteGrain;
    // Top-left anodized chamfer edge highlight
    float edgeHi = smoothstep(-0.024, -0.017, hLoc.y) * (1.0 - smoothstep(-0.017, -0.010, hLoc.y));
    hm += vec3(0.24, 0.25, 0.29) * edgeHi;

    // Two dark recessed oblong cartridge alignment slots w/ muted gunmetal hex screw heads (NO white robot eyes!)
    float slot1 = 1.0 - smoothstep(0.0026, 0.0040, sdRoundBox(hLoc - vec2(-0.014, -0.011), vec2(0.012, 0.0012), 0.001));
    float slot2 = 1.0 - smoothstep(0.0026, 0.0040, sdRoundBox(hLoc - vec2(-0.014,  0.011), vec2(0.012, 0.0012), 0.001));
    hm = mix(hm, vec3(0.028, 0.030, 0.036), max(slot1, slot2) * 0.90);
    float screw1 = 1.0 - smoothstep(0.0024, 0.0038, length(hLoc - vec2(-0.012, -0.011)));
    float screw2 = 1.0 - smoothstep(0.0024, 0.0038, length(hLoc - vec2(-0.012,  0.011)));
    hm = mix(hm, vec3(0.32, 0.34, 0.38) * (0.65 + 0.55 * topGrad), max(screw1, screw2) * 0.82);

    // Cylindrically shaded warm copper cartridge collar with crisp 0.5px top & bottom bevel grooves
    float stripe = smoothstep(0.015, 0.0185, hLoc.x) * (1.0 - smoothstep(0.031, 0.0345, hLoc.x));
    float copperLit = 0.50 + 0.50 * sqrt(max(0.0, 1.0 - cylH * cylH)) * (0.45 + 0.55 * (-cylH));
    vec3 copper = vec3(0.84, 0.48, 0.27) * copperLit + vec3(0.18, 0.09, 0.03) * exp(-pow((cylH + 0.32) / 0.26, 2.0));
    hm = mix(hm, copper, stripe);
    float grooveLine = (1.0 - smoothstep(0.0005, 0.0022, abs(hLoc.x - 0.015))) +
                       (1.0 - smoothstep(0.0005, 0.0022, abs(hLoc.x - 0.0345)));
    hm *= (1.0 - 0.55 * clamp(grooveLine, 0.0, 1.0));

    // Fine metallic cantilever notch at front nose (replaces bright white dot!)
    float tipNotch = 1.0 - smoothstep(0.0018, 0.0032, sdSegment(hLoc, vec2(0.044, 0.0), vec2(0.054, 0.0)));
    hm = mix(hm, vec3(0.68, 0.65, 0.58), tipNotch * 0.72);
    // Cool-steel rim light separating dark right/nose edge from Studio Dark
    hm += vec3(0.75, 0.80, 0.88) * (smoothstep(0.016, 0.024, hLoc.y) + smoothstep(0.046, 0.055, hLoc.x)) * 0.11;
    acc = vec4(hm * a, a) + acc * (1.0 - a);
  }

  // --- 7. U-Shaped Gimbal Yoke Bridge, Bearing Pins & Machined Pivot Cap ---
  vec2 yLoc = vec2(dot(p - pivot, dir), dot(p - pivot, perp));
  float dYoke = sdRoundBox(yLoc, vec2(0.036, 0.068), 0.010);
  if (dYoke < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dYoke);
    float lit = 0.5 + 0.5 * (-yLoc.y / 0.068);
    vec3 ym = mix(vec3(0.08, 0.084, 0.096), vec3(0.26, 0.27, 0.31), lit) + matteGrain;
    // Left & right brushed bearing adjustment pins
    float pL = 1.0 - smoothstep(0.006, 0.009, length(yLoc - vec2(0.0, -0.052)));
    float pR = 1.0 - smoothstep(0.006, 0.009, length(yLoc - vec2(0.0,  0.052)));
    ym = mix(ym, vec3(0.62, 0.64, 0.68) * (0.65 + 0.45 * lit), max(pL, pR) * 0.85);
    // Subtle cool-steel rim separation on dark yoke outer edge
    ym += vec3(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, dYoke) * 0.09;
    acc = vec4(ym * a, a) + acc * (1.0 - a);
  }

  float dCap = length(p - pivot) - 0.036;
  if (dCap < 0.005) {
    float a = 1.0 - smoothstep(-0.0022, 0.0022, dCap);
    vec2 rel = (p - pivot) / 0.036;
    float rC = length(rel);
    float light = 0.52 + 0.48 * dot(rel, keyXY);
    vec3 cm = mix(vec3(0.28, 0.29, 0.33), vec3(0.86, 0.88, 0.91), clamp(light, 0.0, 1.0));
    float groove = smoothstep(0.55, 0.62, rC) * (1.0 - smoothstep(0.70, 0.78, rC));
    cm *= (1.0 - 0.38 * groove);
    float inner = 1.0 - smoothstep(0.28, 0.34, rC);
    cm = mix(cm, vec3(0.54, 0.56, 0.60) + vec3(0.24) * max(0.0, light - 0.5), inner);
    acc = vec4(cm * a, a) + acc * (1.0 - a);
  }

  fragColor = acc;
}
`;
