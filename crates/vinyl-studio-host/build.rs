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

use std::process::Command;

fn parse_ver_tuple(s: &str) -> Vec<u32> {
    s.split('.').filter_map(|p| p.parse::<u32>().ok()).collect()
}

fn find_rc_exe() -> PathBuf {
    if let Ok(out) = Command::new("where.exe").arg("rc.exe").output() {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                let p = PathBuf::from(first.trim());
                if p.is_file() {
                    return p;
                }
            }
        }
    }
    if let (Some(sdk), Some(ver)) = (env::var_os("WindowsSdkDir"), env::var_os("WindowsSDKVersion")) {
        let exact = PathBuf::from(sdk)
            .join("bin")
            .join(ver.to_string_lossy().trim_end_matches(['\\', '/']))
            .join("x64")
            .join("rc.exe");
        if exact.is_file() {
            return exact;
        }
    }
    let mut roots = Vec::new();
    if let Some(sdk) = env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"));
    roots.push(PathBuf::from(r"C:\Program Files\Windows Kits\10\bin"));

    let mut candidates: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for root in roots {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for entry in rd.flatten() {
            let ver = parse_ver_tuple(&entry.file_name().to_string_lossy());
            if ver.is_empty() {
                continue;
            }
            let rc = entry.path().join("x64").join("rc.exe");
            if rc.is_file() {
                candidates.push((ver, rc));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, p)| p)
        .expect("Windows SDK rc.exe not found; install Windows 10/11 SDK")
}

fn compile_win_resources(ico_path: &Path, description: &str, original_filename: &str, internal_name: &str) {
    let ver_str = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let nums = parse_ver_tuple(&ver_str);
    let major = nums.first().copied().unwrap_or(0);
    let minor = nums.get(1).copied().unwrap_or(1);
    let patch = nums.get(2).copied().unwrap_or(0);
    let full_ver = format!("{major}.{minor}.{patch}.0");
    let ico_canon = ico_path.canonicalize().expect("assets/vinyl-studio.ico missing");
    let ico_rc = ico_canon.to_string_lossy().replace("\\\\?\\", "").replace('\\', "/");

    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", ico_canon.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("app.rc");
    let res_path = out_dir.join("app.res");
    let rc_content = format!(
        r#"1 ICON "{ico_rc}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Vinyl Studio Contributors\0"
      VALUE "FileDescription", "{description}\0"
      VALUE "FileVersion", "{full_ver}\0"
      VALUE "InternalName", "{internal_name}\0"
      VALUE "LegalCopyright", "Copyright (c) Vinyl Studio Contributors\0"
      VALUE "OriginalFilename", "{original_filename}\0"
      VALUE "ProductName", "Vinyl Studio\0"
      VALUE "ProductVersion", "{full_ver}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    fs::write(&rc_path, rc_content).expect("write app.rc");

    let rc_exe = find_rc_exe();
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("spawn rc.exe");
    assert!(status.success(), "rc.exe failed with status {status}");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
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

    let ico_path = manifest_dir.join("..").join("..").join("assets").join("vinyl-studio.ico");
    compile_win_resources(
        &ico_path,
        "Vinyl Studio Appearance Studio",
        "vinyl-studio-host.exe",
        "vinyl-studio-host",
    );
}
