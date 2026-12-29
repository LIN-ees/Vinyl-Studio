//! Compiles embedded multi-size `.ico` and single-source-of-truth `VS_VERSION_INFO`
//! derived from `CARGO_PKG_VERSION` via Windows SDK `rc.exe` (zero extra crates).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn parse_ver_tuple(s: &str) -> Vec<u32> {
    s.split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect()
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
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(sdk) = env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"));
    roots.push(PathBuf::from(r"C:\Program Files\Windows Kits\10\bin"));

    let mut candidates: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    if let (Some(sdk), Some(ver)) = (env::var_os("WindowsSdkDir"), env::var_os("WindowsSDKVersion")) {
        let ver_s = ver.to_string_lossy();
        let exact = PathBuf::from(sdk)
            .join("bin")
            .join(ver_s.trim_end_matches(['\\', '/']))
            .join("x64")
            .join("rc.exe");
        if exact.is_file() {
            return exact;
        }
    }
    for root in roots {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for entry in rd.flatten() {
            let dir_name = entry.file_name().to_string_lossy().into_owned();
            let ver = parse_ver_tuple(&dir_name);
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
    // Do NOT add manual double quotes around the path.
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir.join("..").join("..").join("assets").join("vinyl-studio.ico");
    compile_win_resources(
        &ico_path,
        "Vinyl Studio Desktop Widget",
        "vinyl-widget.exe",
        "vinyl-widget",
    );
}
