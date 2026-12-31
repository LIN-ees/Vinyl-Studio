# Changelog

All notable user-facing changes to **Vinyl Studio** are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.5.1] - 2027-01-01

### Added
- **Opt-In Dynamic-WinHTTP HD Artwork Fetching (`Media Source → Fetch HD Artwork (Online)`, config `"fetch_hd_cover": false`)**:
  - Zero new Cargo crates and zero `winhttp.lib` static link — loads `winhttp.dll` strictly on demand from System32 (`LOAD_LIBRARY_SEARCH_SYSTEM32`) so default-off launches keep **`0` network DLLs** and unchanged `0.0%` idle CPU/GPU (`+0.50 MB` Priv WS / `+0.00 MB` Shared VRAM).
  - Security & privacy guardrails: `WINHTTP_OPTION_REDIRECT_POLICY_NEVER`, HTTPS-only port `443` host allowlist (`itunes.apple.com` / `*.mzstatic.com`), `User-Agent: VinylStudio/0.5.1`, `60s` silent backoff on `429`/`403`, response byte caps (`256 KiB` JSON/thumb, `2 MiB` HD), and square aspect filter (`0.8 <= w/h <= 1.25`) blocking 16:9 browser video thumbnails.
  - Empirically tuned storefront routing (`Kana → JP`, `Hangul → US`, `CJK → TW` with `US` fallback, default `US`), title/artist cleaning, `450 ms` debounce with `AtomicU64` cancellation (bypassed when toggled on), two-stage `100×100` `64-bit dHash` (`≤ 14/64`, flat-tolerant) + `OKLab` mean color (`ΔE ≤ 0.14`) gate, and raw `600×600` JPEG atomic disk LRU cache (`64` files / `16 MiB`, mtime-touched on hit, corrupt auto-delete) + `(hash, norm_title)` negative session cache (`128` cap).
  - Seamless in-place `350 ms` linear-light `tex_cover` upgrade preserving the original SMTC palette (zero HUD accent jump, zero `bake_static()` re-bake) and closing the `t >= 440 ms` swap race. `vinyl-studio-host` preserves `"fetch_hd_cover"` across Studio syncs.
  - Added `8` focused offline & GPU regression tests (`76+1(HKCU)+1(ignored)+8+12` tests, `0 warnings`).

### Fixed
- **P1 Disc Center-Label Flash-Back on Track-Switch HD Upgrade**: encoded sleeve-only cover dissolve progress in negative `base_tint.w` (`[-2.0, -1.0]`, zero `Uniforms` growth) so `disc.wgsl` never samples stale `tex_prev_albedo` during an in-place HD upgrade while `sleeve.wgsl` still smoothly dissolves `prev_cover → cover` over `350 ms`.
- **Flat/Blank Cover `dHash` Guard**: `verify_cover_match` now rejects featureless covers (`active_bits < 8`) and enforces strict `raw_h <= 6 && oklab_de <= 0.04` for low-structure minimalist covers (`8 <= active_bits < 20`), preventing unrelated dark/blank covers from cross-matching.

## [0.5.0] - 2026-12-30

### Added
- **Glass Sleeve (`Plinth → Glass Sleeve`, config `"sleeve"`)**: sculpted `B. Liquid Glass` G2 Squircle album tile (`220 × 220 DIP`, `r = 22 DIP, n = 3.6`, lazy-compiled only when enabled; empirical `+7.88 MB` Private WS / `+4.85 MB` Shared VRAM vs `Turntable`) inside a fixed `500 × 260 DIP` runway window (zero resize during animation). Features a `7.5 DIP` sculpted refractive bevel (`0.52` vinyl-through-glass frost refraction during extraction, `mip 1.6`, `ClampToEdge`, corner-only `±0.35 px` R/B micro-dispersion), `mip 6` luminance-adaptive highlights & `10:30`-biased interior contact AO for pure black and pure white covers.
- **Offline Low-Res SMTC Clarity Compensation**: pure-WGSL AMD FidelityFX CAS + gentle flat-zone JPEG deblocking and zero-mean micro-grain (`±0.008`, strictly active only when `upscale_ratio > 1.5`, `0.0` grain on HD covers) keep `135×135` SMTC thumbnails (e.g., NetEase) crisp with 100% zero network traffic; single-sample flat-interior fast path cuts `textureLoad`s by `3×`. *(Opt-in WinHTTP HD album art fetcher with dHash guard is planned for `v0.5.1`.)*
- **Extract-Lift-Float Choreography & Hollow Vinyl**: deterministic `820 ms` Play (extract `±222 DIP` → lift `1.03×` → float above sleeve `198 DIP`), `580 ms` Pause, and `960 ms` Track-Switch Swap ceremony with `500 ms` debounce, `(title, artist)` dedup, and a deferred `pending_swap` buffer (`360 ms` sleeve dissolve, `440 ms` hidden disc `bake_static()`, immediate flush on pause/mode-switch). Enforces a strict `|dx_dip| >= 214.0` layer-swap invariant, smooth mid-flight reversal, and a true hollow center hole (`r_hole = 0.028`) with a softened inner-wall chamfer and subtle `α = 0.12` hole micro-shadow.
- **Minimalist Default `PRISM` Sleeve (`VS-005`)**: dedicated `512×512` radial deep-indigo sleeve artwork with Blue Note twin-corner typography (`PRISM` bottom-left, `VS-005` bottom-right, `>= 16.3 DIP` margins, `>= +7.7 DIP` radial clearance outside the floating `99 DIP` disc, subtle `2×2` Bayer anti-banding dither), stored as an immutable fallback `TextureView` distinct from the spinning center disc label (`VS-004`).
- **True Cross-Process Runway Click-Through & `sleeve_rect` Clamping**: tight rectangular `SetWindowRgn` (`sleeve_rect.inflate(16, 16, 26, 20)`) in both `Paused` and `Floating` states passes clicks across the `~238 DIP` empty runway straight through to other windows; screen-edge clamping, `WM_DISPLAYCHANGE`, and canonical unflipped persistence eliminate the `260 DIP` air wall and `-240 DIP` right-edge restart drift. Optional JSON-only `"sleeve_direction": "auto" | "right" | "left"` in `widget.json`.
- **HUD Step-1 (`hud_glass.rs` Decoupled Surface Layer)**: upgraded to exact `n = 3.6` G2 Squircle (`r = 22.0 DIP` Glass Sleeve / `r = 11.5 DIP` Turntable), `94%` dark (`#14161D`) / `95%` light (`#FAF8F5`) high-opacity fill with `3.5%` artwork tint, and dual `10:30`/`4:30` prism rim highlights *(true OS `HostBackdropBrush` blur is planned for `v0.6.0`)*.

### Fixed
- **P0 Floating-Disc Shadow `tanh()` Overflow Arc**: clamped `tanh()` arguments to `[-5.0, 5.0]` with a `4.5σ` distance cutoff in `sleeve.wgsl` (and defense-in-depth clamps in `plinth.wgsl`), eliminating the 1px black dashed `NaN` arc at `x ≈ 167 / 333 DIP` during `apex_lift` / `flipped_apex`.
- **HUD Paused Dot & Progress Bar**: paused state now retains the status dot slot in muted `#6B7280` (zero `9 DIP` subtitle jump) and renders the paused `2 px` progress bar at legible `rgba(255,255,255,0.24)` dark / `rgba(0,0,0,0.20)` light.
- **Dual-Monitor Borderless Fullscreen Click-Back**: `fullscreen_guard.rs` re-hides the widget when clicking back into a genuinely monitor-covering borderless game on Monitor 1 (excluding desktop, shell, taskbar, own process, and normal maximized windows).
- Eliminated a `328 KiB` binary bloat caused by `image::open` duplicating all 4 image decoders over `BufReader<File>` (reused `std::fs::read` + `image::load_from_memory`; final `v0.5.0` `vinyl-widget.exe` is `6.78 MiB` / `7,107,584 B`, including the embedded `35.3 KiB` dithered `PRISM` sleeve asset).
- Extracted GPU resource builders (`renderer/resources.rs`), `hud_glass.rs`, and animation tick helper (`os_events.rs`) to keep every production `.rs` file `< 800` lines.

## [0.4.0] - 2026-12-30

### Added
- **Event-Driven Fullscreen Auto-Sleep** (`Auto-Hide in Fullscreen`, default on): zero-polling `ABN_FULLSCREENAPP` + `SetWinEventHook(WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` + `SHQueryUserNotificationState` hides the widget and halts DX12 submits during fullscreen games, `F11` video, and system presentation mode. *(Does not detect windowed screen sharing in Zoom/Teams/Discord/Tencent Meeting; use tray left-click or a custom hotkey.)*
- **Tray Left-Click Show/Hide & Opt-In Global Hotkey**: left-clicking the tray icon toggles visibility (`0%` CPU/GPU when hidden; runtime-only, never persisted so relaunches stay visible). Optional `"toggle_hotkey"` in `widget.json` (default `null`, e.g. `"Ctrl+Alt+Shift+V"`) registers via `RegisterHotKey` with `MOD_NOREPEAT` and rejects bare keys without modifiers.
- **`Space Gray` 4th Plinth**: brushed anodized aluminum (`#797E87 → #40444A` diagonal sheen) with horizontal brushed grain, crisp `10:30` cool titanium CNC chamfer, dark-wallpaper-safe neutral shadow (`rgb(14,12,10)`), and recessed machined slotted screws (aligned at `45°`). `vinyl-studio-host` preserves `"space_gray"` when users edit other Studio controls.
- **`350 ms` Linear-Light Track-Switch Dissolve + OKLab Highlight Interpolation**: lazily allocates a single `1.31 MiB` (`512×512` 3-mip) `prev_albedo` texture on the first cover change (`+0.00 MB` on boot/idle; empirical DX12 heap suballocation net delta `~0.2 MB`), dissolves disc/artwork in linear light directly into the razor-sharp new cover (zero sharpness jump at `t = 1.0`), and interpolates highlights/palette in OKLab space with zero per-frame re-bakes and zero HUD CPU redraws.

### Changed
- Redesigned the playing-state status LED into a physical recessed dark bezel socket with a tight zero-additive `mix()` amber pinhole jewel, eliminating white blowout on pale anodized `Aluminum`.
- Added a strictly interior `~0.5–1px` warm-gray perimeter contact rim on silver `Aluminum` plinth so its top-left edge holds cleanly on `#EFECE6` warm paper with zero bright halo on dark wallpapers.
- Extracted CLI benchmark and HUD preview state machines from `main.rs` into `bench_runner.rs` (`797 → 686` lines before features).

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
