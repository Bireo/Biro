<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset="./docs/assets/hero-banner-light.svg" />
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/hero-banner-dark.svg" />
  <img src="./docs/assets/hero-banner-dark.svg" alt="Biro — 跨平台原生影院播放器" width="100%" />
</picture>

<br />
<br />

<p>
  <a href="./README.md"><img src="https://img.shields.io/badge/简体中文-2563EB?style=for-the-badge" alt="简体中文" /></a>
  <a href="./README.en.md"><img src="https://img.shields.io/badge/English-1E293B?style=for-the-badge" alt="English" /></a>
</p>

<p>
  <a href="https://github.com/Bireo/Biro/releases/latest"><img src="https://img.shields.io/github/v/release/Bireo/Biro?style=flat-square&logo=github&label=Release&color=2563EB" alt="Latest Release" /></a>
  <a href="https://github.com/Bireo/Biro/actions/workflows/ci-rust.yml"><img src="https://img.shields.io/github/actions/workflow/status/Bireo/Biro/ci-rust.yml?branch=main&style=flat-square&logo=rust&label=Rust%20CI" alt="Rust CI" /></a>
  <a href="https://github.com/Bireo/Biro/actions/workflows/deploy-pages.yml"><img src="https://img.shields.io/github/actions/workflow/status/Bireo/Biro/deploy-pages.yml?branch=main&style=flat-square&logo=githubpages&label=Web%20Cinema" alt="GitHub Pages" /></a>
  <a href="https://github.com/Bireo/Biro/releases"><img src="https://img.shields.io/github/downloads/Bireo/Biro/total?style=flat-square&color=10B981&label=Downloads" alt="Downloads" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-0EA5E9?style=flat-square" alt="License: MIT" /></a>
</p>

<p>
  <img src="https://img.shields.io/badge/Windows-x64-0078D6?style=flat-square&logo=windows11&logoColor=white" alt="Windows" />
  <img src="https://img.shields.io/badge/Android-ARM64-3DDC84?style=flat-square&logo=android&logoColor=white" alt="Android" />
  <img src="https://img.shields.io/badge/iOS%20%2F%20iPadOS-Universal-111827?style=flat-square&logo=apple&logoColor=white" alt="iOS & iPadOS" />
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust" />
</p>

<h4>
  <a href="https://bireo.github.io/Biro/">🌐 在线体验站</a> ·
  <a href="https://github.com/Bireo/Biro/releases/latest">⬇️ 下载安装包</a> ·
  <a href="#-核心特性">✨ 核心特性</a> ·
  <a href="#-界面预览">🖼 界面预览</a> ·
  <a href="#-系统架构">🏗 系统架构</a> ·
  <a href="#-本地构建与回归">🛠 本地构建</a>
</h4>

</div>

---

> **Biro** 是一款由 **Rust 核心**驱动的跨平台原生影院播放器，面向 **Windows 桌面端、Android、iOS / iPadOS 与 Web 静态站**。它把沉浸式玻璃拟态影院界面、同窗原生硬解引擎、WebGL2 / GPU 画质增强管线、AI 短剧独立专区与多源聚合片库统一在轻量、可验证的本地架构之中。

## 🖼 界面预览

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-home.png" alt="Biro 发现首页" width="100%" />
      <br /><sub><b>发现首页 · 电影级海报墙与多源实时榜单</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-ai-shorts.png" alt="Biro AI 短剧专区" width="100%" />
      <br /><sub><b>AI 短剧独立专区 · 跨源去重与封面优先排序</b></sub>
    </td>
  </tr>
</table>

---

## ✨ 核心特性

| 维度 | 能力亮点 |
| :--- | :--- |
| **🎬 同窗原生硬解与 10-bit HDR10 保护** | Windows 桌面端采用独立可复用播放窗与同窗嵌入式 `mpv (gpu-next)` / D3D11VA 硬解，10-bit HEVC HDR10（`p010` / `PQ` / `BT.2020`）自动直通，**严禁静默降级为 8-bit 兼容转码**；支持实时硬/软解切换与回读诊断。 |
| **✨ 分层画质增强与画面净化** | 内置 WebGL2 实时超分（FSR / CAS）、平滑补帧、夜视护眼与原画中线对比；桌面端可选装经 SHA-256 与运行时校验的原生 GPU / DirectML 扩展包（Anime4K、ArtCNN、SPAN、RIFE）；全新重设计的「画面净化」支持授权片源局部校正、黑边净化与受控 HLS 过滤。 |
| **🧩 全渠道聚合片库与智能分类** | 同时支持 **在线影视源（MacCMS / JSON 订阅）**、**Emby / Jellyfin**、**WebDAV / AList**、**本地硬盘 / NAS SMB** 与 **Stremio 插件**；内置多信号分类引擎与防占位图多 CDN 封面回退机制，彻底隔离国漫中混入的 AI 漫剧与高频动态漫。 |
| **🤖 AI 短剧独立专区** | 严格独立于常规片库的专属频道与分类体系，内置跨源标题排重、封面优先质量排序与无后缀哈希图片 CDN 兼容。 |
| **🎛 精致交互细节与零打扰体验** | 垂直向上音量条（零挤压按钮位移）、全局自适应缩放播放器面板、全应用磨砂磁贴胶囊悬停提示、仅首次启动弹出的分步新手引导（SQLite 跨重启/跨更新持久记忆，设置页 `?` 小图标随时重看）。 |
| **💾 本地隐私优先与多端同步** | 历史进度、收藏与偏好全部落盘本地 SQLite (`cinema.db`)，零遥测；支持 JSON 备份导入导出与免费 WebDAV 双向快照同步，以及局域网 DLNA / 设备接力播放。 |

> [!NOTE]
> **真实证据原则**：Biro 的桌面、移动端与静态 Web 共享 `apps/cinema_web` 界面，但底层解码器与硬件能力按平台各自实测确认。点选超分、补帧或 HDR 选项表示发出请求，实际运行状态以「本次播放诊断」真实回读为准。详细边界请参阅 [播放器能力与验证边界](docs/player-capabilities.md) 与 [AI 短剧独立目录与搜索联想](docs/ai-short-search.md)。

---

## ⬇️ 快速下载与体验

| 平台 | 最新版本 (`v1.0.16`) | 说明 |
| :--- | :--- | :--- |
| **Windows x64** | [`Biro_1.0.16_x64-setup.exe`](https://github.com/Bireo/Biro/releases/latest) | 原生 Rust + WebView2 桌面端，支持独立播放窗与可选原生 GPU 扩展包 |
| **Android ARM64** | [`Biro-Android-1.0.16.apk`](https://github.com/Bireo/Biro/releases/latest) | 内嵌 Rust FFI 核心与 16KB 页对齐，支持手机横竖屏沉浸交互 |
| **iOS / iPadOS** | [`Biro-iOS-1.0.16.ipa`](https://github.com/Bireo/Biro/releases/latest) | 通用设备未签名包（需自签或企业/个人开发者证书安装） |
| **Web 在线体验** | [bireo.github.io/Biro](https://bireo.github.io/Biro/) | 纯静态浏览器影院预览（不含桌面端本地后端与原生 GPU 扩展） |

---

## 🏗 系统架构

```mermaid
graph LR
    subgraph UI["统一交互层 (apps/cinema_web)"]
        WEB["ES Modules · 玻璃拟态 UI<br/>WebGL2 增强 · 弹幕 · 磁贴提示"]
    end

    subgraph HOST["原生多端宿主"]
        WIN["Windows Desktop<br/>cinema-desktop · WebView2 + 同窗 mpv"]
        AND["Android Host<br/>Kotlin + biro-mobile-ffi"]
        IOS["iOS / iPadOS Host<br/>Swift + biro-mobile-ffi"]
        PAGES["GitHub Pages<br/>纯静态站构建器"]
    end

    subgraph CORE["Rust 核心引擎 (Axum + Workspace Crates)"]
        SRV["cinema-server<br/>HTTP API · 媒体/封面代理 · 扩展信任校验"]
        CAT["core-sources / core-metadata<br/>多源聚合 · AI 隔离 · 封面回退 · 本地刮削"]
        PLY["core-player / core-hw<br/>解码仲裁 · HDR 保护 · DXGI 硬件探针"]
        STR["core-storage / core-casting<br/>SQLite cinema.db · WebDAV 同步 · DLNA 接力"]
    end

    WEB --> WIN & AND & IOS & PAGES
    WIN & AND & IOS --> SRV
    SRV --> CAT & PLY & STR
```

### 工程目录导航

| 路径 | 职责 |
| :--- | :--- |
| [`apps/cinema_web/`](apps/cinema_web/) | 零框架原生 HTML / CSS / ES Modules 前端：影院界面、HLS / WebCodecs、WebGL2 合成与播放诊断 |
| [`crates/cinema-server/`](crates/cinema-server/) | Axum 本地服务核心：聚合片库、AI 短剧专区、封面/流安全代理、原生 mpv IPC 控制与扩展包管理 |
| [`crates/cinema-desktop/`](crates/cinema-desktop/) | Windows 桌面端宿主：主窗与独立播放窗管理、Win32 原生视频宿主嵌入与平台运行监测 |
| [`crates/biro-mobile-ffi/`](crates/biro-mobile-ffi/) | 面向 Android / iOS 的 Rust C-ABI / FFI 桥接库 |
| [`crates/core-*/`](crates/) | `core-domain`、`core-hw`、`core-storage`、`core-metadata`、`core-sources`、`core-player`、`core-casting`、`core-bridge` |
| [`mobile/android/`](mobile/android/) · [`mobile/ios/`](mobile/ios/) | Android (Kotlin/Gradle) 与 iOS/iPadOS (Swift/XcodeGen) 原生宿主工程 |
| [`assets/shaders/`](assets/shaders/) · [`scripts/`](scripts/) | 原生 GLSL 着色器、多端打包脚本、静态站生成器与全套自动化回归测试 |

---

## 🛠 本地构建与回归

在仓库根目录执行（需 Rust Stable + Node.js >= 20）：

```powershell
# 1. 运行全量 Rust 工作区单元测试
cargo test --workspace --locked

# 2. 运行前端核心合约与解码保护回归测试
node --test scripts/test_player_runtime_ui.mjs scripts/test_playback_session.mjs scripts/test_ai_short_ui.mjs scripts/test_android_packaged_web_cache.mjs

# 3. 编译 Windows Release 客户端
cargo build --locked --release -p cinema-desktop --bin Biro

# 4. 打包 Windows NSIS 安装包（输出至 dist-release/<version>/）
.\scripts\package-windows-installer.ps1 -Version "1.0.16"
```

---

## 🤝 参与贡献与开源协议

- 贡献流程与代码规范请查阅 [CONTRIBUTING.md](CONTRIBUTING.md)
- 安全与隐私边界说明请查阅 [SECURITY.md](SECURITY.md)
- 本项目基于 [MIT License](LICENSE) 开源

<div align="center">
  <br />
  <a href="https://star-history.com/#Bireo/Biro&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=Bireo/Biro&type=Date&theme=dark" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=Bireo/Biro&type=Date" />
      <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=Bireo/Biro&type=Date" width="680" />
    </picture>
  </a>
</div>
