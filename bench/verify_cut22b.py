"""Stage 2B Empirical Benchmark Harness (`PMC_EX2` + English PDH, strictly apples-to-apples w/ 2A).

Measures daily `260` logical (`325x325` physical @ 1.25x DPI):
  1. `Holo` naked: `spin60`, `spin30`, `idle` (checks `FRAME_MS` P50/P95/P99 jitter gate!)
  2. `Liquid` naked (`--shake`): `spin60` (active R16F fluid slosh), `spin30` (settled), `idle`
  3. `Pearl + Aluminum` plinth: `spin30`, `idle`

Enforces hard `30fps` rollback check: `spin30` P99 <= 45.0 ms AND CPU <= `spin60`.
Writes `bench/cut22b_results.json` and `bench/CUT22B_REPORT.md`.
"""
from __future__ import annotations

import json
import re
import sys
import threading
import time
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
B1B_DIR = BENCH_DIR / "bench1b-desktop"
sys.path.insert(0, str(B1B_DIR))

import run_bench1b as b1b  # noqa: E402

CRATE_DIR = ROOT / "crates" / "vinyl-widget"
EXE = CRATE_DIR / "target" / "release" / "vinyl-widget.exe"
KV_RE = re.compile(r"([a-z_]+)=([^\s]+)")


def parse_kv_line(line: str) -> dict[str, str | float]:
    out: dict[str, str | float] = {}
    for k, v in KV_RE.findall(line):
        if k.endswith("_ms"):
            try:
                out[k] = float(v)
                continue
            except ValueError:
                pass
        out[k] = v
    m = re.search(r"adapter=(.+)$", line)
    if m:
        out["adapter"] = m.group(1).strip()
    return out


def parse_frame_ms(line: str) -> dict[str, float]:
    # FRAME_MS:spin30:p50=33.34:p95=33.62:p99=34.01:max=35.12
    out: dict[str, float] = {}
    for part in line.split(":")[2:]:
        if "=" in part:
            k, v = part.split("=", 1)
            out[k] = float(v)
    return out


def run_case(label: str, finish: str, plinth: str, phys: int, spin60_s: int, spin30_s: int, idle_s: int, shake: bool = False) -> dict:
    print(f"\n[cut22b] === {label} (finish={finish} plinth={plinth} phys={phys} shake={shake}) ===", flush=True)
    cmd = [
        str(EXE),
        "--bench-mode",
        "--phys-size", str(phys),
        "--finish", finish,
        "--plinth", plinth,
        "--spin60", str(spin60_s),
        "--spin30", str(spin30_s),
        "--idle", str(idle_s),
    ]
    if shake:
        cmd.append("--shake")
    job = b1b.JobHandle()
    pdh_sampler = b1b.GpuPdhSampler()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    job.assign(proc.pid)

    host_info = ""
    surface_info = ""
    timing: dict[str, str | float] = {}
    fps_lines: list[str] = []
    frame_ms: dict[str, dict[str, float]] = {}
    fluid_steps: dict[str, int] = {}
    stage_samples: dict[str, list[dict]] = {}
    current_stage: str | None = None
    lock = threading.Lock()
    rebind_needed = threading.Event()

    def reader() -> None:
        nonlocal current_stage, host_info, surface_info, timing
        assert proc.stdout is not None
        for raw in proc.stdout:
            line = raw.strip()
            if not line:
                continue
            print(f"  [{label}] {line}", flush=True)
            with lock:
                if line.startswith("HOST_INFO "):
                    host_info = line
                elif line.startswith("SURFACE_INFO "):
                    surface_info = line
                elif line.startswith("STARTUP_TIMING "):
                    timing = parse_kv_line(line)
                    rebind_needed.set()
                elif line.startswith("STAGE_START="):
                    current_stage = line.split("=", 1)[1]
                    stage_samples.setdefault(current_stage, [])
                    rebind_needed.set()
                elif line.startswith("STAGE_END="):
                    current_stage = None
                elif line.startswith("FPS:"):
                    fps_lines.append(line)
                elif line.startswith("FRAME_MS:"):
                    stg = line.split(":", 2)[1]
                    frame_ms[stg] = parse_frame_ms(line)
                elif line.startswith("FLUID_STEPS:"):
                    parts = line.split(":")
                    if len(parts) == 3:
                        fluid_steps[parts[1]] = int(parts[2])

    t_read = threading.Thread(target=reader, daemon=True)
    t_read.start()

    last_cpu_by_pid: dict[int, int] = {}
    last_ts = time.monotonic()
    try:
        while proc.poll() is None:
            now = time.monotonic()
            with lock:
                stg = current_stage
            pids = job.pids() | b1b.snapshot_process_tree(proc.pid)
            if rebind_needed.is_set():
                rebind_needed.clear()
                pdh_sampler.rebind()

            tot_pws = tot_pcm = tot_ws = alive = delta_cpu = 0
            dt = max(0.05, now - last_ts)
            for pid in pids:
                info = b1b.read_pid_mem_cpu(pid)
                if info is None:
                    continue
                pws, pcm, ws, cpu = info
                tot_pws += pws
                tot_pcm += pcm
                tot_ws += ws
                alive += 1
                prev = last_cpu_by_pid.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += cpu - prev
                last_cpu_by_pid[pid] = cpu
            last_ts = now

            gpu = pdh_sampler.sample(pids)
            cpu_core_pct = (delta_cpu / (dt * 1e7)) * 100.0
            cpu_sys_pct = cpu_core_pct / b1b.LOGICAL_CPUS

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
                            "cpu_core_pct": cpu_core_pct,
                            "cpu_sys_pct": cpu_sys_pct,
                            "gpu_3d_pct": gpu["gpu_3d_pct"],
                            "gpu_all_pct": gpu["gpu_all_pct"],
                        }
                    )
            time.sleep(0.5)
    finally:
        proc.wait(timeout=15)
        t_read.join(timeout=3)
        pdh_sampler.close()
        job.close()
        time.sleep(0.35)

    return {
        "label": label,
        "finish": finish,
        "plinth": plinth,
        "phys_size": phys,
        "host_info": host_info,
        "surface_info": surface_info,
        "startup_timing": timing,
        "fps_lines": fps_lines,
        "frame_ms": frame_ms,
        "fluid_steps": fluid_steps,
        "stages": {k: b1b.summarize_samples(v) for k, v in stage_samples.items()},
    }


def collect_file_stats() -> list[dict]:
    rows = []
    for p in sorted((CRATE_DIR / "src").rglob("*")):
        if not p.is_file():
            continue
        rows.append(
            {
                "path": p.relative_to(ROOT).as_posix(),
                "lines": len(p.read_text(encoding="utf-8").splitlines()),
                "bytes": p.stat().st_size,
            }
        )
    return rows


def main() -> None:
    if not EXE.exists():
        raise SystemExit(f"Release binary missing: {EXE}")

    ref2a = json.loads((BENCH_DIR / "cut22a_results.json").read_text(encoding="utf-8"))
    ref_daily = ref2a["cases"]["daily325_usage"]["stages"]

    res_holo = run_case("holo_naked_325", "holo", "none", 325, 16, 16, 12, shake=False)
    res_liq = run_case("liquid_naked_325_shake", "liquid", "none", 325, 16, 16, 12, shake=True)
    res_pa = run_case("pearl_aluminum_325", "pearl", "aluminum", 325, 0, 16, 12, shake=False)

    exe_bytes = EXE.stat().st_size
    stats = collect_file_stats()
    rs_lines = sum(r["lines"] for r in stats if r["path"].endswith(".rs"))
    rs_bytes = sum(r["bytes"] for r in stats if r["path"].endswith(".rs"))
    wgsl_lines = sum(r["lines"] for r in stats if r["path"].endswith(".wgsl"))
    wgsl_bytes = sum(r["bytes"] for r in stats if r["path"].endswith(".wgsl"))

    h30_p99 = res_holo["frame_ms"].get("spin30", {}).get("p99", 999.0)
    h30_cpu = res_holo["stages"].get("spin30", {}).get("cpu_core_avg_pct", 999.0)
    h60_cpu = res_holo["stages"].get("spin60", {}).get("cpu_core_avg_pct", 0.0)
    adaptive_30fps_pass = (h30_p99 <= 45.0) and (h30_cpu <= h60_cpu)

    liq_fs = res_liq["fluid_steps"]
    holo_fs = res_holo["fluid_steps"]
    pa_fs = res_pa["fluid_steps"]
    fluid_steps_pass = (
        liq_fs.get("spin60", 0) > 0
        and liq_fs.get("spin30", -1) == 0
        and liq_fs.get("idle", -1) == 0
        and all(v == 0 for v in holo_fs.values())
        and all(v == 0 for v in pa_fs.values())
    )
    print(
        f"\n[cut22b] FLUID_STEPS_CHECK pass={fluid_steps_pass} | "
        f"holo={holo_fs} liquid={liq_fs} pearl_alu={pa_fs}",
        flush=True,
    )

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "exe_bytes": exe_bytes,
        "rs_total_lines": rs_lines,
        "rs_total_bytes": rs_bytes,
        "wgsl_total_lines": wgsl_lines,
        "wgsl_total_bytes": wgsl_bytes,
        "file_stats": stats,
        "stage2a_ref_daily325": ref_daily,
        "adaptive_30fps_gate": {
            "pass": adaptive_30fps_pass,
            "spin30_p99_ms": h30_p99,
            "spin30_cpu_core_pct": h30_cpu,
            "spin60_cpu_core_pct": h60_cpu,
        },
        "fluid_steps_gate": {
            "pass": fluid_steps_pass,
            "holo": holo_fs,
            "liquid": liq_fs,
            "pearl_aluminum": pa_fs,
        },
        "cases": {
            "holo_naked_325": res_holo,
            "liquid_naked_325_shake": res_liq,
            "pearl_aluminum_325": res_pa,
        },
    }
    (BENCH_DIR / "cut22b_results.json").write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    def row_ref(stage: str) -> str:
        s = ref_daily[stage]
        return (
            f"| 2A Daily `Holo` (`325²`) | `{stage}` | **{s['priv_ws_med_mb']}** | {s['priv_commit_med_mb']} | "
            f"{s['shr_vram_med_mb']} | {s['cpu_sys_avg_pct']}% ({s['cpu_core_avg_pct']}%) | {s['gpu_3d_avg_pct']}% | — | — |"
        )

    def row_2b(name: str, r: dict, stage: str) -> str:
        s = r["stages"].get(stage, {})
        if not s:
            return f"| {name} | `{stage}` | — | — | — | — | — | — | — |"
        fm = r["frame_ms"].get(stage)
        fm_str = f"{fm['p50']:.1f} / {fm['p95']:.1f} / **{fm['p99']:.1f}**" if fm else "0 frames"
        fs = r["fluid_steps"].get(stage, "—")
        return (
            f"| {name} | `{stage}` | **{s['priv_ws_med_mb']}** | {s['priv_commit_med_mb']} | "
            f"{s['shr_vram_med_mb']} | {s['cpu_sys_avg_pct']}% ({s['cpu_core_avg_pct']}%) | {s['gpu_3d_avg_pct']}% | {fm_str} | `{fs}` |"
        )

    md = [
        "# Vinyl Studio — Cut 2.2 · Stage 2B 实证基准报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · `vinyl-widget.exe` = **`{exe_bytes:,} B` ({exe_bytes / 1_048_576:.2f} MiB)** · 逻辑 CPU：`{b1b.LOGICAL_CPUS}` · 日常 `260` 逻辑 (`325²` 物理)",
        "",
        "## 1. Stage 2A vs Stage 2B 同口径对比（含 `spin30` 帧间隔 P50/P95/P99 与 `Fluid Steps`）",
        "",
        "| 方案 | 阶段 | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 帧间隔 P50/P95/P99 (ms) | Fluid Steps |",
        "| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |",
        row_ref("spin60"),
        row_2b("2B `Holo` 裸盘 (`fluid_alloc=false`)", res_holo, "spin60"),
        row_2b("2B `Liquid` 裸盘 (`R16F 160²`, shake)", res_liq, "spin60"),
        row_ref("spin30"),
        row_2b("2B `Holo` 裸盘 (`fluid_alloc=false`)", res_holo, "spin30"),
        row_2b("2B `Liquid` 裸盘 (`R16F 160²`, settled)", res_liq, "spin30"),
        row_2b("2B `Pearl + Aluminum` (`0.84` 底座)", res_pa, "spin30"),
        row_ref("idle"),
        row_2b("2B `Holo` 裸盘", res_holo, "idle"),
        row_2b("2B `Liquid` 裸盘", res_liq, "idle"),
        row_2b("2B `Pearl + Aluminum`", res_pa, "idle"),
        "",
        "## 2. 自适应 `30fps` 抖动门禁（`P99 <= 45.0 ms` 且 CPU ≤ `spin60`）与 `Fluid Steps` 门禁",
        "",
        f"- `30fps` 结论：**`{'PASS' if adaptive_30fps_pass else 'FAIL_ROLLBACK_60FPS'}`**",
        f"- `Holo spin30 P99` = **`{h30_p99:.2f} ms`** · `spin30 CPU 1-core` = **`{h30_cpu:.2f}%`** vs `spin60` = **`{h60_cpu:.2f}%`**",
        f"- `Fluid Steps` 门禁：**`{'PASS' if fluid_steps_pass else 'FAIL'}`** · `holo={holo_fs}` · `liquid={liq_fs}` · `pearl_alu={pa_fs}`",
        "",
        "## 3. 模块化代码统计 (`crates/vinyl-widget/src`)",
        "",
        "| 文件 | 行数 | 字节数 |",
        "| :--- | :---: | :---: |",
    ]
    for r in stats:
        md.append(f"| `{r['path']}` | {r['lines']} | {r['bytes']:,} |")
    md.append(f"| **`.rs` 合计** | **{rs_lines}** | **{rs_bytes:,}** |")
    md.append(f"| **`.wgsl` 合计** | **{wgsl_lines}** | **{wgsl_bytes:,}** |")
    md.append(f"| **Release `vinyl-widget.exe`** | — | **{exe_bytes:,}** |")

    out_md = BENCH_DIR / "CUT22B_REPORT.md"
    out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\n[cut22b] DONE -> {out_md} | adaptive_30fps_pass={adaptive_30fps_pass}", flush=True)


if __name__ == "__main__":
    main()
