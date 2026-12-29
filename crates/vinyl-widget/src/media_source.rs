//! Pure SMTC media-source naming, filtering, pinning, and conflict-resolution logic.

use crate::config::WidgetConfig;
use crate::win32_shell::{
    CMD_SRC_AUTO, CMD_SRC_BLOCK_BROWSERS, CMD_SRC_CLEAR_BLOCKED, CMD_SRC_IGNORE_CURRENT,
    CMD_SRC_PIN_BASE, CMD_SRC_PIN_MAX, CMD_SRC_UNBLOCK_BASE, CMD_SRC_UNBLOCK_MAX,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    pub app_id: String,
    pub friendly_name: String,
    pub is_playing: bool,
    pub title: String,
}

pub const BROWSER_PATTERNS: &[&str] = &[
    "msedge",
    "chrome",
    "firefox",
    "308046b0af4a39cb", // Standard 64-bit Firefox AUMID hash on Windows
    "brave",
    "opera",
    "vivaldi",
    "arc",
];

pub fn matches_source(app_id: &str, pattern: &str) -> bool {
    if pattern.is_empty() || app_id.is_empty() {
        return false;
    }
    app_id
        .to_ascii_lowercase()
        .contains(&pattern.to_ascii_lowercase())
}

pub fn is_ignored(app_id: &str, ignored: &[String]) -> bool {
    ignored.iter().any(|pat| matches_source(app_id, pat))
}

pub fn are_all_browsers_blocked(ignored: &[String]) -> bool {
    BROWSER_PATTERNS.iter().all(|b| {
        ignored
            .iter()
            .any(|it| it.eq_ignore_ascii_case(b))
    })
}

pub fn friendly_source_name(app_id: &str) -> String {
    let lower = app_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return "Unknown Player".to_string();
    }
    if lower.contains("cloudmusic") {
        return "NetEase Music".to_string();
    }
    if lower.contains("spotify") {
        return "Spotify".to_string();
    }
    if lower.contains("qqmusic") {
        return "QQ Music".to_string();
    }
    if lower.contains("applemusic") || lower.contains("itunes") {
        return "Apple Music".to_string();
    }
    if lower.contains("foobar2000") {
        return "foobar2000".to_string();
    }
    if lower.contains("potplayer") {
        return "PotPlayer".to_string();
    }
    if lower.contains("kugou") {
        return "KuGou Music".to_string();
    }
    if lower.contains("kwmusic") || lower.contains("kuwo") {
        return "KuWo Music".to_string();
    }
    if lower.contains("musicbee") {
        return "MusicBee".to_string();
    }
    if lower.contains("vlc") {
        return "VLC".to_string();
    }
    if lower.contains("msedge") {
        return "Edge".to_string();
    }
    if lower.contains("chrome") {
        return "Chrome".to_string();
    }
    if lower.contains("firefox") || lower.contains("308046b0af4a39cb") {
        return "Firefox".to_string();
    }
    if lower.contains("brave") {
        return "Brave".to_string();
    }
    if lower.contains("opera") {
        return "Opera".to_string();
    }
    if lower.contains("vivaldi") {
        return "Vivaldi".to_string();
    }
    if lower.contains("arc") {
        return "Arc".to_string();
    }

    // Fallback: strip UWP `!AppId`, `_publisherHash`, path prefixes, and `.exe`.
    let trimmed = app_id.trim();
    let tail = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let no_bang = tail.split('!').next().unwrap_or(tail);
    let no_pub = no_bang.split('_').next().unwrap_or(no_bang);
    let cleaned = if no_pub.to_ascii_lowercase().ends_with(".exe") {
        &no_pub[..no_pub.len() - 4]
    } else {
        no_pub
    };
    let final_str = cleaned.trim();
    if final_str.is_empty() {
        "Unknown Player".to_string()
    } else {
        final_str.to_string()
    }
}

/// Shortens verbose player labels inside compact `<= 225 DIP` pills so artist names keep breathing room.
pub fn compact_source_name(friendly: &str) -> &str {
    match friendly {
        "NetEase Music" => "NetEase",
        "QQ Music" => "QQ",
        "Apple Music" => "Apple",
        "YouTube Music" => "YT Music",
        "KuGou Music" => "KuGou",
        "KuWo Music" => "KuWo",
        other => other,
    }
}

pub fn is_browser_source(app_id: &str) -> bool {
    BROWSER_PATTERNS.iter().any(|b| matches_source(app_id, b))
}

/// Strict allowlist preventing shell/activation injection from external SMTC AUMID strings.
pub fn is_safe_uwp_aumid(app_id: &str) -> bool {
    let s = app_id.trim();
    !s.is_empty()
        && s.len() <= 256
        && s.contains('!')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'!'))
}

/// Maps an SMTC `SourceAppUserModelId` to candidate lowercase Windows `.exe` basenames.
pub fn process_names_for_app_id(app_id: &str) -> Vec<String> {
    let lower = app_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Vec::new();
    }
    let known: &[&str] = if lower.contains("cloudmusic") {
        &["cloudmusic.exe"]
    } else if lower.contains("spotify") {
        &["spotify.exe"]
    } else if lower.contains("qqmusic") {
        &["qqmusic.exe"]
    } else if lower.contains("applemusic") || lower.contains("itunes") {
        &["applemusic.exe", "itunes.exe"]
    } else if lower.contains("foobar2000") {
        &["foobar2000.exe"]
    } else if lower.contains("potplayer") {
        &["potplayermini64.exe", "potplayermini.exe", "potplayer.exe"]
    } else if lower.contains("kugou") {
        &["kugou.exe"]
    } else if lower.contains("kwmusic") || lower.contains("kuwo") {
        &["kwmusic.exe"]
    } else if lower.contains("musicbee") {
        &["musicbee.exe"]
    } else if lower.contains("vlc") {
        &["vlc.exe"]
    } else if lower.contains("msedge") {
        &["msedge.exe"]
    } else if lower.contains("chrome") {
        &["chrome.exe"]
    } else if lower.contains("firefox") || lower.contains("308046b0af4a39cb") {
        &["firefox.exe"]
    } else if lower.contains("brave") {
        &["brave.exe"]
    } else if lower.contains("opera") {
        &["opera.exe"]
    } else if lower.contains("vivaldi") {
        &["vivaldi.exe"]
    } else if lower.contains("arc") {
        &["arc.exe"]
    } else {
        &[]
    };
    if !known.is_empty() {
        return known.iter().map(|s| (*s).to_string()).collect();
    }
    let tail = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    let no_bang = tail.split('!').next().unwrap_or(tail);
    let stem = no_bang.split('_').next().unwrap_or(no_bang).trim();
    if stem.is_empty() {
        Vec::new()
    } else if stem.ends_with(".exe") {
        vec![stem.to_string()]
    } else {
        vec![format!("{stem}.exe")]
    }
}

/// Deterministic SMTC session selector:
/// - When `pinned_source` is set: ONLY matches that source (stays offline `None` if absent;
///   never hijacked by browsers).
/// - When `Auto`: keeps playing current session if allowed -> first playing allowed ->
///   current allowed -> first allowed.
pub fn pick_best_session_index(
    sessions: &[SessionSummary],
    current_idx: Option<usize>,
    pinned_source: Option<&str>,
    ignored: &[String],
) -> Option<usize> {
    if let Some(pin) = pinned_source.filter(|s| !s.trim().is_empty()) {
        if is_ignored(pin, ignored) {
            return None;
        }
        // Prefer exact case-insensitive match (playing first), then substring match (playing first).
        if let Some(i) = sessions
            .iter()
            .position(|s| s.app_id.eq_ignore_ascii_case(pin) && s.is_playing)
        {
            return Some(i);
        }
        if let Some(i) = sessions
            .iter()
            .position(|s| s.app_id.eq_ignore_ascii_case(pin))
        {
            return Some(i);
        }
        if let Some(i) = sessions
            .iter()
            .position(|s| matches_source(&s.app_id, pin) && s.is_playing)
        {
            return Some(i);
        }
        return sessions.iter().position(|s| matches_source(&s.app_id, pin));
    }

    if let Some(cur) = current_idx {
        if let Some(s) = sessions.get(cur) {
            if !is_ignored(&s.app_id, ignored) && s.is_playing {
                return Some(cur);
            }
        }
    }
    if let Some(i) = sessions
        .iter()
        .position(|s| !is_ignored(&s.app_id, ignored) && s.is_playing)
    {
        return Some(i);
    }
    if let Some(cur) = current_idx {
        if let Some(s) = sessions.get(cur) {
            if !is_ignored(&s.app_id, ignored) {
                return Some(cur);
            }
        }
    }
    sessions.iter().position(|s| !is_ignored(&s.app_id, ignored))
}

/// Batch toggle `BROWSER_PATTERNS` inside `ignored_sources` so individual browsers can be
/// unblocked afterwards. Auto-unpins `pinned` if the pinned source becomes blocked.
pub fn toggle_block_browsers(ignored: &mut Vec<String>, pinned: &mut Option<String>) -> bool {
    if are_all_browsers_blocked(ignored) {
        ignored.retain(|it| !BROWSER_PATTERNS.iter().any(|b| it.eq_ignore_ascii_case(b)));
        return false;
    }
    for &b in BROWSER_PATTERNS {
        if !ignored.iter().any(|it| it.eq_ignore_ascii_case(b)) {
            ignored.push(b.to_string());
        }
    }
    if let Some(pin) = pinned.as_deref() {
        if is_ignored(pin, ignored) {
            *pinned = None;
        }
    }
    true
}

/// Toggle a single source pattern in `ignored_sources`. Auto-unpins if blocking the pinned source.
pub fn toggle_ignore_source(
    ignored: &mut Vec<String>,
    pinned: &mut Option<String>,
    pattern: &str,
) -> bool {
    if let Some(pos) = ignored.iter().position(|it| it.eq_ignore_ascii_case(pattern)) {
        ignored.remove(pos);
        return false;
    }
    ignored.push(pattern.to_string());
    if let Some(pin) = pinned.as_deref() {
        if matches_source(pin, pattern) || matches_source(pattern, pin) {
            *pinned = None;
        }
    }
    true
}

/// Explicitly pin a source and remove any ignore pattern blocking it.
pub fn pin_source(ignored: &mut Vec<String>, pinned: &mut Option<String>, app_id: &str) {
    ignored.retain(|pat| !matches_source(app_id, pat));
    *pinned = Some(app_id.to_string());
}

/// Handles `Media Source` submenu commands cleanly outside `main.rs`.
/// Returns `true` if `cfg.pinned_source` or `cfg.ignored_sources` was updated.
pub fn handle_media_source_cmd(
    cmd: usize,
    cfg: &mut WidgetConfig,
    active_app_id: &str,
    sessions: &[SessionSummary],
) -> bool {
    match cmd {
        CMD_SRC_AUTO => {
            cfg.pinned_source = None;
            true
        }
        CMD_SRC_BLOCK_BROWSERS => {
            toggle_block_browsers(&mut cfg.ignored_sources, &mut cfg.pinned_source);
            true
        }
        CMD_SRC_IGNORE_CURRENT => {
            if active_app_id.is_empty() {
                return false;
            }
            toggle_ignore_source(&mut cfg.ignored_sources, &mut cfg.pinned_source, active_app_id);
            true
        }
        CMD_SRC_CLEAR_BLOCKED => {
            cfg.ignored_sources.clear();
            true
        }
        id if (CMD_SRC_PIN_BASE..CMD_SRC_PIN_MAX).contains(&id) => {
            if let Some(s) = sessions.get(id - CMD_SRC_PIN_BASE) {
                pin_source(&mut cfg.ignored_sources, &mut cfg.pinned_source, &s.app_id);
                return true;
            }
            false
        }
        id if (CMD_SRC_UNBLOCK_BASE..CMD_SRC_UNBLOCK_MAX).contains(&id) => {
            let idx = id - CMD_SRC_UNBLOCK_BASE;
            if idx < cfg.ignored_sources.len() {
                cfg.ignored_sources.remove(idx);
                return true;
            }
            false
        }
        _ => false,
    }
}
