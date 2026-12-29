//! Pointer-input, seek-capture (`SetCapture` / `WM_CAPTURECHANGED`), and title-click focus handlers
//! split from `hud.rs` to keep every production module strictly below the 800-line ceiling.

use std::time::Instant;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::hud::HudRuntime;
use crate::hud_layout::{hit_test_hud_zone, seek_pct_from_x, HudButton, HudHitZone};
use crate::win32_shell::{CMD_NEXT, CMD_PLAY_PAUSE, CMD_PREV, WM_HUD_SEEK, WM_MENU_ACTION};

impl HudRuntime {
    pub(crate) fn on_left_down(&mut self, lparam: LPARAM) {
        if self.preview_pinned {
            return;
        }
        let sx = (lparam.0 & 0xFFFF) as i16 as f32;
        let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi.max(96) as f32 / 96.0;
        let lx = sx / scale;
        let ly = sy / scale;
        if hit_test_hud_zone(lx, ly, &self.last_data) == HudHitZone::ProgressBar {
            let pct = seek_pct_from_x(lx, self.last_data.pill_w);
            self.seek.is_seeking = true;
            self.seek.preview_pct = Some(pct);
            self.seek.last_drag_x = sx.round() as i32;
            self.seek.last_drag_paint = Some(Instant::now());
            self.seek.bar_expand = 1.0;
            self.seek.bar_expand_target = 1.0;
            self.last_data.bar_expand = 1.0;
            self.last_data.seek_preview_pct = Some(pct);
            unsafe {
                SetCapture(self.hud_hwnd);
            }
            let d = self.last_data.clone();
            self.paint_and_upload(&d);
        }
    }

    pub(crate) fn on_mouse_move(&mut self, lparam: LPARAM) {
        if !self.seek.is_seeking {
            return;
        }
        let sx = (lparam.0 & 0xFFFF) as i16;
        let now = Instant::now();
        if !self.seek.should_repaint_drag(now, sx as i32) {
            return;
        }
        let scale = self.dpi.max(96) as f32 / 96.0;
        let pct = seek_pct_from_x(sx as f32 / scale, self.last_data.pill_w);
        self.seek.preview_pct = Some(pct);
        self.last_data.seek_preview_pct = Some(pct);
        let d = self.last_data.clone();
        self.paint_and_upload(&d);
    }

    pub(crate) fn on_cancel_seek(&mut self) {
        if self.seek.is_seeking {
            self.seek.is_seeking = false;
            self.seek.preview_pct = None;
            self.last_data.seek_preview_pct = None;
            let d = self.last_data.clone();
            self.paint_and_upload(&d);
        }
    }

    pub(crate) fn on_left_up(&mut self, lparam: LPARAM) {
        let sx = (lparam.0 & 0xFFFF) as i16 as f32;
        let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let scale = self.dpi.max(96) as f32 / 96.0;
        let lx = sx / scale;
        let ly = sy / scale;

        if self.seek.is_seeking {
            let pct = seek_pct_from_x(lx, self.last_data.pill_w);
            self.seek.is_seeking = false;
            self.seek.preview_pct = None;
            unsafe {
                let _ = ReleaseCapture();
            }
            let epoch_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            self.seek.arm_lock(pct, Instant::now(), epoch_ms);
            self.last_data.seek_preview_pct = None;
            self.last_data.progress = Some(pct);
            self.last_progress_tick = Instant::now();
            let d = self.last_data.clone();
            self.paint_and_upload(&d);
            let encoded = (pct * 10_000.0).round() as usize;
            unsafe {
                let _ = PostMessageW(Some(self.owner_hwnd), WM_HUD_SEEK, WPARAM(encoded), LPARAM(0));
            }
            return;
        }

        match hit_test_hud_zone(lx, ly, &self.last_data) {
            HudHitZone::Button(btn) => {
                let cmd = match btn {
                    HudButton::Prev => CMD_PREV,
                    HudButton::PlayPause => CMD_PLAY_PAUSE,
                    HudButton::Next => CMD_NEXT,
                };
                unsafe {
                    let _ = PostMessageW(Some(self.owner_hwnd), WM_MENU_ACTION, WPARAM(cmd), LPARAM(0));
                }
            }
            HudHitZone::TitleArea if self.last_data.has_session => {
                let app_id = self.last_data.app_id.clone();
                let owner = self.owner_hwnd;
                // CRITICAL: call SetForegroundWindow BEFORE hiding HUD so user-click focus rights stay valid.
                let _ = crate::app_focus::activate_player_for_app_id(&app_id, owner);
                self.hide_now();
            }
            _ => {}
        }
    }
}
