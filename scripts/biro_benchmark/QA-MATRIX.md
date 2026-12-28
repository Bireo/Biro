# Biro 多平台与全页面验收矩阵（保留真实未测状态）

适用范围：当前 E: 项目，实际 Windows 工作区、实际 Chromium/Edge 与隔离服务。所有合成资料均为独立临时数据；普通实际目录只在用户明确同意的正常预览模式下读取公开元数据，未测试真实账号或媒体。浏览器模拟 Android/iPhone/iPad UA/屏幅不等于原生 App 或真机。指标/状态以下轮冻结报告为准。

## 页面与功能族

| 模块 | 可执行检查 | 验收证据/边界 |
|---|---|---|
| 发现、全部、电影、剧集、动漫、综艺、新番表、片库 | 实际本地服务 Web 导航、多视口、布局、卡片/空态、加载、页面错误 | 不接个人片库，不宣称所有真实片源可播 |
| AI 短剧 | 共用 catalogShell/toolbar/grid、分类、来源、分页、错误、同名异作、精确详情 | 合成表检验实际接入；真实目录来源/授权独立核验 |
| 搜索/联想 | 首字、逐字、精确、IME DOM事件、竞态与取消、方向/Enter/Escape、点击、空/错误、普通与AI隔离 | 独立网络计数证明每字不搜外源；不等同真实操作系统IME测试 |
| 详情/收藏/续看 | 真HTTP、同名不同ID、独立逐集、旧会话拒绝、进度和收藏DB/三端模拟DAV | 实际合成视频播放若已单测则单列；真实用户历史不触碰 |
| 设置/资料页/统一片源管理 | UI读写隔离设置、来源状态/明确授权、故障与敏感信息不泄漏 | 不登录、不扫实际磁盘/NAS、不写真实账号 |
| 播放器 HTML/WebCodecs | 自制静音37帧以下测试、末帧/seek/实际canvas与rVFC、独立窗口/键盘 | 不外推物理屏、所有编码/HDR或真实播放 |
| GPU FSR/CNN/插帧 | 实际 Edge WebGL2 framebuffer、真实计时与停止/丢上下文 | AMD机器，非RTX/4K/实体显示器认证 |
| 净化/字幕/OCR | 原创透明与不透明图层、字幕保护、WinRT合成卡、Rust/JS功能回归 | 不透明ROI仍未达到质量门槛；授权拒绝/缺包拒绝不等于AI模型已装/实际识别翻译可测 |
| HTTP/HLS/Range/DLNA/WebDAV | 错范围/强Etag/版本、合成HLS parser、SOAP Fault、隔离多库DAV、有授权条件 | 不访问实际电视/其他用户NAS/真实外网源 |
| 来源异常、空/重复/畸形/错误 | 回环HTTP fixture 403/520/timeout/schema/分页、同源重复、失效/重试 | 无外网攻击，无真实服务探测或账号尝试 |
| Windows 平台/安装 | 实际MSVC构建、Rust tests、WebView/原生窗口代码/Edge；NSIS candidate打包、hash/安装清单 | 不安装覆盖用户系统、不杀旧应用、不修改HKCU；需隔离VM才能验安装/卸载 |
| Android 原生 | Rust FFI、Kotlin桥静态/Node合成、CI构建方案 | ROG未具备可用SDK/NDK/Gradle/adb/设备；无法真机运行，390浏览器仅布局 |
| iOS/iPadOS 原生 | Swift桥、PiP/导航静态测试、通用device family配置、Mac CI方案 | 运行 Xcode26 的授权Mac runner、有效签名/设备仍缺；不得把无签名IPA说成可直接安装 |

## 安装与云构建审核（事实，未执行云上传）

- `.github/workflows/ci-rust.yml` 当前Windows workspace+硬件探测、Mac iOS静态库编译，不含Android设备测试。`build-ios-ipa.yml` 是手工调度，Android arm64/SDK35/NDK26.3/Gradle8.11.1，Release配置用debug signing；iOS/iPadOS Xcode26、`TARGETED_DEVICE_FAMILY=1,2`，明确 `CODE_SIGNING_ALLOWED/REQUIRED=NO`，输出未签IPA。历史存在1.0.10–1.0.15安装包，1.0.15 Windows安装器未签名。
- ROG 本机已安装MSVC与NSIS现有 Tauri Cache 工具；Android HOME指向不存在的SDK，无本地 Gradle wrapper/命令、Android Rust target/SDK/ADB/模拟器；无Mac/Xcode。只用E:做新增构建和临时数据，不复制个人密钥、使用已有签名私钥或改账号。
- 现有 `scripts/package-windows-installer.ps1` 会清理固定版本 staging 与 dist 内容，安装时 taskkill 旧应用、更新HKCU/快捷方式/缓存；真实用户PC不直接执行安装或卸载。新候选包只能在明确E:隔离目录准备、验证SHA、结构与编译。真安装需隔离Windows VM/测试账号或用户专门许可。
- GitHub仓库是public。后续用户已明确授权指定构建分支与仅安装包 artifact 的公开云构建，由唯一构建分支负责组执行；测试组不自行提交/push，也不发布Release。授权范围不包括用户数据/秘密/签名材料或其他上传。签名使用用户管理的适当证书/设备配置，不分享秘密；成功云编译也不是实际设备运行验收。

实际每个运行报告按可证实的通过/失败/跳过列出，保留全部失败与明确边界，不承诺零漏洞。
