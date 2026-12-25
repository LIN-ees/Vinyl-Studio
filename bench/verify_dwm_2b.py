"""Stage 2B live desktop DWM-composited verification suite (4 real screen-DC captures).

Captures via `PIL.ImageGrab.grab` over topmost solid backdrops:
  1. cut22b_dwm_pearl_aluminum_paper.png  (Pearl + Aluminum, 325x325 over #efece6)
  2. cut22b_dwm_liquid_walnut_dark.png    (Liquid + Walnut,  325x325 over #12141a)
  3. cut22b_dwm_holo_acrylic_dark.png     (Holo + Acrylic,   325x325 over #12141a)
  4. cut22b_dwm_holo_200_dark.png         (Holo naked,       250x250 [200 logical] over #12141a)

Asserts:
  - `SURFACE_INFO` confirms `no_redirection_bitmap=true`, `DxgiFromVisual`, non-sRGB `Bgra8Unorm|Rgba8Unorm`,
    `alpha_mode=PreMultiplied`, `cover_fmt=Rgba8Unorm`.
  - Widget 4 corners match backdrop RGB within <= 4 per channel (true per-pixel transparency, zero white box!).
  - No hard edge clipping along widget perimeter (1px border matches backdrop within <= 4).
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
from PIL import ImageGrab

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"
RENDERS_DIR = ROOT / "bench" / "renders"

BG_X, BG_Y, BG_SIZE = 120, 120, 560


def capture_case(
    name: str,
    finish: str,
    plinth: str,
    phys: int,
    bg_hex: str,
    bg_rgb: tuple[int, int, int],
    out_path: Path,
    shake: bool = False,
) -> bool:
    print(f"\n[dwm-2b] === {name} (finish={finish} plinth={plinth} phys={phys} bg={bg_hex}) ===", flush=True)
    off = (BG_SIZE - phys) // 2
    wx = BG_X + off
    wy = BG_Y + off

    root = tk.Tk()
    root.overrideredirect(True)
    root.geometry(f"{BG_SIZE}x{BG_SIZE}+{BG_X}+{BG_Y}")
    root.configure(bg=bg_hex)
    root.attributes("-topmost", True)
    canvas = tk.Canvas(root, width=BG_SIZE, height=BG_SIZE, bg=bg_hex, highlightthickness=0, bd=0)
    canvas.pack()
    label_fg = "#4d5566" if sum(bg_rgb) < 380 else "#7d766b"
    canvas.create_text(14, 14, anchor="nw", text=f"DWM 2B · {finish} / {plinth} · {phys}px · {bg_hex}", fill=label_fg, font=("Consolas", 10))
    root.lift()
    root.update()
    time.sleep(0.25)
    root.update()

    cmd = [
        str(EXE),
        "--bench-mode",
        "--phys-size",
        str(phys),
        "--pos",
        str(wx),
        str(wy),
        "--finish",
        finish,
        "--plinth",
        plinth,
        "--spin60",
        "4",
        "--idle",
        "1",
    ]
    if shake:
        cmd.append("--shake")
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

    settle_end = time.monotonic() + 1.0
    while time.monotonic() < settle_end:
        root.update()
        time.sleep(0.03)

    shot = ImageGrab.grab(bbox=(BG_X, BG_Y, BG_X + BG_SIZE, BG_Y + BG_SIZE))
    out_path.parent.mkdir(parents=True, exist_ok=True)
    shot.save(out_path)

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
    corners = {
        "TL": tuple(int(v) for v in arr[off + 1, off + 1]),
        "TR": tuple(int(v) for v in arr[off + 1, off + phys - 2]),
        "BL": tuple(int(v) for v in arr[off + phys - 2, off + 1]),
        "BR": tuple(int(v) for v in arr[off + phys - 2, off + phys - 2]),
    }
    max_corner_err = max(max(abs(c[i] - bg_rgb[i]) for i in range(3)) for c in corners.values())
    bg_arr = np.array(bg_rgb, dtype=np.int32)
    top_err = int(np.max(np.abs(arr[off, off : off + phys] - bg_arr)))
    bot_err = int(np.max(np.abs(arr[off + phys - 1, off : off + phys] - bg_arr)))
    lft_err = int(np.max(np.abs(arr[off : off + phys, off] - bg_arr)))
    rgt_err = int(np.max(np.abs(arr[off : off + phys, off + phys - 1] - bg_arr)))
    max_border_err = max(top_err, bot_err, lft_err, rgt_err)
    ok_geom = (max_corner_err <= 4) and (max_border_err <= 4)

    # Confirm non-trivial disc rendered at center (not blank!)
    center_rgb = tuple(int(v) for v in arr[off + phys // 2, off + phys // 2])
    center_diff = max(abs(center_rgb[i] - bg_rgb[i]) for i in range(3))
    ok_center = center_diff > 10

    print(
        f"  SURFACE_OK={ok_surface} CORNERS_MAX_ERR={max_corner_err} BORDER_MAX_ERR={max_border_err} CENTER={center_rgb} ok={ok_surface and ok_geom and ok_center}",
        flush=True,
    )
    print(f"  SAVED={out_path}", flush=True)
    return ok_surface and ok_geom and ok_center


def main() -> None:
    if not EXE.exists():
        raise SystemExit(f"Release binary missing: {EXE}")

    cases = [
        ("pearl_aluminum_paper", "pearl", "aluminum", 325, "#efece6", (239, 236, 230), RENDERS_DIR / "cut22b_dwm_pearl_aluminum_paper.png", False),
        ("liquid_walnut_dark", "liquid", "walnut", 325, "#12141a", (18, 20, 26), RENDERS_DIR / "cut22b_dwm_liquid_walnut_dark.png", True),
        ("holo_acrylic_dark", "holo", "acrylic", 325, "#12141a", (18, 20, 26), RENDERS_DIR / "cut22b_dwm_holo_acrylic_dark.png", False),
        ("holo_200_dark", "holo", "none", 250, "#12141a", (18, 20, 26), RENDERS_DIR / "cut22b_dwm_holo_200_dark.png", False),
    ]
    results = {}
    for args in cases:
        results[args[0]] = capture_case(*args)

    failed = [k for k, v in results.items() if not v]
    if failed:
        print(f"\n[dwm-2b] FAILED cases: {failed}", flush=True)
        sys.exit(1)
    print("\n[dwm-2b] ALL 4 LIVE DWM SCREENSHOTS PASSED!", flush=True)


if __name__ == "__main__":
    main()
