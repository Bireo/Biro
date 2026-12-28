# Biro 本地播放器回归与 A/B 基准

用相同的自制静音 H.264 视频，在同一个无头浏览器内比较一个已提交、可信的 Git 版本和本地工作树。源码在运行开始时读取并冻结为两份字节快照，交替 A/B、B/A 顺序，每次播放使用新页面。不会切换分支、改写播放器或访问真实媒体库。所有 HTTP 服务只监听 127.0.0.1。

## 运行

从仓库根目录使用 Python 3.10+、Git、FFmpeg/ffprobe（带 libx264）和已安装的 Playwright Python 包及浏览器。默认使用已安装的 Edge 稳定版；可选 `--browser chrome` 或 `--browser chromium`。后者需要本机已装 Playwright Chromium。工具不会自动下载任何依赖。

~~~powershell
# 20 次配对。默认写入与仓库同盘的独立验证区中唯一 JSON 文件，并打印路径。
python scripts/biro_benchmark/run.py --baseline 5f2679e --runs 20

# 可指定不存在的文件名；不会覆盖旧报告。
python scripts/biro_benchmark/run.py --baseline 5f2679e --runs 3 --out my-new-biro-run.json

# 不启动浏览器，验证本地 HTTP fixture 合约；这不是播放器测量。
python scripts/biro_benchmark/run.py --fixture-only

# 对新编译的本地服务验证 Range 与 ETag/version 切换，真实路由，临时空数据目录。
python scripts/biro_benchmark/run.py --fixture-only --server C:\path\to\cinema-server.exe
~~~

## 观测边界和验收

- FFmpeg 生成 320×180、24 fps、1.5 s、无音频的 36 帧短片，ffprobe 检查源 PTS。真实 Biro WebCodecs 模块调用浏览器 VideoDecoder 和 Canvas2D；记录传入 drawImage 的 VideoFrame 时间戳。`canvas_first_draw_ms` 是 load 至首个实际帧绘制调用完成的时间，不是用户看到第一帧的物理屏幕时延。
- `drain` 检查产品第一次发出 ended 时最后提交的帧是否为源末帧；保留该时刻的绘制数、末帧时间戳和状态。`seek` 首帧后的跳转目标是 0.750 s，检查 seek 后第一帧时间戳偏差不超过一帧；`seek_first_draw_ms` 从发起 seek 至真实首个新绘制调用完成。
- 独立原生 `<video>` 对照使用 `requestVideoFrameCallback` 与 `getVideoPlaybackQuality`，记录 compositor 回调、presentedFrames 与 droppedVideoFrames。它不是 Biro A/B 的分子或分母，也不能证明物理显示器已扫描输出。
- JSON 包含原始各轮、失败、最近秩 P50/P95、样本数、Git commit 与两份模块 SHA-256、FFmpeg/浏览器/CPU 版本及 fixture 哈希；Windows 额外记录整机平均 CPU 忙碌率，浏览器报告 WebGL 实现（如可用）。这些不能识别视频硬解、超分后端、瞬时争用或独显功耗。无正确样本不填延迟，绝不能拿提前错误结束与正确播放作耗时对比。
- 仅提供 `--server` 时才测试产品代理：新进程使用隔离数据库和本地模拟上游，上游替换相同长度的 20 MiB 资源后，未预取的新范围必须返回带准确范围的新内容或明确拒绝过期资源。正式产品默认不对回环上游启用多线程分块缓存，所以报告额外记录 initial_prefetch_header 与实际路由；回环代理通过不代表版本缓存路径已覆盖。后者由 Rust 的媒体预取单测配合受控上游验证。单独的 fixture 合约通过不代表产品代理通过。SHA-256 将结果对应到实际二进制，而非只对应工作树文件。
- 返回码 0 表示本次运行的工作树合约通过（基线缺陷仍如实记录）；1 表示功能失败。原生 HTML 视频回调不可用会单独标记。依赖/启动失败会报错。历史 commit 不含所需模块时请选本仓库的有效基线。

另可运行独立窗口实际入口冒烟：

~~~powershell
python scripts/biro_benchmark/ui_smoke.py C:\path\to\cinema-server.exe --out ui-smoke-new.json
~~~

它用新服务、新 Edge/Chrome 配置访问 `/?mode=player`，确认产品脚本导入、播放器/画布挂载、重复激活静音键可切换并还原真实 HTMLMediaElement 状态；拦截非允许的请求。测试不播放用户内容，不证明音响真的输出或物理屏幕呈现。

## 存储位置、GPU 与离线依赖

Windows 默认将本工具新增的临时目录、浏览器测试配置、Cargo 缓存、编译目录与运行日志放在 **项目所在卷** 的 `\Biro-Verification\cinema` 下（Windows 自动按项目所在卷定位为 `<project-volume>:\Biro-Verification\cinema`）。不修改系统环境变量。可通过 `BIRO_BENCH_ROOT` 选择同一卷、仓库外的新位置。同卷之外的 Cargo target 将被拒绝。浏览器和编译器使用已安装的程序，只将本次运行的新工作数据存至验证区。推荐 Python 3.11+，因为离线依赖准备使用标准库 tomllib。

~~~powershell
# 仅从本机已有官方 Cargo 缓存复制 Cargo.lock 里的公有包和索引至验证卷；不下载、复制账号或个人配置。
python scripts/biro_benchmark/prepare_offline_cargo.py

# 用真实 WebGL2 绘制自制视频并读回输出像素，测 FSR、24→约60 提交、停止与上下文丢失。
# --neural 还要求设备实际执行 Anime4K Restore-CNN(S)，不接受空间缩放冒充 CNN。
python scripts/biro_benchmark/gpu_smoke.py --neural --purify --out gpu-new.json
~~~

`--purify` 使用程序自制蓝底、红标、白字幕，不触碰真实影片。预先要求手动授权 ROI 内的中心色相对纯色参考底的 L1 误差至少减半，字幕和框外附近保持不变；不是任意水印的恢复率。独立 `api_contract.py`、`dav_episode.py` 可传入新 server 路径，分别检验真实 HTTP 和三台隔离设备/模拟 WebDAV；完整门禁包含它们。`--full` 在 ROG 还要求实际 CNN 与手动 ROI，未支持硬件不当成测过。

GPU 冒烟记录实际颜色、合成帧、源帧、GPU timer/query 是否有效；读回对耗时有干扰。它不是质量分数、端到端 FPS、物理显示、HDR 检测或正式性能对照。离线编译仍需已有工具链、Windows SDK 和全部锁定依赖；不运行安装器。

## 集成门禁

~~~powershell
# 快检：工作树空白、fixture、显式白名单内的 Node 专项测试。
python scripts/biro_benchmark/verify.py

# 完整：另跑 Rust workspace tests、编译本地服务、真实 API/WebDAV/窗口回归。
# 先停下源码编辑，在空闲时执行。--target 可复用仓库外可信的 Cargo 缓存。
python scripts/biro_benchmark/verify.py --full --jobs 4 --out integrated-new.json
~~~

前后源码指纹不同会标为不稳定并返回非零；即使测试全绿也不要当作最终放行。输出包含每步返回码、时长、Rust 用例计数，详细日志在单独的验证区临时目录。完整模式默认离线，只从预装工具及 Cargo 缓存取依赖；不复用个人播放器数据、不改项目或发布。

## 解释结果

这是小型片段、暖浏览器、回环网络上的回归与定位工具，不是启动整个应用，也不覆盖 4K/HDR、HLS、GPU 超分/真实插帧、音画同步、外部播放器、移动端或实体显示器。运行中共享电脑负载未固定；初次试跑只用于复现和验证。端到端性能放行请另用相同电源/GPU 驱动固定的空闲设备、实际渲染后端和授权测试素材，独立测量端到端首帧、音画漂移、帧时间、真实输出和资源占用。不能据此宣称整机性能翻倍。

历史结果保存在 `evidence/`；看源文件 SHA、二进制 SHA 和样本数再对比。若继续改代码，重新运行并保存新的文件名，不覆盖上轮结果。

## AI 短剧 + 搜索联想完整应用门禁

~~~powershell
python scripts/biro_benchmark/ai_search_real.py <build-drive>:\path\cinema-server.exe --out ai-real-new.json
python scripts/biro_benchmark/ai_grant_test.py <build-drive>:\path\cinema-server.exe --out ai-grant-new.json
~~~

它们使用真实新 CinemaServer、明确自制 MacCMS 风格来源、独立临时数据库和真实 Edge；启动时程序既有发现页对公开目录的外发尝试由本地拒绝代理承接，不向远端转发，验证联想期间该代理和模拟来源的新增请求均为零。合成卡片的标题仅为排名测试用文字，媒体是 FFmpeg 自制静音测试图，非对应影视内容。运行时不加入用户账户或使用个人媒体。真实网页测试覆盖桌面深色 + Android UA 390px 浅色、分类分页、IME DOM 事件、首字→完整标题、延迟旧真实响应、键盘和 Escape、精确详情/收藏/续看入口；不把 DOM 模拟 IME 当物理系统输入法验证。真实公开目录模式应另行获得授权并使用独立预览DB；不把合成范围的成功当合法真实片源已有或可播放。