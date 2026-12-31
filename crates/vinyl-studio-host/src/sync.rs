//! Schema-free 3-key JSON sync using `serde_json::Value` so widget-owned and future unknown keys
//! are never stripped, with PID-isolated atomic writes and Defender-safe retry loops.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

pub const WIDGET_WND_TITLE: &str = "VinylStudioWidgetWnd";
pub const STUDIO_WND_CLASS: &str = "VinylStudioHostWnd";
pub const SYNC_MSG_NAME: &str = "VinylStudio_ConfigSync_v1";

/// Web-canonical representation of the 3 synced properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFields {
    pub finish: String,       // classic | liquid | holo_glitter | pearl
    pub plinth: String,       // naked | aluminum | walnut | acrylic
    pub speed_preset: String, // ambient | gentle | realistic
}

impl Default for SyncFields {
    fn default() -> Self {
        Self {
            finish: "holo_glitter".to_string(),
            plinth: "naked".to_string(),
            speed_preset: "ambient".to_string(),
        }
    }
}

pub fn finish_widget_to_web(v: &str) -> &'static str {
    match v {
        "classic" => "classic",
        "liquid" => "liquid",
        "pearl" => "pearl",
        "holo" | "holo_glitter" => "holo_glitter",
        _ => "holo_glitter",
    }
}

pub fn finish_web_to_widget(v: &str) -> &'static str {
    match v {
        "classic" => "classic",
        "liquid" => "liquid",
        "pearl" => "pearl",
        "holo_glitter" | "holo" => "holo",
        _ => "holo",
    }
}

pub fn is_web_known_plinth(v: &str) -> bool {
    matches!(v, "none" | "naked" | "aluminum" | "walnut" | "acrylic")
}

pub fn plinth_widget_to_web(v: &str) -> &'static str {
    match v {
        "aluminum" => "aluminum",
        "walnut" => "walnut",
        "acrylic" => "acrylic",
        "none" | "naked" => "naked",
        _ => "naked",
    }
}

pub fn plinth_web_to_widget(v: &str) -> &'static str {
    match v {
        "aluminum" => "aluminum",
        "walnut" => "walnut",
        "acrylic" => "acrylic",
        "naked" | "none" => "none",
        _ => "none",
    }
}

pub fn normalize_speed(v: &str) -> &'static str {
    match v {
        "gentle" => "gentle",
        "realistic" => "realistic",
        _ => "ambient",
    }
}

pub fn widget_config_path() -> PathBuf {
    if let Some(ov) = std::env::var_os("VINYL_WIDGET_CONFIG") {
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").is_file() {
                return dir.join("data").join("widget.json");
            }
        }
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("VinylStudio").join("widget.json")
}

fn read_string_with_retry(path: &Path) -> Option<String> {
    for attempt in 0..3 {
        match std::fs::read_to_string(path) {
            Ok(s) => return Some(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) if attempt < 2 => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
    None
}

/// Safely reads the 3 synced fields from `widget.json`.
/// Never panics on missing, 0-byte, corrupt, or non-object JSON.
pub fn read_sync_fields(path: &Path) -> SyncFields {
    let mut out = SyncFields::default();
    let Some(raw) = read_string_with_retry(path) else {
        return out;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return out;
    }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) else {
        return out;
    };
    if let Some(s) = map.get("finish").and_then(|v| v.as_str()) {
        out.finish = finish_widget_to_web(s).to_string();
    }
    if let Some(s) = map.get("plinth").and_then(|v| v.as_str()) {
        out.plinth = plinth_widget_to_web(s).to_string();
    }
    if let Some(s) = map.get("speed_preset").and_then(|v| v.as_str()) {
        out.speed_preset = normalize_speed(s).to_string();
    }
    out
}

/// Incrementally updates `finish`, `speed_preset`, and (unless preserving a widget-only plinth
/// such as `"space_gray"` when the user did not switch plinth in Studio) `plinth`.
pub fn merge_sync_fields_guarded(
    path: &Path,
    fields: &SyncFields,
    plinth_changed: bool,
) -> std::io::Result<()> {
    let mut map: Map<String, Value> = match read_string_with_retry(path) {
        Some(raw) => match serde_json::from_str::<Value>(raw.trim()) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        None => Map::new(),
    };

    map.insert(
        "finish".to_string(),
        Value::String(finish_web_to_widget(&fields.finish).to_string()),
    );
    let preserve_widget_only_plinth = !plinth_changed
        && map
            .get("plinth")
            .and_then(|v| v.as_str())
            .is_some_and(|existing| !is_web_known_plinth(existing));
    if !preserve_widget_only_plinth {
        map.insert(
            "plinth".to_string(),
            Value::String(plinth_web_to_widget(&fields.plinth).to_string()),
        );
    }
    map.insert(
        "speed_preset".to_string(),
        Value::String(normalize_speed(&fields.speed_preset).to_string()),
    );

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let json = serde_json::to_string_pretty(&Value::Object(map))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let pid = unsafe { GetCurrentProcessId() };
    let tmp = path.with_extension(format!("{pid}.tmp"));
    std::fs::write(&tmp, json)?;

    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..3 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// Incrementally updates ONLY `finish`, `plinth`, and `speed_preset` in `widget.json`,
/// preserving all widget-owned and future unknown keys verbatim.
#[cfg(test)]
pub fn merge_sync_fields(path: &Path, fields: &SyncFields) -> std::io::Result<()> {
    merge_sync_fields_guarded(path, fields, true)
}

/// Dynamically looks up the widget window by its unique title on every send so restart order
/// or standalone Studio launches automatically reconnect.
pub fn notify_widget(sync_msg: u32) -> bool {
    let title = HSTRING::from(WIDGET_WND_TITLE);
    let hwnd = unsafe { FindWindowW(None, PCWSTR(title.as_ptr())) };
    if let Ok(h) = hwnd {
        if !h.is_invalid() {
            let pid = unsafe { GetCurrentProcessId() };
            return unsafe { PostMessageW(Some(h), sync_msg, WPARAM(pid as usize), LPARAM(0)) }
                .is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_cfg_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("vinyl_sync_test_{tag}_{nanos}"));
        let _ = std::fs::create_dir_all(&dir);
        dir.join("widget.json")
    }

    #[test]
    fn sync_merge_preserves_widget_and_future_keys() {
        let p = temp_cfg_path("preserve");
        let seed = r#"{
  "x": 120,
  "y": 240,
  "size_logical": 280,
  "finish": "holo",
  "plinth": "none",
  "speed_preset": "ambient",
  "always_on_top": true,
  "fetch_hd_cover": true,
  "ignored_sources": ["msedge.exe"],
  "future_flag": { "nested": 42 }
}"#;
        std::fs::write(&p, seed).unwrap();

        let next = SyncFields {
            finish: "pearl".to_string(),
            plinth: "walnut".to_string(),
            speed_preset: "gentle".to_string(),
        };
        merge_sync_fields(&p, &next).unwrap();

        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed["finish"], "pearl");
        assert_eq!(parsed["plinth"], "walnut");
        assert_eq!(parsed["speed_preset"], "gentle");
        assert_eq!(parsed["x"], 120);
        assert_eq!(parsed["y"], 240);
        assert_eq!(parsed["size_logical"], 280);
        assert_eq!(parsed["always_on_top"], true);
        assert_eq!(parsed["fetch_hd_cover"], true);
        assert_eq!(parsed["ignored_sources"][0], "msedge.exe");
        assert_eq!(parsed["future_flag"]["nested"], 42);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn sync_recovers_from_empty_and_corrupt_json() {
        let p = temp_cfg_path("corrupt");
        std::fs::write(&p, "").unwrap();
        assert_eq!(read_sync_fields(&p), SyncFields::default());

        std::fs::write(&p, "{broken json").unwrap();
        assert_eq!(read_sync_fields(&p), SyncFields::default());

        let next = SyncFields {
            finish: "holo_glitter".to_string(),
            plinth: "naked".to_string(),
            speed_preset: "realistic".to_string(),
        };
        merge_sync_fields(&p, &next).unwrap();
        let read_back = read_sync_fields(&p);
        assert_eq!(read_back, next);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn sync_creates_minimal_json_when_missing() {
        let p = temp_cfg_path("missing");
        let next = SyncFields {
            finish: "liquid".to_string(),
            plinth: "acrylic".to_string(),
            speed_preset: "ambient".to_string(),
        };
        merge_sync_fields(&p, &next).unwrap();
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let obj = parsed.as_object().unwrap();
        assert_eq!(obj.len(), 3);
        assert_eq!(obj["finish"], "liquid");
        assert_eq!(obj["plinth"], "acrylic");
        assert_eq!(obj["speed_preset"], "ambient");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn sync_roundtrip_mappings_holo_and_naked() {
        assert_eq!(finish_web_to_widget("holo_glitter"), "holo");
        assert_eq!(finish_widget_to_web("holo"), "holo_glitter");
        assert_eq!(plinth_web_to_widget("naked"), "none");
        assert_eq!(plinth_widget_to_web("none"), "naked");
        assert_eq!(finish_widget_to_web("unknown"), "holo_glitter");
        assert_eq!(plinth_widget_to_web("unknown"), "naked");
        assert_eq!(normalize_speed("unknown"), "ambient");
    }

    #[test]
    fn sync_preserves_widget_only_space_gray_when_plinth_unchanged() {
        let p = temp_cfg_path("space_gray_preserve");
        let seed = r#"{ "finish": "holo", "plinth": "space_gray", "speed_preset": "ambient" }"#;
        std::fs::write(&p, seed).unwrap();

        let same_plinth = SyncFields {
            finish: "pearl".to_string(),
            plinth: "naked".to_string(), // web fallback while Studio didn't switch plinth
            speed_preset: "gentle".to_string(),
        };
        merge_sync_fields_guarded(&p, &same_plinth, false).unwrap();
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed["finish"], "pearl");
        assert_eq!(parsed["speed_preset"], "gentle");
        assert_eq!(parsed["plinth"], "space_gray");

        // Explicit plinth switch in Studio overwrites normally.
        let switched = SyncFields {
            finish: "pearl".to_string(),
            plinth: "walnut".to_string(),
            speed_preset: "gentle".to_string(),
        };
        merge_sync_fields_guarded(&p, &switched, true).unwrap();
        let parsed2: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed2["plinth"], "walnut");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn sync_preserves_widget_only_sleeve_when_plinth_unchanged() {
        let p = temp_cfg_path("sleeve_preserve");
        let seed = r#"{ "finish": "holo", "plinth": "sleeve", "speed_preset": "ambient" }"#;
        std::fs::write(&p, seed).unwrap();

        let same_plinth = SyncFields {
            finish: "classic".to_string(),
            plinth: "naked".to_string(),
            speed_preset: "ambient".to_string(),
        };
        merge_sync_fields_guarded(&p, &same_plinth, false).unwrap();
        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed["finish"], "classic");
        assert_eq!(parsed["plinth"], "sleeve");

        let switched = SyncFields {
            finish: "classic".to_string(),
            plinth: "aluminum".to_string(),
            speed_preset: "ambient".to_string(),
        };
        merge_sync_fields_guarded(&p, &switched, true).unwrap();
        let parsed2: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed2["plinth"], "aluminum");
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
