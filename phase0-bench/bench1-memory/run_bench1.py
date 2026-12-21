"""Phase 0 Bench 1: Process-Tree Memory Baseline (Edge App / WebView2 vs Native Win32).

Uses direct Win32 Toolhelp32 + GetProcessMemoryInfo (PROCESS_MEMORY_COUNTERS_EX) via ctypes:
zero WMI/PowerShell/tasklist overhead, sub-millisecond sampling, identical口径 across all 4 cases.
"""
from __future__ import annotations

import ctypes
import functools
import http.server
import json
import shutil
import socketserver
import statistics
import subprocess
import tempfile
import threading
import time
from ctypes import wintypes
from pathlib import Path

HERE = Path(__file__).resolve().parent
CHROME_PATH = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
EDGE_PATH = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
CSC_PATH = r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
NATIVE_CS = HERE / "widget_native.cs"
NATIVE_EXE = HERE / "widget_native.exe"

TH32CS_SNAPPROCESS = 0x00000002
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_VM_READ = 0x0010
PROCESS_TERMINATE = 0x0001
INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value


class PROCESSENTRY32(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("th32DefaultHeapID", ctypes.c_size_t),
        ("th32ModuleID", wintypes.DWORD),
        ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD),
        ("pcPriClassBase", ctypes.c_long),
        ("dwFlags", wintypes.DWORD),
        ("szExeFile", ctypes.c_char * 260),
    ]


class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]


k32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)
k32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
k32.OpenProcess.restype = wintypes.HANDLE
k32.Process32First.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32)]
k32.Process32Next.argtypes = [wintypes.HANDLE, ctypes.POINTER(PROCESSENTRY32)]
k32.CloseHandle.argtypes = [wintypes.HANDLE]
k32.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
psapi.GetProcessMemoryInfo.argtypes = [
    wintypes.HANDLE,
    ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX),
    wintypes.DWORD,
]


def get_process_tree_pids(root_pid: int) -> list[int]:
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if snap == INVALID_HANDLE_VALUE or not snap:
        return [root_pid]
    children: dict[int, list[int]] = {}
    alive: set[int] = set()
    try:
        pe = PROCESSENTRY32()
        pe.dwSize = ctypes.sizeof(PROCESSENTRY32)
        ok = k32.Process32First(snap, ctypes.byref(pe))
        while ok:
            pid = int(pe.th32ProcessID)
            ppid = int(pe.th32ParentProcessID)
            alive.add(pid)
            children.setdefault(ppid, []).append(pid)
            ok = k32.Process32Next(snap, ctypes.byref(pe))
    finally:
        k32.CloseHandle(snap)

    tree: list[int] = []
    queue = [root_pid]
    seen: set[int] = set()
    while queue:
        cur = queue.pop(0)
        if cur in seen:
            continue
        seen.add(cur)
        if cur in alive:
            tree.append(cur)
        for cid in children.get(cur, []):
            queue.append(cid)
    return tree


def sample_tree_memory(root_pid: int) -> dict:
    pids = get_process_tree_pids(root_pid)
    ws_total = 0
    priv_total = 0
    measured = 0
    for pid in pids:
        h = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
        if not h:
            h = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
        if not h:
            continue
        try:
            pmc = PROCESS_MEMORY_COUNTERS_EX()
            pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
            if psapi.GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
                ws_total += pmc.WorkingSetSize
                priv_total += pmc.PrivateUsage
                measured += 1
        finally:
            k32.CloseHandle(h)
    return {
        "count": measured,
        "treePids": pids,
        "wsMb": round(ws_total / (1024.0 * 1024.0), 2),
        "privMb": round(priv_total / (1024.0 * 1024.0), 2),
    }


def terminate_tree(root_pid: int):
    # Terminate children first, then root
    pids = list(reversed(get_process_tree_pids(root_pid)))
    for pid in pids:
        h = k32.OpenProcess(PROCESS_TERMINATE, False, pid)
        if h:
            k32.TerminateProcess(h, 1)
            k32.CloseHandle(h)


HTTP_HITS: list[str] = []


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        HTTP_HITS.append(self.path)
        return super().do_GET()

    def log_message(self, fmt, *args):
        pass


def start_server(directory: Path):
    handler = functools.partial(QuietHandler, directory=str(directory))
    httpd = socketserver.ThreadingTCPServer(("127.0.0.1", 0), handler)
    port = httpd.server_address[1]
    t = threading.Thread(target=httpd.serve_forever, daemon=True)
    t.start()
    return httpd, port


def run_chromium_case(
    name: str,
    app_url: str,
    extra_flags: list[str],
    expect_http_path: str | None = None,
    warmup_s: float = 5.0,
    samples: int = 8,
) -> dict:
    print(f"[bench1] running {name} ...", flush=True)
    HTTP_HITS.clear()
    user_dir = Path(tempfile.mkdtemp(prefix="vinyl_b1_"))
    cmd = [
        CHROME_PATH,
        f"--user-data-dir={user_dir}",
        f"--app={app_url}",
        "--window-size=360,360",
        "--no-sandbox",
        "--disable-gpu-sandbox",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-default-apps",
        "--disable-extensions",
        "--disable-sync",
    ] + extra_flags

    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    ws_series: list[float] = []
    priv_series: list[float] = []
    cnt_series: list[int] = []
    hits_seen: list[str] = []
    try:
        # Wait deterministically until page loads (up to 15s) before steady-state sampling
        deadline = time.time() + 15.0
        while time.time() < deadline:
            if expect_http_path is None:
                if time.time() > deadline - 10.0 and sample_tree_memory(proc.pid)["count"] >= 4:
                    break
            elif any(expect_http_path in h for h in HTTP_HITS):
                break
            time.sleep(0.25)
        time.sleep(warmup_s)
        for _ in range(samples):
            snap = sample_tree_memory(proc.pid)
            if snap["count"] > 0:
                ws_series.append(float(snap["wsMb"]))
                priv_series.append(float(snap["privMb"]))
                cnt_series.append(int(snap["count"]))
            time.sleep(1.0)
        hits_seen = list(HTTP_HITS)
    finally:
        terminate_tree(proc.pid)
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()
        time.sleep(0.6)
        shutil.rmtree(user_dir, ignore_errors=True)

    http_ok = True if expect_http_path is None else any(expect_http_path in h for h in hits_seen)
    if not ws_series or not http_ok:
        return {
            "name": name,
            "ok": False,
            "httpHits": hits_seen,
            "error": (
                f"expected HTTP hit {expect_http_path} not seen (hits={hits_seen})"
                if not http_ok
                else "no readable chrome processes observed via Win32 Toolhelp32"
            ),
            "procCountMedian": 0,
            "wsMbMedian": 0.0,
            "wsMbPeak": 0.0,
            "privMbMedian": 0.0,
            "privMbPeak": 0.0,
        }
    res = {
        "name": name,
        "ok": True,
        "httpHits": hits_seen,
        "procCountMedian": int(statistics.median(cnt_series)),
        "wsMbMedian": round(float(statistics.median(ws_series)), 2),
        "wsMbPeak": round(float(max(ws_series)), 2),
        "privMbMedian": round(float(statistics.median(priv_series)), 2),
        "privMbPeak": round(float(max(priv_series)), 2),
        "samples": len(ws_series),
        "wsSeries": ws_series,
        "privSeries": priv_series,
    }
    print(
        f"  -> procs={res['procCountMedian']} hits={len(hits_seen)} "
        f"WS={res['wsMbMedian']}MB (peak {res['wsMbPeak']}) "
        f"Private={res['privMbMedian']}MB (peak {res['privMbPeak']})",
        flush=True,
    )
    return res


def compile_and_run_native() -> dict:
    print("[bench1] compiling widget_native.cs (C# 5) ...", flush=True)
    cp = subprocess.run(
        [
            CSC_PATH, "/nologo", "/optimize+", "/target:winexe",
            "/r:System.Windows.Forms.dll", "/r:System.Drawing.dll",
            f"/out:{NATIVE_EXE}", str(NATIVE_CS),
        ],
        capture_output=True, text=True,
    )
    if cp.returncode != 0:
        raise RuntimeError(f"csc compile failed:\n{cp.stdout}\n{cp.stderr}")

    out_file = HERE / "_native_mem_tmp.json"
    if out_file.exists():
        out_file.unlink()
    print("[bench1] running widget_native.exe (10s @ 30fps UpdateLayeredWindow) ...", flush=True)
    proc = subprocess.Popen([str(NATIVE_EXE), "--seconds=10", f"--out={out_file}"])
    ws_series: list[float] = []
    priv_series: list[float] = []
    time.sleep(2.0)
    while proc.poll() is None:
        snap = sample_tree_memory(proc.pid)
        if snap["count"] > 0:
            ws_series.append(float(snap["wsMb"]))
            priv_series.append(float(snap["privMb"]))
        time.sleep(1.0)
    proc.wait(timeout=10)

    internal = json.loads(out_file.read_text(encoding="utf-8")) if out_file.exists() else {}
    if out_file.exists():
        out_file.unlink()

    res = {
        "name": "(B) Native Win32 Layered Transparent Widget",
        "ok": bool(ws_series),
        "procCountMedian": 1,
        "wsMbMedian": round(float(statistics.median(ws_series)), 2) if ws_series else float(internal.get("workingSetMb", 0)),
        "wsMbPeak": round(float(max(ws_series)), 2) if ws_series else float(internal.get("workingSetMb", 0)),
        "privMbMedian": round(float(statistics.median(priv_series)), 2) if priv_series else float(internal.get("privateMb", 0)),
        "privMbPeak": round(float(max(priv_series)), 2) if priv_series else float(internal.get("privateMb", 0)),
        "samples": len(ws_series),
        "framesRendered": internal.get("frames", 0),
        "elapsedSec": internal.get("elapsedSec", 0),
    }
    print(
        f"  -> procs=1 WS={res['wsMbMedian']}MB (peak {res['wsMbPeak']}) "
        f"Private={res['privMbMedian']}MB frames={res['framesRendered']}",
        flush=True,
    )
    return res


def main():
    httpd, port = start_server(HERE)
    cases = []
    try:
        cases.append(run_chromium_case(
            "(A0) Chrome App Blank Floor (about:blank)",
            "about:blank",
            [],
            expect_http_path=None,
        ))
        cases.append(run_chromium_case(
            "(A1) Chrome App Heavy 7-Pass + SPA-Sim",
            f"http://127.0.0.1:{port}/widget_heavy_spa.html",
            ["--use-gl=angle", "--use-angle=d3d11", "--ignore-gpu-blocklist"],
            expect_http_path="/widget_heavy_spa.html",
        ))
        cases.append(run_chromium_case(
            "(A2) Chrome App Vanilla Zero-Framework + 1-Pass",
            f"http://127.0.0.1:{port}/widget_vanilla.html",
            [
                "--use-gl=angle", "--use-angle=d3d11", "--ignore-gpu-blocklist",
                "--js-flags=--max-old-space-size=64",
            ],
            expect_http_path="/widget_vanilla.html",
        ))
    finally:
        httpd.shutdown()

    cases.append(compile_and_run_native())

    a2 = next((c for c in cases if c["name"].startswith("(A2)")), None)
    b = next((c for c in cases if c["name"].startswith("(B)")), None)
    verdict = "PENDING"
    if a2 and a2["ok"]:
        verdict = (
            "PIVOT_TO_NATIVE_WGPU_WIDGET"
            if a2["wsMbMedian"] > 85.0
            else "WEBVIEW_VANILLA_OK"
        )
    ratio = round(a2["wsMbMedian"] / b["wsMbMedian"], 2) if (a2 and b and b["wsMbMedian"] > 0) else 0.0

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "note": (
            "Edge --app refused to load local pages inside the test sandbox (hits=[] even with --no-sandbox, "
            "though its browser shell still occupied ~267.7 MB WS across 13 processes). Chrome --app with HTTP hit "
            "verification was therefore used to measure the real Chromium multi-process runtime floor (--no-sandbox "
            "was required solely inside the sandboxed test harness). Note that embedded Tauri v2 WebView2 is leaner "
            "than a full Chrome browser shell, so exact WebView2 vs winit+wgpu RSS should be re-verified after Rust install. "
            "Native Win32 UpdateLayeredWindow serves as the zero-Chromium lower-bound proxy."
        ),
        "cases": cases,
        "a2_vs_native_ws_ratio": ratio,
        "gate_threshold_ws_mb": 85.0,
        "verdict": verdict,
    }
    out_json = HERE / "bench1_results.json"
    out_json.write_text(json.dumps(payload, indent=2), encoding="utf-8")
    print(f"[bench1] verdict={verdict} (A2/Native WS ratio={ratio}x)")
    print(f"[bench1] wrote {out_json}")


if __name__ == "__main__":
    main()
