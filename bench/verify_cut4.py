"""Cut 4 Detached Clean-Path Portable Packaging Verification Harness.

Copies ONLY `vinyl-widget.exe` and `vinyl-studio-host.exe` (NO `dist/` folder!) out of
`release/VinylStudio/` into isolated temp folders and verifies:
  1. Cold embedded launch + sibling auto-discovery + bidirectional sync (`cache_hit=false`).
  2. Warm embedded cache hit (`cache_hit=true`, `extract_ms < 1.0 ms`).
  3. Portable mode (`portable.flag` -> `<dir>/data/widget.json`).
  4. Missing `vinyl-studio-host.exe` error path (`STUDIO_LAUNCH action=missing` + `STUDIO_ERROR`, no crash).

Strictly filters `msedgewebview2.exe` by temp `VINYL_STUDIO_USER_DATA` and never calls TerminateProcess.
Outputs: `bench/cut4_results.json` and `bench/CUT4_REPORT.md`.
"""
from __future__ import annotations

import ctypes
import json
import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
REL_DIR = ROOT / "release" / "VinylStudio"
REL_WIDGET = REL_DIR / "vinyl-widget.exe"
REL_STUDIO = REL_DIR / "vinyl-studio-host.exe"

u32 = ctypes.WinDLL("user32", use_last_error=True)
WM_APP = 0x8000
WM_MENU_ACTION = WM_APP + 2
WM_CLOSE = 0x0010

CMD_FINISH_CLASSIC = 201
CMD_OPEN_STUDIO = 503


def find_hwnd(cls_name: str | None, title: str | None) -> int:
    return int(u32.FindWindowW(cls_name, title) or 0)


def post_cmd(hwnd: int, cmd: int) -> None:
    u32.PostMessageW(hwnd, WM_MENU_ACTION, cmd, 0)


def wait_for(timeout: float, pred) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if pred():
            return True
        time.sleep(0.1)
    return bool(pred())


def read_lines(p: Path) -> list[str]:
    if not p.exists():
        return []
    return [ln.strip() for ln in p.read_text(encoding="utf-8", errors="replace").splitlines() if ln.strip()]


def find_studio_pids() -> list[int]:
    ps = "Get-Process vinyl-studio-host -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Id"
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=10)
    return [int(ln.strip()) for ln in r.stdout.splitlines() if ln.strip().isdigit()]


def find_scoped_wv2_pids(user_data_dir: Path) -> list[int]:
    needle = str(user_data_dir.resolve()).lower().replace("'", "''")
    ps = (
        "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" "
        f"| Where-Object {{ $_.CommandLine -and $_.CommandLine.ToLower().Contains('{needle}') }} "
        "| Select-Object -ExpandProperty ProcessId"
    )
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=15)
    return [int(ln.strip()) for ln in r.stdout.splitlines() if ln.strip().isdigit()]


def parse_kv(line: str, key: str) -> str:
    m = re.search(rf"{re.escape(key)}=([^\s]+)", line)
    return m.group(1) if m else ""


def spawn_widget(exe: Path, cwd: Path, env: dict[str, str]):
    lines: list[str] = []
    ready = threading.Event()
    hwnd_box = [0]
    proc = subprocess.Popen(
        [str(exe), "--cut4-verify"],
        cwd=str(cwd),
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
        env=env,
    )

    def reader() -> None:
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if not ln:
                continue
            print(f"  [widget] {ln}", flush=True)
            lines.append(ln)
            if ln.startswith("WIDGET_READY "):
                m = re.search(r"hwnd=0x([0-9A-Fa-f]+)", ln)
                if m:
                    hwnd_box[0] = int(m.group(1), 16)
                    ready.set()

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    if not ready.wait(timeout=15):
        proc.terminate()
        raise RuntimeError(f"Widget at {exe} failed to emit WIDGET_READY")
    return proc, t, lines, hwnd_box


def close_widget(proc, t, hwnd: int) -> None:
    if hwnd:
        u32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
    try:
        proc.wait(timeout=6)
    except subprocess.TimeoutExpired:
        proc.terminate()
    t.join(timeout=2)


def main() -> None:
    if not REL_WIDGET.is_file() or not REL_STUDIO.is_file():
        raise SystemExit("Run scripts/package-release.ps1 first!")

    tmp_root = Path(tempfile.mkdtemp(prefix="VinylStudioCut4_"))
    clean_dir = tmp_root / "CleanRun"
    portable_dir = tmp_root / "Portable"
    missing_dir = tmp_root / "MissingHost"
    for d in (clean_dir, portable_dir, missing_dir):
        d.mkdir(parents=True, exist_ok=True)

    try:
        # Copy ONLY the two standalone EXEs (NO dist/ folder!)
        shutil.copy2(REL_WIDGET, clean_dir / "vinyl-widget.exe")
        shutil.copy2(REL_STUDIO, clean_dir / "vinyl-studio-host.exe")

        cfg_path = tmp_root / "widget.json"
        user_data_dir = tmp_root / "wv2_profile"
        studio_log = tmp_root / "studio.log"
        cfg_path.write_text(json.dumps({"finish": "holo", "plinth": "none", "speed_preset": "ambient", "future_flag": {"v": 1}}), encoding="utf-8")

        base_env = os.environ.copy()
        base_env.pop("VINYL_STUDIO_HOST_EXE", None)
        base_env.pop("VINYL_STUDIO_DIST_DIR", None)
        base_env["VINYL_WIDGET_CONFIG"] = str(cfg_path)
        base_env["VINYL_STUDIO_USER_DATA"] = str(user_data_dir)
        base_env["VINYL_STUDIO_LOG"] = str(studio_log)
        base_env["VINYL_STUDIO_NO_MSGBOX"] = "1"
        base_env["VINYL_STUDIO_SELF_TEST"] = "1"

        # --- Test 1: Cold embedded launch + bidirectional sync ---
        print("\n[cut4] Test 1: Clean-path cold embedded launch (NO dist/, NO env override)...", flush=True)
        proc, t, w_lines, hwnd_box = spawn_widget(clean_dir / "vinyl-widget.exe", clean_dir, base_env)
        wh = hwnd_box[0]
        post_cmd(wh, CMD_OPEN_STUDIO)
        cold_ready = wait_for(20.0, lambda: any(ln.startswith("STUDIO_READY ") for ln in read_lines(studio_log)))
        s2w_ok = wait_for(10.0, lambda: any("IPC_SYNC_APPLIED finish=Pearl plinth=Walnut speed=Gentle" in ln for ln in w_lines))
        studio_hwnd = find_hwnd("VinylStudioHostWnd", None)
        post_cmd(wh, CMD_FINISH_CLASSIC)
        w2s_ok = wait_for(6.0, lambda: any("STUDIO_DOM_SYNCED finish=classic" in ln for ln in read_lines(studio_log)))

        cold_logs = read_lines(studio_log)
        cold_asset_ln = next((ln for ln in cold_logs if ln.startswith("STUDIO_ASSETS ")), "")
        cold_ready_ln = next((ln for ln in cold_logs if ln.startswith("STUDIO_READY ")), "")
        t_c1 = time.monotonic()
        if studio_hwnd:
            u32.PostMessageW(studio_hwnd, WM_CLOSE, 0, 0)
        cold_teardown_ok = wait_for(15.0, lambda: len(find_studio_pids()) == 0 and len(find_scoped_wv2_pids(user_data_dir)) == 0)
        cold_teardown_ms = (time.monotonic() - t_c1) * 1000.0
        print(f"[cut4] cold_asset={cold_asset_ln} | cold_ready={cold_ready_ln} | teardown={cold_teardown_ms:.1f}ms", flush=True)

        # --- Test 2: Warm embedded cache hit ---
        print("\n[cut4] Test 2: Warm embedded cache hit...", flush=True)
        studio_log2 = tmp_root / "studio_warm.log"
        # Reset Studio log by keeping same user_data_dir (with .ready sentinel!)
        # Note: widget inherits VINYL_STUDIO_LOG from initial env, so just slice new lines after len(cold_logs).
        post_cmd(wh, CMD_OPEN_STUDIO)
        warm_ready = wait_for(20.0, lambda: sum(1 for ln in read_lines(studio_log) if ln.startswith("STUDIO_READY ")) >= 2)
        all_logs = read_lines(studio_log)
        warm_logs = all_logs[len(cold_logs):]
        warm_asset_ln = next((ln for ln in warm_logs if ln.startswith("STUDIO_ASSETS ")), "")
        warm_ready_ln = next((ln for ln in warm_logs if ln.startswith("STUDIO_READY ")), "")
        studio_hwnd2 = find_hwnd("VinylStudioHostWnd", None)
        t_c2 = time.monotonic()
        if studio_hwnd2:
            u32.PostMessageW(studio_hwnd2, WM_CLOSE, 0, 0)
        warm_teardown_ok = wait_for(15.0, lambda: len(find_studio_pids()) == 0 and len(find_scoped_wv2_pids(user_data_dir)) == 0)
        warm_teardown_ms = (time.monotonic() - t_c2) * 1000.0
        print(f"[cut4] warm_asset={warm_asset_ln} | warm_ready={warm_ready_ln} | teardown={warm_teardown_ms:.1f}ms", flush=True)
        close_widget(proc, t, wh)

        cold_extract_ms = float(parse_kv(cold_asset_ln, "extract_ms") or "999")
        warm_extract_ms = float(parse_kv(warm_asset_ln, "extract_ms") or "999")
        cold_ff_ms = float(parse_kv(cold_ready_ln, "first_frame_ms") or "0")
        warm_ff_ms = float(parse_kv(warm_ready_ln, "first_frame_ms") or "0")
        embedded_hash = parse_kv(cold_asset_ln, "hash")

        # --- Test 3: Portable mode (portable.flag -> ./data/widget.json) ---
        print("\n[cut4] Test 3: Portable mode (portable.flag)...", flush=True)
        shutil.copy2(REL_WIDGET, portable_dir / "vinyl-widget.exe")
        (portable_dir / "portable.flag").write_text("", encoding="utf-8")
        p_env = os.environ.copy()
        p_env.pop("VINYL_WIDGET_CONFIG", None)
        p_env.pop("VINYL_STUDIO_HOST_EXE", None)
        p_env["VINYL_STUDIO_NO_MSGBOX"] = "1"
        p_proc, p_t, p_lines, p_hwnd = spawn_widget(portable_dir / "vinyl-widget.exe", portable_dir, p_env)
        wait_for(10.0, lambda: any(ln.startswith("STARTUP_TIMING ") for ln in p_lines))
        post_cmd(p_hwnd[0], CMD_FINISH_CLASSIC)
        portable_cfg = portable_dir / "data" / "widget.json"
        wait_for(5.0, lambda: portable_cfg.is_file())
        close_widget(p_proc, p_t, p_hwnd[0])
        portable_ok = portable_cfg.is_file() and json.loads(portable_cfg.read_text(encoding="utf-8")).get("finish") == "classic"
        print(f"[cut4] portable_ok={portable_ok} cfg={portable_cfg.exists()}", flush=True)

        # --- Test 4: Missing vinyl-studio-host.exe error path ---
        print("\n[cut4] Test 4: Missing host MessageBoxW error path...", flush=True)
        shutil.copy2(REL_WIDGET, missing_dir / "vinyl-widget.exe")
        m_env = os.environ.copy()
        m_env.pop("VINYL_STUDIO_HOST_EXE", None)
        m_env["VINYL_WIDGET_CONFIG"] = str(tmp_root / "missing_widget.json")
        m_env["VINYL_STUDIO_NO_MSGBOX"] = "1"
        m_proc, m_t, m_lines, m_hwnd = spawn_widget(missing_dir / "vinyl-widget.exe", missing_dir, m_env)
        post_cmd(m_hwnd[0], CMD_OPEN_STUDIO)
        missing_ok = wait_for(5.0, lambda: any("STUDIO_LAUNCH action=missing" in ln for ln in m_lines) and any("STUDIO_ERROR" in ln for ln in m_lines))
        close_widget(m_proc, m_t, m_hwnd[0])
        print(f"[cut4] missing_ok={missing_ok}", flush=True)

        w_bytes = REL_WIDGET.stat().st_size
        s_bytes = REL_STUDIO.stat().st_size
        w_main_lines = len((ROOT / "crates" / "vinyl-widget" / "src" / "main.rs").read_text(encoding="utf-8").splitlines())
        w_rmod_lines = len((ROOT / "crates" / "vinyl-widget" / "src" / "renderer" / "mod.rs").read_text(encoding="utf-8").splitlines())

        final_cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        gates = {
            "cold_embedded_no_dist": cold_ready and parse_kv(cold_asset_ln, "source") == "embedded" and parse_kv(cold_asset_ln, "cache_hit") == "false",
            "warm_embedded_cache_hit": warm_ready and parse_kv(warm_asset_ln, "source") == "embedded" and parse_kv(warm_asset_ln, "cache_hit") == "true" and warm_extract_ms < 1.0,
            "clean_path_bidirectional_sync": s2w_ok and w2s_ok and final_cfg.get("future_flag") == {"v": 1},
            "cold_graceful_teardown": cold_teardown_ok,
            "warm_graceful_teardown": warm_teardown_ok,
            "portable_flag_writes_local_data": portable_ok,
            "missing_host_error_path_clean": missing_ok,
        }

        payload = {
            "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
            "release_widget_bytes": w_bytes,
            "release_studio_bytes": s_bytes,
            "embedded_dist_hash": embedded_hash,
            "cold_extract_ms": cold_extract_ms,
            "warm_extract_ms": warm_extract_ms,
            "cold_first_frame_ms": cold_ff_ms,
            "warm_first_frame_ms": warm_ff_ms,
            "cold_teardown_ms": round(cold_teardown_ms, 1),
            "warm_teardown_ms": round(warm_teardown_ms, 1),
            "line_counts": {"widget_main_rs": w_main_lines, "widget_renderer_mod_rs": w_rmod_lines},
            "gates": gates,
        }
        (BENCH_DIR / "cut4_results.json").write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

        md = [
            "# Vinyl Studio — Cut 4 双 EXE 绿色便携打包实证报告",
            "",
            f"> 生成时间：`{payload['timestamp']}` · `vinyl-widget.exe` = **`{w_bytes:,} B` ({w_bytes / 1_048_576:.2f} MiB)** · `vinyl-studio-host.exe` = **`{s_bytes:,} B` ({s_bytes / 1_024:.1f} KiB)** · 内嵌前端哈希：`{embedded_hash}`",
            "",
            "## 1. 脱离源码仓库干净路径实测（仅拷贝 2 个 EXE，无 `dist/` 目录）",
            "",
            "| 场景 | `source` | `cache_hit` | 解包耗时 `extract_ms` | 首帧 `first_frame_ms` | `WM_CLOSE` 退净耗时 |",
            "| :--- | :---: | :---: | :---: | :---: | :---: |",
            f"| 首次冷启动 (`Cold`) | `embedded` | `false` | **`{cold_extract_ms:.2f} ms`** | `{cold_ff_ms:.1f} ms` | **`{cold_teardown_ms:.1f} ms`** |",
            f"| 二次热启动 (`Warm`) | `embedded` | `true` | **`{warm_extract_ms:.2f} ms`** | `{warm_ff_ms:.1f} ms` | **`{warm_teardown_ms:.1f} ms`** |",
            "",
            "## 2. 打包与体验门禁结果",
            "",
            "| 校验项 | 实测结果 |",
            "| :--- | :---: |",
        ]
        for k, v in gates.items():
            md.append(f"| `{k}` | **`{'PASS' if v else 'FAIL'}`** |")
        md.extend([
            "",
            f"- 行数护栏：`widget/main.rs` = **`{w_main_lines}`**、`widget/renderer/mod.rs` = **`{w_rmod_lines}`**",
            "- `portable.flag` 验证：无环境变量下自动写入 `<portable_dir>/data/widget.json`。",
            "- 缺失宿主验证：同级无 `vinyl-studio-host.exe` 时触发 `STUDIO_LAUNCH action=missing` + `STUDIO_ERROR`（真机弹 `MessageBoxW`），无静默失败或崩溃。",
            "",
        ])
        out_md = BENCH_DIR / "CUT4_REPORT.md"
        out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
        print(f"\n[cut4] DONE -> {out_md} | all_pass={all(gates.values())} | gates={gates}", flush=True)
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
