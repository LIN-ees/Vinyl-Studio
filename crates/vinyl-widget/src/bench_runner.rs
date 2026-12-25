//! CLI parsing, headless render audit, live SMTC round-trip probe, and benchmark stage driver.
//! Extracted verbatim from `main.rs` as part of Stage 2B-0 pure refactor (zero behavior change).

use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::FinishKind;
use crate::physics::angle_for_progress;
use crate::renderer::VinylRenderer;
use crate::smtc::{crop_cover_square_rgba, spawn_smtc_thread, SmtcCommand, SmtcEvent, SmtcSnapshot};

const DEFAULT_PRISM_PNG: &[u8] = include_bytes!("../assets/default_cover_prism.png");

pub fn decode_default_cover_rgba() -> (u32, Vec<u8>) {
    let img = image::load_from_memory(DEFAULT_PRISM_PNG).expect("embedded PRISM PNG");
    crop_cover_square_rgba(&img, 512)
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
    pub bench_spin60_sec: u64,
    pub bench_spin30_sec: u64,
    pub bench_idle_sec: u64,
    pub cold_only: bool,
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
        bench_spin60_sec: 20,
        bench_spin30_sec: 0,
        bench_idle_sec: 20,
        cold_only: false,
    };
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--render-audit" => opts.render_audit_dir = it.next().map(PathBuf::from),
            "--smtc-live-test" => opts.smtc_live_test = true,
            "--dump-smtc-cover" => opts.dump_smtc_cover = it.next().map(PathBuf::from),
            "--bench-mode" => opts.bench_mode = true,
            "--cold-only" => opts.cold_only = true,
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
                    Some("holo") => Some(FinishKind::Holo),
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
}

impl BenchRunner {
    pub fn new(now: Instant) -> Self {
        Self {
            stage: BenchStage::Spin60,
            stage_start: now,
            frames: 0,
        }
    }

    pub fn is_spinning(&self) -> bool {
        matches!(self.stage, BenchStage::Spin60 | BenchStage::Spin30)
    }

    pub fn start_spin60(&mut self, now: Instant) {
        self.stage = BenchStage::Spin60;
        self.stage_start = now;
        self.frames = 0;
        emit("STAGE_START=spin60");
    }

    pub fn record_frame(&mut self) {
        self.frames += 1;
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
                let el = now.duration_since(self.stage_start);
                if el >= Duration::from_secs(spin60_sec) {
                    let fps = self.frames as f64 / el.as_secs_f64();
                    emit(&format!("FPS:spin60:{fps:.2}:FRAMES={}", self.frames));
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

pub fn run_render_audit(dir: &PathBuf, default_cover: &(u32, Vec<u8>)) {
    let mut r = VinylRenderer::new_headless(FinishKind::Classic, default_cover.0, &default_cover.1);
    let arm_ang = angle_for_progress(0.34);
    let c_path = dir.join("cut22a_wgpu_classic.png");
    let h_path = dir.join("cut22a_wgpu_holo.png");
    let (cc, ce, cm, cb) = r.render_audit_png(FinishKind::Classic, 0.42, arm_ang, 0.0, &c_path);
    let (hc, he, hm, hb) = r.render_audit_png(FinishKind::Holo, 0.0, arm_ang, 0.0, &h_path);
    emit(&format!(
        "RENDER_AUDIT adapter={} classic_corners_ok={cc} classic_edges_ok={ce} classic_borders_max_alpha={cb} classic_center_ok={cm} holo_corners_ok={hc} holo_edges_ok={he} holo_borders_max_alpha={hb} holo_center_ok={hm}",
        r.adapter_name
    ));
    if !cc || !ce || !cm || !hc || !he || !hm {
        std::process::exit(1);
    }
}

pub fn run_smtc_live_test(dump_cover: Option<PathBuf>) {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel::<SmtcEvent>();
    let handle = spawn_smtc_thread(Vec::new(), dump_cover, move |ev| {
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
                        "[+{:.0}ms] STATE app={} playing={} title={:?} artist={:?} prog={:.3} end={:.2}s toggle={} next={} prev={}",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        s.app_id, s.is_playing, s.title, s.artist, s.progress, s.end_sec,
                        s.can_toggle, s.can_next, s.can_prev
                    ));
                    initial_state = Some(s);
                }
                SmtcEvent::CoverRgba { size, rgba } => {
                    emit(&format!(
                        "[+{:.0}ms] COVER_RGBA size={size} bytes={}",
                        t0.elapsed().as_secs_f64() * 1000.0,
                        rgba.len()
                    ));
                    saw_cover = true;
                }
                SmtcEvent::CoverFallbackDefault => emit("COVER_FALLBACK_DEFAULT"),
            }
        }
        if initial_state.is_some() && saw_cover {
            break;
        }
    }

    // Non-destructive bidirectional round-trip test: toggle -> wait state flip -> toggle back!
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
        }
    }
    handle.send(SmtcCommand::Shutdown);
    std::thread::sleep(Duration::from_millis(100));
}
