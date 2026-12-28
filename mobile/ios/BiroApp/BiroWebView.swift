import SwiftUI
import UIKit
import WebKit

final class BiroWebBridgeState: ObservableObject {
    @Published var activeTab: String = "home"
    @Published var activeView: String = "home"
    @Published var isDarkTheme: Bool = true
    @Published var playerOpen: Bool = false
    @Published var searchOpen: Bool = false
    @Published var detailOpen: Bool = false
    @Published var modalOpen: Bool = false
    @Published var serverUrl: URL? = nil
    @Published var startupError: String? = nil

    weak var webView: WKWebView?

    func navigateTo(_ tab: String) {
        activeTab = tab
        activeView = tab
        let escaped = tab.replacingOccurrences(of: "'", with: "")
        webView?.evaluateJavaScript("window.__biroNavigate && window.__biroNavigate('\(escaped)');", completionHandler: nil)
    }

    func openSearch() {
        webView?.evaluateJavaScript("window.__biroOpenSearch && window.__biroOpenSearch();", completionHandler: nil)
    }
}

struct BiroWebView: UIViewRepresentable {
    let url: URL
    let isIpad: Bool
    @ObservedObject var bridgeState: BiroWebBridgeState

    func makeCoordinator() -> BiroWebCoordinator {
        BiroWebCoordinator(bridgeState: bridgeState)
    }

    func makeUIView(context: Context) -> WKWebView {
        BiroWebViewFactory.createWebView(
            url: url,
            isIpad: isIpad,
            bridgeState: bridgeState,
            coordinator: context.coordinator
        )
    }

    static func dismantleUIView(_ uiView: WKWebView, coordinator: BiroWebCoordinator) {
        coordinator.detachPlatformSignals()
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {
        let bg = bridgeState.isDarkTheme
            ? UIColor(red: 0.02, green: 0.024, blue: 0.032, alpha: 1.0)
            : UIColor(red: 0.96, green: 0.96, blue: 0.97, alpha: 1.0)
        uiView.backgroundColor = bg
        uiView.scrollView.backgroundColor = bg
        context.coordinator.refreshPlatformSignals()
    }
}

enum BiroWebViewFactory {
    static func createWebView(
        url: URL,
        isIpad: Bool,
        bridgeState: BiroWebBridgeState,
        coordinator: BiroWebCoordinator
    ) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        config.allowsPictureInPictureMediaPlayback = true
        config.allowsAirPlayForMediaPlayback = true

        let osMajor = ProcessInfo.processInfo.operatingSystemVersion.majorVersion
        let liquidGlass = BiroLiquidGlassCapabilities.systemGlassAvailable
        let platformName = isIpad ? "ipados" : "ios"
        let nativeTabBar = !isIpad
        let nativeIpadNav = liquidGlass && isIpad
        let nativeDetailBack = liquidGlass
        let nativeSearchBtn = liquidGlass && !isIpad
        let nativePipSupported = BiroNativePipManager.shared.isSupported

        let initScript = """
        (function() {
          const pendingOcr = new Map();
          let ocrSeq = 1;
          window.__biroNativeOcrResolve = function(id, lines) {
            const cb = pendingOcr.get(id);
            if (cb) {
              pendingOcr.delete(id);
              cb(Array.isArray(lines) ? lines : []);
            }
          };
          window.__BIRO_NATIVE__ = {
            platform: '\(platformName)',
            isIpad: \(isIpad ? "true" : "false"),
            iosVersion: \(osMajor),
            liquidGlass: \(liquidGlass ? "true" : "false"),
            nativeTabBar: \(nativeTabBar ? "true" : "false"),
            nativeIpadNav: \(nativeIpadNav ? "true" : "false"),
            nativeDetailBack: \(nativeDetailBack ? "true" : "false"),
            nativeSearchBtn: \(nativeSearchBtn ? "true" : "false"),
            iosNativePip: \(nativePipSupported ? "true" : "false"),
            ocrEngine: 'apple-vision-ane',
            syncState: function(payload) {
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({ type: 'state', payload: payload || {} });
              } catch (e) {}
            },
            haptic: function(style) {
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({ type: 'haptic', style: style || 'light' });
              } catch (e) {}
            },
            setOrientation: function(mode) {
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({ type: 'orientation', mode: mode || 'auto' });
              } catch (e) {}
            },
            openExternalUrl: function(url) {
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({ type: 'openUrl', url: String(url || '') });
              } catch (e) {}
            },
            enterIosPip: function(streamUrl, startSec, rate, wasPlaying) {
              if (!streamUrl) return false;
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({
                  type: 'enterPip',
                  url: String(streamUrl),
                  startSec: Number(startSec || 0),
                  rate: Number(rate || 1),
                  wasPlaying: wasPlaying === true
                });
                return true;
              } catch (e) {
                return false;
              }
            },
            stopIosPip: function() {
              try {
                window.webkit.messageHandlers.biroBridge.postMessage({ type: 'stopPip' });
              } catch (e) {}
            },
            ocrProbe: function(imageB64, crop) {
              return new Promise(function(resolve) {
                const id = ocrSeq++;
                pendingOcr.set(id, resolve);
                setTimeout(function() {
                  if (pendingOcr.has(id)) {
                    pendingOcr.delete(id);
                    resolve([]);
                  }
                }, 4000);
                try {
                  window.webkit.messageHandlers.biroBridge.postMessage({
                    type: 'ocr',
                    id: id,
                    imageB64: imageB64,
                    crop: crop || null
                  });
                } catch (e) {
                  pendingOcr.delete(id);
                  resolve([]);
                }
              });
            }
          };
        })();
        """

        let userScript = WKUserScript(source: initScript, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(userScript)
        config.userContentController.add(coordinator, name: "biroBridge")

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = UIColor(red: 0.02, green: 0.024, blue: 0.032, alpha: 1.0)
        webView.scrollView.backgroundColor = webView.backgroundColor
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.bounces = true
        webView.scrollView.showsVerticalScrollIndicator = false
        webView.scrollView.showsHorizontalScrollIndicator = false
        webView.allowsBackForwardNavigationGestures = false
        webView.navigationDelegate = coordinator

        let edgeBack = UIScreenEdgePanGestureRecognizer(
            target: coordinator,
            action: #selector(BiroWebCoordinator.handleLeftEdgeBack(_:))
        )
        edgeBack.edges = .left
        edgeBack.delegate = coordinator
        webView.addGestureRecognizer(edgeBack)

        bridgeState.webView = webView
        coordinator.attachPlatformSignals(webView: webView, origin: url)
        webView.load(URLRequest(url: url))
        return webView
    }
}

final class BiroWebCoordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate, UIGestureRecognizerDelegate {
    let bridgeState: BiroWebBridgeState

    init(bridgeState: BiroWebBridgeState) {
        self.bridgeState = bridgeState
    }

    private var backendOrigin: URL?
    private weak var attachedWebView: WKWebView?
    private var pipRequest: UUID?
    private var platformObservers: [NSObjectProtocol] = []
    private var lastPayload: Data?

    func attachPlatformSignals(webView: WKWebView, origin: URL) {
        detachPlatformSignals()
        attachedWebView = webView
        backendOrigin = origin
        let events: [Notification.Name] = [
            UIApplication.didBecomeActiveNotification, UIApplication.willResignActiveNotification,
            UIApplication.didEnterBackgroundNotification, UIApplication.willEnterForegroundNotification,
            .NSProcessInfoPowerStateDidChange, ProcessInfo.thermalStateDidChangeNotification,
            UIScreen.modeDidChangeNotification, UIScreen.didConnectNotification, UIScreen.didDisconnectNotification,
            UIWindow.didBecomeKeyNotification, UIScene.didActivateNotification, UIScene.willDeactivateNotification
        ]
        for name in events {
            platformObservers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                DispatchQueue.main.async { self?.publishPlatformSnapshot() }
            })
        }
    }

    func detachPlatformSignals() {
        cancelPipForPage()
        if let current = attachedWebView {
            current.configuration.userContentController.removeScriptMessageHandler(forName: "biroBridge")
            current.navigationDelegate = nil
            if bridgeState.webView === current { bridgeState.webView = nil }
        }
        attachedWebView = nil
        for observer in platformObservers { NotificationCenter.default.removeObserver(observer) }
        platformObservers.removeAll()
        lastPayload = nil
        backendOrigin = nil
    }

    private func isBackend(_ url: URL?) -> Bool {
        guard let base = backendOrigin, let url = url else { return false }
        return base.scheme == url.scheme && base.host == url.host && base.port == url.port
    }

    private func cancelPipForPage() {
        if let token = pipRequest {
            pipRequest = nil
            BiroNativePipManager.shared.cancel(owner: token)
        }
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        guard attachedWebView === webView else { return }
        cancelPipForPage()
        lastPayload = nil
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard attachedWebView === webView else { return }
        publishPlatformSnapshot(force: true)
    }

    func refreshPlatformSignals() { publishPlatformSnapshot() }

    private func publishPlatformSnapshot(force: Bool = false) {
        guard let w = attachedWebView, bridgeState.webView === w, isBackend(w.url) else { return }
        let scene = w.window?.windowScene
        let phase: String
        switch scene?.activationState {
        case .foregroundActive: phase = "active"
        case .background, .unattached: phase = "background"
        default: phase = "inactive"
        }
        let thermal: String
        switch ProcessInfo.processInfo.thermalState {
        case .nominal: thermal = "nominal"
        case .fair: thermal = "fair"
        case .serious: thermal = "serious"
        case .critical: thermal = "critical"
        @unknown default: thermal = "unknown"
        }
        var display: [String: Any] = [:]
        if let screen = scene?.screen {
            display["widthPx"] = Int(screen.nativeBounds.width)
            display["heightPx"] = Int(screen.nativeBounds.height)
            display["maxRefreshHz"] = screen.maximumFramesPerSecond
        }
        let value: [String: Any] = ["platform": UIDevice.current.userInterfaceIdiom == .pad ? "ipados" : "ios",
            "lifecycle": phase, "lowPower": ProcessInfo.processInfo.isLowPowerModeEnabled,
            "thermal": thermal, "display": display, "pipSupported": BiroNativePipManager.shared.isSupported,
            "pipActive": BiroNativePipManager.shared.isActive(owner: pipRequest)]
        guard let bytes = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]),
              force || lastPayload != bytes, let json = String(data: bytes, encoding: .utf8) else { return }
        lastPayload = bytes
        w.evaluateJavaScript("window.__BIRO_PLATFORM_SNAPSHOT__=\(json);window.dispatchEvent(new CustomEvent('biro-platform-snapshot',{detail:window.__BIRO_PLATFORM_SNAPSHOT__}));", completionHandler: nil)
    }

    private func sendPipState(_ active: Bool, _ seconds: Double, _ wasPlaying: Bool) {
        guard let w = attachedWebView, bridgeState.webView === w, isBackend(w.url) else { return }
        let position = seconds.isFinite ? max(0, seconds) : 0
        w.evaluateJavaScript("window.__biroNativePipChanged && window.__biroNativePipChanged(\(active),\(position),\(wasPlaying));", completionHandler: nil)
        publishPlatformSnapshot()
    }

    @objc func handleLeftEdgeBack(_ recognizer: UIScreenEdgePanGestureRecognizer) {
        guard recognizer.state == .ended else { return }
        guard !bridgeState.playerOpen else { return }
        let hostView = recognizer.view
        let translation = recognizer.translation(in: hostView)
        let velocity = recognizer.velocity(in: hostView)
        if (translation.x > 48 || velocity.x > 360) && translation.x > 16 && abs(translation.x) >= abs(translation.y) * 0.5 {
            bridgeState.webView?.evaluateJavaScript(
                "window.__biroGoBack && window.__biroGoBack();",
                completionHandler: nil
            )
        }
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if gestureRecognizer is UIScreenEdgePanGestureRecognizer {
            return !bridgeState.playerOpen
        }
        return true
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        return true
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        let origin = message.frameInfo.securityOrigin
        guard message.name == "biroBridge", message.frameInfo.isMainFrame,
              let attached = attachedWebView, message.webView === attached,
              bridgeState.webView === attached,
              let base = backendOrigin, base.scheme == origin.protocol,
              base.host == origin.host, base.port == origin.port,
              let dict = message.body as? [String: Any],
              let type = dict["type"] as? String else {
            return
        }

        switch type {
        case "state":
            if let payload = dict["payload"] as? [String: Any] {
                DispatchQueue.main.async {
                    if let tab = payload["tab"] as? String {
                        self.bridgeState.activeTab = tab
                    }
                    if let view = payload["view"] as? String {
                        self.bridgeState.activeView = view
                    }
                    if let theme = payload["theme"] as? String {
                        self.bridgeState.isDarkTheme = (theme != "light")
                    }
                    if let playerOpen = payload["playerOpen"] as? Bool {
                        self.bridgeState.playerOpen = playerOpen
                    }
                    if let searchOpen = payload["searchOpen"] as? Bool {
                        self.bridgeState.searchOpen = searchOpen
                    }
                    if let detailOpen = payload["detailOpen"] as? Bool {
                        self.bridgeState.detailOpen = detailOpen
                    }
                    if let modalOpen = payload["modalOpen"] as? Bool {
                        self.bridgeState.modalOpen = modalOpen
                    }
                }
            }
        case "haptic":
            let style = (dict["style"] as? String) ?? "light"
            guard style == "speed" || style == "lock" || style == "medium" else { return }
            DispatchQueue.main.async {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
            }
        case "orientation":
            let mode = (dict["mode"] as? String) ?? "auto"
            DispatchQueue.main.async {
                BiroOrientationManager.shared.apply(mode: mode)
            }
        case "openUrl":
            if let urlStr = dict["url"] as? String,
               let u = URL(string: urlStr.trimmingCharacters(in: .whitespacesAndNewlines)) {
                DispatchQueue.main.async {
                    UIApplication.shared.open(u, options: [:], completionHandler: nil)
                }
            }
        case "enterPip":
            let startSec = max(0, (dict["startSec"] as? Double) ?? 0)
            guard pipRequest == nil else { return } // Ignore duplicate taps during an existing handoff.
            let wasPlaying = (dict["wasPlaying"] as? Bool) ?? false
            guard let urlStr = dict["url"] as? String,
                  let streamUrl = URL(string: urlStr.trimmingCharacters(in: .whitespacesAndNewlines)),
                  ["http", "https"].contains(streamUrl.scheme?.lowercased() ?? "") else {
                sendPipState(false, startSec, wasPlaying)
                return
            }
            let rate = Float((dict["rate"] as? Double) ?? 1.0)
            let request = UUID()
            pipRequest = request
            DispatchQueue.main.async {
                guard self.pipRequest == request else { return }
                guard let hostView = self.attachedWebView?.window else {
                    self.pipRequest = nil
                    self.sendPipState(false, startSec, wasPlaying)
                    return
                }
                let ok = BiroNativePipManager.shared.start(
                    owner: request,
                    streamUrl: streamUrl,
                    startSec: startSec,
                    rate: rate,
                    wasPlaying: wasPlaying,
                    in: hostView
                ) { [weak self] active, sec, wasPlaying in
                    DispatchQueue.main.async {
                        guard let self = self, self.pipRequest == request else { return }
                        if !active { self.pipRequest = nil }
                        self.sendPipState(active, sec, wasPlaying)
                    }
                }
                if !ok {
                    self.pipRequest = nil
                    self.sendPipState(false, startSec, wasPlaying)
                }
            }
        case "stopPip":
            if let request = pipRequest {
                DispatchQueue.main.async {
                    guard self.pipRequest == request else { return }
                    BiroNativePipManager.shared.stop(owner: request)
                }
            }
        case "ocr":
            guard let reqId = dict["id"] as? Int,
                  let b64 = dict["imageB64"] as? String else { return }
            let crop = dict["crop"] as? [Double]
            BiroVisionOcr.recognize(base64Image: b64, crop: crop) { lines in
                guard let jsonData = try? JSONSerialization.data(withJSONObject: lines),
                      let jsonStr = String(data: jsonData, encoding: .utf8) else {
                    DispatchQueue.main.async {
                        self.bridgeState.webView?.evaluateJavaScript(
                            "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve(\(reqId), []);",
                            completionHandler: nil
                        )
                    }
                    return
                }
                DispatchQueue.main.async {
                    self.bridgeState.webView?.evaluateJavaScript(
                        "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve(\(reqId), \(jsonStr));",
                        completionHandler: nil
                    )
                }
            }
        default:
            break
        }
    }
}
