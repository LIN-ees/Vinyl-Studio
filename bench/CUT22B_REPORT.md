# Vinyl Studio — Cut 2.2 · Stage 2B 实证基准报告

> 生成时间：`2026-12-26T00:24:34` · `vinyl-widget.exe` = **`6,736,384 B` (6.42 MiB)** · 逻辑 CPU：`32` · 日常 `260` 逻辑 (`325²` 物理)

## 1. Stage 2A vs Stage 2B 同口径对比（含 `spin30` 帧间隔 P50/P95/P99 与 `Fluid Steps`）

| 方案 | 阶段 | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 帧间隔 P50/P95/P99 (ms) | Fluid Steps |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| 2A Daily `Holo` (`325²`) | `spin60` | **94.87** | 122.33 | 81.98 | 0.15% (4.71%) | 4.13% | — | — |
| 2B `Holo` 裸盘 (`fluid_alloc=false`) | `spin60` | **96.82** | 125.16 | 82.21 | 0.09% (2.84%) | 3.7% | 16.6 / 17.2 / **17.5** | `0` |
| 2B `Liquid` 裸盘 (`R16F 160²`, shake) | `spin60` | **97.9** | 124.91 | 82.38 | 0.16% (5.13%) | 4.03% | 16.7 / 17.4 / **17.8** | `455` |
| 2A Daily `Holo` (`325²`) | `spin30` | **94.85** | 122.29 | 81.98 | 0.05% (1.47%) | 2.19% | — | — |
| 2B `Holo` 裸盘 (`fluid_alloc=false`) | `spin30` | **96.82** | 125.16 | 82.21 | 0.12% (3.82%) | 1.19% | 33.4 / 34.2 / **34.6** | `0` |
| 2B `Liquid` 裸盘 (`R16F 160²`, settled) | `spin30` | **97.9** | 124.91 | 82.38 | 0.08% (2.42%) | 2.03% | 33.3 / 34.1 / **34.3** | `0` |
| 2B `Pearl + Aluminum` (`0.84` 底座) | `spin30` | **97.35** | 124.66 | 82.23 | 0.09% (2.83%) | 2.32% | 33.3 / 34.1 / **34.5** | `0` |
| 2A Daily `Holo` (`325²`) | `idle` | **94.85** | 122.29 | 81.98 | 0.0% (0.0%) | 0.0% | — | — |
| 2B `Holo` 裸盘 | `idle` | **96.8** | 125.12 | 82.21 | 0.0% (0.0%) | 0.0% | 0 frames | `0` |
| 2B `Liquid` 裸盘 | `idle` | **97.88** | 124.88 | 82.38 | 0.0% (0.0%) | 0.0% | 0 frames | `0` |
| 2B `Pearl + Aluminum` | `idle` | **97.35** | 124.66 | 82.23 | 0.0% (0.0%) | 0.0% | 0 frames | `0` |

## 2. 自适应 `30fps` 抖动门禁（`P99 <= 45.0 ms` 且 CPU ≤ `spin60`）与 `Fluid Steps` 门禁

- `30fps` 结论：**`FAIL_ROLLBACK_60FPS`**
- `Holo spin30 P99` = **`34.57 ms`** · `spin30 CPU 1-core` = **`3.82%`** vs `spin60` = **`2.84%`**
- `Fluid Steps` 门禁：**`PASS`** · `holo={'spin60': 0, 'spin30': 0, 'idle': 0}` · `liquid={'spin60': 455, 'spin30': 0, 'idle': 0}` · `pearl_alu={'spin30': 0, 'idle': 0}`

## 3. 模块化代码统计 (`crates/vinyl-widget/src`)

| 文件 | 行数 | 字节数 |
| :--- | :---: | :---: |
| `crates/vinyl-widget/src/bench_runner.rs` | 391 | 15,438 |
| `crates/vinyl-widget/src/config.rs` | 246 | 6,265 |
| `crates/vinyl-widget/src/drag.rs` | 200 | 7,014 |
| `crates/vinyl-widget/src/main.rs` | 795 | 30,158 |
| `crates/vinyl-widget/src/palette.rs` | 319 | 9,728 |
| `crates/vinyl-widget/src/physics.rs` | 524 | 17,562 |
| `crates/vinyl-widget/src/renderer/audit.rs` | 105 | 3,951 |
| `crates/vinyl-widget/src/renderer/cover.rs` | 124 | 4,757 |
| `crates/vinyl-widget/src/renderer/fluid_pass.rs` | 312 | 10,769 |
| `crates/vinyl-widget/src/renderer/geometry.rs` | 39 | 1,634 |
| `crates/vinyl-widget/src/renderer/mod.rs` | 797 | 31,220 |
| `crates/vinyl-widget/src/renderer/pipelines.rs` | 286 | 9,637 |
| `crates/vinyl-widget/src/shaders/bake.wgsl` | 162 | 6,275 |
| `crates/vinyl-widget/src/shaders/blit_mip.wgsl` | 46 | 1,508 |
| `crates/vinyl-widget/src/shaders/common.wgsl` | 148 | 4,297 |
| `crates/vinyl-widget/src/shaders/disc.wgsl` | 141 | 6,372 |
| `crates/vinyl-widget/src/shaders/disc_holo.wgsl` | 29 | 1,648 |
| `crates/vinyl-widget/src/shaders/disc_liquid.wgsl` | 22 | 1,220 |
| `crates/vinyl-widget/src/shaders/disc_pearl.wgsl` | 7 | 495 |
| `crates/vinyl-widget/src/shaders/fluid.wgsl` | 92 | 3,131 |
| `crates/vinyl-widget/src/shaders/mod.rs` | 85 | 3,220 |
| `crates/vinyl-widget/src/shaders/plinth.wgsl` | 119 | 5,031 |
| `crates/vinyl-widget/src/shaders/shadow.wgsl` | 25 | 760 |
| `crates/vinyl-widget/src/shaders/tonearm.wgsl` | 347 | 18,843 |
| `crates/vinyl-widget/src/smtc.rs` | 503 | 20,419 |
| `crates/vinyl-widget/src/tests.rs` | 282 | 10,944 |
| `crates/vinyl-widget/src/win32_shell.rs` | 455 | 18,032 |
| **`.rs` 合计** | **5463** | **200,748** |
| **`.wgsl` 合计** | **1138** | **49,580** |
| **Release `vinyl-widget.exe`** | — | **6,736,384** |
