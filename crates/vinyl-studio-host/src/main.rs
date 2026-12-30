#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod sync;

use std::cell::RefCell;
use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value;
use sync::{
    finish_widget_to_web, merge_sync_fields_guarded, normalize_speed, notify_widget,
    plinth_widget_to_web, read_sync_fields, widget_config_path, SyncFields, STUDIO_WND_CLASS,
    SYNC_MSG_NAME,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, GetMonitorInfoW, MonitorFromPoint, UpdateWindow, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_UNKNOWN};
use windows::Win32::System::Com::*;
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const DEFAULT_LOGICAL_W: f32 = 1120.0;
const DEFAULT_LOGICAL_H: f32 = 740.0;
const MIN_LOGICAL_W: f32 = 760.0;
const MIN_LOGICAL_H: f32 = 540.0;

static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
static SYNC_MSG_ID: OnceLock<u32> = OnceLock::new();
static CFG_PATH: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static HOST_STATE: RefCell<Option<Rc<RefCell<HostState>>>> = const { RefCell::new(None) };
}

fn with_host_state<R>(f: impl FnOnce(&Rc<RefCell<HostState>>) -> R) -> Option<R> {
    HOST_STATE.with(|slot| slot.borrow().as_ref().map(f))
}

#[derive(Default)]
struct HostState {
    env: Option<ICoreWebView2Environment>,
    ctrl: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    init_err: Option<String>,
    first_frame_sent: bool,
    hwnd: Option<HWND>,
    self_test_fired: bool,
    last_web_plinth: String,
}

fn attach_parent_console_if_cli() {
    if env::args().len() <= 1 && env::var_os("VINYL_STUDIO_LOG").is_none() {
        return;
    }
    unsafe {
        let already_redirected = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(h) if !h.is_invalid() => GetFileType(h) != FILE_TYPE_UNKNOWN,
            _ => false,
        };
        if !already_redirected && env::args().len() > 1 {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn emit(line: &str) {
    println!("{line}");
    let _ = std::io::stdout().flush();
    let log_opt = LOG_PATH.get_or_init(|| {
        env::var_os("VINYL_STUDIO_LOG")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    if let Some(ref p) = log_opt {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn show_error_box(title: &str, body: &str) {
    emit(&format!("STUDIO_ERROR title={title:?} body={body:?}"));
    if env::var_os("VINYL_STUDIO_NO_MSGBOX").is_some() {
        return;
    }
    let title_w = HSTRING::from(title);
    let body_w = HSTRING::from(body);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn sync_msg_id() -> u32 {
    *SYNC_MSG_ID.get_or_init(|| {
        let name = HSTRING::from(SYNC_MSG_NAME);
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    })
}

fn focus_existing_studio() -> bool {
    let cls = HSTRING::from(STUDIO_WND_CLASS);
    if let Ok(hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), None) } {
        if !hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return true;
        }
    }
    false
}

fn resolve_dist_dir(user_data_dir: &std::path::Path) -> std::result::Result<(PathBuf, &'static str, bool, f64), String> {
    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        if arg == "--dist-dir" {
            if let Some(p) = it.next() {
                let pb = PathBuf::from(p);
                if pb.join("index.html").is_file() {
                    return Ok((pb, "override", false, 0.0));
                }
            }
        }
    }
    if let Some(ov) = env::var_os("VINYL_STUDIO_DIST_DIR") {
        if !ov.is_empty() {
            let pb = PathBuf::from(ov);
            if pb.join("index.html").is_file() {
                return Ok((pb, "override", false, 0.0));
            }
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("studio-dist");
            if bundled.join("index.html").is_file() {
                return Ok((bundled, "sibling", false, 0.0));
            }
        }
    }
    let t0 = Instant::now();
    match assets::materialize_embedded_dist(user_data_dir) {
        Ok((dir, cache_hit)) => {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            Ok((dir, "embedded", cache_hit, ms))
        }
        Err(e) => Err(format!("Failed to materialize embedded Studio UI assets: {e}")),
    }
}

fn resolve_user_data_dir() -> PathBuf {
    if let Some(ov) = env::var_os("VINYL_STUDIO_USER_DATA") {
        if !ov.is_empty() {
            return PathBuf::from(ov);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").is_file() {
                return dir.join("data").join("StudioWebView2");
            }
        }
    }
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    base.join("VinylStudio").join("StudioWebView2")
}

fn load_embedded_icons(hinst: HINSTANCE, dpi: u32) -> (HICON, HICON) {
    unsafe {
        let sm_sz = GetSystemMetricsForDpi(SM_CXSMICON, dpi).clamp(16, 64);
        let bg_sz = GetSystemMetricsForDpi(SM_CXICON, dpi).clamp(32, 128);
        let res_id = PCWSTR(1usize as *const u16);
        let small = LoadImageW(Some(hinst), res_id, IMAGE_ICON, sm_sz, sm_sz, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        let big = LoadImageW(Some(hinst), res_id, IMAGE_ICON, bg_sz, bg_sz, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        (small, big)
    }
}

fn update_bounds(hwnd: HWND) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
        with_host_state(|st| {
            if let Some(ref ctrl) = st.borrow().ctrl {
                let _ = unsafe { ctrl.SetBounds(rc) };
            }
        });
    }
}

fn push_widget_config_to_web() {
    let Some(cfg_path) = CFG_PATH.get() else { return };
    let fields = read_sync_fields(cfg_path);
    with_host_state(|st| {
        st.borrow_mut().last_web_plinth = fields.plinth.clone();
    });
    let json = serde_json::json!({
        "type": "widget_config",
        "finish": fields.finish,
        "plinth": fields.plinth,
        "speedPreset": fields.speed_preset,
    })
    .to_string();
    let json_w = HSTRING::from(json.as_str());
    let webview = with_host_state(|st| st.borrow().webview.clone()).flatten();
    if let Some(wv) = webview {
        let _ = unsafe { wv.PostWebMessageAsJson(PCWSTR(json_w.as_ptr())) };
        emit(&format!(
            "STUDIO_SYNC_IN finish={} plinth={} speed={}",
            fields.finish, fields.plinth, fields.speed_preset
        ));
    }
}

fn release_webview_and_destroy(hwnd: HWND) {
    with_host_state(|st| {
        let (ctrl_opt, wv_opt, env_opt) = {
            let mut g = st.borrow_mut();
            (g.ctrl.take(), g.webview.take(), g.env.take())
        };
        if let Some(ctrl) = ctrl_opt {
            unsafe {
                let _ = ctrl.Close();
            }
            drop(ctrl);
        }
        drop(wv_opt);
        drop(env_opt);
    });
    emit("STUDIO_CLOSING_GRACEFUL");
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == sync_msg_id() {
        if wparam.0 != unsafe { GetCurrentProcessId() } as usize {
            push_widget_config_to_web();
        }
        return LRESULT(0);
    }
    match msg {
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
                let scale = dpi / 96.0;
                mmi.ptMinTrackSize.x = (MIN_LOGICAL_W * scale).round() as i32;
                mmi.ptMinTrackSize.y = (MIN_LOGICAL_H * scale).round() as i32;
            }
            LRESULT(0)
        }
        WM_SIZE => {
            update_bounds(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            if lparam.0 != 0 {
                let rc = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rc.left,
                        rc.top,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            update_bounds(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            release_webview_and_destroy(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn pump_until<F: Fn() -> bool>(timeout: Duration, pred: F) -> bool {
    let deadline = Instant::now() + timeout;
    let mut msg = MSG::default();
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return pred();
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    pred()
}

fn exec_js(wv: &ICoreWebView2, js: &str) {
    let script = HSTRING::from(js);
    let _ = unsafe { wv.ExecuteScript(PCWSTR(script.as_ptr()), None) };
}

fn handle_web_message(raw: &str, t_start: Instant, state: &Rc<RefCell<HostState>>) {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(kind) = val.get("type").and_then(|v| v.as_str()) else {
        return;
    };
    match kind {
        "studio_ready" => {
            let (hwnd_val, fire_self_test, wv_opt) = {
                let mut g = state.borrow_mut();
                if g.first_frame_sent {
                    return;
                }
                g.first_frame_sent = true;
                let do_test = env::var_os("VINYL_STUDIO_SELF_TEST").is_some() && !g.self_test_fired;
                if do_test {
                    g.self_test_fired = true;
                }
                (g.hwnd.map(|h| h.0 as usize).unwrap_or(0), do_test, g.webview.clone())
            };
            let ff_ms = t_start.elapsed().as_secs_f64() * 1000.0;
            let pid = unsafe { GetCurrentProcessId() };
            emit(&format!("STUDIO_READY hwnd=0x{hwnd_val:X} pid={pid} first_frame_ms={ff_ms:.2}"));
            if fire_self_test {
                if let Some(wv) = wv_opt {
                    exec_js(
                        &wv,
                        r#"setTimeout(() => {
                            document.querySelector('#finish-group .seg-btn[data-finish="pearl"]')?.click();
                            document.querySelector('#plinth-group .mat-card[data-plinth="walnut"]')?.click();
                            document.querySelector('#speed-group .speed-btn[data-preset="gentle"]')?.click();
                        }, 350);"#,
                    );
                }
            }
        }
        "sync_config" => {
            let Some(cfg_path) = CFG_PATH.get() else { return };
            let finish = val
                .get("finish")
                .and_then(|v| v.as_str())
                .map(finish_widget_to_web)
                .unwrap_or("holo_glitter")
                .to_string();
            let plinth = val
                .get("plinth")
                .and_then(|v| v.as_str())
                .map(plinth_widget_to_web)
                .unwrap_or("naked")
                .to_string();
            let speed_preset = val
                .get("speedPreset")
                .and_then(|v| v.as_str())
                .map(normalize_speed)
                .unwrap_or("ambient")
                .to_string();
            let plinth_changed = {
                let mut g = state.borrow_mut();
                let changed = plinth != g.last_web_plinth;
                g.last_web_plinth = plinth.clone();
                changed
            };
            let fields = SyncFields { finish, plinth, speed_preset };
            if let Err(e) = merge_sync_fields_guarded(cfg_path, &fields, plinth_changed) {
                emit(&format!("STUDIO_SYNC_ERR={e}"));
                return;
            }
            let notified = notify_widget(sync_msg_id());
            emit(&format!(
                "STUDIO_SYNC_OUT finish={} plinth={} speed={} notified_widget={notified}",
                fields.finish, fields.plinth, fields.speed_preset
            ));
        }
        "dom_synced" => {
            let f = val.get("finish").and_then(|v| v.as_str()).unwrap_or("");
            let p = val.get("plinth").and_then(|v| v.as_str()).unwrap_or("");
            let s = val.get("speedPreset").and_then(|v| v.as_str()).unwrap_or("");
            emit(&format!("STUDIO_DOM_SYNCED finish={f} plinth={p} speed={s}"));
        }
        _ => {}
    }
}

fn main() {
    attach_parent_console_if_cli();
    let t_start = Instant::now();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // Single-instance Mutex: if already running, bring existing window to front and exit cleanly.
    let _mutex = unsafe { CreateMutexW(None, true, w!("Local\\VinylStudioHost")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let focused = focus_existing_studio();
        emit(&format!("STUDIO_SINGLE_INSTANCE_FOCUSED={focused}"));
        unsafe { CoUninitialize() };
        return;
    }

    let cfg_path = widget_config_path();
    let _ = CFG_PATH.set(cfg_path.clone());
    let user_data_dir = resolve_user_data_dir();
    let _ = std::fs::create_dir_all(&user_data_dir);

    let (dist_dir, asset_src, cache_hit, extract_ms) = match resolve_dist_dir(&user_data_dir) {
        Ok(res) => res,
        Err(msg) => {
            show_error_box("Vinyl Studio", &msg);
            unsafe { CoUninitialize() };
            std::process::exit(1);
        }
    };
    emit(&format!(
        "STUDIO_ASSETS source={asset_src} hash={} cache_hit={cache_hit} extract_ms={extract_ms:.2} dir={}",
        assets::EMBEDDED_DIST_HASH,
        dist_dir.display()
    ));
    let _ = sync_msg_id();

    let state = Rc::new(RefCell::new(HostState::default()));
    HOST_STATE.with(|slot| *slot.borrow_mut() = Some(state.clone()));

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_w = HSTRING::from(STUDIO_WND_CLASS);
    let bg_brush = unsafe { CreateSolidBrush(COLORREF(0x0016100E)) }; // Studio Dark #0E1016
    let dpi_u = unsafe { GetDpiForSystem() }.max(96);
    let (hicon_sm, hicon_bg) = load_embedded_icons(hinst.into(), dpi_u);

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst.into(),
        hIcon: hicon_bg,
        hbrBackground: bg_brush,
        lpszClassName: PCWSTR(class_w.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let dpi = dpi_u as f32;
    let scale = dpi / 96.0;
    let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        mi.rcWork
    } else {
        RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
    };
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;
    let win_w = ((DEFAULT_LOGICAL_W * scale).round() as i32).min(work_w - 40).max(760);
    let win_h = ((DEFAULT_LOGICAL_H * scale).round() as i32).min(work_h - 40).max(540);
    let win_x = work.left + (work_w - win_w) / 2;
    let win_y = work.top + (work_h - win_h) / 2;

    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_w.as_ptr()),
            w!("Vinyl Studio — Appearance"),
            WS_OVERLAPPEDWINDOW,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            show_error_box("Vinyl Studio", &format!("Failed to create Studio window: {e}"));
            unsafe { CoUninitialize() };
            std::process::exit(1);
        }
    };
    state.borrow_mut().hwnd = Some(hwnd);

    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        if !hicon_sm.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(hicon_sm.0 as isize)));
        }
        if !hicon_bg.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(hicon_bg.0 as isize)));
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
    }

    let user_data_w = HSTRING::from(user_data_dir.to_string_lossy().as_ref());
    let opts = CoreWebView2EnvironmentOptions::default();
    let opts_iface: ICoreWebView2EnvironmentOptions = opts.into();

    // 1. Initialize WebView2 Environment
    {
        let st = state.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
            let mut g = st.borrow_mut();
            if err.is_ok() && env.is_some() {
                g.env = env;
            } else {
                g.init_err = Some(format!("Environment init failed: {err:?}"));
            }
            Ok(())
        }));
        if let Err(e) = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                None,
                PCWSTR(user_data_w.as_ptr()),
                &opts_iface,
                &handler,
            )
        } {
            show_error_box(
                "Vinyl Studio — WebView2 Runtime Missing",
                &format!(
                    "Failed to initialize Microsoft Edge WebView2 Runtime.\nPlease install WebView2 Runtime from Microsoft.\n\nDetails: {e}"
                ),
            );
            unsafe {
                let _ = DestroyWindow(hwnd);
                CoUninitialize();
            }
            std::process::exit(1);
        }
    }
    if !pump_until(Duration::from_secs(20), || {
        let g = state.borrow();
        g.env.is_some() || g.init_err.is_some()
    }) {
        show_error_box(
            "Vinyl Studio — WebView2 Timeout",
            "Timed out waiting for Microsoft Edge WebView2 Runtime initialization.",
        );
        unsafe {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
        std::process::exit(1);
    }
    if let Some(err) = state.borrow().init_err.clone() {
        show_error_box(
            "Vinyl Studio — WebView2 Error",
            &format!("Please ensure Microsoft Edge WebView2 Runtime is installed.\n\nDetails: {err}"),
        );
        unsafe {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
        std::process::exit(1);
    }

    // 2. Initialize WebView2 Controller (opaque #0E1016 desktop window)
    let env = state.borrow().env.clone().unwrap();
    {
        let st = state.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |err, ctrl| {
            let mut g = st.borrow_mut();
            if err.is_ok() {
                if let Some(c) = ctrl {
                    let wv = unsafe { c.CoreWebView2().ok() };
                    g.ctrl = Some(c);
                    g.webview = wv;
                } else {
                    g.init_err = Some("Controller was null".to_string());
                }
            } else {
                g.init_err = Some(format!("Controller init failed: {err:?}"));
            }
            Ok(())
        }));
        if let Err(e) = unsafe { env.CreateCoreWebView2Controller(hwnd, &handler) } {
            show_error_box("Vinyl Studio — WebView2 Error", &format!("CreateCoreWebView2Controller failed: {e}"));
            unsafe {
                let _ = DestroyWindow(hwnd);
                CoUninitialize();
            }
            std::process::exit(1);
        }
    }
    if !pump_until(Duration::from_secs(20), || {
        let g = state.borrow();
        g.webview.is_some() || g.init_err.is_some()
    }) {
        show_error_box("Vinyl Studio — WebView2 Timeout", "Timed out creating WebView2 controller.");
        unsafe {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
        std::process::exit(1);
    }
    if let Some(err) = state.borrow().init_err.clone() {
        show_error_box("Vinyl Studio — WebView2 Error", &err);
        unsafe {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
        std::process::exit(1);
    }

    let (ctrl, wv) = {
        let g = state.borrow();
        (g.ctrl.clone().unwrap(), g.webview.clone().unwrap())
    };
    drop(env);

    unsafe {
        if let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
            let _ = ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: 14,
                G: 16,
                B: 22,
            });
        }
        if let Ok(settings) = wv.Settings() {
            let _ = settings.SetIsStatusBarEnabled(false);
            let _ = settings.SetAreDefaultContextMenusEnabled(false);
            let _ = settings.SetAreDevToolsEnabled(true);
        }
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let _ = ctrl.SetBounds(rc);
        let _ = ctrl.SetIsVisible(true);

        if let Ok(wv3) = wv.cast::<ICoreWebView2_3>() {
            let dist_w = HSTRING::from(dist_dir.to_string_lossy().as_ref());
            let _ = wv3.SetVirtualHostNameToFolderMapping(
                w!("studio.vinyl.local"),
                PCWSTR(dist_w.as_ptr()),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
            );
        }
    }

    // 3. Inject initial widget config before Navigate for zero-flash hydration
    let init_fields = read_sync_fields(&cfg_path);
    state.borrow_mut().last_web_plinth = init_fields.plinth.clone();
    let init_json = serde_json::json!({
        "finish": init_fields.finish,
        "plinth": init_fields.plinth,
        "speedPreset": init_fields.speed_preset,
        "hosted": true,
    })
    .to_string();
    let init_js = HSTRING::from(format!("window.__VINYL_WIDGET_INIT__ = {init_json};"));
    unsafe {
        let _ = wv.AddScriptToExecuteOnDocumentCreated(PCWSTR(init_js.as_ptr()), None);
    }

    // 4. Listen for WebView2 messages (studio_ready / sync_config / dom_synced)
    let mut token = 0i64;
    {
        let st = state.clone();
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_wv, ev_args| {
            if let Some(a) = ev_args {
                let mut pw = windows::core::PWSTR::null();
                if unsafe { a.TryGetWebMessageAsString(&mut pw) }.is_ok() && !pw.is_null() {
                    let msg = unsafe { pw.to_string().unwrap_or_default() };
                    handle_web_message(&msg, t_start, &st);
                }
            }
            Ok(())
        }));
        let _ = unsafe { wv.add_WebMessageReceived(&handler, &mut token) };
    }

    // Drop local strong COM refs after navigation so WM_CLOSE releases everything cleanly.
    let _ = unsafe { wv.Navigate(w!("https://studio.vinyl.local/index.html")) };
    drop(ctrl);
    drop(wv);

    emit(&format!(
        "STUDIO_BOOT pid={} dist={} user_data={}",
        unsafe { GetCurrentProcessId() },
        dist_dir.display(),
        user_data_dir.display()
    ));

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !hicon_sm.is_invalid() {
            let _ = DestroyIcon(hicon_sm);
        }
        if !hicon_bg.is_invalid() {
            let _ = DestroyIcon(hicon_bg);
        }
        CoUninitialize();
    }
    emit("STUDIO_EXIT_CLEAN");
}
