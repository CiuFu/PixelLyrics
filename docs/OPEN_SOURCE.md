# 开源发布清单

发布前确认：

- [ ] `LICENSE` 存在（MIT）
- [ ] `README.md` 含：功能、免责声明、安装、构建、Release
- [ ] `docs/ARCHITECTURE.md` / `docs/TROUBLESHOOTING.md` 可用
- [ ] `.github/workflows/build.yml` 在仓库根目录
- [ ] `.gitignore` 忽略 `node_modules` / `target` / `gen` / `.pixellyrics-data`
- [ ] `app/package.json`、`app/src-tauri/Cargo.toml`、`app/src-tauri/tauri.conf.json` 版本号与 tag 一致（如 `0.2.0` ↔ `v0.2.0`）
- [ ] 本地或 CI：`cargo test` 通过且 `npm run build` 产出 NSIS 安装器
- [ ] **不要**把 `refs/` 里的第三方完整仓库当本项目源码宣传；可保留为参考并注明来源许可证
- [ ] 不提交：token 文件、日志、`target/`、`node_modules/`

## 建议 tag 流程

```powershell
cd app
npm.cmd run test
cd ..
git tag v0.2.0
git push origin main --tags
```

## 核心依赖

| 依赖 | 用途 | 许可证 |
|---|---|---|
| Tauri v2 | 桌面壳、托盘、WebView2、NSIS 打包 | MIT / Apache-2.0 |
| `hidapi` | Halo USB HID 通信 | MIT |
| `windows` | WinRT MediaSession 与 COM 互操作 | MIT / Apache-2.0 |
| `axum` / `tokio` | 本地 HTTP 桥接与异步运行时 | MIT |
| `unicode-segmentation` | Unicode 字素切分 | MIT / Apache-2.0 |
| `sha2` | ASAR 文件完整性哈希 | MIT / Apache-2.0 |

协议参考：`refs/halo-pixelbar-mcp-main`（MIT，见其 LICENSE）。
