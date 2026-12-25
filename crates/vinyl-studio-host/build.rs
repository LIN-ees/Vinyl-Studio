//! Embeds `apps/lookdev-studio/dist` into `vinyl-studio-host.exe` at compile time
//! with a deterministic FNV-1a content fingerprint for zero-write warm cache hits.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let entries = fs::read_dir(dir).expect("read dist directory");
    for entry in entries {
        let entry = entry.expect("read dir entry");
        let p = entry.path();
        if p.is_dir() {
            collect_files(root, &p, out);
        } else if p.is_file() {
            let rel = p
                .strip_prefix(root)
                .expect("strip prefix")
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dist_dir = manifest_dir
        .join("..")
        .join("..")
        .join("apps")
        .join("lookdev-studio")
        .join("dist");
    let dist_canon = dist_dir
        .canonicalize()
        .expect("apps/lookdev-studio/dist missing — run `pnpm build` first");
    if !dist_canon.join("index.html").is_file() {
        panic!(
            "Missing index.html in {} — run `pnpm build` first",
            dist_canon.display()
        );
    }

    println!("cargo:rerun-if-changed={}", dist_canon.display());

    let mut files = Vec::new();
    collect_files(&dist_canon, &dist_canon, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut code = String::new();
    code.push_str("pub const EMBEDDED_DIST_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, full) in &files {
        println!("cargo:rerun-if-changed={}", full.display());
        let bytes = fs::read(full).expect("read dist asset");
        hash = fnv1a_update(hash, rel.as_bytes());
        hash = fnv1a_update(hash, &[0]);
        hash = fnv1a_update(hash, &bytes);
        hash = fnv1a_update(hash, &[0xFF]);
        let canon = full.canonicalize().expect("canonicalize asset");
        // Strip Windows extended-length verbatim prefix if present for clean include_bytes! literal.
        let clean = canon.to_string_lossy().replace("\\\\?\\", "");
        code.push_str(&format!("    ({rel:?}, include_bytes!(r#\"{clean}\"#)),\n"));
    }
    code.push_str("];\n");
    code.push_str(&format!(
        "pub const EMBEDDED_DIST_HASH: &str = \"{hash:016x}\";\n"
    ));

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("embedded_dist.rs"), code).expect("write embedded_dist.rs");
}
