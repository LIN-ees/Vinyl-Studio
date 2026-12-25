# Vinyl Studio — Cut 3 隔离架构与双向同步实证报告

> 生成时间：`2026-12-26T00:53:58` · `vinyl-widget.exe` = **`6,847,488 B` (6.53 MiB)** · `vinyl-studio-host.exe` = **`391,680 B` (382.5 KiB)**

## 1. 挂件零污染前后对比（开 Studio 前 vs 关 Studio 后）

| 阶段 | 进程数 | Private WS (MB) | Private Commit (MB) | Shared VRAM (MB) | CPU 单核 % | GPU 3D % | WebView2 DLLs |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| 开启 Studio 前 (`idle`) | 1 | **98.17** | 126.11 | 82.65 | 2.22% | 2.46% | `0` |
| 打开 Studio 期间 (`host` + 隔离 WV2 树) | 7 | 268.09 | 332.06 | 96.78 | 8.67% | 0.0% | 隔离独立进程 |
| 关闭 Studio 后 (`idle`) | 1 | **100.57** (`Δ +2.40`) | 127.86 | 82.85 (`Δ +0.20`) | 4.0% | 4.52% | `0` |

## 2. 端到端门禁结果

| 校验项 | 实测结果 |
| :--- | :---: |
| `studio_launched` | **`PASS`** |
| `single_instance_ok` | **`PASS`** |
| `sync_studio_to_widget_ok` | **`PASS`** |
| `sync_widget_to_studio_ok` | **`PASS`** |
| `unknown_keys_preserved` | **`PASS`** |
| `graceful_exit_within_15s` | **`PASS`** |
| `graceful_exit_within_5s_target` | **`PASS`** |
| `widget_zero_wv2_dlls_pre_and_post` | **`PASS`** |
| `widget_ws_delta_le_2mb` | **`FAIL`** |
| `widget_vram_delta_le_1mb` | **`PASS`** |
| `widget_post_idle_gpu_zero` | **`FAIL`** |

- `Open Studio...` 端到端启动耗时（含自测同步）：**`2010.5 ms`**
- 优雅 `WM_CLOSE` 后 `vinyl-studio-host` + 隔离 `msedgewebview2.exe` 全部自退归零耗时：**`839.2 ms`**（未调用强杀；`rem_studio=[]`，`rem_wv2=[]`）
- 行数护栏：`widget/main.rs` = **`793`**、`widget/renderer/mod.rs` = **`797`**、`studio/main.rs` = **`750`**、`studio/sync.rs` = **`299`**

## 3. Studio 进程关键日志

```text
STUDIO_BOOT pid=29916 dist=G:\Vinyl-Studio\apps\lookdev-studio\dist user_data=C:\Users\ROG\AppData\Local\Temp\vinyl_cut3_verify_siv_zkee\wv2_profile
STUDIO_READY hwnd=0x65033A pid=29916 first_frame_ms=1530.06
STUDIO_SYNC_OUT finish=pearl plinth=naked speed=ambient notified_widget=true
STUDIO_SYNC_OUT finish=pearl plinth=walnut speed=ambient notified_widget=true
STUDIO_SYNC_OUT finish=pearl plinth=walnut speed=gentle notified_widget=true
STUDIO_SYNC_IN finish=classic plinth=walnut speed=gentle
STUDIO_DOM_SYNCED finish=classic plinth=walnut speed=gentle
STUDIO_SYNC_IN finish=classic plinth=aluminum speed=gentle
STUDIO_DOM_SYNCED finish=classic plinth=aluminum speed=gentle
STUDIO_CLOSING_GRACEFUL
STUDIO_EXIT_CLEAN
```

