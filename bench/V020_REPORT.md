# Vinyl Studio — v0.2.0 悬浮 HUD 与 SMTC 源治理实证报告

> 生成时间：`2026-12-29T23:31:35` · `vinyl-widget.exe` = **`6,938,624 B` (6.62 MiB)** · 工作区：`(0,0,2560,1380)`

## 1. 懒加载与闲时零功耗核查（`325² Holo`，未悬停）

| 指标 | v0.1.0 基线 | v0.2.0 实测 |
| :--- | :---: | :---: |
| `HUD_LAZY_INIT` | — | **`false`** |
| `idle` Private WS (MB) | `~96.8` | **`96.85`** |
| `idle` Shared VRAM (MB) | `~82.2` | **`82.21`** |
| `idle` CPU 单核 % | `0.0%` | **`0.0%`** |
| `idle` GPU 3D % | `0.0%` | **`0.0%`** |
| WebView2 DLLs | `0` | **`0`** |

## 2. 真实「显示 → 隐藏 `KillTimer`」闭环复测（`--hud-cycle-test`）

| 阶段 | Private WS (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % |
| :--- | :---: | :---: | :---: | :---: |
| `pre_hover`（未初始化） | `97.06` | `81.72` | `0.0%` | `0.0%` |
| `shown`（SDF 软影 + Grayscale D2D） | `99.65` | `81.72` | `0.0%` | `0.0%` |
| `post_hide`（隐藏 8s） | **`99.65`** (`Δ +2.59`) | **`81.72`** (`Δ +0.00`) | **`0.0%`** | **`0.0%`** |

- `post_hide` 模块核查：`wv2_dlls=[]` · `d3d11_loaded=True`
- 实机 SMTC 热策略校验：`block_browsers_ok=True` · `clear_and_auto_ok=True`

## 3. 真机 DWM 与闭环验收门禁

| 校验项 | 实测结果 |
| :--- | :---: |
| `hud_dark_visible_below` | **`PASS`** |
| `hud_light_visible_below` | **`PASS`** |
| `hud_noprogress_visible_below` | **`PASS`** |
| `hud_160_flipped_above` | **`PASS`** |
| `hud_160_clamped_inside_work_right` | **`PASS`** |
| `hud_lazy_init_false_when_unhovered` | **`PASS`** |
| `idle_cpu_zero` | **`PASS`** |
| `idle_gpu_zero` | **`PASS`** |
| `cycle_post_hide_cpu_zero` | **`PASS`** |
| `cycle_post_hide_gpu_zero` | **`PASS`** |
| `cycle_post_hide_vram_delta_le_1mb` | **`PASS`** |
| `smtc_policy_live_hot_update` | **`PASS`** |
| `zero_wv2_dlls` | **`PASS`** |

## 4. 截图坐标明细

- Dark (`260px`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_rect': [237, 478, 562, 551]}`
- Light (`260px`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_rect': [237, 484, 562, 557]}`
- Flip+Clamp (`160px` bottom-right): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'true', 'pill_rect': [2220, 1080, 2545, 1153]}`
- No-Progress (`260px`, `end_sec=0`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_rect': [237, 478, 562, 551]}`

