//! CLI parsing, full 4-finish/3-plinth render audit, live SMTC+OKLab round-trip probe,
//! and benchmark stage driver with frame-interval P50/P95/P99 jitter telemetry.

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::{FinishKind, PlinthKind};
use crate::hud_render::{sample_preview_hud_data, sample_preview_hud_data_custom};
use crate::physics::angle_for_progress;
use crate::renderer::VinylRenderer;
use crate::smtc::{crop_cover_square_rgba, spawn_smtc_thread, SmtcCommand, SmtcEvent, SmtcSnapshot};
use crate::WidgetApp;
use winit::event_loop::{ActiveEventLoop, ControlFlow};

const DEFAULT_PRISM_PNG: &[u8] = include_bytes!("../assets/default_cover_prism.png");
const DEFAULT_SLEEVE_PNG: &[u8] = include_bytes!("../assets/default_sleeve_prism.png");

pub fn decode_default_cover_rgba() -> (u32, Vec<u8>) {
    let img = image::load_from_memory(DEFAULT_PRISM_PNG).expect("embedded PRISM PNG");
    crop_cover_square_rgba(&img, 512)
}

pub fn decode_default_sleeve_rgba() -> (u32, Vec<u8>) {
    let img = image::load_from_memory(DEFAULT_SLEEVE_PNG).expect("embedded PRISM sleeve PNG");
    crop_cover_square_rgba(&img, 512)
}

pub fn attach_parent_console_if_cli() {
    if env::args().len() <= 1 {
        return;
    }
    unsafe {
        use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
        use windows::Win32::System::Console::{
            AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
        };
        let already_redirected = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(h) if !h.is_invalid() => GetFileType(h) != FILE_TYPE_UNKNOWN,
            _ => false,
        };
        if !already_redirected {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

pub fn emit(line: &str) {
    println!("{line}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

pub struct CliOpts {
    pub render_audit_dir: Option<PathBuf>,
    pub smtc_live_test: bool,
    pub dump_smtc_cover: Option<PathBuf>,
    pub bench_mode: bool,
    pub bench_phys_size: Option<u32>,
    pub bench_pos: Option<(i32, i32)>,
    pub bench_finish: Option<FinishKind>,
    pub bench_plinth: Option<PlinthKind>,
    pub bench_shake: bool,
    pub bench_spin60_sec: u64,
    pub bench_spin30_sec: u64,
    pub bench_idle_sec: u64,
    pub cold_only: bool,
    pub hud_preview: Option<String>,
    pub hud_cycle_test: bool,
    pub hud_no_progress: bool,
    pub hud_long_artist: bool,
    pub hud_seek_preview: bool,
    pub hud_accent_demo: bool,
    pub logical_size_override: Option<u32>,
    pub hud_preview_sec: u64,
    pub sleeve_paused: bool,
    pub sleeve_flipped: bool,
    pub sleeve_phase: Option<String>,
    pub preview_cover: Option<PathBuf>,
    pub preview_drop_hover: bool,
    pub hd_cover_probe: Option<(String, String, String, PathBuf, PathBuf)>,
}

pub fn parse_cli() -> CliOpts {
    let mut opts = CliOpts {
        render_audit_dir: None,
        smtc_live_test: false,
        dump_smtc_cover: None,
        bench_mode: false,
        bench_phys_size: None,
        bench_pos: None,
        bench_finish: None,
        bench_plinth: None,
        bench_shake: false,
        bench_spin60_sec: 20,
        bench_spin30_sec: 0,
        bench_idle_sec: 20,
        cold_only: false,
        hud_preview: None,
        hud_cycle_test: false,
        hud_no_progress: false,
        hud_long_artist: false,
        hud_seek_preview: false,
        hud_accent_demo: false,
        logical_size_override: None,
        hud_preview_sec: 4,
        sleeve_paused: false,
        sleeve_flipped: false,
        sleeve_phase: None,
        preview_cover: None,
        preview_drop_hover: false,
        hd_cover_probe: None,
    };
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--render-audit" => opts.render_audit_dir = it.next().map(PathBuf::from),
            "--smtc-live-test" => opts.smtc_live_test = true,
            "--dump-smtc-cover" => opts.dump_smtc_cover = it.next().map(PathBuf::from),
            "--bench-mode" => opts.bench_mode = true,
            "--cold-only" => opts.cold_only = true,
            "--shake" => opts.bench_shake = true,
            "--phys-size" => opts.bench_phys_size = it.next().and_then(|v| v.parse().ok()),
            "--pos" => {
                if let (Some(xs), Some(ys)) = (it.next(), it.next()) {
                    if let (Ok(x), Ok(y)) = (xs.parse::<i32>(), ys.parse::<i32>()) {
                        opts.bench_pos = Some((x, y));
                    }
                }
            }
            "--spin60" => opts.bench_spin60_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--spin30" => opts.bench_spin30_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--idle" => opts.bench_idle_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(20),
            "--finish" => {
                opts.bench_finish = match it.next().as_deref() {
                    Some("classic") => Some(FinishKind::Classic),
                    Some("liquid") => Some(FinishKind::Liquid),
                    Some("holo") => Some(FinishKind::Holo),
                    Some("pearl") => Some(FinishKind::Pearl),
                    _ => None,
                };
            }
            "--hud-preview" => opts.hud_preview = it.next(),
            "--hud-cycle-test" => opts.hud_cycle_test = true,
            "--no-progress" => opts.hud_no_progress = true,
            "--long-artist" => opts.hud_long_artist = true,
            "--seek-preview" => opts.hud_seek_preview = true,
            "--accent-demo" => opts.hud_accent_demo = true,
            "--logical-size" => opts.logical_size_override = it.next().and_then(|v| v.parse().ok()),
            "--preview-sec" => opts.hud_preview_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(4),
            "--sleeve-paused" => opts.sleeve_paused = true,
            "--sleeve-flipped" => opts.sleeve_flipped = true,
            "--sleeve-phase" => opts.sleeve_phase = it.next(),
            "--preview-cover" => opts.preview_cover = it.next().map(PathBuf::from),
            "--preview-drop-hover" => opts.preview_drop_hover = true,
            "--hd-cover-probe" => {
                if let (Some(t), Some(a), Some(al), Some(th), Some(out)) =
                    (it.next(), it.next(), it.next(), it.next(), it.next())
                {
                    opts.hd_cover_probe = Some((t, a, al, PathBuf::from(th), PathBuf::from(out)));
                }
            }
            "--plinth" => {
                opts.bench_plinth = match it.next().as_deref() {
                    Some("none") => Some(PlinthKind::None),
                    Some("aluminum") => Some(PlinthKind::Aluminum),
                    Some("walnut") => Some(PlinthKind::Walnut),
                    Some("acrylic") => Some(PlinthKind::Acrylic),
                    Some("space_gray") | Some("spacegray") => Some(PlinthKind::SpaceGray),
                    Some("sleeve") => Some(PlinthKind::Sleeve),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    opts
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BenchStage {
    Spin60,
    Spin30,
    Idle,
    Done,
}

pub enum BenchAction {
    WaitUntil(Instant),
    TickAndWait(Duration),
    Exit,
}

pub struct BenchRunner {
    pub stage: BenchStage,
    stage_start: Instant,
    pub frames: u64,
    stage_fluid_start: u64,
    last_fluid_steps: u64,
    last_draw: Option<Instant>,
    frame_dts_ms: Vec<f32>,
}

impl BenchRunner {
    pub fn new(now: Instant) -> Self {
        Self {
            stage: BenchStage::Spin60,
            stage_start: now,
            frames: 0,
            stage_fluid_start: 0,
            last_fluid_steps: 0,
            last_draw: None,
            frame_dts_ms: Vec::with_capacity(2048),
        }
    }

    pub fn is_spinning(&self) -> bool {
        matches!(self.stage, BenchStage::Spin60 | BenchStage::Spin30)
    }

    pub fn start_spin60(&mut self, now: Instant, fluid_steps: u64) {
        self.stage = BenchStage::Spin60;
        self.stage_start = now;
        self.frames = 0;
        self.stage_fluid_start = fluid_steps;
        self.last_fluid_steps = fluid_steps;
        self.last_draw = None;
        self.frame_dts_ms.clear();
        emit("STAGE_START=spin60");
    }

    pub fn record_frame(&mut self, now: Instant, fluid_steps: u64) {
        self.frames += 1;
        self.last_fluid_steps = fluid_steps;
        if self.is_spinning() {
            if let Some(prev) = self.last_draw {
                self.frame_dts_ms.push(now.duration_since(prev).as_secs_f32() * 1000.0);
            }
            self.last_draw = Some(now);
        }
    }

    fn emit_fluid_steps(&mut self, label: &str) {
        let delta = self.last_fluid_steps.saturating_sub(self.stage_fluid_start);
        emit(&format!("FLUID_STEPS:{label}:{delta}"));
        self.stage_fluid_start = self.last_fluid_steps;
    }

    fn emit_frame_stats(&mut self, label: &str) {
        if self.frame_dts_ms.is_empty() {
            return;
        }
        self.frame_dts_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let pct = |p: f32| -> f32 {
            let idx = ((self.frame_dts_ms.len() - 1) as f32 * p).round() as usize;
            self.frame_dts_ms[idx]
        };
        let p50 = pct(0.50);
        let p95 = pct(0.95);
        let p99 = pct(0.99);
        let max = *self.frame_dts_ms.last().unwrap();
        emit(&format!("FRAME_MS:{label}:p50={p50:.2}:p95={p95:.2}:p99={p99:.2}:max={max:.2}"));
        self.frame_dts_ms.clear();
        self.last_draw = None;
    }

    pub fn poll(
        &mut self,
        now: Instant,
        next_frame: Instant,
        spin60_sec: u64,
        spin30_sec: u64,
        idle_sec: u64,
    ) -> BenchAction {
        match self.stage {
            BenchStage::Spin60 => {
                if spin60_sec == 0 {
                    self.stage_start = now;
                    self.frames = 0;
                    self.stage_fluid_start = self.last_fluid_steps;
                    if spin30_sec > 0 {
                        self.stage = BenchStage::Spin30;
                        emit("STAGE_START=spin30");
                        return BenchAction::WaitUntil(now);
                    }
                    self.stage = BenchStage::Idle;
                    emit("STAGE_START=idle");
                    return BenchAction::WaitUntil(now + Duration::from_secs(idle_sec));
                }
                let el = now.duration_since(self.stage_start);
                if el >= Duration::from_secs(spin60_sec) {
                    let fps = self.frames as f64 / el.as_secs_f64();
                    emit(&format!("FPS:spin60:{fps:.2}:FRAMES={}", self.frames));
                    self.emit_frame_stats("spin60");
                    self.emit_fluid_steps("spin60");
                    emit("STAGE_END=spin60");
                    self.stage_start = now;
                    self.frames = 0;
                    if spin30_sec > 0 {
                        self.stage = BenchStage::Spin30;
                        emit("STAGE_START=spin30");
                        return BenchAction::WaitUntil(now);
                    }
                    self.stage = BenchStage::Idle;
                    emit("STAGE_START=idle");
                    return BenchAction::WaitUntil(now + Duration::from_secs(idle_sec));
                }
                if now >= next_frame {
                    BenchAction::TickAndWait(Duration::from_nanos(16_666_667))
                } else {
                    BenchAction::WaitUntil(next_frame)
                }
            }
            BenchStage::Spin30 => {
                let el = now.duration_since(self.stage_start);
                if el >= Duration::from_secs(spin30_sec) {
                    let fps = self.frames as f64 / el.as_secs_f64();
                    emit(&format!("FPS:spin30:{fps:.2}:FRAMES={}", self.frames));
                    self.emit_frame_stats("spin30");
                    self.emit_fluid_steps("spin30");
                    emit("STAGE_END=spin30");
                    self.stage = BenchStage::Idle;
                    self.stage_start = now;
                    self.frames = 0;
                    emit("STAGE_START=idle");
                    return BenchAction::WaitUntil(now + Duration::from_secs(idle_sec));
                }
                if now >= next_frame {
                    BenchAction::TickAndWait(Duration::from_nanos(33_333_333))
                } else {
                    BenchAction::WaitUntil(next_frame)
                }
            }
            BenchStage::Idle => {
                let el = now.duration_since(self.stage_start);
                if el >= Duration::from_secs(idle_sec) {
                    emit(&format!("FPS:idle:0.00:FRAMES={}", self.frames));
                    self.emit_fluid_steps("idle");
                    emit("STAGE_END=idle");
                    self.stage = BenchStage::Done;
                    BenchAction::Exit
                } else {
                    BenchAction::WaitUntil(self.stage_start + Duration::from_secs(idle_sec))
                }
            }
            BenchStage::Done => BenchAction::Exit,
        }
    }
}

pub fn run_render_audit(dir: &PathBuf, default_cover: &(u32, Vec<u8>), default_sleeve: &(u32, Vec<u8>)) {
    let pal = VinylRenderer::default_palette_for_cover(&default_cover.1, default_cover.0);
    let mut r = VinylRenderer::new_headless(FinishKind::Classic, default_cover.0, &default_cover.1, pal);
    r.set_default_sleeve_art(default_sleeve.0, &default_sleeve.1);
    let arm_ang = angle_for_progress(0.34);
    let cases = [
        ("classic_naked", FinishKind::Classic, PlinthKind::None, 0.42f32, None),
        ("liquid_naked", FinishKind::Liquid, PlinthKind::None, 0.18, None),
        ("holo_naked", FinishKind::Holo, PlinthKind::None, 0.0, None),
        ("pearl_naked", FinishKind::Pearl, PlinthKind::None, 0.25, None),
        ("pearl_aluminum", FinishKind::Pearl, PlinthKind::Aluminum, 0.20, None),
        ("liquid_walnut", FinishKind::Liquid, PlinthKind::Walnut, 0.12, None),
        ("holo_acrylic", FinishKind::Holo, PlinthKind::Acrylic, 0.0, None),
        ("holo_space_gray", FinishKind::Holo, PlinthKind::SpaceGray, 0.28, None),
        ("sleeve_paused", FinishKind::Pearl, PlinthKind::Sleeve, 0.0, Some(("paused", false))),
        ("sleeve_extract_refract", FinishKind::Pearl, PlinthKind::Sleeve, 0.22, Some(("refract", false))),
        ("sleeve_apex_lift", FinishKind::Pearl, PlinthKind::Sleeve, 0.28, Some(("apex", false))),
        ("sleeve_floating", FinishKind::Pearl, PlinthKind::Sleeve, 0.35, Some(("floating", false))),
        ("sleeve_flipped", FinishKind::Pearl, PlinthKind::Sleeve, 0.35, Some(("apex", true))),
    ];
    let mut all_ok = true;
    for (name, fin, pl, th, sl_cfg) in cases {
        if let Some((pose, flipped)) = sl_cfg {
            let mut st = crate::sleeve::SleeveState::default();
            st.flipped = flipped;
            st.set_cli_pose(pose);
            r.set_sleeve_state(st.render_state(false));
        }
        let path = dir.join(format!("cut22b_audit_{name}.png"));
        let (c_ok, e_ok, m_ok, bmax) = r.render_audit_png(fin, pl, th, arm_ang, 0.0, &path);
        emit(&format!(
            "AUDIT_CASE name={name} corners_ok={c_ok} edges_ok={e_ok} borders_max_alpha={bmax} center_ok={m_ok}"
        ));
        if !c_ok || !e_ok || !m_ok {
            all_ok = false;
        }
    }
    emit(&format!("RENDER_AUDIT_2B adapter={} all_ok={all_ok}", r.adapter_name));
    if !all_ok {
        std::process::exit(1);
    }
}

pub fn run_smtc_live_test(dump_cover: Option<PathBuf>) {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel::<SmtcEvent>();
    let handle = spawn_smtc_thread(None, Vec::new(), false, dump_cover, move |ev| {
        let _ = tx.send(ev);
    });
    let t0 = Instant::now();
    let mut initial_state: Option<SmtcSnapshot> = None;
    let mut saw_cover = false;
    while t0.elapsed() < Duration::from_secs(4) {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
            match ev {
                SmtcEvent::State(s) => {
                    emit(&format!(
                        "[+{:.0}ms] STATE app={} playing={} title={:?} artist={:?} prog={:.3} end={:.2}s toggle={} next={} prev={} can_seek={}",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        s.app_id, s.is_playing, s.title, s.artist, s.progress, s.end_sec,
                        s.can_toggle, s.can_next, s.can_prev, s.can_seek
                    ));
                    initial_state = Some(s);
                }
                SmtcEvent::CoverRgba { size, rgba, palette, .. } => {
                    emit(&format!(
                        "[+{:.0}ms] COVER_RGBA size={size} bytes={} base=({:.2},{:.2},{:.2}) accent=({:.2},{:.2},{:.2}) rim=({:.2},{:.2},{:.2})",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        rgba.len(),
                        palette.base_tint[0], palette.base_tint[1], palette.base_tint[2],
                        palette.swirl_accent[0], palette.swirl_accent[1], palette.swirl_accent[2],
                        palette.rim_highlight[0], palette.rim_highlight[1], palette.rim_highlight[2],
                    ));
                    saw_cover = true;
                }
                SmtcEvent::CoverFallbackDefault => emit("COVER_FALLBACK_DEFAULT"),
                SmtcEvent::CoverHdUpgrade { .. } => {}
                SmtcEvent::SessionsList(list) => emit(&format!("SMTC_SESSIONS count={}", list.len())),
            }
        }
        if initial_state.is_some() && saw_cover {
            break;
        }
    }

    if let Some(ref st) = initial_state {
        if st.has_session && st.can_toggle {
            let start_playing = st.is_playing;
            emit(&format!("BIDIR_TEST start_playing={start_playing} sending toggle #1..."));
            let t1 = Instant::now();
            handle.send(SmtcCommand::TogglePlayPause);
            let mut flipped = false;
            while t1.elapsed() < Duration::from_secs(4) {
                if let Ok(SmtcEvent::State(s)) = rx.recv_timeout(Duration::from_millis(100)) {
                    if s.is_playing != start_playing {
                        emit(&format!(
                            "BIDIR_FLIP_1 ok=true playing={} event_latency_ms={:.2}",
                            s.is_playing,
                            t1.elapsed().as_secs_f64() * 1000.0
                        ));
                        flipped = true;
                        break;
                    }
                }
            }
            if !flipped {
                emit("BIDIR_FLIP_1 ok=false (timeout 4s)");
            }
            std::thread::sleep(Duration::from_millis(600));
            emit("BIDIR_TEST sending toggle #2 to restore original playback state...");
            let t2 = Instant::now();
            handle.send(SmtcCommand::TogglePlayPause);
            let mut restored = false;
            while t2.elapsed() < Duration::from_secs(4) {
                if let Ok(SmtcEvent::State(s)) = rx.recv_timeout(Duration::from_millis(100)) {
                    if s.is_playing == start_playing {
                        emit(&format!(
                            "BIDIR_RESTORE ok=true playing={} event_latency_ms={:.2}",
                            s.is_playing,
                            t2.elapsed().as_secs_f64() * 1000.0
                        ));
                        restored = true;
                        break;
                    }
                }
            }
            if !restored {
                emit("BIDIR_RESTORE ok=false (timeout 4s)");
            }
        } else {
            emit("SMTC_LIVE_STATUS=NO_ACTIVE_SESSION_DEGRADED");
        }
    }
    handle.send(SmtcCommand::Shutdown);
    std::thread::sleep(Duration::from_millis(100));
}

impl WidgetApp {
    /// Initializes CLI preview (`--hud-preview`) or benchmark (`--bench-mode`) state after HUD
    /// and renderer are attached.
    pub(crate) fn init_cli_modes(&mut self) {
        if let Some(ref cov_path) = self.cli.preview_cover.clone() {
            let loaded = std::fs::read(cov_path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| image::load_from_memory(&bytes).map_err(|e| e.to_string()));
            match loaded {
                Ok(img) => {
                    let (sz, rgba) = crop_cover_square_rgba(&img, 512);
                    let pal = VinylRenderer::default_palette_for_cover(&rgba, sz);
                    self.smtc_palette = Some(pal);
                    if let Some(ref mut r) = self.renderer {
                        r.set_cover_and_palette(sz, &rgba, pal);
                        r.step_crossfade(1.0);
                    }
                    emit(&format!("PREVIEW_COVER_LOADED path={} size={sz}", cov_path.display()));
                }
                Err(e) => emit(&format!("PREVIEW_COVER_ERR path={} err={e}", cov_path.display())),
            }
        }
        if self.cli.preview_drop_hover {
            self.drop.hover_valid = true;
            self.drop.hover_t = 1.0;
        }
        if self.cfg.plinth.is_sleeve() {
            self.sleeve.flipped = self.cli.sleeve_flipped;
            if let Some(ref mode) = self.cli.hud_preview {
                self.sleeve_light_override = Some(mode.eq_ignore_ascii_case("light"));
            }
            if let Some(ref ph) = self.cli.sleeve_phase.clone() {
                self.sleeve.set_cli_pose(ph);
            } else {
                let playing = if self.cli.sleeve_paused {
                    false
                } else if self.cli.hud_preview.is_some() || self.cli.bench_mode {
                    true
                } else {
                    self.is_effectively_playing()
                };
                self.sleeve.snap(playing);
            }
            self.sync_sleeve_hit_and_renderer();
            let mode = self.layout_mode();
            if let Some(ref mut h) = self.hud {
                h.sync_layout_mode(mode);
            }
            self.sync_sleeve_window_rgn(true);
        }
        if let Some(ref mode) = self.cli.hud_preview.clone() {
            let light = mode.eq_ignore_ascii_case("light");
            let mut data = sample_preview_hud_data_custom(
                light,
                self.cli.hud_no_progress,
                self.cli.hud_long_artist,
                self.cli.hud_seek_preview,
                self.cli.hud_accent_demo,
            );
            // Match playing HUD state in CLI preview shots (tonearm dropped + plinth LED lit),
            // unless `--sleeve-paused` explicitly requests a tucked sleeve preview.
            let playing_shot = if self.cfg.plinth.is_sleeve() {
                self.cli.sleeve_phase.as_deref() != Some("paused") && !self.cli.sleeve_paused
            } else {
                true
            };
            data.is_playing = playing_shot;
            self.local_playing = playing_shot;
            self.motor.theta = if playing_shot { 0.42 } else { 0.0 };
            if playing_shot {
                self.tonearm.snap_tracking(data.progress.unwrap_or(0.28));
            }
            if let Some(ref mut hud_ctrl) = self.hud {
                if let Some(pl) = hud_ctrl.show_preview_pinned(data, light) {
                    emit(&format!(
                        "HUD_STATE lazy_init={} visible={} flipped_above={} pill_w_dip={} pill_rect={},{},{},{} backend={}",
                        hud_ctrl.is_initialized(),
                        hud_ctrl.is_visible(),
                        pl.flipped_above,
                        pl.pill_w_dip,
                        pl.pill_left, pl.pill_top, pl.pill_right, pl.pill_bottom,
                        hud_ctrl.backend_label()
                    ));
                }
            }
        }
        if self.cli.bench_mode {
            self.motor.is_powered = true;
            self.tonearm.command_play(0.34);
            if self.cli.bench_shake && self.cfg.finish == FinishKind::Liquid {
                self.gravity.inject_shake(2.6, -1.9);
            }
            let fs0 = self.renderer.as_ref().map_or(0, |r| r.fluid_steps());
            self.bench.start_spin60(self.last_step, fs0);
        }
    }

    /// Runs `bench_mode`, `hud_cycle_test`, or `hud_preview` state machines.
    /// Returns `true` when handled so `about_to_wait` returns immediately.
    pub(crate) fn poll_cli_modes(&mut self, event_loop: &ActiveEventLoop, now: Instant) -> bool {
        if self.cli.bench_mode {
            match self.bench.poll(
                now,
                self.next_frame,
                self.cli.bench_spin60_sec,
                self.cli.bench_spin30_sec,
                self.cli.bench_idle_sec,
            ) {
                BenchAction::TickAndWait(frame_step) => {
                    let dt = now.duration_since(self.last_step).as_secs_f32().clamp(0.001, 0.05);
                    self.last_step = now;
                    self.accum_time += dt;
                    self.motor.step(dt);
                    self.tonearm.step(dt);
                    if self.cfg.finish == FinishKind::Liquid {
                        self.gravity.step(dt, self.motor.visual_omega);
                    }
                    self.draw_now();
                    self.next_frame += frame_step;
                    if self.next_frame < now {
                        self.next_frame = now + frame_step;
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
                }
                BenchAction::WaitUntil(deadline) => {
                    if self.bench.stage == BenchStage::Spin30 && deadline == now {
                        self.last_step = now;
                        self.next_frame = now;
                    }
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
                BenchAction::Exit => {
                    let lazy_init = self.hud.as_ref().is_some_and(|h| h.is_initialized());
                    emit(&format!("HUD_LAZY_INIT={lazy_init}"));
                    event_loop.exit();
                }
            }
            return true;
        }

        if self.cli.hud_cycle_test {
            let elapsed = now.duration_since(self.last_step);
            if self.cycle_stage == 0 {
                self.cycle_stage = 1;
                let init = self.hud.as_ref().is_some_and(|h| h.is_initialized());
                emit(&format!("CYCLE_STAGE=pre_hover HUD_LAZY_INIT={init}"));
            } else if self.cycle_stage == 1 && elapsed >= Duration::from_secs(2) {
                self.cycle_stage = 2;
                if let Some(ref mut h) = self.hud {
                    let _ = h.show_preview_pinned(sample_preview_hud_data(false), false);
                    emit(&format!(
                        "CYCLE_STAGE=shown HUD_LAZY_INIT={} backend={} upload_ms={:.2}",
                        h.is_initialized(),
                        h.backend_label(),
                        h.last_upload_ms()
                    ));
                }
            } else if self.cycle_stage == 2 && elapsed >= Duration::from_secs(4) {
                self.cycle_stage = 3;
                if let Some(ref mut h) = self.hud {
                    h.hide_immediately();
                    emit(&format!("CYCLE_STAGE=post_hide HUD_VISIBLE={}", h.is_visible()));
                }
            } else if self.cycle_stage == 3 && elapsed >= Duration::from_secs(12) {
                emit("CYCLE_STAGE=done");
                event_loop.exit();
                return true;
            }
            let next_dl = match self.cycle_stage {
                1 => self.last_step + Duration::from_secs(2),
                2 => self.last_step + Duration::from_secs(4),
                _ => self.last_step + Duration::from_secs(12),
            };
            event_loop.set_control_flow(ControlFlow::WaitUntil(next_dl));
            return true;
        }

        if self.cli.hud_preview.is_some() {
            let deadline = self.last_step + Duration::from_secs(self.cli.hud_preview_sec);
            if now >= deadline {
                event_loop.exit();
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
            return true;
        }

        false
    }
}
