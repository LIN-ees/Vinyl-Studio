#!/usr/bin/env python3
"""Generate Vinyl Studio multi-size Windows icon (`assets/vinyl-studio.ico`).

Frames: 16, 20, 24, 32, 48, 64, 256 px
- <= 48 px: standard 32bpp straight-alpha BGRA DIB (maximum Win32/Explorer compatibility)
- 64, 256 px: PNG-compressed Vista+ ICO entries (keeps total .ico ~15-25 KB instead of >260 KB)
- Dual-background survival: medium-bright brushed silver outer bevel (#B4BCC6 -> #C4CBD4)
  around charcoal vinyl (#1B1E24) with Braun dark amber center label (#E39945).
- Optical simplification at <= 20 px: drops micro-grooves, thickens silver bevel & amber label,
  and centers a crisp 2x2 px spindle dot on even sizes (e.g. 20x20).
"""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 48, 64, 256]
PNG_SIZES = {48, 64, 256}

# Brand amber token shared with HUD dark theme (#E39945)
AMBER_R, AMBER_G, AMBER_B = 227.0, 153.0, 69.0


def clamp01(v: float) -> float:
    return 0.0 if v < 0.0 else (1.0 if v > 1.0 else v)


def smoothstep(e0: float, e1: float, x: float) -> float:
    t = clamp01((x - e0) / (e1 - e0))
    return t * t * (3.0 - 2.0 * t)


def lerp(a: float, b: float, t: float) -> float:
    return a + (b - a) * t


def sample_vinyl(u: float, v: float, sz: int) -> tuple[float, float, float, float]:
    """Sample normalized coordinates (u, v) in [-1, 1] (v up), returning straight RGBA [0, 1]."""
    r = math.hypot(u, v)
    px_unit = 2.0 / sz

    # Slightly smaller radius leaves a clean anti-aliased transparent halo
    outer_r = 0.94
    edge_aa = max(px_unit * 0.65, 0.012)
    mask = 1.0 - smoothstep(outer_r - edge_aa, outer_r + edge_aa, r)
    if mask <= 0.0:
        return (0.0, 0.0, 0.0, 0.0)

    light_x, light_y = -0.682, 0.731  # 10:30 top-left studio light
    inv_r = 1.0 / max(r, 1e-6)
    dx, dy = u * inv_r, v * inv_r
    ld = max(0.0, dx * light_x + dy * light_y)

    # Optical simplification for tiny tray/titlebar frames
    if sz <= 20:
        bevel_inner = 0.80
        label_r = 0.39
        spindle_r = 0.145 if sz % 2 == 0 else 0.12
    elif sz <= 24:
        bevel_inner = 0.84
        label_r = 0.36
        spindle_r = 0.105
    else:
        bevel_inner = 0.885
        label_r = 0.34
        spindle_r = 0.068

    # Medium-bright brushed silver rim (#B4BCC6 -> #C4CBD4 highlight, darker BR edge)
    rim_lo = (0.58, 0.61, 0.66)
    rim_mid = (0.706, 0.737, 0.776)  # #B4BCC6
    rim_hi = (0.769, 0.796, 0.831)  # #C4CBD4
    t_rim = clamp01(0.45 + 0.55 * (dx * light_x + dy * light_y))
    rim_r = lerp(rim_lo[0], rim_mid[0], t_rim)
    rim_g = lerp(rim_lo[1], rim_mid[1], t_rim)
    rim_b = lerp(rim_lo[2], rim_mid[2], t_rim)
    rim_r = lerp(rim_r, rim_hi[0], ld * ld * 0.65)
    rim_g = lerp(rim_g, rim_hi[1], ld * ld * 0.65)
    rim_b = lerp(rim_b, rim_hi[2], ld * ld * 0.65)

    # Charcoal vinyl body (#1B1E24)
    cr, cg, cb = 0.106, 0.118, 0.141

    if sz >= 32:
        # Subtle concentric grooves + 10:30 / 4:30 anisotropic bowtie sheen
        groove_zone = smoothstep(label_r + 0.015, label_r + 0.06, r) * (
            1.0 - smoothstep(bevel_inner - 0.06, bevel_inner - 0.01, r)
        )
        # Planar tangent dot H1/H2 for silky bowtie highlights (cleanly compressible in PNG)
        tx, ty = -dy, dx
        bow1 = max(0.0, 1.0 - abs(tx * light_x + ty * light_y))
        bow2 = max(0.0, 1.0 - abs(-tx * light_x - ty * light_y))
        satin = (pow(bow1, 10.0) * 0.28 + pow(bow2, 12.0) * 0.16) * groove_zone
        # Subtle track band dividers
        band = 0.032 if (0.50 < r < 0.518 or 0.68 < r < 0.696) else 0.0
        cr += satin * 0.96 - band * 0.55
        cg += satin * 0.97 - band * 0.55
        cb += satin * 1.00 - band * 0.55

    # Blend outer silver bevel ring over vinyl body
    bevel_aa = max(px_unit * 0.55, 0.012)
    bevel_mask = smoothstep(bevel_inner - bevel_aa, bevel_inner + bevel_aa, r)
    cr = lerp(cr, rim_r, bevel_mask)
    cg = lerp(cg, rim_g, bevel_mask)
    cb = lerp(cb, rim_b, bevel_mask)

    # Dark crisp recessed lip between bevel and vinyl on large icons
    if sz >= 32:
        lip_d = abs(r - bevel_inner) / 0.022
        lip = math.exp(-lip_d * lip_d) * 0.25
        cr *= 1.0 - lip
        cg *= 1.0 - lip
        cb *= 1.0 - lip

    # Warm Braun amber center label (#E39945)
    lbl_aa = max(px_unit * 0.6, 0.012)
    lbl_mask = 1.0 - smoothstep(label_r - lbl_aa, label_r + lbl_aa, r)
    if lbl_mask > 0.0:
        lr = AMBER_R / 255.0
        lg = AMBER_G / 255.0
        lb = AMBER_B / 255.0
        if sz >= 32:
            press = abs(r - label_r * 0.68) / 0.018
            press_sh = math.exp(-press * press) * 0.14
            shade = 0.92 + 0.14 * ld
            lr = lr * shade * (1.0 - press_sh)
            lg = lg * shade * (1.0 - press_sh)
            lb = lb * shade * (1.0 - press_sh)
            rim_in = smoothstep(label_r - 0.04, label_r, r) * 0.16
            lr *= 1.0 - rim_in
            lg *= 1.0 - rim_in
            lb *= 1.0 - rim_in
        else:
            shade = 0.96 + 0.08 * ld
            lr *= shade
            lg *= shade
            lb *= shade
        cr = lerp(cr, lr, lbl_mask)
        cg = lerp(cg, lg, lbl_mask)
        cb = lerp(cb, lb, lbl_mask)

    # Clean silver spindle dot
    sp_aa = max(px_unit * 0.45, 0.010)
    sp_mask = 1.0 - smoothstep(spindle_r - sp_aa, spindle_r + sp_aa, r)
    if sp_mask > 0.0:
        sr = lerp(0.76, 0.94, ld)
        sg = lerp(0.79, 0.95, ld)
        sb = lerp(0.83, 0.97, ld)
        cr = lerp(cr, sr, sp_mask)
        cg = lerp(cg, sg, sp_mask)
        cb = lerp(cb, sb, sp_mask)

    # Restrained brushed metallic tonearm silhouette on >= 32 px
    if sz >= 32:
        ax, ay = 0.68, 0.56
        bx, by = 0.50, -0.34
        vx, vy = bx - ax, by - ay
        wx, wy = u - ax, v - ay
        t = clamp01((wx * vx + wy * vy) / (vx * vx + vy * vy))
        d_arm = math.hypot(u - (ax + vx * t), v - (ay + vy * t)) - 0.026
        # Headshell stub angled inward
        hx, hy = 0.40, -0.44
        vhx, vhy = hx - bx, hy - by
        whx, why = u - bx, v - by
        th = clamp01((whx * vhx + why * vhy) / (vhx * vhx + vhy * vhy))
        d_head = math.hypot(u - (bx + vhx * th), v - (by + vhy * th)) - 0.036
        d_pivot = math.hypot(u - ax, v - ay) - 0.095
        d_total = min(d_arm, d_head, d_pivot)
        # Soft drop shadow offset down-right
        d_sh = min(
            math.hypot(u - 0.03 - (ax + vx * t), v + 0.03 - (ay + vy * t)) - 0.032,
            math.hypot(u - 0.03 - ax, v + 0.03 - ay) - 0.102,
        )
        sh_a = (1.0 - smoothstep(-0.01, 0.06, d_sh)) * 0.35
        cr *= 1.0 - sh_a
        cg *= 1.0 - sh_a
        cb *= 1.0 - sh_a
        arm_m = 1.0 - smoothstep(-0.012, 0.012, d_total)
        if arm_m > 0.0:
            ar = lerp(0.58, 0.86, ld)
            ag = lerp(0.61, 0.88, ld)
            ab = lerp(0.66, 0.91, ld)
            cr = lerp(cr, ar, arm_m)
            cg = lerp(cg, ag, arm_m)
            cb = lerp(cb, ab, arm_m)

    return (clamp01(cr), clamp01(cg), clamp01(cb), mask)


def render_rgba(sz: int) -> bytearray:
    """Render top-down straight RGBA bytes for a given square icon size."""
    ss = 4 if sz <= 32 else (3 if sz <= 64 else 2)
    out = bytearray(sz * sz * 4)
    inv_ss2 = 1.0 / (ss * ss)
    for py in range(sz):
        for px in range(sz):
            sum_a = 0.0
            sum_r = 0.0
            sum_g = 0.0
            sum_b = 0.0
            for sy in range(ss):
                fy = (py + (sy + 0.5) / ss) / sz
                v = 1.0 - 2.0 * fy
                for sx in range(ss):
                    fx = (px + (sx + 0.5) / ss) / sz
                    u = 2.0 * fx - 1.0
                    r, g, b, a = sample_vinyl(u, v, sz)
                    sum_a += a
                    sum_r += r * a
                    sum_g += g * a
                    sum_b += b * a
            idx = (py * sz + px) * 4
            avg_a = sum_a * inv_ss2
            if avg_a > 1e-6:
                out[idx] = int(round(clamp01(sum_r / sum_a) * 255.0))
                out[idx + 1] = int(round(clamp01(sum_g / sum_a) * 255.0))
                out[idx + 2] = int(round(clamp01(sum_b / sum_a) * 255.0))
                out[idx + 3] = int(round(clamp01(avg_a) * 255.0))

    # Crisp centered 2x2 spindle dot on 20x20 even grid (never shifts off-center)
    if sz == 20:
        for py in (9, 10):
            for px in (9, 10):
                idx = (py * sz + px) * 4
                out[idx] = 226
                out[idx + 1] = 230
                out[idx + 2] = 236
                out[idx + 3] = 255

    return out


def encode_png(sz: int, rgba: bytes | bytearray) -> bytes:
    """Pure-stdlib RGBA8 PNG encoder with Paeth row filtering for compact compression."""
    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    def paeth(a: int, b: int, c: int) -> int:
        p = a + b - c
        pa = abs(p - a)
        pb = abs(p - b)
        pc = abs(p - c)
        if pa <= pb and pa <= pc:
            return a
        return b if pb <= pc else c

    raw = bytearray()
    stride = sz * 4
    prev = bytes(stride)
    for y in range(sz):
        row = rgba[y * stride : (y + 1) * stride]
        raw.append(4)  # Paeth filter
        for x in range(stride):
            a = row[x - 4] if x >= 4 else 0
            b = prev[x]
            c = prev[x - 4] if x >= 4 else 0
            raw.append((row[x] - paeth(a, b, c)) & 0xFF)
        prev = row
    compressed = zlib.compress(bytes(raw), level=9)
    ihdr = struct.pack(">IIBBBBB", sz, sz, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", compressed) + chunk(b"IEND", b"")


def encode_dib_32bpp(sz: int, rgba: bytes | bytearray) -> bytes:
    """Encode bottom-up straight-alpha 32bpp BGRA DIB + zeroed 1bpp AND mask for ICO."""
    hdr = struct.pack(
        "<IIIHHIIIIII",
        40,  # biSize
        sz,  # biWidth
        sz * 2,  # biHeight (XOR + AND)
        1,  # biPlanes
        32,  # biBitCount
        0,  # biCompression (BI_RGB)
        sz * sz * 4,  # biSizeImage
        0,
        0,
        0,
        0,
    )
    xor = bytearray(sz * sz * 4)
    for y in range(sz):
        src_y = sz - 1 - y  # bottom-up DIB
        for x in range(sz):
            si = (src_y * sz + x) * 4
            di = (y * sz + x) * 4
            xor[di] = rgba[si + 2]  # B
            xor[di + 1] = rgba[si + 1]  # G
            xor[di + 2] = rgba[si]  # R
            xor[di + 3] = rgba[si + 3]  # A
    # AND mask row pitch must be 4-byte aligned
    and_row_bytes = ((sz + 31) // 32) * 4
    and_mask = bytes(and_row_bytes * sz)
    return hdr + bytes(xor) + and_mask


def build_ico(frames: list[tuple[int, bytes]]) -> bytes:
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries = bytearray()
    payload = bytearray()
    for sz, blob in frames:
        b_dim = 0 if sz >= 256 else sz
        entries.extend(struct.pack("<BBBBHHII", b_dim, b_dim, 0, 0, 1, 32, len(blob), offset))
        payload.extend(blob)
        offset += len(blob)
    return header + bytes(entries) + bytes(payload)


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    out_path = root / "assets" / "vinyl-studio.ico"
    out_path.parent.mkdir(parents=True, exist_ok=True)

    frames: list[tuple[int, bytes]] = []
    for sz in SIZES:
        rgba = render_rgba(sz)
        blob = encode_png(sz, rgba) if sz in PNG_SIZES else encode_dib_32bpp(sz, rgba)
        kind = "PNG" if sz in PNG_SIZES else "DIB32"
        print(f"  frame {sz:>3}x{sz:<3} ({kind:<5}): {len(blob):>6} B")
        frames.append((sz, blob))

    ico = build_ico(frames)
    out_path.write_bytes(ico)
    print(f"Wrote {out_path} ({len(ico):,} B, {len(frames)} frames)")

    # Export 256x256 Retina-sharp PNG badge for README / docs (single source of truth).
    png256_path = root / "assets" / "vinyl-studio-icon.png"
    png256_bytes = dict(frames)[256]
    png256_path.write_bytes(png256_bytes)
    print(f"Wrote {png256_path} ({len(png256_bytes):,} B, 256x256 PNG)")


if __name__ == "__main__":
    main()
