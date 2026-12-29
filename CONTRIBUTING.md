# 参与贡献 / Contributing to Biro

感谢你对 **Biro** 的关注！欢迎提交 Bug 报告、功能建议与代码 PR。

## 开发环境要求

- **Rust**：最新 Stable（`rustup`），Windows 下需 Visual Studio C++ Build Tools（MSVC）
- **Node.js**：`>= 20`（用于前端单测与静态站点构建）
- **Python**：`>= 3.10`（可选，用于版本校验脚本与 Playwright UI 回归测试）
- **NSIS**：打包 Windows 安装包时需 `makensis.exe`

## 快速运行与验证

```powershell
# 1. 运行全量 Rust 单元测试
cargo test --workspace --locked

# 2. 运行前端核心回归单测
node --test scripts/test_player_runtime_ui.mjs scripts/test_playback_session.mjs scripts/test_ai_short_ui.mjs scripts/test_android_packaged_web_cache.mjs

# 3. 校验多端版本号一致性
python scripts/verify-build-version.py 1.0.16

# 4. 本地编译桌面端
cargo build --release -p cinema-desktop --bin Biro
```

## 工程原则

1. **真实证据优先**：所有画质增强、硬件解码与帧率诊断必须以实际回读为准，不得伪造渲染或硬件状态。
2. **最小完整改动**：修改核心模块时同步更新相关单测与边界校验，避免引入无用依赖或死代码。
3. **版本与安全边界**：遵循 [docs/player-capabilities.md](docs/player-capabilities.md) 中的隐私、离线默认关闭与权限确认规范。

## 提交 PR 清单

- [ ] 通过 `cargo test --workspace --locked`
- [ ] 通过相关 `scripts/test_*.mjs` 回归测试
- [ ] 改动涉及 UI 或交互时，在 PR 描述中附带真实截图或验证结果
- [ ] 未提交本地数据库（`*.db`）、临时构建目录或私人凭据
