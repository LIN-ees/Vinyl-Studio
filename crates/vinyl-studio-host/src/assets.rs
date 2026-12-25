//! Materializes embedded Studio UI assets into a content-hashed cache folder on first run.
//! Subsequent launches hit the `.ready` sentinel and perform zero asset disk writes.

use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_dist.rs"));

/// Extracts embedded Studio assets into `<base_dir>/studio-assets-<EMBEDDED_DIST_HASH>`.
/// Returns `(asset_dir, cache_hit)`.
pub fn materialize_embedded_dist(base_dir: &Path) -> std::io::Result<(PathBuf, bool)> {
    let target = base_dir.join(format!("studio-assets-{EMBEDDED_DIST_HASH}"));
    let sentinel = target.join(".ready");
    if sentinel.is_file() && target.join("index.html").is_file() {
        return Ok((target, true));
    }

    for &(rel, bytes) in EMBEDDED_DIST_FILES {
        let dest = target.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dest, bytes)?;
    }
    std::fs::write(&sentinel, EMBEDDED_DIST_HASH)?;
    Ok((target, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn embedded_dist_contains_index_and_assets() {
        assert!(!EMBEDDED_DIST_HASH.is_empty());
        assert!(EMBEDDED_DIST_FILES.iter().any(|(rel, b)| *rel == "index.html" && !b.is_empty()));
        assert!(EMBEDDED_DIST_FILES.iter().any(|(rel, b)| rel.ends_with(".js") && !b.is_empty()));
        assert!(EMBEDDED_DIST_FILES.iter().any(|(rel, b)| rel.ends_with(".css") && !b.is_empty()));
    }

    #[test]
    fn materialize_embedded_dist_extracts_and_caches() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir().join(format!("vinyl_assets_test_{nanos}"));
        let (dir1, hit1) = materialize_embedded_dist(&base).unwrap();
        assert!(!hit1);
        assert!(dir1.join("index.html").is_file());
        assert!(dir1.join(".ready").is_file());

        let (dir2, hit2) = materialize_embedded_dist(&base).unwrap();
        assert!(hit2);
        assert_eq!(dir1, dir2);
        let _ = std::fs::remove_dir_all(&base);
    }
}
