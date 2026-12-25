"""Cut 3 End-to-End Empirical Verification Harness.

Strictly isolated in a temp directory (`VINYL_WIDGET_CONFIG` + `VINYL_STUDIO_USER_DATA` + `VINYL_STUDIO_LOG`)
so real user settings/WebView2 cache are NEVER touched.

Verifies:
  1. Pre-launch `vinyl-widget.exe` baseline (`Private WS`, `Shared VRAM`, `idle CPU/GPU`, `0` WebView2 DLLs).
  2. On-demand `CMD_OPEN_STUDIO` launch of `vinyl-studio-host.exe` + single-instance focus check.
  3. Live Studio window screenshot (`bench/renders/cut3_studio_window.png`).
  4. Bi-directional IPC sync:
     - Studio -> Widget (`pearl / walnut / gentle` via `VINYL_STUDIO_SELF_TEST=1`)
     - Widget -> Studio (`classic / aluminum` via `WM_MENU_ACTION`)
     - Verifies widget-owned & future unknown JSON keys (`future_flag: {"nested": 42}`) remain intact.
  5. Graceful `WM_CLOSE` teardown (NEVER TerminateProcess!):
     - Scopes `msedgewebview2.exe` STRICTLY by temp `VINYL_STUDIO_USER_DATA` command-line match!
     - Records real ms until `vinyl-studio-host.exe` + scoped `msedgewebview2.exe` hit 0 (up to 15s).
  6. Post-close `vinyl-widget.exe` zero-pollution re-check (`Priv WS delta <= +2 MB`, `VRAM delta <= +1 MB`,
     `idle 0%`, `0` WebView2 DLLs).

Outputs: `bench/cut3_results.json`, `bench/CUT3_REPORT.md`, `bench/renders/cut3_studio_window.png`.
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
from pathlib import Path

from PIL import ImageGrab

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
RENDERS_DIR = BENCH_DIR / "renders"
B1B_DIR = BENCH_DIR / "bench1b-desktop"
sys.path.insert(0, str(B1B_DIR))

import run_bench1b as b1b  # noqa: E402

WIDGET_EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"
STUDIO_EXE = ROOT / "crates" / "vinyl-studio-host" / "target" / "release" / "vinyl-studio-host.exe"

u32 = ctypes.WinDLL("user32", use_last_error=True)
WM_APP = 0x8000
WM_MENU_ACTION = WM_APP + 2
WM_CLOSE = 0x0010

CMD_FINISH_CLASSIC = 201
CMD_PLINTH_ALUMINUM = 252
CMD_OPEN_STUDIO = 503

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass


def find_hwnd(cls_name: str | None, title: str | None) -> int:
    return int(u32.FindWindowW(cls_name, title) or 0)


def get_window_rect(hwnd: int) -> tuple[int, int, int, int]:
    rc = w.RECT()
    if u32.GetWindowRect(hwnd, ctypes.byref(rc)):
        return (rc.left, rc.top, rc.right, rc.bottom)
    return (0, 0, 0, 0)


def post_cmd(hwnd: int, cmd: int) -> None:
    u32.PostMessageW(hwnd, WM_MENU_ACTION, cmd, 0)


def loaded_wv2_dlls(pid: int) -> list[str]:
    ps = (
        f"$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; "
        "if ($p) { $p.Modules | Where-Object { $_.ModuleName -match 'webview2|embeddedbrowser|msedge' } "
        "| Select-Object -ExpandProperty ModuleName }"
    )
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=15)
    return [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]


def find_scoped_wv2_pids(user_data_dir: Path) -> list[int]:
    """Filter msedgewebview2.exe strictly by temp VINYL_STUDIO_USER_DATA in CommandLine."""
    needle = str(user_data_dir.resolve()).lower().replace("'", "''")
    ps = (
        "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" "
        f"| Where-Object {{ $_.CommandLine -and $_.CommandLine.ToLower().Contains('{needle}') }} "
        "| Select-Object -ExpandProperty ProcessId"
    )
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=15)
    out: list[int] = []
    for ln in r.stdout.splitlines():
        ln = ln.strip()
        if ln.isdigit():
            out.append(int(ln))
    return out


def find_studio_pids() -> list[int]:
    ps = "Get-Process vinyl-studio-host -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id"
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=10)
    return [int(ln.strip()) for ln in r.stdout.splitlines() if ln.strip().isdigit()]


def sample_pids(pids: list[int], seconds: float, pdh_sampler: b1b.GpuPdhSampler) -> dict:
    samples = []
    last_cpu: dict[int, int] = {}
    last_ts = time.monotonic()
    deadline = last_ts + seconds
    pdh_sampler.rebind()
    while time.monotonic() < deadline:
        time.sleep(0.5)
        now = time.monotonic()
        dt = max(0.05, now - last_ts)
        last_ts = now
        tot_pws = tot_pcm = tot_ws = alive = delta_cpu = 0
        pid_set = set(pids)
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
        gpu = pdh_sampler.sample(pid_set)
        cpu_core = (delta_cpu / (dt * 1e7)) * 100.0
        samples.append(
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
    return b1b.summarize_samples(samples)


def wait_for(timeout: float, pred) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if pred():
            return True
        time.sleep(0.1)
    return bool(pred())


def read_log_lines(p: Path) -> list[str]:
    if not p.exists():
        return []
    return [ln.strip() for ln in p.read_text(encoding="utf-8", errors="replace").splitlines() if ln.strip()]


def main() -> None:
    if not WIDGET_EXE.exists() or not STUDIO_EXE.exists():
        raise SystemExit(f"Missing release binaries: widget={WIDGET_EXE.exists()} studio={STUDIO_EXE.exists()}")

    tmp_dir = Path(tempfile.mkdtemp(prefix="vinyl_cut3_verify_"))
    cfg_path = tmp_dir / "widget.json"
    user_data_dir = tmp_dir / "wv2_profile"
    studio_log = tmp_dir / "studio.log"
    RENDERS_DIR.mkdir(parents=True, exist_ok=True)
    shot_path = RENDERS_DIR / "cut3_studio_window.png"

    seed = {
        "x": 120,
        "y": 120,
        "size_logical": 280,
        "finish": "holo",
        "plinth": "none",
        "speed_preset": "ambient",
        "always_on_top": True,
        "click_through_locked": False,
        "adaptive_30fps": True,
        "ignored_sources": ["msedge.exe"],
        "future_flag": {"nested": 42},
    }
    cfg_path.write_text(json.dumps(seed, indent=2), encoding="utf-8")

    env = os.environ.copy()
    env["VINYL_WIDGET_CONFIG"] = str(cfg_path)
    env["VINYL_STUDIO_USER_DATA"] = str(user_data_dir)
    env["VINYL_STUDIO_HOST_EXE"] = str(STUDIO_EXE)
    env["VINYL_STUDIO_LOG"] = str(studio_log)
    env["VINYL_STUDIO_NO_MSGBOX"] = "1"
    env["VINYL_STUDIO_SELF_TEST"] = "1"

    widget_lines: list[str] = []
    widget_ready = threading.Event()
    w_lock = threading.Lock()
    widget_hwnd = 0
    pdh_sampler = b1b.GpuPdhSampler()

    # Pass a dummy CLI arg so attach_parent_console_if_cli() stays happy; stdout is piped.
    proc = subprocess.Popen(
        [str(WIDGET_EXE), "--cut3-verify"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
        env=env,
    )

    def read_widget() -> None:
        nonlocal widget_hwnd
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [widget] {ln}", flush=True)
            with w_lock:
                widget_lines.append(ln)
            if ln.startswith("WIDGET_READY "):
                m = re.search(r"hwnd=0x([0-9A-Fa-f]+)", ln)
                if m:
                    widget_hwnd = int(m.group(1), 16)
                    widget_ready.set()

    t_read = threading.Thread(target=read_widget, daemon=True)
    t_read.start()

    try:
        if not widget_ready.wait(timeout=15):
            raise RuntimeError("Widget failed to emit WIDGET_READY")
        time.sleep(1.5)  # Let initial SMTC/frame settle into true idle

        # 1. Pre-open baseline
        print("\n[cut3] Stage 1: Pre-open widget baseline...", flush=True)
        pre_dlls = loaded_wv2_dlls(proc.pid)
        pre_stats = sample_pids([proc.pid], 4.0, pdh_sampler)
        print(f"[cut3] pre_stats={pre_stats} wv2_dlls={pre_dlls}", flush=True)

        # 2. Launch Studio via CMD_OPEN_STUDIO + wait for Studio -> Widget self-test sync
        print("\n[cut3] Stage 2: Trigger Open Studio... & Studio->Widget sync...", flush=True)
        t_launch = time.monotonic()
        post_cmd(widget_hwnd, CMD_OPEN_STUDIO)
        studio_ok = wait_for(20.0, lambda: any(ln.startswith("STUDIO_READY ") for ln in read_log_lines(studio_log)))
        sync_s2w_ok = wait_for(
            10.0,
            lambda: any("IPC_SYNC_APPLIED finish=Pearl plinth=Walnut speed=Gentle" in ln for ln in widget_lines),
        )
        launch_wall_ms = (time.monotonic() - t_launch) * 1000.0
        studio_hwnd = find_hwnd("VinylStudioHostWnd", None)
        print(f"[cut3] studio_ok={studio_ok} sync_s2w_ok={sync_s2w_ok} hwnd=0x{studio_hwnd:X} wall={launch_wall_ms:.1f}ms", flush=True)

        # 3. Single-instance focus check
        print("\n[cut3] Stage 3: Single-instance focus check...", flush=True)
        post_cmd(widget_hwnd, CMD_OPEN_STUDIO)
        time.sleep(0.6)
        studio_pids_after_2nd = find_studio_pids()
        focus_logged = any("STUDIO_LAUNCH action=focused" in ln for ln in widget_lines)
        print(f"[cut3] studio_pids={studio_pids_after_2nd} focus_logged={focus_logged}", flush=True)

        # 4. Capture Studio live screenshot + sample combined Studio+WV2 footprint while open
        print("\n[cut3] Stage 4: Capture Studio screenshot & sample open footprint...", flush=True)
        if studio_hwnd:
            u32.SetForegroundWindow(studio_hwnd)
            time.sleep(0.5)
            rc = get_window_rect(studio_hwnd)
            if rc[2] > rc[0] and rc[3] > rc[1]:
                img = ImageGrab.grab(bbox=rc, all_screens=True)
                img.save(shot_path)
                print(f"[cut3] Saved screenshot {shot_path} size={img.size}", flush=True)
        scoped_wv2_open = find_scoped_wv2_pids(user_data_dir)
        studio_tree = sorted(set(studio_pids_after_2nd + scoped_wv2_open))
        open_studio_stats = sample_pids(studio_tree, 3.0, pdh_sampler) if studio_tree else {}
        print(f"[cut3] open_studio_tree={len(studio_tree)} pids stats={open_studio_stats}", flush=True)

        # 5. Widget -> Studio reverse sync check
        print("\n[cut3] Stage 5: Widget->Studio reverse sync & unknown key preservation...", flush=True)
        post_cmd(widget_hwnd, CMD_FINISH_CLASSIC)
        time.sleep(0.25)
        post_cmd(widget_hwnd, CMD_PLINTH_ALUMINUM)
        sync_w2s_ok = wait_for(
            6.0,
            lambda: any(
                "STUDIO_DOM_SYNCED finish=classic plinth=aluminum speed=gentle" in ln
                for ln in read_log_lines(studio_log)
            ),
        )
        final_cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        keys_preserved = (
            final_cfg.get("x") == 120
            and final_cfg.get("y") == 120
            and final_cfg.get("size_logical") == 280
            and final_cfg.get("always_on_top") is True
            and final_cfg.get("ignored_sources") == ["msedge.exe"]
            and final_cfg.get("future_flag") == {"nested": 42}
        )
        print(f"[cut3] sync_w2s_ok={sync_w2s_ok} keys_preserved={keys_preserved} final_cfg={final_cfg}", flush=True)

        # 6. Graceful WM_CLOSE & teardown timer (NEVER TerminateProcess!)
        print("\n[cut3] Stage 6: Graceful WM_CLOSE teardown (scoped WV2 filter)...", flush=True)
        t_close = time.monotonic()
        if studio_hwnd:
            u32.PostMessageW(studio_hwnd, WM_CLOSE, 0, 0)
        teardown_done = wait_for(
            15.0,
            lambda: len(find_studio_pids()) == 0 and len(find_scoped_wv2_pids(user_data_dir)) == 0,
        )
        teardown_ms = (time.monotonic() - t_close) * 1000.0
        rem_studio = find_studio_pids()
        rem_wv2 = find_scoped_wv2_pids(user_data_dir)
        print(f"[cut3] teardown_done={teardown_done} teardown_ms={teardown_ms:.1f} rem_studio={rem_studio} rem_wv2={rem_wv2}", flush=True)

        # 7. Post-close widget zero-pollution check
        print("\n[cut3] Stage 7: Post-close widget zero-pollution re-measure...", flush=True)
        time.sleep(2.0)
        post_dlls = loaded_wv2_dlls(proc.pid)
        post_stats = sample_pids([proc.pid], 4.0, pdh_sampler)
        ws_delta = round(post_stats["priv_ws_med_mb"] - pre_stats["priv_ws_med_mb"], 2)
        vram_delta = round(post_stats["shr_vram_med_mb"] - pre_stats["shr_vram_med_mb"], 2)
        print(f"[cut3] post_stats={post_stats} ws_delta={ws_delta} vram_delta={vram_delta} wv2_dlls={post_dlls}", flush=True)

        studio_logs = read_log_lines(studio_log)
        for ln in studio_logs:
            print(f"  [studio] {ln}", flush=True)

        # Cleanly close widget
        u32.PostMessageW(widget_hwnd, WM_CLOSE, 0, 0)
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.terminate()
        t_read.join(timeout=2)

        # Collect sizes & lines
        w_exe_b = WIDGET_EXE.stat().st_size
        s_exe_b = STUDIO_EXE.stat().st_size
        w_main_lines = len((ROOT / "crates" / "vinyl-widget" / "src" / "main.rs").read_text(encoding="utf-8").splitlines())
        w_rmod_lines = len((ROOT / "crates" / "vinyl-widget" / "src" / "renderer" / "mod.rs").read_text(encoding="utf-8").splitlines())
        s_main_lines = len((ROOT / "crates" / "vinyl-studio-host" / "src" / "main.rs").read_text(encoding="utf-8").splitlines())
        s_sync_lines = len((ROOT / "crates" / "vinyl-studio-host" / "src" / "sync.rs").read_text(encoding="utf-8").splitlines())

        gates = {
            "studio_launched": studio_ok,
            "single_instance_ok": len(studio_pids_after_2nd) == 1 and focus_logged,
            "sync_studio_to_widget_ok": sync_s2w_ok,
            "sync_widget_to_studio_ok": sync_w2s_ok,
            "unknown_keys_preserved": keys_preserved,
            "graceful_exit_within_15s": teardown_done,
            "graceful_exit_within_5s_target": teardown_done and teardown_ms <= 5000.0,
            "widget_zero_wv2_dlls_pre_and_post": len(pre_dlls) == 0 and len(post_dlls) == 0,
            "widget_ws_delta_le_2mb": ws_delta <= 2.0,
            "widget_vram_delta_le_1mb": vram_delta <= 1.0,
            "widget_post_idle_gpu_zero": post_stats["gpu_3d_avg_pct"] == 0.0,
        }

        payload = {
            "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
            "widget_exe_bytes": w_exe_b,
            "studio_exe_bytes": s_exe_b,
            "line_counts": {
                "widget_main_rs": w_main_lines,
                "widget_renderer_mod_rs": w_rmod_lines,
                "studio_main_rs": s_main_lines,
                "studio_sync_rs": s_sync_lines,
            },
            "pre_widget_stats": pre_stats,
            "open_studio_tree_count": len(studio_tree),
            "open_studio_stats": open_studio_stats,
            "post_widget_stats": post_stats,
            "ws_delta_mb": ws_delta,
            "vram_delta_mb": vram_delta,
            "pre_wv2_dlls": pre_dlls,
            "post_wv2_dlls": post_dlls,
            "launch_wall_ms": round(launch_wall_ms, 1),
            "teardown_ms": round(teardown_ms, 1),
            "rem_studio_pids": rem_studio,
            "rem_scoped_wv2_pids": rem_wv2,
            "studio_log": studio_logs,
            "final_widget_json": final_cfg,
            "gates": gates,
        }
        (BENCH_DIR / "cut3_results.json").write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

        md = [
            "# Vinyl Studio — Cut 3 隔离架构与双向同步实证报告",
            "",
            f"> 生成时间：`{payload['timestamp']}` · `vinyl-widget.exe` = **`{w_exe_b:,} B` ({w_exe_b / 1_048_576:.2f} MiB)** · `vinyl-studio-host.exe` = **`{s_exe_b:,} B` ({s_exe_b / 1_024:.1f} KiB)**",
            "",
            "## 1. 挂件零污染前后对比（开 Studio 前 vs 关 Studio 后）",
            "",
            "| 阶段 | 进程数 | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % | WebView2 DLLs |",
            "| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |",
            f"| 开启 Studio 前 (`idle`) | {pre_stats['proc_count_med']} | **{pre_stats['priv_ws_med_mb']}** | {pre_stats['priv_commit_med_mb']} | {pre_stats['shr_vram_med_mb']} | {pre_stats['cpu_core_avg_pct']}% | {pre_stats['gpu_3d_avg_pct']}% | `{len(pre_dlls)}` |",
            f"| 打开 Studio 期间 (`host` + 隔离 WV2 树) | {open_studio_stats.get('proc_count_med', 0)} | {open_studio_stats.get('priv_ws_med_mb', 0)} | {open_studio_stats.get('priv_commit_med_mb', 0)} | {open_studio_stats.get('shr_vram_med_mb', 0)} | {open_studio_stats.get('cpu_core_avg_pct', 0)}% | {open_studio_stats.get('gpu_3d_avg_pct', 0)}% | 隔离独立进程 |",
            f"| 关闭 Studio 后 (`idle`) | {post_stats['proc_count_med']} | **{post_stats['priv_ws_med_mb']}** (`Δ {ws_delta:+.2f}`) | {post_stats['priv_commit_med_mb']} | {post_stats['shr_vram_med_mb']} (`Δ {vram_delta:+.2f}`) | {post_stats['cpu_core_avg_pct']}% | {post_stats['gpu_3d_avg_pct']}% | `{len(post_dlls)}` |",
            "",
            "## 2. 端到端门禁结果",
            "",
            "| 校验项 | 实测结果 |",
            "| :--- | :---: |",
        ]
        for k, v in gates.items():
            md.append(f"| `{k}` | **`{'PASS' if v else 'FAIL'}`** |")
        md.extend([
            "",
            f"- `Open Studio...` 端到端启动耗时（含自测同步）：**`{launch_wall_ms:.1f} ms`**",
            f"- 优雅 `WM_CLOSE` 后 `vinyl-studio-host` + 隔离 `msedgewebview2.exe` 全部自退归零耗时：**`{teardown_ms:.1f} ms`**（未调用强杀；`rem_studio={rem_studio}`，`rem_wv2={rem_wv2}`）",
            f"- 行数护栏：`widget/main.rs` = **`{w_main_lines}`**、`widget/renderer/mod.rs` = **`{w_rmod_lines}`**、`studio/main.rs` = **`{s_main_lines}`**、`studio/sync.rs` = **`{s_sync_lines}`**",
            "",
            "## 3. Studio 进程关键日志",
            "",
            "```text",
            *studio_logs,
            "```",
            "",
        ])
        out_md = BENCH_DIR / "CUT3_REPORT.md"
        out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
        print(f"\n[cut3] DONE -> {out_md} | gates={gates}", flush=True)
    finally:
        pdh_sampler.close()
        if proc.poll() is None:
            proc.terminate()
        shutil.rmtree(tmp_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
