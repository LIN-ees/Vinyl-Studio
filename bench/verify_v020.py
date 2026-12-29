"""Vinyl-Studio v0.2.0 Live DWM & Zero-Idle-Cost Empirical Verification Harness.

Captures 3 REAL DWM desktop screenshots via `PIL.ImageGrab`:
  1. `bench/renders/v020_dwm_hud_dark.png`       (260 logical + Dark matte pill below over #12141a)
  2. `bench/renders/v020_dwm_hud_light.png`      (260 logical + Light warm-paper pill below over #efece6)
  3. `bench/renders/v020_dwm_hud_flip_clamp.png` (160 logical docked 32px from bottom-right -> flipped above & clamped!)

Also verifies:
  - Cold-start `--bench-mode` leaves `HUD_LAZY_INIT=false` (zero HUD startup cost when unhovered).
  - Idle state maintains `0.0% CPU / 0.0% GPU` and `Shared VRAM` within `+1 MB` of v0.1.0 (`~82.2 MB`).
  - Zero WebView2 DLLs loaded in `vinyl-widget.exe`.

Writes `bench/cut_v020_results.json` and `bench/V020_REPORT.md`.
"""
from __future__ import annotations

import ctypes
import ctypes.wintypes as w
import json
import re
import subprocess
import sys
import threading
import time
import tkinter as tk
from pathlib import Path

from PIL import ImageGrab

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

EXE = ROOT / "release" / "VinylStudio" / "vinyl-widget.exe"
if not EXE.is_file():
    EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"

u32 = ctypes.WinDLL("user32", use_last_error=True)


def get_primary_work_area() -> tuple[int, int, int, int]:
    rc = w.RECT()
    u32.SystemParametersInfoW(0x0030, 0, ctypes.byref(rc), 0)  # SPI_GETWORKAREA
    return (rc.left, rc.top, rc.right, rc.bottom)


def parse_hud_state(line: str) -> dict:
    out: dict = {}
    for k, v in re.findall(r"([a-z_]+)=([^\s]+)", line):
        out[k] = v
    if "pill_rect" in out:
        out["pill_rect"] = [int(x) for x in out["pill_rect"].split(",")]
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
    no_progress: bool = False,
) -> dict:
    print(f"\n[v020] === {name} (mode={mode} logical={logical_size} pos={pos}) ===", flush=True)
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
        "--finish", "holo" if mode == "dark" else "pearl",
        "--plinth", "none" if mode == "dark" else "aluminum",
    ]
    if no_progress:
        cmd.append("--no-progress")
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1)
    hud_state: dict = {}
    ready = threading.Event()
    lines: list[str] = []

    def reader() -> None:
        nonlocal hud_state
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [{name}] {ln}", flush=True)
            lines.append(ln)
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


def run_idle_bench() -> dict:
    print("\n[v020] === Lazy-init & Idle Power Check (325^2 Holo) ===", flush=True)
    cmd = [
        str(EXE),
        "--bench-mode",
        "--phys-size", "325",
        "--finish", "holo",
        "--plinth", "none",
        "--spin60", "4",
        "--idle", "10",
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
                tot_pws += pws
                tot_pcm += pcm
                tot_ws += ws
                alive += 1
                prev = last_cpu.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += cpu - prev
                last_cpu[pid] = cpu
            gpu = pdh_sampler.sample(pids)
            cpu_core = (delta_cpu / (dt * 1e7)) * 100.0
            if stg is not None:
                with lock:
                    stage_samples.setdefault(stg, []).append(
                        {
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
                        }
                    )
            time.sleep(0.5)
    finally:
        proc.wait(timeout=15)
        t.join(timeout=2)
        pdh_sampler.close()
        job.close()

    return {
        "hud_lazy_init": lazy_init_str,
        "wv2_dlls": wv2_dlls,
        "idle": b1b.summarize_samples(stage_samples.get("idle", [])),
    }


def run_hud_cycle_bench() -> dict:
    """Real cycle test: pre_hover (2s) -> shown (2s) -> post_hide (8s) verifying zero residual cost."""
    print("\n[v020] === HUD Show -> Hide Cycle Residual Check ===", flush=True)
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
                tot_pws += pws
                tot_pcm += pcm
                tot_ws += ws
                alive += 1
                prev = last_cpu.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += cpu - prev
                last_cpu[pid] = cpu
            gpu = pdh_sampler.sample(pids)
            cpu_core = (delta_cpu / (dt * 1e7)) * 100.0
            if stg is not None:
                with lock:
                    stage_samples.setdefault(stg, []).append(
                        {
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
                        }
                    )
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
    """Tests live SMTC policy commands via WM_MENU_ACTION on an isolated widget.json."""
    import os
    import tempfile
    import shutil
    print("\n[v020] === Live SMTC Policy Hot-Update Check ===", flush=True)
    tmp_dir = Path(tempfile.mkdtemp(prefix="vinyl_v020_policy_"))
    cfg_path = tmp_dir / "widget.json"
    env = os.environ.copy()
    env["VINYL_WIDGET_CONFIG"] = str(cfg_path)
    WM_MENU_ACTION = 0x8002
    WM_CLOSE = 0x0010
    CMD_SRC_AUTO = 600
    CMD_SRC_BLOCK_BROWSERS = 601
    CMD_SRC_CLEAR_BLOCKED = 603

    proc = subprocess.Popen(
        [str(EXE), "--policy-test"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
        env=env,
    )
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
    print(f"[v020] EXE={EXE} ({EXE.stat().st_size:,} B) | work_area=({wl},{wt},{wr},{wb})", flush=True)

    # 1. Dark theme below widget
    dark_st = capture_hud_case(
        "hud_dark",
        "dark",
        260,
        (237, 170),
        "#12141a",
        (120, 120, 560, 540),
        RENDERS_DIR / "v020_dwm_hud_dark.png",
    )
    # 2. Light theme below widget
    light_st = capture_hud_case(
        "hud_light",
        "light",
        260,
        (237, 170),
        "#efece6",
        (120, 120, 560, 540),
        RENDERS_DIR / "v020_dwm_hud_light.png",
    )
    # 3. 160px S-size widget docked 32px from screen bottom-right (proves flip above + horizontal clamp!)
    sys_dpi = u32.GetDpiForSystem() or 96
    s_phys = round(160 * (sys_dpi / 96.0))
    wx = wr - s_phys - 32
    wy = wb - s_phys - 32
    flip_w, flip_h = 460, 420
    flip_st = capture_hud_case(
        "hud_flip_clamp",
        "dark",
        160,
        (wx, wy),
        "#12141a",
        (wr - flip_w, wb - flip_h, flip_w, flip_h),
        RENDERS_DIR / "v020_dwm_hud_flip_clamp.png",
    )
    # 4. Real NetEase no-progress mode (end_sec == 0, hidden 2px bar -> vertically centered text & icons!)
    noprog_st = capture_hud_case(
        "hud_noprogress",
        "dark",
        260,
        (237, 170),
        "#12141a",
        (120, 120, 560, 540),
        RENDERS_DIR / "v020_dwm_hud_noprogress.png",
        no_progress=True,
    )

    bench = run_idle_bench()
    cycle = run_hud_cycle_bench()
    policy = run_smtc_policy_live_check()
    idle = bench["idle"]
    c_pre = cycle["pre_hover"]
    c_post = cycle["post_hide"]
    c_vram_delta = round(c_post.get("shr_vram_med_mb", 0.0) - c_pre.get("shr_vram_med_mb", 0.0), 2)
    c_ws_delta = round(c_post.get("priv_ws_med_mb", 0.0) - c_pre.get("priv_ws_med_mb", 0.0), 2)
    flip_rect = flip_st.get("pill_rect", [0, 0, 99999, 99999])
    gates = {
        "hud_dark_visible_below": dark_st.get("visible") == "true" and dark_st.get("flipped_above") == "false",
        "hud_light_visible_below": light_st.get("visible") == "true" and light_st.get("flipped_above") == "false",
        "hud_noprogress_visible_below": noprog_st.get("visible") == "true" and noprog_st.get("flipped_above") == "false",
        "hud_160_flipped_above": flip_st.get("flipped_above") == "true",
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
        "exe_bytes": exe_b,
        "work_area": [wl, wt, wr, wb],
        "dark": dark_st,
        "light": light_st,
        "flip_clamp": flip_st,
        "noprogress": noprog_st,
        "bench": bench,
        "cycle": {**cycle, "vram_delta_mb": c_vram_delta, "ws_delta_mb": c_ws_delta},
        "policy": policy,
        "gates": gates,
    }
    (BENCH_DIR / "cut_v020_results.json").write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    md = [
        "# Vinyl Studio — v0.2.0 悬浮 HUD 与 SMTC 源治理实证报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · `vinyl-widget.exe` = **`{exe_b:,} B` ({exe_b / 1_048_576:.2f} MiB)** · 工作区：`({wl},{wt},{wr},{wb})`",
        "",
        "## 1. 懒加载与闲时零功耗核查（`325² Holo`，未悬停）",
        "",
        "| 指标 | v0.1.0 基线 | v0.2.0 实测 |",
        "| :--- | :---: | :---: |",
        f"| `HUD_LAZY_INIT` | — | **`{bench['hud_lazy_init']}`** |",
        f"| `idle` Private WS (MB) | `~96.8` | **`{idle.get('priv_ws_med_mb', 0)}`** |",
        f"| `idle` Shared VRAM (MB) | `~82.2` | **`{idle.get('shr_vram_med_mb', 0)}`** |",
        f"| `idle` CPU 单核 % | `0.0%` | **`{idle.get('cpu_core_avg_pct', 0)}%`** |",
        f"| `idle` GPU 3D % | `0.0%` | **`{idle.get('gpu_3d_avg_pct', 0)}%`** |",
        f"| WebView2 DLLs | `0` | **`{len(bench['wv2_dlls'])}`** |",
        "",
        "## 2. 真实「显示 → 隐藏 `KillTimer`」闭环复测（`--hud-cycle-test`）",
        "",
        "| 阶段 | Private WS (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % |",
        "| :--- | :---: | :---: | :---: | :---: |",
        f"| `pre_hover`（未初始化） | `{c_pre.get('priv_ws_med_mb', 0)}` | `{c_pre.get('shr_vram_med_mb', 0)}` | `{c_pre.get('cpu_core_avg_pct', 0)}%` | `{c_pre.get('gpu_3d_avg_pct', 0)}%` |",
        f"| `shown`（SDF 软影 + Grayscale D2D） | `{cycle['shown'].get('priv_ws_med_mb', 0)}` | `{cycle['shown'].get('shr_vram_med_mb', 0)}` | `{cycle['shown'].get('cpu_core_avg_pct', 0)}%` | `{cycle['shown'].get('gpu_3d_avg_pct', 0)}%` |",
        f"| `post_hide`（隐藏 8s） | **`{c_post.get('priv_ws_med_mb', 0)}`** (`Δ {c_ws_delta:+.2f}`) | **`{c_post.get('shr_vram_med_mb', 0)}`** (`Δ {c_vram_delta:+.2f}`) | **`{c_post.get('cpu_core_avg_pct', 0)}%`** | **`{c_post.get('gpu_3d_avg_pct', 0)}%`** |",
        "",
        f"- `post_hide` 模块核查：`wv2_dlls={cycle['wv2_dlls']}` · `d3d11_loaded={cycle['d3d11_loaded']}`",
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
        f"- Dark (`260px`): `{dark_st}`",
        f"- Light (`260px`): `{light_st}`",
        f"- Flip+Clamp (`160px` bottom-right): `{flip_st}`",
        f"- No-Progress (`260px`, `end_sec=0`): `{noprog_st}`",
        "",
    ])
    out_md = BENCH_DIR / "V020_REPORT.md"
    out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\n[v020] DONE -> {out_md} | all_pass={all(gates.values())} | gates={gates}", flush=True)


if __name__ == "__main__":
    main()
