<div align="center">

<img src="assets/vinyl-studio-icon.png" width="88" alt="Vinyl Studio 图标" />

<h1>Vinyl Studio</h1>

<p><strong>极简、纯原生 Rust + DX12 打造的 Windows 10/11 黑胶唱片桌面挂件。</strong></p>

<p>
  <a href="https://github.com/LIN-ees/Vinyl-Studio/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/LIN-ees/Vinyl-Studio/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="https://github.com/LIN-ees/Vinyl-Studio/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/LIN-ees/Vinyl-Studio" /></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/License-MIT-C67422.svg" /></a>
  <a href="https://lin-ees.github.io/Vinyl-Studio/"><img alt="Live WebGL2 Demo" src="https://img.shields.io/badge/Demo-WebGL2%20Playground-234682" /></a>
</p>

<p>
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p>
  <a href="https://lin-ees.github.io/Vinyl-Studio/"><strong>▶ 在线试玩 WebGL2 互动黑胶</strong></a>（macOS / Linux / 手机端）
  &nbsp;·&nbsp;
  <a href="https://github.com/LIN-ees/Vinyl-Studio/releases/latest"><strong>⬇ 下载 Windows 绿色便携版</strong></a>
</p>

</div>

<!-- 可选：后续可在此处替换为 15 秒 60fps 真机实拍演示 GIF/MP4（播放 → 拖拽晃动液体胶 → 悬停进度条拖拽 → 点击歌名切回播放器 → 切换铝底座）。 -->

<table>
  <tr>
    <td align="center"><img src="assets/showcase/space_gray_pearl_dark.png" width="380" alt="阳极氧化 Space Gray 底座搭配 Pearl 珠光盘（深色背景）" /><br /><sub>阳极氧化 <b>Space Gray</b> · <b>Pearl</b> 珠光盘（深色）</sub></td>
    <td align="center"><img src="assets/showcase/space_gray_pearl_light.png" width="380" alt="阳极氧化 Space Gray 底座在暖纸底色上的悬浮 HUD 胶囊" /><br /><sub>阳极氧化 <b>Space Gray</b> · 暖纸与悬浮 HUD（浅色）</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="assets/showcase/light_aluminum_playing.png" width="380" alt="阳极氧化 Aluminum 底座在暖纸底色上的针孔 LED 播放态" /><br /><sub>阳极氧化 <b>Aluminum</b> · 暖纸与针孔 LED（浅色）</sub></td>
    <td align="center"><img src="assets/showcase/space_gray_holo_dark.png" width="380" alt="阳极氧化 Space Gray 底座搭配 Holo 全息盘（深色背景）" /><br /><sub>阳极氧化 <b>Space Gray</b> · <b>Holo</b> 全息盘（深色）</sub></td>
  </tr>
</table>

---

## 核心亮点

- **轻量纯原生（`5.40 MiB`）**：常驻挂件为单个 Rust + DirectX 12 进程，**零**内置 WebView2 / Electron 运行时，默认**零**加载网络 DLL，闲时 **`0.0%` CPU / GPU**。
- **真实质感、底座与 Glass Sleeve**：4 套程序化黑胶材质（`Classic` / 惯性晃动 `Liquid` / `Holo` / `Pearl`），搭配裸盘、`Aluminum` / `Space Gray` / `Walnut` / 烟熏 `Acrylic` 底座，或 **Glass Sleeve（液态玻璃封套）**——`B. Liquid Glass` 一体成型 `7.5 DIP` 折射厚边、黑胶穿边雾化折射 + 抽出/抬起/浮置封皮之上旋转（真镂空圆孔）、稳态 `~238 DIP` 跑道真跨进程穿透。
- **系统级真毛玻璃悬停交互**：首次悬停才懒加载的悬浮胶囊采用原生 **`HostBackdropBrush` 实时磨砂**（复用 `wgpu` DX12 队列，4 步 Vibrancy 效果链：`22 DIP` 模糊、`1.4×` 饱和度、Luminosity 明度上下限与微弱封面染色），内置 4 条件自动降级至纯软件 Layered 后端；支持 `350 ms` 线性光切歌溶图、可展开拖拽进度条（含实时时间码）、统一 `IDC_HAND` 悬停手型光标与点击歌名唤起播放器。
- **可靠的 Windows 体验**：原生 SMTC 零轮询同步、浏览器音频屏蔽、托盘左键一键显隐、可选全局热键、事件驱动全屏自动休眠、锁定穿透 + 深浅任务栏自适应托盘解锁、Explorer 重启托盘复活、拔屏自动回迁与可选便携模式。
- **坚持做减法**：无桌面滚动歌词、无花哨频谱柱、无遥测与账号；内置 **Appearance Studio** 默认静音启动、关闭即彻底退出。

---

## 快速安装

### Scoop（推荐）

```powershell
scoop install https://github.com/LIN-ees/Vinyl-Studio/releases/latest/download/vinyl-studio.json
```

*自动写入 `portable.flag`、升级无损保留 `data/` 配置，并在开始菜单创建快捷方式。*

### 绿色便携 Zip

1. 前往 [GitHub Releases](https://github.com/LIN-ees/Vinyl-Studio/releases/latest) 下载 `VinylStudio-v0.6.0-win64-portable.zip`。
2. 解压至任意目录双击 `vinyl-widget.exe` 即可运行。*（可选：在同级新建空文件 `portable.flag`，配置将保存在 `.\data\`。）*

> **Windows SmartScreen 提示：** 发行包由 GitHub Actions 从公开源码自动编译，未购买商业 EV 代码签名证书。首次启动若出现拦截提示，可先核对 `SHA256SUMS.txt`，再点击 **更多信息 → 仍要运行**：
> ```powershell
> Get-FileHash .\VinylStudio-v0.6.0-win64-portable.zip -Algorithm SHA256
> ```

**系统要求：** Windows 10/11（x64），支持 DirectX 12 与 DirectComposition。系统级 `HostBackdropBrush` 实时毛玻璃 HUD 需 **Windows 10 1809+（Build `>= 17763`）**，在 Build `< 17763`、关闭系统透明效果（`EnableTransparency == 0`）、高对比度模式、运行时创建失败或设置 `VINYL_HUD_BACKDROP=off` 时自动无感回退至纯软件 `Layered` 后端。仅在打开 **Appearance Studio...** 时需要 Microsoft Edge WebView2 Runtime。

---

## 播放器兼容性（Windows SMTC）

挂件通过 Windows 原生 **SMTC** 事件驱动同步（零轮询），进度条与拖拽 Seek 严格取决于播放器上游上报的能力：

| 播放器 | 封面与歌名 | 播放 / 暂停 / 切歌 | 进度与拖拽 Seek | 点击歌名切回 | 验证状态 |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **网易云音乐** | 支持（`135×135` JPEG） | 支持 | 否（上游返回 `end=0` / `can_seek=false`） | 支持 | 已真机实测（`v0.4.0`） |
| **Spotify** | 支持 | 支持 | 预期支持（SMTC 标准） | 支持 | 已映射 UWP AUMID |
| **Apple Music（Win11）** | 支持 | 支持 | 预期支持（SMTC 标准） | 预期支持 | 已映射友好名 |
| **Edge / Chrome / Firefox / Brave** | 视网页而定 | 支持 | 视网页而定 | 不冷启动浏览器 | 支持在 `Media Source` 一键屏蔽 |
| **QQ 音乐** | 预期支持 | 预期支持 | 视版本而定 | 预期支持 | 已映射友好名 |
| **foobar2000 / MusicBee / PotPlayer / VLC** | 需 SMTC 插件/开关 | 预期支持 | 视插件而定 | 预期支持 | 已映射友好名 |

---

## 交互速查

| 操作 | 手势 / 入口 |
| :--- | :--- |
| 移动挂件 | 左键拖拽 |
| 播放 / 暂停 | 双击挂件、悬停 HUD 按钮或右键菜单 |
| 缩放尺寸（`160–520 px` 逻辑像素） | 悬停 + `Ctrl + 滚轮`（或右键 `Size`） |
| 拖拽跳转进度 *（音源支持时）* | 悬停 HUD 底部进度条并拖动 |
| 唤起当前播放器 | 点击 HUD 歌名区域 |
| 显示 / 隐藏挂件 | 左键单击托盘图标、右键 `Hide Widget` 或自定义 `toggle_hotkey` |
| 锁定鼠标穿透 | 右键 → `Lock Click-Through`（通过托盘图标解锁） |
| 全屏自动休眠 | 右键 → `Auto-Hide in Fullscreen`（默认开启） |
| 打开静音外观展厅 | 右键 → `Appearance Studio...` |

> **全屏自动休眠与可选全局热键说明：**
> - **Auto-Hide in Fullscreen** 基于零轮询 `ABN_FULLSCREENAPP` + `SHQueryUserNotificationState`，在全屏游戏、浏览器 `F11` 全屏视频及系统演示模式时自动隐藏并停帧（`0%` CPU/GPU；多屏下为整机级退让，若希望副屏保持显示可在菜单中取消勾选）。它**不会**在 Zoom / Teams / Discord / 腾讯会议的**窗口化共享屏幕**时自动隐藏，此类场景请使用**托盘左键单击**或自定义全局热键一键隐身。
> - **可选全局热键**（`toggle_hotkey`）默认 `null`，绝不默认占用任何系统快捷键。如需开启，可在 `widget.json` 中添加带修饰键的组合（拒绝无修饰键的裸键）：
>   ```json
>   "toggle_hotkey": "Ctrl+Alt+Shift+V"
>   ```
> - **直接拖入本地高清封面覆写**（`.png` / `.jpg` / `.jpeg` / `.webp` / `.bmp`，免按 `Shift`）：播放任意 SMTC 曲目时直接从资源管理器拖入本地图片即可覆写（`Glass Sleeve` 提亮 `10:30` 玻璃倒角、`Turntable` 提亮盘心外缘，无效文件不亮起）。后台线程异步解码并防解压炸弹（`<= 16 MiB`、`<= 8192 px`、`<= 64 MiB` 解码内存），自动修正 EXIF 方向、居中裁剪为 `512×512`（透明像素预铺 `#12141A`）并以 JPEG Q92 原子落盘至 **`%APPDATA%\VinylStudio\covers\`**（Roaming，免自动淘汰；便携模式为 `.\data\covers\`，保留 `.jpg` 后缀方便资源管理器看缩略图）。可在 `Media Source → Restore Original Artwork (Album/Track)`（无覆写时置灰）一键撤销，或 `Open Custom Covers Folder` 打开目录。自动下载的在线缓存则隔离存放在 **`%LOCALAPPDATA%\VinylStudio\cover_cache\`**（Local，上限 `64` 文件 / `16 MiB` LRU）。
> - **可选在线高清封面补全（`Media Source → Fetch HD Artwork (Online)`，配置 `"fetch_hd_cover": false` 默认关闭）**：默认不加载 `winhttp.dll`、零外连。主动开启后，仅对近似正方形低清封面（`min_side < 256`、`0.8 <= w/h <= 1.25`，拦截 16:9 网页视频）向 Apple iTunes Search API（严格 `HTTPS` 443、禁用重定向）发送当前歌曲的 `(title, artist, album)`（不含任何设备标识）；先拉 `100×100` 经 `64-bit dHash`（`≤ 14/64`）与 `OKLab` 色差（`ΔE ≤ 0.14`）双校验通过后再下载原始 `600×600` JPEG，缓存于 `%LOCALAPPDATA%\VinylStudio\cover_cache\`（便携模式为 `.\data\cover_cache\`，上限 `64` 文件 / `16 MiB` LRU，随时删除该目录即可清空）。
> - **Glass Sleeve（液态玻璃封套）与方向配置**（右键 `Plinth → Glass Sleeve`）：`B. Liquid Glass` 超椭圆 Squircle 封套（`r = 22 DIP, n = 3.6`）配 `7.5 DIP` 折射厚边（黑胶穿过倒角时 `0.52` 权重真实采样雾化折射，仅四角拐点施加 `±0.35 px` 微色散）。点击播放执行 `820 ms` 抽出 → 抬起 → 浮置封皮之上旋转（带柔化内倒角真镂空圆孔），暂停 `580 ms` 收回，播放切歌带 `500 ms` 防抖与 `960 ms` 换盘仪式；稳态下旁边 `~238 DIP` 透明跑道通过 `SetWindowRgn` 真跨进程点穿。**低清封面与 HUD 说明**：针对网易云等 `135×135` 低清 SMTC 缩略图，默认离线模式仅在 GPU 侧运行纯 WGSL Rec.709 `Y`-CAS + 轻度平坦区去块与交错梯度微粒（`upscale_ratio > 1.5`，高清封面严格 `0.0` 噪点）。悬停胶囊采用 `HostBackdropBrush` 系统级实时毛玻璃 Squircle（Glass Sleeve `r = 22 DIP` / 唱盘 `r = 11.5 DIP`，`n = 3.6`）+ `10:30`/`4:30` 双侧棱镜高光与精确空心阴影，支持 4 条件自动降级及 `VINYL_HUD_BACKDROP=off` 强制回退。滑出方向默认 `"auto"`（贴屏边缘自动朝余量更大一侧翻转），如需固定可在 `widget.json` 配置：
>   ```json
>   "sleeve_direction": "auto" // "auto" | "right" | "left"
>   ```

---

## 实证性能与底层细节

实测于 Windows 11 真实桌面（`2560×1440 @ 240 Hz`、`120 DPI / 1.25×`、`Intel(R) UHD Graphics` DX12）。完整报告：[`bench/V031_REPORT.md`](bench/V031_REPORT.md) 与 [`bench/bench1b-desktop/BENCH1B_REPORT.md`](bench/bench1b-desktop/BENCH1B_REPORT.md)。

### `v0.6.0` 常驻挂件（`625×325` 液态玻璃封套 / `325×325` 方形 · `Pearl` / `Holo`）

| 指标 | `v0.6.0` 打包实测（`HostBackdropBrush`） | `v0.5.2`（纯 `Layered`） |
| :--- | :---: | :---: |
| 主程序体积（`vinyl-widget.exe`） | **`5.40 MiB`**（`5,667,328 B`，**`+88.0 KiB`**） | `5.32 MiB`（`5,577,216 B`） |
| 工作室宿主（`vinyl-studio-host.exe`） | **`532.0 KiB`**（`544,768 B`，**`+0 B`**） | `532.0 KiB`（`544,768 B`） |
| 便携 Zip（`win64`） | **`2.52 MiB`**（`2,637,842 B`，**`+28.7 KiB`**） | `2.49 MiB`（`2,608,451 B`） |
| `dwm.exe` GPU 3D（S2 悬停暂停 / S3 悬停旋转 / S4 滚动代码） | **`0.00%`** / **`3.64%`** / **`3.50%`** | `0.00%` / `2.66%` / `2.92%` |
| 悬停前 DLL（`d3d11` / `coremessaging` / `winhttp` / `WebView2`） | **`0`** / **`0`** / **`0`** / **`0`** | **`0`** / **`0`** / **`0`** / **`0`** |
| 首次悬停后 DLL（毛玻璃模式；应用自身零创建 D3D11 设备） | `d3d11.dll`、`coremessaging.dll` / `0` `d3d11on12` / `0` `winhttp` / `0` `WebView2` | `0` / `0` / `0` / `0` |
| 单核 CPU % / GPU 3D %（闲置及 S2 悬停暂停） | **`0.0%`** / **`0.0%`** | **`0.0%`** / **`0.0%`** |

> **为什么空载也有 ~97 MB 内存 / ~82 MB 共享显存？**
> 自有纹理、Mipmap 与懒分配流体 FBO 合计 **`< 4 MB`**；`Glass Sleeve` 着色器与封套管线仅在开启时懒编译（`625×325` 宽跑道交换链与封套管线实测较唱盘态增耗 `+8.38 MB` Private WS / `+4.85 MB` Shared VRAM）；首次切歌时会按需懒分配 `1.31 MiB`（`512×512` 3-mip）跨帧溶图纹理（启动/未切歌 `+0.00 MB`，DX12 堆子分配实测净增 `~0.2 MB`）。其余为 Windows DX12 运行时、Intel 用户态驱动与 DirectComposition 交换链的固有底座。

### 同机架构决胜局（`Bench 1b` · `512×512`）

| 方案 | 阶段 | 进程数 | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | 整机 CPU (单核) | GPU 3D % |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **原生 `wgpu` DX12** | `spin60`（60 fps） | **1** | **91.48** | **118.43** | 82.70 | **0.09%**（`2.83%`） | **2.16%** |
| **原生 `wgpu` DX12** | `spin30`（30 fps） | **1** | **91.48** | **118.39** | 82.70 | **0.09%**（`3.00%`） | **1.20%** |
| **原生 `wgpu` DX12** | `idle` | **1** | **91.41** | **118.26** | 82.70 | **0.01%**（`0.42%`） | **0.00%** |
| WebView2 + WebGL2 | `spin60` | 8 | 146.03 | 215.59 | 41.21 | 1.41%（`45.00%`） | 10.32% |
| WebView2 + WebGL2 | `idle` | 8 | 142.61 | 211.30 | 40.75 | 0.24%（`7.63%`） | 0.00% |

<details>
<summary><strong>技术实现细节（Win32 / DX12 / OKLab）</strong></summary>

- **DirectComposition 交换链**：`DxgiFromVisual` + `WS_EX_NOREDIRECTIONBITMAP` + `PreMultiplied` 非 sRGB `Bgra8Unorm`（`desired_maximum_frame_latency = 1`），全局左上 `10:30` 光源、`fwidth(r)` 抗摩尔纹各向异性沟槽、线性光 Alpha 加权 Mipmap、懒分配 `160×160 R16Float` 流体模拟与按需懒分配 `1.31 MiB`（`512×512` 3-mip）线性光切歌溶图 + OKLab 高光插值。
- **懒加载 `HostBackdropBrush` 伴随 HUD（Path A）**：在 Windows 10 1809+（Build `>= 17763`）上，首次悬停才初始化 `Windows.UI.Composition`（系统内部按需拉入 `coremessaging.dll` 与 `d3d11.dll`，应用自身**零创建** D3D11/D3D11On12 设备，且首次悬停前严格 `0` 加载）；复用 `wgpu` DX12 `ID3D12Device` + `ID3D12CommandQueue` 与双 `CreateSwapChainForComposition`（`FLIP_DISCARD` / `PREMULTIPLIED` / `BGRA8` / `256 B` 行距 / `1000 ms` 栅栏超时），串联 4 步 Vibrancy 效果链（`GaussianBlur` → `Saturation` → `Blend(COLOR)` 适配 `dwmcore.dll` Luminosity 互换特性 → `Composite(SOURCE_OVER)`），配精确 `n = 3.6` 空心阴影 + `0.35 px` 内缩几何裁剪，隐藏时立即解绑并释放交换链。在 Build `< 17763`、关闭系统透明、高对比度、运行时失败或 `VINYL_HUD_BACKDROP=off` 时自动回退纯软件 Direct2D + 灰度 DirectWrite；隐藏即销毁定时器归零。
- **感知色彩与对比度**：`32×32` 封面采样 `< 0.35 ms` 提取 OKLab 色盘；动态强调色恒定色相二分压入 sRGB 色域，并通过 WCAG 对比度校验（深色 `#14161D` `≥ 4.5:1`，浅色 `#FAF8F5` `≥ 3.8:1`）。
- **安全系统集成**：严格过滤 `EnumWindows` + `IApplicationActivationManager`（零 `AttachThreadInput`）；`TaskbarCreated` 幂等复活托盘与 AppBar；`ABN_FULLSCREENAPP` + `SetWinEventHook(WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)` 全屏自动休眠；可选 `RegisterHotKey`（强制 `MOD_NOREPEAT`，拒绝裸键）；`Shell_TrayWnd` DPI + `SystemUsesLightTheme` 直通 BGRA 托盘图标；`ScaleFactorChanged` 比例拖拽重锚定、`WM_DISPLAYCHANGE` 拔屏回迁、`WM_POWERBROADCAST` 休眠停复帧。
- **双进程物理隔离**：可选的 `vinyl-studio-host.exe`（`532.0 KiB`）编译期嵌入 Web Studio `dist/`，独立运行 WebView2，关窗即完全退净，绝不污染常驻挂件。

</details>

---

## 从源码构建

依赖：Node.js 22+、`pnpm` 10+、Rust stable（`x86_64-pc-windows-msvc`）、Visual Studio C++ Build Tools + Windows 10/11 SDK（`rc.exe` 用于嵌入图标与 `VS_VERSION_INFO`）。

```powershell
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test
pnpm build

cargo test --release --manifest-path crates/vinyl-studio-host/Cargo.toml
cargo test --release --manifest-path crates/vinyl-widget/Cargo.toml

# 一键产出 release\VinylStudio\、便携 Zip、SHA256SUMS.txt 与 release\vinyl-studio.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-release.ps1
```

重新生成 `assets/vinyl-studio.ico` 与 `assets/vinyl-studio-icon.png`：

```powershell
python scripts/generate_icon.py
```

---

## 更新日志与许可证

- 面向用户的版本演进见 [CHANGELOG.md](CHANGELOG.md)。
- 基于 [MIT License](LICENSE) 开源 © 2026 rain。
