<div align="center">

<img src="assets/vinyl-studio-icon.png" width="88" alt="Vinyl Studio icon" />

<h1>Vinyl Studio</h1>

<p><strong>A minimalist, native Rust + DX12 vinyl record desktop widget for Windows 10/11.</strong></p>

<p>
  <a href="https://github.com/LIN-ees/Vinyl-Studio/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/LIN-ees/Vinyl-Studio/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="https://github.com/LIN-ees/Vinyl-Studio/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/LIN-ees/Vinyl-Studio" /></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-C67422.svg" /></a>
  <a href="https://lin-ees.github.io/Vinyl-Studio/"><img alt="Live WebGL2 Demo" src="https://img.shields.io/badge/Demo-WebGL2%20Playground-234682" /></a>
</p>

<p>
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p>
  <a href="https://lin-ees.github.io/Vinyl-Studio/"><strong>▶ Try the Live WebGL2 Playground</strong></a> (macOS / Linux / Mobile)
  &nbsp;·&nbsp;
  <a href="https://github.com/LIN-ees/Vinyl-Studio/releases/latest"><strong>⬇ Download Windows Portable</strong></a>
</p>

</div>

<!-- Optional: Replace or prepend with a 15s 60fps real-playing demo GIF/MP4 (playing -> drag liquid slosh -> hover HUD seek -> click-to-focus -> switch aluminum plinth). -->

<table>
  <tr>
    <td align="center"><img src="assets/showcase/space_gray_pearl_dark.png" width="380" alt="Anodized Space Gray plinth with Pearl finish on dark backdrop" /><br /><sub>Anodized <b>Space Gray</b> · <b>Pearl</b> Finish (Dark)</sub></td>
    <td align="center"><img src="assets/showcase/space_gray_pearl_light.png" width="380" alt="Anodized Space Gray plinth on warm paper with hover HUD pill" /><br /><sub>Anodized <b>Space Gray</b> · Warm Paper &amp; Hover HUD (Light)</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="assets/showcase/light_aluminum_playing.png" width="380" alt="Anodized Aluminum plinth on warm paper with pinhole LED" /><br /><sub>Anodized <b>Aluminum</b> · Warm Paper &amp; Pinhole LED (Light)</sub></td>
    <td align="center"><img src="assets/showcase/space_gray_holo_dark.png" width="380" alt="Anodized Space Gray plinth with Holo finish on dark backdrop" /><br /><sub>Anodized <b>Space Gray</b> · <b>Holo</b> Finish (Dark)</sub></td>
  </tr>
</table>

---

## Highlights

- **Featherweight Native Widget (`5.40 MiB`)**: Runs as a single Rust + DirectX 12 process with **zero** bundled WebView2/Electron runtime, **zero** network DLLs loaded by default, and **`0.0%` idle CPU / GPU**.
- **Tactile Finishes, Plinths & Glass Sleeve**: Switch between `Classic`, inertial `Liquid` (sloshes when dragged), `Holo`, and `Pearl` — naked, seated on `Aluminum`, `Space Gray`, `Walnut`, or smoked `Acrylic`, or displayed as a **Glass Sleeve** (sculpted `B. Liquid Glass` album tile with `7.5 DIP` refractive bevel, Extract-Lift-Float vinyl rotation with hollow center hole, and true cross-process click-through across the `~238 DIP` runway).
- **Real-Time Frosted Hover Controls**: A calm, lazy-loaded hover pill renders true OS-level **`HostBackdropBrush` frosted glass** (reusing `wgpu`'s DX12 queue with a 4-step Vibrancy graph: `22 DIP` blur, `1.4×` saturation, Luminosity floor/ceiling, subtle artwork tint) with automatic 4-condition fallback to the pure-software Layered backend, smooth `350 ms` linear-light track-switch dissolve, expandable seek scrubbing with live timecode, unified `IDC_HAND` hover cursor, and click-title-to-focus player.
- **Built for Everyday Windows**: Automatic SMTC sync, browser-tab blocking, tray left-click show/hide, opt-in global hotkey, event-driven fullscreen auto-sleep, click-through lock with adaptive high-DPI tray unlock, Explorer-restart recovery, off-screen monitor rescue, and optional portable mode.
- **Restrained by Design**: No scrolling lyrics, no flashy spectrum bars, no telemetry, no accounts, and a muted-by-default **Appearance Studio** that exits cleanly when closed.

---

## Quick Install

### Scoop (Recommended)

```powershell
scoop install https://github.com/LIN-ees/Vinyl-Studio/releases/latest/download/vinyl-studio.json
```

*Automatically enables `portable.flag`, persists `data/` across upgrades, and adds a Start Menu shortcut.*

### Portable Zip

1. Download `VinylStudio-v0.6.0-win64-portable.zip` from [GitHub Releases](https://github.com/LIN-ees/Vinyl-Studio/releases/latest).
2. Extract anywhere and run `vinyl-widget.exe`. *(Optional: create an empty `portable.flag` beside it to store settings in `.\data\`.)*

> **Windows SmartScreen note:** Release binaries are built automatically by GitHub Actions from public source without a commercial EV code-signing certificate. If SmartScreen warns on first launch, verify the hash below against `SHA256SUMS.txt` and click **More info → Run anyway**.
> ```powershell
> Get-FileHash .\VinylStudio-v0.6.0-win64-portable.zip -Algorithm SHA256
> ```

**Requirements:** Windows 10/11 (x64) with DirectX 12 & DirectComposition. Real-time frosted HUD blur (`HostBackdropBrush`) requires **Windows 10 1809+ (Build `>= 17763`)** and automatically falls back to the pure-software `Layered` backend when OS build `< 17763`, `EnableTransparency == 0`, High Contrast is enabled, runtime creation fails, or `VINYL_HUD_BACKDROP=off` is set. Microsoft Edge WebView2 Runtime is only needed when opening **Appearance Studio...**.

---

## Player Compatibility (Windows SMTC)

Vinyl Studio tracks any player implementing Windows **SMTC** with zero polling. Timeline progress and seeking depend on what each player reports upstream:

| Player | Artwork & Metadata | Play / Pause / Skip | Timeline & Seek | Click-to-Focus | Verification |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **NetEase Cloud Music** | Yes (`135×135` JPEG) | Yes | No (`end = 0`, `can_seek = false` upstream) | Yes | Live-verified (`v0.4.0`) |
| **Spotify** | Yes | Yes | Expected (SMTC standard) | Yes | Allowlisted UWP AUMID |
| **Apple Music (Win11)** | Yes | Yes | Expected (SMTC standard) | Expected | Friendly name mapped |
| **Edge / Chrome / Firefox / Brave** | Varies by site | Yes | Varies by site | Safe no-launch | Blockable via **Media Source** |
| **QQ Music** | Expected | Expected | Varies by version | Expected | Friendly name mapped |
| **foobar2000 / MusicBee / PotPlayer / VLC** | Requires SMTC plugin/support | Expected | Varies by plugin | Expected | Friendly name mapped |

---

## Controls

| Action | Gesture |
| :--- | :--- |
| Move widget | Left-click drag |
| Play / Pause | Double-click widget, hover HUD play button, or right-click menu |
| Resize (`160–520 px` logical) | Hover + `Ctrl + Mouse Wheel` (or `Size` menu) |
| Seek track *(when supported)* | Hover bottom progress bar on HUD pill and drag |
| Focus active player | Click track title on HUD pill |
| Show / Hide widget | Left-click system tray icon, `Hide Widget`, or opt-in `toggle_hotkey` |
| Lock click-through | Right-click → `Lock Click-Through` (unlock via system tray icon) |
| Fullscreen auto-sleep | Right-click → `Auto-Hide in Fullscreen` (default on) |
| Open muted material gallery | Right-click → `Appearance Studio...` |

> **Fullscreen Auto-Sleep & Opt-In Hotkey notes:**
> - **Auto-Hide in Fullscreen** uses `ABN_FULLSCREENAPP` + `SHQueryUserNotificationState` with zero polling to hide and pause rendering (`0%` CPU/GPU) during fullscreen games, `F11` fullscreen browser video, and system presentation mode (machine-wide on multi-monitor setups; toggle off in the menu to keep visible on a secondary screen). It does **not** detect windowed screen sharing in Zoom, Teams, Discord, or Tencent Meeting — use **tray left-click** or an opt-in hotkey instead.
> - **Opt-In Global Hotkey** (`toggle_hotkey`) defaults to `null` (never hijacks system shortcuts). To enable, add a modifier combo in `widget.json` (bare keys without modifiers are rejected):
>   ```json
>   "toggle_hotkey": "Ctrl+Alt+Shift+V"
>   ```
> - **Drag-and-Drop Custom Cover Override** (`.png` / `.jpg` / `.jpeg` / `.webp` / `.bmp`, direct drop — no modifier key required): drop a local image onto the widget during any active SMTC track to override its cover (subtle `10:30` glass glow in `Glass Sleeve` / label halo in `Turntable`; invalid files never glow). Images decode asynchronously off the UI thread with anti-zip-bomb limits (`<= 16 MiB` file, `<= 8192 px`, `<= 64 MiB` decode RAM), apply EXIF orientation, center-crop to `512×512` (compositing alpha over `#12141A`), and persist as JPEG Q92 in **`%APPDATA%\VinylStudio\covers\`** (Roaming, never auto-evicted; `.\data\covers\` in portable mode). Manage overrides from `Media Source → Restore Original Artwork (Album/Track)` (grayed when none; restores immediately from cache or in-memory SMTC artwork) and `Open Custom Covers Folder`. Automatic online cache stays separated in **`%LOCALAPPDATA%\VinylStudio\cover_cache\`** (Local, bounded `64` files / `16 MiB` LRU).
> - **Optional HD Artwork Fetching (`Media Source → Fetch HD Artwork (Online)`, config `"fetch_hd_cover": false` default)**: strictly opt-in and off by default (`winhttp.dll` is **not** loaded into the process when disabled). When enabled, sends **only** the current track's `(title, artist, album)` (no device identifiers) to the Apple iTunes Search API (`HTTPS-only`, port `443`, redirects disabled) **only** for square-ish low-res covers (`min_side < 256`, `0.8 <= w/h <= 1.25`, blocking 16:9 browser video thumbnails). Candidates are verified via `100×100` `64-bit dHash` (`≤ 14/64`) + `OKLab` color (`ΔE ≤ 0.14`) before downloading `600×600` raw JPEGs, and cached locally in `%LOCALAPPDATA%\VinylStudio\cover_cache\` (`.\data\cover_cache\` in portable mode; bounded `64` files / `16 MiB` LRU — delete the folder anytime to clear).
> - **Glass Sleeve & Slide Direction** (`Plinth → Glass Sleeve`): frames artwork in a sculpted `B. Liquid Glass` Squircle tile (`r = 22 DIP, n = 3.6`) with a `7.5 DIP` refractive bevel (`0.52` vinyl-through-glass frost refraction during extraction, corner-only `±0.35 px` micro-dispersion). Pressing play runs an `820 ms` Extract-Lift-Float sequence placing the hollow-center vinyl above the sleeve (`580 ms` tuck-back on pause; `960 ms` track-switch swap with `500 ms` debounce). In both settled states, the `~238 DIP` transparent runway clicks straight through to other windows (`SetWindowRgn`). **Low-res SMTC cover & HUD note:** upscaled `135×135` SMTC thumbnails (e.g., NetEase) are sharpened purely on GPU via WGSL Rec.709 `Y`-CAS + gentle flat-zone deblocking and Interleaved Gradient Noise (`upscale_ratio > 1.5`, `0.0` grain on HD covers). The hover HUD uses a `HostBackdropBrush` frosted-glass Squircle pill (`r = 22 DIP` Glass Sleeve / `r = 11.5 DIP` Turntable, `n = 3.6`) with dual `10:30`/`4:30` prism rims, an exact hollow shadow, and automatic fallback to the `94%` Layered backend (or force fallback via `VINYL_HUD_BACKDROP=off`). Slide direction defaults to `"auto"` (flips automatically toward the larger screen edge) and can be pinned in `widget.json`:
>   ```json
>   "sleeve_direction": "auto" // "auto" | "right" | "left"
>   ```

---

## Empirical Performance & Engineering

Measured on a real Windows 11 desktop (`2560×1440 @ 240 Hz`, `120 DPI / 1.25×`, `Intel(R) UHD Graphics` DX12). Full logs: [`bench/V031_REPORT.md`](bench/V031_REPORT.md) and [`bench/bench1b-desktop/BENCH1B_REPORT.md`](bench/bench1b-desktop/BENCH1B_REPORT.md).

### `v0.6.0` Resident Widget (`625×325` Glass Sleeve / `325×325` Square · `Pearl` / `Holo`)

| Metric | `v0.6.0` Packaged (`HostBackdropBrush`) | `v0.5.2` (`Layered` only) |
| :--- | :---: | :---: |
| `vinyl-widget.exe` | **`5.40 MiB`** (`5,667,328 B`, **`+88.0 KiB`**) | `5.32 MiB` (`5,577,216 B`) |
| `vinyl-studio-host.exe` | **`532.0 KiB`** (`544,768 B`, **`+0 B`**) | `532.0 KiB` (`544,768 B`) |
| Portable Zip (`win64`) | **`2.52 MiB`** (`2,637,842 B`, **`+28.7 KiB`**) | `2.49 MiB` (`2,608,451 B`) |
| `dwm.exe` GPU 3D (S2 hover+paused / S3 hover+spin / S4 anim bg) | **`0.00%`** / **`3.64%`** / **`3.50%`** | `0.00%` / `2.66%` / `2.92%` |
| Pre-hover DLLs (`d3d11` / `coremessaging` / `winhttp` / `WebView2`) | **`0`** / **`0`** / **`0`** / **`0`** | **`0`** / **`0`** / **`0`** / **`0`** |
| Post-hover DLLs (Composition mode; `0` app-created D3D11 devices) | `d3d11.dll`, `coremessaging.dll` / `0` `d3d11on12` / `0` `winhttp` / `0` `WebView2` | `0` / `0` / `0` / `0` |
| CPU (single-core avg) / GPU 3D % (idle & S2 hover+paused) | **`0.0%`** / **`0.0%`** | **`0.0%`** / **`0.0%`** |

> **Why ~97 MB Private WS / ~82 MB Shared VRAM?**
> App-owned textures, mipmaps, and lazy fluid buffers occupy **`< 4 MB`**. `Glass Sleeve` shaders and sleeve textures are lazily compiled/loaded **only** when `Glass Sleeve` is enabled (measured `+8.38 MB` Private WS / `+4.85 MB` Shared VRAM for the wider `625×325` swapchain & sleeve pipeline). On first track cover change, the optional `1.31 MiB` (`512×512` 3-mip) crossfade texture is lazily allocated (`+0.00 MB` on boot/idle; empirical DX12 heap suballocation net delta `~0.2 MB`). The remaining footprint is the inherent Windows DX12 runtime + Intel user-mode driver + DirectComposition swapchain baseline.

### Architecture Showdown (`Bench 1b` · `512×512` · Same Machine)

| Shell | Stage | Procs | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | CPU System (1-core) | GPU 3D % |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Native `wgpu` DX12** | `spin60` (60 fps) | **1** | **91.48** | **118.43** | 82.70 | **0.09%** (`2.83%`) | **2.16%** |
| **Native `wgpu` DX12** | `spin30` (30 fps) | **1** | **91.48** | **118.39** | 82.70 | **0.09%** (`3.00%`) | **1.20%** |
| **Native `wgpu` DX12** | `idle` | **1** | **91.41** | **118.26** | 82.70 | **0.01%** (`0.42%`) | **0.00%** |
| WebView2 + WebGL2 | `spin60` | 8 | 146.03 | 215.59 | 41.21 | 1.41% (`45.00%`) | 10.32% |
| WebView2 + WebGL2 | `idle` | 8 | 142.61 | 211.30 | 40.75 | 0.24% (`7.63%`) | 0.00% |

<details>
<summary><strong>Under the Hood: Win32 / DX12 / OKLab Engineering</strong></summary>

- **DirectComposition Swapchain**: Uses `DxgiFromVisual` + `WS_EX_NOREDIRECTIONBITMAP` + `PreMultiplied` non-sRGB `Bgra8Unorm` with `desired_maximum_frame_latency = 1`, unified top-left `10:30` key lighting, `fwidth(r)` anti-moiré anisotropic grooves, linear-light alpha-weighted mipmaps, a lazy-allocated `160×160 R16Float` inertial fluid simulation, and a lazy-allocated `1.31 MiB` (`512×512` 3-mip) linear-light track crossfade texture with OKLab highlight interpolation.
- **Lazy `HostBackdropBrush` Companion HUD (Path A)**: On Windows 10 1809+ (Build `>= 17763`), first hover initializes `Windows.UI.Composition` (dynamically loading `coremessaging.dll` and system `d3d11.dll` inside `Windows.UI.Composition`, with **zero** D3D11/D3D11On12 devices created by Vinyl Studio and **zero** `d3d11.dll`/`coremessaging.dll` loaded before first hover). It reuses `wgpu`'s DX12 `ID3D12Device` + `ID3D12CommandQueue` with 2× `CreateSwapChainForComposition` (`FLIP_DISCARD`, `PREMULTIPLIED`, `BGRA8`, `256 B` row pitch, `1000 ms` fence timeout), a 4-step Vibrancy graph (`GaussianBlur` → `Saturation` → `Blend(COLOR)` for `dwmcore.dll`'s swapped Luminosity semantics → `Composite(SOURCE_OVER)`), an exact `n = 3.6` hollow shadow + `0.35 px` inset geometric clip, and clean brush/swapchain release on hide. Automatically falls back to pure-software Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) + grayscale DirectWrite on Build `< 17763`, `EnableTransparency == 0`, High Contrast, runtime failure, or `VINYL_HUD_BACKDROP=off`. Timers stop completely when hidden.
- **Perceptual Color & Contrast**: `32×32` cover sampling extracts OKLab palettes in `< 0.35 ms`; dynamic HUD accents binary-search sRGB gamut bounds without hue shift and verify WCAG contrast (`≥ 4.5:1` dark `#14161D`, `≥ 3.8:1` light `#FAF8F5`).
- **Safe OS Integration**: Filtered `EnumWindows` (`GW_OWNER`, `WS_EX_TOOLWINDOW`, `DWMWA_CLOAKED`) + `IApplicationActivationManager` with zero `AttachThreadInput`; `TaskbarCreated` idempotent tray & AppBar recreation; `ABN_FULLSCREENAPP` + `SetWinEventHook(WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` fullscreen auto-sleep; opt-in `RegisterHotKey` with `MOD_NOREPEAT` (rejects bare keys); `Shell_TrayWnd` DPI + `SystemUsesLightTheme` straight-BGRA tray icon; `ScaleFactorChanged` proportional drag re-anchoring; `WM_DISPLAYCHANGE` off-screen rescue; `WM_POWERBROADCAST` suspend/resume render gating.
- **Process Isolation**: Optional `vinyl-studio-host.exe` (`532.0 KiB`) embeds the Web Studio `dist/` at build time and runs WebView2 in a separate process that exits cleanly on close — never polluting `vinyl-widget.exe`.

</details>

---

## Build from Source

Prerequisites: Node.js 22+, `pnpm` 10+, Rust stable (`x86_64-pc-windows-msvc`), Visual Studio C++ Build Tools + Windows 10/11 SDK (`rc.exe` embeds icons & `VS_VERSION_INFO`).

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test
pnpm build

cargo test --release --manifest-path crates/vinyl-studio-host/Cargo.toml
cargo test --release --manifest-path crates/vinyl-widget/Cargo.toml

# Assemble release\VinylStudio\, portable zip, SHA256SUMS.txt, and release\vinyl-studio.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-release.ps1
```

Regenerate `assets/vinyl-studio.ico` and `assets/vinyl-studio-icon.png`:

```powershell
python scripts/generate_icon.py
```

---

## Changelog & License

- See [CHANGELOG.md](CHANGELOG.md) for user-facing release history.
- Released under the [MIT License](LICENSE) © 2026 rain.
