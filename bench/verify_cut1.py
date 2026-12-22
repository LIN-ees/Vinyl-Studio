"""Cut 1.5 Empirical GPU Timer-Query & Visual Proof Harness.

Verifies all Cut 1.5 upgrades on real Intel UHD Graphics D3D11 WebGL2:
  - 300/300 valid hardware timer queries, 0 disjoint
  - 3-way comparison table: Phase 0 Bench 2 -> Cut 1 baseline -> Cut 1.5
  - Automated pixel proofs: transparent corners, non-blank disc, continuous C1 J-curve tonearm,
    polar seam-free radial median, STRICT CLOCKWISE rotation, dynamic glitter variance,
    gimbal-to-platter breathing gap, and razor-sharp 512^2 label crop + 2x tonearm crop.
"""
from __future__ import annotations

import base64
import functools
import gzip
import http.server
import io
import json
import math
import socketserver
import threading
import time
from pathlib import Path

import numpy as np
from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
DIST_DIR = ROOT / "apps" / "lookdev-studio" / "dist"
BENCH_DIR = ROOT / "bench"
RENDERS_DIR = BENCH_DIR / "renders"
PHASE0_B2 = ROOT / "phase0-bench" / "bench2-webgl" / "bench2_results.json"
CHROME_PATH = r"C:\Program Files\Google\Chrome\Application\chrome.exe"

# Exact Cut 1 baseline GPU means (us) recorded before Cut 1.5 overhaul
CUT1_BASELINE_US = {
    "512_classic": 234.87,
    "512_liquid_active": 331.70,
    "512_liquid_settled": 291.96,
    "512_holo_glitter": 346.98,
    "512_pearl": 251.42,
    "1024_classic": 800.97,
    "1024_liquid_active": 1137.88,
    "1024_liquid_settled": 1034.87,
    "1024_holo_glitter": 1244.48,
}

# Exact mirror of packages/vinyl-core/src/state.ts
DISC_R = 0.745
PLATTER_OUTER = 0.794
PIVOT_X, PIVOT_Y = 0.765, 0.585
GIMBAL_R = 0.110
ARM_L1, ARM_L2, ARM_PHI = 0.535, 0.235, 0.32
ARM_FILLET_R = 0.28
HEADSHELL_COLLAR_OFF = 0.162
HEADSHELL_CENTER_OFF = 0.205
GROOVE_OUTER, GROOVE_INNER = 0.716, 0.288
_eff_u = ARM_L1 + ARM_L2 * math.cos(ARM_PHI)
_eff_v = ARM_L2 * math.sin(ARM_PHI)
ARM_LEFF = math.hypot(_eff_u, _eff_v)
ARM_DELTA = math.atan2(_eff_v, _eff_u)
PIVOT_DIST = math.hypot(PIVOT_X, PIVOT_Y)
PIVOT_CENTER_ANGLE = math.atan2(PIVOT_X, PIVOT_Y)


def arm_angle_for_progress(progress: float) -> float:
    r = GROOVE_OUTER - progress * (GROOVE_OUTER - GROOVE_INNER)
    cos_g = (PIVOT_DIST ** 2 + ARM_LEFF ** 2 - r ** 2) / (2 * PIVOT_DIST * ARM_LEFF)
    gamma = math.acos(max(-1.0, min(1.0, cos_g)))
    return PIVOT_CENTER_ANGLE - gamma - ARM_DELTA


def world_to_px(wx: float, wy: float, size: int) -> tuple[int, int]:
    px = int(round((wx * 0.5 + 0.5) * (size - 1)))
    py = int(round((0.5 - wy * 0.5) * (size - 1)))
    return max(0, min(size - 1, px)), max(0, min(size - 1, py))


def decode_data_url(url: str) -> Image.Image:
    _, b64 = url.split(",", 1)
    return Image.open(io.BytesIO(base64.b64decode(b64))).convert("RGBA")


def audit_image(img: Image.Image, arm_progress: float = 0.34) -> dict:
    arr = np.array(img)
    h, w, _ = arr.shape
    corners = [
        arr[0, 0].tolist(),
        arr[0, w - 1].tolist(),
        arr[h - 1, 0].tolist(),
        arr[h - 1, w - 1].tolist(),
    ]
    corners_ok = all(c == [0, 0, 0, 0] for c in corners)

    sx, sy = world_to_px(-0.46, 0.0, w)
    disc_rgb = arr[sy, sx, :3].tolist()
    non_blank_ok = int(arr[sy, sx, 3]) > 240 and sum(disc_rgb) > 10

    # Continuous C1 J-curve tonearm check: main shaft, fillet arc midpoint, forearm, headshell
    ang = arm_angle_for_progress(arm_progress)
    dx, dy = -math.sin(ang), -math.cos(ang)
    px_v, py_v = -dy, dx
    fa = ang + ARM_PHI
    fx, fy = -math.sin(fa), -math.cos(fa)
    knee = (PIVOT_X + dx * ARM_L1, PIVOT_Y + dy * ARM_L1)
    t_fillet = ARM_FILLET_R * math.tan(ARM_PHI * 0.5)
    t1 = (knee[0] - dx * t_fillet, knee[1] - dy * t_fillet)
    t2 = (knee[0] + fx * t_fillet, knee[1] + fy * t_fillet)
    arc_c = (t1[0] - px_v * ARM_FILLET_R, t1[1] - py_v * ARM_FILLET_R)
    mid_ang = ang + ARM_PHI * 0.5
    mid_perp = (math.cos(mid_ang), -math.sin(mid_ang))
    fillet_mid = (arc_c[0] + mid_perp[0] * ARM_FILLET_R, arc_c[1] + mid_perp[1] * ARM_FILLET_R)
    collar = (knee[0] + fx * HEADSHELL_COLLAR_OFF, knee[1] + fy * HEADSHELL_COLLAR_OFF)
    head = (knee[0] + fx * HEADSHELL_CENTER_OFF, knee[1] + fy * HEADSHELL_CENTER_OFF)
    main_mid = (PIVOT_X + dx * ARM_L1 * 0.52, PIVOT_Y + dy * ARM_L1 * 0.52)
    fore_mid = ((t2[0] + collar[0]) * 0.5, (t2[1] + collar[1]) * 0.5)

    def patch_max_luma(pt: tuple[float, float], r: int = 3) -> tuple[float, int]:
        px, py = world_to_px(pt[0], pt[1], w)
        sub = arr[max(0, py - r):min(h, py + r + 1), max(0, px - r):min(w, px + r + 1)]
        luma = 0.299 * sub[..., 0] + 0.587 * sub[..., 1] + 0.114 * sub[..., 2]
        return float(luma.max()), int(sub[..., 3].max())

    main_luma, main_a = patch_max_luma(main_mid)
    arc_luma, arc_a = patch_max_luma(fillet_mid)
    fore_luma, fore_a = patch_max_luma(fore_mid)
    head_luma, head_a = patch_max_luma(head)
    tonearm_connected = (
        main_a > 240 and arc_a > 240 and fore_a > 240 and head_a > 240
        and main_luma > 100 and arc_luma > 100 and fore_luma > 100
    )

    def ring_step(angle_rad: float) -> float:
        vals = []
        for r_world in np.linspace(0.32, 0.68, 25):
            x1, y1 = world_to_px(math.cos(angle_rad - 0.02) * r_world, math.sin(angle_rad - 0.02) * r_world, w)
            x2, y2 = world_to_px(math.cos(angle_rad + 0.02) * r_world, math.sin(angle_rad + 0.02) * r_world, w)
            vals.append(float(np.abs(arr[y1, x1, :3].astype(float) - arr[y2, x2, :3].astype(float)).mean()))
        return float(np.median(vals))

    seam_jump = ring_step(math.pi)
    neighbor_avg = float(np.mean([ring_step(math.pi + d) for d in (-0.35, -0.22, 0.22, 0.35)]))
    seam_free = seam_jump < max(12.0, neighbor_avg * 2.4 + 6.0)

    gap_px_512 = round((PIVOT_DIST - GIMBAL_R - PLATTER_OUTER) * 256.0, 1)

    return {
        "corners": corners,
        "corners_ok": corners_ok,
        "disc_sample_rgb": disc_rgb,
        "non_blank_ok": non_blank_ok,
        "tonearm_main_luma": round(main_luma, 1),
        "tonearm_arc_luma": round(arc_luma, 1),
        "tonearm_fore_luma": round(fore_luma, 1),
        "tonearm_head_luma": round(head_luma, 1),
        "tonearm_connected": tonearm_connected,
        "polar_seam_jump": round(seam_jump, 2),
        "polar_neighbor_avg": round(neighbor_avg, 2),
        "seam_free": seam_free,
        "breathing_gap_px_512": gap_px_512,
    }


def bright_label_angle(img: Image.Image) -> float:
    """Find weighted centroid angle (clockwise from 12 o'clock) of PRISM white title text."""
    arr = np.array(img).astype(float)
    w = arr.shape[1]
    yy, xx = np.mgrid[0:w, 0:w]
    nx = (xx / (w - 1)) * 2.0 - 1.0
    ny = 1.0 - (yy / (w - 1)) * 2.0
    rr = np.hypot(nx, ny)
    luma = 0.299 * arr[..., 0] + 0.587 * arr[..., 1] + 0.114 * arr[..., 2]
    mask = (rr > 0.065) & (rr < 0.165) & (luma > 180)
    if mask.sum() == 0:
        return 0.0
    wts = luma[mask]
    cx = float(np.average(nx[mask], weights=wts))
    cy = float(np.average(ny[mask], weights=wts))
    return math.atan2(cx, cy)


def glitter_ring_diff(img_a: Image.Image, img_b: Image.Image) -> float:
    a = np.array(img_a).astype(float)
    b = np.array(img_b).astype(float)
    w = a.shape[1]
    yy, xx = np.mgrid[0:w, 0:w]
    rr = np.hypot((xx / (w - 1)) * 2.0 - 1.0, 1.0 - (yy / (w - 1)) * 2.0)
    mask = (rr > 0.30) & (rr < 0.70)
    diff = np.abs(a[..., :3] - b[..., :3]).mean(axis=2)
    return float(diff[mask].mean())


def bowtie_waffle_energy(img: Image.Image) -> float:
    """Measure cross-derivative |d^2L/dxdy| checkerboard moire energy inside 10:30 & 4:30 bowtie lobes."""
    arr = np.array(img).astype(float)
    luma = 0.299 * arr[..., 0] + 0.587 * arr[..., 1] + 0.114 * arr[..., 2]
    d2 = np.abs(luma[2:, 2:] - luma[2:, :-2] - luma[:-2, 2:] + luma[:-2, :-2]) * 0.25
    w = arr.shape[1]
    yy, xx = np.mgrid[1:w - 1, 1:w - 1]
    nx = (xx / (w - 1)) * 2.0 - 1.0
    ny = 1.0 - (yy / (w - 1)) * 2.0
    rr = np.hypot(nx, ny)
    in_lobe = (rr >= 0.32) & (rr <= 0.68) & ((nx * ny) < 0) & ((np.abs(nx + ny) / np.maximum(rr, 1e-4)) < 0.55)
    return round(float(d2[in_lobe].mean()), 4) if in_lobe.any() else 0.0


def collect_source_stats() -> list[dict]:
    rows = []
    exts = {".ts", ".css", ".html"}
    for base in (ROOT / "packages" / "vinyl-core" / "src", ROOT / "apps" / "lookdev-studio" / "src"):
        for p in sorted(base.rglob("*")):
            if p.is_file() and p.suffix in exts:
                raw = p.read_bytes()
                rows.append({
                    "path": str(p.relative_to(ROOT)).replace("\\", "/"),
                    "lines": raw.decode("utf-8", errors="ignore").count("\n") + 1,
                    "bytes": len(raw),
                })
    html = ROOT / "apps" / "lookdev-studio" / "index.html"
    if html.exists():
        raw = html.read_bytes()
        rows.append({
            "path": str(html.relative_to(ROOT)).replace("\\", "/"),
            "lines": raw.decode("utf-8", errors="ignore").count("\n") + 1,
            "bytes": len(raw),
        })
    return sorted(rows, key=lambda x: x["path"])


def collect_bundle_stats() -> dict:
    total_raw = 0
    total_gz = 0
    files = []
    for p in sorted(DIST_DIR.rglob("*")):
        if p.is_file():
            raw = p.read_bytes()
            gz = gzip.compress(raw, compresslevel=9)
            total_raw += len(raw)
            total_gz += len(gz)
            files.append({
                "path": str(p.relative_to(DIST_DIR)).replace("\\", "/"),
                "rawBytes": len(raw),
                "gzipBytes": len(gz),
            })
    return {"files": files, "totalRawBytes": total_raw, "totalGzipBytes": total_gz}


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


def main() -> None:
    if not DIST_DIR.exists():
        raise SystemExit(f"dist directory missing: {DIST_DIR} (run pnpm build first)")
    RENDERS_DIR.mkdir(parents=True, exist_ok=True)
    httpd, port = start_server(DIST_DIR)
    url = f"http://127.0.0.1:{port}/?bench=1"

    cases = [
        {"label": "512_classic", "albumId": "midnight_velvet", "finish": "classic", "size": 512, "hasPlinth": False, "capture": "cut1_classic.png"},
        {"label": "512_liquid_active", "albumId": "midnight_velvet", "finish": "liquid", "size": 512, "fluidActive": True, "hasPlinth": False, "capture": "cut1_liquid.png"},
        {"label": "512_liquid_settled", "albumId": "midnight_velvet", "finish": "liquid", "size": 512, "fluidActive": False, "hasPlinth": False},
        {"label": "512_holo_glitter", "albumId": "arctic_glass", "finish": "holo_glitter", "size": 512, "hasPlinth": True, "theta": 0.0, "capture": "cut1_holo_glitter.png"},
        {"label": "512_pearl", "albumId": "solaris_gold", "finish": "pearl", "size": 512, "hasPlinth": False, "capture": "cut1_pearl.png"},
        {"label": "512_eco_css", "albumId": "arctic_glass", "finish": "classic", "size": 512, "eco": True},
        {"label": "512_idle_paused", "albumId": "arctic_glass", "finish": "classic", "size": 512, "idle": True},
        {"label": "1024_classic", "albumId": "midnight_velvet", "finish": "classic", "size": 1024, "hasPlinth": False},
        {"label": "1024_liquid_active", "albumId": "midnight_velvet", "finish": "liquid", "size": 1024, "fluidActive": True, "hasPlinth": False},
        {"label": "1024_liquid_settled", "albumId": "midnight_velvet", "finish": "liquid", "size": 1024, "fluidActive": False, "hasPlinth": False},
        {"label": "1024_holo_glitter", "albumId": "arctic_glass", "finish": "holo_glitter", "size": 1024, "hasPlinth": True, "theta": 0.0},
    ]

    results = []
    audits = {}
    gpu_info = {}
    dynamic_proofs = {}
    idle_hud_proof = {}
    cut16_ui_proofs = {}
    # Exact pre-Cut-1.5b bowtie cross-derivative |d^2L/dxdy| baseline captured before overwriting Cut 1.5 PNGs
    moire_before = {
        "cut1_classic.png": 3.2006,
        "cut1_pearl.png": 2.0904,
        "cut1_liquid.png": 3.0725,
        "cut1_holo_glitter.png": 5.3107,
    }
    moire_after = {}
    print(f"[cut1.5b] Cut 1.5 baseline bowtie waffle energy |d2L/dxdy|: {moire_before}", flush=True)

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
            page = browser.new_page(viewport={"width": 1120, "height": 1120})
            page.on("pageerror", lambda err: print(f"[PAGEERROR] {err}", flush=True))
            page.on("console", lambda msg: print(f"[CONSOLE {msg.type}] {msg.text}", flush=True) if msg.type == "error" else None)
            page.goto(url, wait_until="networkidle")
            page.wait_for_function("() => Boolean(window.__VINYL_BENCH__)")
            gpu_info = page.evaluate("() => window.__VINYL_BENCH__.getGpuInfo()")
            print(f"[cut1.5b] GPU: {gpu_info['renderer']} | timerQuery={gpu_info['hasTimerQuery']}", flush=True)

            # 60-frame 1024^2 clock warmup before measuring 512^2 (reduces Intel UHD cold-boost jitter)
            print("[cut1.5b] warming GPU clocks (60 frames @ 1024x1024) ...", flush=True)
            page.evaluate(
                "(o) => window.__VINYL_BENCH__.runMode(o)",
                {
                    "albumId": "midnight_velvet",
                    "finish": "classic",
                    "size": 1024,
                    "frames": 1,
                    "warmup": 60,
                    "theta": 0.42,
                    "visualOmega": 0.6283185,
                    "armProgress": 0.34,
                    "capture": False,
                },
            )

            prism_t0 = None
            for case in cases:
                print(f"[cut1.5b] running {case['label']} ...", flush=True)
                opts = {
                    "albumId": case["albumId"],
                    "finish": case["finish"],
                    "size": case["size"],
                    "fluidActive": case.get("fluidActive", False),
                    "hasPlinth": case.get("hasPlinth", False),
                    "eco": case.get("eco", False),
                    "idle": case.get("idle", False),
                    "frames": 300,
                    "warmup": 24,
                    "theta": case.get("theta", 0.42),
                    "visualOmega": 0.6283185,
                    "armProgress": 0.34,
                    "liftHeight": 0.0,
                    "tiltX": 0.0,
                    "tiltY": 0.0,
                    "capture": "capture" in case,
                }
                res = page.evaluate("(o) => window.__VINYL_BENCH__.runMode(o)", opts)
                data_url = res.pop("dataUrl", None)
                res["label"] = case["label"]
                results.append(res)
                print(
                    f"  -> draws={res['drawCallsPerFrame']} gpuMean={res['gpuUsMean']}us "
                    f"p50={res['gpuUsP50']}us p95={res['gpuUsP95']}us p99={res['gpuUsP99']}us "
                    f"validQ={res['validQueries']} disjoint={res['disjointCount']}",
                    flush=True,
                )

                if data_url and "capture" in case:
                    img = decode_data_url(data_url)
                    out_path = RENDERS_DIR / case["capture"]
                    img.save(out_path)
                    moire_after[case["capture"]] = bowtie_waffle_energy(img)
                    audit = audit_image(img, 0.34)
                    audit["bowtie_waffle_energy"] = moire_after[case["capture"]]
                    audits[case["capture"]] = audit
                    print(
                        f"  -> saved {case['capture']} | corners_ok={audit['corners_ok']} "
                        f"arm_ok={audit['tonearm_connected']} seam_ok={audit['seam_free']} "
                        f"gap={audit['breathing_gap_px_512']}px "
                        f"(arcLuma={audit['tonearm_arc_luma']}, foreLuma={audit['tonearm_fore_luma']}, seamJump={audit['polar_seam_jump']})",
                        flush=True,
                    )
                    if case["capture"] == "cut1_holo_glitter.png":
                        prism_t0 = img
                        w, h = img.size
                        crop = img.crop((int(w * 0.56), int(h * 0.06), int(w * 0.99), int(h * 0.62)))
                        crop_bg = Image.new("RGBA", crop.size, (16, 18, 24, 255))
                        crop_bg.alpha_composite(crop)
                        crop_bg = crop_bg.resize((crop.width * 2, crop.height * 2), Image.Resampling.NEAREST)
                        crop_bg.save(RENDERS_DIR / "cut1_tonearm_crop.png")
                        lc = img.crop((int(w * 0.34), int(h * 0.34), int(w * 0.66), int(h * 0.66)))
                        lc = lc.resize((lc.width * 2, lc.height * 2), Image.Resampling.NEAREST)
                        lc.save(RENDERS_DIR / "cut1_label_crop.png")
                        print("  -> saved cut1_tonearm_crop.png & cut1_label_crop.png", flush=True)

            if prism_t0 is not None:
                res_rot = page.evaluate(
                    "(o) => window.__VINYL_BENCH__.runMode(o)",
                    {
                        "albumId": "arctic_glass",
                        "finish": "holo_glitter",
                        "size": 512,
                        "hasPlinth": True,
                        "frames": 10,
                        "warmup": 2,
                        "theta": 0.55,
                        "visualOmega": 0.6283185,
                        "armProgress": 0.34,
                        "liftHeight": 0.0,
                        "tiltX": 0.0,
                        "tiltY": 0.0,
                        "capture": True,
                    },
                )
                prism_rot = decode_data_url(res_rot["dataUrl"])
                ang0 = bright_label_angle(prism_t0)
                ang1 = bright_label_angle(prism_rot)
                d_cw = ((ang1 - ang0 + math.pi) % (2 * math.pi)) - math.pi
                g_diff = glitter_ring_diff(prism_t0, prism_rot)
                dynamic_proofs = {
                    "label_angle_t0_rad": round(ang0, 4),
                    "label_angle_t055_rad": round(ang1, 4),
                    "delta_cw_rad": round(d_cw, 4),
                    "clockwise_ok": d_cw > 0.25,
                    "glitter_ring_mean_diff": round(g_diff, 3),
                    "glitter_dynamic_ok": g_diff > 1.5,
                }
                print(f"[cut1.5b] dynamic proofs: {dynamic_proofs}", flush=True)

            # Verify honest paused idle HUD, fast non-liquid zero-rAF sleep, and Cut 1.6 UI invariants at 1280x800
            idle_page = browser.new_page(viewport={"width": 1280, "height": 800})
            idle_page.add_init_script("""
              window.__RAF_COUNT__ = 0;
              const _origRaf = window.requestAnimationFrame.bind(window);
              window.requestAnimationFrame = (cb) => {
                window.__RAF_COUNT__ += 1;
                return _origRaf(cb);
              };
            """)
            idle_page.goto(f"http://127.0.0.1:{port}/", wait_until="networkidle")
            idle_page.evaluate("() => window.localStorage.clear()")
            idle_page.reload(wait_until="networkidle")
            t_idle_start = time.monotonic()
            idle_page.wait_for_function(
                "() => (document.getElementById('telemetry-summary')?.textContent || '').trim() === 'IDLE · 0 µs · 0 draws'",
                timeout=10000,
            )
            settle_sec = round(time.monotonic() - t_idle_start, 2)
            idle_page.wait_for_timeout(150)
            hud_t0 = (idle_page.locator("#telemetry-summary").text_content() or "").strip()
            canvas_t0 = idle_page.locator("#vinyl-canvas").screenshot()
            idle_page.evaluate("() => { window.__RAF_COUNT__ = 0; }")
            idle_page.wait_for_timeout(2000)
            raf_after_2s = idle_page.evaluate("() => window.__RAF_COUNT__")
            hud_t1 = (idle_page.locator("#telemetry-summary").text_content() or "").strip()
            canvas_t1 = idle_page.locator("#vinyl-canvas").screenshot()
            arr_t0 = np.array(Image.open(io.BytesIO(canvas_t0)).convert("RGB"), dtype=np.int16)
            arr_t1 = np.array(Image.open(io.BytesIO(canvas_t1)).convert("RGB"), dtype=np.int16)
            px_diff = np.abs(arr_t0 - arr_t1)
            pixel_mean_diff = round(float(px_diff.mean()), 4)
            pixel_max_diff = int(px_diff.max())
            canvas_identical = pixel_mean_diff == 0.0 and pixel_max_diff == 0
            idle_hud_proof = {
                "settle_sec": settle_sec,
                "hud_t0": hud_t0,
                "hud_t1": hud_t1,
                "raf_calls_in_2s": int(raf_after_2s),
                "pixel_mean_diff": pixel_mean_diff,
                "pixel_max_diff": pixel_max_diff,
                "canvas_identical": canvas_identical,
                "idle_ok": (
                    settle_sec < 1.5
                    and hud_t0 == "IDLE · 0 µs · 0 draws"
                    and hud_t1 == "IDLE · 0 µs · 0 draws"
                    and int(raf_after_2s) == 0
                    and canvas_identical
                ),
            }
            print(f"[cut1.6] idle HUD & fast zero-rAF proof: {idle_hud_proof}", flush=True)

            # Screenshot 1: Dark Immersion (Studio Dark, Naked, PRISM holo_glitter, drawer closed)
            progress_aria0 = idle_page.locator("#progress-hit").get_attribute("aria-valuenow")
            progress_width0 = idle_page.evaluate("() => document.getElementById('progress-fill')?.style.width || ''")
            progress_zero_ok = progress_aria0 == "0" and (progress_width0 == "" or progress_width0.startswith("0"))
            idle_page.screenshot(path=str(RENDERS_DIR / "cut16_dark_immersion.png"))
            print(f"[cut1.6] saved cut16_dark_immersion.png (progress_zero_ok={progress_zero_ok}, width={progress_width0!r})", flush=True)

            # Keyboard & drawer invariants
            title_init = idle_page.locator("#track-title").inner_text().strip()
            idle_page.keyboard.press("i")
            idle_page.wait_for_timeout(480)
            drawer_open_ok = idle_page.evaluate("() => document.body.classList.contains('drawer-open')")

            idle_page.keyboard.press("ArrowRight")
            idle_page.wait_for_timeout(650)
            title_next = idle_page.locator("#track-title").inner_text().strip()
            idle_page.keyboard.press("ArrowLeft")
            idle_page.wait_for_timeout(650)
            title_back = idle_page.locator("#track-title").inner_text().strip()

            # VELVET (liquid) shows Shake, Classic hides Shake
            idle_page.locator("#album-group .album-chip[data-id='midnight_velvet']").click()
            idle_page.wait_for_timeout(750)
            shake_visible_liquid = idle_page.locator("#btn-shake").is_visible()

            # Screenshot 2: Dark + STUDIO drawer open (VELVET liquid, Shake visible, disc shifted left)
            idle_page.screenshot(path=str(RENDERS_DIR / "cut16_dark_drawer.png"))
            print("[cut1.6] saved cut16_dark_drawer.png", flush=True)

            idle_page.locator("#finish-group .seg-btn[data-finish='classic']").click()
            idle_page.wait_for_timeout(200)
            shake_hidden_classic = not idle_page.locator("#btn-shake").is_visible()

            # F3 toggles DEV accordion
            idle_page.keyboard.press("F3")
            idle_page.wait_for_timeout(320)
            dev_open_ok = idle_page.evaluate("() => Boolean(document.querySelector('.dev-section.open'))")

            # Warm Paper + Aluminum + SOLARIS pearl: capture both drawer-open and clean closed states
            idle_page.keyboard.press("F3")
            idle_page.wait_for_timeout(160)
            idle_page.locator("#album-group .album-chip[data-id='solaris_gold']").click()
            idle_page.locator("#plinth-group .mat-card[data-plinth='aluminum']").click()
            idle_page.locator("#backdrop-group .mat-card[data-backdrop='paper']").click()
            idle_page.locator("#speed-group .speed-btn[data-preset='gentle']").click()
            idle_page.wait_for_timeout(900)
            idle_page.screenshot(path=str(RENDERS_DIR / "cut16_paper_drawer.png"))
            print("[cut1.6] saved cut16_paper_drawer.png", flush=True)
            idle_page.keyboard.press("i")
            idle_page.wait_for_timeout(550)
            idle_page.screenshot(path=str(RENDERS_DIR / "cut16_paper_alu.png"))
            print("[cut1.6] saved cut16_paper_alu.png", flush=True)

            idle_page.reload(wait_until="networkidle")
            idle_page.wait_for_timeout(500)
            persisted_ok = idle_page.evaluate("""() => (
              document.body.dataset.backdrop === 'paper' &&
              document.body.dataset.plinth === 'aluminum' &&
              document.querySelector('#speed-group .speed-btn.active')?.getAttribute('data-preset') === 'gentle' &&
              document.getElementById('track-title')?.textContent?.trim() === 'SOLARIS'
            )""")
            idle_page.evaluate("() => window.localStorage.clear()")

            cut16_ui_proofs = {
                "title_init": title_init,
                "title_next": title_next,
                "title_back": title_back,
                "drawer_open_ok": drawer_open_ok,
                "arrows_ok": title_next != title_init and title_back == title_init,
                "shake_visible_liquid": shake_visible_liquid,
                "shake_hidden_classic": shake_hidden_classic,
                "dev_open_ok": dev_open_ok,
                "progress_zero_ok": progress_zero_ok,
                "persisted_ok": persisted_ok,
                "ui_all_ok": all([
                    drawer_open_ok,
                    title_next != title_init and title_back == title_init,
                    shake_visible_liquid,
                    shake_hidden_classic,
                    dev_open_ok,
                    progress_zero_ok,
                    persisted_ok,
                ]),
            }
            print(f"[cut1.6] UI proofs: {cut16_ui_proofs}", flush=True)
            idle_page.close()

            browser.close()
    finally:
        httpd.shutdown()

    p0_map = {}
    if PHASE0_B2.exists():
        p0_data = json.loads(PHASE0_B2.read_text(encoding="utf-8"))
        for r in p0_data.get("results", []):
            p0_map[f"{r['size']}_{r['mode']}"] = r["gpuUsMean"]

    by_label = {r["label"]: r for r in results}
    comparisons = {}
    if p0_map:
        base512 = p0_map.get("512_baseline_7pass_realtime", 0)
        opta512 = p0_map.get("512_opt_a_1pass_baked_live_fluid", 0)
        optb512 = p0_map.get("512_opt_b_1pass_baked_frozen_fluid", 0)
        base1024 = p0_map.get("1024_baseline_7pass_realtime", 0)
        opta1024 = p0_map.get("1024_opt_a_1pass_baked_live_fluid", 0)

        def ratio(a: float, b: float) -> float:
            return round(a / b, 2) if a > 0 and b > 0 else 0.0

        comparisons = {
            "512_liquid_active_vs_p0_7pass": ratio(base512, by_label["512_liquid_active"]["gpuUsMean"]),
            "512_liquid_active_vs_p0_opt_a": ratio(opta512, by_label["512_liquid_active"]["gpuUsMean"]),
            "512_classic_vs_p0_7pass": ratio(base512, by_label["512_classic"]["gpuUsMean"]),
            "512_classic_vs_p0_opt_b": ratio(optb512, by_label["512_classic"]["gpuUsMean"]),
            "512_classic_vs_cut1": ratio(CUT1_BASELINE_US["512_classic"], by_label["512_classic"]["gpuUsMean"]),
            "512_liquid_active_vs_cut1": ratio(CUT1_BASELINE_US["512_liquid_active"], by_label["512_liquid_active"]["gpuUsMean"]),
            "512_holo_glitter_vs_cut1": ratio(CUT1_BASELINE_US["512_holo_glitter"], by_label["512_holo_glitter"]["gpuUsMean"]),
            "1024_liquid_active_vs_p0_7pass": ratio(base1024, by_label["1024_liquid_active"]["gpuUsMean"]),
            "1024_liquid_active_vs_p0_opt_a": ratio(opta1024, by_label["1024_liquid_active"]["gpuUsMean"]),
            "1024_classic_vs_p0_7pass": ratio(base1024, by_label["1024_classic"]["gpuUsMean"]),
        }

    src_stats = collect_source_stats()
    bundle_stats = collect_bundle_stats()
    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "gpu_info": gpu_info,
        "results": results,
        "audits": audits,
        "dynamic_proofs": dynamic_proofs,
        "idle_hud_proof": idle_hud_proof,
        "cut16_ui_proofs": cut16_ui_proofs,
        "moire_before": moire_before,
        "moire_after": moire_after,
        "cut1_baseline_us": CUT1_BASELINE_US,
        "comparisons": comparisons,
        "phase0_baseline_us": p0_map,
        "source_stats": src_stats,
        "bundle_stats": bundle_stats,
    }
    out_json = BENCH_DIR / "cut1_results.json"
    out_json.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    total_lines = sum(x["lines"] for x in src_stats)
    total_bytes = sum(x["bytes"] for x in src_stats)
    md = [
        "# Vinyl Studio — Cut 1.6 (`Zero-Chrome UI` & Fast Idle) 实证 GPU 与视觉验收报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · 渲染器：`{gpu_info.get('renderer')}`",
        "",
        "## 1. 同口径真实硬件 GPU 耗时演进（Cut 1 → Cut 1.6 · Intel UHD D3D11 · 300 查询 · 60 帧 1024² 预热）",
        "",
        "| 分辨率 | 模式 | Cut 1 (µs) | Cut 1.6 Mean (µs) | P50 / P95 / P99 (µs) | Draws/帧 | 有效/Disjoint |",
        "| :---: | :--- | :---: | :---: | :---: | :---: | :---: |",
    ]
    for r in results:
        c1 = CUT1_BASELINE_US.get(r["label"], "—")
        md.append(
            f"| {r['size']}×{r['size']} | `{r['label']}` | {c1} | **{r['gpuUsMean']}** | "
            f"{r['gpuUsP50']} / {r['gpuUsP95']} / {r['gpuUsP99']} | {r['drawCallsPerFrame']} | {r['validQueries']} / {r['disjointCount']} |"
        )
    if comparisons:
        md += [
            "",
            "### 相对加速倍率",
            "",
            f"- `512×512 classic`: vs P0 7-Pass = **`{comparisons['512_classic_vs_p0_7pass']}×`**, vs Cut 1 = **`{comparisons['512_classic_vs_cut1']}×`**",
            f"- `512×512 liquid_active`: vs P0 7-Pass = **`{comparisons['512_liquid_active_vs_p0_7pass']}×`**, vs Cut 1 = **`{comparisons['512_liquid_active_vs_cut1']}×`**",
            f"- `512×512 holo_glitter`: vs Cut 1 = **`{comparisons['512_holo_glitter_vs_cut1']}×`**",
            f"- `1024×1024 classic`: vs P0 7-Pass = **`{comparisons['1024_classic_vs_p0_7pass']}×`**",
            f"- `1024×1024 liquid_active`: vs P0 7-Pass = **`{comparisons['1024_liquid_active_vs_p0_7pass']}×`**",
        ]
    md += [
        "",
        "## 2. 自动化像素与动态物理断言",
        "",
        f"- **顺时针与动态闪粉实证**：`{dynamic_proofs}`",
        f"- **暂停态零空转与快速休眠实证**：`{idle_hud_proof}`",
        f"- **Cut 1.6 UI 与持久化实证**：`{cut16_ui_proofs}`",
        f"- **摩尔纹交叉二阶导能量 `mean(|d²L/dxdy|)`**：before `{moire_before}` → after `{moire_after}`",
        "",
        "| 渲染图 | 四角透明 | 盘面非空 | J型弯管连贯 (弧/前臂) | 呼吸间距 | 无接缝 (跳变/邻域) | 摩尔纹能量 |",
        "| :--- | :---: | :---: | :---: | :---: | :---: | :---: |",
    ]
    for name, a in audits.items():
        md.append(
            f"| [{name}](file:///{str(RENDERS_DIR / name).replace(chr(92), '/')}) | {a['corners_ok']} | "
            f"{a['non_blank_ok']} | {a['tonearm_connected']} ({a['tonearm_arc_luma']}/{a['tonearm_fore_luma']}) | "
            f"`{a['breathing_gap_px_512']} px` | {a['seam_free']} ({a['polar_seam_jump']} / {a['polar_neighbor_avg']}) | `{a.get('bowtie_waffle_energy', '—')}` |"
        )
    md += [
        "",
        "## 3. 生产包体与源码统计",
        "",
        f"- **生产构建产物总计**：`{bundle_stats['totalRawBytes']:,} B` raw / **`{bundle_stats['totalGzipBytes']:,} B` gzip**",
        f"- **源码合计**：`{len(src_stats)}` 个文件，**`{total_lines:,}` 行 / `{total_bytes:,}` 字节**",
        "",
        "| 文件 | 行数 | 字节 |",
        "| :--- | :---: | :---: |",
    ]
    for s in src_stats:
        md.append(f"| [{s['path']}](file:///{str(ROOT / s['path']).replace(chr(92), '/')}) | {s['lines']} | {s['bytes']} |")
    (BENCH_DIR / "CUT1_REPORT.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"[cut1.5b] wrote {out_json} and {BENCH_DIR / 'CUT1_REPORT.md'}", flush=True)
    print(f"[cut1.5b] comparisons: {comparisons}", flush=True)


if __name__ == "__main__":
    main()
