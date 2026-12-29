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
    <td align="center"><img src="assets/showcase/dark_holo_playing.png" width="380" alt="Dark naked Holo vinyl playing with hover HUD pill" /><br /><sub>Naked <b>Holo</b> · Playing with Hover HUD Pill (Dark)</sub></td>
    <td align="center"><img src="assets/showcase/light_aluminum_playing.png" width="380" alt="Light anodized aluminum plinth playing with OKLab dynamic accent" /><br /><sub>Anodized <b>Aluminum</b> · Warm Paper &amp; OKLab Accent (Light)</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="assets/showcase/seek_timecode_playing.png" width="380" alt="Playing vinyl with expandable seek bar and live OLED timecode" /><br /><sub>Expandable <b>Seek Bar</b> · Live <code>MM:SS / MM:SS</code> Timecode</sub></td>
    <td align="center"><img src="assets/showcase/dark_liquid_walnut_playing.png" width="380" alt="Walnut plinth playing with Liquid finish" /><br /><sub>Satin <b>Walnut</b> · Inertial <b>Liquid</b> Finish</sub></td>
  </tr>
</table>

---

## Highlights

- **Featherweight Native Widget (`6.65 MiB`)**: Runs as a single Rust + DirectX 12 process with **zero** bundled WebView2/Electron runtime and **`0.0%` idle CPU / GPU**.
- **Tactile Finishes & Plinths**: Switch between `Classic`, inertial `Liquid` (sloshes when dragged), `Holo`, and `Pearl` — naked or seated on `Aluminum`, `Walnut`, or smoked `Acrylic`.
- **Smart Hover Controls**: A calm, lazy-loaded hover pill displays track info, artwork-matched accent color, expandable seek scrubbing with live timecode, and click-title-to-focus player.
- **Built for Everyday Windows**: Automatic SMTC sync, browser-tab blocking, click-through lock with adaptive high-DPI tray unlock, Explorer-restart recovery, off-screen monitor rescue, and optional portable mode.
- **Restrained by Design**: No scrolling lyrics, no flashy spectrum bars, no telemetry, no accounts, and a muted-by-default **Appearance Studio** that exits cleanly when closed.

---

## Quick Install

### Scoop (Recommended)

```powershell
scoop install https://github.com/LIN-ees/Vinyl-Studio/releases/latest/download/vinyl-studio.json
```

*Automatically enables `portable.flag`, persists `data/` across upgrades, and adds a Start Menu shortcut.*

### Portable Zip

1. Download `VinylStudio-v0.3.1-win64-portable.zip` from [GitHub Releases](https://github.com/LIN-ees/Vinyl-Studio/releases/latest).
2. Extract anywhere and run `vinyl-widget.exe`. *(Optional: create an empty `portable.flag` beside it to store settings in `.\data\`.)*

> **Windows SmartScreen note:** Release binaries are built automatically by GitHub Actions from public source without a commercial EV code-signing certificate. If SmartScreen warns on first launch, verify the hash below against `SHA256SUMS.txt` and click **More info → Run anyway**.
> ```powershell
> Get-FileHash .\VinylStudio-v0.3.1-win64-portable.zip -Algorithm SHA256
> ```

**Requirements:** Windows 10/11 (x64) with DirectX 12 & DirectComposition. Microsoft Edge WebView2 Runtime is only needed when opening **Appearance Studio...**.

---

## Player Compatibility (Windows SMTC)

Vinyl Studio tracks any player implementing Windows **SMTC** with zero polling. Timeline progress and seeking depend on what each player reports upstream:

| Player | Artwork & Metadata | Play / Pause / Skip | Timeline & Seek | Click-to-Focus | Verification |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **NetEase Cloud Music** | Yes (`135×135` JPEG) | Yes | No (`end = 0`, `can_seek = false` upstream) | Yes | Live-verified (`v0.3.1`) |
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
| Lock click-through | Right-click → `Lock Click-Through` (unlock via system tray icon) |
| Open muted material gallery | Right-click → `Appearance Studio...` |

---

## Empirical Performance & Engineering

Measured on a real Windows 11 desktop (`2560×1440 @ 240 Hz`, `120 DPI / 1.25×`, `Intel(R) UHD Graphics` DX12). Full logs: [`bench/V031_REPORT.md`](bench/V031_REPORT.md) and [`bench/bench1b-desktop/BENCH1B_REPORT.md`](bench/bench1b-desktop/BENCH1B_REPORT.md).

### `v0.3.1` Resident Widget (`325×325` physical · `Holo`)

| Metric | Idle (unhovered) | After HUD Show → Hide (8s) |
| :--- | :---: | :---: |
| Executable size (`vinyl-widget.exe`) | **`6.65 MiB`** (`6,968,320 B`) | — |
| Processes / WebView2 DLLs | **`1`** / **`0`** | **`1`** / **`0`** |
| Private Working Set | **`97.25 MB`** | `96.85 → 100.49 MB` (`+3.64 MB`) |
| Shared VRAM (iGPU) | **`82.22 MB`** | `81.72 → 81.72 MB` (**`+0.00 MB`**) |
| CPU (single-core avg) / GPU 3D % | **`0.0%`** / **`0.0%`** | **`0.0%`** / **`0.0%`** |

> **Why ~97 MB Private WS / ~82 MB Shared VRAM?**
> App-owned textures, mipmaps, and lazy fluid buffers occupy **`< 4 MB`**. The remaining footprint is the inherent Windows DX12 runtime + Intel user-mode driver + DirectComposition swapchain baseline.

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

- **DirectComposition Swapchain**: Uses `DxgiFromVisual` + `WS_EX_NOREDIRECTIONBITMAP` + `PreMultiplied` non-sRGB `Bgra8Unorm` with `desired_maximum_frame_latency = 1`, unified top-left `10:30` key lighting, `fwidth(r)` anti-moiré anisotropic grooves, linear-light alpha-weighted mipmaps, and a lazy-allocated `160×160 R16Float` inertial fluid simulation.
- **Zero-Cost Companion HUD**: Lazy-initialized layered Win32 window rendered via pure-software Direct2D (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`) and grayscale DirectWrite (no ClearType alpha holes, no D3D11/DXGI hardware device); timers stop completely when hidden.
- **Perceptual Color & Contrast**: `32×32` cover sampling extracts OKLab palettes in `< 0.35 ms`; dynamic HUD accents binary-search sRGB gamut bounds without hue shift and verify WCAG contrast (`≥ 4.5:1` dark `#14161D`, `≥ 3.8:1` light `#FAF8F5`).
- **Safe OS Integration**: Filtered `EnumWindows` (`GW_OWNER`, `WS_EX_TOOLWINDOW`, `DWMWA_CLOAKED`) + `IApplicationActivationManager` with zero `AttachThreadInput`; `TaskbarCreated` idempotent tray recreation; `Shell_TrayWnd` DPI + `SystemUsesLightTheme` straight-BGRA tray icon; `ScaleFactorChanged` proportional drag re-anchoring; `WM_DISPLAYCHANGE` off-screen rescue; `WM_POWERBROADCAST` suspend/resume render gating.
- **Process Isolation**: Optional `vinyl-studio-host.exe` (`583.0 KiB`) embeds the Web Studio `dist/` at build time and runs WebView2 in a separate process that exits cleanly on close — never polluting `vinyl-widget.exe`.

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
