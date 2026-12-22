use std::env;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const PHYS_SIZE: i32 = 512;

#[derive(Clone, Default)]
struct AppState {
    env: Option<ICoreWebView2Environment>,
    comp_ctrl: Option<ICoreWebView2CompositionController>,
    ctrl: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    first_frame_ms: Option<f64>,
    resume_frame_ms: Option<f64>,
    resume_start: Option<Instant>,
    suspend_done: Option<bool>,
    last_fps_msg: Option<String>,
    last_hud_msg: Option<String>,
}

struct Args {
    mode: String,
    asset_dir: PathBuf,
    user_data_dir: PathBuf,
    spin60_sec: u64,
    spin30_sec: u64,
    idle_sec: u64,
    suspend_sec: u64,
}

fn parse_args() -> Args {
    let mut mode = "a1".to_string();
    let mut asset_dir = PathBuf::from(".");
    let mut user_data_dir = env::temp_dir().join(format!("wv2_bench_{}", unsafe { GetCurrentProcessId() }));
    let mut spin60_sec = 30u64;
    let mut spin30_sec = 30u64;
    let mut idle_sec = 45u64;
    let mut suspend_sec = 15u64;

    let mut it = env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mode" => mode = it.next().unwrap_or(mode),
            "--asset-dir" => asset_dir = PathBuf::from(it.next().unwrap_or_default()),
            "--user-data-dir" => user_data_dir = PathBuf::from(it.next().unwrap_or_default()),
            "--spin60" => spin60_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(spin60_sec),
            "--spin30" => spin30_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(spin30_sec),
            "--idle" => idle_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(idle_sec),
            "--suspend" => suspend_sec = it.next().and_then(|v| v.parse().ok()).unwrap_or(suspend_sec),
            _ => {}
        }
    }
    Args {
        mode,
        asset_dir,
        user_data_dir,
        spin60_sec,
        spin30_sec,
        idle_sec,
        suspend_sec,
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn emit(line: &str) {
    println!("{line}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
}

fn pump_for(dur: Duration) {
    let deadline = Instant::now() + dur;
    let mut msg = MSG::default();
    while Instant::now() < deadline {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(8));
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

fn get_display_hz() -> u32 {
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm) };
    if ok.as_bool() {
        dm.dmDisplayFrequency
    } else {
        0
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_DESTROY => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

const A1_INIT_SCRIPT: &str = r#"
(() => {
  try {
    localStorage.clear();
    localStorage.setItem('vinyl-studio:prefs:v1', JSON.stringify({
      albumId: 'arctic_glass',
      finish: 'holo_glitter',
      plinth: 'naked',
      backdrop: 'studio',
      speedPreset: 'ambient',
      volume: 0,
      crackle: 0,
      hifiBypass: true,
    }));
  } catch {}

  const css = `
    html, body, .stage, .hero-stage, .plinth {
      background: transparent !important;
      background-color: rgba(0, 0, 0, 0) !important;
      padding: 0 !important;
      margin: 0 !important;
      border: none !important;
      box-shadow: none !important;
      overflow: hidden !important;
    }
    .ambient-bg, .ambient-grain, .corner-brand, .studio-fab, .studio-drawer,
    .track-meta, .immersion-controls, .plinth-screw, .plinth-power-led, .drop-overlay {
      display: none !important;
    }
    #stage, #hero-stage {
      width: 512px !important;
      height: 512px !important;
      transform: none !important;
      display: flex !important;
      align-items: center !important;
      justify-content: center !important;
    }
    #canvas-holder, #vinyl-canvas {
      width: 512px !important;
      height: 512px !important;
      background: transparent !important;
    }
  `;
  const injectStyle = () => {
    const s = document.createElement('style');
    s.textContent = css;
    (document.head || document.documentElement).appendChild(s);
  };
  if (document.documentElement) injectStyle();
  else document.addEventListener('DOMContentLoaded', injectStyle, { once: true });

  // 60Hz pacer for high-refresh monitors (240Hz) so A1 60fps matches B 60fps fairly
  const origRaf = window.requestAnimationFrame.bind(window);
  window.__B1B_PACE60__ = true;
  window.__B1B_FRAMES__ = 0;
  window.__B1B_FIRST_SENT__ = false;
  window.__B1B_RESUME_PROBE__ = false;
  let lastRun = 0;
  let pending = [];
  let timerOn = false;

  const dispatchBatch = (ts) => {
    timerOn = false;
    lastRun = ts;
    const batch = pending;
    pending = [];
    if (batch.length > 0) {
      window.__B1B_FRAMES__ += 1;
      for (const fn of batch) {
        try { fn(ts); } catch {}
      }
      if (!window.__B1B_FIRST_SENT__) {
        window.__B1B_FIRST_SENT__ = true;
        window.chrome?.webview?.postMessage('FIRST_FRAME');
      }
      if (window.__B1B_RESUME_PROBE__) {
        window.__B1B_RESUME_PROBE__ = false;
        window.chrome?.webview?.postMessage('RESUME_FRAME');
      }
    }
  };

  window.requestAnimationFrame = (cb) => {
    if (!window.__B1B_PACE60__) {
      return origRaf((ts) => {
        window.__B1B_FRAMES__ += 1;
        cb(ts);
        if (!window.__B1B_FIRST_SENT__) {
          window.__B1B_FIRST_SENT__ = true;
          window.chrome?.webview?.postMessage('FIRST_FRAME');
        }
        if (window.__B1B_RESUME_PROBE__) {
          window.__B1B_RESUME_PROBE__ = false;
          window.chrome?.webview?.postMessage('RESUME_FRAME');
        }
      });
    }
    pending.push(cb);
    if (!timerOn) {
      timerOn = true;
      const now = performance.now();
      const wait = Math.max(0, 15.8 - (now - lastRun));
      if (wait <= 1.0) {
        origRaf(dispatchBatch);
      } else {
        setTimeout(() => origRaf(dispatchBatch), wait);
      }
    }
    return window.__B1B_FRAMES__ + pending.length;
  };

  window.__B1B_REPORT_FPS__ = (label, durSec) => {
    const fps = durSec > 0 ? (window.__B1B_FRAMES__ / durSec) : 0;
    const hud = (document.getElementById('telemetry-summary')?.textContent || '').trim();
    const bg = getComputedStyle(document.body).backgroundColor;
    window.chrome?.webview?.postMessage(`FPS:${label}:${fps.toFixed(2)}:FRAMES=${window.__B1B_FRAMES__}:HUD=${hud}:BG=${bg}`);
  };
  window.__B1B_RESET_COUNT__ = () => {
    window.__B1B_FRAMES__ = 0;
  };
})();
"#;

const A2_INIT_SCRIPT: &str = r#"
(() => {
  const reportFirst = async () => {
    const img = document.getElementById('disc');
    if (img && img.decode) {
      try { await img.decode(); } catch {}
    }
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        window.chrome?.webview?.postMessage('FIRST_FRAME');
      });
    });
  };
  if (document.readyState === 'complete') reportFirst();
  else window.addEventListener('load', reportFirst, { once: true });
})();
"#;

fn main() -> windows::core::Result<()> {
    let args = parse_args();
    let t_start = Instant::now();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }

    let hz = get_display_hz();
    let sys_dpi = unsafe { GetDpiForSystem() };
    let hinst = unsafe { GetModuleHandleW(None)? };
    let class_name = w!("VinylBench1bWv2");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            class_name,
            w!("VinylBench1bWv2"),
            WS_POPUP | WS_VISIBLE,
            40,
            40,
            PHYS_SIZE,
            PHYS_SIZE,
            None,
            None,
            Some(hinst.into()),
            None,
        )?
    };
    let win_dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = (win_dpi as f64) / 96.0;
    emit(&format!(
        "HOST_INFO mode={} pid={} tid={} dpi={} sys_dpi={} scale={:.3} display_hz={} phys_size={}x{}",
        args.mode,
        unsafe { GetCurrentProcessId() },
        unsafe { GetCurrentThreadId() },
        win_dpi,
        sys_dpi,
        scale,
        hz,
        PHYS_SIZE,
        PHYS_SIZE
    ));

    // DirectComposition setup (exact parity with Scheme B wgpu DX12 DxgiFromVisual!)
    let dcomp: IDCompositionDesktopDevice =
        unsafe { DCompositionCreateDevice2(None::<&windows::core::IUnknown>)? };
    let target = unsafe { dcomp.CreateTargetForHwnd(hwnd, true)? };
    let visual = unsafe { dcomp.CreateVisual()? };
    unsafe {
        target.SetRoot(&visual)?;
        dcomp.Commit()?;
    }

    let _ = std::fs::create_dir_all(&args.user_data_dir);
    let user_data_w = HSTRING::from(args.user_data_dir.to_string_lossy().as_ref());

    let opts = CoreWebView2EnvironmentOptions::default();
    unsafe {
        opts.set_additional_browser_arguments(
            "--autoplay-policy=no-user-gesture-required --disable-background-timer-throttling".to_string(),
        );
    }
    let opts_iface: ICoreWebView2EnvironmentOptions = opts.into();

    let state = Arc::new(Mutex::new(AppState::default()));

    // 1. Create Environment
    {
        let st = state.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |err, env| {
            if err.is_ok() {
                st.lock().unwrap().env = env;
            } else {
                emit(&format!("ERR_ENV={err:?}"));
            }
            Ok(())
        }));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                None,
                PCWSTR(user_data_w.as_ptr()),
                &opts_iface,
                &handler,
            )?;
        }
    }
    if !pump_until(Duration::from_secs(20), || state.lock().unwrap().env.is_some()) {
        emit("ERR=ENV_TIMEOUT");
        return Ok(());
    }

    // 2. Create CompositionController (true per-pixel alpha via DirectComposition)
    let env = state.lock().unwrap().env.clone().unwrap();
    let env3: ICoreWebView2Environment3 = env.cast()?;
    {
        let st = state.clone();
        let handler = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
            move |err, cc| {
                if err.is_ok() {
                    if let Some(c) = cc {
                        if let Ok(ctrl) = c.cast::<ICoreWebView2Controller>() {
                            let wv = unsafe { ctrl.CoreWebView2().ok() };
                            let mut s = st.lock().unwrap();
                            s.comp_ctrl = Some(c);
                            s.ctrl = Some(ctrl);
                            s.webview = wv;
                        }
                    }
                } else {
                    emit(&format!("ERR_COMP_CTRL={err:?}"));
                }
                Ok(())
            },
        ));
        unsafe {
            env3.CreateCoreWebView2CompositionController(hwnd, &handler)?;
        }
    }
    if !pump_until(Duration::from_secs(20), || state.lock().unwrap().webview.is_some()) {
        emit("ERR=CTRL_TIMEOUT");
        return Ok(());
    }

    let (comp_ctrl, ctrl, wv) = {
        let s = state.lock().unwrap();
        (
            s.comp_ctrl.clone().unwrap(),
            s.ctrl.clone().unwrap(),
            s.webview.clone().unwrap(),
        )
    };

    unsafe {
        comp_ctrl.SetRootVisualTarget(&visual)?;
        dcomp.Commit()?;
        ctrl.SetBounds(RECT {
            left: 0,
            top: 0,
            right: PHYS_SIZE,
            bottom: PHYS_SIZE,
        })?;
        ctrl.SetIsVisible(true)?;
        if let Ok(ctrl2) = ctrl.cast::<ICoreWebView2Controller2>() {
            ctrl2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 0,
                R: 0,
                G: 0,
                B: 0,
            })?;
        }
    }

    // 3. Map local directory via virtual hostname (NO file://!)
    let wv3: ICoreWebView2_3 = wv.cast()?;
    let asset_w = HSTRING::from(args.asset_dir.to_string_lossy().as_ref());
    unsafe {
        wv3.SetVirtualHostNameToFolderMapping(
            w!("vinyl.local"),
            PCWSTR(asset_w.as_ptr()),
            COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
        )?;
    }

    // 4. Listen for postMessage milestones (FIRST_FRAME, FPS, RESUME_FRAME)
    let mut token = 0i64;
    {
        let st = state.clone();
        let handler = WebMessageReceivedEventHandler::create(Box::new(move |_wv, ev_args| {
            if let Some(a) = ev_args {
                let mut pw = windows::core::PWSTR::null();
                if unsafe { a.TryGetWebMessageAsString(&mut pw) }.is_ok() && !pw.is_null() {
                    let msg = unsafe { pw.to_string().unwrap_or_default() };
                    let mut s = st.lock().unwrap();
                    if msg == "FIRST_FRAME" && s.first_frame_ms.is_none() {
                        let ms = t_start.elapsed().as_secs_f64() * 1000.0;
                        s.first_frame_ms = Some(ms);
                        emit(&format!("FIRST_FRAME_MS={ms:.2}"));
                    } else if msg == "RESUME_FRAME" {
                        if let Some(rs) = s.resume_start.take() {
                            let ms = rs.elapsed().as_secs_f64() * 1000.0;
                            s.resume_frame_ms = Some(ms);
                            emit(&format!("RESUME_FRAME_MS={ms:.2}"));
                        }
                    } else if msg.starts_with("FPS:") {
                        emit(&msg);
                        s.last_fps_msg = Some(msg);
                    } else if msg.starts_with("HUD:") {
                        s.last_hud_msg = Some(msg);
                    }
                }
            }
            Ok(())
        }));
        unsafe { wv.add_WebMessageReceived(&handler, &mut token)? };
    }

    // 5. Inject mode init script BEFORE navigation
    let init_src = if args.mode == "a2" {
        A2_INIT_SCRIPT
    } else {
        A1_INIT_SCRIPT
    };
    let init_w = HSTRING::from(init_src);
    unsafe {
        wv.AddScriptToExecuteOnDocumentCreated(PCWSTR(init_w.as_ptr()), None)?;
    }

    unsafe {
        wv.Navigate(w!("https://vinyl.local/index.html"))?;
    }
    if !pump_until(Duration::from_secs(20), || state.lock().unwrap().first_frame_ms.is_some()) {
        emit("WARN=FIRST_FRAME_TIMEOUT");
    }

    if args.mode == "a1" {
        emit("A1_RECORD=PRISM/holo_glitter");
        // Settle initial frame, start 6 RPM playback at paced 60fps
        pump_for(Duration::from_millis(800));
        exec_js(&wv, "document.getElementById('btn-play')?.click();");
        pump_for(Duration::from_millis(1200));

        // Stage: spin60
        exec_js(&wv, "window.__B1B_PACE60__ = true; window.__B1B_RESET_COUNT__();");
        emit("STAGE_START=spin60");
        pump_for(Duration::from_secs(args.spin60_sec));
        exec_js(&wv, &format!("window.__B1B_REPORT_FPS__('spin60', {});", args.spin60_sec));
        emit("STAGE_END=spin60");
        pump_for(Duration::from_millis(150));

        // Stage: spin30 (native balanced30 tier in Cut 1.6b)
        exec_js(&wv, "window.__B1B_PACE60__ = false; document.querySelector('#tier-group .seg-btn[data-tier=\"balanced30\"]')?.click(); window.__B1B_RESET_COUNT__();");
        pump_for(Duration::from_millis(250));
        exec_js(&wv, "window.__B1B_RESET_COUNT__();");
        emit("STAGE_START=spin30");
        pump_for(Duration::from_secs(args.spin30_sec));
        exec_js(&wv, &format!("window.__B1B_REPORT_FPS__('spin30', {});", args.spin30_sec));
        emit("STAGE_END=spin30");
        pump_for(Duration::from_millis(150));

        // Stage: idle (pause playback, wait for tonearm park + 0.02s non-liquid sleep)
        exec_js(&wv, "document.querySelector('#tier-group .seg-btn[data-tier=\"high60\"]')?.click(); window.__B1B_PACE60__ = true; document.getElementById('btn-play')?.click();");
        pump_for(Duration::from_millis(2600));
        exec_js(&wv, "window.__B1B_RESET_COUNT__();");
        emit("STAGE_START=idle");
        pump_for(Duration::from_secs(args.idle_sec));
        exec_js(&wv, &format!("window.__B1B_REPORT_FPS__('idle', {});", args.idle_sec));
        emit("STAGE_END=idle");
        pump_for(Duration::from_millis(150));

        // Stage: TrySuspend 15s + resume first frame probe
        {
            let st = state.clone();
            let handler = TrySuspendCompletedHandler::create(Box::new(move |hr, ok| {
                let b = hr.is_ok() && ok;
                st.lock().unwrap().suspend_done = Some(b);
                emit(&format!("SUSPEND_OK={b}"));
                Ok(())
            }));
            unsafe { wv3.TrySuspend(&handler)? };
        }
        pump_until(Duration::from_secs(5), || state.lock().unwrap().suspend_done.is_some());
        emit("STAGE_START=suspend");
        pump_for(Duration::from_secs(args.suspend_sec));
        emit("STAGE_END=suspend");

        state.lock().unwrap().resume_start = Some(Instant::now());
        unsafe { wv3.Resume()? };
        exec_js(&wv, "window.__B1B_RESUME_PROBE__ = true; requestAnimationFrame(() => {});");
        pump_until(Duration::from_secs(5), || state.lock().unwrap().resume_frame_ms.is_some());
    } else {
        // Mode A2: pure CSS compositor (NO JS rAF animation!)
        emit(&format!("A2_COMPOSITOR_NOTE=native_css_no_raf_display_{hz}hz"));
        pump_for(Duration::from_millis(500));
        emit("STAGE_START=spin_css");
        pump_for(Duration::from_secs(args.spin60_sec));
        emit("STAGE_END=spin_css");

        exec_js(&wv, "const d = document.getElementById('disc'); if (d) d.style.animationPlayState = 'paused';");
        pump_for(Duration::from_millis(500));
        emit("STAGE_START=idle");
        pump_for(Duration::from_secs(args.idle_sec));
        emit("STAGE_END=idle");
    }

    // Graceful teardown BEFORE host exits so Job Object does NOT mask msedgewebview2.exe residuals!
    emit(&format!("CLOSING_WV2={}", now_ms()));
    unsafe {
        let _ = ctrl.Close();
    }
    drop(wv3);
    drop(wv);
    drop(ctrl);
    drop(comp_ctrl);
    drop(env3);
    drop(env);
    {
        let mut s = state.lock().unwrap();
        s.webview = None;
        s.ctrl = None;
        s.comp_ctrl = None;
        s.env = None;
    }
    drop(visual);
    drop(target);
    drop(dcomp);
    unsafe {
        let _ = DestroyWindow(hwnd);
        CoUninitialize();
    }

    // Stay alive 6s while Python polls whether msedgewebview2.exe exits on its own within 5s
    std::thread::sleep(Duration::from_millis(6000));
    emit("TEARDOWN_WAIT_DONE");
    Ok(())
}
