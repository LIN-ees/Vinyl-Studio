# Vinyl Studio — Cut 2.2 · Stage 2A 实证基准报告

> 生成时间：`2026-12-23T23:52:40` · `vinyl-widget.exe` = **`6,631,424 B` (6.32 MiB)** · `default_cover_prism.png` = **`118,040 B`** · 逻辑 CPU：`32` · 材质：`PRISM / Holo`（裸盘 `has_plinth = 0.0` · `MemoryUsage`）

## 1. 冷启动拆解（Run 1 vs Runs 2/3 中位数 · 排除 Defender/驱动预热）

- Bench 1b B 首帧基线（`enumerate_adapters`）：**`2311.61 ms`**
- Stage 2A `request_adapter(LowPower)` + 懒编译管线（仅编译激活态）：

| 轮次 | `adapter_ms` | `device_ms` | `pipeline_ms` | `bake_ms` | `first_frame_ms` | 进程墙钟 (`ms`) | 相对 Bench 1b B |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| Run 1（首次） | 1820.01 | 40.94 | 363.34 | 0.6 | **2310.84** | 2874.6 | 1.0× |
| Runs 2–3 中位数 | **714.88** | **44.91** | **369.64** | **0.65** | **1215.8** | 1768.81 | **1.9×** |

- 适配器：`Intel(R)` · `HOST_INFO`: `HOST_INFO pid=14612 dpi=120 scale=1.250 phys=512x512 logical=260 finish=Holo`

## 2. 物理 `512×512` 与日常 `260×260` 逻辑 (`325×325` 物理) 同口径实测（含 `spin30`）

| 方案 | 阶段 | Private WS 中位/峰值 (MB) | Private Commit (MB) | Total WS (MB) | Shared VRAM (MB) | CPU 整机 (单核) | GPU 3D % | 实测 FPS |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| Bench 1b B (`512²`, `MemoryUsage`) | `spin60` | **91.48** / 91.48 | 118.43 | 126.84 | **82.7** | 0.09% (2.83%) | 2.16% | 60.03 |
| 2A (`512²`, `MemoryUsage`) | `spin60` | **95.4** / 95.4 | 122.52 | 131.41 | **82.98** | 0.08% (2.69%) | 5.89% | 60.19 |
| 2A Daily (`260` 逻辑 / `325²`) | `spin60` | **94.87** / 94.87 | 122.33 | 130.89 | **81.98** | 0.15% (4.71%) | 4.13% | 60.17 |
| Bench 1b B (`512²`, `MemoryUsage`) | `spin30` | **91.48** / 91.48 | 118.39 | 126.85 | **82.7** | 0.09% (3.0%) | 1.2% | 30.00 |
| 2A (`512²`, `MemoryUsage`) | `spin30` | **95.38** / 95.4 | 122.48 | 131.39 | **82.98** | 0.05% (1.59%) | 3.25% | 30.00 |
| 2A Daily (`260` 逻辑 / `325²`) | `spin30` | **94.85** / 94.87 | 122.29 | 130.87 | **81.98** | 0.05% (1.47%) | 2.19% | 30.00 |
| Bench 1b B (`512²`, `MemoryUsage`) | `idle` | **91.41** / 91.43 | 118.26 | 126.78 | **82.7** | 0.01% (0.42%) | 0.0% | 0.00 |
| 2A (`512²`, `MemoryUsage`) | `idle` | **95.38** / 95.38 | 122.48 | 131.39 | **82.98** | 0.0% (0.0%) | 0.0% | 0.00 |
| 2A Daily (`260` 逻辑 / `325²`) | `idle` | **94.85** / 94.85 | 122.29 | 130.87 | **81.98** | 0.0% (0.0%) | 0.0% | 0.00 |

## 3. 源码行数与体积清单 (`crates/vinyl-widget`)

| 文件 | 行数 | 字节数 |
| :--- | :---: | :---: |
| `crates/vinyl-widget/src/config.rs` | 178 | 4,718 |
| `crates/vinyl-widget/src/main.rs` | 1046 | 40,088 |
| `crates/vinyl-widget/src/physics.rs` | 383 | 13,091 |
| `crates/vinyl-widget/src/renderer.rs` | 1142 | 45,264 |
| `crates/vinyl-widget/src/shaders.rs` | 791 | 31,800 |
| `crates/vinyl-widget/src/smtc.rs` | 485 | 19,378 |
| `crates/vinyl-widget/src/win32_shell.rs` | 418 | 15,784 |
| `crates/vinyl-widget/Cargo.toml` | 35 | 935 |
| `crates/vinyl-widget/assets/default_cover_prism.png` | binary | 118,040 |
| **`.rs` 合计** | **4443** | **170,123** |
| **Release `vinyl-widget.exe`** | — | **6,631,424** |
