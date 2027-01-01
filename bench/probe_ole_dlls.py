"""Permanent STA OLE drop-target & startup DLL regression probe for vinyl-widget.

Verifies on unhovered startup (after WIDGET_READY and STARTUP_TIMING):
  - `OleDropTargetInterface` HWND property is non-null (STA drag-and-drop intact)
  - 0 `winhttp*.dll` modules loaded (default-OFF zero network stack)
  - 0 `webview2*` / `embeddedbrowser*` modules loaded
  - 0 `d3d11*.dll` and 0 `coremessaging.dll` loaded before first HUD hover
"""
from __future__ import annotations

import ctypes
import os
import re
import subprocess
import sys
import threading
import time
from ctypes import wintypes
from pathlib import Path

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_EXE = ROOT / "crates" / "vinyl-widget" / "target" / "release" / "vinyl-widget.exe"
EXE = Path(os.environ.get("VINYL_WIDGET_EXE", "")) if os.environ.get("VINYL_WIDGET_EXE") else DEFAULT_EXE

TH32CS_SNAPMODULE = 0x00000008
TH32CS_SNAPMODULE32 = 0x00000010


class MODULEENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("th32ModuleID", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("GlblcntUsage", wintypes.DWORD),
        ("ProccntUsage", wintypes.DWORD),
        ("modBaseAddr", ctypes.c_void_p),
        ("modBaseSize", wintypes.DWORD),
        ("hModule", wintypes.HMODULE),
        ("szModule", ctypes.c_wchar * 256),
        ("szExePath", ctypes.c_wchar * 260),
    ]


def list_loaded_modules(pid: int) -> list[str]:
    k32 = ctypes.windll.kernel32
    k32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    snap = k32.CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
    if not snap or snap == ctypes.c_void_p(-1).value:
        return []
    me = MODULEENTRY32W()
    me.dwSize = ctypes.sizeof(MODULEENTRY32W)
    mods: list[str] = []
    try:
        ok = k32.Module32FirstW(snap, ctypes.byref(me))
        while ok:
            mods.append(me.szModule.lower())
            ok = k32.Module32NextW(snap, ctypes.byref(me))
    finally:
        k32.CloseHandle(snap)
    return mods


def main() -> int:
    if not EXE.is_file():
        print(f"PROBE_ERR exe not found: {EXE}", file=sys.stderr)
        return 1

    cmd = [str(EXE), "--bench-mode", "--plinth", "sleeve", "--finish", "classic", "--spin60", "4", "--idle", "4"]
    env = os.environ.copy()
    env["VINYL_STUDIO_NO_MSGBOX"] = "1"
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", bufsize=1, env=env)
    ready_line = ""
    timing_line = ""
    both_ready = threading.Event()

    def reader() -> None:
        nonlocal ready_line, timing_line
        assert proc.stdout is not None
        for raw in proc.stdout:
            ln = raw.strip()
            if ln.startswith("WIDGET_READY ") and not ready_line:
                ready_line = ln
            elif ln.startswith("STARTUP_TIMING ") and not timing_line:
                timing_line = ln
            if ready_line and timing_line:
                both_ready.set()

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    try:
        if not both_ready.wait(timeout=15.0):
            print(f"PROBE_ERR timeout ready={bool(ready_line)} timing={bool(timing_line)}", file=sys.stderr)
            return 1
        time.sleep(0.15)
        m = re.search(r"hwnd=0x([0-9A-Fa-f]+)", ready_line)
        hwnd = int(m.group(1), 16) if m else 0
        u32 = ctypes.windll.user32
        u32.GetPropW.restype = ctypes.c_void_p
        u32.GetPropW.argtypes = [wintypes.HWND, wintypes.LPCWSTR]
        prop = u32.GetPropW(hwnd, "OleDropTargetInterface") if hwnd else None

        mods = list_loaded_modules(proc.pid)
        winhttp = [n for n in mods if "winhttp" in n]
        webview = [n for n in mods if "webview2" in n or "embeddedbrowser" in n]
        d3d11 = [n for n in mods if "d3d11" in n]
        coremsg = [n for n in mods if "coremessaging" in n]

        print(f"EXE={EXE} bytes={EXE.stat().st_size}")
        print(f"WIDGET_READY={ready_line}")
        print(f"STARTUP_TIMING={timing_line}")
        print(f"OLE_DROP_TARGET={bool(prop)} ptr={hex(prop or 0)}")
        print(f"TOTAL_MODS={len(mods)} WINHTTP={len(winhttp)} WEBVIEW2={len(webview)} D3D11={len(d3d11)} COREMESSAGING={len(coremsg)}")

        ok = bool(prop) and not winhttp and not webview and not d3d11 and not coremsg
        print(f"PROBE_RESULT={'PASS' if ok else 'FAIL'}")
        return 0 if ok else 1
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        t.join(timeout=2)


if __name__ == "__main__":
    raise SystemExit(main())
