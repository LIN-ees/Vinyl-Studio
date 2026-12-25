"""Cut 2.2 · Stage 2A Empirical Verification & Benchmark Harness.

Reuses the exact PMC_EX2 + PDH English GPU sampling primitives from
`bench/bench1b-desktop/run_bench1b.py` (unmodified) to guarantee strict
apples-to-apples comparisons against Bench 1b (`Intel(R) UHD Graphics`, DX12).

Runs:
  1. Cold-start breakdown (3 runs @ physical 512x512, manual 4..8 MB):
     Run 1 reported separately from Runs 2 & 3 median (separating Defender/driver
     warmup from steady cold launch).
  2. Physical 512x512 A/B vs Bench 1b Scheme B:
     - `--mem-hints usage` (`wgpu::MemoryHints::MemoryUsage`)
     - `--mem-hints manual` (`wgpu::MemoryHints::Manual { 4MB..8MB }`)
  3. Daily widget size: 260x260 logical (`325x325` physical @ 1.25x DPI).

Writes `bench/cut22a_results.json` and `bench/CUT22A_REPORT.md`.
"""
from __future__ import annotations

import json
import re
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BENCH_DIR = Path(__file__).resolve().parent
B1B_DIR = BENCH_DIR / "bench1b-desktop"
sys.path.insert(0, str(B1B_DIR))

import run_bench1b as b1b  # noqa: E402

CRATE_DIR = ROOT / "crates" / "vinyl-widget"
EXE = CRATE_DIR / "target" / "release" / "vinyl-widget.exe"
KV_RE = re.compile(r"([a-z_]+)=([^\s]+)")


def parse_timing_line(line: str) -> dict[str, str | float]:
    out: dict[str, str | float] = {}
    for k, v in KV_RE.findall(line):
        if k.endswith("_ms"):
            try:
                out[k] = float(v)
                continue
            except ValueError:
                pass
        out[k] = v
    # Capture adapter name which may contain spaces (tail of STARTUP_TIMING line)
    m = re.search(r"adapter=(.+)$", line)
    if m:
        out["adapter"] = m.group(1).strip()
    return out


def run_cold_once(phys_size: int, finish: str) -> dict:
    cmd = [
        str(EXE),
        "--bench-mode",
        "--cold-only",
        "--phys-size",
        str(phys_size),
        "--finish",
        finish,
    ]
    t0 = time.perf_counter()
    out = subprocess.check_output(cmd, text=True, stderr=subprocess.STDOUT, timeout=30)
    wall_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    timing: dict[str, str | float] = {}
    host_info = ""
    for raw in out.splitlines():
        line = raw.strip()
        if line.startswith("HOST_INFO "):
            host_info = line
        elif line.startswith("STARTUP_TIMING "):
            timing = parse_timing_line(line)
    timing["wall_proc_ms"] = wall_ms
    timing["host_info"] = host_info
    return timing


def run_bench_case(label: str, phys_size: int, finish: str, spin60_s: int, spin30_s: int, idle_s: int) -> dict:
    print(f"\n[cut22a] === {label} (phys={phys_size} finish={finish}) ===", flush=True)
    cmd = [
        str(EXE),
        "--bench-mode",
        "--phys-size",
        str(phys_size),
        "--finish",
        finish,
        "--spin60",
        str(spin60_s),
        "--spin30",
        str(spin30_s),
        "--idle",
        str(idle_s),
    ]
    job = b1b.JobHandle()
    pdh_sampler = b1b.GpuPdhSampler()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    job.assign(proc.pid)

    host_info = ""
    timing: dict[str, str | float] = {}
    fps_lines: list[str] = []
    stage_samples: dict[str, list[dict]] = {}
    current_stage: str | None = None
    lock = threading.Lock()
    rebind_needed = threading.Event()

    def reader() -> None:
        nonlocal current_stage, host_info, timing
        assert proc.stdout is not None
        for raw in proc.stdout:
            line = raw.strip()
            if not line:
                continue
            print(f"  [{label}] {line}", flush=True)
            with lock:
                if line.startswith("HOST_INFO "):
                    host_info = line
                elif line.startswith("STARTUP_TIMING "):
                    timing = parse_timing_line(line)
                    rebind_needed.set()
                elif line.startswith("STAGE_START="):
                    current_stage = line.split("=", 1)[1]
                    stage_samples.setdefault(current_stage, [])
                    rebind_needed.set()
                elif line.startswith("STAGE_END="):
                    current_stage = None
                elif line.startswith("FPS:"):
                    fps_lines.append(line)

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

            tot_pws = 0
            tot_pcm = 0
            tot_ws = 0
            alive = 0
            delta_cpu = 0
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
        "phys_size": phys_size,
        "finish": finish,
        "host_info": host_info,
        "startup_timing": timing,
        "fps_lines": fps_lines,
        "stages": {k: b1b.summarize_samples(v) for k, v in stage_samples.items()},
        "pdh_init_codes": pdh_sampler.err_codes,
    }


def collect_file_stats() -> list[dict]:
    files = sorted((CRATE_DIR / "src").glob("*.rs")) + [
        CRATE_DIR / "Cargo.toml",
        CRATE_DIR / "assets" / "default_cover_prism.png",
    ]
    rows = []
    for p in files:
        if not p.exists():
            continue
        b = p.stat().st_size
        lines = None
        if p.suffix in {".rs", ".toml"}:
            lines = len(p.read_text(encoding="utf-8").splitlines())
        rows.append({"path": p.relative_to(ROOT).as_posix(), "lines": lines, "bytes": b})
    return rows


def main() -> None:
    if not EXE.exists():
        raise SystemExit(f"Release binary missing: {EXE}")

    b1b_data = json.loads((B1B_DIR / "bench1b_results.json").read_text(encoding="utf-8"))
    b1b_b = b1b_data["cases"]["B"]
    b1b_b_ff = float(b1b_b["events"]["FIRST_FRAME_MS"])

    print("[cut22a] Cold-start breakdown (3 runs @ phys 512, finish=holo, MemoryUsage)...", flush=True)
    cold_runs = []
    for idx in range(3):
        r = run_cold_once(512, "holo")
        print(f"  run {idx + 1}: {r}", flush=True)
        cold_runs.append(r)
        time.sleep(0.5)

    def med23(key: str) -> float:
        vals = [float(cold_runs[i][key]) for i in (1, 2) if key in cold_runs[i]]
        return round(float(statistics.median(vals)), 2) if vals else 0.0

    cold_summary = {
        "run1": cold_runs[0],
        "run2_3_median": {
            k: med23(k)
            for k in ("adapter_ms", "device_ms", "pipeline_ms", "bake_ms", "first_frame_ms", "wall_proc_ms")
        },
        "bench1b_b_first_frame_ms": b1b_b_ff,
    }

    res_512 = run_bench_case("512_usage_holo", 512, "holo", 20, 20, 20)
    res_325_daily = run_bench_case("325_daily_usage_holo", 325, "holo", 20, 20, 20)

    exe_bytes = EXE.stat().st_size
    cover_bytes = (CRATE_DIR / "assets" / "default_cover_prism.png").stat().st_size
    file_stats = collect_file_stats()
    rs_lines = sum(r["lines"] for r in file_stats if r["lines"] is not None and r["path"].endswith(".rs"))
    rs_bytes = sum(r["bytes"] for r in file_stats if r["path"].endswith(".rs"))

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "logical_cpus": b1b.LOGICAL_CPUS,
        "exe_bytes": exe_bytes,
        "default_cover_prism_bytes": cover_bytes,
        "rs_total_lines": rs_lines,
        "rs_total_bytes": rs_bytes,
        "file_stats": file_stats,
        "bench1b_b_ref": {
            "first_frame_ms": b1b_b_ff,
            "spin60": b1b_b["stages"]["spin60"],
            "spin30": b1b_b["stages"]["spin30"],
            "idle": b1b_b["stages"]["idle"],
        },
        "cold_start": cold_summary,
        "cases": {
            "phys512_usage": res_512,
            "daily325_usage": res_325_daily,
        },
    }
    out_json = BENCH_DIR / "cut22a_results.json"
    out_json.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    def row_b1b(stage: str) -> str:
        s = b1b_b["stages"][stage]
        fps = next((l.split(":", 3)[2] for l in b1b_b["fps_lines"] if l.startswith(f"FPS:{stage}:")), "—")
        return (
            f"| Bench 1b B (`512²`, `MemoryUsage`) | `{stage}` | **{s['priv_ws_med_mb']}** / {s['priv_ws_peak_mb']} | "
            f"{s['priv_commit_med_mb']} | {s['total_ws_med_mb']} | **{s['shr_vram_med_mb']}** | "
            f"{s['cpu_sys_avg_pct']}% ({s['cpu_core_avg_pct']}%) | {s['gpu_3d_avg_pct']}% | {fps} |"
        )

    def row_case(name: str, r: dict, stage: str) -> str:
        s = r["stages"].get(stage, {})
        if not s:
            return f"| {name} | `{stage}` | — | — | — | — | — | — | — |"
        fps = next((l.split(":", 3)[2] for l in r["fps_lines"] if l.startswith(f"FPS:{stage}:")), "—")
        return (
            f"| {name} | `{stage}` | **{s['priv_ws_med_mb']}** / {s['priv_ws_peak_mb']} | "
            f"{s['priv_commit_med_mb']} | {s['total_ws_med_mb']} | **{s['shr_vram_med_mb']}** | "
            f"{s['cpu_sys_avg_pct']}% ({s['cpu_core_avg_pct']}%) | {s['gpu_3d_avg_pct']}% | {fps} |"
        )

    r1 = cold_runs[0]
    m23 = cold_summary["run2_3_median"]
    speedup_ff = round(b1b_b_ff / m23["first_frame_ms"], 2) if m23["first_frame_ms"] > 0 else 0.0

    md = [
        "# Vinyl Studio — Cut 2.2 · Stage 2A 实证基准报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · `vinyl-widget.exe` = **`{exe_bytes:,} B` ({exe_bytes / 1_048_576:.2f} MiB)** · `default_cover_prism.png` = **`{cover_bytes:,} B`** · 逻辑 CPU：`{b1b.LOGICAL_CPUS}` · 材质：`PRISM / Holo`（裸盘 `has_plinth = 0.0` · `MemoryUsage`）",
        "",
        "## 1. 冷启动拆解（Run 1 vs Runs 2/3 中位数 · 排除 Defender/驱动预热）",
        "",
        f"- Bench 1b B 首帧基线（`enumerate_adapters`）：**`{b1b_b_ff:.2f} ms`**",
        f"- Stage 2A `request_adapter(LowPower)` + 懒编译管线（仅编译激活态）：",
        "",
        "| 轮次 | `adapter_ms` | `device_ms` | `pipeline_ms` | `bake_ms` | `first_frame_ms` | 进程墙钟 (`ms`) | 相对 Bench 1b B |",
        "| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |",
        f"| Run 1（首次） | {r1.get('adapter_ms', '—')} | {r1.get('device_ms', '—')} | {r1.get('pipeline_ms', '—')} | {r1.get('bake_ms', '—')} | **{r1.get('first_frame_ms', '—')}** | {r1.get('wall_proc_ms', '—')} | {round(b1b_b_ff / float(r1.get('first_frame_ms', 1)), 2)}× |",
        f"| Runs 2–3 中位数 | **{m23['adapter_ms']}** | **{m23['device_ms']}** | **{m23['pipeline_ms']}** | **{m23['bake_ms']}** | **{m23['first_frame_ms']}** | {m23['wall_proc_ms']} | **{speedup_ff}×** |",
        "",
        f"- 适配器：`{r1.get('adapter', '—')}` · `HOST_INFO`: `{r1.get('host_info', '—')}`",
        "",
        "## 2. 物理 `512×512` 与日常 `260×260` 逻辑 (`325×325` 物理) 同口径实测（含 `spin30`）",
        "",
        "| 方案 | 阶段 | Private WS 中位/峰值 (MB) | Private Commit (MB) | Total WS (MB) | Shared VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 实测 FPS |",
        "| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |",
        row_b1b("spin60"),
        row_case("2A (`512²`, `MemoryUsage`)", res_512, "spin60"),
        row_case("2A Daily (`260` 逻辑 / `325²`)", res_325_daily, "spin60"),
        row_b1b("spin30"),
        row_case("2A (`512²`, `MemoryUsage`)", res_512, "spin30"),
        row_case("2A Daily (`260` 逻辑 / `325²`)", res_325_daily, "spin30"),
        row_b1b("idle"),
        row_case("2A (`512²`, `MemoryUsage`)", res_512, "idle"),
        row_case("2A Daily (`260` 逻辑 / `325²`)", res_325_daily, "idle"),
        "",
        "## 3. 源码行数与体积清单 (`crates/vinyl-widget`)",
        "",
        "| 文件 | 行数 | 字节数 |",
        "| :--- | :---: | :---: |",
    ]
    for r in file_stats:
        ln = str(r["lines"]) if r["lines"] is not None else "binary"
        md.append(f"| `{r['path']}` | {ln} | {r['bytes']:,} |")
    md.append(f"| **`.rs` 合计** | **{rs_lines}** | **{rs_bytes:,}** |")
    md.append(f"| **Release `vinyl-widget.exe`** | — | **{exe_bytes:,}** |")

    out_md = BENCH_DIR / "CUT22A_REPORT.md"
    out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\n[cut22a] DONE -> {out_md}", flush=True)


if __name__ == "__main__":
    main()
