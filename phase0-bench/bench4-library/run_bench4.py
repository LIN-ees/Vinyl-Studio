"""Phase 0 Bench 4: Local Music Library Cold & Hot Incremental Scan Speedup Proof.

Creates 500 synthetic albums x 10 tracks = 5,000 files with embedded valid 300x300 JPEG covers
(10% shared compilation covers to test global BLAKE2b content-hash dedup).
Compares:
  - Baseline (Naive): single-threaded per-track JPEG decode + OKLab K-Means++ + thumbnail resize + SQLite autocommit INSERT
  - Optimized: album-grouped cover extract + BLAKE2b global dedup + ThreadPoolExecutor parallel image/OKLab + SQLite WAL batch executemany
  - Hot Incremental Rescan: (path, mtime_ns, size) diff with 3 mutated files
Always cleans up _tmp_lib and temp SQLite databases in finally:.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import sqlite3
import struct
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
TMP_LIB = HERE / "_tmp_lib"
MAGIC = b"VNL1"
NUM_ALBUMS = 500
TRACKS_PER_ALBUM = 10
UNIQUE_COVERS = 450  # 10% shared covers across compilations


def make_jpeg_cover(idx: int) -> bytes:
    """Generate a realistic 300x300 JPEG cover (~18-28 KB with gradients & shapes)."""
    rng = np.random.default_rng(idx + 1000)
    base = rng.integers(25, 220, size=(3,), dtype=np.int32)
    accent = rng.integers(25, 240, size=(3,), dtype=np.int32)
    yy, xx = np.mgrid[0:300, 0:300].astype(np.float32) / 300.0
    t = np.clip(0.55 * xx + 0.45 * yy, 0.0, 1.0)[..., None]
    arr = base * (1.0 - t) + accent * t
    noise = rng.normal(0.0, 10.0, size=(300, 300, 3))
    arr = np.clip(arr + noise, 0, 255).astype(np.uint8)
    img = Image.fromarray(arr, mode="RGB")
    draw = ImageDraw.Draw(img)
    r = 45 + (idx % 5) * 14
    cx, cy = 150 + ((idx % 7) - 3) * 14, 150 + ((idx % 5) - 2) * 14
    draw.ellipse((cx - r, cy - r, cx + r, cy + r), outline=(250, 245, 232), width=5)
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=88)
    return buf.getvalue()


def write_track_file(path: Path, meta: dict, cover_bytes: bytes):
    meta_bytes = json.dumps(meta).encode("utf-8")
    # Header: MAGIC(4) + meta_len(u32) + cover_len(u32) + meta + cover + tiny audio stub
    header = MAGIC + struct.pack("<II", len(meta_bytes), len(cover_bytes))
    with open(path, "wb") as f:
        f.write(header)
        f.write(meta_bytes)
        f.write(cover_bytes)
        f.write(b"\x00" * 128)


def read_track_meta_and_cover(path: Path, load_cover: bool = True) -> tuple[dict, bytes]:
    with open(path, "rb") as f:
        head = f.read(12)
        if head[:4] != MAGIC:
            raise ValueError(f"bad magic: {path}")
        meta_len, cover_len = struct.unpack("<II", head[4:12])
        meta = json.loads(f.read(meta_len).decode("utf-8"))
        cover = f.read(cover_len) if load_cover else b""
    return meta, cover


def oklab_palette_from_cover(cover_bytes: bytes, thumb_out: Path | None = None) -> tuple[str, list[list[float]]]:
    """Decode JPEG -> 64x64 OKLab K-Means++ (k=3) -> 512x512 thumbnail cache."""
    digest = hashlib.blake2b(cover_bytes, digest_size=16).hexdigest()
    img = Image.open(io.BytesIO(cover_bytes)).convert("RGB")
    small = np.asarray(img.resize((64, 64), Image.Resampling.BILINEAR), dtype=np.float32) / 255.0
    # sRGB -> linear -> OKLab (vectorized numpy)
    lin = np.where(small <= 0.04045, small / 12.92, ((small + 0.055) / 1.055) ** 2.4)
    r, g, b = lin[..., 0], lin[..., 1], lin[..., 2]
    l = np.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
    m = np.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
    s = np.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
    L = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
    A = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
    B = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
    pts = np.stack([L, A, B], axis=-1).reshape(-1, 3)
    # Deterministic k=3 kmeans (6 iterations)
    c = np.array([pts[len(pts) // 4], pts[len(pts) // 2], pts[3 * len(pts) // 4]], dtype=np.float32)
    for _ in range(6):
        d2 = np.sum((pts[:, None, :] - c[None, :, :]) ** 2, axis=-1)
        labels = np.argmin(d2, axis=1)
        for k in range(3):
            mask = labels == k
            if np.any(mask):
                c[k] = pts[mask].mean(axis=0)
    c = c[np.argsort(c[:, 0])]
    if thumb_out is not None:
        img.resize((512, 512), Image.Resampling.BILINEAR).save(thumb_out, format="JPEG", quality=85)
    return digest, [[round(float(x), 4) for x in row] for row in c]


def init_db(db_path: Path, wal: bool) -> sqlite3.Connection:
    if db_path.exists():
        db_path.unlink()
    conn = sqlite3.connect(str(db_path), isolation_level=None if not wal else "")
    if wal:
        conn.execute("PRAGMA journal_mode=WAL;")
        conn.execute("PRAGMA synchronous=NORMAL;")
    conn.execute(
        "CREATE TABLE albums (album_id TEXT PRIMARY KEY, artist TEXT, title TEXT, cover_hash TEXT, palette_json TEXT)"
    )
    conn.execute(
        "CREATE TABLE tracks (path TEXT PRIMARY KEY, album_id TEXT, title TEXT, track_no INT, "
        "duration_ms INT, bitrate INT, mtime_ns INT, size INT, cover_hash TEXT)"
    )
    return conn


def generate_library() -> float:
    t0 = time.perf_counter()
    if TMP_LIB.exists():
        shutil.rmtree(TMP_LIB)
    TMP_LIB.mkdir(parents=True)
    # Pre-generate 450 unique covers; albums 450..499 reuse covers to mimic compilations
    covers = [make_jpeg_cover(i) for i in range(UNIQUE_COVERS)]
    for a in range(NUM_ALBUMS):
        adir = TMP_LIB / f"album_{a:04d}"
        adir.mkdir()
        cover = covers[a if a < UNIQUE_COVERS else (a % 50)]
        for t in range(TRACKS_PER_ALBUM):
            meta = {
                "album_id": f"alb_{a:04d}",
                "artist": f"Artist {a % 120:03d}",
                "album": f"Midnight Record {a:04d}",
                "title": f"Track {t + 1:02d} — Movement {a % 9}",
                "track_no": t + 1,
                "duration_ms": 180000 + ((a * 17 + t * 31) % 140) * 1000,
                "bitrate": 1411 if (a % 3 == 0) else 320,
            }
            write_track_file(adir / f"{t + 1:02d}_track.vnl", meta, cover)
    return time.perf_counter() - t0


def run_baseline_naive(db_path: Path, thumb_dir: Path) -> dict:
    thumb_dir.mkdir(parents=True, exist_ok=True)
    conn = init_db(db_path, wal=False)
    t0 = time.perf_counter()
    img_decodes = 0
    albums_seen = set()
    for root, _, files in os.walk(TMP_LIB):
        for fname in sorted(files):
            if not fname.endswith(".vnl"):
                continue
            fpath = Path(root) / fname
            st = fpath.stat()
            meta, cover = read_track_meta_and_cover(fpath, load_cover=True)
            thumb_out = thumb_dir / f"{meta['album_id']}_{meta['track_no']}.jpg"
            digest, palette = oklab_palette_from_cover(cover, thumb_out)
            img_decodes += 1
            if meta["album_id"] not in albums_seen:
                albums_seen.add(meta["album_id"])
                conn.execute(
                    "INSERT OR REPLACE INTO albums VALUES (?,?,?,?,?)",
                    (meta["album_id"], meta["artist"], meta["album"], digest, json.dumps(palette)),
                )
            conn.execute(
                "INSERT OR REPLACE INTO tracks VALUES (?,?,?,?,?,?,?,?,?)",
                (
                    str(fpath), meta["album_id"], meta["title"], meta["track_no"],
                    meta["duration_ms"], meta["bitrate"], st.st_mtime_ns, st.st_size, digest,
                ),
            )
    elapsed = time.perf_counter() - t0
    tracks_cnt = conn.execute("SELECT COUNT(*) FROM tracks").fetchone()[0]
    albums_cnt = conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0]
    conn.close()
    return {
        "mode": "baseline_naive_serial",
        "elapsed_s": round(elapsed, 3),
        "tracks": tracks_cnt,
        "albums": albums_cnt,
        "image_decodes": img_decodes,
        "unique_cover_hashes": len(albums_seen),
    }


def run_optimized_cold(db_path: Path, thumb_dir: Path) -> dict:
    thumb_dir.mkdir(parents=True, exist_ok=True)
    conn = init_db(db_path, wal=True)
    t0 = time.perf_counter()

    # Step 1: Collect files grouped by album directory
    album_dirs = sorted(p for p in TMP_LIB.iterdir() if p.is_dir())
    track_rows = []
    unique_covers: dict[str, bytes] = {}
    album_meta_map: dict[str, tuple[str, str, str]] = {}

    def scan_album_dir(adir: Path):
        files = sorted(p for p in adir.iterdir() if p.suffix == ".vnl")
        local_rows = []
        cover_hash = None
        cover_bytes = None
        aid = artist = atitle = ""
        for idx, fpath in enumerate(files):
            st = fpath.stat()
            meta, cov = read_track_meta_and_cover(fpath, load_cover=(idx == 0))
            if idx == 0:
                cover_bytes = cov
                cover_hash = hashlib.blake2b(cov, digest_size=16).hexdigest()
                aid, artist, atitle = meta["album_id"], meta["artist"], meta["album"]
            local_rows.append((
                str(fpath), meta["album_id"], meta["title"], meta["track_no"],
                meta["duration_ms"], meta["bitrate"], st.st_mtime_ns, st.st_size, cover_hash,
            ))
        return aid, artist, atitle, cover_hash, cover_bytes, local_rows

    workers = min(8, os.cpu_count() or 4)
    with ThreadPoolExecutor(max_workers=workers) as ex:
        for aid, artist, atitle, chash, cbytes, lrows in ex.map(scan_album_dir, album_dirs):
            album_meta_map[aid] = (artist, atitle, chash)
            if chash not in unique_covers:
                unique_covers[chash] = cbytes
            track_rows.extend(lrows)

    # Step 2: Parallel OKLab + thumbnail generation ONLY for globally unique cover hashes
    def process_unique_cover(item: tuple[str, bytes]):
        chash, cbytes = item
        thumb_out = thumb_dir / f"{chash}.jpg"
        _, pal = oklab_palette_from_cover(cbytes, thumb_out)
        return chash, json.dumps(pal)

    palettes: dict[str, str] = {}
    with ThreadPoolExecutor(max_workers=workers) as ex:
        for chash, pal_json in ex.map(process_unique_cover, unique_covers.items()):
            palettes[chash] = pal_json

    album_rows = [
        (aid, artist, atitle, chash, palettes[chash])
        for aid, (artist, atitle, chash) in album_meta_map.items()
    ]

    # Step 3: Single WAL batch transaction
    conn.execute("BEGIN;")
    conn.executemany("INSERT OR REPLACE INTO albums VALUES (?,?,?,?,?)", album_rows)
    conn.executemany("INSERT OR REPLACE INTO tracks VALUES (?,?,?,?,?,?,?,?,?)", track_rows)
    conn.execute("COMMIT;")

    elapsed = time.perf_counter() - t0
    tracks_cnt = conn.execute("SELECT COUNT(*) FROM tracks").fetchone()[0]
    albums_cnt = conn.execute("SELECT COUNT(*) FROM albums").fetchone()[0]
    conn.close()
    return {
        "mode": "optimized_parallel_dedup_wal",
        "elapsed_s": round(elapsed, 3),
        "tracks": tracks_cnt,
        "albums": albums_cnt,
        "image_decodes": len(unique_covers),
        "unique_cover_hashes": len(unique_covers),
        "workers": workers,
    }


def run_hot_incremental(db_path: Path) -> dict:
    # Mutate exactly 3 track files (update mtime & size)
    mutated_paths = [
        TMP_LIB / "album_0005" / "01_track.vnl",
        TMP_LIB / "album_0123" / "04_track.vnl",
        TMP_LIB / "album_0499" / "10_track.vnl",
    ]
    for mp in mutated_paths:
        with open(mp, "ab") as f:
            f.write(b"MOD!")
    conn = sqlite3.connect(str(db_path))
    t0 = time.perf_counter()
    existing = {
        row[0]: (row[1], row[2])
        for row in conn.execute("SELECT path, mtime_ns, size FROM tracks").fetchall()
    }
    changed = []
    for root, _, files in os.walk(TMP_LIB):
        for fname in files:
            if not fname.endswith(".vnl"):
                continue
            full = os.path.join(root, fname)
            st = os.stat(full)
            prev = existing.get(full)
            if prev is None or prev[0] != st.st_mtime_ns or prev[1] != st.st_size:
                changed.append((st.st_mtime_ns, st.st_size, full))
    if changed:
        conn.execute("BEGIN;")
        conn.executemany("UPDATE tracks SET mtime_ns=?, size=? WHERE path=?", changed)
        conn.execute("COMMIT;")
    elapsed_ms = (time.perf_counter() - t0) * 1000.0
    conn.close()
    return {
        "mode": "hot_incremental_rescan",
        "elapsed_ms": round(elapsed_ms, 2),
        "total_files_checked": len(existing),
        "mutated_detected": len(changed),
        "expected_mutated": len(mutated_paths),
        "exact_match": len(changed) == len(mutated_paths),
    }


def main():
    base_db = HERE / "_base.db"
    opt_db = HERE / "_opt.db"
    base_thumbs = HERE / "_thumbs_base"
    opt_thumbs = HERE / "_thumbs_opt"
    try:
        print(f"[bench4] generating {NUM_ALBUMS} albums x {TRACKS_PER_ALBUM} tracks = {NUM_ALBUMS * TRACKS_PER_ALBUM} files ...", flush=True)
        gen_s = generate_library()
        disk_mb = sum(p.stat().st_size for p in TMP_LIB.rglob("*") if p.is_file()) / (1024 ** 2)
        print(f"[bench4] generated {disk_mb:.1f} MB in {gen_s:.2f}s", flush=True)

        print("[bench4] running baseline naive serial scan ...", flush=True)
        base = run_baseline_naive(base_db, base_thumbs)
        print(f"  -> {base['elapsed_s']}s | decodes={base['image_decodes']} | tracks={base['tracks']}", flush=True)

        print("[bench4] running optimized parallel + BLAKE2b dedup + WAL batch scan ...", flush=True)
        opt = run_optimized_cold(opt_db, opt_thumbs)
        print(f"  -> {opt['elapsed_s']}s | decodes={opt['image_decodes']} | tracks={opt['tracks']}", flush=True)

        print("[bench4] running hot incremental rescan (3 mutated files) ...", flush=True)
        hot = run_hot_incremental(opt_db)
        print(f"  -> {hot['elapsed_ms']}ms | detected={hot['mutated_detected']}/{hot['expected_mutated']}", flush=True)

        # Hard bottom-line assertions
        assert base["tracks"] == opt["tracks"] == NUM_ALBUMS * TRACKS_PER_ALBUM
        assert base["albums"] == opt["albums"] == NUM_ALBUMS
        assert hot["exact_match"], "Hot incremental scan failed to detect exact mutated files!"

        cold_speedup = round(base["elapsed_s"] / opt["elapsed_s"], 2) if opt["elapsed_s"] > 0 else 0.0
        hot_speedup = round((base["elapsed_s"] * 1000.0) / hot["elapsed_ms"], 1) if hot["elapsed_ms"] > 0 else 0.0
        decode_reduction = round(base["image_decodes"] / opt["image_decodes"], 2)

        payload = {
            "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
            "library_albums": NUM_ALBUMS,
            "library_tracks": NUM_ALBUMS * TRACKS_PER_ALBUM,
            "library_disk_mb": round(disk_mb, 1),
            "baseline": base,
            "optimized_cold": opt,
            "hot_incremental": hot,
            "speedups": {
                "cold_scan_speedup_x": cold_speedup,
                "hot_vs_baseline_cold_x": hot_speedup,
                "image_decode_reduction_x": decode_reduction,
            },
            "assertions_passed": True,
        }
        out_json = HERE / "bench4_results.json"
        out_json.write_text(json.dumps(payload, indent=2), encoding="utf-8")
        print(f"[bench4] cold speedup={cold_speedup}x | hot vs base={hot_speedup}x | decodes={decode_reduction}x")
        print(f"[bench4] wrote {out_json}")
    finally:
        for p in [TMP_LIB, base_thumbs, opt_thumbs]:
            if p.exists():
                shutil.rmtree(p, ignore_errors=True)
        for db in [base_db, opt_db, Path(str(opt_db) + "-wal"), Path(str(opt_db) + "-shm")]:
            if db.exists():
                db.unlink(missing_ok=True)
        print("[bench4] cleaned up all temporary library & db files", flush=True)


if __name__ == "__main__":
    main()
