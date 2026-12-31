//! Local drag-and-drop custom cover overrides (`%APPDATA%\VinylStudio\covers\`).
//! - Never uses `ImageReader::open` (uses `fs::read` + `Cursor`) to avoid `BufReader<File>` bloat.
//! - Enforces `is_file()`, `<= 16 MiB`, `image::Limits` (`<= 8192 px`, `<= 64 MiB` decode RAM).
//! - Applies EXIF orientation, center-crops to `512×512`, composites alpha over `#12141A` matte,
//!   and atomically persists JPEG Q92 (`<fnv1a>.jpg` for Explorer thumbnails).
//! - Preserves parenthetical edition suffixes (`(Live)` vs studio) in override keys.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use windows::core::{w, PCWSTR};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::cover_hd::primary_artist;
use crate::palette::{extract_vinyl_palette, VinylPalette};
use crate::smtc::{crop_cover_square_rgba, fnv1a_64};

pub const MAX_DROP_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_IMAGE_DIM: u32 = 8192;
pub const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;
pub const CUSTOM_COVER_SIZE: u32 = 512;
pub const JPEG_QUALITY: u8 = 92;
const MATTE_RGB: [u8; 3] = [18, 20, 26]; // #12141A

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomCoverScope {
    Album,
    Track,
}

impl CustomCoverScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Album => "Album",
            Self::Track => "Track",
        }
    }
}

/// Normalizes custom-cover metadata keys with `trim + lowercase + collapse whitespace`.
/// Intentionally keeps parentheses/brackets (`(Live)`, `(Acoustic)`) so editions never collide!
pub fn normalize_custom_field(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn is_placeholder_album(norm_album: &str) -> bool {
    matches!(
        norm_album,
        "" | "unknown album"
            | "未知专辑"
            | "unknown"
            | "single"
            | "ep"
            | "none"
            | "null"
            | "n/a"
            | "various"
            | "default"
    )
}

pub fn custom_cover_key(artist: &str, title: &str, album: &str) -> Option<(u64, CustomCoverScope)> {
    let norm_artist = normalize_custom_field(&primary_artist(artist));
    let norm_title = normalize_custom_field(title);
    let norm_album = normalize_custom_field(album);
    if norm_title.is_empty() && norm_album.is_empty() {
        return None;
    }
    if !is_placeholder_album(&norm_album) {
        let key_str = format!("album|{norm_artist}|{norm_album}");
        Some((fnv1a_64(key_str.as_bytes()), CustomCoverScope::Album))
    } else if !norm_title.is_empty() {
        let key_str = format!("track|{norm_artist}|{norm_title}");
        Some((fnv1a_64(key_str.as_bytes()), CustomCoverScope::Track))
    } else {
        None
    }
}

/// Strictly matches formats already enabled in `crates/vinyl-widget/Cargo.toml`.
pub fn is_supported_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp"
    )
}

/// Roaming custom covers dir (exempt from automatic LRU eviction):
/// 1. `VINYL_CUSTOM_COVERS_DIR` env override (tests)
/// 2. `<exe_dir>\data\covers` when `portable.flag` exists
/// 3. `%APPDATA%\VinylStudio\covers` (fallback `LOCALAPPDATA`, then `temp_dir`)
pub fn resolve_custom_covers_dir() -> PathBuf {
    if let Some(ov) = std::env::var_os("VINYL_CUSTOM_COVERS_DIR") {
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").is_file() {
                return dir.join("data").join("covers");
            }
        }
    }
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("VinylStudio").join("covers")
}

/// Composites any semi-transparent pixels over `#12141A` matte and forces alpha = 255.
pub fn composite_alpha_over_matte(rgba: &mut [u8]) {
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a < 255 {
            let inv = 255 - a;
            px[0] = ((px[0] as u32 * a + MATTE_RGB[0] as u32 * inv + 127) / 255) as u8;
            px[1] = ((px[1] as u32 * a + MATTE_RGB[1] as u32 * inv + 127) / 255) as u8;
            px[2] = ((px[2] as u32 * a + MATTE_RGB[2] as u32 * inv + 127) / 255) as u8;
            px[3] = 255;
        }
    }
}

/// Decodes in-memory bytes with strict anti-zip-bomb `Limits` and applies EXIF orientation.
pub fn decode_bytes_safe_with_exif(raw: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| format!("format sniff failed: {e}"))?;
    let mut lim = Limits::default();
    lim.max_image_width = Some(MAX_IMAGE_DIM);
    lim.max_image_height = Some(MAX_IMAGE_DIM);
    lim.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(lim);
    let mut dec = reader
        .into_decoder()
        .map_err(|e| format!("decoder init failed: {e}"))?;
    let orient = dec.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img =
        DynamicImage::from_decoder(dec).map_err(|e| format!("image decode failed: {e}"))?;
    img.apply_orientation(orient);
    Ok(img)
}

/// Safely reads, validates, EXIF-rotates, crops to `<= 512×512`, composites alpha over `#12141A`,
/// and encodes JPEG Q92 for atomic disk persistence. Returns `(size, rgba_512, jpeg_bytes)`.
pub fn load_and_prepare_drop_image(path: &Path) -> Result<(u32, Vec<u8>, Vec<u8>), String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat failed: {e}"))?;
    if !meta.is_file() {
        return Err("dropped path is not a regular file".to_string());
    }
    let len = meta.len();
    if len == 0 || len > MAX_DROP_FILE_BYTES {
        return Err(format!("file size out of bounds: {len} bytes"));
    }
    let raw = fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    let img = decode_bytes_safe_with_exif(&raw)?;
    let (size, mut rgba) = crop_cover_square_rgba(&img, CUSTOM_COVER_SIZE);
    composite_alpha_over_matte(&mut rgba);

    let mut rgb = Vec::with_capacity((size * size * 3) as usize);
    for px in rgba.chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }
    let mut jpg = Vec::with_capacity(64 * 1024);
    let mut enc = JpegEncoder::new_with_quality(&mut jpg, JPEG_QUALITY);
    enc.encode(&rgb, size, size, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("jpeg encode failed: {e}"))?;
    Ok((size, rgba, jpg))
}

pub fn save_custom_cover_atomic(dir: &Path, key: u64, jpg_bytes: &[u8]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let pid = unsafe { GetCurrentProcessId() };
    let tmp = dir.join(format!("{key:016x}.{pid}.tmp"));
    let dst = dir.join(format!("{key:016x}.jpg"));
    fs::write(&tmp, jpg_bytes)?;
    if let Err(e) = fs::rename(&tmp, &dst) {
        let _ = fs::remove_file(&dst);
        if let Err(e2) = fs::rename(&tmp, &dst) {
            let _ = fs::remove_file(&tmp);
            return Err(std::io::Error::new(e2.kind(), format!("{e}; retry: {e2}")));
        }
    }
    let _ = fs::remove_file(dir.join(format!("{key:016x}.png")));
    Ok(dst)
}

pub fn load_custom_cover(dir: &Path, key: u64) -> Option<(u32, Vec<u8>)> {
    for ext in ["jpg", "png"] {
        let p = dir.join(format!("{key:016x}.{ext}"));
        let Ok(raw) = fs::read(&p) else { continue };
        if raw.len() as u64 > MAX_DROP_FILE_BYTES {
            continue;
        }
        let Ok(img) = decode_bytes_safe_with_exif(&raw) else {
            continue;
        };
        let (size, mut rgba) = crop_cover_square_rgba(&img, CUSTOM_COVER_SIZE);
        composite_alpha_over_matte(&mut rgba);
        return Some((size, rgba));
    }
    None
}

pub fn delete_custom_cover(dir: &Path, key: u64) -> bool {
    let mut removed = false;
    for ext in ["jpg", "png"] {
        let p = dir.join(format!("{key:016x}.{ext}"));
        if fs::remove_file(&p).is_ok() {
            removed = true;
        }
    }
    removed
}

pub fn open_custom_covers_folder() {
    let dir = resolve_custom_covers_dir();
    let _ = fs::create_dir_all(&dir);
    let mut wide: Vec<u16> = dir.as_os_str().to_string_lossy().encode_utf16().collect();
    wide.push(0);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

pub struct CustomCoverJob {
    pub generation: u64,
    pub key: u64,
    pub scope: CustomCoverScope,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct CustomCoverResult {
    pub generation: u64,
    pub key: u64,
    pub scope: CustomCoverScope,
    pub size: u32,
    pub rgba: Vec<u8>,
    pub palette: VinylPalette,
}

/// Lazy single-thread background decoder for dropped local images (zero idle thread on startup).
pub struct CustomCoverWorker {
    tx: Sender<CustomCoverJob>,
    current_gen: Arc<AtomicU64>,
}

impl CustomCoverWorker {
    pub fn spawn<F>(current_gen: Arc<AtomicU64>, on_ready: F) -> Self
    where
        F: Fn(CustomCoverResult) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<CustomCoverJob>();
        let gen_ref = Arc::clone(&current_gen);
        thread::Builder::new()
            .name("vinyl-custom-cover".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if job.generation != gen_ref.load(Ordering::Acquire) {
                        continue;
                    }
                    let t0 = Instant::now();
                    match load_and_prepare_drop_image(&job.path) {
                        Ok((size, rgba, jpg_bytes)) => {
                            if job.generation != gen_ref.load(Ordering::Acquire) {
                                continue;
                            }
                            let dir = resolve_custom_covers_dir();
                            if let Err(e) = save_custom_cover_atomic(&dir, job.key, &jpg_bytes) {
                                eprintln!("CUSTOM_COVER_SAVE_ERR key={:016x} err={e}", job.key);
                                continue;
                            }
                            let palette = extract_vinyl_palette(&rgba, size, size);
                            let ms = t0.elapsed().as_secs_f64() * 1000.0;
                            println!(
                                "CUSTOM_COVER_SAVED key={:016x} scope={} size={size} jpg_bytes={} decode_encode_ms={ms:.2}",
                                job.key,
                                job.scope.label(),
                                jpg_bytes.len()
                            );
                            on_ready(CustomCoverResult {
                                generation: job.generation,
                                key: job.key,
                                scope: job.scope,
                                size,
                                rgba,
                                palette,
                            });
                        }
                        Err(err) => {
                            eprintln!(
                                "CUSTOM_COVER_REJECTED path={} err={err}",
                                job.path.display()
                            );
                        }
                    }
                }
            })
            .expect("spawn vinyl-custom-cover thread");
        Self { tx, current_gen }
    }

    pub fn enqueue(&self, job: CustomCoverJob) {
        self.current_gen.store(job.generation, Ordering::Release);
        let _ = self.tx.send(job);
    }
}
