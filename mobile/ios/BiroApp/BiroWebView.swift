import SwiftUI
import UIKit
import WebKit
import AVKit
import AVFoundation
import MediaPlayer

/// Bonjour `_airplay._tcp.` & `_googlecast._tcp.` scanner + IPv4 resolver.
/// Uses standard Foundation `NetServiceBrowser` + `NetService.resolve` (requires only
/// `NSBonjourServices` in Info.plist, NOT the restricted multicast entitlement) so we
/// obtain both the TV's friendly name AND its LAN IPv4 address for direct Unicast SSDP/DLNA probing.
private final class BiroBonjourAirPlayScanner: NSObject, NetServiceBrowserDelegate, NetServiceDelegate {
    private static var activeScanners: [ObjectIdentifier: BiroBonjourAirPlayScanner] = [:]

    private let browsers: [NetServiceBrowser] = [NetServiceBrowser(), NetServiceBrowser()]
    private var resolving: [NetService] = []
    private var resolvedMap: [String: [String: Any]] = [:]
    private var completion: (([[String: Any]]) -> Void)?
    private var finished = false

    static func scan(duration: TimeInterval = 1.4, completion: @escaping ([[String: Any]]) -> Void) {
        DispatchQueue.main.async {
            let scanner = BiroBonjourAirPlayScanner()
            let key = ObjectIdentifier(scanner)
            activeScanners[key] = scanner
            scanner.completion = { results in
                activeScanners.removeValue(forKey: key)
                completion(results)
            }
            scanner.start(duration: duration)
        }
    }

    private func start(duration: TimeInterval) {
        let types = ["_airplay._tcp.", "_googlecast._tcp."]
        for (idx, type) in types.enumerated() {
            let b = browsers[idx]
            b.delegate = self
            b.includesPeerToPeer = true
            b.searchForServices(ofType: type, inDomain: "local.")
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + duration) { [weak self] in
            self?.finish()
        }
    }

    private func finish() {
        guard !finished else { return }
        finished = true
        for b in browsers {
            b.stop()
            b.delegate = nil
        }
        for s in resolving {
            s.stop()
            s.delegate = nil
        }
        resolving.removeAll()
        let sorted = resolvedMap.values.sorted {
            (($0["name"] as? String) ?? "") < (($1["name"] as? String) ?? "")
        }
        let cb = completion
        completion = nil
        cb?(sorted)
    }

    private static func firstIpv4(from addresses: [Data]?) -> String {
        guard let addresses = addresses else { return "" }
        for data in addresses {
            var ipStr = ""
            data.withUnsafeBytes { raw in
                guard let base = raw.baseAddress, raw.count >= MemoryLayout<sockaddr_in>.size else { return }
                let sa = base.assumingMemoryBound(to: sockaddr.self).pointee
                if sa.sa_family == sa_family_t(AF_INET) {
                    var addr = base.assumingMemoryBound(to: sockaddr_in.self).pointee.sin_addr
                    var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    if inet_ntop(AF_INET, &addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                        ipStr = String(cString: buf)
                    }
                }
            }
            if !ipStr.isEmpty && !ipStr.hasPrefix("127.") && !ipStr.hasPrefix("169.254.") {
                return ipStr
            }
        }
        return ""
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didFind service: NetService, moreComing: Bool) {
        guard !finished else { return }
        let name = service.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        let proto = service.type.contains("googlecast") ? "chromecast" : "airplay"
        let key = "\(proto)::\(name.lowercased())"
        if resolvedMap[key] == nil {
            resolvedMap[key] = ["name": name, "ip": "", "port": 0, "protocol": proto]
        }
        service.delegate = self
        resolving.append(service)
        service.resolve(withTimeout: 1.2)
    }

    func netServiceDidResolveAddress(_ sender: NetService) {
        guard !finished else { return }
        let name = sender.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        let proto = sender.type.contains("googlecast") ? "chromecast" : "airplay"
        let key = "\(proto)::\(name.lowercased())"
        let ip = Self.firstIpv4(from: sender.addresses)
        let port = sender.port > 0 ? sender.port : 0
        resolvedMap[key] = ["name": name, "ip": ip, "port": port, "protocol": proto]
    }
}

enum BiroPageLoadStatus: Equatable {
    case loading, ready, recovering, failed
}

// A single published shell snapshot: one actual route/state change emits one
// SwiftUI invalidation; identical 60-Hz bridge reports emit none.
private struct BiroShellViewState: Equatable {
    var activeTab = "home"
    var activeView = "home"
    var isDarkTheme = true
    var playerOpen = false
    var searchOpen = false
    var detailOpen = false
    var modalOpen = false
    var pipActive = false
}

final class BiroWebBridgeState: ObservableObject {
    @Published private var shell = BiroShellViewState()
    private func update<Value: Equatable>(_ key: WritableKeyPath<BiroShellViewState, Value>, _ value: Value) {
        guard shell[keyPath: key] != value else { return }
        var next = shell
        next[keyPath: key] = value
        shell = next
    }
    var activeTab: String { get { shell.activeTab } set { update(\.activeTab, newValue) } }
    var activeView: String { get { shell.activeView } set { update(\.activeView, newValue) } }
    var isDarkTheme: Bool { get { shell.isDarkTheme } set { update(\.isDarkTheme, newValue) } }
    var playerOpen: Bool { get { shell.playerOpen } set { update(\.playerOpen, newValue) } }
    var searchOpen: Bool { get { shell.searchOpen } set { update(\.searchOpen, newValue) } }
    var detailOpen: Bool { get { shell.detailOpen } set { update(\.detailOpen, newValue) } }
    var modalOpen: Bool { get { shell.modalOpen } set { update(\.modalOpen, newValue) } }
    var pipActive: Bool { get { shell.pipActive } set { update(\.pipActive, newValue) } }

    func applyWebShellState(_ payload: [String: Any]) {
        var next = shell
        if let tab = payload["tab"] as? String { next.activeTab = tab }
        if let view = payload["view"] as? String { next.activeView = view }
        if let theme = payload["theme"] as? String { next.isDarkTheme = theme != "light" }
        if let value = payload["playerOpen"] as? Bool { next.playerOpen = value }
        if let value = payload["searchOpen"] as? Bool { next.searchOpen = value }
        if let value = payload["detailOpen"] as? Bool { next.detailOpen = value }
        if let value = payload["modalOpen"] as? Bool { next.modalOpen = value }
        if next != shell { shell = next }
    }

    func resetOverlaysAfterPageLoss() {
        var next = shell
        next.playerOpen = false
        next.searchOpen = false
        next.detailOpen = false
        next.modalOpen = false
        next.pipActive = false
        if next != shell { shell = next }
    }

    @Published var serverUrl: URL? = nil
    @Published var startupError: String? = nil
    @Published var pageLoadStatus: BiroPageLoadStatus = .loading
    @Published var pageLoadMessage: String? = nil

    weak var webView: WKWebView?
    var retryPage: (() -> Void)?
    var requestNativeBack: (() -> Void)?

    func goBack() { requestNativeBack?() }

    func navigateTo(_ tab: String) {
        guard pageLoadStatus == .ready else { return }
        var next = shell
        next.activeView = tab
        next.activeTab = ["movie", "series", "anime", "variety", "calendar"].contains(tab) ? "all" : (tab == "settings" ? "profile" : tab)
        if next != shell { shell = next }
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
            ? UIColor.black
            : UIColor(red: 0.949, green: 0.949, blue: 0.969, alpha: 1.0)
        if uiView.backgroundColor?.isEqual(bg) != true { uiView.backgroundColor = bg }
        if uiView.scrollView.backgroundColor?.isEqual(bg) != true { uiView.scrollView.backgroundColor = bg }
        context.coordinator.refreshPlatformSignals()
    }
}

/// WKWebView subclass that removes the 44pt default WebKit form accessory bar (`^ v ✓`)
/// above the iOS keyboard, eliminating offscreen render overhead and reclaiming vertical space.
final class BiroOptimizedWebView: WKWebView {
    private final class EmptyAccessoryView: UIView {
        override var intrinsicContentSize: CGSize { .zero }
    }
    private let emptyAccessory = EmptyAccessoryView(frame: .zero)

    override var inputAccessoryView: UIView? {
        emptyAccessory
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
        let nativeIpadNav = isIpad
        let nativeIpadBottomDock = isIpad && !liquidGlass
        let nativeIpadDockGlass = isIpad && liquidGlass
        // Content chrome uses clean iOS minimalist UI (no floating glass circles over WebView).
        let nativeDetailBack = false
        let nativeSearchBtn = false
        let nativePipSupported = BiroNativePipManager.shared.isSupported

        let initScript = """
        (function() {
          window.__biroSystemVolume = 0.85;
          // Document identity, not an authorization credential. Discard late
          // messages and native OCR responses from a prior WebKit document.
          const pageToken = Array.from(crypto.getRandomValues(new Uint32Array(4))).map(x=>x.toString(16).padStart(8,'0')).join('');
          window.__biroNativePageToken = pageToken;
          const post = message => window.webkit.messageHandlers.biroBridge.postMessage({...message,pageToken});
          let lastNativeState = null;
          let lastNativeStateKey = null;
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
          const pendingAirPlayScans = new Map();
          let airplayScanSeq = 1;
          window.__biroNativeAirPlayScanResolve = function(token, id, devices) {
            if (token !== pageToken) return;
            const cb = pendingAirPlayScans.get(id);
            if (cb) {
              pendingAirPlayScans.delete(id);
              cb(Array.isArray(devices) ? devices : []);
            }
          };
          window.addEventListener('pagehide', () => {
            pendingOcr.forEach(cb => cb(null));
            pendingOcr.clear();
            pendingAirPlayScans.forEach(cb => cb([]));
            pendingAirPlayScans.clear();
          });
          window.__BIRO_NATIVE__ = {
            platform: '\(platformName)',
            isIpad: \(isIpad ? "true" : "false"),
            iosVersion: \(osMajor),
            liquidGlass: \(liquidGlass ? "true" : "false"),
            nativeTabBar: \(nativeTabBar ? "true" : "false"),
            nativeIpadNav: \(nativeIpadNav ? "true" : "false"),
            nativeIpadBottomDock: \(nativeIpadBottomDock ? "true" : "false"),
            nativeIpadDockLiquidGlass: \(nativeIpadDockGlass ? "true" : "false"),
            nativeDetailBack: \(nativeDetailBack ? "true" : "false"),
            nativeSearchBtn: \(nativeSearchBtn ? "true" : "false"),
            iosNativePip: \(nativePipSupported ? "true" : "false"),
            ocrEngine: 'apple-vision-ane',
            syncState: function(payload) {
              lastNativeState = payload || {};
              // The bridge consumes only these seven fields. Ignore redundant
              // redraw/title changes but retain replay after a new document.
              const key = JSON.stringify([lastNativeState.tab,lastNativeState.view,lastNativeState.theme,
                lastNativeState.playerOpen,lastNativeState.searchOpen,lastNativeState.detailOpen,lastNativeState.modalOpen]);
              if (key === lastNativeStateKey) return;
              try {
                post({ type: 'state', payload: lastNativeState });
                lastNativeStateKey = key;
              } catch (e) {}
            },
            haptic: function(style) {
              try {
                post({ type: 'haptic', style: style || 'light' });
              } catch (e) {}
            },
            setOrientation: function(mode, reason) {
              const valid = (reason === 'player-enter' && mode === 'auto') ||
                (reason === 'player-exit' && (mode === 'portrait' || mode === 'auto')) ||
                (reason === 'user-fullscreen' && (mode === 'landscape' || mode === 'portrait'));
              if (!valid) return false;
              try { post({ type: 'orientation', mode: mode, reason: reason }); return true; } catch (e) { return false; }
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
            openUrl: function(url) {
              try {
                post({ type: 'openUrl', url: String(url || '') });
                return true;
              } catch (e) {
                return false;
              }
            },
            startCloudDriveAuth: function(provider) {
              try {
                post({ type: 'cloudAuthLogin', provider: String(provider || '') });
                return true;
              } catch (e) {
                return false;
              }
            },
            setSystemVolume: function(level) {
              try {
                const v = Math.max(0, Math.min(1, Number(level)));
                if (!Number.isFinite(v)) return false;
                window.__biroSystemVolume = v;
                post({ type: 'setSystemVolume', volume: v });
                return true;
              } catch (e) {
                return false;
              }
            },
            openAirPlayPicker: function() {
              try {
                post({ type: 'openAirPlayPicker' });
                return true;
              } catch (e) {
                return false;
              }
            },
            shareUpdateIpa: function(localPath) {
              if (!localPath) return false;
              try {
                post({ type: 'shareUpdateIpa', path: String(localPath) });
                return true;
              } catch (e) {
                return false;
              }
            },
            openSignerStore: function(scheme, sourceUrl) {
              try {
                post({ type: 'openSignerStore', scheme: String(scheme || ''), sourceUrl: String(sourceUrl || '') });
                return true;
              } catch (e) {
                return false;
              }
            },
            scanBonjourAirPlay: function() {
              return new Promise(function(resolve) {
                const id = airplayScanSeq++;
                pendingAirPlayScans.set(id, resolve);
                setTimeout(function() {
                  if (pendingAirPlayScans.has(id)) {
                    pendingAirPlayScans.delete(id);
                    resolve([]);
                  }
                }, 3200);
                try {
                  post({ type: 'scanBonjourAirPlay', id: id });
                } catch (e) {
                  pendingAirPlayScans.delete(id);
                  resolve([]);
                }
              });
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
          window.BiroIosBridge = window.__BIRO_NATIVE__;
        })();
        """

        let userScript = WKUserScript(source: initScript, injectionTime: .atDocumentStart, forMainFrameOnly: true)
        config.userContentController.addUserScript(userScript)
        config.userContentController.add(coordinator, name: "biroBridge")

        let webView = BiroOptimizedWebView(frame: .zero, configuration: config)
        webView.isOpaque = true
        webView.backgroundColor = UIColor.black
        webView.scrollView.backgroundColor = UIColor.black
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.bounces = true
        webView.scrollView.showsVerticalScrollIndicator = false
        webView.scrollView.showsHorizontalScrollIndicator = false
        webView.allowsBackForwardNavigationGestures = false
        webView.navigationDelegate = coordinator
        webView.uiDelegate = coordinator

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

final class BiroWebCoordinator: NSObject, WKScriptMessageHandler, WKNavigationDelegate, WKUIDelegate, UIGestureRecognizerDelegate {
    let bridgeState: BiroWebBridgeState

    init(bridgeState: BiroWebBridgeState) {
        self.bridgeState = bridgeState
    }

    private var backendOrigin: URL?
    private weak var attachedWebView: WKWebView?
    private var pipRequest: UUID?
    private var platformObservers: [NSObjectProtocol] = []
    private var lastPayload: Data?
    private var pendingPlatformRefresh: DispatchWorkItem?
    private var pageGeneration: UInt64 = 0
    private var activePageToken: String?
    private var activeNativeBack: UUID?
    private var activeNavigation: WKNavigation?
    private var lastOwnedShellURL: URL?
    private var recoveryTab: String?
    private var deferredRecovery = false
    private var scheduledRecovery = false
    private var lastAutomaticRecoveryTime: TimeInterval?
    private let safeFirstLevelTabs: Set<String> = ["home", "all", "ai_short_drama", "movie", "series", "anime", "variety", "calendar", "library", "profile"]

    func attachPlatformSignals(webView: WKWebView, origin: URL) {
        detachPlatformSignals()
        attachedWebView = webView
        backendOrigin = origin
        lastOwnedShellURL = origin
        bridgeState.retryPage = { [weak self] in self?.retryOwnedPage() }
        bridgeState.requestNativeBack = { [weak self] in self?.dispatchOwnedBack() }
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
        pendingPlatformRefresh?.cancel()
        pendingPlatformRefresh = nil
        activeNativeBack = nil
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
            current.uiDelegate = nil
            if bridgeState.webView === current {
                bridgeState.webView = nil
                bridgeState.retryPage = nil
                bridgeState.requestNativeBack = nil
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
        bridgeState.pipActive = false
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

    private func isExternalHttpUrl(_ url: URL?) -> URL? {
        guard let url = url, !isBackend(url),
              url.user == nil && url.password == nil,
              let scheme = url.scheme?.lowercased(), (scheme == "http" || scheme == "https"),
              let host = url.host?.lowercased(),
              host != "127.0.0.1", host != "localhost", host != "::1" else { return nil }
        return url
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        guard attachedWebView === webView else { return nil }
        if let external = isExternalHttpUrl(navigationAction.request.url) {
            DispatchQueue.main.async {
                UIApplication.shared.open(external, options: [:], completionHandler: nil)
            }
        }
        return nil
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard attachedWebView === webView else { decisionHandler(.cancel); return }
        if navigationAction.navigationType == .linkActivated,
           let external = isExternalHttpUrl(navigationAction.request.url) {
            DispatchQueue.main.async {
                UIApplication.shared.open(external, options: [:], completionHandler: nil)
            }
            decisionHandler(.cancel)
            return
        }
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
        activeNativeBack = nil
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
        activeNativeBack = nil
        activePageToken = nil
        activeNavigation = nil
        cancelPipForPage()
        lastPayload = nil
        if recoveryTab == nil {
            if safeFirstLevelTabs.contains(bridgeState.activeView) { recoveryTab = bridgeState.activeView }
            else if safeFirstLevelTabs.contains(bridgeState.activeTab) { recoveryTab = bridgeState.activeTab }
        }
        if bridgeState.playerOpen {
            BiroOrientationManager.shared.apply(mode: UIDevice.current.userInterfaceIdiom == .pad ? "auto" : "portrait")
        }
        bridgeState.resetOverlaysAfterPageLoss()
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

    func refreshPlatformSignals() {
        // SwiftUI layout changes can call updateUIView many times in one frame.
        // Coalesce them before serializing the native display/power snapshot.
        guard pendingPlatformRefresh == nil else { return }
        let generation = pageGeneration
        let work = DispatchWorkItem { [weak self] in
            guard let self = self else { return }
            self.pendingPlatformRefresh = nil
            guard self.pageGeneration == generation else { return }
            self.publishPlatformSnapshot()
        }
        pendingPlatformRefresh = work
        DispatchQueue.main.async(execute: work)
    }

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
        bridgeState.pipActive = active
        let position = seconds.isFinite ? max(0, seconds) : 0
        w.evaluateJavaScript("window.__biroNativePipChanged && window.__biroNativePipChanged(\(active),\(position),\(wasPlaying));", completionHandler: nil)
        publishPlatformSnapshot()
    }

    private func dispatchOwnedBack() {
        guard bridgeState.pageLoadStatus == .ready, !bridgeState.playerOpen, !bridgeState.pipActive,
              let w = attachedWebView, bridgeState.webView === w, ownedShellURL(w.url) != nil,
              let token = activePageToken, activeNativeBack == nil else { return }
        let generation = pageGeneration
        let request = UUID()
        activeNativeBack = request
        // Both native detail-back button and edge recognition share this single
        // exact Web back dispatcher. No goBack() history fallback or second pop.
        w.evaluateJavaScript("(function(){if(typeof window.__biroHandleBack!=='function')return null;const handled=window.__biroHandleBack();return handled===true?true:handled===false?false:null;})()") { [weak self, weak w] _, _ in
            guard let self = self, let w = w, self.activeNativeBack == request,
                  self.isCurrent(w, generation: generation), self.activePageToken == token else { return }
            self.activeNativeBack = nil
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
            guard let self = self, self.activeNativeBack == request else { return }
            self.activeNativeBack = nil
        }
    }

    @objc func handleLeftEdgeBack(_ recognizer: UIScreenEdgePanGestureRecognizer) {
        guard recognizer.state == .ended else { return }
        guard bridgeState.pageLoadStatus == .ready, !bridgeState.playerOpen else { return }
        let hostView = recognizer.view
        let translation = recognizer.translation(in: hostView)
        let velocity = recognizer.velocity(in: hostView)
        if (translation.x > 48 || velocity.x > 360) && translation.x > 16 && abs(translation.x) >= abs(translation.y) * 0.5 {
            dispatchOwnedBack()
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
        // The explicit edge route owns its physical gesture. WebKit's
        // back-forward history gesture is already disabled on the WKWebView.
        if gestureRecognizer is UIScreenEdgePanGestureRecognizer || otherGestureRecognizer is UIScreenEdgePanGestureRecognizer {
            return false
        }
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
                DispatchQueue.main.async { [weak self, weak attached] in
                    guard let self = self, let attached = attached,
                          self.isCurrent(attached, generation: messageGeneration),
                          self.activePageToken == token else { return }
                    self.bridgeState.applyWebShellState(payload)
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
            guard let mode = dict["mode"] as? String, let reason = dict["reason"] as? String else { return }
            let valid = (reason == "player-enter" && mode == "auto") ||
                (reason == "player-exit" && (mode == "portrait" || mode == "auto")) ||
                (reason == "user-fullscreen" && (mode == "landscape" || mode == "portrait"))
            guard valid else { return }
            DispatchQueue.main.async {
                guard self.isCurrent(attached, generation: messageGeneration), self.activePageToken == token else { return }
                if reason == "user-fullscreen" && !self.bridgeState.playerOpen { return }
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
        case "cloudAuthLogin":
            if let provider = dict["provider"] as? String {
                DispatchQueue.main.async { [weak self, weak attached] in
                    guard let self = self, let attached = attached,
                          self.isCurrent(attached, generation: messageGeneration),
                          self.activePageToken == token else { return }
                    self.presentCloudDriveAuth(provider: provider, webView: attached)
                }
            }
        case "setSystemVolume":
            if let vol = dict["volume"] as? Double, vol.isFinite {
                let clamped = Float(max(0.0, min(1.0, vol)))
                DispatchQueue.main.async { [weak self, weak attached] in
                    guard let self = self, let attached = attached,
                          self.isCurrent(attached, generation: messageGeneration),
                          self.activePageToken == token else { return }
                    BiroSystemVolumeController.shared.setVolume(clamped, in: attached.window)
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
        case "openAirPlayPicker":
            DispatchQueue.main.async { [weak self, weak attached] in
                guard let self = self, let attached = attached,
                      self.isCurrent(attached, generation: messageGeneration),
                      self.activePageToken == token,
                      let hostView = attached.window else { return }
                let cx = max(16, hostView.bounds.midX - 1)
                let cy = max(16, hostView.bounds.midY - 1)
                let picker = AVRoutePickerView(frame: CGRect(x: cx, y: cy, width: 2, height: 2))
                picker.prioritizesVideoDevices = true
                picker.alpha = 0.01
                picker.isUserInteractionEnabled = false
                hostView.addSubview(picker)
                for sub in picker.subviews {
                    if let btn = sub as? UIButton {
                        btn.sendActions(for: .touchUpInside)
                        break
                    }
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) {
                    picker.removeFromSuperview()
                }
            }
        case "shareUpdateIpa":
            guard let rawPath = dict["path"] as? String else { return }
            DispatchQueue.main.async { [weak self, weak attached] in
                guard let self = self, let attached = attached,
                      self.isCurrent(attached, generation: messageGeneration),
                      self.activePageToken == token,
                      let rootVC = attached.window?.rootViewController else { return }
                let fm = FileManager.default
                let baseDir = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                    ?? fm.urls(for: .cachesDirectory, in: .userDomainMask).first
                guard let allowedRoot = baseDir?.appendingPathComponent("Biro/updates", isDirectory: true).standardizedFileURL else { return }
                let fileURL = URL(fileURLWithPath: rawPath).standardizedFileURL
                guard fileURL.path.hasPrefix(allowedRoot.path + "/"),
                      fileURL.pathExtension.lowercased() == "ipa",
                      fm.fileExists(atPath: fileURL.path) else { return }
                let activity = UIActivityViewController(activityItems: [fileURL], applicationActivities: nil)
                var presenter = rootVC
                while let presented = presenter.presentedViewController { presenter = presented }
                if let pop = activity.popoverPresentationController {
                    pop.sourceView = presenter.view
                    pop.sourceRect = CGRect(x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 2, height: 2)
                    pop.permittedArrowDirections = []
                }
                presenter.present(activity, animated: true)
            }
        case "openSignerStore":
            guard let scheme = dict["scheme"] as? String,
                  ["altstore", "sidestore"].contains(scheme.lowercased()),
                  let sourceUrl = dict["sourceUrl"] as? String,
                  sourceUrl.hasPrefix("https://") else { return }
            DispatchQueue.main.async { [weak self, weak attached] in
                guard let self = self, let attached = attached,
                      self.isCurrent(attached, generation: messageGeneration),
                      self.activePageToken == token else { return }
                let encoded = sourceUrl.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? sourceUrl
                if let deepLink = URL(string: "\(scheme.lowercased())://source?url=\(encoded)"),
                   UIApplication.shared.canOpenURL(deepLink) {
                    UIApplication.shared.open(deepLink, options: [:], completionHandler: nil)
                } else {
                    UIPasteboard.general.string = sourceUrl
                    let label = scheme.lowercased() == "sidestore" ? "SideStore" : "AltStore"
                    attached.evaluateJavaScript(
                        "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'未检测到 \(label)，已复制更新源地址，可直接粘贴到自签工具'}));",
                        completionHandler: nil
                    )
                }
            }
        case "scanBonjourAirPlay":
            guard let reqId = dict["id"] as? Int, reqId > 0 else { return }
            BiroBonjourAirPlayScanner.scan(duration: 1.5) { [weak self, weak attached] devices in
                let result: String
                if let json = try? JSONSerialization.data(withJSONObject: devices),
                   let text = String(data: json, encoding: .utf8) {
                    result = text
                } else {
                    result = "[]"
                }
                guard let self = self, let attached = attached,
                      self.isCurrent(attached, generation: messageGeneration),
                      self.activePageToken == token, self.isBackend(attached.url) else { return }
                attached.evaluateJavaScript(
                    "window.__biroNativeAirPlayScanResolve && window.__biroNativeAirPlayScanResolve('\(token)', \(reqId), \(result));",
                    completionHandler: nil
                )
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

    private func presentCloudDriveAuth(provider: String, webView: WKWebView) {
        let prov = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let spec: (String, String, [String])? = {
            switch prov {
            case "quark": return ("夸克网盘", "https://pan.quark.cn/", ["quark.cn"])
            case "uc": return ("UC 网盘", "https://drive.uc.cn/", ["uc.cn"])
            case "baidu": return ("百度网盘", "https://pan.baidu.com/disk/main", ["baidu.com"])
            case "aliyun": return ("阿里云盘", "https://www.alipan.com/drive", ["alipan.com", "aliyundrive.com"])
            case "123": return ("123 云盘", "https://www.123pan.com/", ["123pan.com", "123684.com", "123865.com", "123912.com"])
            case "115": return ("115 网盘", "https://115.com/", ["115.com", "115cdn.com"])
            case "tianyi": return ("天翼云盘", "https://cloud.189.cn/", ["189.cn"])
            case "xunlei": return ("迅雷云盘", "https://pan.xunlei.com/", ["xunlei.com"])
            case "mobile": return ("移动云盘", "https://yun.139.com/", ["139.com"])
            case "pikpak": return ("PikPak", "https://mypikpak.com/", ["mypikpak.com", "pikpak.me"])
            default: return nil
            }
        }()
        guard let (label, loginUrl, domains) = spec,
              let url = URL(string: loginUrl),
              let rootVC = webView.window?.rootViewController else { return }
        var topVC = rootVC
        while let presented = topVC.presentedViewController { topVC = presented }
        let authVC = BiroCloudAuthViewController(provider: prov, label: label, loginURL: url, domains: domains) { [weak webView] captured in
            guard let webView = webView, !captured.isEmpty else { return }
            guard let pData = try? JSONSerialization.data(withJSONObject: [prov]),
                  let pArr = String(data: pData, encoding: .utf8),
                  let cData = try? JSONSerialization.data(withJSONObject: [captured]),
                  let cArr = String(data: cData, encoding: .utf8) else { return }
            let js = "window.__biroCloudAuthCaptured && window.__biroCloudAuthCaptured(\(pArr)[0], \(cArr)[0]);"
            DispatchQueue.main.async {
                webView.evaluateJavaScript(js, completionHandler: nil)
            }
        }
        let nav = UINavigationController(rootViewController: authVC)
        nav.modalPresentationStyle = .pageSheet
        topVC.present(nav, animated: true, completion: nil)
    }
}

private final class BiroSystemVolumeController {
    static let shared = BiroSystemVolumeController()
    private var volumeView: MPVolumeView?
    private weak var hostWindow: UIWindow?

    func setVolume(_ value: Float, in window: UIWindow?) {
        let clamped = max(0.0, min(1.0, value))
        if volumeView == nil {
            let vv = MPVolumeView(frame: CGRect(x: -1000, y: -1000, width: 100, height: 40))
            vv.alpha = 0.001
            vv.isUserInteractionEnabled = false
            volumeView = vv
        }
        if let vv = volumeView, let win = window, vv.superview == nil || hostWindow !== win {
            vv.removeFromSuperview()
            win.addSubview(vv)
            hostWindow = win
        }
        guard let vv = volumeView else { return }
        if let slider = vv.subviews.first(where: { $0 is UISlider }) as? UISlider {
            slider.setValue(clamped, animated: false)
            slider.sendActions(for: .valueChanged)
        }
    }
}

private final class BiroCloudAuthViewController: UIViewController, WKNavigationDelegate {
    private let provider: String
    private let label: String
    private let loginURL: URL
    private let domains: [String]
    private let onCapture: (String) -> Void
    private var webView: WKWebView!
    private var delivered = false

    init(provider: String, label: String, loginURL: URL, domains: [String], onCapture: @escaping (String) -> Void) {
        self.provider = provider
        self.label = label
        self.loginURL = loginURL
        self.domains = domains
        self.onCapture = onCapture
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) not supported") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        title = "授权登录 · \(label)"
        navigationItem.leftBarButtonItem = UIBarButtonItem(title: "取消", style: .plain, target: self, action: #selector(handleCancel))
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: "立即提取", style: .done, target: self, action: #selector(handleForceCapture))

        let cfg = WKWebViewConfiguration()
        cfg.websiteDataStore = .nonPersistent()
        webView = WKWebView(frame: .zero, configuration: cfg)
        webView.translatesAutoresizingMaskIntoConstraints = false
        webView.navigationDelegate = self
        webView.customUserAgent = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15"
        view.addSubview(webView)
        NSLayoutConstraint.activate([
            webView.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            webView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            webView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])
        webView.load(URLRequest(url: loginURL))
    }

    @objc private func handleCancel() {
        dismiss(animated: true, completion: nil)
    }

    @objc private func handleForceCapture() {
        tryCapture(force: true)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        tryCapture(force: false)
    }

    private func tryCapture(force: Bool) {
        guard !delivered else { return }
        webView.configuration.websiteDataStore.httpCookieStore.getAllCookies { [weak self] cookies in
            guard let self = self, !self.delivered else { return }
            var pairs: [(String, String)] = []
            for c in cookies {
                let dom = c.domain.trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
                if self.domains.contains(where: { dom == $0 || dom.hasSuffix(".\($0)") }) {
                    if let idx = pairs.firstIndex(where: { $0.0 == c.name }) {
                        pairs[idx].1 = c.value
                    } else {
                        pairs.append((c.name, c.value))
                    }
                }
            }
            let ck = pairs.map { "\($0.0)=\($0.1)" }.joined(separator: "; ")
            let tokenJS: String = {
                switch self.provider {
                case "123": return "(function(){try{return String(localStorage.getItem('authorToken')||'').replace(/^Bearer\\s+/i,'').trim();}catch(e){return '';}})()"
                case "aliyun": return "(function(){try{return String(JSON.parse(localStorage.getItem('token')||'{}').refresh_token||'').trim();}catch(e){return '';}})()"
                default: return "''"
                }
            }()
            self.webView.evaluateJavaScript(tokenJS) { [weak self] res, _ in
                guard let self = self, !self.delivered else { return }
                let tok = (res as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                let cred: String? = {
                    switch self.provider {
                    case "quark", "uc":
                        return (ck.contains("__pus=") || ck.contains("__puus=") || (force && !ck.isEmpty)) ? ck : nil
                    case "baidu":
                        return ((ck.contains("BDUSS=") && ck.contains("STOKEN=")) || (force && !ck.isEmpty)) ? ck : nil
                    case "123":
                        if tok.count >= 16 { return tok }
                        if force && !tok.isEmpty { return tok }
                        return (force && !ck.isEmpty) ? ck : nil
                    case "aliyun":
                        return tok.count >= 16 ? tok : nil
                    case "115":
                        return ((ck.contains("UID=") && ck.contains("CID=") && ck.contains("SEID=")) || (force && !ck.isEmpty)) ? ck : nil
                    case "tianyi":
                        return (ck.contains("COOKIE_LOGIN_USER=") || (force && !ck.isEmpty)) ? ck : nil
                    default:
                        if !tok.isEmpty { return tok }
                        return (force && !ck.isEmpty) ? ck : nil
                    }
                }()
                if let valid = cred, !valid.isEmpty {
                    self.delivered = true
                    self.dismiss(animated: true) {
                        self.onCapture(valid)
                    }
                }
            }
        }
    }
}
