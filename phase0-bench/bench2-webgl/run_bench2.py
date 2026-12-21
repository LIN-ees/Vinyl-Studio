"""Phase 0 Bench 2: Real Hardware WebGL2 GPU Timer-Query & Visual Parity Proof."""
from __future__ import annotations

import base64
import functools
import http.server
import io
import json
import os
import socketserver
import threading
import time
from pathlib import Path

import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
RENDERS_DIR = HERE / "renders"
CHROME_PATH = r"C:\Program Files\Google\Chrome\Application\chrome.exe"

MODES_512 = [
    "baseline_7pass_realtime",
    "opt_a_1pass_baked_live_fluid",
    "opt_b_1pass_baked_frozen_fluid",
    "opt_c_1pass_baked_glitter_holo",
    "opt_d_eco_css_compositor",
    "opt_e_idle_paused",
]
MODES_1024 = [
    "baseline_7pass_realtime",
    "opt_a_1pass_baked_live_fluid",
    "opt_b_1pass_baked_frozen_fluid",
]


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass


def start_server(directory: Path):
    handler = functools.partial(QuietHandler, directory=str(directory))
    httpd = socketserver.ThreadingTCPServer(("127.0.0.1", 0), handler)
    port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()
    return httpd, port


def decode_data_url(url: str) -> Image.Image:
    _, b64 = url.split(",", 1)
    return Image.open(io.BytesIO(base64.b64decode(b64))).convert("RGBA")


def compute_psnr_and_ssim(img_a: np.ndarray, img_b: np.ndarray) -> tuple[float, float]:
    a = img_a.astype(np.float64)
    b = img_b.astype(np.float64)
    mse = float(np.mean((a - b) ** 2))
    psnr = 99.99 if mse == 0.0 else float(10.0 * np.log10((255.0 ** 2) / mse))

    # Simplified luminance+alpha global/block SSIM (8x8 blocks) on RGBA
    lum_a = 0.299 * a[..., 0] + 0.587 * a[..., 1] + 0.114 * a[..., 2]
    lum_b = 0.299 * b[..., 0] + 0.587 * b[..., 1] + 0.114 * b[..., 2]
    c1 = (0.01 * 255.0) ** 2
    c2 = (0.03 * 255.0) ** 2
    h, w = lum_a.shape
    bh, bw = h // 8, w // 8
    ba = lum_a[: bh * 8, : bw * 8].reshape(bh, 8, bw, 8).transpose(0, 2, 1, 3).reshape(-1, 64)
    bb = lum_b[: bh * 8, : bw * 8].reshape(bh, 8, bw, 8).transpose(0, 2, 1, 3).reshape(-1, 64)
    mu_a = ba.mean(axis=1)
    mu_b = bb.mean(axis=1)
    va = ((ba - mu_a[:, None]) ** 2).mean(axis=1)
    vb = ((bb - mu_b[:, None]) ** 2).mean(axis=1)
    cov = ((ba - mu_a[:, None]) * (bb - mu_b[:, None])).mean(axis=1)
    ssim_map = ((2 * mu_a * mu_b + c1) * (2 * cov + c2)) / ((mu_a ** 2 + mu_b ** 2 + c1) * (va + vb + c2))
    return round(psnr, 2), round(float(ssim_map.mean()), 4)


def main():
    RENDERS_DIR.mkdir(parents=True, exist_ok=True)
    httpd, port = start_server(HERE)
    url = f"http://127.0.0.1:{port}/vinyl_bench.html"
    results = []
    parity = {}

    try:
        with sync_playwright() as p:
            browser = p.chromium.launch(
                executable_path=CHROME_PATH,
                headless=True,
                args=[
                    "--use-gl=angle",
                    "--use-angle=d3d11",
                    "--enable-webgl",
                    "--ignore-gpu-blocklist",
                ],
            )
            page = browser.new_page(viewport={"width": 1100, "height": 1100})
            page.goto(url, wait_until="load")
            page.wait_for_function("window.__benchReady === true", timeout=15000)

            for size, modes in [(512, MODES_512), (1024, MODES_1024)]:
                for mode in modes:
                    print(f"[bench2] running size={size} mode={mode} ...", flush=True)
                    r = page.evaluate(
                        "([m, s]) => window.__runBenchmark(m, s, 30, 300)",
                        [mode, size],
                    )
                    results.append(r)
                    print(
                        f"  -> draws={r['drawCallsPerFrame']} bake={r['bakeMs']}ms "
                        f"gpuMean={r['gpuUsMean']}us p99={r['gpuUsP99']}us "
                        f"validQ={r['validQueries']} disjoint={r['disjointCount']}",
                        flush=True,
                    )

            # Capture deterministic parity renders at 512x512
            captures = {
                "baseline_7pass.png": "baseline_7pass_realtime",
                "opt_a_baked_fluid.png": "opt_a_1pass_baked_live_fluid",
                "opt_c_glitter_holo.png": "opt_c_1pass_baked_glitter_holo",
            }
            imgs = {}
            for fname, mode in captures.items():
                data_url = page.evaluate("m => window.__captureStaticFrame(m, 512)", mode)
                img = decode_data_url(data_url)
                out_path = RENDERS_DIR / fname
                img.save(out_path)
                imgs[fname] = np.array(img)
                print(f"[bench2] saved {out_path}", flush=True)

            browser.close()
    finally:
        httpd.shutdown()

    base_arr = imgs["baseline_7pass.png"]
    opt_arr = imgs["opt_a_baked_fluid.png"]
    psnr, ssim = compute_psnr_and_ssim(base_arr, opt_arr)
    corners_alpha_base = [
        int(base_arr[0, 0, 3]), int(base_arr[0, -1, 3]),
        int(base_arr[-1, 0, 3]), int(base_arr[-1, -1, 3]),
    ]
    corners_alpha_opt = [
        int(opt_arr[0, 0, 3]), int(opt_arr[0, -1, 3]),
        int(opt_arr[-1, 0, 3]), int(opt_arr[-1, -1, 3]),
    ]
    center_rgb_base = [int(x) for x in base_arr[256, 150, :3]]
    center_rgb_opt = [int(x) for x in opt_arr[256, 150, :3]]

    parity = {
        "baseline_vs_opt_a_psnr_db": psnr,
        "baseline_vs_opt_a_ssim": ssim,
        "corners_alpha_baseline": corners_alpha_base,
        "corners_alpha_opt_a": corners_alpha_opt,
        "disc_sample_rgb_baseline": center_rgb_base,
        "disc_sample_rgb_opt_a": center_rgb_opt,
        "transparent_corners_ok": all(a == 0 for a in corners_alpha_base + corners_alpha_opt),
        "non_blank_disc_ok": sum(center_rgb_base) > 30 and sum(center_rgb_opt) > 30,
    }

    # Check speedup ratios
    by_key = {(r["size"], r["mode"]): r for r in results}
    speedups = {}
    for sz in (512, 1024):
        b = by_key[(sz, "baseline_7pass_realtime")]["gpuUsMean"]
        a = by_key[(sz, "opt_a_1pass_baked_live_fluid")]["gpuUsMean"]
        bf = by_key[(sz, "opt_b_1pass_baked_frozen_fluid")]["gpuUsMean"]
        speedups[f"{sz}_opt_a_vs_baseline"] = round(b / a, 2) if a > 0 else 0.0
        speedups[f"{sz}_opt_b_vs_baseline"] = round(b / bf, 2) if bf > 0 else 0.0

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "renderer": results[0]["renderer"] if results else "unknown",
        "vendor": results[0]["vendor"] if results else "unknown",
        "has_timer_query": results[0]["hasTimerQuery"] if results else False,
        "results": results,
        "speedups": speedups,
        "visual_parity": parity,
        "renders_dir": str(RENDERS_DIR),
    }
    out_json = HERE / "bench2_results.json"
    out_json.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[bench2] parity: PSNR={psnr} dB, SSIM={ssim}, corners_ok={parity['transparent_corners_ok']}")
    print(f"[bench2] speedups: {speedups}")
    print(f"[bench2] wrote {out_json}")


if __name__ == "__main__":
    main()
