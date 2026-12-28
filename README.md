# Biro 播放器

Biro 的桌面、浏览器和移动端共享 `apps/cinema_web` 的播放界面，但并不共用一套解码器，也不具备相同的画质能力。点击超分、插帧或 HDR 选项表示提出请求；支持情况、扩展安装状态、实际运行状态需分别确认。

## 当前工程入口

| 路径 | 职责 |
| --- | --- |
| `apps/cinema_web/` | HTML、CSS 与原生 ES modules；播放控制、浏览器视频 / HLS / WebCodecs、WebGL 合成、字幕及渲染诊断 |
| `crates/cinema-server/` | Axum HTTP API 与静态 UI；媒体代理、片库、字幕任务、FFmpeg 导出、可选原生 mpv 和扩展管理 |
| `crates/cinema-desktop/` | Windows 桌面宿主（Biro）；WebView 与原生视频窗口集成 |
| `mobile/android/`、`mobile/ios/` | Kotlin 与 Swift 移动宿主；移动 WebView 与平台能力分别接入 |
| `crates/biro-mobile-ffi/`、`crates/core-*/` | 移动 FFI、领域模型、硬件、存储、源和播放等 Rust 基础模块 |
| `assets/shaders/`、`scripts/` | 原生着色器、构建/打包/回归脚本 |
| `scripts/build-pages-site.mjs` | 静态站生成器；静态站没有桌面后端功能，构建可能发起联网请求 |

开发以仓库中的 `Cargo.toml`、实际宿主及发布脚本为准。早期 Flutter 方案不是当前 Windows 安装包的构建入口。

## 构建与回归

在仓库根目录运行。正式构建需具备对应平台的编译工具链和依赖；下面的前端测试独立运行，不需要媒体、账号、模型或后端服务。

```powershell
cargo test --workspace --locked
cargo build --release -p cinema-desktop --bin Biro
node --test scripts/test_player_runtime_ui.mjs
```

可选浏览器界面测试：安装 Python Playwright 并提供 Chromium 后，运行 `python scripts/test_player_runtime_ui_browser.py`。也可用 `BIRO_TEST_BROWSER` 指向已安装的 Edge/Chrome 可执行文件。该测试使用隔离、离线的临时浏览器上下文，不会打开片库或访问真实网站。

有关实际算法、隐私边界、运行状态和验收限制，请看[播放器能力与验证边界](docs/player-capabilities.md)。

[AI 短剧独立目录与搜索联想](docs/ai-short-search.md)说明新增导航、来源认定、索引范围与本地测试。
