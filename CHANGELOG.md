# Changelog

All notable user-facing changes to **Vinyl Studio** are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.3.1] - 2026-12-30

### Added
- Multi-size Windows icon (`16–256 px`, PNG-compressed for `48/64/256 px`) and embedded PE version metadata (`0.3.1.0`) for both executables.
- Adaptive high-DPI system tray icon aligned with the primary taskbar DPI and Windows 11 light/dark taskbar theme.
- Automatic recovery after Explorer restarts (`TaskbarCreated`), display disconnects (docks widget back onto the primary monitor), mixed-DPI drag resizing, and system suspend/resume.
- Clear English error dialog on startup when DirectX 12 / DirectComposition is unavailable (e.g., basic RDP sessions).

### Changed
- Renamed **Open Studio...** to **Appearance Studio...** and defaulted it to a muted visual preview (`Appearance Preview · Muted`) with zero audio context creation until you raise volume or drop a local audio file.
- Improved executable footprint (`vinyl-widget.exe` reduced to `6.65 MiB`).

## [0.3.0] - 2026-12-30

### Added
- Click the track title on the hover HUD pill to safely focus or restore the active desktop/UWP media player window.
- Expandable hover progress bar (`2.0 → 4.5 DIP`) with live `MM:SS / MM:SS` timecode preview and smooth scrubbing for players that expose seek support.
- WCAG-verified OKLab dynamic accent color derived from album artwork (keeping classic Braun amber on default and monochrome covers), plus a compact **Hover HUD** submenu toggle.

### Fixed
- Eliminated the empty gap before the player source label when long artist names are trimmed inside compact HUD pills.

## [0.2.1] - 2026-12-30

### Changed
- Unified anodized Aluminum, Walnut, and Acrylic plinth drop shadows with the hover HUD's soft top-left `10:30` directional lighting (eliminating shadow glow on dark wallpapers).
- Added responsive HUD pill widths (`220–240 DIP`) for small widgets and plinth modes, plus compact source labels (`NetEase`, `QQ`, `Apple`) to give artist names more breathing room.
- Replaced the flat top highlight line on dark HUD pills with a smooth vertical corner-wrapping inner highlight.

## [0.2.0] - 2026-12-26

### Added
- Companion hover HUD pill rendered with pure-software Direct2D and grayscale DirectWrite (lazy-initialized on first hover, strict `0%` idle CPU/GPU when hidden).
- Smart media source governance in the context menu: pin a player, auto-switch intelligently, or block browser tabs from hijacking the vinyl display.
- Auto-flip placement when positioned near the bottom taskbar or right monitor edge.

## [0.1.0] - 2026-12-26

### Added
- First portable dual-executable release: native Rust + DirectX 12 DirectComposition desktop vinyl widget (`0` resident WebView2 DLLs) paired with an isolated on-demand WebView2 Studio window.
- Four procedural vinyl finishes (`Classic`, inertial `Liquid`, `Holo`, `Pearl`), three plinth skins (`Aluminum`, `Walnut`, `Smoked Acrylic`) plus naked mode, and three visual speeds (`6 / 12 / 33⅓ RPM`).
- Real-time Windows SMTC sync with album cover extraction, OKLab color palettes, `Ctrl + Scroll` resizing (`160–520 px`), click-through lock with tray unlock, optional `portable.flag` mode, and opt-in startup with Windows.
