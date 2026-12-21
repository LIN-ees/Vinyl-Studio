"""Phase 0 Bench 5: OS Native WM_NCHITTEST vs 30Hz Polling Idle Wakeup Proof."""
from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
CSC_PATH = r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
SRC = HERE / "hittest_bench.cs"
EXE = HERE / "hittest_bench.exe"


def compile_bin():
    cp = subprocess.run(
        [
            CSC_PATH, "/nologo", "/optimize+", "/target:winexe",
            "/r:System.Windows.Forms.dll", "/r:System.Drawing.dll",
            f"/out:{EXE}", str(SRC),
        ],
        capture_output=True, text=True,
    )
    if cp.returncode != 0:
        raise RuntimeError(f"csc compile failed:\n{cp.stdout}\n{cp.stderr}")


def run_mode(args: list[str], out_name: str) -> dict:
    out_file = HERE / out_name
    if out_file.exists():
        out_file.unlink()
    cp = subprocess.run([str(EXE)] + args + [f"--out={out_file}"], timeout=30)
    raw = out_file.read_text(encoding="utf-8") if out_file.exists() else ""
    if out_file.exists():
        out_file.unlink()
    try:
        data = json.loads(raw) if raw else {}
    except Exception:
        raise RuntimeError(f"Invalid JSON from {EXE} {args}: {raw!r}")
    if cp.returncode != 0:
        raise RuntimeError(f"{EXE} {args} exited {cp.returncode}: {data}")
    return data


def main():
    print("[bench5] compiling hittest_bench.cs (C# 5) ...", flush=True)
    compile_bin()

    print("[bench5] running --selftest (WM_NCHITTEST geometry verification) ...", flush=True)
    selftest = run_mode(["--selftest"], "_selftest.json")
    assert selftest.get("selftest_ok") is True, f"selftest failed: {selftest}"
    print(f"  -> PASS: {selftest}", flush=True)

    print("[bench5] running --mode=poll30hz --seconds=12 ...", flush=True)
    poll = run_mode(["--mode=poll30hz", "--seconds=12"], "_poll.json")
    print(f"  -> wakeups={poll['pollWakeups']} ({poll['wakeupsPerSec']}/s) cpuDelta={poll['cpuDeltaMs']}ms", flush=True)

    print("[bench5] running --mode=nchittest --seconds=12 ...", flush=True)
    native = run_mode(["--mode=nchittest", "--seconds=12"], "_native.json")
    print(f"  -> wakeups={native['pollWakeups']} ({native['wakeupsPerSec']}/s) cpuDelta={native['cpuDeltaMs']}ms", flush=True)

    # Combine with Bench 2 paused idle result if available
    b2_path = HERE.parent / "bench2-webgl" / "bench2_results.json"
    paused_gpu_draws = None
    if b2_path.exists():
        b2 = json.loads(b2_path.read_text(encoding="utf-8"))
        for r in b2.get("results", []):
            if r.get("mode") == "opt_e_idle_paused":
                paused_gpu_draws = r.get("drawCallsPerFrame")

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "selftest": selftest,
        "poll30hz": poll,
        "nchittest": native,
        "paused_webgl_draw_calls_from_bench2": paused_gpu_draws,
        "wakeup_reduction_pct": 100.0 if (poll["pollWakeups"] > 0 and native["pollWakeups"] == 0) else 0.0,
    }
    out_json = HERE / "bench5_results.json"
    out_json.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[bench5] wrote {out_json}")


if __name__ == "__main__":
    main()
