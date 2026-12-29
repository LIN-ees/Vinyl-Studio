"""Vinyl-Studio v0.2.1 Capability-Named Live DWM & Zero-Idle-Cost Verification Harness.

Captures 6 REAL DWM desktop screenshots via `PIL.ImageGrab`:
  1. `bench/renders/v021_dwm_hud_dark.png`            (260px default naked Holo + 240 DIP dark HUD over #12141a)
  2. `bench/renders/v021_dwm_hud_light.png`           (260px Pearl+Aluminum plinth + 220 DIP flush light HUD over #efece6)
  3. `bench/renders/v021_dwm_hud_flip_clamp.png`      (160px S-size naked bottom-right -> 220 DIP flipped dark HUD)
  4. `bench/renders/v021_dwm_hud_noprogress.png`      (260px naked Holo, end_sec=0, 240 DIP dark HUD)
  5. `bench/renders/v021_dwm_hud_long_artist_220.png` (260px Pearl+Aluminum, 220 DIP, ultra-long artist + intact `· NetEase`)
  6. `bench/renders/v021_dwm_aluminum_dark_bg.png`    (260px Pearl+Aluminum over #12141a -> pixel gate: zero brown glow!)

Also verifies lazy-init idle power, `--hud-cycle-test` residual check, and live SMTC policy hot-update.
Writes `bench/cut_v021_results.json` and `bench/V021_REPORT.md`.
"""
from __future__ import annotations

import ctypes
import ctypes.wintypes as w
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import tkinter as tk
from pathlib import Path

from PIL import Image, ImageGrab

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
RENDERS_DIR = BENCH_DIR / "renders"
B1B_DIR = BENCH_DIR / "bench1b-desktop"
sys.path.insert(0, str(B1B_DIR))

import run_bench1b as b1b  # noqa: E402

EXE = Path(os.environ.get("VINYL_WIDGET_EXE", "")) if os.environ.get("VINYL_WIDGET_EXE") else (ROOT / "release" / "VinylStudio" / "vinyl-widget.exe")
if not EXE.is_file():
    EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"

u32 = ctypes.WinDLL("user32", use_last_error=True)


def get_primary_work_area() -> tuple[int, int, int, int]:
    rc = w.RECT()
    u32.SystemParametersInfoW(0x0030, 0, ctypes.byref(rc), 0)
    return (rc.left, rc.top, rc.right, rc.bottom)


def parse_hud_state(line: str) -> dict:
    out: dict = {}
    for k, v in re.findall(r"([a-z_0-9]+)=([^\s]+)", line):
        out[k] = v
    if "pill_rect" in out:
        out["pill_rect"] = [int(x) for x in out["pill_rect"].split(",")]
    if "pill_w_dip" in out:
        out["pill_w_dip"] = int(out["pill_w_dip"])
    return out


def loaded_wv2_dlls(pid: int) -> list[str]:
    ps = (
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        "if ($p) { $p.Modules | Where-Object { $_.ModuleName -match 'webview2|embeddedbrowser|msedge' } "
        "| Select-Object -ExpandProperty ModuleName }"
    )
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=15)
    return [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]


def capture_hud_case(
    name: str,
    mode: str,
    logical_size: int,
    pos: tuple[int, int],
    backdrop_hex: str,
    bg_rect: tuple[int, int, int, int],
    out_path: Path,
    finish: str | None = None,
    plinth: str | None = None,
    no_progress: bool = False,
    long_artist: bool = False,
    seek_preview: bool = False,
    accent_demo: bool = False,
) -> dict:
    fin = finish or ("holo" if mode == "dark" else "pearl")
    pln = plinth or ("none" if mode == "dark" else "aluminum")
    print(f"\n[hud_dwm] === {name} (mode={mode} {logical_size}px {fin}/{pln} pos={pos}) ===", flush=True)
    bx, by, bw, bh = bg_rect
    root = tk.Tk()
    root.overrideredirect(True)
    root.geometry(f"{bw}x{bh}+{bx}+{by}")
    root.configure(bg=backdrop_hex)
    root.attributes("-topmost", True)
    canvas = tk.Canvas(root, width=bw, height=bh, bg=backdrop_hex, highlightthickness=0, bd=0)
    canvas.pack()
    root.lift()
    root.update()
    time.sleep(0.25)
    root.update()

    cmd = [
        str(EXE),
        "--hud-preview", mode,
        "--logical-size", str(logical_size),
        "--pos", str(pos[0]), str(pos[1]),
        "--preview-sec", "4",
        "--finish", fin,
        "--plinth", pln,
    ]
    if no_progress:
        cmd.append("--no-progress")
    if long_artist:
        cmd.append("--long-artist")
    if seek_preview:
        cmd.append("--seek-preview")
    if accent_demo:
        cmd.append("--accent-demo")

    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1)
    hud_state: dict = {}
    ready = threading.Event()

    def reader() -> None:
        nonlocal hud_state
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [{name}] {ln}", flush=True)
            if ln.startswith("HUD_STATE "):
                hud_state = parse_hud_state(ln)
                ready.set()

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    try:
        if not ready.wait(timeout=15):
            raise RuntimeError(f"{name}: HUD_STATE not received")
        time.sleep(0.45)
        root.update()
        img = ImageGrab.grab(bbox=(bx, by, bx + bw, by + bh), all_screens=True)
        RENDERS_DIR.mkdir(parents=True, exist_ok=True)
        img.save(out_path)
        print(f"  [{name}] Saved {out_path} size={img.size} hud_state={hud_state}", flush=True)
        proc.wait(timeout=12)
        t.join(timeout=2)
    finally:
        if proc.poll() is None:
            proc.terminate()
        root.destroy()
    return hud_state


def check_aluminum_dark_shadow_no_glow(img_path: Path, bg_rect: tuple[int, int, int, int], widget_pos: tuple[int, int], phys_size: int) -> dict:
    """Verify shadow pixels outside the Aluminum plinth on #12141A never brighten above backdrop."""
    img = Image.open(img_path).convert("RGB")
    bx, by = bg_rect[0], bg_rect[1]
    wx, wy = widget_pos[0] - bx, widget_pos[1] - by
    inset = round(phys_size * (1.0 - 0.845) * 0.5)
    pl_r = wx + phys_size - inset
    pl_b = wy + phys_size - inset
    # Sample shadow strip 2..10px below center of plinth bottom edge and 2..10px right of center.
    max_r = max_g = max_b = 0
    samples = 0
    cx = wx + phys_size // 2
    cy = wy + phys_size // 2
    for dy in range(3, 12):
        for dx in range(-20, 21):
            r, g, b = img.getpixel((cx + dx, pl_b + dy))
            max_r, max_g, max_b = max(max_r, r), max(max_g, g), max(max_b, b)
            samples += 1
    for dx in range(3, 12):
        for dy in range(-20, 21):
            r, g, b = img.getpixel((pl_r + dx, cy + dy))
            max_r, max_g, max_b = max(max_r, r), max(max_g, g), max(max_b, b)
            samples += 1
    # #12141A = (18, 20, 26). Allow +1 for DWM rounding, strictly disallow brown glow (> 19,21,27).
    ok = max_r <= 19 and max_g <= 21 and max_b <= 27
    return {"max_rgb": [max_r, max_g, max_b], "samples": samples, "ok": ok}


def run_idle_bench() -> dict:
    print("\n[hud_dwm] === Lazy-init & Idle Power Check (325^2 Holo) ===", flush=True)
    cmd = [
        str(EXE), "--bench-mode", "--phys-size", "325",
        "--finish", "holo", "--plinth", "none", "--spin60", "4", "--idle", "10",
    ]
    job = b1b.JobHandle()
    pdh_sampler = b1b.GpuPdhSampler()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1)
    job.assign(proc.pid)

    lazy_init_str = "unknown"
    stage_samples: dict[str, list[dict]] = {}
    current_stage: str | None = None
    wv2_dlls: list[str] = []
    lock = threading.Lock()
    rebind = threading.Event()

    def reader() -> None:
        nonlocal current_stage, lazy_init_str
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [bench] {ln}", flush=True)
            with lock:
                if ln.startswith("STAGE_START="):
                    current_stage = ln.split("=", 1)[1]
                    stage_samples.setdefault(current_stage, [])
                    rebind.set()
                elif ln.startswith("STAGE_END="):
                    current_stage = None
                elif ln.startswith("HUD_LAZY_INIT="):
                    lazy_init_str = ln.split("=", 1)[1]

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    last_cpu: dict[int, int] = {}
    last_ts = time.monotonic()
    try:
        checked_dlls = False
        while proc.poll() is None:
            now = time.monotonic()
            dt = max(0.05, now - last_ts)
            last_ts = now
            with lock:
                stg = current_stage
            if stg == "idle" and not checked_dlls:
                wv2_dlls = loaded_wv2_dlls(proc.pid)
                checked_dlls = True
            pids = job.pids() | b1b.snapshot_process_tree(proc.pid)
            if rebind.is_set():
                rebind.clear()
                pdh_sampler.rebind()
            tot_pws = tot_pcm = tot_ws = alive = delta_cpu = 0
            for pid in pids:
                info = b1b.read_pid_mem_cpu(pid)
                if info is None:
                    continue
                pws, pcm, ws, cpu = info
                tot_pws += pws; tot_pcm += pcm; tot_ws += ws; alive += 1
                prev = last_cpu.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += cpu - prev
                last_cpu[pid] = cpu
            gpu = pdh_sampler.sample(pids)
            cpu_core = (delta_cpu / (dt * 1e7)) * 100.0
            if stg is not None:
                with lock:
                    stage_samples.setdefault(stg, []).append({
                        "proc_count": alive,
                        "priv_ws_mb": tot_pws / 1_048_576.0,
                        "priv_commit_mb": tot_pcm / 1_048_576.0,
                        "total_ws_mb": tot_ws / 1_048_576.0,
                        "ded_mb": gpu["ded_mb"],
                        "shr_mb": gpu["shr_mb"],
                        "cpu_core_pct": cpu_core,
                        "cpu_sys_pct": cpu_core / b1b.LOGICAL_CPUS,
                        "gpu_3d_pct": gpu["gpu_3d_pct"],
                        "gpu_all_pct": gpu["gpu_all_pct"],
                    })
            time.sleep(0.5)
    finally:
        proc.wait(timeout=15)
        t.join(timeout=2)
        pdh_sampler.close()
        job.close()

    return {"hud_lazy_init": lazy_init_str, "wv2_dlls": wv2_dlls, "idle": b1b.summarize_samples(stage_samples.get("idle", []))}


def run_hud_cycle_bench() -> dict:
    print("\n[hud_dwm] === HUD Show -> Hide Cycle Residual Check ===", flush=True)
    cmd = [str(EXE), "--hud-cycle-test", "--finish", "holo", "--plinth", "none"]
    job = b1b.JobHandle()
    pdh_sampler = b1b.GpuPdhSampler()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1)
    job.assign(proc.pid)

    stage_samples: dict[str, list[dict]] = {}
    current_stage: str | None = None
    wv2_dlls: list[str] = []
    d3d11_loaded = False
    lock = threading.Lock()
    rebind = threading.Event()

    def reader() -> None:
        nonlocal current_stage
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [cycle] {ln}", flush=True)
            with lock:
                if ln.startswith("CYCLE_STAGE="):
                    stg = ln.split("=", 1)[1].split(" ", 1)[0]
                    current_stage = None if stg == "done" else stg
                    if current_stage:
                        stage_samples.setdefault(current_stage, [])
                        rebind.set()

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    last_cpu: dict[int, int] = {}
    last_ts = time.monotonic()
    checked_dlls = False
    try:
        while proc.poll() is None:
            now = time.monotonic()
            dt = max(0.05, now - last_ts)
            last_ts = now
            with lock:
                stg = current_stage
            if stg == "post_hide" and not checked_dlls:
                wv2_dlls = loaded_wv2_dlls(proc.pid)
                ps = f"$p = Get-Process -Id {proc.pid} -ErrorAction SilentlyContinue; if ($p) {{ ($p.Modules | Where-Object {{ $_.ModuleName -ieq 'd3d11.dll' }}).Count }}"
                r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=10)
                d3d11_loaded = r.stdout.strip() not in ("", "0")
                checked_dlls = True
            pids = job.pids() | b1b.snapshot_process_tree(proc.pid)
            if rebind.is_set():
                rebind.clear()
                pdh_sampler.rebind()
            tot_pws = tot_pcm = tot_ws = alive = delta_cpu = 0
            for pid in pids:
                info = b1b.read_pid_mem_cpu(pid)
                if info is None:
                    continue
                pws, pcm, ws, cpu = info
                tot_pws += pws; tot_pcm += pcm; tot_ws += ws; alive += 1
                prev = last_cpu.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += cpu - prev
                last_cpu[pid] = cpu
            gpu = pdh_sampler.sample(pids)
            cpu_core = (delta_cpu / (dt * 1e7)) * 100.0
            if stg is not None:
                with lock:
                    stage_samples.setdefault(stg, []).append({
                        "proc_count": alive,
                        "priv_ws_mb": tot_pws / 1_048_576.0,
                        "priv_commit_mb": tot_pcm / 1_048_576.0,
                        "total_ws_mb": tot_ws / 1_048_576.0,
                        "ded_mb": gpu["ded_mb"],
                        "shr_mb": gpu["shr_mb"],
                        "cpu_core_pct": cpu_core,
                        "cpu_sys_pct": cpu_core / b1b.LOGICAL_CPUS,
                        "gpu_3d_pct": gpu["gpu_3d_pct"],
                        "gpu_all_pct": gpu["gpu_all_pct"],
                    })
            time.sleep(0.5)
    finally:
        proc.wait(timeout=15)
        t.join(timeout=2)
        pdh_sampler.close()
        job.close()

    return {
        "pre_hover": b1b.summarize_samples(stage_samples.get("pre_hover", [])),
        "shown": b1b.summarize_samples(stage_samples.get("shown", [])),
        "post_hide": b1b.summarize_samples(stage_samples.get("post_hide", [])),
        "wv2_dlls": wv2_dlls,
        "d3d11_loaded": d3d11_loaded,
    }


def run_smtc_policy_live_check() -> dict:
    print("\n[hud_dwm] === Live SMTC Policy Hot-Update Check ===", flush=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="vinyl_v021_policy_"))
    cfg_path = tmp_dir / "widget.json"
    env = os.environ.copy()
    env["VINYL_WIDGET_CONFIG"] = str(cfg_path)
    WM_MENU_ACTION, WM_CLOSE = 0x8002, 0x0010
    CMD_SRC_AUTO, CMD_SRC_BLOCK_BROWSERS, CMD_SRC_CLEAR_BLOCKED = 600, 601, 603

    proc = subprocess.Popen([str(EXE), "--policy-test"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1, env=env)
    lines: list[str] = []
    ready = threading.Event()
    hwnd_box = [0]

    def reader() -> None:
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [policy] {ln}", flush=True)
            lines.append(ln)
            if ln.startswith("WIDGET_READY "):
                m = re.search(r"hwnd=0x([0-9A-Fa-f]+)", ln)
                if m:
                    hwnd_box[0] = int(m.group(1), 16)
                    ready.set()

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    block_ok = clear_ok = False
    try:
        if not ready.wait(timeout=15):
            raise RuntimeError("policy check: WIDGET_READY timeout")
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline and not any(ln.startswith("STARTUP_TIMING ") for ln in lines):
            time.sleep(0.05)
        u32.PostMessageW(hwnd_box[0], WM_MENU_ACTION, CMD_SRC_BLOCK_BROWSERS, 0)
        deadline = time.monotonic() + 4.0
        while time.monotonic() < deadline:
            if cfg_path.is_file():
                data = json.loads(cfg_path.read_text(encoding="utf-8"))
                ign = [x.lower() for x in data.get("ignored_sources", [])]
                if all(b in ign for b in ("msedge", "chrome", "firefox", "308046b0af4a39cb")):
                    block_ok = True
                    break
            time.sleep(0.1)
        u32.PostMessageW(hwnd_box[0], WM_MENU_ACTION, CMD_SRC_CLEAR_BLOCKED, 0)
        u32.PostMessageW(hwnd_box[0], WM_MENU_ACTION, CMD_SRC_AUTO, 0)
        deadline = time.monotonic() + 4.0
        while time.monotonic() < deadline:
            if cfg_path.is_file():
                data = json.loads(cfg_path.read_text(encoding="utf-8"))
                if data.get("ignored_sources") == [] and data.get("pinned_source") is None:
                    clear_ok = True
                    break
            time.sleep(0.1)
    finally:
        if hwnd_box[0]:
            u32.PostMessageW(hwnd_box[0], WM_CLOSE, 0, 0)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.terminate()
        t.join(timeout=2)
        shutil.rmtree(tmp_dir, ignore_errors=True)
    return {"block_browsers_ok": block_ok, "clear_and_auto_ok": clear_ok}


def main() -> None:
    wl, wt, wr, wb = get_primary_work_area()
    sys_dpi = u32.GetDpiForSystem() or 96
    scale = sys_dpi / 96.0
    print(f"[hud_dwm] EXE={EXE} ({EXE.stat().st_size:,} B) | dpi={sys_dpi} | work_area=({wl},{wt},{wr},{wb})", flush=True)

    dark_st = capture_hud_case("hud_dark", "dark", 260, (237, 170), "#12141a", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_dark.png")
    light_st = capture_hud_case("hud_light", "light", 260, (237, 170), "#efece6", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_light.png")

    s_phys = round(160 * scale)
    wx, wy = wr - s_phys - 32, wb - s_phys - 32
    flip_w, flip_h = 460, 420
    flip_st = capture_hud_case("hud_flip_clamp", "dark", 160, (wx, wy), "#12141a", (wr - flip_w, wb - flip_h, flip_w, flip_h), RENDERS_DIR / "v030_dwm_hud_flip_clamp.png")

    noprog_st = capture_hud_case("hud_noprogress", "dark", 260, (237, 170), "#12141a", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_noprogress.png", no_progress=True)
    long220_st = capture_hud_case("hud_long_artist_220", "light", 260, (237, 170), "#efece6", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_long_artist_220.png", long_artist=True)
    alum_dark_st = capture_hud_case("aluminum_dark_bg", "dark", 260, (237, 170), "#12141a", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_aluminum_dark_bg.png", finish="pearl", plinth="aluminum")
    seek_st = capture_hud_case("hud_seek_timecode", "dark", 260, (237, 170), "#12141a", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_seek_timecode.png", seek_preview=True)
    dyn_light_st = capture_hud_case("hud_dynamic_accent_light", "light", 260, (237, 170), "#efece6", (120, 120, 560, 540), RENDERS_DIR / "v030_dwm_hud_dynamic_accent_light.png", long_artist=True, accent_demo=True)

    m_phys = round(260 * scale)
    glow_check = check_aluminum_dark_shadow_no_glow(RENDERS_DIR / "v030_dwm_aluminum_dark_bg.png", (120, 120, 560, 540), (237, 170), m_phys)
    print(f"[hud_dwm] aluminum_dark_shadow_check={glow_check}", flush=True)

    bench = run_idle_bench()
    cycle = run_hud_cycle_bench()
    policy = run_smtc_policy_live_check()
    idle = bench["idle"]
    c_pre, c_post = cycle["pre_hover"], cycle["post_hide"]
    c_vram_delta = round(c_post.get("shr_vram_med_mb", 0.0) - c_pre.get("shr_vram_med_mb", 0.0), 2)
    c_ws_delta = round(c_post.get("priv_ws_med_mb", 0.0) - c_pre.get("priv_ws_med_mb", 0.0), 2)
    flip_rect = flip_st.get("pill_rect", [0, 0, 99999, 99999])

    gates = {
        "hud_dark_240dip_below": dark_st.get("visible") == "true" and dark_st.get("flipped_above") == "false" and dark_st.get("pill_w_dip") == 240,
        "hud_light_220dip_flush_below": light_st.get("visible") == "true" and light_st.get("flipped_above") == "false" and light_st.get("pill_w_dip") == 220,
        "hud_noprogress_visible_below": noprog_st.get("visible") == "true" and noprog_st.get("flipped_above") == "false",
        "hud_long_artist_220dip": long220_st.get("visible") == "true" and long220_st.get("pill_w_dip") == 220,
        "hud_seek_timecode_visible": seek_st.get("visible") == "true" and seek_st.get("pill_w_dip") == 240,
        "hud_dynamic_accent_light_visible": dyn_light_st.get("visible") == "true" and dyn_light_st.get("pill_w_dip") == 220,
        "aluminum_dark_bg_no_brown_glow": glow_check["ok"],
        "hud_160_220dip_flipped_above": flip_st.get("flipped_above") == "true" and flip_st.get("pill_w_dip") == 220,
        "hud_160_clamped_inside_work_right": flip_rect[2] <= wr,
        "hud_lazy_init_false_when_unhovered": bench["hud_lazy_init"] == "false",
        "idle_cpu_zero": idle.get("cpu_core_avg_pct", 99.0) <= 0.1,
        "idle_gpu_zero": idle.get("gpu_3d_avg_pct", 99.0) == 0.0,
        "cycle_post_hide_cpu_zero": c_post.get("cpu_core_avg_pct", 99.0) <= 0.1,
        "cycle_post_hide_gpu_zero": c_post.get("gpu_3d_avg_pct", 99.0) == 0.0,
        "cycle_post_hide_vram_delta_le_1mb": c_vram_delta <= 1.0,
        "smtc_policy_live_hot_update": policy["block_browsers_ok"] and policy["clear_and_auto_ok"],
        "zero_wv2_dlls": len(bench["wv2_dlls"]) == 0 and len(cycle["wv2_dlls"]) == 0,
    }

    exe_b = EXE.stat().st_size
    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "exe_path": str(EXE),
        "exe_bytes": exe_b,
        "work_area": [wl, wt, wr, wb],
        "dark": dark_st, "light": light_st, "flip_clamp": flip_st,
        "noprogress": noprog_st, "long_artist_220": long220_st, "aluminum_dark_bg": alum_dark_st,
        "seek_timecode": seek_st, "dynamic_accent_light": dyn_light_st,
        "aluminum_dark_shadow_check": glow_check,
        "bench": bench,
        "cycle": {**cycle, "vram_delta_mb": c_vram_delta, "ws_delta_mb": c_ws_delta},
        "policy": policy,
        "gates": gates,
    }
    (BENCH_DIR / "cut_v030_results.json").write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    md = [
        "# Vinyl Studio — v0.3.0 微交互、Seek 时间码与 OKLab 动态强调色实证报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · EXE = **`{EXE.name}` `{exe_b:,} B` ({exe_b / 1_048_576:.2f} MiB)** · 工作区：`({wl},{wt},{wr},{wb})`",
        "",
        "## 1. 懒加载与闲时零功耗核查（`325² Holo`，未悬停）",
        "",
        "| 指标 | v0.2.1 基线 | v0.3.0 实测 |",
        "| :--- | :---: | :---: |",
        f"| `HUD_LAZY_INIT` | `false` | **`{bench['hud_lazy_init']}`** |",
        f"| `idle` Private WS (MB) | `96.89` | **`{idle.get('priv_ws_med_mb', 0)}`** |",
        f"| `idle` Shared VRAM (MB) | `82.22` | **`{idle.get('shr_vram_med_mb', 0)}`** |",
        f"| `idle` CPU 单核 % | `0.0%` | **`{idle.get('cpu_core_avg_pct', 0)}%`** |",
        f"| `idle` GPU 3D % | `0.0%` | **`{idle.get('gpu_3d_avg_pct', 0)}%`** |",
        f"| WebView2 DLLs | `0` | **`{len(bench['wv2_dlls'])}`** |",
        "",
        "## 2. 真实「显示 → 隐藏 `KillTimer`」闭环复测",
        "",
        "| 阶段 | Private WS (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % |",
        "| :--- | :---: | :---: | :---: | :---: |",
        f"| `pre_hover` | `{c_pre.get('priv_ws_med_mb', 0)}` | `{c_pre.get('shr_vram_med_mb', 0)}` | `{c_pre.get('cpu_core_avg_pct', 0)}%` | `{c_pre.get('gpu_3d_avg_pct', 0)}%` |",
        f"| `shown` | `{cycle['shown'].get('priv_ws_med_mb', 0)}` | `{cycle['shown'].get('shr_vram_med_mb', 0)}` | `{cycle['shown'].get('cpu_core_avg_pct', 0)}%` | `{cycle['shown'].get('gpu_3d_avg_pct', 0)}%` |",
        f"| `post_hide`（隐藏 8s） | **`{c_post.get('priv_ws_med_mb', 0)}`** (`Δ {c_ws_delta:+.2f}`) | **`{c_post.get('shr_vram_med_mb', 0)}`** (`Δ {c_vram_delta:+.2f}`) | **`{c_post.get('cpu_core_avg_pct', 0)}%`** | **`{c_post.get('gpu_3d_avg_pct', 0)}%`** |",
        "",
        f"- 铝底座深色壁纸阴影核查（`#12141A` = `[18,20,26]`）：`max_rgb={glow_check['max_rgb']}` (`samples={glow_check['samples']}`, `ok={glow_check['ok']}`)",
        f"- 实机 SMTC 热策略校验：`block_browsers_ok={policy['block_browsers_ok']}` · `clear_and_auto_ok={policy['clear_and_auto_ok']}`",
        "",
        "## 3. 真机 DWM 与闭环验收门禁",
        "",
        "| 校验项 | 实测结果 |",
        "| :--- | :---: |",
    ]
    for k, v in gates.items():
        md.append(f"| `{k}` | **`{'PASS' if v else 'FAIL'}`** |")
    md.extend([
        "",
        "## 4. 截图坐标明细",
        "",
        f"- Dark (`260px` naked, `240 DIP`): `{dark_st}`",
        f"- Light (`260px` aluminum, `220 DIP`): `{light_st}`",
        f"- Flip+Clamp (`160px` bottom-right, `220 DIP`): `{flip_st}`",
        f"- No-Progress (`260px` naked, `end_sec=0`): `{noprog_st}`",
        f"- Long Artist (`260px` aluminum, `220 DIP`): `{long220_st}`",
        f"- Aluminum on `#12141A`: `{alum_dark_st}`",
        f"- Seek Timecode (`260px` naked, `4.5px` + `01:35 / 03:46` + dynamic accent): `{seek_st}`",
        f"- Dynamic Accent Light (`260px` aluminum, `220 DIP`): `{dyn_light_st}`",
        "",
    ])
    out_md = BENCH_DIR / "V030_REPORT.md"
    out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\n[hud_dwm] DONE -> {out_md} | all_pass={all(gates.values())} | gates={gates}", flush=True)


if __name__ == "__main__":
    main()
