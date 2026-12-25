@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@location(0) pos: vec2<f32>) -> VsOut {
  var out: VsOut;
  out.pos = vec4<f32>(pos * u.plinth_scale, 0.0, 1.0);
  out.ndc = pos;
  return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let p = in.ndc;
  let pivot = ARM_PIVOT;
  let dir = vec2<f32>(-sin(u.arm_angle), -cos(u.arm_angle));
  let perp = vec2<f32>(-dir.y, dir.x);

  let fore_ang = u.arm_angle + ARM_PHI;
  let f_dir = vec2<f32>(-sin(fore_ang), -cos(fore_ang));
  let f_perp = vec2<f32>(-f_dir.y, f_dir.x);

  let z_scale = 1.0 + u.lift_height * 0.016;
  let pa = pivot + (p - pivot) / z_scale;

  let p_rear = pivot - dir * ARM_REAR;
  let p_knee = pivot + dir * ARM_L1;
  let t_fillet = ARM_FILLET_R * tan(ARM_PHI * 0.5);
  let p_t1 = p_knee - dir * t_fillet;
  let p_t2 = p_knee + f_dir * t_fillet;
  let p_arc_c = p_t1 - perp * ARM_FILLET_R;
  let p_collar = p_knee + f_dir * HEADSHELL_COLLAR_OFF;
  let p_head = p_knee + f_dir * HEADSHELL_CENTER_OFF;
  let p_stylus = p_knee + f_dir * ARM_STYLUS_OFF;

  let key_xy = normalize(vec2<f32>(-0.56 + u.tilt_x * 0.35, 0.60 + u.tilt_y * 0.35));
  let cw_center = pivot - dir * (ARM_REAR - 0.032);
  let tilt = vec2<f32>(u.tilt_x, u.tilt_y);

  // --- 3-Tier Elevation Shadows (bottom-right +x, -y) ---
  let ao_off = vec2<f32>(0.006, -0.008);
  var d_ao_base = length(p - ao_off - pivot) - (GIMBAL_R * 0.99);
  if (u.has_plinth > 0.5) {
    d_ao_base = min(d_ao_base, length(p - ao_off - ANTI_SKATE_POS) - ANTI_SKATE_R);
    d_ao_base = min(d_ao_base, length(p - ao_off - CUE_BASE_POS) - 0.019);
    let cue_ang_sh = mix(-0.42, 0.22, u.lift_height);
    let cue_end_sh = CUE_BASE_POS + vec2<f32>(cos(cue_ang_sh), sin(cue_ang_sh)) * 0.044;
    d_ao_base = min(d_ao_base, sd_segment(p - ao_off, CUE_BASE_POS, cue_end_sh) - 0.006);
    d_ao_base = min(d_ao_base, length(p - ao_off - REST_POS) - 0.024);
  }
  let ao_a = (1.0 - smoothstep(-0.004, 0.017, d_ao_base)) * 0.56;

  let tube_sh_off = vec2<f32>(0.034, -0.044) * (1.0 + u.lift_height * 0.25) - tilt * 0.012;
  let st = pa - tube_sh_off;
  let ds_main = sd_segment(st, p_rear, p_t1) - 0.0145;
  let ds_fore = sd_segment(st, p_t2, p_collar) - 0.0138;
  let q_sh = st - p_arc_c;
  var ds_arc = 10.0;
  if (dot(q_sh, dir) >= 0.0 && dot(q_sh, f_dir) <= 0.0) {
    ds_arc = abs(length(q_sh) - ARM_FILLET_R) - 0.0140;
  }
  let ds_tube = min(min(ds_main, ds_fore), ds_arc);
  let cw_sh_loc = vec2<f32>(dot(st - cw_center, dir), dot(st - cw_center, perp));
  let ds_cw = sd_round_box(cw_sh_loc, vec2<f32>(0.046, 0.040), 0.008);
  let tube_sh_a = (1.0 - smoothstep(-0.004, 0.038, min(ds_tube, ds_cw))) * 0.28;

  let head_sh_off = mix(vec2<f32>(0.009, -0.012), vec2<f32>(0.036, -0.048), u.lift_height) - tilt * 0.010;
  let sh = pa - head_sh_off;
  let sh_loc = vec2<f32>(dot(sh - p_head, f_dir), dot(sh - p_head, f_perp));
  let ds_head = sd_round_box(sh_loc, vec2<f32>(0.055, 0.024), 0.007);
  let fl_s0 = p_head + f_dir * 0.010 + f_perp * 0.021;
  let fl_sm = p_head + f_dir * 0.028 + f_perp * 0.052;
  let fl_s1 = p_head + f_dir * 0.016 + f_perp * 0.072;
  let ds_lift = min(sd_segment(sh, fl_s0, fl_sm), sd_segment(sh, fl_sm, fl_s1)) - 0.0048;
  let head_blur = mix(0.014, 0.046, u.lift_height);
  let head_sh_a = (1.0 - smoothstep(-0.003, head_blur, min(ds_head, ds_lift))) * mix(0.48, 0.24, u.lift_height);

  let d_contact = length(pa - p_stylus - vec2<f32>(0.004, -0.006) * u.lift_height);
  let contact_a = (1.0 - smoothstep(0.003, mix(0.019, 0.042, u.lift_height), d_contact)) * mix(0.54, 0.05, u.lift_height);

  let shadow_a = clamp(max(max(ao_a, tube_sh_a), max(head_sh_a, contact_a)) + 0.14 * min(tube_sh_a, head_sh_a), 0.0, 0.68);
  var acc = vec4<f32>(0.0, 0.0, 0.0, shadow_a);
  let matte_grain = (hash12(in.pos.xy) - 0.5) * 0.022;

  // --- Plinth Secondary Hardware (visible strictly when u.has_plinth > 0.5) ---
  if (u.has_plinth > 0.5) {
    let park_ang = -0.165;
    let p_dir = vec2<f32>(-sin(park_ang), -cos(park_ang));
    let p_perp = vec2<f32>(-p_dir.y, p_dir.x);
    let r_loc = vec2<f32>(dot(p - REST_POS, p_dir), dot(p - REST_POS, p_perp));
    let d_rest_base = length(r_loc) - 0.022;
    let d_prongs = sd_round_box(vec2<f32>(r_loc.x, abs(r_loc.y) - 0.0185), vec2<f32>(0.0115, 0.0056), 0.0024);
    let d_clasp = sd_round_box(r_loc - vec2<f32>(0.004, 0.0225), vec2<f32>(0.0045, 0.0032), 0.0014);
    let d_rest = min(min(d_rest_base, d_prongs), d_clasp);
    if (d_rest < 0.005) {
      let a = 1.0 - smoothstep(-0.002, 0.002, d_rest);
      let rel = r_loc / 0.022;
      let lit = 0.5 + 0.5 * dot(p - REST_POS, key_xy) / 0.024;
      var rc = mix(vec3<f32>(0.055, 0.058, 0.066), vec3<f32>(0.20, 0.21, 0.24), clamp(lit, 0.0, 1.0)) + matte_grain;
      let trough = (1.0 - smoothstep(0.010, 0.0135, abs(r_loc.y))) *
                   (1.0 - smoothstep(0.012, 0.018, abs(r_loc.x)));
      rc = mix(rc, vec3<f32>(0.022, 0.024, 0.029) + matte_grain * 0.5, trough * 0.92);
      let prong_mask = 1.0 - smoothstep(-0.0012, 0.0018, min(d_prongs, d_clasp));
      var pc = mix(vec3<f32>(0.14, 0.15, 0.17), vec3<f32>(0.56, 0.58, 0.62), clamp(0.35 + 0.65 * (0.5 - r_loc.y * 18.0), 0.0, 1.0));
      let bp = (abs(r_loc.y) - 0.0155) / 0.0032;
      let bevel_p = exp(-bp * bp) * (1.0 - smoothstep(0.010, 0.014, abs(r_loc.x)));
      pc = pc + vec3<f32>(0.26) * bevel_p * max(0.2, 0.6 - r_loc.y * 14.0);
      rc = mix(rc, pc, prong_mask * 0.92);
      rc = rc + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, d_rest) * 0.09;
      let ring = smoothstep(0.78, 0.94, length(rel));
      rc = rc + vec3<f32>(0.10) * ring * max(0.0, dot(normalize(p - REST_POS + vec2<f32>(1e-5)), key_xy));
      acc = vec4<f32>(rc * a, a) + acc * (1.0 - a);
    }

    let d_as = length(p - ANTI_SKATE_POS) - ANTI_SKATE_R;
    if (d_as < 0.005) {
      let a = 1.0 - smoothstep(-0.002, 0.002, d_as);
      let rel = p - ANTI_SKATE_POS;
      let rn = length(rel) / ANTI_SKATE_R;
      let ang = atan2(rel.y, rel.x);
      let lit = 0.5 + 0.5 * dot(normalize(rel + vec2<f32>(1e-5)), key_xy);
      let knurl = 0.90 + 0.10 * sin(ang * 28.0) * smoothstep(0.76, 0.84, rn);
      var as_col = mix(vec3<f32>(0.075, 0.078, 0.088), vec3<f32>(0.32, 0.34, 0.38), lit) * knurl + matte_grain;
      let face = 1.0 - smoothstep(0.68, 0.74, rn);
      as_col = mix(as_col, mix(vec3<f32>(0.10, 0.105, 0.118), vec3<f32>(0.26, 0.27, 0.31), lit) + matte_grain, face);
      let tick_ang = fract((ang + 2.356) / (TAU / 12.0));
      let tick = (1.0 - smoothstep(0.05, 0.12, abs(tick_ang - 0.5))) *
                 smoothstep(0.46, 0.50, rn) * (1.0 - smoothstep(0.64, 0.68, rn)) *
                 step(-1.4, sin(ang - 0.3));
      as_col = mix(as_col, vec3<f32>(0.86, 0.86, 0.82), tick * 0.78);
      let ptr_pos = vec2<f32>(-0.42, 0.32) * ANTI_SKATE_R;
      let ptr_dot = 1.0 - smoothstep(0.0025, 0.0055, length(rel - ptr_pos));
      as_col = mix(as_col, vec3<f32>(0.92, 0.62, 0.34), ptr_dot);
      let rim = smoothstep(0.88, 0.97, rn);
      as_col = as_col + vec3<f32>(0.28) * rim * max(0.0, dot(normalize(rel + vec2<f32>(1e-5)), key_xy));
      acc = vec4<f32>(as_col * a, a) + acc * (1.0 - a);
    }

    let d_cue_base = length(p - CUE_BASE_POS) - 0.017;
    if (d_cue_base < 0.004) {
      let a = 1.0 - smoothstep(-0.002, 0.002, d_cue_base);
      let rel = (p - CUE_BASE_POS) / 0.017;
      let lit = 0.5 + 0.5 * dot(rel, key_xy);
      var cb = mix(vec3<f32>(0.075, 0.079, 0.090), vec3<f32>(0.32, 0.34, 0.38), lit) + matte_grain;
      cb = cb + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, d_cue_base) * 0.10;
      acc = vec4<f32>(cb * a, a) + acc * (1.0 - a);
    }
    let cue_ang = mix(-0.42, 0.22, u.lift_height);
    let c_dir = vec2<f32>(cos(cue_ang), sin(cue_ang));
    let c_perp = vec2<f32>(-c_dir.y, c_dir.x);
    let cue_end = CUE_BASE_POS + c_dir * 0.044;
    let d_cue_arm = sd_segment(p, CUE_BASE_POS, cue_end) - 0.0044;
    let pad_loc = vec2<f32>(dot(p - cue_end, c_dir), dot(p - cue_end, c_perp));
    let d_cue_pad = sd_round_box(pad_loc, vec2<f32>(0.0105, 0.0062), 0.0038);
    let d_cue = min(d_cue_arm, d_cue_pad);
    if (d_cue < 0.004) {
      let a = 1.0 - smoothstep(-0.002, 0.002, d_cue);
      let c_cyl = clamp(dot(p - CUE_BASE_POS, c_perp) / 0.0044, -1.0, 1.0);
      let cd = (c_cyl - 0.28) / 0.55;
      let arm_col = mix(vec3<f32>(0.24, 0.25, 0.29), vec3<f32>(0.78, 0.80, 0.84), exp(-cd * cd));
      let pad_lit = 0.5 + 0.5 * dot(normalize(p - cue_end + vec2<f32>(1e-5)), key_xy);
      var pad_col = mix(vec3<f32>(0.055, 0.058, 0.066), vec3<f32>(0.20, 0.21, 0.24), pad_lit) + matte_grain;
      pad_col = pad_col + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.0035, -0.0008, d_cue_pad) * 0.12;
      let ca = select(arm_col, pad_col, d_cue_pad < d_cue_arm);
      acc = vec4<f32>(ca * a, a) + acc * (1.0 - a);
    }
  }

  // 1. Machined Gimbal Housing Base
  let d_base = length(p - pivot) - GIMBAL_R;
  if (d_base < 0.006) {
    let a = 1.0 - smoothstep(-0.0025, 0.0025, d_base);
    let rel = p - pivot;
    let rn = length(rel) / GIMBAL_R;
    let nr = normalize(rel + vec2<f32>(1e-5, 0.0));
    let grad = 0.5 + 0.5 * dot(nr, key_xy);
    let lathe = 0.96 + 0.04 * sin(rn * 92.0);
    var ring = mix(vec3<f32>(0.085, 0.09, 0.102), vec3<f32>(0.54, 0.56, 0.61), pow(max(grad, 0.0), 1.45)) * lathe + matte_grain;
    let moat = smoothstep(0.66, 0.72, rn) * (1.0 - smoothstep(0.84, 0.90, rn));
    ring = mix(ring, vec3<f32>(0.036, 0.038, 0.044) + matte_grain * 0.8, moat * 0.90);
    let bd = (rn - 0.54) / 0.045;
    let bevel = exp(-bd * bd);
    ring = ring + vec3<f32>(0.18, 0.19, 0.21) * bevel * (0.35 + 0.65 * grad);
    let outer_ch = smoothstep(0.92, 0.985, rn);
    ring = ring + vec3<f32>(0.30) * outer_ch * max(0.0, dot(nr, key_xy));
    acc = vec4<f32>(ring * a, a) + acc * (1.0 - a);
  }

  // 2. Smooth C1 Fillet Arc J-Curve Brushed Aluminum Tube
  let d_main = sd_segment(pa, p_rear + dir * 0.015, p_t1) - 0.0142;
  let d_fore = sd_segment(pa, p_t2, p_collar) - 0.0136;
  let q_arc = pa - p_arc_c;
  var d_arc = 10.0;
  if (dot(q_arc, dir) >= 0.0 && dot(q_arc, f_dir) <= 0.0) {
    d_arc = abs(length(q_arc) - ARM_FILLET_R) - 0.0139;
  }
  let d_tube = min(min(d_main, d_fore), d_arc);
  if (d_tube < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_tube);
    var cyl = 0.0;
    if (d_arc <= d_main && d_arc <= d_fore) {
      cyl = clamp((length(q_arc) - ARM_FILLET_R) / 0.0139, -1.0, 1.0);
    } else if (d_main <= d_fore) {
      cyl = clamp(dot(pa - p_t1, perp) / 0.0142, -1.0, 1.0);
    } else {
      cyl = clamp(dot(pa - p_t2, f_perp) / 0.0136, -1.0, 1.0);
    }
    let h1 = (cyl + 0.34) / 0.28;
    let hi_band = exp(-h1 * h1);
    let r1 = (cyl - 0.68) / 0.28;
    let rim_back = exp(-r1 * r1) * 0.26;
    var tm = mix(vec3<f32>(0.16, 0.17, 0.20), vec3<f32>(0.95, 0.96, 0.99), hi_band) + vec3<f32>(0.45) * rim_back;
    let over_disc = 1.0 - smoothstep(DISC_R - 0.08, DISC_R + 0.02, length(pa));
    var bounce_col = mix(u.swirl_accent.rgb, u.rim_highlight.rgb, 0.45);
    if (u.finish_id == 2) {
      bounce_col = mix(bounce_col, vec3<f32>(0.55) + 0.35 * cos(TAU * (length(pa) * 2.4 + vec3<f32>(0.0, 0.33, 0.67))), 0.42);
    }
    tm = mix(tm, tm + bounce_col * 0.45, over_disc * smoothstep(-0.1, 0.8, cyl) * 0.14);
    let under_yoke = 1.0 - smoothstep(0.052, 0.105, length(pa - pivot));
    tm = tm * (1.0 - 0.24 * under_yoke);
    acc = vec4<f32>(tm * a, a) + acc * (1.0 - a);
  }

  // 3. Knurled Rear Counterweight w/ 1px Calibration Ticks
  let cw_loc = vec2<f32>(dot(pa - cw_center, dir), dot(pa - cw_center, perp));
  let d_cw = sd_round_box(cw_loc, vec2<f32>(0.046, 0.040), 0.007);
  if (d_cw < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_cw);
    let cyl = clamp(cw_loc.y / 0.040, -1.0, 1.0);
    let lit_cyl = sqrt(max(0.0, 1.0 - cyl * cyl)) * (0.48 + 0.52 * (-cyl));
    let knurl = 0.89 + 0.11 * sin(cw_loc.x * 520.0) * (1.0 - smoothstep(0.012, 0.022, cw_loc.x));
    var cw_col = mix(vec3<f32>(0.09, 0.094, 0.106), vec3<f32>(0.76, 0.78, 0.82), pow(max(lit_cyl, 0.0), 1.25)) * knurl + matte_grain;
    let dial = smoothstep(0.022, 0.026, cw_loc.x) * (1.0 - smoothstep(0.040, 0.044, cw_loc.x));
    cw_col = mix(cw_col, vec3<f32>(0.052, 0.055, 0.062) + matte_grain * 0.8, dial * 0.94);
    let tick_mark = (1.0 - smoothstep(0.0012, 0.0028, abs(fract(cw_loc.y * 85.0) - 0.5) * 0.012)) *
                    smoothstep(0.027, 0.030, cw_loc.x) * (1.0 - smoothstep(0.038, 0.041, cw_loc.x));
    cw_col = mix(cw_col, vec3<f32>(0.88, 0.88, 0.84), tick_mark * 0.72 * smoothstep(-0.85, 0.4, -cyl));
    cw_col = cw_col + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.006, -0.001, d_cw) * 0.12;
    acc = vec4<f32>(cw_col * a, a) + acc * (1.0 - a);
  }

  // 4. Knurled Metallic Bayonet Locking Collar
  let col_loc = vec2<f32>(dot(pa - p_collar, f_dir), dot(pa - p_collar, f_perp));
  let d_collar = sd_round_box(col_loc, vec2<f32>(0.020, 0.021), 0.004);
  if (d_collar < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_collar);
    let cyl = clamp(col_loc.y / 0.021, -1.0, 1.0);
    let knurl = 0.88 + 0.12 * sin(col_loc.x * 640.0);
    let cd = (cyl + 0.30) / 0.36;
    var cm = mix(vec3<f32>(0.11, 0.116, 0.130), vec3<f32>(0.88, 0.90, 0.93), exp(-cd * cd)) * knurl;
    let end_line = smoothstep(0.014, 0.019, abs(col_loc.x));
    cm = cm * (1.0 - 0.45 * end_line);
    acc = vec4<f32>(cm * a, a) + acc * (1.0 - a);
  }

  // 5. Brushed-Silver Curved J-Hook Finger Lift
  let fl0 = p_head + f_dir * 0.010 + f_perp * 0.020;
  let fl1 = p_head + f_dir * 0.028 + f_perp * 0.052;
  let fl2 = p_head + f_dir * 0.016 + f_perp * 0.072;
  let d_seg1 = sd_segment(pa, fl0, fl1) - 0.0048;
  let d_seg2 = sd_segment(pa, fl1, fl2) - 0.0048;
  let d_lift = min(d_seg1, d_seg2);
  let d_knob = length(pa - fl2) - 0.0068;
  let d_fl = min(d_lift, d_knob);
  if (d_fl < 0.0045) {
    let a = 1.0 - smoothstep(-0.0028, 0.0028, d_fl);
    let fl_t = select(normalize(fl2 - fl1), normalize(fl1 - fl0), d_seg1 <= d_seg2);
    let fl_n = vec2<f32>(-fl_t.y, fl_t.x);
    let fl_ref = select(fl1, fl0, d_seg1 <= d_seg2);
    let fl_cyl = clamp(dot(pa - fl_ref, fl_n) / 0.0048, -1.0, 1.0);
    let lit_side = dot(fl_n * fl_cyl, key_xy);
    let fd = (lit_side - 0.38) / 0.56;
    var lm = mix(vec3<f32>(0.18, 0.19, 0.22), vec3<f32>(0.76, 0.78, 0.82), exp(-fd * fd));
    if (d_knob < d_lift) {
      let kr = (pa - fl2) / 0.0068;
      let k_lit = 0.5 + 0.5 * dot(kr, key_xy);
      lm = mix(vec3<f32>(0.20, 0.21, 0.25), vec3<f32>(0.74, 0.76, 0.80), k_lit);
    }
    lm = lm * mix(0.68, 1.0, smoothstep(0.0, 0.016, length(pa - fl0)));
    acc = vec4<f32>(lm * a, a) + acc * (1.0 - a);
  }

  // 6. De-Robotized Matte-Obsidian Headshell w/ Oblong Slots & Bevelled Copper Ring
  let h_loc = vec2<f32>(dot(pa - p_head, f_dir), dot(pa - p_head, f_perp));
  let d_head = sd_round_box(h_loc, vec2<f32>(0.055, 0.024), 0.0065);
  if (d_head < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_head);
    let cyl_h = clamp(h_loc.y / 0.024, -1.0, 1.0);
    let top_grad = 0.5 + 0.5 * (-cyl_h);
    var hm = mix(vec3<f32>(0.068, 0.071, 0.082), vec3<f32>(0.22, 0.23, 0.27), pow(max(top_grad, 0.0), 1.15)) + matte_grain;
    let edge_hi = smoothstep(-0.024, -0.017, h_loc.y) * (1.0 - smoothstep(-0.017, -0.010, h_loc.y));
    hm = hm + vec3<f32>(0.24, 0.25, 0.29) * edge_hi;
    let slot1 = 1.0 - smoothstep(0.0026, 0.0040, sd_round_box(h_loc - vec2<f32>(-0.014, -0.011), vec2<f32>(0.012, 0.0012), 0.001));
    let slot2 = 1.0 - smoothstep(0.0026, 0.0040, sd_round_box(h_loc - vec2<f32>(-0.014,  0.011), vec2<f32>(0.012, 0.0012), 0.001));
    hm = mix(hm, vec3<f32>(0.028, 0.030, 0.036), max(slot1, slot2) * 0.90);
    let screw1 = 1.0 - smoothstep(0.0024, 0.0038, length(h_loc - vec2<f32>(-0.012, -0.011)));
    let screw2 = 1.0 - smoothstep(0.0024, 0.0038, length(h_loc - vec2<f32>(-0.012,  0.011)));
    hm = mix(hm, vec3<f32>(0.32, 0.34, 0.38) * (0.65 + 0.55 * top_grad), max(screw1, screw2) * 0.82);

    let stripe = smoothstep(0.015, 0.0185, h_loc.x) * (1.0 - smoothstep(0.031, 0.0345, h_loc.x));
    let copper_lit = 0.50 + 0.50 * sqrt(max(0.0, 1.0 - cyl_h * cyl_h)) * (0.45 + 0.55 * (-cyl_h));
    let cpd = (cyl_h + 0.32) / 0.26;
    let copper = vec3<f32>(0.84, 0.48, 0.27) * copper_lit + vec3<f32>(0.18, 0.09, 0.03) * exp(-cpd * cpd);
    hm = mix(hm, copper, stripe);
    let groove_line = (1.0 - smoothstep(0.0005, 0.0022, abs(h_loc.x - 0.015))) +
                      (1.0 - smoothstep(0.0005, 0.0022, abs(h_loc.x - 0.0345)));
    hm = hm * (1.0 - 0.55 * clamp(groove_line, 0.0, 1.0));
    let tip_notch = 1.0 - smoothstep(0.0018, 0.0032, sd_segment(h_loc, vec2<f32>(0.044, 0.0), vec2<f32>(0.054, 0.0)));
    hm = mix(hm, vec3<f32>(0.68, 0.65, 0.58), tip_notch * 0.72);
    hm = hm + vec3<f32>(0.75, 0.80, 0.88) * (smoothstep(0.016, 0.024, h_loc.y) + smoothstep(0.046, 0.055, h_loc.x)) * 0.11;
    acc = vec4<f32>(hm * a, a) + acc * (1.0 - a);
  }

  // 7. U-Shaped Gimbal Yoke Bridge, Bearing Pins & Machined Pivot Cap
  let y_loc = vec2<f32>(dot(p - pivot, dir), dot(p - pivot, perp));
  let d_yoke = sd_round_box(y_loc, vec2<f32>(0.036, 0.068), 0.010);
  if (d_yoke < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_yoke);
    let lit = 0.5 + 0.5 * (-y_loc.y / 0.068);
    var ym = mix(vec3<f32>(0.08, 0.084, 0.096), vec3<f32>(0.26, 0.27, 0.31), lit) + matte_grain;
    let p_l = 1.0 - smoothstep(0.006, 0.009, length(y_loc - vec2<f32>(0.0, -0.052)));
    let p_r = 1.0 - smoothstep(0.006, 0.009, length(y_loc - vec2<f32>(0.0,  0.052)));
    ym = mix(ym, vec3<f32>(0.62, 0.64, 0.68) * (0.65 + 0.45 * lit), max(p_l, p_r) * 0.85);
    ym = ym + vec3<f32>(0.75, 0.80, 0.88) * smoothstep(-0.005, -0.001, d_yoke) * 0.09;
    acc = vec4<f32>(ym * a, a) + acc * (1.0 - a);
  }

  let d_cap = length(p - pivot) - 0.036;
  if (d_cap < 0.005) {
    let a = 1.0 - smoothstep(-0.0022, 0.0022, d_cap);
    let rel = (p - pivot) / 0.036;
    let r_c = length(rel);
    let light = 0.52 + 0.48 * dot(rel, key_xy);
    var cm = mix(vec3<f32>(0.28, 0.29, 0.33), vec3<f32>(0.86, 0.88, 0.91), clamp(light, 0.0, 1.0));
    let groove = smoothstep(0.55, 0.62, r_c) * (1.0 - smoothstep(0.70, 0.78, r_c));
    cm = cm * (1.0 - 0.38 * groove);
    let inner = 1.0 - smoothstep(0.28, 0.34, r_c);
    cm = mix(cm, vec3<f32>(0.54, 0.56, 0.60) + vec3<f32>(0.24) * max(0.0, light - 0.5), inner);
    acc = vec4<f32>(cm * a, a) + acc * (1.0 - a);
  }

  return acc;
}
