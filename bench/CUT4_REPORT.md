# Vinyl Studio — Cut 4 双 EXE 绿色便携打包实证报告

> 生成时间：`2026-12-26T01:06:59` · `vinyl-widget.exe` = **`6,855,680 B` (6.54 MiB)** · `vinyl-studio-host.exe` = **`541,184 B` (528.5 KiB)** · 内嵌前端哈希：`5b5892fc8dbf3443`

## 1. 脱离源码仓库干净路径实测（仅拷贝 2 个 EXE，无 `dist/` 目录）

| 场景 | `source` | `cache_hit` | 解包耗时 `extract_ms` | 首帧 `first_frame_ms` | `WM_CLOSE` 退净耗时 |
| :--- | :---: | :---: | :---: | :---: | :---: |
| 首次冷启动 (`Cold`) | `embedded` | `false` | **`1.24 ms`** | `1536.4 ms` | **`602.8 ms`** |
| 二次热启动 (`Warm`) | `embedded` | `true` | **`0.05 ms`** | `417.5 ms` | **`563.8 ms`** |

## 2. 打包与体验门禁结果

| 校验项 | 实测结果 |
| :--- | :---: |
| `cold_embedded_no_dist` | **`PASS`** |
| `warm_embedded_cache_hit` | **`PASS`** |
| `clean_path_bidirectional_sync` | **`PASS`** |
| `cold_graceful_teardown` | **`PASS`** |
| `warm_graceful_teardown` | **`PASS`** |
| `portable_flag_writes_local_data` | **`PASS`** |
| `missing_host_error_path_clean` | **`PASS`** |

- 行数护栏：`widget/main.rs` = **`794`**、`widget/renderer/mod.rs` = **`797`**
- `portable.flag` 验证：无环境变量下自动写入 `<portable_dir>/data/widget.json`。
- 缺失宿主验证：同级无 `vinyl-studio-host.exe` 时触发 `STUDIO_LAUNCH action=missing` + `STUDIO_ERROR`（真机弹 `MessageBoxW`），无静默失败或崩溃。

