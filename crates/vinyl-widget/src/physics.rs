//! Exact 1:1 Rust port of packages/vinyl-core geometry, PlatterMotor, TonearmKinematics,
//! normalized joint disc+tonearm hit-testing, and safe SMTC timeline progress mapping.

use std::time::Duration;

use crate::config::{FinishKind, SpeedPreset};

pub const PLATTER_OUTER: f32 = 0.794;
pub const DISC_MESH_R: f32 = PLATTER_OUTER + 0.012; // 0.806
pub const GROOVE_OUTER: f32 = 0.716;
pub const GROOVE_INNER: f32 = 0.288;

pub const PIVOT_X: f32 = 0.765;
pub const PIVOT_Y: f32 = 0.585;
pub const GIMBAL_R: f32 = 0.110;
pub const ARM_REAR: f32 = 0.165;
pub const ARM_L1: f32 = 0.535;
pub const ARM_L2: f32 = 0.235;
pub const ARM_PHI: f32 = 0.32;
pub const ARM_STYLUS_OFFSET: f32 = ARM_L2;
pub const ARM_ANGLE_PARK: f32 = -0.165;

const ANTI_SKATE_X: f32 = 0.892;
const ANTI_SKATE_Y: f32 = 0.492;
const ANTI_SKATE_R: f32 = 0.036;
const CUE_BASE_X: f32 = 0.858;
const CUE_BASE_Y: f32 = 0.392;
const REST_X: f32 = 0.814_275;
const REST_Y: f32 = 0.289_075;

pub const PLINTH_HALF: f32 = 0.845;
pub const PLINTH_CORNER_R: f32 = 0.090;

/// Nominal resting groove progress when SMTC returns `end <= 0` (e.g., NetEase Cloud Music).
pub const SMTC_NO_DURATION_PROGRESS: f32 = 0.28;

fn arm_leff() -> f32 {
    let u = ARM_L1 + ARM_L2 * ARM_PHI.cos();
    let v = ARM_L2 * ARM_PHI.sin();
    u.hypot(v)
}

fn arm_delta() -> f32 {
    let u = ARM_L1 + ARM_L2 * ARM_PHI.cos();
    let v = ARM_L2 * ARM_PHI.sin();
    v.atan2(u)
}

pub fn angle_for_radius(r: f32) -> f32 {
    let pd = PIVOT_X.hypot(PIVOT_Y);
    let leff = arm_leff();
    let cos_g = ((pd * pd + leff * leff - r * r) / (2.0 * pd * leff)).clamp(-1.0, 1.0);
    let gamma = cos_g.acos();
    PIVOT_X.atan2(PIVOT_Y) - gamma - arm_delta()
}

pub fn angle_for_progress(progress: f32) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    let r = GROOVE_OUTER - p * (GROOVE_OUTER - GROOVE_INNER);
    angle_for_radius(r)
}

#[cfg(test)]
pub fn stylus_pos_for_angle(angle: f32) -> (f32, f32, f32) {
    let eff = angle + arm_delta();
    let x = PIVOT_X - eff.sin() * arm_leff();
    let y = PIVOT_Y - eff.cos() * arm_leff();
    (x, y, x.hypot(y))
}

/// Safe SMTC progress rule:
/// - `end_sec <= 0.0` (e.g., NetEase): lock smoothly to nominal outer-mid groove `0.28`.
/// - `end_sec > 0.0 && is_playing && updated_age_sec >= 0.0`: extrapolate `clamp(pos + age, 0, end)`.
/// - Otherwise (paused or stale/uninitialized timestamp `< 0`): freeze at `clamp(pos / end, 0, 1)`.
pub fn compute_smtc_progress(
    is_playing: bool,
    pos_sec: f64,
    end_sec: f64,
    updated_age_sec: f64,
) -> f32 {
    if !end_sec.is_finite() || end_sec <= 0.0 {
        return SMTC_NO_DURATION_PROGRESS;
    }
    let pos = if pos_sec.is_finite() { pos_sec.max(0.0) } else { 0.0 };
    let effective = if is_playing && updated_age_sec.is_finite() && updated_age_sec >= 0.0 {
        (pos + updated_age_sec).clamp(0.0, end_sec)
    } else {
        pos.clamp(0.0, end_sec)
    };
    (effective / end_sec) as f32
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len2 = (vx * vx + vy * vy).max(1e-6);
    let t = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
    (px - (ax + vx * t)).hypot(py - (ay + vy * t))
}

fn sd_round_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx;
    let qy = py.abs() - by;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Joint normalized hit-test in NDC [-1, 1] (Y-up).
/// - Naked (`has_plinth = false`): disc + gimbal + counterweight + J-arm capsule.
/// - Plinth (`has_plinth = true`): rounded plinth body (`half_extents = 0.845`, `r = 0.090`).
pub fn hit_test_ndc(nx: f32, ny: f32, arm_angle: f32, has_plinth: bool) -> bool {
    if has_plinth {
        return sd_round_box(nx, ny, PLINTH_HALF - PLINTH_CORNER_R, PLINTH_HALF - PLINTH_CORNER_R, PLINTH_CORNER_R) <= 0.0;
    }
    if nx.hypot(ny) <= DISC_MESH_R {
        return true;
    }
    if (nx - PIVOT_X).hypot(ny - PIVOT_Y) <= GIMBAL_R + 0.01 {
        return true;
    }
    let dx = -arm_angle.sin();
    let dy = -arm_angle.cos();
    let fx = -(arm_angle + ARM_PHI).sin();
    let fy = -(arm_angle + ARM_PHI).cos();
    let rear_x = PIVOT_X - dx * (ARM_REAR + 0.03);
    let rear_y = PIVOT_Y - dy * (ARM_REAR + 0.03);
    let knee_x = PIVOT_X + dx * ARM_L1;
    let knee_y = PIVOT_Y + dy * ARM_L1;
    let tip_x = knee_x + fx * (ARM_STYLUS_OFFSET + 0.02);
    let tip_y = knee_y + fy * (ARM_STYLUS_OFFSET + 0.02);
    dist_to_segment(nx, ny, rear_x, rear_y, knee_x, knee_y) <= 0.055
        || dist_to_segment(nx, ny, knee_x, knee_y, tip_x, tip_y) <= 0.06
}

/// Adaptive frame budget: uses 30fps strictly in steady Ambient 6 RPM cruise with settled motor/arm
/// and idle/non-Liquid fluid; boosts instantaneously to 60fps for transitions, higher RPMs, or sloshing Liquid.
pub fn desired_frame_interval(
    speed: SpeedPreset,
    finish: FinishKind,
    motor_steady: bool,
    arm_tracking: bool,
    fluid_active: bool,
    adaptive_30fps_enabled: bool,
) -> Duration {
    if adaptive_30fps_enabled
        && speed == SpeedPreset::Ambient
        && motor_steady
        && arm_tracking
        && !(finish == FinishKind::Liquid && fluid_active)
    {
        Duration::from_nanos(33_333_333)
    } else {
        Duration::from_nanos(16_666_667)
    }
}

/// Exact 1:1 port of `packages/vinyl-core/src/physics/gravity.ts`.
pub struct VirtualGravity {
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub energy: f32,
    vel_x: f32,
    vel_y: f32,
    prev_omega: f32,
}

impl Default for VirtualGravity {
    fn default() -> Self {
        Self {
            tilt_x: 0.0,
            tilt_y: 0.0,
            energy: 1.0,
            vel_x: 0.0,
            vel_y: 0.0,
            prev_omega: 0.0,
        }
    }
}

impl VirtualGravity {
    pub const SLEEP_THRESHOLD: f32 = 0.004;

    pub fn inject_shake(&mut self, ax: f32, ay: f32) {
        let mag = ax.hypot(ay);
        self.vel_x = (self.vel_x + ax.clamp(-4.0, 4.0)).clamp(-6.0, 6.0);
        self.vel_y = (self.vel_y + ay.clamp(-4.0, 4.0)).clamp(-6.0, 6.0);
        self.wake((0.45 + mag * 0.45).min(1.0));
    }

    pub fn wake(&mut self, level: f32) {
        self.energy = self.energy.max(level.clamp(0.0, 1.0));
    }

    pub fn should_step_fluid(&self) -> bool {
        self.energy >= Self::SLEEP_THRESHOLD
    }

    #[cfg(test)]
    pub fn is_settled(&self) -> bool {
        !self.should_step_fluid()
            && self.tilt_x.abs() < 0.002
            && self.tilt_y.abs() < 0.002
            && self.vel_x.hypot(self.vel_y) < 0.004
    }

    pub fn step(&mut self, dt: f32, omega: f32) {
        let safe_dt = dt.clamp(0.0, 0.05);
        let d_omega = (omega - self.prev_omega).abs();
        self.prev_omega = omega;
        if d_omega > 0.03 {
            self.wake((d_omega * 0.85).min(1.0));
        }

        let k = 38.0f32;
        let c = 7.2f32;
        let ax = -k * self.tilt_x - c * self.vel_x;
        let ay = -k * self.tilt_y - c * self.vel_y;
        self.vel_x += ax * safe_dt;
        self.vel_y += ay * safe_dt;
        self.tilt_x = (self.tilt_x + self.vel_x * safe_dt).clamp(-0.95, 0.95);
        self.tilt_y = (self.tilt_y + self.vel_y * safe_dt).clamp(-0.95, 0.95);

        let speed = self.vel_x.hypot(self.vel_y);
        if speed > 0.025 {
            self.energy = self.energy.max((speed * 0.7).min(1.0));
        } else {
            self.energy *= (-safe_dt / 1.15).exp();
            if self.energy < Self::SLEEP_THRESHOLD {
                self.energy = 0.0;
                self.tilt_x = 0.0;
                self.tilt_y = 0.0;
                self.vel_x = 0.0;
                self.vel_y = 0.0;
            }
        }
    }
}

pub struct PlatterMotor {
    pub is_powered: bool,
    pub preset: SpeedPreset,
    pub theta: f32,
    pub norm_speed: f32,
    pub visual_omega: f32,
    current_target_omega: f32,
}

impl PlatterMotor {
    pub fn new(preset: SpeedPreset) -> Self {
        let target = preset.omega_rad_s();
        Self {
            is_powered: false,
            preset,
            theta: 0.0,
            norm_speed: 0.0,
            visual_omega: 0.0,
            current_target_omega: target,
        }
    }

    pub fn set_preset(&mut self, preset: SpeedPreset) {
        self.preset = preset;
    }

    pub fn is_settled(&self) -> bool {
        !self.is_powered && self.norm_speed.abs() < 0.002 && self.visual_omega.abs() < 0.004
    }

    pub fn is_steady_speed(&self) -> bool {
        let target_norm = if self.is_powered { 1.0 } else { 0.0 };
        let target_omega = self.preset.omega_rad_s();
        (self.norm_speed - target_norm).abs() < 0.01
            && (self.current_target_omega - target_omega).abs() < 0.01
    }

    pub fn step(&mut self, dt: f32) {
        let safe_dt = dt.clamp(0.0, 0.05);
        let target_norm = if self.is_powered { 1.0 } else { 0.0 };
        let tau = if self.is_powered { 0.24 } else { 0.42 };
        let alpha = 1.0 - (-safe_dt / tau).exp();
        self.norm_speed += (target_norm - self.norm_speed) * alpha;
        if !self.is_powered && self.norm_speed.abs() < 0.0015 {
            self.norm_speed = 0.0;
        }

        let target_omega = self.preset.omega_rad_s();
        let o_alpha = 1.0 - (-safe_dt / 0.16).exp();
        self.current_target_omega += (target_omega - self.current_target_omega) * o_alpha;

        self.visual_omega = self.norm_speed * self.current_target_omega;
        self.theta = (self.theta + self.visual_omega * safe_dt).rem_euclid(std::f32::consts::TAU);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmState {
    Parked,
    Lifting,
    Slewing,
    Dropping,
    Tracking,
    RunoutLift,
    Returning,
}

pub struct TonearmKinematics {
    pub state: ArmState,
    pub angle: f32,
    pub angle_vel: f32,
    pub lift_height: f32,
    pub lift_vel: f32,
    target_angle: f32,
}

impl Default for TonearmKinematics {
    fn default() -> Self {
        Self {
            state: ArmState::Parked,
            angle: ARM_ANGLE_PARK,
            angle_vel: 0.0,
            lift_height: 1.0,
            lift_vel: 0.0,
            target_angle: ARM_ANGLE_PARK,
        }
    }
}

impl TonearmKinematics {
    pub fn is_tracking(&self) -> bool {
        self.state == ArmState::Tracking
    }

    pub fn is_settled(&self) -> bool {
        self.state == ArmState::Parked
            && (self.angle - ARM_ANGLE_PARK).abs() < 0.001
            && (self.lift_height - 1.0).abs() < 0.002
    }

    pub fn command_play(&mut self, progress: f32) {
        self.target_angle = angle_for_progress(progress);
        if self.state == ArmState::Tracking {
            return;
        }
        self.state = if self.lift_height < 0.82 {
            ArmState::Lifting
        } else {
            ArmState::Slewing
        };
    }

    pub fn command_park(&mut self) {
        if self.state == ArmState::Parked {
            return;
        }
        self.target_angle = ARM_ANGLE_PARK;
        self.state = if self.lift_height < 0.82 {
            ArmState::RunoutLift
        } else {
            ArmState::Returning
        };
    }

    pub fn sync_track_progress(&mut self, progress: f32) {
        if self.state == ArmState::Tracking {
            self.target_angle = angle_for_progress(progress);
        }
    }

    /// Snaps the tonearm directly onto the groove for deterministic CLI preview captures.
    pub fn snap_tracking(&mut self, progress: f32) {
        let ang = angle_for_progress(progress);
        self.state = ArmState::Tracking;
        self.angle = ang;
        self.target_angle = ang;
        self.lift_height = 0.0;
        self.angle_vel = 0.0;
        self.lift_vel = 0.0;
    }

    fn spring_step(pos: f32, vel: f32, target: f32, omega_n: f32, dt: f32) -> (f32, f32) {
        let x = pos - target;
        let exp = (-omega_n * dt).exp();
        let temp = (vel + omega_n * x) * dt;
        let new_vel = (vel - omega_n * temp) * exp;
        let new_pos = target + (x + temp) * exp;
        (new_pos, new_vel)
    }

    pub fn step(&mut self, dt: f32) {
        let safe_dt = dt.clamp(0.0, 0.05);
        match self.state {
            ArmState::Parked => {
                self.angle = ARM_ANGLE_PARK;
                self.angle_vel = 0.0;
                self.lift_height = 1.0;
                self.lift_vel = 0.0;
            }
            ArmState::Lifting => {
                (self.lift_height, self.lift_vel) =
                    Self::spring_step(self.lift_height, self.lift_vel, 1.0, 26.0, safe_dt);
                if self.lift_height >= 0.94 {
                    self.lift_height = 1.0;
                    self.lift_vel = 0.0;
                    self.state = ArmState::Slewing;
                }
            }
            ArmState::Slewing => {
                (self.lift_height, self.lift_vel) =
                    Self::spring_step(self.lift_height, self.lift_vel, 1.0, 20.0, safe_dt);
                (self.angle, self.angle_vel) =
                    Self::spring_step(self.angle, self.angle_vel, self.target_angle, 14.0, safe_dt);
                if (self.angle - self.target_angle).abs() < 0.004 && self.angle_vel.abs() < 0.02 {
                    self.angle = self.target_angle;
                    self.angle_vel = 0.0;
                    self.state = ArmState::Dropping;
                }
            }
            ArmState::Dropping => {
                (self.angle, self.angle_vel) =
                    Self::spring_step(self.angle, self.angle_vel, self.target_angle, 18.0, safe_dt);
                (self.lift_height, self.lift_vel) =
                    Self::spring_step(self.lift_height, self.lift_vel, 0.0, 21.0, safe_dt);
                if self.lift_height <= 0.025 {
                    self.lift_height = 0.0;
                    self.lift_vel = 0.0;
                    self.angle = self.target_angle;
                    self.angle_vel = 0.0;
                    self.state = ArmState::Tracking;
                }
            }
            ArmState::Tracking => {
                self.lift_height = 0.0;
                let alpha = 1.0 - (-safe_dt / 0.08).exp();
                self.angle += (self.target_angle - self.angle) * alpha;
            }
            ArmState::RunoutLift => {
                (self.lift_height, self.lift_vel) =
                    Self::spring_step(self.lift_height, self.lift_vel, 1.0, 24.0, safe_dt);
                if self.lift_height >= 0.94 {
                    self.lift_height = 1.0;
                    self.lift_vel = 0.0;
                    self.state = ArmState::Returning;
                }
            }
            ArmState::Returning => {
                (self.lift_height, self.lift_vel) =
                    Self::spring_step(self.lift_height, self.lift_vel, 1.0, 20.0, safe_dt);
                (self.angle, self.angle_vel) =
                    Self::spring_step(self.angle, self.angle_vel, ARM_ANGLE_PARK, 12.0, safe_dt);
                if (self.angle - ARM_ANGLE_PARK).abs() < 0.004 && self.angle_vel.abs() < 0.02 {
                    self.angle = ARM_ANGLE_PARK;
                    self.angle_vel = 0.0;
                    self.lift_height = 1.0;
                    self.lift_vel = 0.0;
                    self.state = ArmState::Parked;
                }
            }
        }
    }

    pub fn display_angle(&self, theta: f32) -> f32 {
        let wobble = if self.is_tracking() {
            theta.sin() * 0.0019 // ~0.11 deg eccentric groove breathing
        } else {
            0.0
        };
        self.angle + wobble
    }
}

/// Compute tight dynamic OBB quad (4 vertices as [x, y] pairs, triangle-strip order) enclosing
/// the J-curve tonearm, 3-tier shadows, and (when `has_plinth`) anti-skate/cueing/rest hardware.
pub fn compute_tonearm_obb(arm_angle: f32, lift_height: f32, has_plinth: bool) -> [[f32; 2]; 4] {
    let dx = -arm_angle.sin();
    let dy = -arm_angle.cos();
    let px = -dy;
    let py = dx;

    let fa = arm_angle + ARM_PHI;
    let fx = -fa.sin();
    let fy = -fa.cos();

    let sx = 0.036 * (1.0 + lift_height * 0.45);
    let sy = -0.048 * (1.0 + lift_height * 0.45);
    let blur_pad = 0.056;

    let mut min_u = -ARM_REAR - 0.085;
    let mut max_u = ARM_L1 + 0.06;
    let mut min_v = -GIMBAL_R - 0.04;
    let mut max_v = GIMBAL_R + 0.04;

    let mut test = |wx: f32, wy: f32, pad: f32| {
        let rx = wx - PIVOT_X;
        let ry = wy - PIVOT_Y;
        let u = rx * dx + ry * dy;
        let v = rx * px + ry * py;
        min_u = min_u.min(u - pad);
        max_u = max_u.max(u + pad);
        min_v = min_v.min(v - pad);
        max_v = max_v.max(v + pad);
    };

    let zs = 1.0 + lift_height * 0.016;
    let knee_x = PIVOT_X + dx * ARM_L1 * zs;
    let knee_y = PIVOT_Y + dy * ARM_L1 * zs;
    let tip_x = knee_x + fx * (ARM_STYLUS_OFFSET + 0.05) * zs;
    let tip_y = knee_y + fy * (ARM_STYLUS_OFFSET + 0.05) * zs;
    let lift_x = tip_x - fy * 0.095;
    let lift_y = tip_y + fx * 0.095;

    test(tip_x, tip_y, 0.058);
    test(lift_x, lift_y, 0.048);
    test(tip_x + sx, tip_y + sy, blur_pad);
    test(knee_x + sx, knee_y + sy, blur_pad);
    test(PIVOT_X + sx, PIVOT_Y + sy, GIMBAL_R + blur_pad);
    test(
        PIVOT_X - dx * ARM_REAR * zs + sx,
        PIVOT_Y - dy * ARM_REAR * zs + sy,
        0.055 + blur_pad,
    );
    if has_plinth {
        test(ANTI_SKATE_X, ANTI_SKATE_Y, ANTI_SKATE_R + 0.045);
        test(CUE_BASE_X, CUE_BASE_Y, 0.055);
        test(CUE_BASE_X + 0.05, CUE_BASE_Y, 0.055);
        test(REST_X, REST_Y, 0.065);
    }

    [
        [PIVOT_X + dx * min_u + px * min_v, PIVOT_Y + dy * min_u + py * min_v],
        [PIVOT_X + dx * max_u + px * min_v, PIVOT_Y + dy * max_u + py * min_v],
        [PIVOT_X + dx * min_u + px * max_v, PIVOT_Y + dy * min_u + py * max_v],
        [PIVOT_X + dx * max_u + px * max_v, PIVOT_Y + dy * max_u + py * max_v],
    ]
}
