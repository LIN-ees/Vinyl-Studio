//! Glass Sleeve (`B. Liquid Glass`) geometry, deterministic Extract-Lift-Float state machine,
//! track-switch `960 ms` swap ceremony with `500 ms` debounce & `(title, artist)` dedup,
//! multi-monitor flip compensation, stationary persistence helpers, and tight rectangular `SetWindowRgn`.
//!
//! Reference frame (`size_logical = 260 DIP`, world `1.0 == 130.0 DIP`):
//! - Window: `500 × 260 DIP` (`aspect = 500/260 ≈ 1.923077`), ZERO resize during animation.
//! - Sleeve: `220 × 220 DIP` (`SLEEVE_HALF = 110/130`), Squircle `r = 14 DIP, n = 4.5`.
//!   Right-extract: `x ∈ [20, 240] DIP` (`cx = -120/130`). Left-extract: `x ∈ [260, 480] DIP`.
//! - Disc diameters: `d_base = 204`, `d_float = 198` (`0.971`), `d_lift = 210.1` (`1.03`).
//! - Hard layer-swap invariant: `disc_on_top` ONLY flips when `|dx_dip| >= 214.0` (apex = `222.0`).

use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};

use crate::config::SleeveDirection;

pub const REF_H_DIP: f32 = 260.0;
pub const REF_HALF_DIP: f32 = 130.0;
pub const SLEEVE_W_DIP: f32 = 500.0;
pub const SLEEVE_SIZE_DIP: f32 = 220.0;
pub const SLEEVE_ASPECT: f32 = SLEEVE_W_DIP / REF_H_DIP; // 1.9230769
pub const SLEEVE_HALF: f32 = (SLEEVE_SIZE_DIP * 0.5) / REF_HALF_DIP; // 0.84615385
#[allow(dead_code)]
pub const SLEEVE_CORNER_R: f32 = 14.0 / REF_HALF_DIP; // 0.1076923
pub const SLEEVE_CX_RIGHT: f32 = -120.0 / REF_HALF_DIP; // -0.9230769 (x in [20, 240] DIP)
#[allow(dead_code)]
pub const FLIP_COMP_DIP: f32 = 240.0; // Shift when switching right <-> left extract

pub const DISC_D_BASE_DIP: f32 = 204.0;
pub const DISC_D_FLOAT_DIP: f32 = 198.0;
pub const DISC_D_LIFT_DIP: f32 = 210.1;
pub const DISC_R_BASE_WORLD: f32 = (DISC_D_BASE_DIP * 0.5) / REF_HALF_DIP; // 102/130
pub const DISC_SCALE_BASE: f32 = DISC_R_BASE_WORLD / 0.745; // pure vinyl DISC_R=0.745
pub const DISC_SCALE_FLOAT: f32 = DISC_D_FLOAT_DIP / DISC_D_BASE_DIP; // 0.970588
pub const DISC_SCALE_LIFT: f32 = DISC_D_LIFT_DIP / DISC_D_BASE_DIP; // 1.029902
pub const SLEEVE_DISC_SCALE: f32 = DISC_SCALE_BASE; // baseline scale reference

pub const DISC_DX_APEX_DIP: f32 = 222.0;
pub const LAYER_SWAP_MIN_DX_DIP: f32 = 214.0;

// Deterministic timeline durations (seconds)
pub const PLAY_EXTRACT_S: f32 = 0.320;
pub const PLAY_LIFT_S: f32 = 0.040;
pub const PLAY_FLOAT_IN_S: f32 = 0.460;
pub const PAUSE_WITHDRAW_S: f32 = 0.260;
pub const PAUSE_DROP_S: f32 = 0.040;
pub const PAUSE_TUCK_S: f32 = 0.280;

pub const SWAP_WITHDRAW_END: f32 = 0.240;
pub const SWAP_DROP_END: f32 = 0.280;
pub const SWAP_TUCK_END: f32 = 0.440;
pub const SWAP_SLEEVE_CF_AT: f32 = 0.360;
pub const SWAP_EXTRACT_END: f32 = 0.640;
pub const SWAP_LIFT_END: f32 = 0.680;
pub const SWAP_TOTAL_S: f32 = 0.960;
pub const SWAP_DEBOUNCE_S: f32 = 0.500;

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x
}

#[inline]
fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) * 0.5 }
}

pub fn window_physical_dims(size_logical: u32, dpi: u32, is_sleeve: bool) -> (u32, u32) {
    let scale = dpi.max(96) as f32 / 96.0;
    let h = ((size_logical as f32) * scale).round().clamp(1.0, 4096.0) as u32;
    if is_sleeve {
        let w = ((h as f32) * SLEEVE_ASPECT).round().clamp(1.0, 6144.0) as u32;
        (w, h)
    } else {
        (h, h)
    }
}

/// Physical pixel offset from window left edge to the square `220×220 DIP` sleeve left edge.
pub fn sleeve_left_offset_px(phys_w: i32, _phys_h: i32, flipped: bool) -> i32 {
    let dip_off = if flipped { 260.0 } else { 20.0 };
    ((dip_off / SLEEVE_W_DIP) * (phys_w as f32)).round() as i32
}

/// Physical top inset of the `220×220 DIP` sleeve inside the `260 DIP` window (`20 DIP`).
pub fn sleeve_top_offset_px(phys_h: i32) -> i32 {
    ((20.0 / REF_H_DIP) * (phys_h as f32)).round() as i32
}

/// Converts any current window X into the canonical unflipped (right-extract) window X for saving
/// to `widget.json`, preventing `-240 DIP` restart drift when exiting near the right screen edge.
pub fn canonical_unflipped_x(win_x: i32, phys_w: i32, phys_h: i32, flipped: bool) -> i32 {
    if !flipped {
        return win_x;
    }
    let sleeve_left = win_x + sleeve_left_offset_px(phys_w, phys_h, true);
    sleeve_left - sleeve_left_offset_px(phys_w, phys_h, false)
}

/// Multi-monitor safe flip decision: always chooses the side with MORE space on narrow screens!
pub fn resolve_sleeve_flipped(
    dir: SleeveDirection,
    sleeve_screen_left: i32,
    sleeve_w_px: i32,
    work_left: i32,
    work_right: i32,
    scale_px: f32,
) -> bool {
    match dir {
        SleeveDirection::Right => false,
        SleeveDirection::Left => true,
        SleeveDirection::Auto => {
            let need = (260.0 * scale_px).round() as i32;
            let right_room = work_right - (sleeve_screen_left + sleeve_w_px);
            let left_room = sleeve_screen_left - work_left;
            if right_room >= need {
                false
            } else {
                left_room > right_room
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleevePhase {
    Paused,
    Extracting,
    LiftingToTop,
    FloatingIn,
    Floating,
    Withdrawing,
    DroppingBehind,
    TuckingIn,
    Swapping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwapAction {
    None,
    StartSleeveCrossfade,
    CommitDiscCover,
    Both,
}

#[derive(Debug, Clone)]
pub struct SleeveState {
    pub phase: SleevePhase,
    pub dx_dip: f32,        // signed distance relative to sleeve center (always >= 0, mirrored by slide_dir)
    pub scale_mul: f32,     // relative to d_base = 204 DIP
    pub disc_elev: f32,     // 0.0 behind, 0.72 floating steady, 1.0 apex lift
    pub disc_on_top: bool,
    pub flipped: bool,

    phase_elapsed: f32,
    phase_dur: f32,
    from_dx: f32,
    from_scale: f32,
    from_elev: f32,
    want_playing: bool,

    swap_sleeve_cf_fired: bool,
    swap_disc_commit_fired: bool,
    pub last_swap_at: Option<Instant>,
    pub last_track_key: (String, String),
}

impl Default for SleeveState {
    fn default() -> Self {
        Self {
            phase: SleevePhase::Paused,
            dx_dip: 0.0,
            scale_mul: 1.0,
            disc_elev: 0.0,
            disc_on_top: false,
            flipped: false,
            phase_elapsed: 0.0,
            phase_dur: 0.0,
            from_dx: 0.0,
            from_scale: 1.0,
            from_elev: 0.0,
            want_playing: false,
            swap_sleeve_cf_fired: false,
            swap_disc_commit_fired: false,
            last_swap_at: None,
            last_track_key: (String::new(), String::new()),
        }
    }
}

impl SleeveState {
    fn set_on_top(&mut self, next: bool) {
        if self.disc_on_top != next {
            debug_assert!(
                self.dx_dip.abs() >= LAYER_SWAP_MIN_DX_DIP,
                "layer swap violated invariant: dx_dip={}", self.dx_dip
            );
            assert!(
                self.dx_dip.abs() >= LAYER_SWAP_MIN_DX_DIP,
                "layer swap invariant violated: |dx_dip|={} < {LAYER_SWAP_MIN_DX_DIP}",
                self.dx_dip.abs()
            );
            self.disc_on_top = next;
        }
    }

    fn enter_phase(&mut self, p: SleevePhase, dur: f32) {
        self.phase = p;
        self.phase_elapsed = 0.0;
        self.phase_dur = dur.max(0.02);
        self.from_dx = self.dx_dip;
        self.from_scale = self.scale_mul;
        self.from_elev = self.disc_elev;
    }

    pub fn snap(&mut self, playing: bool) {
        self.want_playing = playing;
        self.swap_sleeve_cf_fired = false;
        self.swap_disc_commit_fired = false;
        if playing {
            self.phase = SleevePhase::Floating;
            self.dx_dip = 0.0;
            self.scale_mul = DISC_SCALE_FLOAT;
            self.disc_elev = 0.72;
            self.disc_on_top = true;
        } else {
            self.phase = SleevePhase::Paused;
            self.dx_dip = 0.0;
            self.scale_mul = 1.0;
            self.disc_elev = 0.0;
            self.disc_on_top = false;
        }
        self.phase_elapsed = 0.0;
        self.phase_dur = 0.0;
    }

    pub fn snap_to_target(&mut self) {
        self.snap(self.want_playing);
    }

    /// Sets deterministic pose for `--render-audit` / `--sleeve-phase` CLI verification.
    pub fn set_cli_pose(&mut self, pose: &str) {
        self.swap_sleeve_cf_fired = false;
        self.swap_disc_commit_fired = false;
        match pose {
            "paused" => self.snap(false),
            "refract" => {
                // Mid-extraction right across the 7.5 DIP Liquid Glass bevel!
                self.want_playing = true;
                self.phase = SleevePhase::Extracting;
                self.dx_dip = 112.0;
                self.scale_mul = 1.0;
                self.disc_elev = 0.0;
                self.disc_on_top = false;
            }
            "apex" => {
                // Peak +222 DIP lift (1.03 scale, worst-case bottom shadow reach 256.55 < 260 DIP).
                self.want_playing = true;
                self.phase = SleevePhase::LiftingToTop;
                self.dx_dip = DISC_DX_APEX_DIP;
                self.scale_mul = DISC_SCALE_LIFT;
                self.disc_elev = 1.0;
                self.disc_on_top = true;
            }
            _ => self.snap(true),
        }
    }

    pub fn set_playing(&mut self, playing: bool) {
        if self.want_playing == playing && matches!(self.phase, SleevePhase::Paused | SleevePhase::Floating) {
            return;
        }
        self.want_playing = playing;
        match (playing, self.phase) {
            (true, SleevePhase::Paused) => self.enter_phase(SleevePhase::Extracting, PLAY_EXTRACT_S),
            (true, SleevePhase::TuckingIn) => {
                let frac = ((DISC_DX_APEX_DIP - self.dx_dip) / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                self.enter_phase(SleevePhase::Extracting, PLAY_EXTRACT_S * frac);
            }
            (true, SleevePhase::DroppingBehind) => {
                self.enter_phase(SleevePhase::LiftingToTop, PLAY_LIFT_S);
            }
            (true, SleevePhase::Withdrawing) => {
                let frac = (self.dx_dip / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                self.enter_phase(SleevePhase::FloatingIn, PLAY_FLOAT_IN_S * frac);
            }
            (false, SleevePhase::Floating) => self.enter_phase(SleevePhase::Withdrawing, PAUSE_WITHDRAW_S),
            (false, SleevePhase::FloatingIn) => {
                let frac = ((DISC_DX_APEX_DIP - self.dx_dip) / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                self.enter_phase(SleevePhase::Withdrawing, PAUSE_WITHDRAW_S * frac);
            }
            (false, SleevePhase::LiftingToTop) => {
                self.enter_phase(SleevePhase::DroppingBehind, PAUSE_DROP_S);
            }
            (false, SleevePhase::Extracting) => {
                let frac = (self.dx_dip / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                self.enter_phase(SleevePhase::TuckingIn, PAUSE_TUCK_S * frac);
            }
            (false, SleevePhase::Swapping) => {
                if self.disc_on_top {
                    let frac = ((DISC_DX_APEX_DIP - self.dx_dip) / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                    self.enter_phase(SleevePhase::Withdrawing, PAUSE_WITHDRAW_S * frac);
                } else {
                    let frac = (self.dx_dip / DISC_DX_APEX_DIP).clamp(0.15, 1.0);
                    self.enter_phase(SleevePhase::TuckingIn, PAUSE_TUCK_S * frac);
                }
            }
            _ => {}
        }
    }

    /// Evaluates whether a track change should trigger the full `960 ms` swap ceremony.
    /// Returns `true` if `Swapping` started (caller should buffer cover in `pending_swap`).
    pub fn notify_track_change(&mut self, title: &str, artist: &str, now: Instant) -> bool {
        let key = (title.trim().to_string(), artist.trim().to_string());
        if key == self.last_track_key {
            return false; // Same song (e.g. delayed SMTC cover update) -> in-place dissolve only!
        }
        let had_prev = !self.last_track_key.0.is_empty() || !self.last_track_key.1.is_empty();
        self.last_track_key = key;
        if !had_prev || !self.want_playing {
            return false;
        }
        let debounced = self
            .last_swap_at
            .is_some_and(|t| now.duration_since(t).as_secs_f32() < SWAP_DEBOUNCE_S);
        if debounced || self.phase != SleevePhase::Floating {
            return false; // Rapid skip or mid-animation -> in-place dissolve (zero infinite juggling!).
        }
        self.last_swap_at = Some(now);
        self.swap_sleeve_cf_fired = false;
        self.swap_disc_commit_fired = false;
        self.enter_phase(SleevePhase::Swapping, SWAP_TOTAL_S);
        true
    }

    pub fn is_animating(&self) -> bool {
        !matches!(self.phase, SleevePhase::Paused | SleevePhase::Floating)
    }

    pub fn is_swapping(&self) -> bool {
        self.phase == SleevePhase::Swapping
    }

    pub fn step(&mut self, dt: f32) -> SwapAction {
        if !self.is_animating() {
            return SwapAction::None;
        }
        self.phase_elapsed += dt.max(0.0);
        let t = self.phase_elapsed;
        let u = (t / self.phase_dur).clamp(0.0, 1.0);
        let mut action = SwapAction::None;

        match self.phase {
            SleevePhase::Extracting => {
                let e = ease_out_cubic(u);
                self.dx_dip = self.from_dx + (DISC_DX_APEX_DIP - self.from_dx) * e;
                self.scale_mul = self.from_scale + (1.0 - self.from_scale) * e;
                self.disc_elev = 0.0;
                if u >= 1.0 {
                    self.dx_dip = DISC_DX_APEX_DIP;
                    self.scale_mul = 1.0;
                    self.enter_phase(SleevePhase::LiftingToTop, PLAY_LIFT_S);
                }
            }
            SleevePhase::LiftingToTop => {
                self.dx_dip = DISC_DX_APEX_DIP;
                let e = ease_out_cubic(u);
                self.scale_mul = 1.0 + (DISC_SCALE_LIFT - 1.0) * e;
                self.disc_elev = e;
                if u >= 0.5 {
                    self.set_on_top(true);
                }
                if u >= 1.0 {
                    self.scale_mul = DISC_SCALE_LIFT;
                    self.disc_elev = 1.0;
                    self.enter_phase(SleevePhase::FloatingIn, PLAY_FLOAT_IN_S);
                }
            }
            SleevePhase::FloatingIn => {
                let e = ease_in_out_cubic(u);
                self.dx_dip = self.from_dx * (1.0 - e);
                self.scale_mul = self.from_scale + (DISC_SCALE_FLOAT - self.from_scale) * e;
                self.disc_elev = self.from_elev + (0.72 - self.from_elev) * e;
                if u >= 1.0 {
                    self.snap(true);
                }
            }
            SleevePhase::Withdrawing => {
                let e = ease_out_cubic(u);
                self.dx_dip = self.from_dx + (DISC_DX_APEX_DIP - self.from_dx) * e;
                self.scale_mul = self.from_scale + (DISC_SCALE_LIFT - self.from_scale) * e;
                self.disc_elev = self.from_elev + (1.0 - self.from_elev) * e;
                if u >= 1.0 {
                    self.dx_dip = DISC_DX_APEX_DIP;
                    self.scale_mul = DISC_SCALE_LIFT;
                    self.disc_elev = 1.0;
                    self.enter_phase(SleevePhase::DroppingBehind, PAUSE_DROP_S);
                }
            }
            SleevePhase::DroppingBehind => {
                self.dx_dip = DISC_DX_APEX_DIP;
                let e = ease_in_out_cubic(u);
                self.scale_mul = DISC_SCALE_LIFT + (1.0 - DISC_SCALE_LIFT) * e;
                self.disc_elev = 1.0 - e;
                if u >= 0.5 {
                    self.set_on_top(false);
                }
                if u >= 1.0 {
                    self.scale_mul = 1.0;
                    self.disc_elev = 0.0;
                    self.enter_phase(SleevePhase::TuckingIn, PAUSE_TUCK_S);
                }
            }
            SleevePhase::TuckingIn => {
                let e = ease_in_out_cubic(u);
                self.dx_dip = self.from_dx * (1.0 - e);
                self.scale_mul = 1.0;
                self.disc_elev = 0.0;
                if u >= 1.0 {
                    self.snap(false);
                }
            }
            SleevePhase::Swapping => {
                let mut cf = false;
                let mut commit = false;
                if t >= SWAP_SLEEVE_CF_AT && !self.swap_sleeve_cf_fired {
                    self.swap_sleeve_cf_fired = true;
                    cf = true;
                }
                if t >= SWAP_TUCK_END && !self.swap_disc_commit_fired {
                    self.swap_disc_commit_fired = true;
                    commit = true;
                }
                action = match (cf, commit) {
                    (true, true) => SwapAction::Both,
                    (true, false) => SwapAction::StartSleeveCrossfade,
                    (false, true) => SwapAction::CommitDiscCover,
                    (false, false) => SwapAction::None,
                };
                if t < SWAP_WITHDRAW_END {
                    let e = ease_out_cubic(t / SWAP_WITHDRAW_END);
                    self.dx_dip = DISC_DX_APEX_DIP * e;
                    self.scale_mul = DISC_SCALE_FLOAT + (DISC_SCALE_LIFT - DISC_SCALE_FLOAT) * e;
                    self.disc_elev = 0.72 + 0.28 * e;
                } else if t < SWAP_DROP_END {
                    let k = (t - SWAP_WITHDRAW_END) / (SWAP_DROP_END - SWAP_WITHDRAW_END);
                    self.dx_dip = DISC_DX_APEX_DIP;
                    self.scale_mul = DISC_SCALE_LIFT + (1.0 - DISC_SCALE_LIFT) * k;
                    self.disc_elev = 1.0 - k;
                    if k >= 0.5 { self.set_on_top(false); }
                } else if t < SWAP_TUCK_END {
                    let e = ease_in_out_cubic((t - SWAP_DROP_END) / (SWAP_TUCK_END - SWAP_DROP_END));
                    self.dx_dip = DISC_DX_APEX_DIP * (1.0 - e);
                    self.scale_mul = 1.0;
                    self.disc_elev = 0.0;
                } else if t < SWAP_EXTRACT_END {
                    let e = ease_out_cubic((t - SWAP_TUCK_END) / (SWAP_EXTRACT_END - SWAP_TUCK_END));
                    self.dx_dip = DISC_DX_APEX_DIP * e;
                    self.scale_mul = 1.0;
                    self.disc_elev = 0.0;
                } else if t < SWAP_LIFT_END {
                    let k = (t - SWAP_EXTRACT_END) / (SWAP_LIFT_END - SWAP_EXTRACT_END);
                    self.dx_dip = DISC_DX_APEX_DIP;
                    self.scale_mul = 1.0 + (DISC_SCALE_LIFT - 1.0) * k;
                    self.disc_elev = k;
                    if k >= 0.5 { self.set_on_top(true); }
                } else if t < SWAP_TOTAL_S {
                    let e = ease_in_out_cubic((t - SWAP_LIFT_END) / (SWAP_TOTAL_S - SWAP_LIFT_END));
                    self.dx_dip = DISC_DX_APEX_DIP * (1.0 - e);
                    self.scale_mul = DISC_SCALE_LIFT + (DISC_SCALE_FLOAT - DISC_SCALE_LIFT) * e;
                    self.disc_elev = 1.0 - 0.28 * e;
                } else {
                    self.snap(true);
                }
            }
            SleevePhase::Paused | SleevePhase::Floating => {}
        }
        action
    }

    pub fn sleeve_cx(&self) -> f32 {
        if self.flipped { -SLEEVE_CX_RIGHT } else { SLEEVE_CX_RIGHT }
    }

    pub fn slide_dir(&self) -> f32 {
        if self.flipped { -1.0 } else { 1.0 }
    }

    pub fn disc_cx(&self) -> f32 {
        self.sleeve_cx() + self.slide_dir() * (self.dx_dip / REF_HALF_DIP)
    }

    pub fn disc_scale_ndc(&self) -> f32 {
        DISC_SCALE_BASE * self.scale_mul
    }

    pub fn render_state(&self, is_light_theme: bool) -> (f32, f32, f32, f32, bool, bool) {
        (
            self.sleeve_cx(),
            self.disc_cx(),
            self.disc_scale_ndc(),
            self.disc_elev,
            self.disc_on_top,
            is_light_theme,
        )
    }
}

/// Hit-tests the Glass Sleeve body + any protruding vinyl disc (normalized NDC `[-1, 1]`).
pub fn hit_test_sleeve(nx: f32, ny: f32, disc_cx: f32, flipped: bool) -> bool {
    let wx = nx * SLEEVE_ASPECT;
    let wy = ny;
    let cx = if flipped { -SLEEVE_CX_RIGHT } else { SLEEVE_CX_RIGHT };
    if (wx - cx).abs() <= SLEEVE_HALF && wy.abs() <= SLEEVE_HALF {
        return true;
    }
    (wx - disc_cx).hypot(wy) <= DISC_R_BASE_WORLD
}

/// Applies tight rectangular `SetWindowRgn` when settled (`Paused` or `Floating`), inflating
/// `sleeve_rect` by `(left: 16, top: 16, right: 26, bottom: 20) DIP` to enclose soft `10:30`
/// shadows while letting the `~238 DIP` runway click straight through to other processes!
/// OS owns `HRGN` once `SetWindowRgn` returns non-zero (never `DeleteObject` on success!).
pub fn apply_sleeve_window_rgn(
    hwnd: HWND,
    phys_w: i32,
    phys_h: i32,
    dpi: u32,
    active_flipped: Option<bool>,
) {
    unsafe {
        let Some(flipped) = active_flipped else {
            let _ = SetWindowRgn(hwnd, None, false);
            return;
        };
        let scale = dpi.max(96) as f32 / 96.0;
        let sl = sleeve_left_offset_px(phys_w, phys_h, flipped);
        let st = sleeve_top_offset_px(phys_h);
        let ss = ((SLEEVE_SIZE_DIP / REF_H_DIP) * (phys_h as f32)).round() as i32;
        let left = (sl - (16.0 * scale).round() as i32).max(0);
        let top = (st - (16.0 * scale).round() as i32).max(0);
        let right = (sl + ss + (26.0 * scale).round() as i32).min(phys_w);
        let bottom = (st + ss + (20.0 * scale).round() as i32).min(phys_h);
        let rgn = CreateRectRgn(left, top, right, bottom);
        if !rgn.is_invalid() {
            let ok = SetWindowRgn(hwnd, Some(rgn), true);
            if ok == 0 {
                let _ = DeleteObject(rgn.into());
            }
        } else {
            let _ = SetWindowRgn(hwnd, None, true);
        }
    }
}
