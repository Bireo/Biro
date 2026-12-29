import SwiftUI
import Combine
import UIKit
import AVFoundation
import BiroMobileFFI

final class BiroOrientationManager {
    static let shared = BiroOrientationManager()
    var orientationMask: UIInterfaceOrientationMask = UIDevice.current.userInterfaceIdiom == .pad ? .all : .portrait

    func apply(mode: String) {
        // Only explicit presentation intents (or the trusted recovery path)
        // affect app orientation. Input/HUD locking never changes system policy.
        guard ["landscape", "portrait", "auto"].contains(mode) else { return }
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let next: UIInterfaceOrientationMask
        if isPad {
            // iPad multitasking and physical rotation retain normal all-orientation policy.
            next = .all
        } else {
            switch mode {
            case "landscape": next = .landscape
            case "portrait": next = .portrait
            default: next = .allButUpsideDown
            }
        }
        let scene = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        let previous = orientationMask
        orientationMask = next
        guard let scene = scene else { return }
        let current: UIInterfaceOrientationMask
        switch scene.interfaceOrientation {
        case .portrait: current = .portrait
        case .portraitUpsideDown: current = .portraitUpsideDown
        case .landscapeLeft: current = .landscapeLeft
        case .landscapeRight: current = .landscapeRight
        default: current = []
        }
        // Repeating the current already-compatible mask must not trigger
        // another geometry/layout animation. A real mismatched explicit tap may retry.
        guard next != previous || !next.contains(current) || current.isEmpty else { return }
        let prefs = UIWindowScene.GeometryPreferences.iOS(interfaceOrientations: next)
        scene.requestGeometryUpdate(prefs) { _ in }
        for window in scene.windows {
            window.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations()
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
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var keyboardVisible = false

    private var isLiquidGlassOS: Bool {
        BiroLiquidGlassCapabilities.systemGlassAvailable
    }

    private var showNativeTabBar: Bool {
        bridgeState.pageLoadStatus == .ready && !isIpad && !bridgeState.playerOpen && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeSearchBtn: Bool {
        bridgeState.pageLoadStatus == .ready && isLiquidGlassOS && !isIpad && !bridgeState.playerOpen && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeIpadNav: Bool {
        bridgeState.pageLoadStatus == .ready && isIpad && !keyboardVisible && !bridgeState.playerOpen && !bridgeState.pipActive && !bridgeState.detailOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    private var showNativeDetailBack: Bool {
        bridgeState.pageLoadStatus == .ready && isLiquidGlassOS && bridgeState.detailOpen && !bridgeState.playerOpen && !bridgeState.searchOpen && !bridgeState.modalOpen
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            (bridgeState.isDarkTheme
                ? Color(red: 0.02, green: 0.024, blue: 0.032)
                : Color(red: 0.96, green: 0.96, blue: 0.97))
                .ignoresSafeArea()

            if let url = bridgeState.serverUrl {
                // Keep one persistent web view on all iPhone generations. UITabBarController
                // moves a sixth top-level destination into More; the existing SwiftUI glass
                // capsule exposes all six directly (using the system glassEffect on iOS 26+).
                BiroWebView(url: url, isIpad: isIpad, bridgeState: bridgeState)
                    .ignoresSafeArea()
                // This blocking native overlay exists only before a usable DOM or after renderer loss.
                // Catalog, navigation and playback loading never rebuild WKWebView or add another spinner.
                if bridgeState.pageLoadStatus != .ready {
                    VStack(spacing: 14) {
                        if bridgeState.pageLoadStatus == .failed {
                            Image(systemName: "exclamationmark.circle")
                                .font(.system(size: 32, weight: .medium))
                            Text(bridgeState.pageLoadMessage ?? "页面暂时不可用。")
                                .multilineTextAlignment(.center)
                            Button("重新打开页面") { bridgeState.retryPage?() }
                                .buttonStyle(.borderedProminent)
                                .accessibilityIdentifier("biro.web.recovery.retry")
                        } else {
                            ProgressView()
                            Text(bridgeState.pageLoadStatus == .recovering ? "正在恢复 Biro 页面…" : "正在加载 Biro 页面…")
                                .font(.system(size: 14, weight: .medium))
                        }
                    }
                    .foregroundStyle(bridgeState.isDarkTheme ? Color.white : Color.black)
                    .padding(28)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(bridgeState.isDarkTheme ? Color(red: 0.02, green: 0.024, blue: 0.032) : Color(red: 0.96, green: 0.96, blue: 0.97))
                    .ignoresSafeArea()
                    .accessibilityIdentifier("biro.web.recovery.overlay")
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

            ZStack(alignment: .bottom) {
                // Six first-level destinations remain visible; never hide AI shorts in More.
                if bridgeState.serverUrl != nil && showNativeTabBar {
                    BiroLiquidGlassTabBar(
                        activeTab: bridgeState.activeTab,
                        isDark: bridgeState.isDarkTheme
                    ) { targetTab in
                        bridgeState.navigateTo(targetTab)
                    }
                    .padding(.bottom, 6)
                    .transition(reduceMotion ? .identity : .move(edge: .bottom).combined(with: .opacity))
                }
                if bridgeState.serverUrl != nil && showNativeIpadNav {
                    BiroIpadBottomGlassDock(
                        activeView: bridgeState.activeView,
                        isDark: bridgeState.isDarkTheme
                    ) { targetView in
                        bridgeState.navigateTo(targetView)
                    }
                    // This child respects the SwiftUI bottom safe area (Home
                    // indicator); only the persistent web content ignores it.
                    .padding(.bottom, 6)
                    .transition(reduceMotion ? .identity : .move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(reduceMotion ? nil : .spring(response: 0.26, dampingFraction: 0.88), value: showNativeTabBar)
            .animation(reduceMotion ? nil : .spring(response: 0.26, dampingFraction: 0.88), value: showNativeIpadNav)
        }
        // Tight safe-area overlays for native iOS / iPadOS 26+ floating glass controls (never block touches elsewhere)
        .overlay(alignment: .topLeading) {
            if bridgeState.serverUrl != nil && showNativeDetailBack {
                BiroGlassBackCircleButton(isDark: bridgeState.isDarkTheme) {
                    bridgeState.goBack()
                }
                .padding(.leading, isIpad ? 22 : 14)
                .padding(.top, isIpad ? 12 : 8)
                .transition(.scale(scale: 0.85).combined(with: .opacity))
            }
        }
        .overlay(alignment: .topTrailing) {
            if bridgeState.serverUrl != nil && showNativeSearchBtn {
                BiroGlassSearchCircleButton(isDark: bridgeState.isDarkTheme) {
                    bridgeState.openSearch()
                }
                .padding(.trailing, 14)
                .padding(.top, 8)
                .transition(.scale(scale: 0.85).combined(with: .opacity))
            }
        }
        .statusBarHidden(bridgeState.playerOpen)
        .biroPersistentSystemOverlaysHidden(bridgeState.playerOpen)
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            if !keyboardVisible { keyboardVisible = true }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            if keyboardVisible { keyboardVisible = false }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in
            keyboardVisible = false
        }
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
