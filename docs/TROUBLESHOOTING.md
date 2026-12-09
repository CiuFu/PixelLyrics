# 故障排查

## 启动与终端

| 问题 | 处理 |
|---|---|
| `npm.ps1` 无法加载 | 使用 `npm.cmd` |
| 端口 19228 占用 | 结束占用 `19228` 的旧 PixelLyrics 进程后再启动 |
| 启动提示缺少 WebView2 | 安装 Microsoft Edge WebView2 Runtime（Windows 11 默认自带） |

## 汽水桥接

| 问题 | 处理 |
|---|---|
| 无 payload / 花在无歌词 | 打开汽水 **桌面歌词**；功能不要关闭 |
| 「直读组件未安装」 | 完全退出汽水音乐，再启动 PixelLyrics 自动注入 `desktopLyrics.asar` |
| Token 不一致 | 统一使用 `%APPDATA%\pixellyrics\pixellyrics-bridge-token`；若汽水被覆盖安装，退出汽水后重启 PixelLyrics 会自动重新注入 |
| 汽水升级后失效 | 完全退出汽水后重启 PixelLyrics（主路径可能是 `Packages/<新版本>/desktopLyrics.asar`） |

## Halo PixelBar

| 问题 | 处理 |
|---|---|
| 未连接 / 等待设备 | 检查 USB 数据线；应用约 2s 自动扫描重连，也可点击界面「重新连接 Halo」或托盘菜单 |
| 歌词只显示前半 | 文本帧有 48 字节 UTF-8 上限；布局按约 32 个半角单位（约 16 个中文字符）分窗，英文优先按完整单词推进 |
| 切歌后显示旧歌词 | 确认系统 MediaSession 有新曲目；切歌会先发送「歌名 - 歌手」并清空旧歌词去重缓存 |
| 退出后仍显示歌词 | 用 **退出 PixelLyrics**、托盘「退出并释放花在」或窗口 X **确认退出**；强杀进程可能来不及还原 |
| 希望恢复原显示 | 真退出会还原接管前 scene；采集失败时回退时钟 |

## 测试与排查命令

```powershell
# 运行 Rust 单元测试（协议、布局、显示策略、控制权、ASAR 打包、状态机）
cd app
npm.cmd run test
```

## 开发注意

- 改 Rust 代码后重启 `npm.cmd run dev`（确认 19228 端口无旧实例占用）。
- 不要修改 `refs/` 作为运行时依赖。
- 修改 `app/src-tauri/assets/soda-lyrics-inject.js` 后需重新编译以更新嵌入脚本。
