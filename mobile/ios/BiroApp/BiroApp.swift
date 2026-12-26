import SwiftUI
import UIKit
import AVFoundation
import BiroMobileFFI

final class BiroOrientationManager {
    static let shared = BiroOrientationManager()
    var orientationMask: UIInterfaceOrientationMask = UIDevice.current.userInterfaceIdiom == .pad ? .all : .portrait

    func apply(mode: String) {
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let activeScene = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
            ?? UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first

        if mode == "lock" {
            let current = activeScene?.interfaceOrientation ?? .portrait
            switch current {
            case .portrait:
                orientationMask = .portrait
            case .portraitUpsideDown:
                orientationMask = .portraitUpsideDown
            case .landscapeLeft:
                orientationMask = .landscapeLeft
            case .landscapeRight:
                orientationMask = .landscapeRight
            default:
                orientationMask = isPad ? .all : .allButUpsideDown
            }
        } else if isPad {
            orientationMask = .all
        } else {
            switch mode {
            case "landscape":
                orientationMask = .landscape
            case "portrait":
                orientationMask = .portrait
            case "auto":
                orientationMask = .allButUpsideDown
            default:
                orientationMask = .allButUpsideDown
            }
        }

        if let scene = activeScene {
            let prefs = UIWindowScene.GeometryPreferences.iOS(interfaceOrientations: orientationMask)
            scene.requestGeometryUpdate(prefs) { _ in }
            for window in scene.windows {
                window.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations()
            }
        }
    }
}

final class BiroAppDelegate: NSObject, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        // Required by iOS/iPadOS AVFoundation for WKWebView Picture-in-Picture & AirPlay background playback
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .moviePlayback, options: [])
            try session.setActive(true)
        } catch {
            // Non-fatal
        }
        return true
    }

    func application(
        _ application: UIApplication,
        supportedInterfaceOrientationsFor window: UIWindow?
    ) -> UIInterfaceOrientationMask {
        BiroOrientationManager.shared.orientationMask
    }
}

@main
struct BiroApp: App {
    @UIApplicationDelegateAdaptor(BiroAppDelegate.self) var appDelegate
    @StateObject private var bridgeState = BiroWebBridgeState()

    var body: some Scene {
        WindowGroup {
            BiroRootView(bridgeState: bridgeState)
                .preferredColorScheme(bridgeState.isDarkTheme ? .dark : .light)
        }
    }
}

struct BiroRootView: View {
    @ObservedObject var bridgeState: BiroWebBridgeState
    private let isIpad = UIDevice.current.userInterfaceIdiom == .pad

    private var isLiquidGlassOS: Bool {
        ProcessInfo.processInfo.operatingSystemVersion.majorVersion >= 26
    }

    private var showNativeTabBar: Bool {
        !isIpad && !bridgeState.playerOpen && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeSearchBtn: Bool {
        isLiquidGlassOS && !isIpad && !bridgeState.playerOpen && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeIpadNav: Bool {
        isLiquidGlassOS && isIpad && !bridgeState.playerOpen && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeDetailBack: Bool {
        isLiquidGlassOS && bridgeState.detailOpen && !bridgeState.playerOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            (bridgeState.isDarkTheme
                ? Color(red: 0.02, green: 0.024, blue: 0.032)
                : Color(red: 0.96, green: 0.96, blue: 0.97))
                .ignoresSafeArea()

            if let url = bridgeState.serverUrl {
                if isLiquidGlassOS && !isIpad {
                    // Authentic Apple iOS 26+ UITabBarController Liquid Glass floating capsule
                    BiroNativeLiquidTabShell(
                        url: url,
                        isIpad: false,
                        bridgeState: bridgeState,
                        showTabBar: showNativeTabBar
                    )
                    .ignoresSafeArea()
                } else {
                    BiroWebView(url: url, isIpad: isIpad, bridgeState: bridgeState)
                        .ignoresSafeArea()
                }
            } else if let err = bridgeState.startupError {
                VStack(spacing: 14) {
                    Text("Biro 核心服务启动失败")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(.white)
                    Text(err)
                        .font(.system(size: 13))
                        .foregroundStyle(.white.opacity(0.72))
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 28)
                    Button("重试启动") {
                        bootEmbeddedServer()
                    }
                    .padding(.horizontal, 20)
                    .padding(.vertical, 10)
                    .background(Color.white, in: Capsule())
                    .foregroundStyle(.black)
                }
            } else {
                VStack(spacing: 14) {
                    ProgressView()
                        .tint(.white)
                    Text("正在启动 Biro 影院核心…")
                        .font(.system(size: 13.5, weight: .medium))
                        .foregroundStyle(.white.opacity(0.78))
                }
            }

            // Native iOS / iPadOS 26+ (incl. iOS 27) Liquid Glass Circular Back Button on Detail screen
            if bridgeState.serverUrl != nil && showNativeDetailBack {
                VStack {
                    HStack {
                        BiroGlassBackCircleButton(isDark: bridgeState.isDarkTheme) {
                            bridgeState.webView?.evaluateJavaScript("window.__biroGoBack && window.__biroGoBack();", completionHandler: nil)
                        }
                        .padding(.leading, isIpad ? 22 : 14)
                        .padding(.top, isIpad ? 12 : 8)
                        Spacer()
                    }
                    Spacer()
                }
                .transition(.scale(scale: 0.85).combined(with: .opacity))
            }

            // Native iOS 26 / 27+ Liquid Glass Circular Search Button on iPhone top-right
            if bridgeState.serverUrl != nil && showNativeSearchBtn {
                VStack {
                    HStack {
                        Spacer()
                        BiroGlassSearchCircleButton(isDark: bridgeState.isDarkTheme) {
                            bridgeState.openSearch()
                        }
                        .padding(.trailing, 14)
                        .padding(.top, 8)
                    }
                    Spacer()
                }
                .transition(.scale(scale: 0.85).combined(with: .opacity))
            }

            // Native iPadOS 26 / 27+ Liquid Glass Centered Top Navigation Pill (PC-parity iPad navigation)
            if bridgeState.serverUrl != nil && showNativeIpadNav {
                VStack {
                    BiroIpadLiquidGlassNavPill(
                        activeView: bridgeState.activeView,
                        isDark: bridgeState.isDarkTheme
                    ) { targetView in
                        bridgeState.navigateTo(targetView)
                    }
                    .padding(.top, 8)
                    Spacer()
                }
                .transition(.move(edge: .top).combined(with: .opacity))
            }

            // iOS 16–18 continuous linear-drag fallback tab bar (iOS 26+ uses native UITabBarController above)
            if bridgeState.serverUrl != nil && !isLiquidGlassOS && showNativeTabBar {
                BiroLiquidGlassTabBar(
                    activeTab: bridgeState.activeTab,
                    isDark: bridgeState.isDarkTheme
                ) { targetTab in
                    bridgeState.navigateTo(targetTab)
                }
                .padding(.bottom, 6)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .statusBarHidden(bridgeState.playerOpen)
        .biroPersistentSystemOverlaysHidden(bridgeState.playerOpen)
        .animation(.spring(response: 0.30, dampingFraction: 0.82), value: showNativeTabBar)
        .animation(.spring(response: 0.28, dampingFraction: 0.82), value: showNativeSearchBtn)
        .animation(.spring(response: 0.30, dampingFraction: 0.82), value: showNativeIpadNav)
        .animation(.spring(response: 0.28, dampingFraction: 0.82), value: showNativeDetailBack)
        .onAppear {
            if bridgeState.serverUrl == nil {
                bootEmbeddedServer()
            }
        }
    }

    private func bootEmbeddedServer() {
        bridgeState.startupError = nil
        DispatchQueue.global(qos: .userInitiated).async {
            let fm = FileManager.default
            let baseDir = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                ?? fm.urls(for: .cachesDirectory, in: .userDomainMask).first
            guard let rootDir = baseDir else {
                DispatchQueue.main.async { bridgeState.startupError = "无法访问应用数据目录" }
                return
            }
            let dataDir = rootDir.appendingPathComponent("Biro", isDirectory: true)
            do {
                try fm.createDirectory(at: dataDir, withIntermediateDirectories: true)
            } catch {
                DispatchQueue.main.async { bridgeState.startupError = "数据目录创建失败: \(error.localizedDescription)" }
                return
            }

            guard let webRoot = Bundle.main.url(forResource: "web", withExtension: nil) else {
                DispatchQueue.main.async { bridgeState.startupError = "缺少内置前端资源包 (web)" }
                return
            }

            // Sync bundled GLSL shaders into dataDir/shaders if present
            if let shadersSrc = Bundle.main.url(forResource: "shaders", withExtension: nil) {
                let shadersDst = dataDir.appendingPathComponent("shaders", isDirectory: true)
                try? fm.createDirectory(at: shadersDst, withIntermediateDirectories: true)
                if let files = try? fm.contentsOfDirectory(at: shadersSrc, includingPropertiesForKeys: nil) {
                    for f in files where f.pathExtension == "glsl" {
                        let dst = shadersDst.appendingPathComponent(f.lastPathComponent)
                        try? fm.removeItem(at: dst)
                        try? fm.copyItem(at: f, to: dst)
                    }
                }
            }

            let devName = isIpad ? "Biro-iPadOS" : "Biro-iOS"
            let port = dataDir.path.withCString { dPtr in
                webRoot.path.withCString { wPtr in
                    devName.withCString { nPtr in
                        biro_mobile_start_server(dPtr, wPtr, 18789, nPtr)
                    }
                }
            }

            var detailErr = ""
            if port == 0, let errPtr = biro_mobile_last_error() {
                detailErr = String(cString: errPtr).trimmingCharacters(in: .whitespacesAndNewlines)
            }

            DispatchQueue.main.async {
                if port > 0, let url = URL(string: "http://127.0.0.1:\(port)/") {
                    bridgeState.serverUrl = url
                } else {
                    bridgeState.startupError = detailErr.isEmpty
                        ? "本地回环核心端口绑定失败"
                        : "核心启动异常: \(detailErr)"
                }
            }
        }
    }
}

private extension View {
    @ViewBuilder
    func biroPersistentSystemOverlaysHidden(_ hidden: Bool) -> some View {
        #if compiler(>=5.9)
        if #available(iOS 16.0, *) {
            self.persistentSystemOverlays(hidden ? .hidden : .automatic)
        } else {
            self
        }
        #else
        self
        #endif
    }
}
