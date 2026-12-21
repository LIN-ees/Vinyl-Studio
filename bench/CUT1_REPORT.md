# Vinyl Studio — Cut 1.5b (`PRISM VS-004`) 实证 GPU 与视觉验收报告

> 生成时间：`2026-12-22T02:09:13` · 渲染器：`ANGLE (Intel, Intel(R) UHD Graphics (0x0000A788) Direct3D11 vs_5_0 ps_5_0, D3D11)`

## 1. 同口径真实硬件 GPU 耗时演进（Cut 1 → Cut 1.5b · Intel UHD D3D11 · 300 查询 · 60 帧 1024² 预热）

| 分辨率 | 模式 | Cut 1 (µs) | Cut 1.5b Mean (µs) | P50 / P95 / P99 (µs) | Draws/帧 | 有效/Disjoint |
| :---: | :--- | :---: | :---: | :---: | :---: | :---: |
| 512×512 | `512_classic` | 234.87 | **262.42** | 256.14 / 292.92 / 301.41 | 3 | 300 / 0 |
| 512×512 | `512_liquid_active` | 331.7 | **419.62** | 418.64 / 471.2 / 474.89 | 4 | 300 / 0 |
| 512×512 | `512_liquid_settled` | 291.96 | **436.9** | 457.39 / 503.02 / 516.14 | 3 | 300 / 0 |
| 512×512 | `512_holo_glitter` | 346.98 | **556.71** | 559.43 / 606.41 / 608.96 | 3 | 300 / 0 |
| 512×512 | `512_pearl` | 251.42 | **403.07** | 409.63 / 471.88 / 475.83 | 3 | 300 / 0 |
| 512×512 | `512_eco_css` | — | **0** | 0 / 0 / 0 | 0 | 0 / 0 |
| 512×512 | `512_idle_paused` | — | **0** | 0 / 0 / 0 | 0 | 0 / 0 |
| 1024×1024 | `1024_classic` | 800.97 | **943.91** | 880.1 / 934.11 / 3217.19 | 3 | 300 / 0 |
| 1024×1024 | `1024_liquid_active` | 1137.88 | **1172.58** | 1168.96 / 1210.88 / 1245.88 | 4 | 300 / 0 |
| 1024×1024 | `1024_liquid_settled` | 1034.87 | **1080.73** | 1078.54 / 1108.38 / 1126.14 | 3 | 300 / 0 |
| 1024×1024 | `1024_holo_glitter` | 1244.48 | **1403.89** | 1392.24 / 1484.17 / 1574.11 | 3 | 300 / 0 |

### 相对加速倍率

- `512×512 classic`: vs P0 7-Pass = **`3.58×`**, vs Cut 1 = **`0.9×`**
- `512×512 liquid_active`: vs P0 7-Pass = **`2.24×`**, vs Cut 1 = **`0.79×`**
- `512×512 holo_glitter`: vs Cut 1 = **`0.62×`**
- `1024×1024 classic`: vs P0 7-Pass = **`3.63×`**
- `1024×1024 liquid_active`: vs P0 7-Pass = **`2.93×`**

## 2. 自动化像素与动态物理断言

- **顺时针与动态闪粉实证**：`{'label_angle_t0_rad': 0.0713, 'label_angle_t055_rad': 0.6015, 'delta_cw_rad': 0.5302, 'clockwise_ok': True, 'glitter_ring_mean_diff': 5.245, 'glitter_dynamic_ok': True}`
- **暂停态零空转与诚实 HUD 实证**：`{'settle_sec': 5.89, 'hud_t0': 'IDLE · 0 µs · 0 draws', 'hud_t1': 'IDLE · 0 µs · 0 draws', 'raf_calls_in_2s': 0, 'pixel_mean_diff': 0.0, 'pixel_max_diff': 0, 'canvas_identical': True, 'idle_ok': True}`
- **摩尔纹交叉二阶导能量 `mean(|d²L/dxdy|)`**：before `{'cut1_classic.png': 3.2006, 'cut1_pearl.png': 2.0904, 'cut1_liquid.png': 3.0725, 'cut1_holo_glitter.png': 5.3107}` → after `{'cut1_classic.png': 0.7969, 'cut1_liquid.png': 0.7672, 'cut1_holo_glitter.png': 2.0009, 'cut1_pearl.png': 0.7204}`

| 渲染图 | 四角透明 | 盘面非空 | J型弯管连贯 (弧/前臂) | 呼吸间距 | 无接缝 (跳变/邻域) | 摩尔纹能量 |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| [cut1_classic.png](file:///G:/Vinyl-Studio/bench/renders/cut1_classic.png) | True | True | True (244.3/244.9) | `15.1 px` | True (0.67 / 1.42) | `0.7969` |
| [cut1_liquid.png](file:///G:/Vinyl-Studio/bench/renders/cut1_liquid.png) | True | True | True (244.3/244.9) | `15.1 px` | True (3.67 / 2.83) | `0.7672` |
| [cut1_holo_glitter.png](file:///G:/Vinyl-Studio/bench/renders/cut1_holo_glitter.png) | True | True | True (244.3/244.9) | `15.1 px` | True (1.33 / 2.75) | `2.0009` |
| [cut1_pearl.png](file:///G:/Vinyl-Studio/bench/renders/cut1_pearl.png) | True | True | True (244.3/244.9) | `15.1 px` | True (2.0 / 2.25) | `0.7204` |

## 3. 生产包体与源码统计

- **生产构建产物总计**：`119,367 B` raw / **`37,003 B` gzip**
- **源码合计**：`21` 个文件，**`5,137` 行 / `177,997` 字节**

| 文件 | 行数 | 字节 |
| :--- | :---: | :---: |
| [apps/lookdev-studio/index.html](file:///G:/Vinyl-Studio/apps/lookdev-studio/index.html) | 117 | 5286 |
| [apps/lookdev-studio/src/albums.ts](file:///G:/Vinyl-Studio/apps/lookdev-studio/src/albums.ts) | 179 | 5322 |
| [apps/lookdev-studio/src/main.ts](file:///G:/Vinyl-Studio/apps/lookdev-studio/src/main.ts) | 469 | 16861 |
| [apps/lookdev-studio/src/style.css](file:///G:/Vinyl-Studio/apps/lookdev-studio/src/style.css) | 503 | 10978 |
| [packages/vinyl-core/src/audio/engine.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/audio/engine.ts) | 199 | 6637 |
| [packages/vinyl-core/src/audio/workletCode.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/audio/workletCode.ts) | 186 | 6234 |
| [packages/vinyl-core/src/color/oklab.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/color/oklab.ts) | 267 | 8282 |
| [packages/vinyl-core/src/controller.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/controller.ts) | 497 | 15156 |
| [packages/vinyl-core/src/gl/geometry.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/geometry.ts) | 198 | 6442 |
| [packages/vinyl-core/src/gl/renderer.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/renderer.ts) | 694 | 25759 |
| [packages/vinyl-core/src/gl/shaders/bake.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/bake.ts) | 188 | 7616 |
| [packages/vinyl-core/src/gl/shaders/common.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/common.ts) | 164 | 4366 |
| [packages/vinyl-core/src/gl/shaders/disc.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/disc.ts) | 271 | 11600 |
| [packages/vinyl-core/src/gl/shaders/fluid.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/fluid.ts) | 79 | 2679 |
| [packages/vinyl-core/src/gl/shaders/shadow.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/shadow.ts) | 26 | 724 |
| [packages/vinyl-core/src/gl/shaders/tonearm.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/gl/shaders/tonearm.ts) | 390 | 20517 |
| [packages/vinyl-core/src/index.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/index.ts) | 10 | 310 |
| [packages/vinyl-core/src/physics/gravity.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/physics/gravity.ts) | 79 | 2368 |
| [packages/vinyl-core/src/physics/motor.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/physics/motor.ts) | 117 | 4180 |
| [packages/vinyl-core/src/physics/tonearm.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/physics/tonearm.ts) | 315 | 9686 |
| [packages/vinyl-core/src/state.ts](file:///G:/Vinyl-Studio/packages/vinyl-core/src/state.ts) | 189 | 6994 |
