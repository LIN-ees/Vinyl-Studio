"""Phase 0 Empirical Benchmark Suite Orchestrator & Report Generator."""
from __future__ import annotations

import argparse
import json
import platform
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def file_stats(root: Path) -> list[dict]:
    rows = []
    exts = {".py", ".html", ".cs", ".mjs", ".js", ".ts"}
    for p in sorted(root.rglob("*")):
        if not p.is_file() or p.suffix not in exts:
            continue
        if "_tmp_" in str(p):
            continue
        raw = p.read_bytes()
        lines = raw.decode("utf-8", errors="ignore").count("\n") + 1
        rows.append({
            "path": str(p.relative_to(root)).replace("\\", "/"),
            "lines": lines,
            "bytes": len(raw),
            "abs_url": "file:///" + str(p).replace("\\", "/"),
        })
    return rows


def run_step(rel_script: str, cwd: Path):
    print(f"\n{'=' * 72}\nRUNNING: {rel_script}\n{'=' * 72}", flush=True)
    cp = subprocess.run([sys.executable, str(cwd / rel_script)], cwd=str(cwd))
    if cp.returncode != 0:
        raise RuntimeError(f"{rel_script} exited with code {cp.returncode}")


def get_hw_fingerprint() -> dict:
    ps = (
        "$cpu = (Get-ItemProperty 'HKLM:\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0').ProcessorNameString; "
        "$gpus = Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\000*' "
        "| Where-Object { $_.DriverDesc } | ForEach-Object { $_.DriverDesc + ' (' + $_.DriverVersion + ')' }; "
        "$wv2 = (Get-ItemProperty 'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}').pv; "
        "[PSCustomObject]@{cpu=$cpu; gpus=@($gpus); webview2=$wv2} | ConvertTo-Json -Compress"
    )
    hw = {}
    try:
        cp = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True, timeout=15)
        if cp.returncode == 0 and cp.stdout.strip():
            hw = json.loads(cp.stdout.strip())
    except Exception:
        pass
    node_v = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip()
    return {
        "os": platform.platform(),
        "python": platform.python_version(),
        "node": node_v,
        "cpu": hw.get("cpu", "unknown"),
        "gpus": hw.get("gpus", []),
        "webview2_runtime": hw.get("webview2", "unknown"),
        "rust_toolchain": "NOT_INSTALLED (rustc/cargo/MSVC missing)",
    }


def generate_markdown(agg: dict, out_path: Path):
    hw = agg["environment"]
    b1 = agg["bench1_memory"]
    b2 = agg["bench2_webgl"]
    b3 = agg["bench3_dsp"]
    b4 = agg["bench4_library"]
    b5 = agg["bench5_idle_hittest"]
    files = agg["source_files"]

    def url(p: str) -> str:
        return "file:///" + str(p).replace("\\", "/")

    lines = []
    lines.append("# Vinyl Studio — Phase 0 实证基准测试报告（Empirical Proof）")
    lines.append("")
    lines.append(f"> 生成时间：`{agg['timestamp']}` · 测试目录：[phase0-bench]({url(str(HERE))})")
    lines.append("")
    lines.append("## 1. 实测硬件与工具链指纹")
    lines.append("")
    lines.append("| 项 | 实测值 |")
    lines.append("| :--- | :--- |")
    lines.append(f"| 操作系统 | `{hw['os']}` |")
    lines.append(f"| CPU | `{hw['cpu']}` |")
    lines.append(f"| GPU | `{', '.join(hw['gpus'])}` |")
    lines.append(f"| WebGL2 实际渲染器 | `{b2['renderer']}`（`EXT_disjoint_timer_query_webgl2 = {b2['has_timer_query']}`） |")
    lines.append(f"| WebView2 Runtime | `{hw['webview2_runtime']}` |")
    lines.append(f"| Node / Python | `{hw['node']}` / `Python {hw['python']}` |")
    lines.append(f"| Rust / MSVC | `{hw['rust_toolchain']}` |")
    lines.append("")

    # Bench 1
    lines.append("## 2. Bench 1：挂件常驻进程树内存基线（核心架构决策闸门）")
    lines.append("")
    lines.append("| 配置方案 | 进程数（中位） | WorkingSet 中位 / 峰值 (MB) | Private Commit 中位 / 峰值 (MB) | 状态 |")
    lines.append("| :--- | :---: | :---: | :---: | :---: |")
    for c in b1["cases"]:
        st = "OK" if c["ok"] else f"FAIL: {c.get('error','')}"
        lines.append(
            f"| {c['name']} | {c['procCountMedian']} | {c['wsMbMedian']} / {c['wsMbPeak']} | "
            f"{c['privMbMedian']} / {c['privMbPeak']} | {st} |"
        )
    lines.append("")
    lines.append(f"**闸门阈值**：`(A2)` WorkingSet 中位数 `<= {b1['gate_threshold_ws_mb']} MB`。")
    lines.append(f"**实测结论**：`{b1['verdict']}`（`(A2)` vs 原生 Win32 分层窗内存比：**`{b1['a2_vs_native_ws_ratio']}×`**）。")
    lines.append(f"> 说明：{b1['note']}")
    lines.append("")

    # Bench 2
    lines.append("## 3. Bench 2：WebGL2 真实硬件 GPU 耗时与画质一致性证明")
    lines.append("")
    lines.append("| 分辨率 | 渲染模式 | Draw Calls/帧 | 烘焙耗时 (ms) | GPU 均值 (µs) | GPU P95 (µs) | GPU P99 (µs) | 有效查询 / Disjoint |")
    lines.append("| :---: | :--- | :---: | :---: | :---: | :---: | :---: | :---: |")
    for r in b2["results"]:
        lines.append(
            f"| {r['size']}×{r['size']} | `{r['mode']}` | {r['drawCallsPerFrame']} | {r['bakeMs']} | "
            f"{r['gpuUsMean']} | {r['gpuUsP95']} | {r['gpuUsP99']} | {r['validQueries']} / {r['disjointCount']} |"
        )
    lines.append("")
    lines.append(
        f"- **实测 GPU 加速比**："
        f"512×512 `opt_a` = **`{b2['speedups']['512_opt_a_vs_baseline']}×`**、"
        f"`opt_b`（液体冻结）= **`{b2['speedups']['512_opt_b_vs_baseline']}×`**；"
        f"1024×1024 `opt_a` = **`{b2['speedups']['1024_opt_a_vs_baseline']}×`**、"
        f"`opt_b` = **`{b2['speedups']['1024_opt_b_vs_baseline']}×`**。"
    )
    vp = b2["visual_parity"]
    lines.append(
        f"- **画质一致性（`baseline_7pass` vs `opt_a_baked_fluid`）**："
        f"PSNR = **`{vp['baseline_vs_opt_a_psnr_db']} dB`**，SSIM = **`{vp['baseline_vs_opt_a_ssim']}`**，"
        f"四角透明 Alpha 检查 = **`{vp['transparent_corners_ok']}`**，盘面非空检查 = **`{vp['non_blank_disc_ok']}`**。"
    )
    rdir = Path(b2["renders_dir"])
    lines.append(
        f"- **渲染产物**："
        f"[baseline_7pass.png]({url(str(rdir / 'baseline_7pass.png'))}) · "
        f"[opt_a_baked_fluid.png]({url(str(rdir / 'opt_a_baked_fluid.png'))}) · "
        f"[opt_c_glitter_holo.png]({url(str(rdir / 'opt_c_glitter_holo.png'))})"
    )
    lines.append("")

    # Bench 3
    lines.append("## 4. Bench 3：滑窗搓盘 DSP 内存、音质与实时吞吐证明")
    lines.append("")
    m3, q3, n3 = b3["memory"], b3["quality"], b3["realtime_block_throughput_js"]
    lines.append("| 指标 | 基线（全曲/最近邻） | 优化（±4s 滑窗/4点 Hermite） | 倍率 / 增益 |")
    lines.append("| :--- | :---: | :---: | :---: |")
    lines.append(f"| 音频缓存内存（5 分钟无损/PCM） | {m3['full_5min_f32_stereo_mb']} MiB | {m3['sliding_pm4s_window_mb']} MiB | **`{m3['reduction_ratio']}×` 更省** |")
    lines.append(f"| 100 次极速正/反向搓盘 `max(\\|ΔS\\|)` | {q3['baseline_nn_max_delta']} | {q3['opt_hermite_max_delta']} | **`{q3['click_reduction_ratio']}×` 更平滑** |")
    lines.append(f"| 0.73× 变速重采样 SNR（1 kHz 正弦） | {q3['varispeed_073x_snr_nn_db']} dB | {q3['varispeed_073x_snr_hermite_db']} dB | **`+{q3['snr_gain_db']} dB`** |")
    lines.append(
        f"| 256 帧立体声块耗时（Node v24 / 10,000 块） | — | 均值 `{n3['meanUs']} µs` / P99.9 `{n3['p999Us']} µs`（预算 `{n3['budgetUs']} µs`） | **`{n3['realtimeHeadroomX']}×` 实时余量** |"
    )
    lines.append(f"> 实时循环堆内存变化：`{n3['heapDeltaBytes']} bytes`。{b3['rust_pending_note']}")
    lines.append("")

    # Bench 4
    lines.append("## 5. Bench 4：本地曲库冷/热扫描加速证明（500 专辑 / 5,000 首 / 含真实 300×300 内嵌封面）")
    lines.append("")
    lines.append(f"| 扫描模式 | 耗时 | 图像解码/OKLab 次数 | 专辑 / 曲目数 | 相对朴素冷扫加速比 |")
    lines.append("| :--- | :---: | :---: | :---: | :---: |")
    lines.append(
        f"| 基线（串行逐首解码 + autocommit） | {b4['baseline']['elapsed_s']} s | {b4['baseline']['image_decodes']} | "
        f"{b4['baseline']['albums']} / {b4['baseline']['tracks']} | `1.0×` |"
    )
    lines.append(
        f"| 优化冷扫（按专辑 + BLAKE2b 去重 + 并行 + WAL 批事务） | **{b4['optimized_cold']['elapsed_s']} s** | "
        f"**{b4['optimized_cold']['image_decodes']}** | {b4['optimized_cold']['albums']} / {b4['optimized_cold']['tracks']} | "
        f"**`{b4['speedups']['cold_scan_speedup_x']}×`** |"
    )
    lines.append(
        f"| 热启动增量扫描（改 3 个文件验证检出） | **{b4['hot_incremental']['elapsed_ms']} ms** | 0 | "
        f"检出 `{b4['hot_incremental']['mutated_detected']}/{b4['hot_incremental']['expected_mutated']}` | "
        f"**`{b4['speedups']['hot_vs_baseline_cold_x']}×`** |"
    )
    lines.append(f"> 图像解码削减倍率：**`{b4['speedups']['image_decode_reduction_x']}×`**；全部断言通过：`{b4['assertions_passed']}`。")
    lines.append("")

    # Bench 5
    lines.append("## 6. Bench 5：OS 原生 `WM_NCHITTEST` vs 30Hz 轮询空闲唤醒证明")
    lines.append("")
    lines.append("| 模式 | 采样时长 (s) | 定时器唤醒次数 | 唤醒频率 (Hz) | CPU 时间增量 (ms) | WorkingSet (MB) |")
    lines.append("| :--- | :---: | :---: | :---: | :---: | :---: |")
    for row in [b5["poll30hz"], b5["nchittest"]]:
        lines.append(
            f"| `{row['mode']}` | {row['elapsedSec']} | **{row['pollWakeups']}** | **{row['wakeupsPerSec']}** | "
            f"{row['cpuDeltaMs']} | {row['workingSetMb']} |"
        )
    lines.append(
        f"- **几何命中自测（`--selftest`）**：`{b5['selftest']}`\n"
        f"- **定时器唤醒削减**：**`{b5['wakeup_reduction_pct']}%`**（结合 Bench 2 `opt_e_idle_paused`：`{b5['paused_webgl_draw_calls_from_bench2']}` Draw Calls/帧）"
    )
    lines.append("")

    # Source files
    lines.append("## 7. 基准套件源码体积清单")
    lines.append("")
    lines.append("| 文件 | 行数 | 字节 |")
    lines.append("| :--- | :---: | :---: |")
    tot_lines = tot_bytes = 0
    for f in files:
        tot_lines += f["lines"]
        tot_bytes += f["bytes"]
        lines.append(f"| [{f['path']}]({f['abs_url']}) | {f['lines']} | {f['bytes']} |")
    lines.append(f"| **合计** | **{tot_lines}** | **{tot_bytes}** |")
    lines.append("")

    lines.append("## 8. 待补测项（需安装 Rust / MSVC 工具链）")
    lines.append("")
    lines.append("- Tauri v2 正式打包进程树常驻 RSS 与启动时间。")
    lines.append("- 原生 `winit + wgpu` 透明圆形黑胶挂件实测内存（本报告用原生 Win32 `UpdateLayeredWindow` 验证了零 Chromium 下界）。")
    lines.append("- Rust `cpal` 实时回调 `criterion` P99.9 与 `assert_no_alloc` 零堆分配验证。")
    lines.append("")
    out_path.write_text("\n".join(lines), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--report-only", action="store_true", help="Aggregate existing bench*_results.json without re-running.")
    args = parser.parse_args()

    if not args.report_only:
        run_step("bench2-webgl/run_bench2.py", HERE)
        run_step("bench1-memory/run_bench1.py", HERE)
        run_step("bench3-dsp/run_bench3.py", HERE)
        run_step("bench4-library/run_bench4.py", HERE)
        run_step("bench5-idle-hittest/run_bench5.py", HERE)

    agg = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "environment": get_hw_fingerprint(),
        "bench1_memory": json.loads((HERE / "bench1-memory" / "bench1_results.json").read_text(encoding="utf-8")),
        "bench2_webgl": json.loads((HERE / "bench2-webgl" / "bench2_results.json").read_text(encoding="utf-8")),
        "bench3_dsp": json.loads((HERE / "bench3-dsp" / "bench3_results.json").read_text(encoding="utf-8")),
        "bench4_library": json.loads((HERE / "bench4-library" / "bench4_results.json").read_text(encoding="utf-8")),
        "bench5_idle_hittest": json.loads((HERE / "bench5-idle-hittest" / "bench5_results.json").read_text(encoding="utf-8")),
        "source_files": file_stats(HERE),
    }
    res_json = HERE / "results.json"
    res_json.write_text(json.dumps(agg, indent=2), encoding="utf-8")
    md_path = HERE / "PHASE0_REPORT.md"
    generate_markdown(agg, md_path)
    print(f"\n[run_all] wrote {res_json}")
    print(f"[run_all] wrote {md_path}")


if __name__ == "__main__":
    main()
