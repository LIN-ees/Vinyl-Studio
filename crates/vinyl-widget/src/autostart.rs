//! Opt-in Windows startup registration (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
//! Strictly read/toggle on user menu action — never auto-registers on launch.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE,
};

pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const VALUE_NAME: &str = "VinylStudio";

pub fn format_run_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

pub fn is_enabled_in(subkey: &str, name: &str) -> bool {
    let sub_w = HSTRING::from(subkey);
    let name_w = HSTRING::from(name);
    let mut hkey = HKEY::default();
    let open_rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            Some(0),
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if open_rc != ERROR_SUCCESS {
        return false;
    }
    let mut val_type = REG_VALUE_TYPE::default();
    let mut size: u32 = 0;
    let q_rc = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut val_type),
            None,
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    q_rc == ERROR_SUCCESS && val_type == REG_SZ && size > 0
}

pub fn set_enabled_in(subkey: &str, name: &str, exe_cmd: &str, enable: bool) -> Result<(), String> {
    let sub_w = HSTRING::from(subkey);
    let name_w = HSTRING::from(name);
    let mut hkey = HKEY::default();
    if enable {
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW failed: {}", rc.0));
        }
        let mut wide: Vec<u16> = exe_cmd.encode_utf16().collect();
        wide.push(0);
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
        };
        let set_rc = unsafe {
            RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), Some(0), REG_SZ, Some(bytes))
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if set_rc != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed: {}", set_rc.0));
        }
        Ok(())
    } else {
        let open_rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if open_rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if open_rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed: {}", open_rc.0));
        }
        let del_rc = unsafe { RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr())) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if del_rc != ERROR_SUCCESS && del_rc != ERROR_FILE_NOT_FOUND {
            return Err(format!("RegDeleteValueW failed: {}", del_rc.0));
        }
        Ok(())
    }
}

pub fn is_enabled() -> bool {
    is_enabled_in(RUN_SUBKEY, VALUE_NAME)
}

pub fn set_enabled(enable: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    set_enabled_in(RUN_SUBKEY, VALUE_NAME, &format_run_command(&exe), enable)
}

#[cfg(test)]
pub fn delete_test_subkey(subkey: &str) {
    use windows::Win32::System::Registry::RegDeleteKeyW;
    let sub_w = HSTRING::from(subkey);
    unsafe {
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()));
    }
}
