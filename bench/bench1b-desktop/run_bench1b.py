"""Cut 2.1 (Bench 1b): Real Desktop Shell Showdown Harness.

Measures on identical physical 512x512 DirectComposition Intel UHD windows:
  - A1: Minimal WebView2 (DirectComposition) hosting Cut 1.6b dist/ (PRISM / holo_glitter)
  - A2: Minimal WebView2 (DirectComposition) pure CSS 6 RPM rotation (ZERO WebGL2/ANGLE)
  - B : Native winit + wgpu (DX12 DxgiFromVisual, MemoryHints::MemoryUsage) equal-resource placeholder

Exact Windows 11 metrics:
  - Process-tree Private Working Set (USS) via PROCESS_MEMORY_COUNTERS_EX2 (no msedge.dll double-count!)
  - Process-tree Private Commit (PrivateUsage) & Total Working Set reference
  - Dynamic PDH English wildcard GPU counters: Dedicated VRAM, Shared VRAM, GPU 3D %
  - Process-tree CPU % (single-core & system-wide)
  - Cold-start first-frame ms, actual FPS per stage, TrySuspend/Resume ms, and 5s graceful exit test
"""
from __future__ import annotations

import ctypes
import ctypes.wintypes as w
import json
import os
import re
import shutil
import statistics
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
B1B_DIR = Path(__file__).resolve().parent
TARGET_REL = B1B_DIR / "target" / "release"
WV2_EXE = TARGET_REL / "wv2-bench.exe"
WGPU_EXE = TARGET_REL / "wgpu-bench.exe"
DIST_DIR = ROOT / "apps" / "lookdev-studio" / "dist"
A2_DIR = B1B_DIR / "a2_css"

k32 = ctypes.WinDLL("kernel32", use_last_error=True)
pdh = ctypes.WinDLL("pdh", use_last_error=True)

PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010
TH32CS_SNAPPROCESS = 0x00000002
JOB_OBJECT_BASIC_PROCESS_ID_LIST = 3
JOB_OBJECT_EXTENDED_LIMIT_INFORMATION = 9
JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000
PDH_FMT_DOUBLE = 0x00000200
PDH_MORE_DATA = 0x800007D2

PID_RE = re.compile(r"pid_(\d+)_", re.IGNORECASE)
LOGICAL_CPUS = os.cpu_count() or 1


class PMC_EX2(ctypes.Structure):
    _fields_ = [
        ("cb", w.DWORD),
        ("PageFaultCount", w.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
        ("PrivateWorkingSetSize", ctypes.c_size_t),
        ("SharedCommitUsage", ctypes.c_uint64),
    ]


class FILETIME(ctypes.Structure):
    _fields_ = [("dwLowDateTime", w.DWORD), ("dwHighDateTime", w.DWORD)]


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", w.DWORD),
        ("cntUsage", w.DWORD),
        ("th32ProcessID", w.DWORD),
        ("th32DefaultHeapID", ctypes.c_size_t),
        ("th32ModuleID", w.DWORD),
        ("cntThreads", w.DWORD),
        ("th32ParentProcessID", w.DWORD),
        ("pcPriClassBase", ctypes.c_long),
        ("dwFlags", w.DWORD),
        ("szExeFile", w.WCHAR * 260),
    ]


class IO_COUNTERS(ctypes.Structure):
    _fields_ = [
        ("ReadOperationCount", ctypes.c_uint64),
        ("WriteOperationCount", ctypes.c_uint64),
        ("OtherOperationCount", ctypes.c_uint64),
        ("ReadTransferCount", ctypes.c_uint64),
        ("WriteTransferCount", ctypes.c_uint64),
        ("OtherTransferCount", ctypes.c_uint64),
    ]


class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("PerProcessUserTimeLimit", ctypes.c_int64),
        ("PerJobUserTimeLimit", ctypes.c_int64),
        ("LimitFlags", w.DWORD),
        ("MinimumWorkingSetSize", ctypes.c_size_t),
        ("MaximumWorkingSetSize", ctypes.c_size_t),
        ("ActiveProcessLimit", w.DWORD),
        ("Affinity", ctypes.c_size_t),
        ("PriorityClass", w.DWORD),
        ("SchedulingClass", w.DWORD),
    ]


class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION),
        ("IoInfo", IO_COUNTERS),
        ("ProcessMemoryLimit", ctypes.c_size_t),
        ("JobMemoryLimit", ctypes.c_size_t),
        ("PeakProcessMemoryUsed", ctypes.c_size_t),
        ("PeakJobMemoryUsed", ctypes.c_size_t),
    ]


class PDH_FMT_COUNTERVALUE_ITEM_W(ctypes.Structure):
    _fields_ = [
        ("szName", w.LPWSTR),
        ("CStatus", w.DWORD),
        ("doubleValue", ctypes.c_double),
    ]


k32.CreateJobObjectW.argtypes = [ctypes.c_void_p, w.LPCWSTR]
k32.CreateJobObjectW.restype = ctypes.c_void_p
k32.SetInformationJobObject.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, w.DWORD]
k32.SetInformationJobObject.restype = w.BOOL
k32.AssignProcessToJobObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
k32.AssignProcessToJobObject.restype = w.BOOL
k32.QueryInformationJobObject.argtypes = [
    ctypes.c_void_p,
    ctypes.c_int,
    ctypes.c_void_p,
    w.DWORD,
    ctypes.POINTER(w.DWORD),
]
k32.QueryInformationJobObject.restype = w.BOOL
k32.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
k32.OpenProcess.restype = ctypes.c_void_p
k32.CloseHandle.argtypes = [ctypes.c_void_p]
k32.CloseHandle.restype = w.BOOL
k32.K32GetProcessMemoryInfo.argtypes = [ctypes.c_void_p, ctypes.c_void_p, w.DWORD]
k32.K32GetProcessMemoryInfo.restype = w.BOOL
k32.GetProcessTimes.argtypes = [
    ctypes.c_void_p,
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
    ctypes.POINTER(FILETIME),
]
k32.GetProcessTimes.restype = w.BOOL
k32.CreateToolhelp32Snapshot.argtypes = [w.DWORD, w.DWORD]
k32.CreateToolhelp32Snapshot.restype = ctypes.c_void_p
k32.Process32FirstW.argtypes = [ctypes.c_void_p, ctypes.POINTER(PROCESSENTRY32W)]
k32.Process32FirstW.restype = w.BOOL
k32.Process32NextW.argtypes = [ctypes.c_void_p, ctypes.POINTER(PROCESSENTRY32W)]
k32.Process32NextW.restype = w.BOOL

pdh.PdhOpenQueryW.argtypes = [w.LPCWSTR, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
pdh.PdhOpenQueryW.restype = ctypes.c_ulong
pdh.PdhAddEnglishCounterW.argtypes = [ctypes.c_void_p, w.LPCWSTR, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
pdh.PdhAddEnglishCounterW.restype = ctypes.c_ulong
pdh.PdhCollectQueryData.argtypes = [ctypes.c_void_p]
pdh.PdhCollectQueryData.restype = ctypes.c_ulong
pdh.PdhGetFormattedCounterArrayW.argtypes = [
    ctypes.c_void_p,
    w.DWORD,
    ctypes.POINTER(w.DWORD),
    ctypes.POINTER(w.DWORD),
    ctypes.c_void_p,
]
pdh.PdhGetFormattedCounterArrayW.restype = ctypes.c_ulong
pdh.PdhCloseQuery.argtypes = [ctypes.c_void_p]
pdh.PdhCloseQuery.restype = ctypes.c_ulong


class JobHandle:
    def __init__(self) -> None:
        self.handle = k32.CreateJobObjectW(None, None)
        if not self.handle:
            raise OSError(f"CreateJobObjectW failed: {ctypes.get_last_error()}")
        info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        ok = k32.SetInformationJobObject(
            self.handle,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
            ctypes.byref(info),
            ctypes.sizeof(info),
        )
        if not ok:
            raise OSError(f"SetInformationJobObject failed: {ctypes.get_last_error()}")

    def assign(self, pid: int) -> bool:
        hp = k32.OpenProcess(0x0101 | 0x0400, False, pid)  # TERMINATE | SET_QUOTA | QUERY_INFO
        if not hp:
            return False
        try:
            return bool(k32.AssignProcessToJobObject(self.handle, hp))
        finally:
            k32.CloseHandle(hp)

    def pids(self) -> set[int]:
        count = 256
        buf_size = 8 + count * ctypes.sizeof(ctypes.c_size_t)
        buf = ctypes.create_string_buffer(buf_size)
        ret = w.DWORD(0)
        if not k32.QueryInformationJobObject(
            self.handle, JOB_OBJECT_BASIC_PROCESS_ID_LIST, buf, buf_size, ctypes.byref(ret)
        ):
            return set()
        n = ctypes.c_uint32.from_buffer(buf, 4).value
        out = set()
        for i in range(min(n, count)):
            pid = ctypes.c_size_t.from_buffer(buf, 8 + i * ctypes.sizeof(ctypes.c_size_t)).value
            if pid:
                out.add(int(pid))
        return out

    def close(self) -> None:
        if self.handle:
            k32.CloseHandle(self.handle)
            self.handle = None


def snapshot_process_tree(root_pid: int) -> set[int]:
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if not snap or snap == ctypes.c_void_p(-1).value:
        return {root_pid}
    children: dict[int, list[int]] = {}
    pe = PROCESSENTRY32W()
    pe.dwSize = ctypes.sizeof(PROCESSENTRY32W)
    try:
        if k32.Process32FirstW(snap, ctypes.byref(pe)):
            while True:
                children.setdefault(int(pe.th32ParentProcessID), []).append(int(pe.th32ProcessID))
                if not k32.Process32NextW(snap, ctypes.byref(pe)):
                    break
    finally:
        k32.CloseHandle(snap)
    visited = {root_pid}
    stack = [root_pid]
    while stack:
        cur = stack.pop()
        for ch in children.get(cur, ()):
            if ch not in visited:
                visited.add(ch)
                stack.append(ch)
    return visited


def find_wv2_pids_by_udf(udf: str) -> set[int]:
    esc = udf.replace("'", "''")
    cmd = (
        f"Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
        f"Where-Object {{ $_.CommandLine -like '*{esc}*' }} | "
        f"Select-Object -ExpandProperty ProcessId"
    )
    try:
        out = subprocess.check_output(
            ["powershell", "-NoProfile", "-Command", cmd],
            text=True,
            timeout=6,
            stderr=subprocess.DEVNULL,
        )
        return {int(line.strip()) for line in out.splitlines() if line.strip().isdigit()}
    except Exception:
        return set()


def read_pid_mem_cpu(pid: int) -> tuple[int, int, int, int] | None:
    """Returns (private_ws, private_commit, total_ws, cpu_100ns) or None if exited."""
    hp = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, False, pid)
    if not hp:
        hp = k32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not hp:
        return None
    try:
        pmc = PMC_EX2()
        pmc.cb = ctypes.sizeof(PMC_EX2)
        if not k32.K32GetProcessMemoryInfo(hp, ctypes.byref(pmc), pmc.cb):
            return None
        ft_c, ft_e, ft_k, ft_u = FILETIME(), FILETIME(), FILETIME(), FILETIME()
        cpu = 0
        if k32.GetProcessTimes(hp, ctypes.byref(ft_c), ctypes.byref(ft_e), ctypes.byref(ft_k), ctypes.byref(ft_u)):
            k_t = (ft_k.dwHighDateTime << 32) | ft_k.dwLowDateTime
            u_t = (ft_u.dwHighDateTime << 32) | ft_u.dwLowDateTime
            cpu = k_t + u_t
        return (
            int(pmc.PrivateWorkingSetSize),
            int(pmc.PrivateUsage),
            int(pmc.WorkingSetSize),
            cpu,
        )
    finally:
        k32.CloseHandle(hp)


class GpuPdhSampler:
    def __init__(self) -> None:
        self.q = ctypes.c_void_p()
        self.c_ded = ctypes.c_void_p()
        self.c_shr = ctypes.c_void_p()
        self.c_eng = ctypes.c_void_p()
        self.ok = False
        self.err_codes: dict[str, str] = {}
        self.rebind()

    def rebind(self) -> None:
        self.close()
        q = ctypes.c_void_p()
        if pdh.PdhOpenQueryW(None, None, ctypes.byref(q)) != 0:
            self.err_codes["open"] = "failed"
            return
        self.q = q
        r_d = pdh.PdhAddEnglishCounterW(q, r"\GPU Process Memory(*)\Dedicated Usage", None, ctypes.byref(self.c_ded))
        r_s = pdh.PdhAddEnglishCounterW(q, r"\GPU Process Memory(*)\Shared Usage", None, ctypes.byref(self.c_shr))
        r_e = pdh.PdhAddEnglishCounterW(q, r"\GPU Engine(*)\Utilization Percentage", None, ctypes.byref(self.c_eng))
        self.err_codes = {
            "dedicated": hex(r_d),
            "shared": hex(r_s),
            "engine": hex(r_e),
        }
        self.ok = (r_d == 0 or r_s == 0 or r_e == 0)
        if self.ok:
            pdh.PdhCollectQueryData(self.q)

    def _read_array(self, counter: ctypes.c_void_p) -> list[tuple[str, float]]:
        if not counter or not counter.value:
            return []
        buf_size = w.DWORD(0)
        item_count = w.DWORD(0)
        rc = pdh.PdhGetFormattedCounterArrayW(
            counter, PDH_FMT_DOUBLE, ctypes.byref(buf_size), ctypes.byref(item_count), None
        )
        if rc != PDH_MORE_DATA or buf_size.value == 0:
            return []
        buf = ctypes.create_string_buffer(buf_size.value)
        rc = pdh.PdhGetFormattedCounterArrayW(
            counter, PDH_FMT_DOUBLE, ctypes.byref(buf_size), ctypes.byref(item_count), buf
        )
        if rc != 0:
            return []
        arr_t = PDH_FMT_COUNTERVALUE_ITEM_W * item_count.value
        items = arr_t.from_buffer(buf)
        out = []
        for it in items:
            if it.CStatus == 0 and it.szName:
                out.append((it.szName, float(it.doubleValue)))
        return out

    def sample(self, pids: set[int]) -> dict[str, float]:
        if not self.ok:
            return {"ded_mb": 0.0, "shr_mb": 0.0, "gpu_3d_pct": 0.0, "gpu_all_pct": 0.0}
        pdh.PdhCollectQueryData(self.q)
        ded = 0.0
        shr = 0.0
        g3d = 0.0
        gall = 0.0
        for name, val in self._read_array(self.c_ded):
            m = PID_RE.search(name)
            if m and int(m.group(1)) in pids:
                ded += val
        for name, val in self._read_array(self.c_shr):
            m = PID_RE.search(name)
            if m and int(m.group(1)) in pids:
                shr += val
        for name, val in self._read_array(self.c_eng):
            m = PID_RE.search(name)
            if m and int(m.group(1)) in pids:
                gall += val
                if "engtype_3d" in name.lower():
                    g3d += val
        return {
            "ded_mb": ded / 1_048_576.0,
            "shr_mb": shr / 1_048_576.0,
            "gpu_3d_pct": g3d,
            "gpu_all_pct": gall,
        }

    def close(self) -> None:
        if self.q and self.q.value:
            pdh.PdhCloseQuery(self.q)
            self.q = ctypes.c_void_p()
            self.c_ded = ctypes.c_void_p()
            self.c_shr = ctypes.c_void_p()
            self.c_eng = ctypes.c_void_p()


def summarize_samples(samples: list[dict]) -> dict:
    if not samples:
        return {}

    def med(key: str) -> float:
        return round(float(statistics.median([s[key] for s in samples])), 2)

    def avg(key: str) -> float:
        return round(float(statistics.mean([s[key] for s in samples])), 2)

    def peak(key: str) -> float:
        return round(float(max(s[key] for s in samples)), 2)

    cpu_samples = samples[1:] if len(samples) > 1 else samples
    gpu_samples = samples[1:] if len(samples) > 1 else samples
    return {
        "n": len(samples),
        "proc_count_med": int(statistics.median([s["proc_count"] for s in samples])),
        "priv_ws_med_mb": med("priv_ws_mb"),
        "priv_ws_peak_mb": peak("priv_ws_mb"),
        "priv_commit_med_mb": med("priv_commit_mb"),
        "priv_commit_peak_mb": peak("priv_commit_mb"),
        "total_ws_med_mb": med("total_ws_mb"),
        "ded_vram_med_mb": med("ded_mb"),
        "shr_vram_med_mb": med("shr_mb"),
        "shr_vram_peak_mb": peak("shr_mb"),
        "cpu_core_avg_pct": round(float(statistics.mean([s["cpu_core_pct"] for s in cpu_samples])), 2),
        "cpu_sys_avg_pct": round(float(statistics.mean([s["cpu_sys_pct"] for s in cpu_samples])), 2),
        "gpu_3d_avg_pct": round(float(statistics.mean([s["gpu_3d_pct"] for s in gpu_samples])), 2),
        "gpu_all_avg_pct": round(float(statistics.mean([s["gpu_all_pct"] for s in gpu_samples])), 2),
    }


def run_case(label: str, cmd: list[str], udf: str | None) -> dict:
    print(f"\n[bench1b] === Running {label} ===", flush=True)
    job = JobHandle()
    pdh_sampler = GpuPdhSampler()
    print(f"  PDH init ok={pdh_sampler.ok} codes={pdh_sampler.err_codes}", flush=True)

    proc = subprocess.Popen(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    job_assigned = job.assign(proc.pid)
    print(f"  PID={proc.pid} job_assigned={job_assigned}", flush=True)

    events: dict[str, str] = {}
    fps_lines: list[str] = []
    stage_samples: dict[str, list[dict]] = {}
    current_stage: str | None = None
    closing_at: float | None = None
    lock = threading.Lock()
    stop_flag = threading.Event()
    rebind_needed = threading.Event()
    teardown_result: dict = {}

    def reader() -> None:
        nonlocal current_stage, closing_at
        assert proc.stdout is not None
        for raw in proc.stdout:
            line = raw.strip()
            if not line:
                continue
            print(f"  [{label}] {line}", flush=True)
            with lock:
                if line.startswith("STAGE_START="):
                    current_stage = line.split("=", 1)[1]
                    stage_samples.setdefault(current_stage, [])
                    rebind_needed.set()
                elif line.startswith("STAGE_END="):
                    current_stage = None
                elif line.startswith("FPS:"):
                    fps_lines.append(line)
                elif line.startswith("CLOSING_WV2="):
                    closing_at = time.monotonic()
                elif "=" in line:
                    k, v = line.split("=", 1)
                    events[k] = v
                if line.startswith("FIRST_FRAME_MS="):
                    rebind_needed.set()

    t_read = threading.Thread(target=reader, daemon=True)
    t_read.start()

    last_cpu_by_pid: dict[int, int] = {}
    last_ts = time.monotonic()
    last_udf_scan = 0.0
    udf_pids: set[int] = set()
    last_pid_count = 0

    try:
        while proc.poll() is None and not stop_flag.is_set():
            now = time.monotonic()
            # Graceful 5s exit poll for WebView2 BEFORE closing Job Object!
            if closing_at is not None and udf is not None and "checked" not in teardown_result:
                elapsed_close = now - closing_at
                rem = find_wv2_pids_by_udf(udf)
                if not rem:
                    teardown_result["checked"] = True
                    teardown_result["graceful_exit_within_5s"] = elapsed_close <= 5.0
                    teardown_result["self_exit_sec"] = round(elapsed_close, 2)
                    teardown_result["remaining_pids_at_5s"] = []
                    print(f"  [{label}] TEARDOWN: all msedgewebview2.exe exited in {elapsed_close:.2f}s!", flush=True)
                elif elapsed_close >= 5.0:
                    teardown_result["checked"] = True
                    teardown_result["graceful_exit_within_5s"] = False
                    teardown_result["self_exit_sec"] = None
                    teardown_result["remaining_pids_at_5s"] = sorted(rem)
                    print(f"  [{label}] TEARDOWN: {len(rem)} msedgewebview2.exe STILL ALIVE at 5s: {sorted(rem)}", flush=True)
                time.sleep(0.35)
                continue

            with lock:
                stg = current_stage

            pids = job.pids() | snapshot_process_tree(proc.pid)
            if udf is not None and (now - last_udf_scan >= 4.0 or rebind_needed.is_set()):
                udf_pids = find_wv2_pids_by_udf(udf)
                last_udf_scan = now
            pids |= udf_pids

            # Rebind PDH counters whenever new child processes (e.g., WebView2 GPU/Renderer) appear!
            if rebind_needed.is_set() or (len(pids) != last_pid_count and len(pids) > last_pid_count):
                rebind_needed.clear()
                pdh_sampler.rebind()
            last_pid_count = len(pids)

            tot_pws = 0
            tot_pcm = 0
            tot_ws = 0
            alive = 0
            delta_cpu = 0
            dt = max(0.05, now - last_ts)
            for pid in pids:
                info = read_pid_mem_cpu(pid)
                if info is None:
                    continue
                pws, pcm, ws, cpu = info
                tot_pws += pws
                tot_pcm += pcm
                tot_ws += ws
                alive += 1
                prev = last_cpu_by_pid.get(pid)
                if prev is not None and cpu >= prev:
                    delta_cpu += (cpu - prev)
                last_cpu_by_pid[pid] = cpu
            last_ts = now

            gpu = pdh_sampler.sample(pids)
            cpu_core_pct = (delta_cpu / (dt * 1e7)) * 100.0
            cpu_sys_pct = cpu_core_pct / LOGICAL_CPUS

            if stg is not None:
                with lock:
                    stage_samples.setdefault(stg, []).append({
                        "proc_count": alive,
                        "priv_ws_mb": tot_pws / 1_048_576.0,
                        "priv_commit_mb": tot_pcm / 1_048_576.0,
                        "total_ws_mb": tot_ws / 1_048_576.0,
                        "ded_mb": gpu["ded_mb"],
                        "shr_mb": gpu["shr_mb"],
                        "cpu_core_pct": cpu_core_pct,
                        "cpu_sys_pct": cpu_sys_pct,
                        "gpu_3d_pct": gpu["gpu_3d_pct"],
                        "gpu_all_pct": gpu["gpu_all_pct"],
                    })

            time.sleep(0.5)
    finally:
        stop_flag.set()
        proc.wait(timeout=15)
        t_read.join(timeout=3)
        pdh_sampler.close()
        # Only close Job Object AFTER graceful 5s teardown result has been recorded!
        job.close()
        time.sleep(0.4)

    stages_summary = {k: summarize_samples(v) for k, v in stage_samples.items()}
    return {
        "label": label,
        "events": events,
        "fps_lines": fps_lines,
        "stages": stages_summary,
        "teardown": teardown_result,
        "pdh_init_codes": pdh_sampler.err_codes,
    }


def main() -> None:
    if not WV2_EXE.exists() or not WGPU_EXE.exists():
        raise SystemExit("Release binaries missing — run cargo build --release first.")

    # Quick selftest on Scheme B (transparent corners + WM_NCHITTEST joint disc/tonearm)
    print("[bench1b] Running wgpu-bench --selftest ...", flush=True)
    b_selftest = subprocess.check_output([str(WGPU_EXE), "--selftest"], text=True, stderr=subprocess.STDOUT)
    print(b_selftest, flush=True)

    udf_a1 = tempfile.mkdtemp(prefix="vinyl_b1b_a1_")
    udf_a2 = tempfile.mkdtemp(prefix="vinyl_b1b_a2_")
    try:
        res_a1 = run_case(
            "A1_webview2_webgl2",
            [
                str(WV2_EXE), "--mode", "a1",
                "--asset-dir", str(DIST_DIR),
                "--user-data-dir", udf_a1,
                "--spin60", "30", "--spin30", "30", "--idle", "45", "--suspend", "15",
            ],
            udf_a1,
        )
        res_a2 = run_case(
            "A2_webview2_css_only",
            [
                str(WV2_EXE), "--mode", "a2",
                "--asset-dir", str(A2_DIR),
                "--user-data-dir", udf_a2,
                "--spin60", "30", "--idle", "45",
            ],
            udf_a2,
        )
        res_b = run_case(
            "B_native_wgpu_dx12",
            [
                str(WGPU_EXE),
                "--spin60", "30", "--spin30", "30", "--idle", "45",
            ],
            None,
        )
    finally:
        shutil.rmtree(udf_a1, ignore_errors=True)
        shutil.rmtree(udf_a2, ignore_errors=True)

    bin_sizes = {
        "wv2_bench_bytes": WV2_EXE.stat().st_size,
        "wgpu_bench_bytes": WGPU_EXE.stat().st_size,
    }

    # Three-tier decision matrix on A1 6 RPM (60fps) active metrics
    a1_s60 = res_a1["stages"].get("spin60", {})
    b_s60 = res_b["stages"].get("spin60", {})
    a1_pws = a1_s60.get("priv_ws_med_mb", 999.0)
    b_pws = b_s60.get("priv_ws_med_mb", 0.0)
    a1_cpu = a1_s60.get("cpu_sys_avg_pct", 99.0)
    diff_pws = round(a1_pws - b_pws, 2)

    if a1_pws <= 110.0 and a1_cpu <= 1.5:
        tier = "GREEN_KEEP_WEBVIEW2"
        rec = "A1 Private WS <= 110 MB and CPU <= 1.5%: keep WebView2, reuse Cut 1.6b frontend with zero dual-stack tax."
    elif a1_pws > 170.0 or a1_cpu > 2.5:
        tier = "RED_PIVOT_NATIVE_WGPU"
        rec = "A1 Private WS > 170 MB or CPU > 2.5%: pivot Cut 2.2 widget to native winit + wgpu DX12 + Win32 context/tray menu; keep on-demand WebView2 strictly for Cut 3 full Studio window."
    else:
        tier = "YELLOW_EVALUATE_DELTA"
        rec = f"A1 Private WS={a1_pws} MB (delta vs B={diff_pws} MB), CPU={a1_cpu}%: evaluate CPU/GPU ratio and 30fps power before deciding."

    payload = {
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "logical_cpus": LOGICAL_CPUS,
        "binary_sizes": bin_sizes,
        "b_selftest": b_selftest.strip(),
        "decision": {"tier": tier, "delta_priv_ws_a1_vs_b_mb": diff_pws, "recommendation": rec},
        "cases": {
            "A1": res_a1,
            "A2": res_a2,
            "B": res_b,
        },
    }
    out_json = B1B_DIR / "bench1b_results.json"
    out_json.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    def fmt_row(name: str, stage: str, r: dict) -> str:
        s = r["stages"].get(stage, {})
        if not s:
            return f"| {name} | `{stage}` | — | — | — | — | — | — | — | — |"
        fps = next((l.split(":", 3)[2] for l in r["fps_lines"] if l.startswith(f"FPS:{stage}:")), "native/n/a")
        return (
            f"| {name} | `{stage}` | {s['proc_count_med']} | **{s['priv_ws_med_mb']}** / {s['priv_ws_peak_mb']} | "
            f"{s['priv_commit_med_mb']} | {s['total_ws_med_mb']} | "
            f"{s['shr_vram_med_mb']} / {s['ded_vram_med_mb']} | "
            f"{s['cpu_sys_avg_pct']}% ({s['cpu_core_avg_pct']}%) | {s['gpu_3d_avg_pct']}% | {fps} |"
        )

    md = [
        "# Vinyl Studio — Cut 2.1 (`Bench 1b`) 桌面挂件内存与功耗决胜局报告",
        "",
        f"> 生成时间：`{payload['timestamp']}` · 物理画布：**`512×512`** · 逻辑 CPU：`{LOGICAL_CPUS}`",
        "",
        "## 1. 硬件、显示与二进制指纹",
        "",
        f"- **A1 宿主信息**：`{res_a1['events'].get('HOST_INFO', '—')}` · 唱片/材质：`{res_a1['events'].get('A1_RECORD', '—')}`",
        f"- **A2 宿主信息**：`{res_a2['events'].get('HOST_INFO', '—')}` · 备注：`{res_a2['events'].get('A2_COMPOSITOR_NOTE', '—')}`",
        f"- **B 宿主信息**：`{res_b['events'].get('HOST_INFO', '—')}` · GPU：`{res_b['events'].get('ADAPTER', '—')}`",
        f"- **冷启动首帧 (`ms`)**：A1 = **`{res_a1['events'].get('FIRST_FRAME_MS', '—')}`** · A2 = **`{res_a2['events'].get('FIRST_FRAME_MS', '—')}`** · B = **`{res_b['events'].get('FIRST_FRAME_MS', '—')}`**",
        f"- **Release 二进制体积**：`wv2-bench.exe` = `{bin_sizes['wv2_bench_bytes']:,} B` · `wgpu-bench.exe` = `{bin_sizes['wgpu_bench_bytes']:,} B`",
        f"- **B 透明角与 `WM_NCHITTEST` 自测**：`{b_selftest.strip().splitlines()}`",
        "",
        "## 2. A1 / A2 / B 同口径实测对比表（独占物理内存 Private WS · 共享/专用 VRAM · 功耗）",
        "",
        "| 方案 | 阶段 | 进程数 | Private WS 中位/峰值 (MB) | Private Commit (MB) | Total WS (MB) | Shared / Ded VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 实测 FPS |",
        "| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |",
        fmt_row("A1 (WebView2+WebGL2)", "spin60", res_a1),
        fmt_row("A1 (WebView2+WebGL2)", "spin30", res_a1),
        fmt_row("A1 (WebView2+WebGL2)", "idle", res_a1),
        fmt_row("A1 (WebView2+WebGL2)", "suspend", res_a1),
        fmt_row("A2 (WebView2 纯 CSS)", "spin_css", res_a2),
        fmt_row("A2 (WebView2 纯 CSS)", "idle", res_a2),
        fmt_row("B (Native wgpu DX12)", "spin60", res_b),
        fmt_row("B (Native wgpu DX12)", "spin30", res_b),
        fmt_row("B (Native wgpu DX12)", "idle", res_b),
        "",
        "## 3. WebView2 `TrySuspend` 恢复与 5s 优雅销毁（防 Job 掩盖）",
        "",
        f"- **A1 `TrySuspend`**：`SUSPEND_OK={res_a1['events'].get('SUSPEND_OK', '—')}` · 唤醒首帧 `RESUME_FRAME_MS={res_a1['events'].get('RESUME_FRAME_MS', '—')}`",
        f"- **A1 5s 自行退出验证**：`{res_a1['teardown']}`",
        f"- **A2 5s 自行退出验证**：`{res_a2['teardown']}`",
        "",
        "## 4. 三档架构决策矩阵落位",
        "",
        f"- **判定档位**：**`{tier}`**",
        f"- **`6 RPM (60fps)` Private WS 差值 (A1 − B)**：**`{diff_pws} MB`**",
        f"- **建议结论**：{rec}",
        "",
        "> 说明：如最终决定切换原生 `wgpu` 挂件，挂件高频控制走零延迟原生 Win32 右键/托盘菜单（放弃按需 WebView2 小抽屉），按需 WebView2 仅留给 Cut 3 完整 Studio 主窗。",
    ]
    out_md = B1B_DIR / "BENCH1B_REPORT.md"
    out_md.write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"\n[bench1b] DONE -> {out_md} | decision={tier} (delta={diff_pws} MB)", flush=True)


if __name__ == "__main__":
    main()
