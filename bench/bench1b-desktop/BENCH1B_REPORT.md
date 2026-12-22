# Vinyl Studio — Cut 2.1 (`Bench 1b`) 桌面挂件内存与功耗决胜局报告

> 生成时间：`2026-12-23T00:30:55` · 物理画布：**`512×512`** · 逻辑 CPU：`32`

## 1. 硬件、显示与二进制指纹

- **A1 宿主信息**：`—` · 唱片/材质：`PRISM/holo_glitter`
- **A2 宿主信息**：`—` · 备注：`native_css_no_raf_display_240hz`
- **B 宿主信息**：`—` · GPU：`Intel(R) UHD Graphics DRIVER= BACKEND=Dx12 VENDOR=0x8086`
- **冷启动首帧 (`ms`)**：A1 = **`2560.13`** · A2 = **`295.51`** · B = **`2311.61`**
- **Release 二进制体积**：`wv2-bench.exe` = `282,624 B` · `wgpu-bench.exe` = `4,905,984 B`
- **B 透明角与 `WM_NCHITTEST` 自测**：`['HOST_INFO mode=b pid=20864 dpi=120 scale=1.250 display_hz=240 phys_size=512x512', 'ADAPTER=Intel(R) UHD Graphics DRIVER= BACKEND=Dx12 VENDOR=0x8086', 'ALPHA_MODES=[Auto, Inherit, Opaque, PostMultiplied, PreMultiplied] HAS_PREMULTIPLIED=true', 'PLACEHOLDER_TEX_BYTES=3248128 (~3.10 MB, +2x512 swapchain ~2.0 MB)', 'CORNER_ALPHA_OK=true CENTER_OK=true corners=[[0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]] center=[36, 74, 148, 255]', 'NCHITTEST_SELFTEST_OK=true']`

## 2. A1 / A2 / B 同口径实测对比表（独占物理内存 Private WS · 共享/专用 VRAM · 功耗）

| 方案 | 阶段 | 进程数 | Private WS 中位/峰值 (MB) | Private Commit (MB) | Total WS (MB) | Shared / Ded VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 实测 FPS |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| A1 (WebView2+WebGL2) | `spin60` | 8 | **146.03** / 161.92 | 215.59 | 479.62 | 41.21 / 0.0 | 1.41% (45.0%) | 10.32% | 65.20 |
| A1 (WebView2+WebGL2) | `spin30` | 8 | **142.17** / 144.96 | 209.74 | 484.69 | 40.75 / 0.0 | 1.25% (40.06%) | 3.05% | 477.73 |
| A1 (WebView2+WebGL2) | `idle` | 8 | **142.61** / 143.22 | 211.3 | 479.06 | 40.75 / 0.0 | 0.24% (7.63%) | 0.0% | 0.00 |
| A1 (WebView2+WebGL2) | `suspend` | — | — | — | — | — | — | — | — |
| A2 (WebView2 纯 CSS) | `spin_css` | 7 | **90.87** / 92.84 | 147.48 | 367.19 | 26.84 / 0.0 | 0.73% (23.52%) | 8.12% | native/n/a |
| A2 (WebView2 纯 CSS) | `idle` | 7 | **92.61** / 92.61 | 150.54 | 379.55 | 26.84 / 0.0 | 0.04% (1.15%) | 0.0% | native/n/a |
| B (Native wgpu DX12) | `spin60` | 1 | **91.48** / 91.48 | 118.43 | 126.84 | 82.7 / 0.0 | 0.09% (2.83%) | 2.16% | 60.03 |
| B (Native wgpu DX12) | `spin30` | 1 | **91.48** / 91.48 | 118.39 | 126.85 | 82.7 / 0.0 | 0.09% (3.0%) | 1.2% | 30.00 |
| B (Native wgpu DX12) | `idle` | 1 | **91.41** / 91.43 | 118.26 | 126.78 | 82.7 / 0.0 | 0.01% (0.42%) | 0.0% | 0.00 |

## 3. WebView2 `TrySuspend` 恢复与 5s 优雅销毁（防 Job 掩盖）

- **A1 `TrySuspend`**：`SUSPEND_OK=—` · 唤醒首帧 `RESUME_FRAME_MS=—`
- **A1 5s 自行退出验证**：`{}`
- **A2 5s 自行退出验证**：`{'checked': True, 'graceful_exit_within_5s': True, 'self_exit_sec': 0.29, 'remaining_pids_at_5s': []}`

## 4. 三档架构决策矩阵落位

- **判定档位**：**`YELLOW_EVALUATE_DELTA`**
- **`6 RPM (60fps)` Private WS 差值 (A1 − B)**：**`54.55 MB`**
- **建议结论**：A1 Private WS=146.03 MB (delta vs B=54.55 MB), CPU=1.41%: evaluate CPU/GPU ratio and 30fps power before deciding.

> 说明：如最终决定切换原生 `wgpu` 挂件，挂件高频控制走零延迟原生 Win32 右键/托盘菜单（放弃按需 WebView2 小抽屉），按需 WebView2 仅留给 Cut 3 完整 Studio 主窗。
