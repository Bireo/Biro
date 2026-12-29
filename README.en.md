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
  <a href="https://github.com/Bireo/Biro/actions/workflows/deploy-pages.yml"><img src="https://img.shields.io/github/actions/workflow/status/Bireo/Biro/deploy-pages.yml?branch=main&style=flat-square&logo=githubpages&label=Web%20Cinema" alt="GitHub Pages" /></a>
  <a href="https://github.com/Bireo/Biro/releases"><img src="https://img.shields.io/github/downloads/Bireo/Biro/total?style=flat-square&color=10B981&label=Downloads" alt="Downloads" /></a>
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-0EA5E9?style=flat-square" alt="License: MIT" /></a>
</p>

<h4>
  <a href="https://bireo.github.io/Biro/">🌐 Live Web Demo</a> ·
  <a href="https://github.com/Bireo/Biro/releases/latest">⬇️ Download Releases</a> ·
  <a href="#-key-features">✨ Features</a> ·
  <a href="#-architecture">🏗 Architecture</a> ·
  <a href="#-build--test">🛠 Build &amp; Test</a>
</h4>

</div>

---

**Biro** is a native cross-platform cinema player powered by a **Rust core**, targeting **Windows Desktop, Android, iOS / iPadOS, and static Web**. It combines an Apple-glass cinema UI, embedded native hardware decoding, WebGL2 / GPU video enhancement, a dedicated AI Short Drama section, and multi-source library aggregation in a verifiable, local-first architecture.

## 🖼 Preview

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-home.png" alt="Biro Discover Home" width="100%" />
      <br /><sub><b>Discover Home · Cinematic Poster Wall &amp; Live Charts</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/preview-ai-shorts.png" alt="Biro AI Short Drama" width="100%" />
      <br /><sub><b>Dedicated AI Short Drama · Cross-Source Dedup &amp; Cover-First Ranking</b></sub>
    </td>
  </tr>
</table>

## ✨ Key Features

- **Native In-Window Decoding & 10-bit HDR10 Preservation**: Dedicated reusable player window on Windows with embedded `mpv (gpu-next)` / D3D11VA hardware decoding. Preserves 10-bit HEVC HDR10 (`p010` / `PQ` / `BT.2020`) without silent 8-bit transcode downgrades.
- **Layered Video Enhancement & Screen Purification**: Built-in WebGL2 FSR/CAS upscaling, temporal smoothing, split-screen compare, and optional SHA-256-verified native GPU / DirectML runtime packs (Anime4K, ArtCNN, SPAN, RIFE).
- **Multi-Source Library Aggregation**: Unified support for MacCMS / JSON subscriptions, Emby / Jellyfin, WebDAV / AList, local/NAS SMB folders, and Stremio addons — with multi-CDN cover fallback and strict AI-short isolation from mainstream anime.
- **Local-First Privacy & Sync**: Watch history, favorites, and settings persist in local SQLite (`cinema.db`) with zero telemetry, JSON export/import backup, WebDAV snapshot sync, and LAN DLNA / handoff casting.
- **Refined Cross-Platform UX**: Responsive adaptive popovers, upward vertical volume control, global frosted magnetic capsule tooltips, and true first-run-only onboarding backed by SQLite (replayable anytime from Settings).

> [!NOTE]
> Selecting a super-resolution, frame interpolation, or HDR mode submits a request; actual active codecs, pixel formats, and runtime status are strictly reported via live playback diagnostics. See [Player Capabilities & Verification Boundaries](docs/player-capabilities.md) and [AI Short Drama Catalog](docs/ai-short-search.md).

## 🏗 Architecture

```mermaid
graph LR
    WEB["apps/cinema_web<br/>Vanilla ES Modules · WebGL2 · Diagnostics"]
    WIN["Windows Desktop<br/>WebView2 + Embedded mpv"]
    MOB["Android & iOS/iPadOS<br/>Kotlin / Swift + biro-mobile-ffi"]
    SRV["cinema-server (Axum)<br/>Catalog · Secure Media/Image Proxy · Native IPC"]
    CORE["core-* Rust Crates<br/>Domain · HW · Storage · Sources · Player · Casting"]

    WEB --> WIN & MOB
    WIN & MOB --> SRV
    SRV --> CORE
```

## 🛠 Build & Test

```powershell
cargo test --workspace --locked
node --test scripts/test_player_runtime_ui.mjs scripts/test_playback_session.mjs scripts/test_ai_short_ui.mjs
cargo build --locked --release -p cinema-desktop --bin Biro
.\scripts\package-windows-installer.ps1 -Version "1.0.16"
```

## 📄 License

Released under the [MIT License](LICENSE). See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md) for guidelines.
