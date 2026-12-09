# PixelLyrics

在 Windows 上读取 **汽水音乐** 桌面歌词，通过本地桥接同步到 **EDIFIER Halo PixelBar（花再）** 的桌面歌词伴侣（**Tauri v2 + Rust**）。

> 本项目为独立开源社区项目，**与** 汽水音乐 / EDIFIER **无官方关联**。请自行确认本机软件与硬件的使用合规性。

![PixelLyrics Dashboard](docs/screenshots/dashboard.png)

*Dashboard 实机界面：汽水直读中，Halo 已连接，歌词实时同步。*

## 适配设备

| 类别 | 适配项 | 说明 |
|---|---|---|
| **显示设备（已适配）** | EDIFIER Halo PixelBar（花再） | USB HID（Rust `hidapi`）；VID `0x2D99` / PID `0xA106`，interface `4`，usage page `0xFF14`，usage `1` |
| **歌词来源（已适配）** | 汽水音乐（Windows 桌面版） | 需安装并**保持「桌面歌词」开启**；通过本地 asar 注入 + `127.0.0.1:19228` 直读，不 OCR |
| **系统** | Windows 10 / 11 x64 | 运行依赖系统自带 WebView2；开发需 Rust（stable）+ Node.js 20+（Tauri CLI） |
| **暂未适配** | 其他 EDIFIER 音箱 / PixelBar 版本 | 设备过滤刻意收紧，仅识别上述 VID/PID/接口组合 |
| **暂未适配** | LX Music / 网易云等其他播放器 | 当前生产路径只做汽水桌面歌词直读 + WinRT MediaSession 曲目信息 |

HID 写入与协议实现以本机已验证的 Halo PixelBar 为准；换用其他设备前请先确认协议兼容性。

## 功能

- 汽水音乐桌面歌词 **本地直读**（Rust 原生 ASAR 解包/重打包注入 + `axum` `127.0.0.1:19228` 桥，不 OCR）
- Halo PixelBar **USB HID** 原生 Rust 通信（`hidapi`）；切歌通过 WinRT MediaSession 显示「歌名 - 歌手」
- 长歌词通过 **software ticker 循环窗口** 显示：英文优先按完整单词推进，中文约 16 字、半角字符约 32 格；中英文混排按显示宽度分窗
- 深色 Dashboard UI（Tauri v2 WebView2）、托盘常驻、退出时恢复花在显示模式
- Halo HID 断开后 **自动重连**（不退出应用）
- 可选：隐藏汽水桌面歌词视觉（直读与桥接保持运行）

## 环境要求

| 项 | 说明 |
|---|---|
| 系统 | Windows 10 / 11 x64（含 WebView2 Runtime） |
| Rust | stable toolchain + MSVC Build Tools（开发与构建） |
| Node.js | 20+（仅用于 `@tauri-apps/cli`） |
| 汽水音乐 | 已安装；**桌面歌词功能保持开启**（不要关闭该功能） |
| Halo | EDIFIER Halo PixelBar（花再），USB 数据线连接 |

## 快速开始

```powershell
cd app
npm ci
npm.cmd run dev
```

1. **自行**打开汽水音乐并打开 **桌面歌词**（应用不会自动启动汽水）
2. 检测到汽水后，界面提示：「检测到汽水已运行，请在汽水中打开桌面歌词」
3. 歌词应出现在 Halo 与应用 Dashboard

### 首次安装注入（汽水 asar）

完全退出汽水音乐后启动 PixelLyrics，应用会在启动时自动检测并向 `desktopLyrics.asar` 注入本地桥接脚本（并保留 `.pixellyrics-backup` 备份）。

桥接 token 与用户配置统一存放于 `%APPDATA%\pixellyrics`（兼容旧 Electron 版本目录，不提交进仓库）。

### 退出与设备还原

| 操作 | 行为 |
|---|---|
| 点击窗口 **X** | 根据主界面的关闭设置退出、最小化到托盘或每次询问 |
| UI / 托盘 **退出 PixelLyrics** | 恢复接管前 Halo 模式（采集到的 scene；未知则回退时钟）并断开 HID |

## 构建与发布

```powershell
cd app
npm ci
npm.cmd run test
npm.cmd run build
```

产物：`app/src-tauri/target/release/bundle/nsis/PixelLyrics_<version>_x64-setup.exe`（NSIS 安装器）

### GitHub Release

工作流：`.github/workflows/build.yml`（`windows-latest`）

```powershell
git tag v0.2.0
git push origin v0.2.0
```

tag 构建成功后，在 GitHub **Releases** 下载安装包。

## 目录结构

```text
app/                          Tauri v2 应用（生产代码）
  ui/                         静态 Dashboard UI（HTML/CSS/JS，零构建步骤）
  src-tauri/
    Cargo.toml                Rust 依赖与编译配置
    tauri.conf.json           Tauri v2 窗口与 NSIS 打包配置
    assets/                   嵌入二进制的汽水注入脚本（soda-lyrics-inject.js）
    icons/                    应用与托盘图标
    src/
      main.rs / lib.rs        Tauri 入口、托盘、生命周期、IPC 命令与模块组装
      config.rs               常量与 %APPDATA%/pixellyrics 配置读写
      lifecycle.rs            托盘常驻与退出状态机
      halo/                   HID 协议 / 设备 / 布局 / 显示策略 / ownership
      lyrics/                 Rust 原生 ASAR 读写 + 汽水 HTTP 桥
      media/                  WinRT MediaSession + 切歌状态
      pipeline.rs             歌词去重与事件派发
.github/workflows/            Windows Tauri 构建与 Release CI
docs/                         架构、排障与开源说明
refs/                         只读参考实现（非运行时依赖）
LICENSE                       MIT
```

## 架构（简图）

```text
汽水 desktopLyrics.asar（注入 JS）
        ↓ HTTP 127.0.0.1:19228 + token
SodaLyricsDirectService (axum)
        ↓ { text, translation, hint, lineIndex? }
WinRT MediaSession → SongStateManager（切歌 / track-info）
        ↓
LyricPipeline（去重）→ DisplayStrategy → HaloClient (hidapi)
        ↓
Tauri v2 WebView UI（lyric-event / status-update）
```

详见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

## 测试

```powershell
cd app
npm.cmd run test
# 或直接运行：
cargo test --manifest-path app/src-tauri/Cargo.toml
```

## 故障排查

| 现象 | 处理 |
|---|---|
| `npm.ps1` 禁止运行 | 使用 `npm.cmd` |
| 无歌词 / 端口占用 | 结束占用 `19228` 的进程；确认汽水桌面歌词已打开 |
| 提示「直读组件未安装」 | 完全退出汽水后重启 PixelLyrics 自动注入 |
| 花在未连接 | 检查 USB 数据线；应用内会自动重连（约 2s 扫描）或点击「重新连接 Halo」 |
| 退出后仍显示歌词 | 使用窗口 X 确认退出或「退出 PixelLyrics」，不要强杀进程 |

更多见 [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md)。

## 免责声明

- 非 EDIFIER / 汽水音乐官方项目；协议与注入仅用于本机已安装软件与自有设备。
- 修改第三方 asar 存在升级失效风险；汽水升级后可能需完全退出汽水并重启 PixelLyrics 重新注入。
- 使用本软件即表示理解：HID 与本地桥接操作需在合法授权范围内进行。

## License

MIT — 见 [LICENSE](LICENSE)。

第三方依赖（Tauri、`hidapi`、`windows-rs`、`axum` 等）遵循其各自许可证，详见 [THIRD_PARTY.md](THIRD_PARTY.md)。
