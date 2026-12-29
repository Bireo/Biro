<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset="./docs/assets/hero-banner-light.png" />
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/hero-banner-dark.png" />
  <img src="./docs/assets/hero-banner-dark.png" alt="Biro — 跨平台原生影院播放器" width="100%" />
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
  <a href="https://github.com/Bireo/Biro/actions/workflows/deploy-pages.yml"><img src="https://img.shields.io/github/actions/workflow/status/Bireo/Biro/deploy-pages.yml?branch=main&style=flat-square&logo=githubpages&label=Web%20Cinema" alt="Web Cinema Pages" /></a>
  <a href="https://github.com/Bireo/Biro/releases"><img src="https://img.shields.io/github/downloads/Bireo/Biro/total?style=flat-square&color=10B981&label=Downloads" alt="Downloads" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-0EA5E9?style=flat-square" alt="License: MIT" /></a>
</p>

<p>
  <img src="https://img.shields.io/badge/Windows-x64-0078D6?style=flat-square&logo=windows11&logoColor=white" alt="Windows" />
  <img src="https://img.shields.io/badge/Android-ARM64-3DDC84?style=flat-square&logo=android&logoColor=white" alt="Android" />
  <img src="https://img.shields.io/badge/iOS%20%2F%20iPadOS-Universal-111827?style=flat-square&logo=apple&logoColor=white" alt="iOS & iPadOS" />
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust" />
</p>

<p>
  <b>Rust 核心驱动的跨平台原生影院播放器 — 同窗硬解 · 10-bit HDR10 直通 · GPU 超分补帧 · AI 短剧独立专区 · 多源片库聚合</b>
</p>

<p>
  <a href="https://bireo.github.io/Biro/">在线体验</a> ·
  <a href="#下载与安装">下载</a> ·
  <a href="#界面预览">界面预览</a> ·
  <a href="#为什么是-biro">为什么是 Biro</a> ·
  <a href="#核心能力">核心能力</a> ·
  <a href="#系统架构">架构</a> ·
  <a href="#本地构建">本地构建</a>
</p>

</div>

---

## 界面预览

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-home.png" alt="Biro 发现首页" width="100%" />
      <br /><sub><b>发现首页 · 海报墙与多源实时榜单</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-ai-shorts.png" alt="Biro AI 短剧专区" width="100%" />
      <br /><sub><b>AI 短剧独立专区 · 跨源去重与封面优先排序</b></sub>
    </td>
  </tr>
</table>

---

## 下载与安装

正式构建产物托管于 [GitHub Releases](https://github.com/Bireo/Biro/releases/latest)，无广告、零遥测，本地数据落盘 SQLite：

| 平台 | 安装包 / 入口 | 说明 |
| :--- | :--- | :--- |
| **Windows x64** | [`Biro_*_x64-setup.exe`](https://github.com/Bireo/Biro/releases/latest) | 原生 Rust + WebView2 桌面端，含同窗嵌入式 `mpv (gpu-next)` 与可选原生 GPU 扩展包 |
| **Android ARM64** | [`Biro-Android-*.apk`](https://github.com/Bireo/Biro/releases/latest) | 内嵌 Rust FFI 核心，支持 16KB 页对齐与手机横竖屏播放 |
| **iOS / iPadOS** | [`Biro-iOS-*.ipa`](https://github.com/Bireo/Biro/releases/latest) | 通用设备未签名包，支持 AltStore / SideStore / 自签工具安装 |
| **Web 在线体验** | [bireo.github.io/Biro](https://bireo.github.io/Biro/) | 纯静态浏览器影院预览，无需安装（不含桌面端本地后端与原生 GPU 扩展） |

---

## 为什么是 Biro

| 对比维度 | 常见 Web / Electron 套壳播放器 | Biro |
| :--- | :--- | :--- |
| **10-bit HDR10 还原** | 依赖浏览器解码器，常静默降级为 8-bit SDR 或色调发灰 | Windows 同窗嵌入 `mpv (gpu-next)` / D3D11VA 硬解，直通 `p010 / PQ / BT.2020`，拒绝静默 8-bit 转码 |
| **多源片库与封面质量** | 各源站独立割裂，国漫目录混入大量低质动态漫，封面常裂图 | 统一聚合在线源 / Emby / Jellyfin / WebDAV / SMB / Stremio，内置 AI 短剧隔离与多 CDN 封面回退 |
| **画质增强可验证性** | 界面勾选超分或补帧但缺少实际运行态回读 | 内置 WebGL2 FSR/CAS，桌面端可选 SHA-256 校验 DirectML/GPU 扩展包，以诊断面板实测状态为准 |
| **数据归属与隐私** | 要求注册云账号并上报观看行为 | 全部历史、收藏与设置存于本地 `cinema.db`（SQLite），零遥测，支持 JSON 备份与 WebDAV 双向同步 |
| **多端体积与一致性** | 桌面 Electron 包体常超 200 MB，移动端与桌面端 UI 割裂 | Rust 核心 + 无框架原生 ES Modules 界面，统一覆盖 Windows / Android / iOS / Web |

---

## 核心能力

| 模块 | 实现细节 |
| :--- | :--- |
| **同窗原生硬解与 HDR10 保护** | Windows 桌面端采用独立可复用播放窗与同窗嵌入式 `mpv (gpu-next)` / D3D11VA 硬解，10-bit HEVC HDR10（`p010` / `PQ` / `BT.2020`）自动直通，禁止静默降级为 8-bit 转码；支持实时硬/软解切换与播放状态回读。 |
| **分层画质增强与画面净化** | 内置 WebGL2 实时超分（FSR / CAS）、平滑补帧、夜视护眼与中线原画对比；桌面端支持按需安装经 SHA-256 与运行时校验的原生 GPU / DirectML 扩展包（Anime4K、ArtCNN、SPAN、RIFE）；「画面净化」支持授权片源局部校正、黑边裁切与受控 HLS 过滤。 |
| **多源聚合片库与分类隔离** | 支持在线影视源（MacCMS / JSON 订阅）、Emby / Jellyfin、WebDAV / AList、本地硬盘 / NAS SMB 与 Stremio 插件；内置多信号分类规则与防占位图多 CDN 封面回退，过滤混入国漫目录的高频动态漫与 AI 漫剧。 |
| **AI 短剧独立专区** | 与常规片库严格分离的独立频道与分类体系，内置跨源标题去重、封面优先排序，以及无后缀哈希图片 CDN 兼容。 |
| **克制交互与持久状态** | 垂直向上音量条避免挤压控制栏布局，全局磨砂胶囊悬停提示与自适应弹出面板；分步新手引导仅首次启动展示，状态写入 SQLite 跨重启与跨更新保留，可在设置页 `?` 随时重看。 |
| **本地优先与多端同步** | 观影进度、收藏与偏好默认落盘本地 SQLite (`cinema.db`)，零遥测；支持 JSON 导入导出、自备 WebDAV 双向快照同步，以及局域网 DLNA / 设备接力播放。 |

> [!NOTE]
> **真实证据边界**：桌面端、移动端与静态 Web 共享 `apps/cinema_web` 界面层，底层解码器与硬件管线按平台独立实测确认。界面点选超分、补帧或 HDR 仅代表下发请求，真实生效状态一律以「本次播放诊断」回读为准。详细约束见 [播放器能力与验证边界](docs/player-capabilities.md) 与 [AI 短剧独立目录与搜索联想](docs/ai-short-search.md)。

---

## 系统架构

```mermaid
graph LR
    subgraph UI["统一交互层 (apps/cinema_web)"]
        WEB["ES Modules · 原生界面<br/>WebGL2 增强 · 弹幕 · 播放诊断"]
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

<details>
<summary><b>工程目录导航（展开查看 Workspace 模块职责）</b></summary>

| 路径 | 职责 |
| :--- | :--- |
| [`apps/cinema_web/`](apps/cinema_web/) | 无框架原生 HTML / CSS / ES Modules 前端：影院界面、HLS / WebCodecs、WebGL2 合成与播放诊断 |
| [`crates/cinema-server/`](crates/cinema-server/) | Axum 本地服务核心：聚合片库、AI 短剧专区、封面/流安全代理、原生 mpv IPC 控制与扩展包管理 |
| [`crates/cinema-desktop/`](crates/cinema-desktop/) | Windows 桌面端宿主：主窗与独立播放窗管理、Win32 原生视频宿主嵌入与平台运行监测 |
| [`crates/biro-mobile-ffi/`](crates/biro-mobile-ffi/) | 面向 Android / iOS 的 Rust C-ABI / FFI 桥接库 |
| [`crates/core-*/`](crates/) | `core-domain`、`core-hw`、`core-storage`、`core-metadata`、`core-sources`、`core-player`、`core-casting`、`core-bridge` |
| [`mobile/android/`](mobile/android/) · [`mobile/ios/`](mobile/ios/) | Android (Kotlin/Gradle) 与 iOS/iPadOS (Swift/XcodeGen) 原生宿主工程 |
| [`assets/shaders/`](assets/shaders/) · [`scripts/`](scripts/) | 原生 GLSL 着色器、多端打包脚本、静态站生成器与自动化回归测试 |

</details>

---

## 本地构建

环境依赖：Rust Stable（2024 Edition）、Node.js >= 20、NSIS 3.x（仅打包 Windows 安装器时需要）。

```powershell
git clone https://github.com/Bireo/Biro.git
cd Biro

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

## 参与贡献与许可

- 贡献流程与代码规范：[CONTRIBUTING.md](CONTRIBUTING.md)
- 安全与隐私边界：[SECURITY.md](SECURITY.md)
- 社区行为准则：[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)
- 开源协议：[MIT License](LICENSE)

More from Bireo: [Biro](https://github.com/Bireo/Biro) · [Qlink](https://github.com/Bireo/Qlink) · [QDisk](https://github.com/Bireo/QDisk) · [ShipForge](https://github.com/Bireo/ShipForge) · [solidworks-modeling-skill](https://github.com/Bireo/solidworks-modeling-skill)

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
