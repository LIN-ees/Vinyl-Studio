use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

pub const MIN_LOGICAL_SIZE: u32 = 160;
pub const MAX_LOGICAL_SIZE: u32 = 520;
pub const DEFAULT_LOGICAL_SIZE: u32 = 260;

/// Scale factor applied to disc/tonearm geometry when seated on a physical plinth skin.
/// Keeps outer rim, anti-skate dial, and natural bottom-right plinth shadow cleanly inside NDC [-1, 1].
pub const PLINTH_SCENE_SCALE: f32 = 0.84;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishKind {
    Classic,
    Liquid,
    Holo,
    Pearl,
}

impl Default for FinishKind {
    fn default() -> Self {
        Self::Holo
    }
}

impl FinishKind {
    pub fn finish_id(self) -> i32 {
        match self {
            Self::Classic => 0,
            Self::Liquid => 1,
            Self::Holo => 2,
            Self::Pearl => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Liquid => "liquid",
            Self::Holo => "holo",
            Self::Pearl => "pearl",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlinthKind {
    None,
    Aluminum,
    Walnut,
    Acrylic,
    SpaceGray,
    Sleeve,
}

impl Default for PlinthKind {
    fn default() -> Self {
        Self::None
    }
}

impl PlinthKind {
    pub fn plinth_id(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Aluminum => 1,
            Self::Walnut => 2,
            Self::Acrylic => 3,
            Self::SpaceGray => 4,
            Self::Sleeve => 5,
        }
    }

    pub fn is_sleeve(self) -> bool {
        matches!(self, Self::Sleeve)
    }

    pub fn has_plinth(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn scene_scale(self) -> f32 {
        match self {
            Self::None => 1.0,
            Self::Sleeve => crate::sleeve::SLEEVE_DISC_SCALE,
            _ => PLINTH_SCENE_SCALE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleeveDirection {
    #[default]
    Auto,
    Right,
    Left,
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

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WidgetConfig {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub size_logical: u32,
    pub finish: FinishKind,
    pub plinth: PlinthKind,
    pub speed_preset: SpeedPreset,
    pub always_on_top: bool,
    pub click_through_locked: bool,
    pub adaptive_30fps: bool,
    pub show_hover_hud: bool,
    pub hud_dynamic_accent: bool,
    #[serde(default = "default_true")]
    pub auto_hide_fullscreen: bool,
    #[serde(default)]
    pub toggle_hotkey: Option<String>,
    #[serde(default)]
    pub sleeve_direction: SleeveDirection,
    #[serde(default)]
    pub fetch_hd_cover: bool,
    pub pinned_source: Option<String>,
    pub ignored_sources: Vec<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for WidgetConfig {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            size_logical: DEFAULT_LOGICAL_SIZE,
            finish: FinishKind::Holo,
            plinth: PlinthKind::None,
            speed_preset: SpeedPreset::Ambient,
            always_on_top: true,
            click_through_locked: false,
            adaptive_30fps: true,
            show_hover_hud: true,
            hud_dynamic_accent: true,
            auto_hide_fullscreen: true,
            toggle_hotkey: None,
            sleeve_direction: SleeveDirection::Auto,
            fetch_hd_cover: false,
            pinned_source: None,
            ignored_sources: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

pub fn resolve_config_path_with(
    env_override: Option<PathBuf>,
    exe_dir: Option<&Path>,
    local_appdata: Option<PathBuf>,
) -> PathBuf {
    if let Some(ov) = env_override {
        if !ov.as_os_str().is_empty() {
            return ov;
        }
    }
    if let Some(dir) = exe_dir {
        if dir.join("portable.flag").is_file() {
            return dir.join("data").join("widget.json");
        }
    }
    let base = local_appdata.unwrap_or_else(std::env::temp_dir);
    base.join("VinylStudio").join("widget.json")
}

impl WidgetConfig {
    pub fn path() -> PathBuf {
        let env_ov = std::env::var_os("VINYL_WIDGET_CONFIG").map(PathBuf::from);
        let exe_buf = std::env::current_exe().ok();
        let exe_dir = exe_buf.as_deref().and_then(|p| p.parent());
        let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        resolve_config_path_with(env_ov, exe_dir, local_app)
    }

    pub fn load_from(path: &Path) -> Self {
        for attempt in 0..3 {
            match std::fs::read_to_string(path) {
                Ok(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Self::default();
                    }
                    let mut cfg: Self = serde_json::from_str(trimmed).unwrap_or_default();
                    cfg.size_logical = cfg.size_logical.clamp(MIN_LOGICAL_SIZE, MAX_LOGICAL_SIZE);
                    return cfg;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
                Err(_) if attempt < 2 => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => return Self::default(),
            }
        }
        Self::default()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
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

    pub fn save(&self) {
        let _ = self.save_to(&Self::path());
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

/// Pure check whether a window rectangle's center sits inside any active monitor work area.
pub fn is_rect_center_in_areas(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    areas: &[(i32, i32, i32, i32)],
) -> bool {
    let cx = x + w / 2;
    let cy = y + h / 2;
    areas
        .iter()
        .any(|&(l, t, r, b)| cx >= l && cx <= r && cy >= t && cy <= b)
}

/// Returns `Some((nx, ny))` docked to primary bottom-right (32px margin) if the window center
/// falls outside all active monitor work areas; returns `None` if already visible.
pub fn resolve_reclamped_pos_in_areas(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    areas: &[(i32, i32, i32, i32)],
    primary: (i32, i32, i32, i32),
) -> Option<(i32, i32)> {
    if is_rect_center_in_areas(x, y, w, h, areas) {
        return None;
    }
    let margin = 32;
    Some((
        (primary.2 - w - margin).max(primary.0),
        (primary.3 - h - margin).max(primary.1),
    ))
}

fn active_areas_tuple() -> (Vec<(i32, i32, i32, i32)>, (i32, i32, i32, i32)) {
    let areas = work_areas();
    let tuples: Vec<(i32, i32, i32, i32)> = areas
        .iter()
        .map(|m| (m.work.left, m.work.top, m.work.right, m.work.bottom))
        .collect();
    let primary = areas
        .iter()
        .find(|m| m.primary)
        .or_else(|| areas.first())
        .map(|m| (m.work.left, m.work.top, m.work.right, m.work.bottom))
        .unwrap_or((0, 0, 1920, 1080));
    (tuples, primary)
}

/// Re-clamps an existing window rectangle back onto the primary monitor if unplugged/off-screen.
pub fn reclamp_window_rect(x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32)> {
    let (tuples, primary) = active_areas_tuple();
    resolve_reclamped_pos_in_areas(x, y, w, h, &tuples, primary)
}

/// Re-clamps a `Glass Sleeve` wide window (`500×260 DIP`) based on its `220×220 DIP`
/// `sleeve_rect` rather than the full transparent HWND (eliminates the `260 DIP` right-edge wall!).
pub fn reclamp_sleeve_window_rect(
    x: i32,
    y: i32,
    phys_w: i32,
    phys_h: i32,
    flipped: bool,
) -> Option<(i32, i32)> {
    let (tuples, primary) = active_areas_tuple();
    let sl_off = crate::sleeve::sleeve_left_offset_px(phys_w, phys_h, flipped);
    let st_off = crate::sleeve::sleeve_top_offset_px(phys_h);
    let ss = ((crate::sleeve::SLEEVE_SIZE_DIP / crate::sleeve::REF_H_DIP) * (phys_h as f32)).round() as i32;
    let sx = x + sl_off;
    let sy = y + st_off;
    let (nsx, nsy) = resolve_reclamped_pos_in_areas(sx, sy, ss, ss, &tuples, primary)?;
    Some((nsx - sl_off, nsy - st_off))
}

/// Resolve widget top-left physical position:
/// - Keep saved `(x, y)` only if visual anchor center sits inside an active monitor work area.
/// - For `Glass Sleeve`, tests the `220×220 DIP` `sleeve_rect` center so right-edge setups persist cleanly.
pub fn resolve_window_pos(cfg: &WidgetConfig, phys_w: i32, phys_h: i32) -> (i32, i32) {
    let (tuples, primary) = active_areas_tuple();
    if cfg.plinth.is_sleeve() {
        let sl_off = crate::sleeve::sleeve_left_offset_px(phys_w, phys_h, false);
        let st_off = crate::sleeve::sleeve_top_offset_px(phys_h);
        let ss = ((crate::sleeve::SLEEVE_SIZE_DIP / crate::sleeve::REF_H_DIP) * (phys_h as f32)).round() as i32;
        if let (Some(x), Some(y)) = (cfg.x, cfg.y) {
            if is_rect_center_in_areas(x + sl_off, y + st_off, ss, ss, &tuples) {
                return (x, y);
            }
        }
        let margin = 32;
        let sx = (primary.2 - ss - margin).max(primary.0);
        let sy = (primary.3 - ss - margin).max(primary.1);
        return (sx - sl_off, sy - st_off);
    }
    if let (Some(x), Some(y)) = (cfg.x, cfg.y) {
        if is_rect_center_in_areas(x, y, phys_w, phys_h, &tuples) {
            return (x, y);
        }
    }
    let margin = 32;
    (
        (primary.2 - phys_w - margin).max(primary.0),
        (primary.3 - phys_h - margin).max(primary.1),
    )
}
