# Personal Cinema (Rust Core + Flutter Impeller Cross-Platform Suite)

个人自用全平台（Windows / Android / iOS）影院级影视播放器与多源海报墙系统：
- **核心引擎（Phase 1 已完成）**：8 个纯 Rust Crate（DXGI 1.6 硬件探针与 5 档自适应降级、SQLite WAL + WebDAV `oplog` 防冲突增量同步、WebP + BlurHash 500MB LRU 控容、智能中英/番剧/综艺刮削器、Local/SMB/WebDAV/Alist/Jellyfin/Emby 与 100% Stremio 兼容超集协议、`libmpv`/`libplacebo` 画质/超分/RIFE/HRTF 音频编排、纯 Rust DLNA 与零落盘 HTTP 206 Range 代理投屏）。
- **暗黑影院 UI 与 FFI（Phase 2 已搭建）**：`apps/cinema_app` 采用 **Netflix × Apple TV** 影院级暗黑美学 + Apple 阻尼物理弹簧动效 + Stage 1 `media_kit (libmpv)` 零拷贝 GPU 纹理播放 + 右侧深色磨砂画质实验室与中线分屏对比 + 一次性环境感知小胶囊提示，通过 `core_bridge` 零依赖 C-ABI FFI 直连 Rust 核心。

## 目录结构

| 路径 | 职责 |
| :--- | :--- |
| `crates/core-domain` | 领域模型、MediaSpecs、HLC 时间戳、Oplog 与 Enhancement 配置 |
| `crates/core-hw` | 跨硬件实时探测（Windows DXGI 1.6）、5 档算力分级、运行时降级看门狗与一次性小胶囊提示 |
| `crates/core-storage` | SQLite WAL、按设备 append-only JSONL WebDAV `oplog` 合并（含可选 NAS 伴侣自动降级）、纯 Rust WebP + BlurHash + 500MB LRU 缓存 |
| `crates/core-metadata` | 智能中英/番剧/综艺文件名解析、TMDB / Bangumi / Fanart.tv / Dandanplay / Trakt 客户端 |
| `crates/core-sources` | Local / NAS SMB / WebDAV (`PROPFIND`) / Alist / Jellyfin / Emby（双向回写）+ 100% Stremio 兼容超集扩展协议 |
| `crates/core-player` | `PlayerBackend` Trait、Stage 1 (`media_kit`) → Stage 2 (`libmpv 0.42+ & libplacebo`) 编排、RTX VSR/HDR 互斥护栏、RIFE 显存保护脚本、多源择优容灾、跳片头与扩展包 SHA256 校验 |
| `crates/core-casting` | 纯 Rust SSDP/DLNA SOAP 控制、内置零落盘 HTTP 206 Range/鉴权代理、局域网多端接力 |
| `crates/core-bridge` | `CinemaCore` 外观 + 零泄漏 C-ABI FFI (`core_bridge.dll` / `.so` / `.a`) + `cinema-cli` |
| `apps/cinema_app` | Flutter (Impeller) 三端 UI（首页 Hero/海报墙、分类探索、详情页、零拷贝播放器与画质实验室、片库/扩展源/缓存管理） |
| `.github/workflows/` | 三端自动化构建与发布流水线（输出干净的 Windows `*-setup.exe`、Android `.apk`、iOS `.ipa`） |

## 本地快速验证

```powershell
# 1. 运行全部 Rust 单元、集成与 C-ABI FFI 测试
.\scripts\run-dev.ps1 test

# 2. 编译优化体积极简版 Windows 动态库 (core_bridge.dll)
.\scripts\run-dev.ps1 build-dll

# 3. 实测本机 DXGI 1.6 硬件画像与自适应能力分档
.\scripts\run-dev.ps1 probe

# 4. 本机补齐 Visual Studio Desktop C++ 后一键拉起 Windows 桌面端（需管理员 PowerShell 装一次）
.\scripts\run-windows-app.ps1 -InstallVsBuildTools

# 装完后随时一键启动（自动刷新 core_bridge.dll 并启动 Flutter Windows 桌面窗口）
.\scripts\run-windows-app.ps1

# 5. 或直接运行 Flutter 静态检查与真机 FFI 联调测试（无需 VS C++）
cd apps\cinema_app
flutter analyze
flutter test
```
