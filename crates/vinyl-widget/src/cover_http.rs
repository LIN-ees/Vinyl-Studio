//! Dynamic WinHTTP client for opt-in `v0.5.1` HD album art fetching.
//! - Loads `winhttp.dll` strictly on demand from System32 (`LOAD_LIBRARY_SEARCH_SYSTEM32`).
//! - Never `FreeLibrary`d while running; zero network DLLs loaded when `fetch_hd_cover = false`.
//! - Disables redirects (`WINHTTP_OPTION_REDIRECT_POLICY_NEVER`) and enforces HTTPS-only port `443`
//!   against `itunes.apple.com` and `*.mzstatic.com`.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

const USER_AGENT: &str = "VinylStudio/0.5.1";
const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

type HInternet = *mut c_void;
type FnOpen = unsafe extern "system" fn(*const u16, u32, *const u16, *const u16, u32) -> HInternet;
type FnClose = unsafe extern "system" fn(HInternet) -> i32;
type FnSetTimeouts = unsafe extern "system" fn(HInternet, i32, i32, i32, i32) -> i32;
type FnConnect = unsafe extern "system" fn(HInternet, *const u16, u16, u32) -> HInternet;
type FnOpenReq = unsafe extern "system" fn(
    HInternet,
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    *const *const u16,
    u32,
) -> HInternet;
type FnSetOption = unsafe extern "system" fn(HInternet, u32, *const c_void, u32) -> i32;
type FnSendReq =
    unsafe extern "system" fn(HInternet, *const u16, u32, *const c_void, u32, u32, usize) -> i32;
type FnRecvResp = unsafe extern "system" fn(HInternet, *mut c_void) -> i32;
type FnQueryHeaders =
    unsafe extern "system" fn(HInternet, u32, *const u16, *mut c_void, *mut u32, *mut u32) -> i32;
type FnQueryAvail = unsafe extern "system" fn(HInternet, *mut u32) -> i32;
type FnReadData = unsafe extern "system" fn(HInternet, *mut c_void, u32, *mut u32) -> i32;

struct WinHttpApi {
    _module: HMODULE,
    open: FnOpen,
    close: FnClose,
    set_timeouts: FnSetTimeouts,
    connect: FnConnect,
    open_request: FnOpenReq,
    set_option: FnSetOption,
    send_request: FnSendReq,
    receive_response: FnRecvResp,
    query_headers: FnQueryHeaders,
    query_data_available: FnQueryAvail,
    read_data: FnReadData,
}

unsafe impl Send for WinHttpApi {}
unsafe impl Sync for WinHttpApi {}

static WINHTTP_API: OnceLock<Option<WinHttpApi>> = OnceLock::new();

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn proc_sym<T: Copy>(h: HMODULE, name: &'static [u8]) -> Option<T> {
    let f = GetProcAddress(h, windows::core::PCSTR(name.as_ptr()))?;
    Some(std::mem::transmute_copy(&f))
}

fn load_winhttp() -> Option<&'static WinHttpApi> {
    WINHTTP_API
        .get_or_init(|| unsafe {
            let dll = wide_z("winhttp.dll");
            let h = LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            Some(WinHttpApi {
                _module: h,
                open: proc_sym(h, b"WinHttpOpen\0")?,
                close: proc_sym(h, b"WinHttpCloseHandle\0")?,
                set_timeouts: proc_sym(h, b"WinHttpSetTimeouts\0")?,
                connect: proc_sym(h, b"WinHttpConnect\0")?,
                open_request: proc_sym(h, b"WinHttpOpenRequest\0")?,
                set_option: proc_sym(h, b"WinHttpSetOption\0")?,
                send_request: proc_sym(h, b"WinHttpSendRequest\0")?,
                receive_response: proc_sym(h, b"WinHttpReceiveResponse\0")?,
                query_headers: proc_sym(h, b"WinHttpQueryHeaders\0")?,
                query_data_available: proc_sym(h, b"WinHttpQueryDataAvailable\0")?,
                read_data: proc_sym(h, b"WinHttpReadData\0")?,
            })
        })
        .as_ref()
}

struct WinHttpHandle {
    api: &'static WinHttpApi,
    raw: HInternet,
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let _ = (self.api.close)(self.raw);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchErr {
    LoadFailed,
    DisallowedUrl,
    Network,
    RateLimited(u32),
    Http(u32),
    TooLarge,
}

/// Strictly validates HTTPS-only URL on port `443` against `itunes.apple.com` and `*.mzstatic.com`.
pub fn parse_allowed_https_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    if rest.is_empty() {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.contains('@') || authority.contains('?') || authority.contains('#') {
        return None;
    }
    let host_raw = match authority.find(':') {
        Some(idx) => {
            if &authority[idx..] != ":443" {
                return None;
            }
            &authority[..idx]
        }
        None => authority,
    };
    let host = host_raw.to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return None;
    }
    let allowed = host == "itunes.apple.com"
        || (host.ends_with(".mzstatic.com") && host.len() > ".mzstatic.com".len());
    if !allowed {
        return None;
    }
    Some((host, path.to_string()))
}

pub fn https_get(url: &str, max_bytes: usize) -> Result<Vec<u8>, FetchErr> {
    let (host, path) = parse_allowed_https_url(url).ok_or(FetchErr::DisallowedUrl)?;
    let api = load_winhttp().ok_or(FetchErr::LoadFailed)?;
    let ua = wide_z(USER_AGENT);
    let session_raw = unsafe {
        let h = (api.open)(ua.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0);
        if h.is_null() {
            (api.open)(ua.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, std::ptr::null(), std::ptr::null(), 0)
        } else {
            h
        }
    };
    if session_raw.is_null() {
        return Err(FetchErr::Network);
    }
    let session = WinHttpHandle { api, raw: session_raw };
    unsafe {
        let _ = (api.set_timeouts)(session.raw, 3000, 3000, 3000, 5000);
    }
    let host_w = wide_z(&host);
    let conn_raw = unsafe { (api.connect)(session.raw, host_w.as_ptr(), 443, 0) };
    if conn_raw.is_null() {
        return Err(FetchErr::Network);
    }
    let conn = WinHttpHandle { api, raw: conn_raw };
    let verb = wide_z("GET");
    let path_w = wide_z(&path);
    let req_raw = unsafe {
        (api.open_request)(
            conn.raw,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if req_raw.is_null() {
        return Err(FetchErr::Network);
    }
    let req = WinHttpHandle { api, raw: req_raw };
    let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    unsafe {
        if (api.set_option)(
            req.raw,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        ) == 0
        {
            return Err(FetchErr::Network);
        }
        if (api.send_request)(req.raw, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0 {
            return Err(FetchErr::Network);
        }
        if (api.receive_response)(req.raw, std::ptr::null_mut()) == 0 {
            return Err(FetchErr::Network);
        }
        let mut status: u32 = 0;
        let mut status_sz = std::mem::size_of::<u32>() as u32;
        if (api.query_headers)(
            req.raw,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut status_sz,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(FetchErr::Network);
        }
        if status == 429 || status == 403 {
            return Err(FetchErr::RateLimited(status));
        }
        if status != 200 {
            return Err(FetchErr::Http(status));
        }
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if (api.query_data_available)(req.raw, &mut avail) == 0 {
                return Err(FetchErr::Network);
            }
            if avail == 0 {
                break;
            }
            if buf.len().saturating_add(avail as usize) > max_bytes {
                return Err(FetchErr::TooLarge);
            }
            let start = buf.len();
            buf.resize(start + avail as usize, 0);
            let mut read: u32 = 0;
            if (api.read_data)(req.raw, buf[start..].as_mut_ptr().cast(), avail, &mut read) == 0 {
                return Err(FetchErr::Network);
            }
            buf.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok(buf)
    }
}
