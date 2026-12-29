<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset="./docs/assets/hero-banner-light.png" />
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/hero-banner-dark.png" />
  <img src="./docs/assets/hero-banner-dark.png" alt="Biro — Native Cross-Platform Cinema Player" width="100%" />
</picture>

<br />
<br />

<p>
  <a href="./README.md"><img src="https://img.shields.io/badge/简体中文-1E293B?style=for-the-badge" alt="简体中文" /></a>
  <a href="./README.en.md"><img src="https://img.shields.io/badge/English-2563EB?style=for-the-badge" alt="English" /></a>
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
  <b>Native cross-platform cinema player powered by Rust — In-window hardware decode · 10-bit HDR10 passthrough · GPU super-resolution · Dedicated AI short-drama hub · Multi-source library</b>
</p>

<p>
  <a href="https://bireo.github.io/Biro/">Web Demo</a> ·
  <a href="#download">Download</a> ·
  <a href="#preview">Preview</a> ·
  <a href="#why-biro">Why Biro</a> ·
  <a href="#core-capabilities">Capabilities</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#build-from-source">Build</a>
</p>

</div>

---

## Preview

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-home.png" alt="Biro Discover Home" width="100%" />
      <br /><sub><b>Discover Home · Poster Wall &amp; Multi-Source Charts</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-ai-shorts.png" alt="Biro AI Short Drama" width="100%" />
      <br /><sub><b>AI Short Drama Hub · Cross-Source Dedup &amp; Cover-First Ranking</b></sub>
    </td>
  </tr>
</table>

---

## Download

Official builds are distributed via [GitHub Releases](https://github.com/Bireo/Biro/releases/latest). Ad-free, zero telemetry, with all local state stored in SQLite:

| Platform | Artifact / Entry | Notes |
| :--- | :--- | :--- |
| **Windows x64** | [`Biro_*_x64-setup.exe`](https://github.com/Bireo/Biro/releases/latest) | Native Rust + WebView2 desktop client with embedded `mpv (gpu-next)` and optional native GPU packs |
| **Android ARM64** | [`Biro-Android-*.apk`](https://github.com/Bireo/Biro/releases/latest) | Embedded Rust FFI core, 16KB page-aligned, portrait and landscape playback |
| **iOS / iPadOS** | [`Biro-iOS-*.ipa`](https://github.com/Bireo/Biro/releases/latest) | Universal unsigned IPA for AltStore, SideStore, or custom signing |
| **Static Web Demo** | [bireo.github.io/Biro](https://bireo.github.io/Biro/) | Zero-install browser preview (excludes local desktop backend and native GPU extensions) |

---

## Why Biro

| Dimension | Typical Web / Electron Wrappers | Biro |
| :--- | :--- | :--- |
| **10-bit HDR10 Fidelity** | Browser decoder limits often fall back silently to 8-bit SDR or washed-out tone mapping | Windows embeds `mpv (gpu-next)` / D3D11VA in-window, passing `p010 / PQ / BT.2020` through without silent 8-bit transcodes |
| **Multi-Source Libraries** | Fragmented source apps, polluted anime catalogs, frequent broken cover placeholders | Aggregates online sources, Emby, Jellyfin, WebDAV, SMB, and Stremio with AI short-drama isolation and multi-CDN cover fallback |
| **Verifiable Enhancement** | UI toggles claim upscaling or interpolation without runtime readback | Built-in WebGL2 FSR/CAS plus optional SHA-256-verified DirectML/GPU packs; diagnostics report actual runtime state |
| **Privacy & Data Ownership** | Mandatory cloud accounts and viewing telemetry | Local SQLite (`cinema.db`) with zero telemetry, JSON export/import, and user-supplied WebDAV bidirectional sync |
| **Footprint & Consistency** | 200 MB+ Electron bundles with diverging mobile implementations | Rust core + framework-free ES Modules spanning Windows, Android, iOS/iPadOS, and Web |

---

## Core Capabilities

| Area | Details |
| :--- | :--- |
| **In-Window Hardware Decode & HDR10** | Reusable Windows player window with embedded `mpv (gpu-next)` / D3D11VA hardware decode. 10-bit HEVC HDR10 (`p010` / `PQ` / `BT.2020`) passes through directly without silent 8-bit downgrade; supports live HW/SW switching and runtime readback. |
| **Layered Enhancement & Purification** | Built-in WebGL2 real-time upscaling (FSR / CAS), frame smoothing, night eye-care, and split-screen compare. Desktop supports optional SHA-256-verified GPU / DirectML packs (Anime4K, ArtCNN, SPAN, RIFE), plus authorized screen purification, letterbox cropping, and controlled HLS filtering. |
| **Multi-Source Library Aggregation** | Unifies online sources (MacCMS / JSON feeds), Emby / Jellyfin, WebDAV / AList, local / NAS SMB shares, and Stremio addons. Uses multi-signal classification and anti-placeholder multi-CDN cover fallback to keep AI motion-comics out of mainstream anime catalogs. |
| **Dedicated AI Short-Drama Hub** | Strictly isolated channel and taxonomy with cross-source title deduplication, cover-first ranking, and extensionless hash-CDN image compatibility. |
| **Restrained Controls & Persistent State** | Upward vertical volume slider avoids toolbar shift; adaptive popovers and frosted capsule tooltips stay clear of the video frame. First-run onboarding persists in SQLite across restarts and upgrades, replayable via Settings `?`. |
| **Local-First Storage & Sync** | Playback history, favorites, and preferences live in local SQLite (`cinema.db`) with zero telemetry. Supports JSON backup/restore, WebDAV snapshot sync, and LAN DLNA / device handoff. |

> [!NOTE]
> **Evidence-First Boundary**: Desktop, mobile, and static Web share the `apps/cinema_web` UI layer, while decoders and hardware capabilities are verified per platform. Enabling upscaling, frame interpolation, or HDR submits a request; live playback diagnostics report the actual active runtime state. See [Player Capabilities & Verification Boundaries](docs/player-capabilities.md) and [AI Short Drama Catalog](docs/ai-short-search.md).

---

## Architecture

```mermaid
graph LR
    subgraph UI["Unified UI Layer (apps/cinema_web)"]
        WEB["ES Modules · Native UI<br/>WebGL2 Enhance · Danmaku · Diagnostics"]
    end

    subgraph HOST["Native Multi-Platform Hosts"]
        WIN["Windows Desktop<br/>cinema-desktop · WebView2 + Embedded mpv"]
        AND["Android Host<br/>Kotlin + biro-mobile-ffi"]
        IOS["iOS / iPadOS Host<br/>Swift + biro-mobile-ffi"]
        PAGES["GitHub Pages<br/>Static Site Builder"]
    end

    subgraph CORE["Rust Core Engine (Axum + Workspace Crates)"]
        SRV["cinema-server<br/>HTTP API · Secure Proxy · Extension Trust"]
        CAT["core-sources / core-metadata<br/>Aggregation · AI Isolation · Cover Fallback"]
        PLY["core-player / core-hw<br/>Decode Arbitration · HDR Guard · DXGI Probe"]
        STR["core-storage / core-casting<br/>SQLite cinema.db · WebDAV Sync · DLNA"]
    end

    WEB --> WIN & AND & IOS & PAGES
    WIN & AND & IOS --> SRV
    SRV --> CAT & PLY & STR
```

<details>
<summary><b>Repository Structure (Expand Workspace Crates)</b></summary>

| Path | Responsibility |
| :--- | :--- |
| [`apps/cinema_web/`](apps/cinema_web/) | Framework-free HTML / CSS / ES Modules UI: cinema views, HLS / WebCodecs, WebGL2 composition, and diagnostics |
| [`crates/cinema-server/`](crates/cinema-server/) | Axum local backend: library aggregation, AI short-drama hub, cover/stream proxy, mpv IPC, and extension packs |
| [`crates/cinema-desktop/`](crates/cinema-desktop/) | Windows desktop host: main and reusable player windows, Win32 native video embedding, and runtime monitoring |
| [`crates/biro-mobile-ffi/`](crates/biro-mobile-ffi/) | Rust C-ABI / FFI bridge for Android and iOS |
| [`crates/core-*/`](crates/) | `core-domain`, `core-hw`, `core-storage`, `core-metadata`, `core-sources`, `core-player`, `core-casting`, `core-bridge` |
| [`mobile/android/`](mobile/android/) · [`mobile/ios/`](mobile/ios/) | Native Android (Kotlin/Gradle) and iOS/iPadOS (Swift/XcodeGen) host projects |
| [`assets/shaders/`](assets/shaders/) · [`scripts/`](scripts/) | Native GLSL shaders, multi-platform packaging scripts, static builder, and automated regression suites |

</details>

---

## Build from Source

Prerequisites: Rust Stable (2024 Edition), Node.js >= 20, and NSIS 3.x (only required for building the Windows installer).

```powershell
git clone https://github.com/Bireo/Biro.git
cd Biro

# 1. Run full Rust workspace unit tests
cargo test --workspace --locked

# 2. Run frontend contract & decode-guard regression tests
node --test scripts/test_player_runtime_ui.mjs scripts/test_playback_session.mjs scripts/test_ai_short_ui.mjs scripts/test_android_packaged_web_cache.mjs

# 3. Build Windows Release binary
cargo build --locked --release -p cinema-desktop --bin Biro

# 4. Package Windows NSIS installer (output in dist-release/<version>/)
.\scripts\package-windows-installer.ps1 -Version "1.0.16"
```

---

## Contributing and License

- Contribution workflow & coding guidelines: [CONTRIBUTING.md](CONTRIBUTING.md)
- Security & privacy boundaries: [SECURITY.md](SECURITY.md)
- Community standards: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)
- License: [MIT License](LICENSE)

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
