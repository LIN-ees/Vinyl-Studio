# Vinyl Studio — Phase 0 实证基准测试报告（Empirical Proof）

> 生成时间：`2026-12-22T00:38:08` · 测试目录：[phase0-bench](file:///G:/Vinyl-Studio/phase0-bench)

## 1. 实测硬件与工具链指纹

| 项 | 实测值 |
| :--- | :--- |
| 操作系统 | `Windows-11-10.0.26300-SP0` |
| CPU | `13th Gen Intel(R) Core(TM) i9-13980HX` |
| GPU | `Intel(R) UHD Graphics (32.0.101.6790), NVIDIA GeForce RTX 4060 Laptop GPU (32.0.15.7260)` |
| WebGL2 实际渲染器 | `ANGLE (Intel, Intel(R) UHD Graphics (0x0000A788) Direct3D11 vs_5_0 ps_5_0, D3D11)`（`EXT_disjoint_timer_query_webgl2 = True`） |
| WebView2 Runtime | `159.0.4402.72` |
| Node / Python | `v24.14.1` / `Python 3.13.2` |
| Rust / MSVC | `NOT_INSTALLED (rustc/cargo/MSVC missing)` |

## 2. Bench 1：挂件常驻进程树内存基线（核心架构决策闸门）

| 配置方案 | 进程数（中位） | WorkingSet 中位 / 峰值 (MB) | Private Commit 中位 / 峰值 (MB) | 状态 |
| :--- | :---: | :---: | :---: | :---: |
| (A0) Chrome App Blank Floor (about:blank) | 11 | 642.4 / 648.97 | 316.66 / 323.4 | OK |
| (A1) Chrome App Heavy 7-Pass + SPA-Sim | 9 | 562.78 / 564.75 | 299.35 / 301.01 | OK |
| (A2) Chrome App Vanilla Zero-Framework + 1-Pass | 9 | 494.83 / 503.43 | 232.6 / 241.59 | OK |
| (B) Native Win32 Layered Transparent Widget | 1 | 28.04 / 28.31 | 22.53 / 22.79 | OK |

**闸门阈值**：`(A2)` WorkingSet 中位数 `<= 85.0 MB`。
**实测结论**：`PIVOT_TO_NATIVE_WGPU_WIDGET`（`(A2)` vs 原生 Win32 分层窗内存比：**`17.65×`**）。
> 说明：Edge --app refused to load local pages inside the test sandbox (hits=[] even with --no-sandbox, though its browser shell still occupied ~267.7 MB WS across 13 processes). Chrome --app with HTTP hit verification was therefore used to measure the real Chromium multi-process runtime floor (--no-sandbox was required solely inside the sandboxed test harness). Note that embedded Tauri v2 WebView2 is leaner than a full Chrome browser shell, so exact WebView2 vs winit+wgpu RSS should be re-verified after Rust install. Native Win32 UpdateLayeredWindow serves as the zero-Chromium lower-bound proxy.

## 3. Bench 2：WebGL2 真实硬件 GPU 耗时与画质一致性证明

| 分辨率 | 渲染模式 | Draw Calls/帧 | 烘焙耗时 (ms) | GPU 均值 (µs) | GPU P95 (µs) | GPU P99 (µs) | 有效查询 / Disjoint |
| :---: | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| 512×512 | `baseline_7pass_realtime` | 8 | 0 | 939.45 | 944.69 | 948.59 | 300 / 0 |
| 512×512 | `opt_a_1pass_baked_live_fluid` | 2 | 0 | 482.74 | 507.03 | 541.88 | 300 / 0 |
| 512×512 | `opt_b_1pass_baked_frozen_fluid` | 1 | 0.1 | 399.75 | 429.89 | 462.45 | 300 / 0 |
| 512×512 | `opt_c_1pass_baked_glitter_holo` | 1 | 0 | 441.52 | 448.91 | 454.22 | 300 / 0 |
| 512×512 | `opt_d_eco_css_compositor` | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| 512×512 | `opt_e_idle_paused` | 0 | 0 | 0 | 0 | 0 | 0 / 0 |
| 1024×1024 | `baseline_7pass_realtime` | 8 | 0 | 3430.51 | 3501.25 | 3538.59 | 300 / 0 |
| 1024×1024 | `opt_a_1pass_baked_live_fluid` | 2 | 0 | 1602.06 | 1675.94 | 1697.24 | 300 / 0 |
| 1024×1024 | `opt_b_1pass_baked_frozen_fluid` | 1 | 0 | 1521.85 | 1570.88 | 1603.8 | 300 / 0 |

- **实测 GPU 加速比**：512×512 `opt_a` = **`1.95×`**、`opt_b`（液体冻结）= **`2.35×`**；1024×1024 `opt_a` = **`2.14×`**、`opt_b` = **`2.25×`**。
- **画质一致性（`baseline_7pass` vs `opt_a_baked_fluid`）**：PSNR = **`37.71 dB`**，SSIM = **`0.9888`**，四角透明 Alpha 检查 = **`True`**，盘面非空检查 = **`True`**。
- **渲染产物**：[baseline_7pass.png](file:///G:/Vinyl-Studio/phase0-bench/bench2-webgl/renders/baseline_7pass.png) · [opt_a_baked_fluid.png](file:///G:/Vinyl-Studio/phase0-bench/bench2-webgl/renders/opt_a_baked_fluid.png) · [opt_c_glitter_holo.png](file:///G:/Vinyl-Studio/phase0-bench/bench2-webgl/renders/opt_c_glitter_holo.png)

## 4. Bench 3：滑窗搓盘 DSP 内存、音质与实时吞吐证明

| 指标 | 基线（全曲/最近邻） | 优化（±4s 滑窗/4点 Hermite） | 倍率 / 增益 |
| :--- | :---: | :---: | :---: |
| 音频缓存内存（5 分钟无损/PCM） | 100.94 MiB | 2.69 MiB | **`37.5×` 更省** |
| 100 次极速正/反向搓盘 `max(\|ΔS\|)` | 0.223 | 0.15295 | **`1.46×` 更平滑** |
| 0.73× 变速重采样 SNR（1 kHz 正弦） | 27.72 dB | 89.41 dB | **`+61.69 dB`** |
| 256 帧立体声块耗时（Node v24 / 10,000 块） | — | 均值 `9.82 µs` / P99.9 `80.8 µs`（预算 `5805 µs`） | **`71.8×` 实时余量** |
> 实时循环堆内存变化：`538016 bytes`。Rust cpal + assert_no_alloc callback proof awaits rustup/MSVC installation.

## 5. Bench 4：本地曲库冷/热扫描加速证明（500 专辑 / 5,000 首 / 含真实 300×300 内嵌封面）

| 扫描模式 | 耗时 | 图像解码/OKLab 次数 | 专辑 / 曲目数 | 相对朴素冷扫加速比 |
| :--- | :---: | :---: | :---: | :---: |
| 基线（串行逐首解码 + autocommit） | 73.907 s | 5000 | 500 / 5000 | `1.0×` |
| 优化冷扫（按专辑 + BLAKE2b 去重 + 并行 + WAL 批事务） | **1.872 s** | **450** | 500 / 5000 | **`39.48×`** |
| 热启动增量扫描（改 3 个文件验证检出） | **674.88 ms** | 0 | 检出 `3/3` | **`109.5×`** |
> 图像解码削减倍率：**`11.11×`**；全部断言通过：`True`。

## 6. Bench 5：OS 原生 `WM_NCHITTEST` vs 30Hz 轮询空闲唤醒证明

| 模式 | 采样时长 (s) | 定时器唤醒次数 | 唤醒频率 (Hz) | CPU 时间增量 (ms) | WorkingSet (MB) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| `poll30hz` | 12.01 | **255** | **21.23** | 0.0 | 26.92 |
| `nchittest` | 12.024 | **0** | **0.0** | 0.0 | 26.88 |
- **几何命中自测（`--selftest`）**：`{'selftest_ok': True, 'center': 1, 'edge_in': 1, 'edge_out': -1, 'corner': -1}`
- **定时器唤醒削减**：**`100.0%`**（结合 Bench 2 `opt_e_idle_paused`：`0` Draw Calls/帧）

## 7. 基准套件源码体积清单

| 文件 | 行数 | 字节 |
| :--- | :---: | :---: |
| [bench1-memory/run_bench1.py](file:///G:/Vinyl-Studio/phase0-bench/bench1-memory/run_bench1.py) | 391 | 13908 |
| [bench1-memory/widget_heavy_spa.html](file:///G:/Vinyl-Studio/phase0-bench/bench1-memory/widget_heavy_spa.html) | 82 | 3184 |
| [bench1-memory/widget_native.cs](file:///G:/Vinyl-Studio/phase0-bench/bench1-memory/widget_native.cs) | 283 | 9801 |
| [bench1-memory/widget_vanilla.html](file:///G:/Vinyl-Studio/phase0-bench/bench1-memory/widget_vanilla.html) | 61 | 2236 |
| [bench2-webgl/run_bench2.py](file:///G:/Vinyl-Studio/phase0-bench/bench2-webgl/run_bench2.py) | 192 | 7231 |
| [bench2-webgl/vinyl_bench.html](file:///G:/Vinyl-Studio/phase0-bench/bench2-webgl/vinyl_bench.html) | 1284 | 47635 |
| [bench3-dsp/dsp_throughput.mjs](file:///G:/Vinyl-Studio/phase0-bench/bench3-dsp/dsp_throughput.mjs) | 110 | 3843 |
| [bench3-dsp/run_bench3.py](file:///G:/Vinyl-Studio/phase0-bench/bench3-dsp/run_bench3.py) | 199 | 8629 |
| [bench4-library/run_bench4.py](file:///G:/Vinyl-Studio/phase0-bench/bench4-library/run_bench4.py) | 373 | 15991 |
| [bench5-idle-hittest/hittest_bench.cs](file:///G:/Vinyl-Studio/phase0-bench/bench5-idle-hittest/hittest_bench.cs) | 238 | 8577 |
| [bench5-idle-hittest/run_bench5.py](file:///G:/Vinyl-Studio/phase0-bench/bench5-idle-hittest/run_bench5.py) | 86 | 3221 |
| [run_all.py](file:///G:/Vinyl-Studio/phase0-bench/run_all.py) | 255 | 12808 |
| **合计** | **3554** | **137064** |

## 8. 待补测项（需安装 Rust / MSVC 工具链）

- Tauri v2 正式打包进程树常驻 RSS 与启动时间。
- 原生 `winit + wgpu` 透明圆形黑胶挂件实测内存（本报告用原生 Win32 `UpdateLayeredWindow` 验证了零 Chromium 下界）。
- Rust `cpal` 实时回调 `criterion` P99.9 与 `assert_no_alloc` 零堆分配验证。
