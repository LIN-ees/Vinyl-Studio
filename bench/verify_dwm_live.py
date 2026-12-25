"""Real desktop DWM-composited visual & pixel verification for vinyl-widget.exe.

Captures the actual Windows desktop screen DC via `PIL.ImageGrab.grab` while the live
DirectComposition `vinyl-widget.exe` floats over:
  1. Solid Dark studio backdrop   (#12141a) -> bench/renders/cut22a_dwm_live_dark.png
  2. Solid Warm Paper backdrop    (#efece6) -> bench/renders/cut22a_dwm_live_paper.png

Asserts strictly:
  - Startup logs confirm `no_redirection_bitmap=true`, `swapchain_kind=DxgiFromVisual`,
    non-sRGB `format=Bgra8Unorm|Rgba8Unorm`, `alpha_mode=PreMultiplied`, `cover_fmt=Rgba8Unorm`.
  - All 4 widget corners match the backdrop RGB within <= 4 per channel (true transparency, NO white box!).
  - Dark vinyl groove luma matches offscreen `cut22a_wgpu_holo.png` composited over the same backdrop
    (`live_dark_luma < 35.0` and `abs(diff) <= 12.0` -> zero double-Gamma washout!).
"""
from __future__ import annotations

import ctypes
import subprocess
import sys
import threading
import time
import tkinter as tk
from pathlib import Path

import numpy as np
from PIL import Image, ImageGrab

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)  # Per-monitor DPI aware v2
except Exception:
    pass

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"
OFFSCREEN_HOLO = ROOT / "bench" / "renders" / "cut22a_wgpu_holo.png"
RENDERS_DIR = ROOT / "bench" / "renders"

BG_X, BG_Y, BG_SIZE = 120, 120, 560
WIDGET_PHYS = 325
OFFSET = (BG_SIZE - WIDGET_PHYS) // 2  # 117
WIDGET_X = BG_X + OFFSET  # 237
WIDGET_Y = BG_Y + OFFSET  # 237


def composite_offscreen_over(bg_rgb: tuple[int, int, int], size: int) -> np.ndarray:
    im = Image.open(OFFSCREEN_HOLO).convert("RGBA").resize((size, size), Image.Resampling.LANCZOS)
    arr = np.asarray(im, dtype=np.float32)
    alpha = arr[..., 3:4] / 255.0
    bg = np.array(bg_rgb, dtype=np.float32).reshape(1, 1, 3)
    comp = arr[..., :3] * alpha + bg * (1.0 - alpha)
    return comp


def sample_dark_groove_luma(rgb_arr: np.ndarray) -> float:
    """Samples dark velvet vinyl arcs near 12:00 and 6:00 (away from 10:30-4:30 bowtie & tonearm)."""
    h, w, _ = rgb_arr.shape
    cx, cy = w * 0.5, h * 0.5
    yy, xx = np.mgrid[0:h, 0:w]
    nx = (xx - cx) / (w * 0.5)
    ny = (cy - yy) / (h * 0.5)  # Y-up
    r = np.hypot(nx, ny)
    ang = np.degrees(np.arctan2(ny, nx))  # 90=top, -90=bottom
    # Avoid bowtie (10:30=135 deg, 4:30=-45 deg) and right-side tonearm (~25..-35 deg)
    # Use clean upper-right 60..80 deg & lower-left -115..-95 deg dark groove sectors
    band = (r >= 0.44) & (r <= 0.58)
    mask = band & (((ang >= 55.0) & (ang <= 78.0)) | ((ang >= -120.0) & (ang <= -98.0)))
    pixels = rgb_arr[mask].astype(np.float32)
    luma = 0.2126 * pixels[:, 0] + 0.7152 * pixels[:, 1] + 0.0722 * pixels[:, 2]
    return float(np.median(luma))


def capture_case(name: str, bg_hex: str, bg_rgb: tuple[int, int, int], out_path: Path) -> bool:
    print(f"\n[dwm-live] === {name} ({bg_hex}) ===", flush=True)
    root = tk.Tk()
    root.overrideredirect(True)
    root.geometry(f"{BG_SIZE}x{BG_SIZE}+{BG_X}+{BG_Y}")
    root.configure(bg=bg_hex)
    root.attributes("-topmost", True)
    canvas = tk.Canvas(root, width=BG_SIZE, height=BG_SIZE, bg=bg_hex, highlightthickness=0, bd=0)
    canvas.pack()
    # Add subtle corner reference markers OUTSIDE widget bounds to make desktop layering obvious
    label_fg = "#4d5566" if sum(bg_rgb) < 380 else "#7d766b"
    canvas.create_text(14, 14, anchor="nw", text=f"DWM LIVE · {bg_hex}", fill=label_fg, font=("Consolas", 10))
    root.lift()
    root.update()
    time.sleep(0.25)
    root.update()

    cmd = [
        str(EXE),
        "--bench-mode",
        "--phys-size",
        str(WIDGET_PHYS),
        "--pos",
        str(WIDGET_X),
        str(WIDGET_Y),
        "--finish",
        "holo",
        "--spin60",
        "5",
        "--idle",
        "1",
    ]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1)
    lines: list[str] = []
    ready = threading.Event()

    def reader() -> None:
        assert proc.stdout is not None
        for raw in proc.stdout:
            line = raw.strip()
            if not line:
                continue
            lines.append(line)
            print(f"  [{name}] {line}", flush=True)
            if line.startswith("STARTUP_TIMING"):
                ready.set()

    t_read = threading.Thread(target=reader, daemon=True)
    t_read.start()

    deadline = time.monotonic() + 15.0
    while not ready.is_set() and proc.poll() is None and time.monotonic() < deadline:
        root.update()
        time.sleep(0.03)

    # Allow DWM to finish compositing several frames cleanly
    settle_end = time.monotonic() + 0.9
    while time.monotonic() < settle_end:
        root.update()
        time.sleep(0.03)

    shot = ImageGrab.grab(bbox=(BG_X, BG_Y, BG_X + BG_SIZE, BG_Y + BG_SIZE))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    shot.save(out_path)

    # Pump while widget finishes cleanly
    exit_deadline = time.monotonic() + 12.0
    while proc.poll() is None and time.monotonic() < exit_deadline:
        root.update()
        time.sleep(0.05)
    if proc.poll() is None:
        proc.terminate()
    proc.wait(timeout=5)
    t_read.join(timeout=2)
    root.destroy()

    surface_line = next((l for l in lines if l.startswith("SURFACE_INFO ")), "")
    ok_surface = (
        "no_redirection_bitmap=true" in surface_line
        and "swapchain_kind=DxgiFromVisual" in surface_line
        and ("format=Bgra8Unorm" in surface_line or "format=Rgba8Unorm" in surface_line)
        and "format=Bgra8UnormSrgb" not in surface_line
        and "format=Rgba8UnormSrgb" not in surface_line
        and "alpha_mode=PreMultiplied" in surface_line
        and "cover_fmt=Rgba8Unorm" in surface_line
    )

    arr = np.asarray(shot.convert("RGB"), dtype=np.int32)
    # Widget occupies [OFFSET : OFFSET + WIDGET_PHYS] inside the 560x560 capture
    corners = {
        "TL": tuple(int(v) for v in arr[OFFSET + 2, OFFSET + 2]),
        "TR": tuple(int(v) for v in arr[OFFSET + 2, OFFSET + WIDGET_PHYS - 3]),
        "BL": tuple(int(v) for v in arr[OFFSET + WIDGET_PHYS - 3, OFFSET + 2]),
        "BR": tuple(int(v) for v in arr[OFFSET + WIDGET_PHYS - 3, OFFSET + WIDGET_PHYS - 3]),
    }
    max_corner_err = max(max(abs(c[i] - bg_rgb[i]) for i in range(3)) for c in corners.values())
    ok_corners = max_corner_err <= 4

    live_crop = arr[OFFSET : OFFSET + WIDGET_PHYS, OFFSET : OFFSET + WIDGET_PHYS].astype(np.float32)
    off_comp = composite_offscreen_over(bg_rgb, WIDGET_PHYS)
    live_dark = sample_dark_groove_luma(live_crop)
    off_dark = sample_dark_groove_luma(off_comp)
    luma_diff = abs(live_dark - off_dark)
    ok_luma = (live_dark < 35.0) and (luma_diff <= 12.0)

    print(f"  SURFACE_OK={ok_surface} | {surface_line}", flush=True)
    print(f"  CORNERS={corners} expected={bg_rgb} max_err={max_corner_err} ok={ok_corners}", flush=True)
    print(f"  DARK_LUMA live={live_dark:.2f} offscreen={off_dark:.2f} diff={luma_diff:.2f} ok={ok_luma}", flush=True)
    print(f"  SAVED={out_path}", flush=True)
    return ok_surface and ok_corners and ok_luma


def main() -> None:
    if not EXE.exists():
        raise SystemExit(f"Release binary missing: {EXE}")
    if not OFFSCREEN_HOLO.exists():
        raise SystemExit(f"Offscreen reference missing: {OFFSCREEN_HOLO}")

    ok_dark = capture_case("dark", "#12141a", (18, 20, 26), RENDERS_DIR / "cut22a_dwm_live_dark.png")
    ok_paper = capture_case("paper", "#efece6", (239, 236, 230), RENDERS_DIR / "cut22a_dwm_live_paper.png")

    if not (ok_dark and ok_paper):
        print(f"\n[dwm-live] FAILED (dark={ok_dark}, paper={ok_paper})", flush=True)
        sys.exit(1)
    print("\n[dwm-live] ALL LIVE DWM ASSERTIONS PASSED!", flush=True)


if __name__ == "__main__":
    main()
