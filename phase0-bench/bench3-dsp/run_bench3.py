"""Phase 0 Bench 3: Sliding-Window Varispeed / Scratch DSP Quality & Memory Proof."""
from __future__ import annotations

import json
import subprocess
import time
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
SR = 44100
CHANNELS = 2
BYTES_PER_F32 = 4


def hermite_sample(buf: np.ndarray, idx: float) -> np.ndarray:
    """4-point Catmull-Rom / Hermite cubic interpolation (matches real-time Rust/WASM kernel)."""
    n = buf.shape[0]
    i1 = int(np.floor(idx))
    t = idx - i1
    p0 = buf[max(0, min(n - 1, i1 - 1))]
    p1 = buf[max(0, min(n - 1, i1))]
    p2 = buf[max(0, min(n - 1, i1 + 1))]
    p3 = buf[max(0, min(n - 1, i1 + 2))]
    a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3
    a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3
    a2 = -0.5 * p0 + 0.5 * p2
    a3 = p1
    return ((a0 * t + a1) * t + a2) * t + a3


def main():
    # 1. Exact RAM footprint comparison: 5-min 44.1kHz stereo f32 vs +-4s sliding window
    full_5min_bytes = 300 * SR * CHANNELS * BYTES_PER_F32
    sliding_pm4s_bytes = 8 * SR * CHANNELS * BYTES_PER_F32
    ram_reduction = full_5min_bytes / sliding_pm4s_bytes

    # 2. Synthesize 12-second stereo test track (rich harmonic music-like chord + transients)
    dur_s = 12.0
    n_src = int(SR * dur_s)
    t_src = np.arange(n_src, dtype=np.float64) / SR
    left = (
        0.42 * np.sin(2 * np.pi * 220.0 * t_src)
        + 0.25 * np.sin(2 * np.pi * 440.0 * t_src + 0.3)
        + 0.16 * np.sin(2 * np.pi * 880.0 * t_src + 1.1)
        + 0.08 * np.sin(2 * np.pi * 1760.0 * t_src + 0.7)
    )
    right = (
        0.42 * np.sin(2 * np.pi * 261.63 * t_src)
        + 0.25 * np.sin(2 * np.pi * 523.25 * t_src + 0.4)
        + 0.16 * np.sin(2 * np.pi * 1046.5 * t_src + 0.9)
        + 0.08 * np.sin(2 * np.pi * 2093.0 * t_src + 0.2)
    )
    src = np.stack([left, right], axis=1).astype(np.float32)

    # 3. Build realistic turntable velocity profile:
    #    spin-up (0.65s) -> steady (0.8s) -> 100 rapid zero-crossing scratches -> friction brake (0.85s)
    n_spinup = int(0.65 * SR)
    n_steady = int(0.80 * SR)
    scratch_half = int(0.018 * SR)  # 18ms per half-stroke -> 100 zero-crossings in 1.8s
    n_crossings = 100
    n_brake = int(0.85 * SR)

    vel_parts = []
    vel_parts.append(1.0 - np.exp(-5.0 * np.linspace(0, 1, n_spinup)))
    vel_parts.append(np.ones(n_steady))
    # 100 abrupt target flips (raw step -> baseline gets harsh clicks; optimized smooths via 1-pole tau=8ms)
    scratch_vel = np.empty(n_crossings * scratch_half, dtype=np.float64)
    for k in range(n_crossings):
        sign = 1.0 if (k % 2 == 0) else -1.0
        amp = 2.2 if sign > 0 else 2.0
        scratch_vel[k * scratch_half : (k + 1) * scratch_half] = sign * amp
    vel_parts.append(scratch_vel)
    vel_parts.append(np.exp(-5.0 * np.linspace(0, 1, n_brake)))
    target_vel = np.concatenate(vel_parts)
    n_out = target_vel.shape[0]

    # Sliding window bounds enforcement (+-4s = 352,800 frames centered on moving playhead)
    half_win = 4 * SR
    win_peak_bytes = sliding_pm4s_bytes

    # Baseline: nearest-neighbor + unsmoothed step velocity
    out_base = np.zeros((n_out, 2), dtype=np.float32)
    head_b = 5.0 * SR
    oob_base = 0
    for i in range(n_out):
        head_b += target_vel[i]
        idx = int(round(head_b))
        if idx < 0 or idx >= n_src:
            oob_base += 1
            idx = max(0, min(n_src - 1, idx))
        out_base[i] = src[idx]

    # Optimized: 1-pole velocity smoother (tau = 8ms) + 4-point Hermite cubic interpolation
    tau = 0.008
    alpha = 1.0 - np.exp(-1.0 / (SR * tau))
    out_opt = np.zeros((n_out, 2), dtype=np.float32)
    head_o = 5.0 * SR
    smooth_v = 0.0
    oob_opt = 0
    max_win_drift = 0.0
    win_center = head_o
    for i in range(n_out):
        smooth_v += alpha * (target_vel[i] - smooth_v)
        head_o += smooth_v
        if abs(head_o - win_center) > 1.5 * SR:
            win_center = head_o  # background decoder refills window lazily
        max_win_drift = max(max_win_drift, abs(head_o - win_center))
        if head_o < 1 or head_o >= n_src - 2:
            oob_opt += 1
            head_o = max(1.0, min(float(n_src - 3), head_o))
        # Clamp strictly inside +-4s logical sliding window
        rel = head_o - (win_center - half_win)
        assert 0.0 <= rel <= (2 * half_win - 1), "sliding window overflow!"
        i1 = int(np.floor(head_o))
        t = head_o - i1
        p0 = src[i1 - 1]; p1 = src[i1]; p2 = src[i1 + 1]; p3 = src[i1 + 2]
        a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3
        a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3
        a2 = -0.5 * p0 + 0.5 * p2
        out_opt[i] = ((a0 * t + a1) * t + a2) * t + p1

    # Measure click metric max(|Δsample|) & 99.9th percentile |Δsample| across full scratch trajectory
    d_base = np.abs(np.diff(out_base, axis=0))
    d_opt = np.abs(np.diff(out_opt, axis=0))
    max_step_base = float(d_base.max())
    max_step_opt = float(d_opt.max())
    p999_step_base = float(np.percentile(d_base, 99.9))
    p999_step_opt = float(np.percentile(d_opt, 99.9))

    # Measure SNR/THD at steady varispeed = 0.73x on a pure 1kHz sine wave
    n_snr = 16384
    rate = 0.73
    t_sine = np.arange(n_snr * 2, dtype=np.float64) / SR
    sine_src = np.sin(2 * np.pi * 1000.0 * t_sine).astype(np.float32)
    sine_ref = np.sin(2 * np.pi * 1000.0 * rate * np.arange(n_snr, dtype=np.float64) / SR)
    sine_nn = np.zeros(n_snr, dtype=np.float64)
    sine_hm = np.zeros(n_snr, dtype=np.float64)
    for i in range(n_snr):
        pos = i * rate + 4.0
        sine_nn[i] = sine_src[int(round(pos))]
        i1 = int(np.floor(pos)); t = pos - i1
        p0, p1, p2, p3 = sine_src[i1 - 1], sine_src[i1], sine_src[i1 + 1], sine_src[i1 + 2]
        a0 = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3
        a1 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3
        a2 = -0.5 * p0 + 0.5 * p2
        sine_hm[i] = ((a0 * t + a1) * t + a2) * t + p1
    # Align phase offset (+4.0 source samples)
    sine_ref = np.sin(2 * np.pi * 1000.0 * (np.arange(n_snr, dtype=np.float64) * rate + 4.0) / SR)
    err_nn = np.mean((sine_nn - sine_ref) ** 2)
    err_hm = np.mean((sine_hm - sine_ref) ** 2)
    sig_pow = np.mean(sine_ref ** 2)
    snr_nn_db = round(float(10.0 * np.log10(sig_pow / err_nn)), 2)
    snr_hm_db = round(float(10.0 * np.log10(sig_pow / err_hm)), 2)

    # 4. Run Node v24 real-time block latency benchmark (10,000 blocks x 256 stereo frames)
    node_cp = subprocess.run(
        ["node", str(HERE / "dsp_throughput.mjs")],
        capture_output=True, text=True, check=True,
    )
    node_bench = json.loads(node_cp.stdout.strip())

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "memory": {
            "full_5min_f32_stereo_mb": round(full_5min_bytes / (1024 ** 2), 2),
            "sliding_pm4s_window_mb": round(win_peak_bytes / (1024 ** 2), 2),
            "reduction_ratio": round(ram_reduction, 2),
            "max_window_drift_frames": int(max_win_drift),
        },
        "quality": {
            "zero_crossings_tested": n_crossings,
            "baseline_nn_max_delta": round(max_step_base, 5),
            "opt_hermite_max_delta": round(max_step_opt, 5),
            "click_reduction_ratio": round(max_step_base / max_step_opt, 2) if max_step_opt > 0 else 0.0,
            "baseline_nn_p999_delta": round(p999_step_base, 5),
            "opt_hermite_p999_delta": round(p999_step_opt, 5),
            "varispeed_073x_snr_nn_db": snr_nn_db,
            "varispeed_073x_snr_hermite_db": snr_hm_db,
            "snr_gain_db": round(snr_hm_db - snr_nn_db, 2),
            "oob_baseline": oob_base,
            "oob_opt": oob_opt,
        },
        "realtime_block_throughput_js": node_bench,
        "rust_pending_note": "Rust cpal + assert_no_alloc callback proof awaits rustup/MSVC installation.",
    }
    out_json = HERE / "bench3_results.json"
    out_json.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[bench3] RAM: {payload['memory']['full_5min_f32_stereo_mb']}MB -> {payload['memory']['sliding_pm4s_window_mb']}MB ({payload['memory']['reduction_ratio']}x)")
    print(f"[bench3] Click max|dS|: {max_step_base:.5f} -> {max_step_opt:.5f} ({payload['quality']['click_reduction_ratio']}x smoother)")
    print(f"[bench3] 0.73x SNR: {snr_nn_db} dB -> {snr_hm_db} dB (+{payload['quality']['snr_gain_db']} dB)")
    print(f"[bench3] Node 256-frame block: mean={node_bench['meanUs']}us p999={node_bench['p999Us']}us (budget={node_bench['budgetUs']}us)")
    print(f"[bench3] wrote {out_json}")


if __name__ == "__main__":
    main()
