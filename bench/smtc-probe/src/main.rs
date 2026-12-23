use std::env;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn status_name(st: PlaybackStatus) -> &'static str {
    match st {
        PlaybackStatus::Closed => "Closed",
        PlaybackStatus::Opened => "Opened",
        PlaybackStatus::Changing => "Changing",
        PlaybackStatus::Stopped => "Stopped",
        PlaybackStatus::Playing => "Playing",
        PlaybackStatus::Paused => "Paused",
        _ => "Unknown",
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

fn winrt_age_sec(universal_time_100ns: i64) -> f64 {
    // Windows FILETIME epoch (1601-01-01) to Unix epoch (1970-01-01) in 100ns ticks
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    if universal_time_100ns <= EPOCH_DIFF_100NS {
        return -1.0;
    }
    let now_100ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64 / 100)
        .unwrap_or(0);
    (now_100ns - (universal_time_100ns - EPOCH_DIFF_100NS)) as f64 / 10_000_000.0
}

fn dump_session(tag: &str, s: &Session) {
    let app_id = s.SourceAppUserModelId().map(|v| v.to_string()).unwrap_or_default();
    println!("--- [{tag}] app_id={app_id} ---");

    if let Ok(info) = s.GetPlaybackInfo() {
        let st = info.PlaybackStatus().map(status_name).unwrap_or("Err");
        if let Ok(ctrl) = info.Controls() {
            println!(
                "  playback={st} toggle={} next={} prev={} pos_seek={}",
                ctrl.IsPlayPauseToggleEnabled().unwrap_or(false),
                ctrl.IsNextEnabled().unwrap_or(false),
                ctrl.IsPreviousEnabled().unwrap_or(false),
                ctrl.IsPlaybackPositionEnabled().unwrap_or(false),
            );
        } else {
            println!("  playback={st}");
        }
    }

    if let Ok(tl) = s.GetTimelineProperties() {
        let start_s = tl.StartTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(-1.0);
        let end_s = tl.EndTime().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(-1.0);
        let pos_s = tl.Position().map(|t| t.Duration as f64 / 10_000_000.0).unwrap_or(-1.0);
        let upd_age = tl.LastUpdatedTime().map(|d| winrt_age_sec(d.UniversalTime)).unwrap_or(-1.0);
        let flag = if end_s <= 0.0 { " [NO_DURATION]" } else if upd_age > 300.0 { " [STALE_TS]" } else { "" };
        println!("  timeline: pos={pos_s:.2}s / end={end_s:.2}s (start={start_s:.2}s, updated_age={upd_age:.2}s){flag}");
    }

    let t0 = Instant::now();
    match s.TryGetMediaPropertiesAsync().and_then(|op| op.join()) {
        Ok(props) => {
            let meta_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let title = props.Title().map(|v| v.to_string()).unwrap_or_default();
            let artist = props.Artist().map(|v| v.to_string()).unwrap_or_default();
            let album = props.AlbumTitle().map(|v| v.to_string()).unwrap_or_default();
            let album_artist = props.AlbumArtist().map(|v| v.to_string()).unwrap_or_default();
            let track_no = props.TrackNumber().unwrap_or(0);
            println!(
                "  media ({meta_ms:.2}ms): title={title:?} artist={artist:?} album={album:?} album_artist={album_artist:?} track={track_no}"
            );
            match props.Thumbnail() {
                Ok(thumb) => {
                    let tt = Instant::now();
                    match thumb.OpenReadAsync().and_then(|op| op.join()) {
                        Ok(stream) => {
                            let size = stream.Size().unwrap_or(0);
                            if size > 0 && size < 16 * 1024 * 1024 {
                                let reader = DataReader::CreateDataReader(&stream).ok();
                                if let Some(r) = reader {
                                    let loaded = r.LoadAsync(size as u32).and_then(|op| op.join()).unwrap_or(0);
                                    let mut buf = vec![0u8; loaded as usize];
                                    let _ = r.ReadBytes(&mut buf);
                                    let fmt = sniff_image_format(&buf);
                                    let thumb_ms = tt.elapsed().as_secs_f64() * 1000.0;
                                    println!("  thumbnail: PRESENT bytes={loaded} fmt={fmt} read_ms={thumb_ms:.2}ms");
                                }
                            } else {
                                println!("  thumbnail: EMPTY/OVERSIZE size={size}");
                            }
                        }
                        Err(e) => println!("  thumbnail: OPEN_ERR {e:?}"),
                    }
                }
                Err(_) => println!("  thumbnail: NONE"),
            }
        }
        Err(e) => println!("  media: ERR {e:?}"),
    }
}

fn attach_session_events(s: &Session, t0: Instant) {
    let _ = s.MediaPropertiesChanged(&TypedEventHandler::new(move |sess: windows::core::Ref<Session>, _| {
        if let Some(ss) = sess.as_ref() {
            println!("[+{:.0}ms] EVENT MediaPropertiesChanged", t0.elapsed().as_secs_f64() * 1000.0);
            dump_session("EVENT_MEDIA", ss);
        }
        Ok(())
    }));
    let _ = s.PlaybackInfoChanged(&TypedEventHandler::new(move |sess: windows::core::Ref<Session>, _| {
        if let Some(ss) = sess.as_ref() {
            let st = ss.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).map(status_name).unwrap_or("Err");
            println!("[+{:.0}ms] EVENT PlaybackInfoChanged status={st}", t0.elapsed().as_secs_f64() * 1000.0);
        }
        Ok(())
    }));
    let _ = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |sess: windows::core::Ref<Session>, _| {
        if let Some(ss) = sess.as_ref() {
            let pos = ss.GetTimelineProperties().and_then(|t| t.Position()).map(|d| d.Duration as f64 / 10_000_000.0).unwrap_or(-1.0);
            println!("[+{:.0}ms] EVENT TimelinePropertiesChanged pos={pos:.2}s", t0.elapsed().as_secs_f64() * 1000.0);
        }
        Ok(())
    }));
}

fn main() -> windows::core::Result<()> {
    let mut watch_sec = 8u64;
    let mut it = env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--watch" {
            watch_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(8);
        }
    }

    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let t0 = Instant::now();
    let mgr = SessionManager::RequestAsync()?.join()?;
    println!("SMTC_MANAGER_READY ({:.2}ms)", t0.elapsed().as_secs_f64() * 1000.0);

    let sessions = mgr.GetSessions()?;
    println!("TOTAL_SESSIONS={}", sessions.Size()?);
    for i in 0..sessions.Size()? {
        if let Ok(s) = sessions.GetAt(i) {
            dump_session(&format!("SESSION_{i}"), &s);
        }
    }

    let cur = mgr.GetCurrentSession().ok();
    if let Some(ref c) = cur {
        println!("\nCURRENT_SESSION:");
        dump_session("CURRENT", c);
        attach_session_events(c, t0);
    } else {
        println!("\nCURRENT_SESSION=NONE");
    }

    let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |m: windows::core::Ref<SessionManager>, _| {
        println!("[+{:.0}ms] EVENT CurrentSessionChanged", t0.elapsed().as_secs_f64() * 1000.0);
        if let Some(mm) = m.as_ref() {
            if let Ok(c) = mm.GetCurrentSession() {
                dump_session("NEW_CURRENT", &c);
            }
        }
        Ok(())
    }));
    let _ = mgr.SessionsChanged(&TypedEventHandler::new(move |m: windows::core::Ref<SessionManager>, _| {
        let n = m.as_ref().and_then(|mm| mm.GetSessions().ok()).and_then(|s| s.Size().ok()).unwrap_or(0);
        println!("[+{:.0}ms] EVENT SessionsChanged count={n}", t0.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }));

    println!("\nWATCHING_EVENTS_FOR={watch_sec}s (zero polling)...");
    std::thread::sleep(Duration::from_secs(watch_sec));
    println!("SMTC_PROBE_DONE");
    unsafe { CoUninitialize() };
    Ok(())
}
