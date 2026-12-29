# Vinyl Studio — v0.3.1 止血与门面实证报告（Option 3A）

> 生成时间：`2026-12-30` · 基准对比：`v0.3.0` (`dcc33a7`) → `v0.3.1`（未提交，待验收） · 数据文件：[cut_v031_results.json](file:///g:/Vinyl-Studio/bench/cut_v031_results.json)

## 1. 交付范围与硬底线核查

- **零新增外部 Crate / 零新增 `windows` feature**：仅使用本机 Windows SDK `rc.exe` 编译 `.ico` 与 `VS_VERSION_INFO`。
- **明确跳过项（零触碰）**：`wgpu::PipelineCache`、`EmptyWorkingSet` / DXGI `Trim`、`WorkerW` 贴壁纸层、根 Cargo Workspace、新底座、切歌渐色、落针拟音。
- **仓库卫生**：已删除未跟踪 `debug.log`（`1,905 B`），已 `git rm` 树中 2 个 Phase 0 预编译二进制（`phase0-bench/bench1-memory/widget_native.exe`、`phase0-bench/bench5-idle-hittest/hittest_bench.exe`，未重写历史）；`.git` 历史体积 `11.64 MiB`（`403` 松散对象，`release/` 从未入库）。

## 2. 二进制体积、PE 元数据与图标核查

| 产物 | `v0.3.0` | `v0.3.1` | 变化 | PE `FileVersion` / `Product` / `Company` / `Icon` |
| :--- | :---: | :---: | :---: | :--- |
| [vinyl-widget.exe](file:///g:/Vinyl-Studio/release/VinylStudio/vinyl-widget.exe) | `6,981,120 B` (`6.66 MiB`) | **`6,968,320 B` (`6.65 MiB`)** | **`-12,800 B`** | `0.3.1.0` / `Vinyl Studio` / `Vinyl Studio Contributors` / `32×32` OK |
| [vinyl-studio-host.exe](file:///g:/Vinyl-Studio/release/VinylStudio/vinyl-studio-host.exe) | `~541 KiB` (Cut 4 `528.5 KiB`) | **`596,992 B` (`583.0 KiB`)** | `+~54.5 KiB` | `0.3.1.0` / `Vinyl Studio` / `Vinyl Studio Contributors` / `32×32` OK |
| [vinyl-studio.ico](file:///g:/Vinyl-Studio/assets/vinyl-studio.ico) | 无 | **`58,028 B`（7 帧）** | 新增 | `16/20/24/32` 32bpp DIB + `48/64/256` Paeth PNG（`256×256` = `38,908 B`，远低于 262 KB 原始 BMP） |

> 图标生成脚本已保留：[scripts/generate_icon.py](file:///g:/Vinyl-Studio/scripts/generate_icon.py)。双 EXE 均已按 `SM_CXSMICON` 与 `SM_CXICON` 分别两次调用 `LoadImageW` 设置窗口大小图标。

## 3. 代码行数（严守生产 `.rs` `< 800` 行）

| 文件 | `v0.3.0` 行数 | `v0.3.1` 行数 | 说明 |
| :--- | :---: | :---: | :--- |
| [crates/vinyl-widget/src/main.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/src/main.rs) | `786` | **`793`** | 接线 OS 事件与无 panic 启动流程 |
| [crates/vinyl-widget/src/renderer/mod.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/src/renderer/mod.rs) | `797` | **`758` (`-39`)** | 初始化拆入 `pipelines.rs::init_windowed_surface` 并返回 `Result` |
| [crates/vinyl-widget/src/win32_shell.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/src/win32_shell.rs) | `592` | **`555` (`-37`)** | 监听 `TaskbarCreated` / `WM_DISPLAYCHANGE` / `SPI_SETWORKAREA` / `WM_POWERBROADCAST` |
| [crates/vinyl-studio-host/src/main.rs](file:///g:/Vinyl-Studio/crates/vinyl-studio-host/src/main.rs) | `756` | **`747` (`-9`)** | 双尺寸 `LoadImageW` + 标题 `Vinyl Studio — Appearance` + `hosted: true` |
| [crates/vinyl-widget/src/tray_icon.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/src/tray_icon.rs) | 新增 | **`360`** | `Shell_TrayWnd` DPI + `SystemUsesLightTheme` + 非预乘直通 BGRA + `2×2` 中心主轴 |
| [crates/vinyl-widget/src/os_events.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/src/os_events.rs) | 新增 | **`242`** | 混 DPI 拖拽重锚定、拔屏回迁、休眠停复帧、纯英文 CLI 自动静默 `MessageBoxW` |
| [crates/vinyl-widget/build.rs](file:///g:/Vinyl-Studio/crates/vinyl-widget/build.rs) | 新增 | **`139`** | `CARGO_PKG_VERSION` 驱动 `rc.exe`（`WindowsSdkDir` + 降序 SDK 扫描，无手动引号） |

## 4. 真实环境与自动化验证对照（非沙箱实测）

### A. 闲时与闭环资源对照（`325² Holo`，未悬停）

| 指标 | `v0.3.0` 基线 | `v0.3.1` 非沙箱实测 | 差值 |
| :--- | :---: | :---: | :---: |
| `HUD_LAZY_INIT` | `false` | **`false`** | 零退化 |
| `idle` Private WS (MB) | `96.80` | **`97.25`** | `+0.45 MB` |
| `idle` Shared VRAM (MB) | `82.22` | **`82.22`** | **`+0.00 MB`** |
| `idle` CPU 单核 % / GPU 3D % | `0.0% / 0.0%` | **`0.0% / 0.0%`** | 零退化 |
| `post_hide` 8s Private WS (MB) | `96.70 → 100.43` (`+3.73`) | **`96.85 → 100.49` (`+3.64`)** | `-0.09 MB` |
| `post_hide` 8s Shared VRAM (MB) | `81.71 → 81.71` (`+0.00`) | **`81.72 → 81.72` (`+0.00`)** | **`+0.00 MB`** |
| `post_hide` 8s CPU / GPU | `0.0% / 0.0%` | **`0.0% / 0.0%`** | 零退化 |
| WebView2 DLLs | `0` | **`0`** | 零污染 |

- 铝底座深色壁纸阴影核查（`#12141A`）：`max_rgb=[18, 20, 26]`（`samples=738`, `ok=True`）。
- 真实 `cloudmusic.exe` SMTC 联调：正常解码 `135×135` JPEG（`decode_ms=0.11–0.27 ms`、`oklab_ms=0.18–0.32 ms`），策略热切换（拦截浏览器 → 恢复）全部正常，无 `0x80070005`。

### B. 测试与门禁摘要

1. **Web 校验与构建**：`pnpm typecheck` 通过；`pnpm test` **`12/12 PASS` (`148.1 ms`)**（含新增 `VinylAudioEngine never instantiates AudioContext when muted/uninitialized`）；`pnpm build` 通过（`253 ms`）；已确认 `dist/assets/*.js` 内含 `Appearance Preview · Muted` 与 `setAudioMuted`。
2. **Rust 编译与单测（0 warnings）**：
   - `vinyl-studio-host`：**`6/6 PASS` (`0.02 s`)**
   - `vinyl-widget`：**`55/55 PASS`**（含 `display_reclamp_recovers_only_offscreen_windows`、`drag_reanchor_preserves_normalized_proportion_across_dpi_changes`、`adaptive_tray_icon_is_straight_bgra_contrasted_and_centered`、`power_suspend_gates_animation_even_while_playing`；`autostart_registry_roundtrip_on_isolated_test_key` 非沙箱 `1/1 PASS`）
3. **实时 OS 事件探针（`release/VinylStudio/vinyl-widget.exe`）**：`4/4 PASS`（`TRAY_RECREATED=true`、`DISPLAY_RECLAMPED x=2203 y=1023`、`POWER_SUSPENDED=true`、`POWER_RESUMED=true`）。
4. **DWM 回归门禁（`bench/verify_hud_dwm.py`，非沙箱）**：**`17/17 ALL PASS`**。
5. **脱离源码仓库便携打包验证（`bench/verify_cut4.py`）**：**`7/7 ALL PASS`**（冷解包 `extract_ms=1.72 ms`、`first_frame_ms=1859.6 ms`、优雅退净 `1124.9 ms`；热启动 `cache_hit=true`、`extract_ms=0.11 ms`、`first_frame_ms=507.4 ms`、优雅退净 `919.3 ms`；`portable.flag` 与缺失宿主安全报错全通过）。

> 历史基线报告（`bench/V030_REPORT.md`、`bench/cut_v030_results.json`、`bench/CUT4_REPORT.md`、`bench/cut4_results.json`、`bench/renders/v030_dwm_*.png`）已还原保持原状，本轮数据独立保存在 [cut_v031_results.json](file:///g:/Vinyl-Studio/bench/cut_v031_results.json) 与本报告中；**暂未执行 `git commit` 或 `git tag`**。

## 5. 30 秒真机手测清单（封板前）

1. 在资源管理器打开 `release/VinylStudio/`，确认两枚 EXE 显示高清中亮银边 + 暖琥珀黑胶图标，「属性 → 详细信息」显示 `0.3.1.0` / `Vinyl Studio`。
2. 双击 `vinyl-widget.exe`：查看深色任务栏 `20×20` 托盘图标清晰不隐身、中心 `2×2` 银点居中无偏。
3. 右键菜单确认文案为 **`Appearance Studio...`**，打开后显示 `Appearance Preview · Muted`、音量滑杆为 `Muted`，点击播放**唱片转动且完全静音、Windows 音量合成器无声音条目**。
4. 确认满意后告知我提交 `v0.3.1` Commit 与附注标签（随后即可切入开源发版基建：`README` / `LICENSE` / CI / Scoop / GitHub Pages）。
