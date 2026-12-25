use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};

pub const MIN_LOGICAL_SIZE: u32 = 160;
pub const MAX_LOGICAL_SIZE: u32 = 520;
pub const DEFAULT_LOGICAL_SIZE: u32 = 260;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishKind {
    Classic,
    Holo,
}

impl Default for FinishKind {
    fn default() -> Self {
        Self::Holo
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeedPreset {
    Ambient,   // 6 RPM (10s/rev)
    Gentle,    // 12 RPM (5s/rev)
    Realistic, // 33 1/3 RPM (1.8s/rev)
}

impl Default for SpeedPreset {
    fn default() -> Self {
        Self::Ambient
    }
}

impl SpeedPreset {
    pub fn omega_rad_s(self) -> f32 {
        let rpm = match self {
            Self::Ambient => 6.0,
            Self::Gentle => 12.0,
            Self::Realistic => 33.333332,
        };
        (rpm * std::f32::consts::TAU) / 60.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetConfig {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub size_logical: u32,
    pub finish: FinishKind,
    pub speed_preset: SpeedPreset,
    pub always_on_top: bool,
    pub click_through_locked: bool,
    pub ignored_sources: Vec<String>,
}

impl Default for WidgetConfig {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            size_logical: DEFAULT_LOGICAL_SIZE,
            finish: FinishKind::Holo,
            speed_preset: SpeedPreset::Ambient,
            always_on_top: true,
            click_through_locked: false,
            ignored_sources: Vec::new(),
        }
    }
}

impl WidgetConfig {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("VinylStudio").join("widget.json")
    }

    pub fn load() -> Self {
        let p = Self::path();
        let Ok(raw) = std::fs::read_to_string(p) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.size_logical = cfg.size_logical.clamp(MIN_LOGICAL_SIZE, MAX_LOGICAL_SIZE);
        cfg
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, json);
        }
    }
}

#[derive(Clone, Copy)]
struct MonRect {
    work: RECT,
    primary: bool,
}

unsafe extern "system" fn enum_mon_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> windows::core::BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonRect>);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        out.push(MonRect {
            work: mi.rcWork,
            primary: (mi.dwFlags & 1) != 0,
        });
    }
    true.into()
}

fn work_areas() -> Vec<MonRect> {
    let mut list: Vec<MonRect> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_mon_cb),
            LPARAM(&mut list as *mut Vec<MonRect> as isize),
        );
    }
    list
}

/// Resolve widget top-left physical position:
/// - Keep saved `(x, y)` only if window center sits inside an active monitor work area.
/// - Otherwise dock cleanly at primary monitor bottom-right with a 32px margin.
pub fn resolve_window_pos(cfg: &WidgetConfig, phys_w: i32, phys_h: i32) -> (i32, i32) {
    let areas = work_areas();
    if let (Some(x), Some(y)) = (cfg.x, cfg.y) {
        let cx = x + phys_w / 2;
        let cy = y + phys_h / 2;
        let inside = areas.iter().any(|m| {
            cx >= m.work.left && cx <= m.work.right && cy >= m.work.top && cy <= m.work.bottom
        });
        if inside {
            return (x, y);
        }
    }
    let primary = areas
        .iter()
        .find(|m| m.primary)
        .or_else(|| areas.first())
        .map(|m| m.work)
        .unwrap_or(RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        });
    let margin = 32;
    (
        (primary.right - phys_w - margin).max(primary.left),
        (primary.bottom - phys_h - margin).max(primary.top),
    )
}
