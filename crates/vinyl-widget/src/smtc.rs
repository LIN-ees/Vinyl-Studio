//! Event-driven background MTA WinRT SMTC bridge (zero polling).
//! - Hashes raw cover bytes (FNV-1a 64) BEFORE decoding.
//! - Debounces `thumbnail: NONE` for 200ms so track switches never flash the fallback label.
//! - Center-square crops (`object-fit: cover`) every artwork to 512x512 RGBA8.
//! - Runs bidirectional transport commands off the UI thread.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use windows::core::Ref;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::cover_hd::{qualifies_for_hd, CoverFingerprint, HdCoverWorker, HdRequest};
use crate::media_source::{friendly_source_name, pick_best_session_index, SessionSummary};
use crate::palette::{extract_vinyl_palette, VinylPalette};
use crate::physics::compute_smtc_progress;

const NONE_DEBOUNCE: Duration = Duration::from_millis(200);
const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;

#[derive(Debug, Clone)]
pub struct SmtcSnapshot {
    pub has_session: bool,
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub can_toggle: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    pub progress: f32,
    pub end_sec: f64,
    pub timeline_updated_ms: u64,
}

impl Default for SmtcSnapshot {
    fn default() -> Self {
        Self {
            has_session: false,
            app_id: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            is_playing: false,
            can_toggle: true,
            can_next: false,
            can_prev: false,
            can_seek: false,
            progress: 0.28,
            end_sec: 0.0,
            timeline_updated_ms: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum SmtcEvent {
    State(SmtcSnapshot),
    CoverRgba {
        size: u32,
        rgba: Vec<u8>,
        palette: VinylPalette,
        raw_bytes: Option<Vec<u8>>,
        smtc_hash: u64,
    },
    CoverHdUpgrade {
        size: u32,
        rgba: Vec<u8>,
    },
    CoverFallbackDefault,
    SessionsList(Vec<SessionSummary>),
}

#[derive(Debug)]
pub enum SmtcCommand {
    TogglePlayPause,
    Next,
    Previous,
    SeekPosition(i64),
    UpdatePolicy {
        pinned_source: Option<String>,
        ignored_sources: Vec<String>,
    },
    SetFetchHdCover(bool),
    CancelHdFetch,
    RetryHdFetch,
    #[allow(dead_code)]
    Shutdown,
}

enum WorkerMsg {
    Cmd(SmtcCommand),
    RescanManager,
    RefreshSession,
}

pub struct SmtcHandle {
    cmd_tx: Sender<WorkerMsg>,
}

impl SmtcHandle {
    pub fn send(&self, cmd: SmtcCommand) {
        let _ = self.cmd_tx.send(WorkerMsg::Cmd(cmd));
    }
}

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Exact 1:1 center-square crop (`object-fit: cover`). Downscales ONLY when `side > max_size`;
/// smaller covers upload at native resolution for hardware GPU sampling (zero CPU upscale waste).
pub fn crop_cover_square_rgba(img: &DynamicImage, max_size: u32) -> (u32, Vec<u8>) {
    let (w, h) = img.dimensions();
    let side = w.min(h).max(1);
    let ox = (w.saturating_sub(side)) / 2;
    let oy = (h.saturating_sub(side)) / 2;
    let cropped = img.crop_imm(ox, oy, side, side);
    if side > max_size {
        (
            max_size,
            cropped
                .resize_exact(max_size, max_size, FilterType::Triangle)
                .to_rgba8()
                .into_raw(),
        )
    } else {
        (side, cropped.to_rgba8().into_raw())
    }
}

fn sniff_image_format(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "PNG"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "JPEG"
    } else if bytes.starts_with(b"BM") {
        "BMP"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "WEBP"
    } else {
        "OTHER"
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn winrt_age_sec(universal_time_100ns: i64) -> f64 {
    if universal_time_100ns <= EPOCH_DIFF_100NS {
        return -1.0;
    }
    let now_100ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64 / 100)
        .unwrap_or(0);
    (now_100ns - (universal_time_100ns - EPOCH_DIFF_100NS)) as f64 / 10_000_000.0
}

fn list_sessions(mgr: &SessionManager) -> Vec<(Session, SessionSummary)> {
    let Ok(sessions) = mgr.GetSessions() else {
        return Vec::new();
    };
    let count = sessions.Size().unwrap_or(0);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(s) = sessions.GetAt(i) else { continue };
        let app_id = s
            .SourceAppUserModelId()
            .map(|v| v.to_string())
            .unwrap_or_default();
        let is_playing = s
            .GetPlaybackInfo()
            .ok()
            .and_then(|info| info.PlaybackStatus().ok())
            == Some(PlaybackStatus::Playing);
        let summary = SessionSummary {
            friendly_name: friendly_source_name(&app_id),
            app_id,
            is_playing,
            title: String::new(),
        };
        out.push((s, summary));
    }
    out
}

fn pick_session(
    mgr: &SessionManager,
    pinned_source: Option<&str>,
    ignored: &[String],
) -> (Option<Session>, Vec<SessionSummary>) {
    let entries = list_sessions(mgr);
    let summaries: Vec<SessionSummary> = entries.iter().map(|(_, s)| s.clone()).collect();
    let cur_id = mgr
        .GetCurrentSession()
        .ok()
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|v| v.to_string());
    let cur_idx = cur_id
        .as_deref()
        .and_then(|cid| summaries.iter().position(|s| s.app_id == cid));
    let picked = pick_best_session_index(&summaries, cur_idx, pinned_source, ignored)
        .map(|i| entries[i].0.clone());
    (picked, summaries)
}

struct SessionSub {
    session: Session,
    app_id: String,
    tok_media: i64,
    tok_playback: i64,
    tok_timeline: i64,
}

impl SessionSub {
    fn detach(self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tok_media);
        let _ = self.session.RemovePlaybackInfoChanged(self.tok_playback);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tok_timeline);
    }
}

pub fn spawn_smtc_thread<F>(
    mut pinned_source: Option<String>,
    mut ignored_sources: Vec<String>,
    initial_fetch_hd: bool,
    dump_cover_path: Option<PathBuf>,
    on_event: F,
) -> SmtcHandle
where
    F: Fn(SmtcEvent) + Send + Sync + 'static,
{
    let (tx, rx): (Sender<WorkerMsg>, Receiver<WorkerMsg>) = mpsc::channel();
    let tx_mgr = tx.clone();
    let on_event = std::sync::Arc::new(on_event);
    let on_hd = std::sync::Arc::clone(&on_event);

    thread::Builder::new()
        .name("vinyl-smtc".into())
        .spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mgr = match SessionManager::RequestAsync().and_then(|op| op.join()) {
                Ok(m) => m,
                Err(e) => {
                    eprintln!("SMTC_INIT_ERR={e:?}");
                    unsafe { CoUninitialize() };
                    return;
                }
            };

            let tx1 = tx_mgr.clone();
            let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(
                move |_: Ref<SessionManager>, _| {
                    let _ = tx1.send(WorkerMsg::RescanManager);
                    Ok(())
                },
            ));
            let tx2 = tx_mgr.clone();
            let _ = mgr.SessionsChanged(&TypedEventHandler::new(
                move |_: Ref<SessionManager>, _| {
                    let _ = tx2.send(WorkerMsg::RescanManager);
                    Ok(())
                },
            ));

            let mut sub: Option<SessionSub> = None;
            let mut last_cover_hash: Option<u64> = None;
            let mut pending_none_deadline: Option<Instant> = None;
            let mut dumped_once = false;
            let mut is_fallback = true;
            let mut hd_worker = HdCoverWorker::new(initial_fetch_hd, move |size, rgba| {
                on_hd(SmtcEvent::CoverHdUpgrade { size, rgba });
            });
            let mut last_hd_req: Option<HdRequest> = None;

            let attach = |mgr: &SessionManager,
                          sub: &mut Option<SessionSub>,
                          tx_ev: &Sender<WorkerMsg>,
                          pinned: Option<&str>,
                          ignored: &[String]| {
                let (next, summaries) = pick_session(mgr, pinned, ignored);
                on_event(SmtcEvent::SessionsList(summaries));
                let next_id = next
                    .as_ref()
                    .and_then(|s| s.SourceAppUserModelId().ok())
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let same = sub
                    .as_ref()
                    .map(|cur| !next_id.is_empty() && cur.app_id == next_id)
                    .unwrap_or(next.is_none());
                if same {
                    return;
                }
                if let Some(old) = sub.take() {
                    old.detach();
                }
                if let Some(s) = next {
                    let t_m = tx_ev.clone();
                    let tok_media = s
                        .MediaPropertiesChanged(&TypedEventHandler::new(
                            move |_: Ref<Session>, _| {
                                let _ = t_m.send(WorkerMsg::RefreshSession);
                                Ok(())
                            },
                        ))
                        .unwrap_or(0);
                    let t_p = tx_ev.clone();
                    let tok_playback = s
                        .PlaybackInfoChanged(&TypedEventHandler::new(
                            move |_: Ref<Session>, _| {
                                let _ = t_p.send(WorkerMsg::RefreshSession);
                                Ok(())
                            },
                        ))
                        .unwrap_or(0);
                    let t_t = tx_ev.clone();
                    let tok_timeline = s
                        .TimelinePropertiesChanged(&TypedEventHandler::new(
                            move |_: Ref<Session>, _| {
                                let _ = t_t.send(WorkerMsg::RefreshSession);
                                Ok(())
                            },
                        ))
                        .unwrap_or(0);
                    *sub = Some(SessionSub {
                        session: s,
                        app_id: next_id,
                        tok_media,
                        tok_playback,
                        tok_timeline,
                    });
                }
            };

            let refresh = |sub: &Option<SessionSub>,
                           last_hash: &mut Option<u64>,
                           pending_none: &mut Option<Instant>,
                           dumped: &mut bool,
                           is_fb: &mut bool,
                           hd_worker: &mut HdCoverWorker,
                           last_hd_req: &mut Option<HdRequest>| {
                let Some(ref active) = sub else {
                    *pending_none = None;
                    hd_worker.cancel_in_flight();
                    *last_hd_req = None;
                    if !*is_fb {
                        *is_fb = true;
                        *last_hash = None;
                        on_event(SmtcEvent::CoverFallbackDefault);
                    }
                    on_event(SmtcEvent::State(SmtcSnapshot::default()));
                    return;
                };

                let s = &active.session;
                let mut snap = SmtcSnapshot {
                    has_session: true,
                    app_id: active.app_id.clone(),
                    ..Default::default()
                };

                let mut raw_can_seek = false;
                if let Ok(info) = s.GetPlaybackInfo() {
                    snap.is_playing =
                        info.PlaybackStatus().ok() == Some(PlaybackStatus::Playing);
                    if let Ok(c) = info.Controls() {
                        snap.can_toggle = c.IsPlayPauseToggleEnabled().unwrap_or(true);
                        snap.can_next = c.IsNextEnabled().unwrap_or(false);
                        snap.can_prev = c.IsPreviousEnabled().unwrap_or(false);
                        raw_can_seek = c.IsPlaybackPositionEnabled().unwrap_or(false);
                    }
                }

                if let Ok(tl) = s.GetTimelineProperties() {
                    let end_s = tl.EndTime().map(|d| d.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                    let pos_s = tl.Position().map(|d| d.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
                    let ts_raw = tl.LastUpdatedTime().map(|d| d.UniversalTime).unwrap_or(0);
                    let age_s = winrt_age_sec(ts_raw);
                    snap.end_sec = end_s;
                    snap.can_seek = end_s > 0.0 && raw_can_seek;
                    snap.progress = compute_smtc_progress(snap.is_playing, pos_s, end_s, age_s);
                    snap.timeline_updated_ms = if ts_raw > EPOCH_DIFF_100NS {
                        ((ts_raw - EPOCH_DIFF_100NS) / 10_000) as u64
                    } else {
                        now_unix_ms()
                    };
                }

                if let Ok(props) = s.TryGetMediaPropertiesAsync().and_then(|op| op.join()) {
                    snap.title = props.Title().map(|v| v.to_string()).unwrap_or_default();
                    snap.artist = props.Artist().map(|v| v.to_string()).unwrap_or_default();
                    snap.album = props.AlbumTitle().map(|v| v.to_string()).unwrap_or_default();
                    // Emit State BEFORE reading Thumbnail()/emitting CoverRgba so the UI updates
                    // track identity and custom-cover lookup before the new cover arrives!
                    on_event(SmtcEvent::State(snap.clone()));

                    let raw_bytes = props
                        .Thumbnail()
                        .ok()
                        .and_then(|th| th.OpenReadAsync().and_then(|op| op.join()).ok())
                        .and_then(|stream| {
                            let sz = stream.Size().ok()?;
                            if sz == 0 || sz > 16 * 1024 * 1024 {
                                return None;
                            }
                            let reader = DataReader::CreateDataReader(&stream).ok()?;
                            let loaded = reader.LoadAsync(sz as u32).and_then(|op| op.join()).ok()?;
                            let mut buf = vec![0u8; loaded as usize];
                            reader.ReadBytes(&mut buf).ok()?;
                            Some(buf)
                        });

                    match raw_bytes {
                        Some(bytes) => {
                            *pending_none = None;
                            let hash = fnv1a_64(&bytes);
                            if *last_hash != Some(hash) {
                                let fmt = sniff_image_format(&bytes);
                                let t_dec = Instant::now();
                                match image::load_from_memory(&bytes) {
                                    Ok(decoded) => {
                                        let dec_ms = t_dec.elapsed().as_secs_f64() * 1000.0;
                                        let (rw, rh) = decoded.dimensions();
                                        let t_crop = Instant::now();
                                        let (out_size, rgba) = crop_cover_square_rgba(&decoded, 512);
                                        let crop_ms = t_crop.elapsed().as_secs_f64() * 1000.0;
                                        let t_pal = Instant::now();
                                        let palette = extract_vinyl_palette(&rgba, out_size, out_size);
                                        let oklab_ms = t_pal.elapsed().as_secs_f64() * 1000.0;
                                        println!(
                                            "SMTC_COVER_DECODED app={} raw_w={rw} raw_h={rh} out_size={out_size} bytes={} fmt={fmt} decode_ms={dec_ms:.2} crop_ms={crop_ms:.2} oklab_ms={oklab_ms:.2} base=({:.2},{:.2},{:.2}) accent=({:.2},{:.2},{:.2}) rim=({:.2},{:.2},{:.2})",
                                            active.app_id,
                                            bytes.len(),
                                            palette.base_tint[0],
                                            palette.base_tint[1],
                                            palette.base_tint[2],
                                            palette.swirl_accent[0],
                                            palette.swirl_accent[1],
                                            palette.swirl_accent[2],
                                            palette.rim_highlight[0],
                                            palette.rim_highlight[1],
                                            palette.rim_highlight[2],
                                        );
                                        if !*dumped {
                                            if let Some(ref p) = dump_cover_path {
                                                if let Some(parent) = p.parent() {
                                                    let _ = std::fs::create_dir_all(parent);
                                                }
                                                let _ = decoded.save(p);
                                                println!("SMTC_COVER_DUMPED={}", p.display());
                                            }
                                            *dumped = true;
                                        }
                                        *last_hash = Some(hash);
                                        *is_fb = false;
                                        on_event(SmtcEvent::CoverRgba {
                                            size: out_size,
                                            rgba,
                                            palette,
                                            raw_bytes: Some(bytes),
                                            smtc_hash: hash,
                                        });
                                        if qualifies_for_hd(rw, rh, &snap.title) {
                                            let req = HdRequest {
                                                smtc_hash: hash,
                                                fingerprint: CoverFingerprint::from_image(&decoded),
                                                title: snap.title.clone(),
                                                artist: snap.artist.clone(),
                                                album: snap.album.clone(),
                                                immediate: false,
                                            };
                                            *last_hd_req = Some(req.clone());
                                            hd_worker.enqueue(req);
                                        } else {
                                            hd_worker.cancel_in_flight();
                                            *last_hd_req = None;
                                        }
                                    }
                                    Err(e) => {
                                        eprintln!("SMTC_COVER_DECODE_ERR fmt={fmt} bytes={} err={e}", bytes.len());
                                        if !*is_fb {
                                            *pending_none = Some(Instant::now() + NONE_DEBOUNCE);
                                        }
                                    }
                                }
                            }
                        }
                        None => {
                            if !*is_fb && pending_none.is_none() {
                                *pending_none = Some(Instant::now() + NONE_DEBOUNCE);
                            }
                        }
                    }
                } else {
                    on_event(SmtcEvent::State(snap));
                }
            };

            attach(&mgr, &mut sub, &tx_mgr, pinned_source.as_deref(), &ignored_sources);
            refresh(&sub, &mut last_cover_hash, &mut pending_none_deadline, &mut dumped_once, &mut is_fallback, &mut hd_worker, &mut last_hd_req);

            loop {
                let wait = match pending_none_deadline {
                    Some(dl) => dl.saturating_duration_since(Instant::now()),
                    None => Duration::from_secs(3600),
                };
                match rx.recv_timeout(wait) {
                    Ok(WorkerMsg::RescanManager) => {
                        attach(&mgr, &mut sub, &tx_mgr, pinned_source.as_deref(), &ignored_sources);
                        refresh(&sub, &mut last_cover_hash, &mut pending_none_deadline, &mut dumped_once, &mut is_fallback, &mut hd_worker, &mut last_hd_req);
                    }
                    Ok(WorkerMsg::RefreshSession) => {
                        refresh(&sub, &mut last_cover_hash, &mut pending_none_deadline, &mut dumped_once, &mut is_fallback, &mut hd_worker, &mut last_hd_req);
                    }
                    Ok(WorkerMsg::Cmd(SmtcCommand::UpdatePolicy {
                        pinned_source: next_pin,
                        ignored_sources: next_ign,
                    })) => {
                        pinned_source = next_pin;
                        ignored_sources = next_ign;
                        last_cover_hash = None;
                        hd_worker.cancel_in_flight();
                        last_hd_req = None;
                        attach(&mgr, &mut sub, &tx_mgr, pinned_source.as_deref(), &ignored_sources);
                        refresh(&sub, &mut last_cover_hash, &mut pending_none_deadline, &mut dumped_once, &mut is_fallback, &mut hd_worker, &mut last_hd_req);
                    }
                    Ok(WorkerMsg::Cmd(SmtcCommand::SetFetchHdCover(en))) => {
                        let was_enabled = hd_worker.is_enabled();
                        hd_worker.set_enabled(en);
                        if en && !was_enabled {
                            if let Some(mut req) = last_hd_req.clone() {
                                req.immediate = true;
                                hd_worker.enqueue(req);
                            }
                        }
                    }
                    Ok(WorkerMsg::Cmd(SmtcCommand::CancelHdFetch)) => {
                        hd_worker.cancel_in_flight();
                    }
                    Ok(WorkerMsg::Cmd(SmtcCommand::RetryHdFetch)) => {
                        if hd_worker.is_enabled() {
                            if let Some(mut req) = last_hd_req.clone() {
                                req.immediate = true;
                                hd_worker.enqueue(req);
                            }
                        }
                    }
                    Ok(WorkerMsg::Cmd(SmtcCommand::Shutdown)) => break,
                    Ok(WorkerMsg::Cmd(cmd)) => {
                        if let Some(ref active) = sub {
                            let tc = Instant::now();
                            let (name, res) = match cmd {
                                SmtcCommand::TogglePlayPause => (
                                    "toggle",
                                    active.session.TryTogglePlayPauseAsync().and_then(|op| op.join()),
                                ),
                                SmtcCommand::Next => (
                                    "next",
                                    active.session.TrySkipNextAsync().and_then(|op| op.join()),
                                ),
                                SmtcCommand::Previous => (
                                    "prev",
                                    active.session.TrySkipPreviousAsync().and_then(|op| op.join()),
                                ),
                                SmtcCommand::SeekPosition(ticks) => (
                                    "seek",
                                    active.session.TryChangePlaybackPositionAsync(ticks).and_then(|op| op.join()),
                                ),
                                SmtcCommand::UpdatePolicy { .. }
                                | SmtcCommand::SetFetchHdCover(_)
                                | SmtcCommand::CancelHdFetch
                                | SmtcCommand::RetryHdFetch
                                | SmtcCommand::Shutdown => unreachable!(),
                            };
                            let ms = tc.elapsed().as_secs_f64() * 1000.0;
                            match res {
                                Ok(ok) => println!("SMTC_CMD_RESULT cmd={name} ok={ok} latency_ms={ms:.2}"),
                                Err(e) => eprintln!("SMTC_CMD_RESULT cmd={name} err={e:?} latency_ms={ms:.2}"),
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(dl) = pending_none_deadline {
                            if Instant::now() >= dl {
                                pending_none_deadline = None;
                                hd_worker.cancel_in_flight();
                                last_hd_req = None;
                                if !is_fallback {
                                    is_fallback = true;
                                    last_cover_hash = None;
                                    on_event(SmtcEvent::CoverFallbackDefault);
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }

            if let Some(old) = sub.take() {
                old.detach();
            }
            unsafe { CoUninitialize() };
        })
        .expect("spawn vinyl-smtc thread");

    SmtcHandle { cmd_tx: tx }
}
