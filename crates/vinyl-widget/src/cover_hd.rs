//! Opt-in HD album art matching, dHash + OKLab verification, atomic disk LRU cache,
//! and lazy background worker (0.5.1). HTTP transport lives in cover_http.rs.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use serde::Deserialize;
use windows::Win32::System::Threading::GetCurrentProcessId;

pub use crate::cover_http::{https_get, parse_allowed_https_url, FetchErr};
use crate::palette::rgb_to_oklab;
use crate::smtc::{crop_cover_square_rgba, fnv1a_64};

const DEBOUNCE: Duration = Duration::from_millis(450);
const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(60);
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_THUMB_BYTES: usize = 256 * 1024;
const MAX_HD_BYTES: usize = 2 * 1024 * 1024;
const MAX_CACHE_FILES: usize = 64;
const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_NEG_CACHE: usize = 128;
const DHASH_MAX_HAMMING: u32 = 14;
const OKLAB_MAX_DE: f32 = 0.14;
const FLAT_LUMA_EPS: f32 = 1.5;
const MIN_ACTIVE_BITS: u32 = 20;

/// Only low-res (`min_side < 256`), square-ish (`0.8 <= w/h <= 1.25`) covers with non-empty title qualify.
/// Blocks 16:9 YouTube/Bilibili video thumbnails from ever leaking titles over the network.
pub fn qualifies_for_hd(raw_w: u32, raw_h: u32, title: &str) -> bool {
    if raw_w == 0 || raw_h == 0 || title.trim().is_empty() {
        return false;
    }
    if raw_w.min(raw_h) >= 256 {
        return false;
    }
    let ratio = raw_w as f32 / raw_h as f32;
    (0.8..=1.25).contains(&ratio)
}

/// Script-aware iTunes storefront router (empirically verified against anonymous iTunes Search API):
/// - Kana -> `JP` (fallback `US`)
/// - Hangul -> `US` (`country=KR` returns 0 anonymously on iTunes Search API)
/// - Other CJK -> `TW` (fallback `US`; `country=CN` omits most catalog results anonymously)
/// - Default -> `US`
pub fn route_itunes_country(title: &str, artist: &str, album: &str) -> &'static str {
    let mut has_cjk = false;
    for ch in title.chars().chain(artist.chars()).chain(album.chars()) {
        if ('\u{3040}'..='\u{309F}').contains(&ch)
            || ('\u{30A0}'..='\u{30FF}').contains(&ch)
            || ('\u{31F0}'..='\u{31FF}').contains(&ch)
        {
            return "JP";
        }
        if ('\u{AC00}'..='\u{D7AF}').contains(&ch)
            || ('\u{1100}'..='\u{11FF}').contains(&ch)
            || ('\u{3130}'..='\u{318F}').contains(&ch)
        {
            return "US";
        }
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch) {
            has_cjk = true;
        }
    }
    if has_cjk {
        "TW"
    } else {
        "US"
    }
}

fn strip_bracket_groups(input: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0u32;
    for ch in input.chars() {
        if ch == open {
            depth += 1;
        } else if ch == close && depth > 0 {
            depth -= 1;
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

/// Strips noisy release suffixes (`(Live)`, `(伴奏)`, `[OST]`, ` - feat. ...`) for higher iTunes recall.
pub fn clean_query_title(title: &str) -> String {
    let orig = title.trim();
    let mut s = strip_bracket_groups(orig, '(', ')');
    s = strip_bracket_groups(&s, '（', '）');
    s = strip_bracket_groups(&s, '[', ']');
    s = strip_bracket_groups(&s, '【', '】');
    for sep in [" feat.", " ft.", " - live", " - remix", " - ver"] {
        if let Some(pos) = s.to_lowercase().find(sep) {
            s.truncate(pos);
        }
    }
    let cleaned = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        orig.to_string()
    } else {
        cleaned
    }
}

/// Extracts primary artist from multi-artist SMTC strings (`周杰伦 / 费玉清` -> `周杰伦`).
pub fn primary_artist(artist: &str) -> String {
    let orig = artist.trim();
    let mut cut = orig.len();
    for sep in ['/', '、', '&', ',', ';'] {
        if let Some(pos) = orig.find(sep) {
            cut = cut.min(pos);
        }
    }
    for kw in [" feat.", " ft."] {
        if let Some(pos) = orig.to_lowercase().find(kw) {
            cut = cut.min(pos);
        }
    }
    let p = orig[..cut].trim();
    if p.is_empty() {
        orig.to_string()
    } else {
        p.to_string()
    }
}

pub fn normalize_title_key(title: &str) -> String {
    clean_query_title(title).to_lowercase()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xF) as usize] as char);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverFingerprint {
    pub dhash: u64,
    pub active_mask: u64,
    pub oklab_mean: [f32; 3],
}

impl CoverFingerprint {
    /// Computes Triangle-resized `9x8` horizontal `dHash` (with flat-zone mask) and `16x16` OKLab mean.
    pub fn from_image(img: &DynamicImage) -> Self {
        let (w, h) = img.dimensions();
        let side = w.min(h).max(1);
        let ox = (w.saturating_sub(side)) / 2;
        let oy = (h.saturating_sub(side)) / 2;
        let sq = img.crop_imm(ox, oy, side, side);

        let g9 = sq.resize_exact(9, 8, FilterType::Triangle).to_rgb8();
        let mut dhash = 0u64;
        let mut active_mask = 0u64;
        let mut bit = 0u32;
        for y in 0..8u32 {
            for x in 0..8u32 {
                let p0 = g9.get_pixel(x, y).0;
                let p1 = g9.get_pixel(x + 1, y).0;
                let l0 = 0.2126 * p0[0] as f32 + 0.7152 * p0[1] as f32 + 0.0722 * p0[2] as f32;
                let l1 = 0.2126 * p1[0] as f32 + 0.7152 * p1[1] as f32 + 0.0722 * p1[2] as f32;
                if l0 > l1 {
                    dhash |= 1u64 << bit;
                }
                if (l0 - l1).abs() > FLAT_LUMA_EPS {
                    active_mask |= 1u64 << bit;
                }
                bit += 1;
            }
        }

        let g16 = sq.resize_exact(16, 16, FilterType::Triangle).to_rgb8();
        let mut sum = [0.0f32; 3];
        for px in g16.pixels() {
            let lab = rgb_to_oklab(px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0);
            sum[0] += lab[0];
            sum[1] += lab[1];
            sum[2] += lab[2];
        }
        let inv = 1.0 / 256.0;
        Self {
            dhash,
            active_mask,
            oklab_mean: [sum[0] * inv, sum[1] * inv, sum[2] * inv],
        }
    }
}

/// Returns `(passed, effective_hamming, raw_hamming, oklab_de)`.
pub fn verify_cover_match(smtc: &CoverFingerprint, cand: &CoverFingerprint) -> (bool, u32, u32, f32) {
    let diff = smtc.dhash ^ cand.dhash;
    let raw_h = diff.count_ones();
    let active = smtc.active_mask | cand.active_mask;
    let active_bits = active.count_ones();
    let dl = smtc.oklab_mean[0] - cand.oklab_mean[0];
    let da = smtc.oklab_mean[1] - cand.oklab_mean[1];
    let db = smtc.oklab_mean[2] - cand.oklab_mean[2];
    let de = (dl * dl + da * da + db * db).sqrt();
    if active_bits >= MIN_ACTIVE_BITS {
        let eff_h = (diff & active).count_ones();
        (eff_h <= DHASH_MAX_HAMMING && de <= OKLAB_MAX_DE, eff_h, raw_h, de)
    } else if active_bits < 8 {
        // Featureless solid-color cover: reject so unrelated dark/blank covers never cross-match.
        (false, raw_h, raw_h, de)
    } else {
        // Low-structure minimalist cover (8..20 active bits): require tight raw dHash & OKLab ΔE.
        (raw_h <= 6 && de <= 0.04, raw_h, raw_h, de)
    }
}

#[derive(Deserialize)]
struct ItunesResponse {
    #[serde(default)]
    results: Vec<ItunesItem>,
}

#[derive(Deserialize)]
struct ItunesItem {
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artistName", default)]
    artist_name: String,
    #[serde(rename = "collectionName", default)]
    collection_name: String,
    #[serde(rename = "artworkUrl100", default)]
    artwork_url_100: String,
}

fn score_item(item: &ItunesItem, title_q: &str, artist_q: &str, album_q: &str) -> i32 {
    let mut sc = 0i32;
    let it = clean_query_title(&item.track_name).to_lowercase();
    let ia = primary_artist(&item.artist_name).to_lowercase();
    let ib = clean_query_title(&item.collection_name).to_lowercase();
    if !title_q.is_empty() {
        if it == title_q {
            sc += 50;
        } else if it.contains(title_q) || title_q.contains(&it) {
            sc += 25;
        }
    }
    if !artist_q.is_empty() {
        if ia == artist_q {
            sc += 40;
        } else if ia.contains(artist_q) || artist_q.contains(&ia) {
            sc += 20;
        }
    }
    if !album_q.is_empty() && !ib.is_empty() {
        if ib == album_q {
            sc += 25;
        } else if ib.contains(album_q) || album_q.contains(&ib) {
            sc += 10;
        }
    }
    sc
}

fn upgrade_itunes_artwork_url(url_100: &str) -> Option<String> {
    if parse_allowed_https_url(url_100).is_none() {
        return None;
    }
    if let Some((prefix, _)) = url_100.rsplit_once('/') {
        let up = format!("{prefix}/600x600bb.jpg");
        if parse_allowed_https_url(&up).is_some() {
            return Some(up);
        }
    }
    None
}

fn parse_top_candidates(json_bytes: &[u8], title: &str, artist: &str, album: &str) -> Vec<String> {
    let Ok(resp) = serde_json::from_slice::<ItunesResponse>(json_bytes) else {
        return Vec::new();
    };
    let tq = clean_query_title(title).to_lowercase();
    let aq = primary_artist(artist).to_lowercase();
    let bq = clean_query_title(album).to_lowercase();
    let mut ranked: Vec<(i32, String)> = resp
        .results
        .into_iter()
        .filter(|it| parse_allowed_https_url(&it.artwork_url_100).is_some())
        .map(|it| (score_item(&it, &tq, &aq, &bq), it.artwork_url_100))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    for (_, url) in ranked {
        if !out.contains(&url) {
            out.push(url);
            if out.len() >= 2 {
                break;
            }
        }
    }
    out
}

pub fn resolve_cover_cache_dir() -> PathBuf {
    if let Some(ov) = std::env::var_os("VINYL_COVER_CACHE_DIR") {
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").is_file() {
                return dir.join("data").join("cover_cache");
            }
        }
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("VinylStudio").join("cover_cache")
}

pub fn read_cached_hd_jpeg(dir: &Path, smtc_hash: u64) -> Option<DynamicImage> {
    let path = dir.join(format!("{smtc_hash:016x}.jpg"));
    let bytes = fs::read(&path).ok()?;
    match image::load_from_memory(&bytes) {
        Ok(img) if img.dimensions().0.min(img.dimensions().1) >= 300 => {
            if let Ok(f) = File::options().write(true).open(&path) {
                let _ = f.set_modified(SystemTime::now());
            }
            Some(img)
        }
        _ => {
            let _ = fs::remove_file(&path);
            None
        }
    }
}

pub fn write_cached_hd_jpeg(dir: &Path, smtc_hash: u64, raw_jpeg: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let pid = unsafe { GetCurrentProcessId() };
    let tmp = dir.join(format!("{smtc_hash:016x}.{pid}.tmp"));
    let dst = dir.join(format!("{smtc_hash:016x}.jpg"));
    fs::write(&tmp, raw_jpeg)?;
    if let Err(e) = fs::rename(&tmp, &dst) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    evict_cache_lru(dir, MAX_CACHE_FILES, MAX_CACHE_BYTES);
    Ok(())
}

pub fn evict_cache_lru(dir: &Path, max_files: usize, max_bytes: u64) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for ent in rd.flatten() {
        let p = ent.path();
        if p.extension().and_then(|e| e.to_str()) != Some("jpg") {
            continue;
        }
        if let Ok(meta) = ent.metadata() {
            let mt = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let len = meta.len();
            total = total.saturating_add(len);
            entries.push((mt, len, p));
        }
    }
    if entries.len() <= max_files && total <= max_bytes {
        return;
    }
    entries.sort_by_key(|e| e.0); // oldest mtime first
    let mut count = entries.len();
    for (_, len, path) in entries {
        if count <= max_files && total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            count -= 1;
            total = total.saturating_sub(len);
        }
    }
}

#[derive(Debug, Default)]
pub struct NegativeCache {
    items: VecDeque<(u64, String)>,
}

impl NegativeCache {
    pub fn contains(&self, hash: u64, norm_title: &str) -> bool {
        self.items.iter().any(|(h, t)| *h == hash && t == norm_title)
    }

    pub fn insert(&mut self, hash: u64, norm_title: String) {
        if self.contains(hash, &norm_title) {
            return;
        }
        if self.items.len() >= MAX_NEG_CACHE {
            self.items.pop_front();
        }
        self.items.push_back((hash, norm_title));
    }
}

#[derive(Clone)]
pub struct HdRequest {
    pub smtc_hash: u64,
    pub fingerprint: CoverFingerprint,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub immediate: bool,
}

struct HdJob {
    gen: u64,
    req: HdRequest,
}

#[derive(Debug)]
struct MatchOutcome {
    raw_bytes: Vec<u8>,
    image: DynamicImage,
    eff_h: u32,
    raw_h: u32,
    de: f32,
    hd_url: String,
    country: &'static str,
}

fn fetch_and_verify_itunes(
    req: &HdRequest,
    should_abort: &dyn Fn() -> bool,
    backoff_until: &mut Option<Instant>,
) -> Result<Option<MatchOutcome>, FetchErr> {
    if let Some(until) = *backoff_until {
        if Instant::now() < until {
            return Ok(None);
        }
        *backoff_until = None;
    }
    let clean_t = clean_query_title(&req.title);
    let artist_p = primary_artist(&req.artist);
    let term = if artist_p.is_empty() {
        clean_t.clone()
    } else {
        format!("{clean_t} {artist_p}")
    };
    let country = route_itunes_country(&req.title, &req.artist, &req.album);
    let mut countries = vec![country];
    if country == "TW" || country == "JP" {
        countries.push("US");
    }

    for c_code in countries {
        if should_abort() {
            return Ok(None);
        }
        let search_url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit=5&country={c_code}",
            percent_encode(&term)
        );
        let json_bytes = match https_get(&search_url, MAX_JSON_BYTES) {
            Ok(b) => b,
            Err(FetchErr::RateLimited(code)) => {
                *backoff_until = Some(Instant::now() + RATE_LIMIT_BACKOFF);
                println!("HD_COVER_RATE_LIMITED code={code} backoff_s=60");
                return Err(FetchErr::RateLimited(code));
            }
            Err(e) => return Err(e),
        };
        let candidates = parse_top_candidates(&json_bytes, &req.title, &req.artist, &req.album);
        if candidates.is_empty() {
            continue;
        }
        for url_100 in candidates {
            if should_abort() {
                return Ok(None);
            }
            let thumb_bytes = match https_get(&url_100, MAX_THUMB_BYTES) {
                Ok(b) => b,
                Err(FetchErr::RateLimited(code)) => {
                    *backoff_until = Some(Instant::now() + RATE_LIMIT_BACKOFF);
                    println!("HD_COVER_RATE_LIMITED code={code} backoff_s=60");
                    return Err(FetchErr::RateLimited(code));
                }
                Err(_) => continue,
            };
            let Ok(thumb_img) = image::load_from_memory(&thumb_bytes) else {
                continue;
            };
            let cand_fp = CoverFingerprint::from_image(&thumb_img);
            let (ok, eff_h, raw_h, de) = verify_cover_match(&req.fingerprint, &cand_fp);
            println!(
                "HD_COVER_CHECK country={c_code} ok={ok} eff_h={eff_h} raw_h={raw_h} oklab_de={de:.3} thumb_b={}",
                thumb_bytes.len()
            );
            if !ok {
                continue;
            }
            if should_abort() {
                return Ok(None);
            }
            let Some(hd_url) = upgrade_itunes_artwork_url(&url_100) else {
                continue;
            };
            let hd_bytes = match https_get(&hd_url, MAX_HD_BYTES) {
                Ok(b) => b,
                Err(FetchErr::RateLimited(code)) => {
                    *backoff_until = Some(Instant::now() + RATE_LIMIT_BACKOFF);
                    println!("HD_COVER_RATE_LIMITED code={code} backoff_s=60");
                    return Err(FetchErr::RateLimited(code));
                }
                Err(_) => continue,
            };
            let Ok(hd_img) = image::load_from_memory(&hd_bytes) else {
                continue;
            };
            if hd_img.dimensions().0.min(hd_img.dimensions().1) < 300 {
                continue;
            }
            return Ok(Some(MatchOutcome {
                raw_bytes: hd_bytes,
                image: hd_img,
                eff_h,
                raw_h,
                de,
                hd_url,
                country: c_code,
            }));
        }
    }
    Ok(None)
}

pub struct HdCoverWorker {
    enabled: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
    tx: Option<Sender<HdJob>>,
    on_ready: Arc<dyn Fn(u32, Vec<u8>) + Send + Sync + 'static>,
}

impl HdCoverWorker {
    pub fn new<F>(initial_enabled: bool, on_ready: F) -> Self
    where
        F: Fn(u32, Vec<u8>) + Send + Sync + 'static,
    {
        Self {
            enabled: Arc::new(AtomicBool::new(initial_enabled)),
            gen: Arc::new(AtomicU64::new(0)),
            tx: None,
            on_ready: Arc::new(on_ready),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
        if !enabled {
            self.cancel_in_flight();
        }
    }

    pub fn cancel_in_flight(&self) {
        self.gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn enqueue(&mut self, req: HdRequest) {
        if !self.is_enabled() {
            return;
        }
        let gen_id = self.gen.fetch_add(1, Ordering::AcqRel) + 1;
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<HdJob>();
            let en = Arc::clone(&self.enabled);
            let gen = Arc::clone(&self.gen);
            let cb = Arc::clone(&self.on_ready);
            // Detached thread: never `join()`ed on app quit so slow DNS/TLS never blocks exit.
            let _ = thread::Builder::new().name("vinyl-cover-hd".into()).spawn(move || {
                let cache_dir = resolve_cover_cache_dir();
                let mut neg = NegativeCache::default();
                let mut backoff_until: Option<Instant> = None;
                let mut pending: Option<HdJob> = None;
                let mut deadline: Option<Instant> = None;

                loop {
                    let msg = match deadline {
                        Some(dl) => match rx.recv_timeout(dl.saturating_duration_since(Instant::now())) {
                            Ok(j) => Some(j),
                            Err(RecvTimeoutError::Timeout) => None,
                            Err(RecvTimeoutError::Disconnected) => break,
                        },
                        None => match rx.recv() {
                            Ok(j) => Some(j),
                            Err(_) => break,
                        },
                    };
                    if let Some(j) = msg {
                        let immediate = j.req.immediate;
                        pending = Some(j);
                        deadline = if immediate { Some(Instant::now()) } else { Some(Instant::now() + DEBOUNCE) };
                        continue;
                    }
                    let Some(job) = pending.take() else {
                        deadline = None;
                        continue;
                    };
                    deadline = None;
                    let stale = || !en.load(Ordering::Acquire) || gen.load(Ordering::Acquire) != job.gen;
                    if stale() {
                        continue;
                    }
                    let norm_t = normalize_title_key(&job.req.title);
                    if let Some(cached) = read_cached_hd_jpeg(&cache_dir, job.req.smtc_hash) {
                        if !stale() {
                            let (sz, rgba) = crop_cover_square_rgba(&cached, 512);
                            println!("HD_COVER_CACHE_HIT hash={:016x} size={sz}", job.req.smtc_hash);
                            cb(sz, rgba);
                        }
                        continue;
                    }
                    if neg.contains(job.req.smtc_hash, &norm_t) {
                        continue;
                    }
                    match fetch_and_verify_itunes(&job.req, &stale, &mut backoff_until) {
                        Ok(Some(m)) => {
                            let _ = write_cached_hd_jpeg(&cache_dir, job.req.smtc_hash, &m.raw_bytes);
                            if !stale() {
                                let (sz, rgba) = crop_cover_square_rgba(&m.image, 512);
                                println!(
                                    "HD_COVER_UPGRADED country={} size={sz} bytes={} eff_h={} raw_h={} oklab_de={:.3}",
                                    m.country, m.raw_bytes.len(), m.eff_h, m.raw_h, m.de
                                );
                                cb(sz, rgba);
                            }
                        }
                        Ok(None) => {
                            if !stale() {
                                neg.insert(job.req.smtc_hash, norm_t);
                                println!("HD_COVER_REJECTED hash={:016x}", job.req.smtc_hash);
                            }
                        }
                        Err(_) => {
                            if !stale() {
                                neg.insert(job.req.smtc_hash, norm_t);
                            }
                        }
                    }
                }
            });
            self.tx = Some(tx);
        }
        if let Some(ref tx) = self.tx {
            let _ = tx.send(HdJob { gen: gen_id, req });
        }
    }
}

/// Synchronous single-shot probe for `--hd-cover-probe` empirical CLI verification.
pub fn probe_hd_cover_sync(
    title: &str,
    artist: &str,
    album: &str,
    thumb_path: &Path,
    out_hd_path: &Path,
) -> i32 {
    let Ok(bytes) = fs::read(thumb_path) else {
        eprintln!("HD_PROBE_ERR=read_thumb_failed");
        return 1;
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
        eprintln!("HD_PROBE_ERR=decode_thumb_failed");
        return 1;
    };
    let (rw, rh) = img.dimensions();
    let hash = fnv1a_64(&bytes);
    let cache_dir = resolve_cover_cache_dir();
    let t0 = Instant::now();
    if let Some(cached) = read_cached_hd_jpeg(&cache_dir, hash) {
        let (cw, ch) = cached.dimensions();
        let _ = cached.save(out_hd_path);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "HD_PROBE_RESULT status=CACHE_HIT hash={hash:016x} raw={rw}x{rh} hd={cw}x{ch} elapsed_ms={ms:.2} http=0"
        );
        return 0;
    }
    if !qualifies_for_hd(rw, rh, title) {
        println!("HD_PROBE_RESULT status=SKIPPED_FILTER hash={hash:016x} raw={rw}x{rh}");
        return 0;
    }
    let req = HdRequest {
        smtc_hash: hash,
        fingerprint: CoverFingerprint::from_image(&img),
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        immediate: true,
    };
    let mut backoff = None;
    match fetch_and_verify_itunes(&req, &|| false, &mut backoff) {
        Ok(Some(m)) => {
            let _ = write_cached_hd_jpeg(&cache_dir, hash, &m.raw_bytes);
            let _ = fs::write(out_hd_path, &m.raw_bytes);
            let (cw, ch) = m.image.dimensions();
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!(
                "HD_PROBE_RESULT status=FETCHED country={} hash={hash:016x} raw={rw}x{rh} hd={cw}x{ch} bytes={} eff_h={} raw_h={} oklab_de={:.3} elapsed_ms={ms:.2} url={}",
                m.country, m.raw_bytes.len(), m.eff_h, m.raw_h, m.de, m.hd_url
            );
            0
        }
        Ok(None) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("HD_PROBE_RESULT status=REJECTED_OR_MISS hash={hash:016x} raw={rw}x{rh} elapsed_ms={ms:.2}");
            0
        }
        Err(e) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            eprintln!("HD_PROBE_RESULT status=ERROR err={e:?} elapsed_ms={ms:.2}");
            2
        }
    }
}
