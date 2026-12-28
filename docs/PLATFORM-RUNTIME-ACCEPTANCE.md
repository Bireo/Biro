# 平台信号和画中画验收

客户端通过 `apps/cinema_web/platform-runtime.js` 的 `getPlatformRuntime()` 读取不可变快照，用 `subscribePlatformRuntime(listener)` 监听变化；退订不会切换播放器或改变媒体状态。没有 API 证据时使用 `null` / `unknown`，不能以 UA、系统最高刷新率或插帧目标冒充实际显示刷新率。

| 来源 | 能力与边界 |
|---|---|
| Android API 26+ | 活动的前台、过渡、后台状态；Activity 实际系统 PiP 状态；Display 的当前刷新率/物理模式和最高可选刷新率；PowerManager 省电状态。API 29+ 增加热状态。PiP 请求接受不等于系统已进入。旧版不猜测温度。 |
| iOS/iPadOS | 使用连接窗口场景的激活状态及 UIScreen 原生像素与最大刷新率，不将 maximumFramesPerSecond 当作实时刷新率；ProcessInfo 省电/热状态；AVKit 的真实 PiP 回调。原视频暂停时不会主动播放。 |
| Windows | 对当前窗口所在的显示器调用 EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS)，读当前模式整数 Hz（非实时呈现 FPS，不保证可变刷新率瞬时值）。GetSystemPowerStatus 的省电标志；原生窗口隐藏、最小化及还原；应用自有置顶小窗，不是系统媒体 PiP。温控与最高刷新率未探测。可见时最多每分钟例行检查一次供电，跨屏、切小窗、可见性变化另行刷新。 |
| 普通浏览器 | document.visibilityState、浏览器实际 HTML 视频 PiP 能力/状态。硬件温控、电源和面板刷新率不推断。 |

## 无账号的验证

1. 仓库根运行 `node --test scripts/test_platform_runtime.mjs`。用合成事件测试未知值、去重、后台状态、PiP 确认、热状态阈值及桌面请求合并、定时器清理。不是设备验收。
2. Windows 源码检查：`cargo check --locked --offline -p cinema-desktop`。开发机运行后，使用自制无声视频，依次将播放器跨屏、最小化、还原、切换置顶小窗并关闭。在 WebView 调试器查看 `window.BiroPlatformRuntime.getSnapshot()`，对比系统高级显示设置；省电开关允许至多 1 分钟更新。不要更改全局电源设置来自动做这个测试。
3. Android：依仓库 `.github/workflows/build-ios-ipa.yml` 的 Android 准备步骤生成 JNI 库并复制网页/着色器；在具备 compileSdk 35、Java 17、Gradle 8.11.1 的机器于 `mobile/android` 执行 `gradle :app:compileDebugKotlin :app:assembleDebug --no-daemon`。实机测试播放/暂停后分别回桌面，只有播放时应自动 PiP；仅系统回调确认遮罩；返回后保持时间轴。切电池省电模式、旋转、切支持的显示刷新率，核对快照。缺少 PiP 特性的设备须返回不可用。
4. iOS/iPadOS：在有 Xcode 26+、XcodeGen 和 aarch64-apple-ios Rust 库的 Mac，按同一 workflow 准备资源，进入 `mobile/ios` 运行 `xcodegen generate`，再运行 `xcodebuild -project Biro.xcodeproj -scheme Biro -sdk iphoneos -configuration Release CODE_SIGNING_ALLOWED=NO build`。设备用自制本地 HTTP 视频，记录 30 秒处暂停/播放，再申请 PiP，分别测试成功、无效视频/超时、取消及退出。失败必须保留原位置和播放意图；成功须有系统 PiP 再显示覆盖层；后台/前台和省电模式切换后快照更新，iOS 当前刷新率保持未知。不要靠人为过热设备来制造热事件。
5. 设备端同时开启超分/补帧时，另测实际呈现、掉帧、音画同步、功耗；平台信号、合成测试和标称刷新率不是吞吐量提升或真机流畅度的证明。正常 WebView/AVPlayer 仍管理音频焦点；此桥不会在应用恢复前台时强制播放。

## 对照资料

- [Android PowerManager](https://developer.android.com/reference/android/os/PowerManager)、[Android PiP](https://developer.android.com/develop/ui/views/picture-in-picture)。
- [Apple ProcessInfo 热状态变更通知](https://developer.apple.com/documentation/foundation/processinfo/thermalstatedidchangenotification)、[UIScreen maximumFramesPerSecond](https://developer.apple.com/documentation/uikit/uiscreen/maximumframespersecond)、[AVAudioSession 中断](https://developer.apple.com/documentation/avfaudio/handling-audio-interruptions)。
- [Windows EnumDisplaySettingsW](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-enumdisplaysettingsw)、[SYSTEM_POWER_STATUS](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-system_power_status)。
