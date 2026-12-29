# Vinyl Studio — v0.3.0 微交互、Seek 时间码与 OKLab 动态强调色实证报告

> 生成时间：`2026-12-30T00:37:20` · EXE = **`vinyl-widget.exe` `6,981,120 B` (6.66 MiB)** · 工作区：`(0,0,2560,1380)`

## 1. 懒加载与闲时零功耗核查（`325² Holo`，未悬停）

| 指标 | v0.2.1 基线 | v0.3.0 实测 |
| :--- | :---: | :---: |
| `HUD_LAZY_INIT` | `false` | **`false`** |
| `idle` Private WS (MB) | `96.89` | **`96.8`** |
| `idle` Shared VRAM (MB) | `82.22` | **`82.22`** |
| `idle` CPU 单核 % | `0.0%` | **`0.0%`** |
| `idle` GPU 3D % | `0.0%` | **`0.0%`** |
| WebView2 DLLs | `0` | **`0`** |

## 2. 真实「显示 → 隐藏 `KillTimer`」闭环复测

| 阶段 | Private WS (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % |
| :--- | :---: | :---: | :---: | :---: |
| `pre_hover` | `96.7` | `81.71` | `0.0%` | `0.0%` |
| `shown` | `100.45` | `81.71` | `0.0%` | `0.0%` |
| `post_hide`（隐藏 8s） | **`100.43`** (`Δ +3.73`) | **`81.71`** (`Δ +0.00`) | **`0.0%`** | **`0.0%`** |

- 铝底座深色壁纸阴影核查（`#12141A` = `[18,20,26]`）：`max_rgb=[18, 20, 26]` (`samples=738`, `ok=True`)
- 实机 SMTC 热策略校验：`block_browsers_ok=True` · `clear_and_auto_ok=True`

## 3. 真机 DWM 与闭环验收门禁

| 校验项 | 实测结果 |
| :--- | :---: |
| `hud_dark_240dip_below` | **`PASS`** |
| `hud_light_220dip_flush_below` | **`PASS`** |
| `hud_noprogress_visible_below` | **`PASS`** |
| `hud_long_artist_220dip` | **`PASS`** |
| `hud_seek_timecode_visible` | **`PASS`** |
| `hud_dynamic_accent_light_visible` | **`PASS`** |
| `aluminum_dark_bg_no_brown_glow` | **`PASS`** |
| `hud_160_220dip_flipped_above` | **`PASS`** |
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

- Dark (`260px` naked, `240 DIP`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 240, 'pill_rect': [253, 478, 553, 551]}`
- Light (`260px` aluminum, `220 DIP`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 220, 'pill_rect': [262, 484, 537, 557]}`
- Flip+Clamp (`160px` bottom-right, `220 DIP`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'true', 'pill_w_dip': 220, 'pill_rect': [2270, 1080, 2545, 1153]}`
- No-Progress (`260px` naked, `end_sec=0`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 240, 'pill_rect': [253, 478, 553, 551]}`
- Long Artist (`260px` aluminum, `220 DIP`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 220, 'pill_rect': [262, 484, 537, 557]}`
- Aluminum on `#12141A`: `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 220, 'pill_rect': [262, 484, 537, 557]}`
- Seek Timecode (`260px` naked, `4.5px` + `01:35 / 03:46` + dynamic accent): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 240, 'pill_rect': [253, 478, 553, 551]}`
- Dynamic Accent Light (`260px` aluminum, `220 DIP`): `{'lazy_init': 'true', 'visible': 'true', 'flipped_above': 'false', 'pill_w_dip': 220, 'pill_rect': [262, 484, 537, 557]}`

