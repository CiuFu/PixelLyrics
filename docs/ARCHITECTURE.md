# PixelLyrics 架构说明

面向开源贡献者与二次开发者。生产代码位于 `app/`（**Tauri v2 + Rust 后端 + 静态 Web UI**）；`refs/` 仅作协议与实现参考，**不参与运行时**。

## 数据流

```text
┌─────────────────────────────────────────────┐
│ SodaMusic 桌面歌词 (desktopLyrics.asar)     │
│  inject: 读 DOM → POST 127.0.0.1:19228     │
└───────────────────┬─────────────────────────┘
                    │ token 校验
                    ▼
┌─────────────────────────────────────────────┐
│ SodaLyricsDirectService (src/lyrics/soda.rs)│
│  axum HTTP 桥 / ASAR 注入检测 / 状态        │
└───────────────────┬─────────────────────────┘
                    │ on_payload
        ┌───────────┴───────────┐
        ▼                       ▼
 WinRT MediaSession       LyricPipeline
   trackKey                  去重 / 事件
        │                       │
        ▼                       ▼
 SongStateManager ──────► DisplayStrategy
  切歌 track-info            循环窗口 / center
        │                       │
        └───────────┬───────────┘
                    ▼
           HaloClient (hidapi)
                    ▼
           EDIFIER Halo PixelBar
```

## 模块职责

| 模块 | 路径 | 职责 |
|---|---|---|
| 应用入口与接线 | `app/src-tauri/src/lib.rs` | Tauri 生命周期、托盘、IPC 命令、模块组装与退出清理 |
| 配置与常量 | `app/src-tauri/src/config.rs` | 桥接常量、`%APPDATA%/pixellyrics` 配置与 token 路径 |
| 状态机 | `app/src-tauri/src/lifecycle.rs` | `running` / `hidden` / `releasing` / `exited` 与暂停同步标志 |
| ASAR 读写 | `app/src-tauri/src/lyrics/asar.rs` | Chromium Pickle + JSON 头解析、解包与带 SHA-256 校验的重打包 |
| 汽水桥 | `app/src-tauri/src/lyrics/soda.rs` | `127.0.0.1:19228` `axum` 服务、token、注册表/进程检测、asar 注入 |
| 汽水注入 | `app/src-tauri/assets/soda-lyrics-inject.js` | 嵌入二进制的桌面歌词 DOM → HTTP payload 脚本 |
| 媒体会话 | `app/src-tauri/src/media/session.rs` | WinRT `GlobalSystemMediaTransportControlsSessionManager` 轮询 |
| 切歌状态 | `app/src-tauri/src/media/song_state.rs` | 切歌清理、`track-info` 上屏 |
| 歌词管线 | `app/src-tauri/src/pipeline.rs` | 同句去重、事件 `lyric-updated` / `track-info` / `track-changed` |
| 显示布局 | `app/src-tauri/src/halo/layout.rs` | Unicode 字素切分、显示宽度计算与循环分窗 |
| 显示策略 | `app/src-tauri/src/halo/display.rs` | `center` / `cyclic` 软件 ticker（默认 `300ms` 窗口停留） |
| HID 协议 | `app/src-tauri/src/halo/packets.rs` | ED 帧 `2E AA ED`、`0xE8` / `0xEF` / `0xEE` / `0xE7` |
| HID 设备 | `app/src-tauri/src/halo/device.rs` | `hidapi` 枚举、写包、自动重连、`0xEE` 采集 |
| 控制权 | `app/src-tauri/src/halo/ownership.rs` | `idle` / `active` / `releasing`；退出还原接管前 scene |
| UI | `app/ui/{index.html,styles.css,renderer.js}` | 静态 Dashboard UI（通过 `window.__TAURI__` 调用 Rust 命令） |

## 关键约束

1. **汽水桌面歌词功能必须保持开启**；只可 CSS 隐藏视觉，不可关闭该功能（否则无 payload）。
2. **统一数据目录**：配置与 `pixellyrics-bridge-token` 存放于 `%APPDATA%\pixellyrics`，与旧 Electron 版本无缝兼容。
3. **asar 主路径** 优先 `Packages/<latestVersion>/desktopLyrics.asar`（汽水小包更新），回退 `resources/desktopLyrics.asar`。
4. **Halo 文本帧**最多携带 48 UTF-8 字节；布局按约 32 个半角显示单位（约 16 个中文字符）分窗，长句由 `DisplayStrategy` 软件 ticker 发送，不依赖设备滚动。
5. **UI 歌词** 只消费 Pipeline 事件；`track-info` 不得当作歌词行。
6. **切歌**：Halo 先显示「歌名 - 歌手」；短文本居中，超长文本按显示宽度滚动，无 `♪`；新歌词覆盖。
7. **退出/托盘**：窗口 X 默认询问退出或最小化到托盘；退出时先重置 ticker，再经 `HaloOwnership::release()` 还原接管前 scene（未知则 clock fallback）并断开 HID。
8. **启动** 不自动拉起汽水；仅检测进程并提示打开桌面歌词。

## HID 要点

```text
文本 0xE8: 2E AA ED E8 | len BE | 00 <utf8_len> <utf8> | checksum | pad→64
布局 0xEF center: 01 R G B 00 02 00 01 FF + checksum
场景 0xEF clock:  02 R G B 00 01 00 FF FF + checksum
查询 0xEE: 空 payload（接管前采集 display mode，尽力解析）
checksum: sum(bytes from 0xAA) & 0xFF
```

设备过滤：VID `0x2D99` PID `0xA106` iface `4` usage `0xFF14`/`1`。

## 构建

- 开发：`cd app && npm.cmd run dev`
- 测试：`cd app && npm.cmd run test`（或 `cargo test --manifest-path app/src-tauri/Cargo.toml`）
- 打包：`cd app && npm.cmd run build` → NSIS 安装器
- CI：`.github/workflows/build.yml`，tag `v*` 触发 Release
