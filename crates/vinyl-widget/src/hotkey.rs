//! Opt-in global hotkey parser and Win32 `RegisterHotKey` RAII wrapper.
//! - Rejects bare keys without at least one modifier (`Ctrl`/`Alt`/`Shift`/`Win`) so typing is safe.
//! - Always sets `MOD_NOREPEAT` (`0x4000`) to prevent key-repeat visibility flickering.
//! - Degrades silently (log only, zero modal popups) if unparseable or claimed by another app.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};

use crate::bench_runner::emit;

pub const HOTKEY_ID_TOGGLE: i32 = 1;
pub const MOD_ALT_U32: u32 = 0x0001;
pub const MOD_CONTROL_U32: u32 = 0x0002;
pub const MOD_SHIFT_U32: u32 = 0x0004;
pub const MOD_WIN_U32: u32 = 0x0008;
pub const MOD_NOREPEAT_U32: u32 = 0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
}

/// Parses strings such as `"Ctrl+Alt+Shift+V"`, `"Alt+F12"`, or `"Win+Shift+0"`.
/// Rejects empty strings, duplicate modifiers, multiple/unsupported keys, and bare keys.
pub fn parse_hotkey(spec: &str) -> Result<ParsedHotkey, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("Hotkey string is empty".to_string());
    }
    let mut mods: u32 = 0;
    let mut vk: Option<u32> = None;

    for raw_tok in trimmed.split('+') {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            return Err(format!("Empty token in hotkey '{spec}'"));
        }
        let upper = tok.to_ascii_uppercase();
        let mod_bit = match upper.as_str() {
            "CTRL" | "CONTROL" => Some(MOD_CONTROL_U32),
            "ALT" => Some(MOD_ALT_U32),
            "SHIFT" => Some(MOD_SHIFT_U32),
            "WIN" | "SUPER" | "META" => Some(MOD_WIN_U32),
            _ => None,
        };
        if let Some(bit) = mod_bit {
            if (mods & bit) != 0 {
                return Err(format!("Duplicate modifier '{tok}' in hotkey '{spec}'"));
            }
            mods |= bit;
            continue;
        }
        if vk.is_some() {
            return Err(format!("Multiple non-modifier keys in hotkey '{spec}'"));
        }
        let parsed_vk = parse_primary_vk(&upper)
            .ok_or_else(|| format!("Unsupported key '{tok}' in hotkey '{spec}'"))?;
        vk = Some(parsed_vk);
    }

    let Some(final_vk) = vk else {
        return Err(format!("Hotkey '{spec}' is missing a primary key (A-Z, 0-9, F1-F12)"));
    };
    if mods == 0 {
        return Err("Hotkey must include at least one modifier (Ctrl/Alt/Shift/Win)".to_string());
    }
    Ok(ParsedHotkey {
        modifiers: mods | MOD_NOREPEAT_U32,
        vk: final_vk,
    })
}

fn parse_primary_vk(upper: &str) -> Option<u32> {
    let bytes = upper.as_bytes();
    if bytes.len() == 1 {
        let b = bytes[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some(b as u32);
        }
        return None;
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(0x70 + (n - 1));
            }
        }
    }
    None
}

pub struct GlobalHotkey {
    hwnd: HWND,
    registered: bool,
}

impl GlobalHotkey {
    pub fn register(hwnd: HWND, spec: Option<&str>) -> Self {
        let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self { hwnd, registered: false };
        };
        let parsed = match parse_hotkey(raw) {
            Ok(p) => p,
            Err(err) => {
                emit(&format!("HOTKEY_PARSE_FAILED spec={raw:?} err={err:?}"));
                return Self { hwnd, registered: false };
            }
        };
        let ok = unsafe {
            RegisterHotKey(Some(hwnd), HOTKEY_ID_TOGGLE, HOT_KEY_MODIFIERS(parsed.modifiers), parsed.vk)
                .is_ok()
        };
        if ok {
            emit(&format!(
                "HOTKEY_REGISTERED spec={raw:?} mods=0x{:X} vk=0x{:X}",
                parsed.modifiers, parsed.vk
            ));
        } else {
            emit(&format!(
                "HOTKEY_REGISTER_FAILED spec={raw:?} mods=0x{:X} vk=0x{:X}",
                parsed.modifiers, parsed.vk
            ));
        }
        Self { hwnd, registered: ok }
    }

    pub fn unregister(&mut self) {
        if self.registered {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID_TOGGLE);
            }
            self.registered = false;
        }
    }
}

impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        self.unregister();
    }
}
