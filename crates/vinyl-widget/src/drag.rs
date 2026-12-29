//! Non-blocking manual Win32 window drag (avoids modal `WM_SYSCOMMAND` move loop so `Liquid` renders
//! live while being thrown across the desktop, and saves `widget.json` ONLY once after a real drag).
//! Polls absolute screen coordinates (`GetCursorPos`) to stay immune to winit client-space
//! `WM_MOUSEMOVE` deduplication, reuses winit's capture, and enforces 5-path safe release:
//! LeftUp, guarded `WM_CAPTURECHANGED`, `Focused(false)`, `Escape`, and hardware button state.

use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowRect, SetWindowPos, SM_SWAPBUTTON, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER,
};

pub struct DragEnd {
    pub was_drag: bool,
    pub final_pos: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DragPoll {
    Idle,
    Armed,
    Moved(f32, f32),
    HardwareReleased,
    EscapePressed,
}

pub struct DragState {
    press_cursor: Option<(i32, i32)>,
    win_origin: (i32, i32),
    active: bool,
    last_pos: (i32, i32),
    last_time: Instant,
    moved_pos: Option<(i32, i32)>,
    ended_by_cancel: bool,
}

impl Default for DragState {
    fn default() -> Self {
        Self {
            press_cursor: None,
            win_origin: (0, 0),
            active: false,
            last_pos: (0, 0),
            last_time: Instant::now(),
            moved_pos: None,
            ended_by_cancel: false,
        }
    }
}

impl DragState {
    pub fn is_tracking(&self) -> bool {
        self.press_cursor.is_some()
    }

    pub fn on_left_down_at(&mut self, cursor: (i32, i32), win_origin: (i32, i32), now: Instant) {
        self.press_cursor = Some(cursor);
        self.win_origin = win_origin;
        self.last_pos = cursor;
        self.last_time = now;
        self.active = false;
        self.moved_pos = None;
        self.ended_by_cancel = false;
    }

    pub fn on_left_down(&mut self, hwnd: HWND) {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
            let _ = GetWindowRect(hwnd, &mut rc);
        }
        self.on_left_down_at((pt.x, pt.y), (rc.left, rc.top), Instant::now());
    }

    /// Pure absolute-screen drag step: returns `Some(((win_x, win_y), (ax, ay)))` when moved past
    /// the 4px threshold to a new screen position, or `None` when idle / armed / unchanged.
    pub fn step_with_cursor(
        &mut self,
        cursor: (i32, i32),
        now: Instant,
    ) -> Option<((i32, i32), (f32, f32))> {
        let (sx, sy) = self.press_cursor?;
        if !self.active {
            let dx_total = (cursor.0 - sx) as f32;
            let dy_total = (cursor.1 - sy) as f32;
            if dx_total.hypot(dy_total) <= 4.0 {
                return None;
            }
            self.active = true;
        } else if cursor == self.last_pos {
            return None;
        }

        // Unclamped absolute anchor prevents cumulative drift and supports negative multi-monitor coords.
        let nx = self.win_origin.0 + (cursor.0 - sx);
        let ny = self.win_origin.1 + (cursor.1 - sy);
        self.moved_pos = Some((nx, ny));

        let dt = now.duration_since(self.last_time).as_secs_f32().clamp(0.004, 0.05);
        let vx = (cursor.0 - self.last_pos.0) as f32 / dt;
        let vy = (self.last_pos.1 - cursor.1) as f32 / dt; // Y-up for shader gravity
        self.last_pos = cursor;
        self.last_time = now;

        // Soft clamped inertial impulse proportional to drag velocity (px/s -> shader units).
        let ax = (-vx * 0.0011).clamp(-3.5, 3.5);
        let ay = (-vy * 0.0011).clamp(-3.5, 3.5);
        Some(((nx, ny), (ax, ay)))
    }

    /// Polls hardware button/Escape state and absolute cursor position to advance an active drag.
    pub fn poll_move(&mut self, hwnd: HWND) -> DragPoll {
        if self.press_cursor.is_none() {
            return DragPoll::Idle;
        }
        let primary_vk = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
            VK_RBUTTON.0 as i32
        } else {
            VK_LBUTTON.0 as i32
        };
        if (unsafe { GetAsyncKeyState(primary_vk) } as u16 & 0x8000) == 0 {
            return DragPoll::HardwareReleased;
        }
        if (unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000) != 0 {
            return DragPoll::EscapePressed;
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return DragPoll::Idle;
        }
        let was_active = self.active;
        match self.step_with_cursor((pt.x, pt.y), Instant::now()) {
            None => {
                if self.active {
                    DragPoll::Idle
                } else {
                    DragPoll::Armed
                }
            }
            Some(((nx, ny), (ax, ay))) => {
                if !was_active && unsafe { GetCapture() } != hwnd {
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                DragPoll::Moved(ax, ay)
            }
        }
    }

    /// Proportionally re-anchors an active drag when a mixed-DPI `ScaleFactorChanged` resizes
    /// the widget window beneath the cursor, preventing the vinyl from jumping away from the mouse.
    pub fn reanchor_for_resize(
        &mut self,
        old_phys: u32,
        new_phys: u32,
        cursor: (i32, i32),
    ) -> Option<(i32, i32)> {
        let (sx, sy) = self.press_cursor?;
        if old_phys == 0 || new_phys == 0 || old_phys == new_phys {
            return None;
        }
        let cur_x = self.win_origin.0 + (cursor.0 - sx);
        let cur_y = self.win_origin.1 + (cursor.1 - sy);
        let fx = ((cursor.0 - cur_x) as f32 / old_phys as f32).clamp(0.0, 1.0);
        let fy = ((cursor.1 - cur_y) as f32 / old_phys as f32).clamp(0.0, 1.0);
        let new_x = cursor.0 - (fx * new_phys as f32).round() as i32;
        let new_y = cursor.1 - (fy * new_phys as f32).round() as i32;
        self.press_cursor = Some(cursor);
        self.win_origin = (new_x, new_y);
        self.last_pos = cursor;
        if self.active {
            self.moved_pos = Some((new_x, new_y));
        }
        Some((new_x, new_y))
    }

    /// Normal LeftUp path: winit already releases capture in `WM_LBUTTONUP`, so do not double-release.
    /// Suppresses ghost click & duplicate `widget.json` save if a cancel path already ended this drag.
    pub fn on_left_up(&mut self) -> DragEnd {
        if self.ended_by_cancel {
            self.ended_by_cancel = false;
            return DragEnd { was_drag: true, final_pos: None };
        }
        self.finish_inner(None, false)
    }

    /// Safe cancel path invoked by `WM_CAPTURECHANGED`, `Focused(false)`, `Escape`, or hardware up.
    pub fn cancel(&mut self, hwnd: Option<HWND>, release_os_capture: bool) -> DragEnd {
        let end = self.finish_inner(hwnd, release_os_capture);
        if end.was_drag {
            self.ended_by_cancel = true;
        }
        end
    }

    fn finish_inner(&mut self, hwnd: Option<HWND>, release_os_capture: bool) -> DragEnd {
        let was_drag = self.active;
        let final_pos = if was_drag { self.moved_pos } else { None };
        self.press_cursor = None;
        self.active = false;
        self.moved_pos = None;
        if release_os_capture && hwnd.map(|h| unsafe { GetCapture() } == h).unwrap_or(false) {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        DragEnd { was_drag, final_pos }
    }
}
