import SwiftUI
import UIKit
import WebKit

enum BiroPageLoadStatus: Equatable {
    case loading, ready, recovering, failed
}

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
    @Published var pageLoadStatus: BiroPageLoadStatus = .loading
    @Published var pageLoadMessage: String? = nil

    weak var webView: WKWebView?
    var retryPage: (() -> Void)?

    func navigateTo(_ tab: String) {
        guard pageLoadStatus == .ready else { return }
        activeTab = tab
        activeView = tab
        let escaped = tab.replacingOccurrences(of: "'", with: "")
        webView?.evaluateJavaScript("window.__biroNavigate && window.__biroNavigate('\(escaped)');", completionHandler: nil)
    }

    func openSearch() {
        guard pageLoadStatus == .ready else { return }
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
          // Document identity, not an authorization credential. Discard late
          // messages and native OCR responses from a prior WebKit document.
          const pageToken = Array.from(crypto.getRandomValues(new Uint32Array(4))).map(x=>x.toString(16).padStart(8,'0')).join('');
          window.__biroNativePageToken = pageToken;
          const post = message => window.webkit.messageHandlers.biroBridge.postMessage({...message,pageToken});
          let lastNativeState = null;
          window.__biroReplayNativeState = () => {
            if(lastNativeState) { try { post({type:'state',payload:lastNativeState}); } catch {} }
          };
          const pendingOcr = new Map();
          let ocrSeq = 1;
          window.__biroNativeOcrResolve = function(token, id, lines) {
            if (token !== pageToken) return;
            const cb = pendingOcr.get(id);
            if (cb) {
              pendingOcr.delete(id);
              cb(Array.isArray(lines) ? lines : null);
            }
          };
          window.addEventListener('pagehide', () => {
            pendingOcr.forEach(cb => cb(null));
            pendingOcr.clear();
          });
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
              lastNativeState = payload || {};
              try {
                post({ type: 'state', payload: lastNativeState });
              } catch (e) {}
            },
            haptic: function(style) {
              try {
                post({ type: 'haptic', style: style || 'light' });
              } catch (e) {}
            },
            setOrientation: function(mode) {
              try {
                post({ type: 'orientation', mode: mode || 'auto' });
              } catch (e) {}
            },
            openExternalUrl: function(url) {
              try {
                post({ type: 'openUrl', url: String(url || '') });
              } catch (e) {}
            },
            enterIosPip: function(streamUrl, startSec, rate, wasPlaying) {
              if (!streamUrl) return false;
              try {
                post({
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
                post({ type: 'stopPip' });
              } catch (e) {}
            },
            ocrProbe: function(imageB64, crop) {
              if (pendingOcr.size) return Promise.resolve(null);
              return new Promise(function(resolve) {
                const id = ocrSeq++;
                pendingOcr.set(id, resolve);
                setTimeout(function() {
                  if (pendingOcr.has(id)) {
                    pendingOcr.delete(id);
                    resolve(null);
                  }
                }, 4000);
                try {
                  post({
                    type: 'ocr',
                    id: id,
                    imageB64: imageB64,
                    crop: crop || null
                  });
                } catch (e) {
                  pendingOcr.delete(id);
                  resolve(null);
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
    private var pageGeneration: UInt64 = 0
    private var activePageToken: String?
    private var activeNavigation: WKNavigation?
    private var lastOwnedShellURL: URL?
    private var recoveryTab: String?
    private var deferredRecovery = false
    private var scheduledRecovery = false
    private var lastAutomaticRecoveryTime: TimeInterval?
    private let safeFirstLevelTabs: Set<String> = ["home", "all", "ai_short_drama", "calendar", "library", "profile"]

    func attachPlatformSignals(webView: WKWebView, origin: URL) {
        detachPlatformSignals()
        attachedWebView = webView
        backendOrigin = origin
        lastOwnedShellURL = origin
        bridgeState.retryPage = { [weak self] in self?.retryOwnedPage() }
        let events: [Notification.Name] = [
            UIApplication.didBecomeActiveNotification, UIApplication.willResignActiveNotification,
            UIApplication.didEnterBackgroundNotification, UIApplication.willEnterForegroundNotification,
            .NSProcessInfoPowerStateDidChange, ProcessInfo.thermalStateDidChangeNotification,
            UIScreen.modeDidChangeNotification, UIScreen.didConnectNotification, UIScreen.didDisconnectNotification,
            UIWindow.didBecomeKeyNotification, UIScene.didActivateNotification, UIScene.willDeactivateNotification
        ]
        for name in events {
            platformObservers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                DispatchQueue.main.async {
                    self?.publishPlatformSnapshot()
                    self?.resumeDeferredRecoveryIfVisible()
                }
            })
        }
    }

    func detachPlatformSignals() {
        pageGeneration &+= 1
        activePageToken = nil
        activeNavigation = nil
        deferredRecovery = false
        scheduledRecovery = false
        recoveryTab = nil
        lastOwnedShellURL = nil
        cancelPipForPage()
        if let current = attachedWebView {
            current.configuration.userContentController.removeScriptMessageHandler(forName: "biroBridge")
            current.navigationDelegate = nil
            if bridgeState.webView === current {
                bridgeState.webView = nil
                bridgeState.retryPage = nil
            }
        }
        attachedWebView = nil
        for observer in platformObservers { NotificationCenter.default.removeObserver(observer) }
        platformObservers.removeAll()
        lastPayload = nil
        backendOrigin = nil
    }

    private func isBackend(_ url: URL?) -> Bool {
        guard let base = backendOrigin, let url = url else { return false }
        return base.scheme == url.scheme && base.host == url.host && base.port == url.port &&
            url.user == nil && url.password == nil
    }

    private func isOwnedPlaybackProxy(_ url: URL) -> Bool {
        guard isBackend(url), url.scheme == "http" else { return false }
        let parts = url.path.split(separator: "/", omittingEmptySubsequences: true)
        guard parts.count == 3 || parts.count == 4,
              parts[0] == "api", parts[1] == "media",
              parts[2].count == 64, parts[2].allSatisfy({ $0.isHexDigit }) else { return false }
        return parts.count == 3 || parts[3] == "remux" || parts[3] == "transcode"
    }

    private func cancelPipForPage() {
        if let token = pipRequest {
            pipRequest = nil
            BiroNativePipManager.shared.cancel(owner: token)
        }
    }

    private func isCurrent(_ webView: WKWebView, generation: UInt64) -> Bool {
        attachedWebView === webView && bridgeState.webView === webView && generation == pageGeneration
    }

    // Recovery may keep the app's actual first-level hash route, but must
    // never reload an API/media endpoint or a different origin.
    private func ownedShellURL(_ url: URL?) -> URL? {
        guard let base = backendOrigin, let url = url, isBackend(url) else { return nil }
        let basePath = base.path.isEmpty ? "/" : base.path
        let candidatePath = url.path.isEmpty ? "/" : url.path
        guard basePath == candidatePath, base.query == url.query else { return nil }
        return url
    }

    private func matchesNavigation(_ navigation: WKNavigation?) -> Bool {
        if let current = activeNavigation, let candidate = navigation { return current === candidate }
        return activeNavigation == nil && navigation == nil
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard attachedWebView === webView else { decisionHandler(.cancel); return }
        // Keep the privileged native shell on its exact owned loopback.
        // Explicit external-watch/open URL remains the separate bridge path.
        if navigationAction.targetFrame?.isMainFrame == true && !isBackend(navigationAction.request.url) {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        guard attachedWebView === webView, bridgeState.webView === webView else { return }
        pageGeneration &+= 1
        activePageToken = nil
        activeNavigation = navigation
        deferredRecovery = false
        scheduledRecovery = false
        cancelPipForPage()
        lastPayload = nil
        if bridgeState.pageLoadStatus != .recovering { bridgeState.pageLoadStatus = .loading }
        let navigationGeneration = pageGeneration
        DispatchQueue.main.asyncAfter(deadline: .now() + 25) { [weak self, weak webView] in
            guard let self = self, let webView = webView,
                  self.isCurrent(webView, generation: navigationGeneration),
                  self.bridgeState.pageLoadStatus != .ready else { return }
            self.handlePageFailure(webView, "页面加载超时，请重试。", automatic: true)
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard attachedWebView === webView, bridgeState.webView === webView, matchesNavigation(navigation),
              let shellURL = ownedShellURL(webView.url) else { return }
        lastOwnedShellURL = shellURL
        publishPlatformSnapshot(force: true)
        verifyVisibleShell(webView, generation: pageGeneration,
                           deadline: ProcessInfo.processInfo.systemUptime + 12)
    }

    private func verifyVisibleShell(_ webView: WKWebView, generation: UInt64, deadline: TimeInterval) {
        guard isCurrent(webView, generation: generation), ownedShellURL(webView.url) != nil else { return }
        let script = """
        (function(){
          const main = document.getElementById('appMain');
          const ready = Boolean(document.readyState !== 'loading' && main && main.childElementCount > 0 &&
            typeof window.__biroNavigate === 'function' &&
            ['ios','ipados'].includes(window.__BIRO_NATIVE__?.platform));
          return {ready,token:window.__biroNativePageToken||''};
        })()
        """
        webView.evaluateJavaScript(script) { [weak self, weak webView] value, _ in
            guard let self = self, let webView = webView,
                  self.isCurrent(webView, generation: generation) else { return }
            if let reply = value as? [String: Any], (reply["ready"] as? Bool) == true,
               let token = reply["token"] as? String,
               token.count == 32, token.allSatisfy({ $0.isHexDigit }) {
                self.activePageToken = token
                self.bridgeState.pageLoadStatus = .ready
                self.bridgeState.pageLoadMessage = nil
                webView.evaluateJavaScript("window.__biroReplayNativeState && window.__biroReplayNativeState();", completionHandler: nil)
                // Preserve the last real top-level destination only. Never
                // reopen old detail/player/PiP or autoplay after a renderer loss.
                if let tab = self.recoveryTab {
                    self.recoveryTab = nil
                    if self.safeFirstLevelTabs.contains(tab) { self.bridgeState.navigateTo(tab) }
                }
                self.publishPlatformSnapshot(force: true)
            } else if ProcessInfo.processInfo.systemUptime < deadline {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self, weak webView] in
                    guard let self = self, let webView = webView else { return }
                    self.verifyVisibleShell(webView, generation: generation, deadline: deadline)
                }
            } else {
                self.handlePageFailure(webView, "页面资源没有正常初始化，请重试。", automatic: true)
            }
        }
    }

    private func isCancellation(_ error: Error) -> Bool {
        let ns = error as NSError
        return ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        guard matchesNavigation(navigation), !isCancellation(error) else { return }
        handlePageFailure(webView, "页面加载失败，请重试。", automatic: true)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        guard matchesNavigation(navigation), !isCancellation(error) else { return }
        handlePageFailure(webView, "本地页面暂时无法加载，请重试。", automatic: true)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        handlePageFailure(webView, "页面渲染已停止，请重新打开页面。", automatic: true)
    }

    private func handlePageFailure(_ webView: WKWebView, _ message: String, automatic: Bool) {
        guard attachedWebView === webView, bridgeState.webView === webView else { return }
        // Duplicate error callbacks in a pending recovery cannot schedule
        // another reload. An unrelated/stale navigation was filtered above.
        if deferredRecovery || scheduledRecovery { return }
        if let url = ownedShellURL(webView.url) { lastOwnedShellURL = url }
        pageGeneration &+= 1
        activePageToken = nil
        activeNavigation = nil
        cancelPipForPage()
        lastPayload = nil
        if recoveryTab == nil && safeFirstLevelTabs.contains(bridgeState.activeTab) {
            recoveryTab = bridgeState.activeTab
        }
        if bridgeState.playerOpen {
            BiroOrientationManager.shared.apply(mode: UIDevice.current.userInterfaceIdiom == .pad ? "auto" : "portrait")
        }
        bridgeState.playerOpen = false
        bridgeState.searchOpen = false
        bridgeState.detailOpen = false
        bridgeState.modalOpen = false
        bridgeState.pageLoadMessage = message
        let now = ProcessInfo.processInfo.systemUptime
        if automatic && (lastAutomaticRecoveryTime.map { now - $0 >= 60 } ?? true) && backendOrigin != nil {
            bridgeState.pageLoadStatus = .recovering
            deferredRecovery = true
            resumeDeferredRecoveryIfVisible()
        } else {
            bridgeState.pageLoadStatus = .failed
        }
    }

    private func resumeDeferredRecoveryIfVisible() {
        guard deferredRecovery, !scheduledRecovery, let webView = attachedWebView,
              bridgeState.webView === webView,
              webView.window?.windowScene?.activationState == .foregroundActive else { return }
        let generation = pageGeneration
        deferredRecovery = false
        scheduledRecovery = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self, weak webView] in
            guard let self = self, let webView = webView,
                  self.isCurrent(webView, generation: generation) else { return }
            self.scheduledRecovery = false
            guard webView.window?.windowScene?.activationState == .foregroundActive else {
                self.deferredRecovery = true
                return
            }
            self.lastAutomaticRecoveryTime = ProcessInfo.processInfo.systemUptime
            self.loadOwnedShell(webView)
        }
    }

    private func retryOwnedPage() {
        guard let webView = attachedWebView, bridgeState.webView === webView,
              bridgeState.pageLoadStatus == .failed else { return }
        pageGeneration &+= 1
        activePageToken = nil
        activeNavigation = nil
        deferredRecovery = false
        scheduledRecovery = false
        bridgeState.pageLoadStatus = .recovering
        loadOwnedShell(webView)
    }

    private func loadOwnedShell(_ webView: WKWebView) {
        guard let base = backendOrigin, attachedWebView === webView, bridgeState.webView === webView else { return }
        let target = ownedShellURL(lastOwnedShellURL) ?? base
        webView.stopLoading()
        if webView.load(URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData)) == nil {
            bridgeState.pageLoadStatus = .failed
        }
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
        guard bridgeState.pageLoadStatus == .ready, !bridgeState.playerOpen else { return }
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
            return bridgeState.pageLoadStatus == .ready && !bridgeState.playerOpen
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
              let token = dict["pageToken"] as? String, token == activePageToken,
              bridgeState.pageLoadStatus == .ready,
              let type = dict["type"] as? String else {
            return
        }

        let messageGeneration = pageGeneration
        switch type {
        case "state":
            if let payload = dict["payload"] as? [String: Any] {
                DispatchQueue.main.async {
                    guard self.isCurrent(attached, generation: messageGeneration) else { return }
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
                guard self.isCurrent(attached, generation: messageGeneration), self.activePageToken == token else { return }
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
            }
        case "orientation":
            let mode = (dict["mode"] as? String) ?? "auto"
            DispatchQueue.main.async {
                guard self.isCurrent(attached, generation: messageGeneration), self.activePageToken == token else { return }
                BiroOrientationManager.shared.apply(mode: mode)
            }
        case "openUrl":
            if let urlStr = dict["url"] as? String,
               let u = URL(string: urlStr.trimmingCharacters(in: .whitespacesAndNewlines)),
               ["http", "https"].contains(u.scheme?.lowercased() ?? ""),
               u.host != nil, u.user == nil, u.password == nil {
                DispatchQueue.main.async {
                    guard self.isCurrent(attached, generation: messageGeneration), self.activePageToken == token else { return }
                    UIApplication.shared.open(u, options: [:], completionHandler: nil)
                }
            }
        case "enterPip":
            let startSec = max(0, (dict["startSec"] as? Double) ?? 0)
            guard pipRequest == nil else { return } // Ignore duplicate taps during an existing handoff.
            let wasPlaying = (dict["wasPlaying"] as? Bool) ?? false
            guard let urlStr = dict["url"] as? String,
                  let streamUrl = URL(string: urlStr.trimmingCharacters(in: .whitespacesAndNewlines)),
                  isOwnedPlaybackProxy(streamUrl) else {
                sendPipState(false, startSec, wasPlaying)
                return
            }
            let rate = Float((dict["rate"] as? Double) ?? 1.0)
            let request = UUID()
            pipRequest = request
            DispatchQueue.main.async {
                guard self.pipRequest == request, self.isCurrent(attached, generation: messageGeneration),
                      self.activePageToken == token else { return }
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
            guard let reqId = dict["id"] as? Int, reqId > 0,
                  let b64 = dict["imageB64"] as? String else { return }
            let rawCrop = dict["crop"]
            let crop = rawCrop as? [Double]
            if rawCrop != nil && !(rawCrop is NSNull) && crop == nil {
                attached.evaluateJavaScript(
                    "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve('\(token)', \(reqId), null);",
                    completionHandler: nil
                )
                return
            }
            BiroVisionOcr.recognize(base64Image: b64, crop: crop) { [weak self, weak attached] lines in
                let result: String
                if let lines = lines,
                   let json = try? JSONSerialization.data(withJSONObject: lines),
                   let text = String(data: json, encoding: .utf8) { result = text }
                else { result = "null" }
                DispatchQueue.main.async {
                    guard let self = self, let attached = attached,
                          self.isCurrent(attached, generation: messageGeneration),
                          self.activePageToken == token, self.isBackend(attached.url) else { return }
                    // Token was validated as fixed 32 hexadecimal document identity.
                    attached.evaluateJavaScript(
                        "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve('\(token)', \(reqId), \(result));",
                        completionHandler: nil
                    )
                }
            }
        default:
            break
        }
    }
}
