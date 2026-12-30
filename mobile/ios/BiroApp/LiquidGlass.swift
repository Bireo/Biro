import SwiftUI
import UIKit
import WebKit

/// Single source of truth for whether the app was compiled with Xcode 26 SDK
/// and is running on iOS 26 / iPadOS 26+ where Apple's system Liquid Glass APIs exist.
enum BiroLiquidGlassCapabilities {
    static var systemGlassAvailable: Bool {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) { return true }
        #endif
        return false
    }
}

/// Authentic Apple `UITabBarController` Shell hosting ONE persistent `WKWebView`.
/// - On iOS 26+ iPhone (Plan B): 5 first-level tabs (`发现 / 分类 / AI短剧 / 片库 / 我的`)
///   render Apple's 100% genuine system Liquid Glass floating capsule with true optical
///   magnifying lens dragging, automatic adaptive light/dark legibility, and zero More overflow.
/// - On iPadOS 26+ iPad: renders Apple's native iPadOS 26 Liquid Glass floating top TabBar.
/// - On iOS 16–18 iPhone: renders Apple's clean minimalist opaque native `UITabBar`.
struct BiroNativeLiquidTabShell: UIViewControllerRepresentable {
    let url: URL
    let isIpad: Bool
    @ObservedObject var bridgeState: BiroWebBridgeState
    let showTabBar: Bool

    static let phoneTabs: [(key: String, title: String, icon: String, selectedIcon: String)] = [
        ("home", "发现", "sparkles", "sparkles"),
        ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
        ("ai_short_drama", "AI短剧", "film", "film.fill"),
        ("library", "片库", "film.stack", "film.stack.fill"),
        ("profile", "我的", "person", "person.fill")
    ]

    static let ipadTabs: [(key: String, title: String, icon: String, selectedIcon: String)] = [
        ("home", "发现", "sparkles", "sparkles"),
        ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
        ("ai_short_drama", "AI短剧", "film", "film.fill"),
        ("movie", "电影", "popcorn", "popcorn.fill"),
        ("series", "剧集", "tv", "tv.fill"),
        ("anime", "动漫", "paintbrush.pointed", "paintbrush.pointed.fill"),
        ("variety", "综艺", "mic", "mic.fill"),
        ("calendar", "新番", "calendar", "calendar"),
        ("library", "片库", "film.stack", "film.stack.fill")
    ]

    func makeCoordinator() -> Coordinator {
        Coordinator(bridgeState: bridgeState, isIpad: isIpad)
    }

    func makeUIViewController(context: Context) -> UITabBarController {
        let tabController = BiroPersistentWebTabController(isIpad: isIpad)
        tabController.delegate = context.coordinator

        let tabs = isIpad ? Self.ipadTabs : Self.phoneTabs
        let vcs: [UIViewController] = tabs.enumerated().map { idx, item in
            let vc = UIViewController()
            vc.view.backgroundColor = .clear
            vc.view.isUserInteractionEnabled = true
            vc.edgesForExtendedLayout = .all
            vc.extendedLayoutIncludesOpaqueBars = true
            let img = UIImage(systemName: item.icon)
            let selImg = UIImage(systemName: item.selectedIcon)
            vc.tabBarItem = UITabBarItem(title: item.title, image: img, selectedImage: selImg)
            vc.tabBarItem.tag = idx
            vc.tabBarItem.accessibilityIdentifier = "biro.native.tab.\(item.key)"
            return vc
        }

        tabController.viewControllers = vcs
        let initialKey = isIpad ? bridgeState.activeView : bridgeState.activeTab
        tabController.selectedIndex = context.coordinator.indexForKey(initialKey)

        let webView = BiroWebViewFactory.createWebView(
            url: url,
            isIpad: isIpad,
            bridgeState: bridgeState,
            coordinator: context.coordinator.webCoordinator
        )
        tabController.attachPersistentWebView(webView)
        tabController.applyTheme(isDark: bridgeState.isDarkTheme)
        tabController.setBarVisible(showTabBar, animated: false)
        context.coordinator.tabController = tabController
        return tabController
    }

    static func dismantleUIViewController(_ uiViewController: UITabBarController, coordinator: Coordinator) {
        coordinator.webCoordinator.detachPlatformSignals()
    }

    func updateUIViewController(_ uiViewController: UITabBarController, context: Context) {
        guard let host = uiViewController as? BiroPersistentWebTabController else { return }
        host.applyTheme(isDark: bridgeState.isDarkTheme)
        host.setBarVisible(showTabBar, animated: true)

        let activeKey = isIpad ? bridgeState.activeView : bridgeState.activeTab
        let targetIdx = context.coordinator.indexForKey(activeKey)
        if let count = host.viewControllers?.count, targetIdx >= 0 && targetIdx < count, host.selectedIndex != targetIdx {
            context.coordinator.suppressNextDelegate = true
            host.selectedIndex = targetIdx
            context.coordinator.suppressNextDelegate = false
        }
        host.reparentWebView(to: host.selectedViewController)
        context.coordinator.webCoordinator.refreshPlatformSignals()
    }

    final class Coordinator: NSObject, UITabBarControllerDelegate {
        let bridgeState: BiroWebBridgeState
        let webCoordinator: BiroWebCoordinator
        weak var tabController: BiroPersistentWebTabController?
        var suppressNextDelegate = false
        private let isIpad: Bool
        private let tabKeys: [String]

        init(bridgeState: BiroWebBridgeState, isIpad: Bool) {
            self.bridgeState = bridgeState
            self.isIpad = isIpad
            self.tabKeys = (isIpad ? BiroNativeLiquidTabShell.ipadTabs : BiroNativeLiquidTabShell.phoneTabs).map(\.key)
            self.webCoordinator = BiroWebCoordinator(bridgeState: bridgeState)
        }

        func indexForKey(_ raw: String) -> Int {
            if isIpad {
                if let idx = tabKeys.firstIndex(of: raw) { return idx }
                return 0
            }
            let norm: String
            switch raw {
            case "settings": norm = "profile"
            case "movie", "series", "anime", "variety", "calendar": norm = "all"
            default: norm = raw
            }
            return tabKeys.firstIndex(of: norm) ?? 0
        }

        func tabBarController(_ tabBarController: UITabBarController, didSelect viewController: UIViewController) {
            (tabBarController as? BiroPersistentWebTabController)?.reparentWebView(to: viewController)
            guard !suppressNextDelegate else { return }
            let idx = tabBarController.selectedIndex
            guard idx >= 0 && idx < tabKeys.count else { return }
            let key = tabKeys[idx]
            let current = isIpad ? bridgeState.activeView : bridgeState.activeTab
            if key != current {
                bridgeState.navigateTo(key)
            }
        }
    }
}

/// Custom `UITabBarController` keeping the single persistent `WKWebView` cleanly reparented
/// inside the active child VC so Apple's native iOS 26 / iPadOS 26 Liquid Glass tab bar
/// always floats cleanly on top with real system vibrancy and zero WebView reloads.
final class BiroPersistentWebTabController: UITabBarController {
    private let isIpad: Bool
    private var persistentWebView: UIView?
    private var webViewConstraints: [NSLayoutConstraint] = []
    private var lastBarVisible: Bool = true
    private var lastAppliedDark: Bool?

    init(isIpad: Bool) {
        self.isIpad = isIpad
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        if #available(iOS 18.0, *), isIpad {
            mode = .tabBar
        }
        configureTabBarAppearance(isDark: true)
    }

    private func configureTabBarAppearance(isDark: Bool) {
        // On iOS 26 / iPadOS 26+, DO NOT override UITabBarAppearance background so Apple
        // renders 100% genuine system Liquid Glass with adaptive legibility and optical lens!
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            tabBar.tintColor = isDark
                ? UIColor(red: 0.039, green: 0.518, blue: 1.0, alpha: 1.0)
                : UIColor.systemBlue
            tabBar.unselectedItemTintColor = nil
            return
        }
        #endif

        // Pre-iOS 26: Pure Apple minimalist solid native UITabBar (zero fake blur overhead)
        let appearance = UITabBarAppearance()
        appearance.configureWithOpaqueBackground()
        appearance.backgroundColor = isDark
            ? UIColor(red: 0.07, green: 0.07, blue: 0.08, alpha: 1.0)
            : UIColor.white
        appearance.shadowColor = isDark
            ? UIColor.white.withAlphaComponent(0.10)
            : UIColor.black.withAlphaComponent(0.10)

        let activeColor = isDark
            ? UIColor(red: 0.039, green: 0.518, blue: 1.0, alpha: 1.0)
            : UIColor.systemBlue
        let idleColor = isDark
            ? UIColor.white.withAlphaComponent(0.62)
            : UIColor.black.withAlphaComponent(0.54)

        for layout in [appearance.stackedLayoutAppearance, appearance.inlineLayoutAppearance, appearance.compactInlineLayoutAppearance] {
            layout.selected.iconColor = activeColor
            layout.selected.titleTextAttributes = [.foregroundColor: activeColor]
            layout.normal.iconColor = idleColor
            layout.normal.titleTextAttributes = [.foregroundColor: idleColor]
        }

        tabBar.standardAppearance = appearance
        tabBar.scrollEdgeAppearance = appearance
        tabBar.tintColor = activeColor
        tabBar.unselectedItemTintColor = idleColor
    }

    func attachPersistentWebView(_ webView: UIView) {
        persistentWebView = webView
        reparentWebView(to: selectedViewController ?? viewControllers?.first)
    }

    func reparentWebView(to targetVC: UIViewController?) {
        guard let webView = persistentWebView, let targetView = targetVC?.view else { return }
        if webView.superview === targetView { return }

        NSLayoutConstraint.deactivate(webViewConstraints)
        webViewConstraints.removeAll()
        webView.removeFromSuperview()
        webView.translatesAutoresizingMaskIntoConstraints = false
        targetView.addSubview(webView)
        let constraints = [
            webView.topAnchor.constraint(equalTo: targetView.topAnchor),
            webView.bottomAnchor.constraint(equalTo: targetView.bottomAnchor),
            webView.leadingAnchor.constraint(equalTo: targetView.leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: targetView.trailingAnchor),
        ]
        NSLayoutConstraint.activate(constraints)
        webViewConstraints = constraints
    }

    func applyTheme(isDark: Bool) {
        guard lastAppliedDark != isDark else { return }
        lastAppliedDark = isDark
        overrideUserInterfaceStyle = isDark ? .dark : .light
        let bg = isDark
            ? UIColor.black
            : UIColor(red: 0.949, green: 0.949, blue: 0.969, alpha: 1.0)
        view.backgroundColor = bg
        if let wv = persistentWebView as? WKWebView {
            wv.backgroundColor = bg
            wv.scrollView.backgroundColor = bg
        }
        configureTabBarAppearance(isDark: isDark)
    }

    func setBarVisible(_ visible: Bool, animated: Bool) {
        guard visible != lastBarVisible || !animated else { return }
        lastBarVisible = visible
        if #available(iOS 18.0, *) {
            setTabBarHidden(!visible, animated: animated)
        } else {
            tabBar.isHidden = !visible
        }
    }
}

/// Native iPadOS < 26 bottom Dock: preserves all 9 first-level destinations with
/// clean native `.regularMaterial` (no `Color.clear` ZStack compositing bug) and
/// crisp high-contrast labels. iPadOS 26+ uses Apple's native `BiroNativeLiquidTabShell`.
struct BiroIpadBottomGlassDock: View {
    let activeView: String
    let isDark: Bool
    let onSelect: (String) -> Void

    private struct PhysicalTouch {
        let x: CGFloat
        let stretch: CGFloat
    }
    @GestureState private var physicalTouch: PhysicalTouch? = nil
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @ScaledMetric(relativeTo: .caption2) private var minimumItemWidth: CGFloat = 54
    private let coordinateName = "biro-ipad-bottom-dock"
    private let inset: CGFloat = 4
    private let dockHeight: CGFloat = 58
    private let items: [(key: String, title: String, icon: String, selectedIcon: String)] = [
        ("home", "首页", "sparkles", "sparkles"),
        ("all", "全部", "square.grid.2x2", "square.grid.2x2.fill"),
        ("ai_short_drama", "AI短剧", "film", "film.fill"),
        ("movie", "电影", "popcorn", "popcorn.fill"),
        ("series", "剧集", "tv", "tv.fill"),
        ("anime", "动漫", "paintbrush.pointed", "paintbrush.pointed.fill"),
        ("variety", "综艺", "mic", "mic.fill"),
        ("calendar", "日历", "calendar", "calendar"),
        ("library", "片库", "film.stack", "film.stack.fill")
    ]

    private var activeKey: String? {
        items.contains(where: { $0.key == activeView }) ? activeView : nil
    }
    private var restingIndex: Int? {
        items.firstIndex(where: { $0.key == activeView })
    }

    private func select(_ key: String) {
        if key != activeView { onSelect(key) }
    }

    var body: some View {
        GeometryReader { geometry in
            let available = max(1, geometry.size.width)
            let viewportWidth = min(740, available)
            let minItem = max(44, min(88, minimumItemWidth))
            let contentWidth = max(viewportWidth, CGFloat(items.count) * minItem + 2 * inset)
            let narrow = contentWidth > viewportWidth + 0.5
            HStack(spacing: 0) {
                Spacer(minLength: 0)
                if narrow {
                    ScrollViewReader { reader in
                        ScrollView(.horizontal, showsIndicators: false) {
                            dockSurface(width: contentWidth, narrow: true)
                        }
                        .frame(width: viewportWidth, height: dockHeight)
                        .clipShape(Capsule())
                        .onAppear {
                            if let key = activeKey { reader.scrollTo(key, anchor: .center) }
                        }
                        .onChange(of: activeKey) { key in
                            guard let key = key else { return }
                            if reduceMotion {
                                reader.scrollTo(key, anchor: .center)
                            } else {
                                withAnimation(.easeOut(duration: 0.22)) {
                                    reader.scrollTo(key, anchor: .center)
                                }
                            }
                        }
                    }
                } else {
                    dockSurface(width: contentWidth, narrow: false)
                }
                Spacer(minLength: 0)
            }
        }
        .frame(height: dockHeight)
        .padding(.horizontal, 14)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("底部导航")
        .accessibilityIdentifier("biro.native.ipad.dock")
    }

    private func selectionGeometry(width: CGFloat, touch: CGFloat?) -> (x: CGFloat, index: Int) {
        let itemW = max(1, (width - inset * 2) / CGFloat(items.count))
        let maxX = max(0, width - inset * 2 - itemW)
        let rest = CGFloat(restingIndex ?? 0) * itemW
        let raw = touch.map { $0 - inset - itemW * 0.5 } ?? rest
        let x = max(0, min(maxX, raw))
        return (x, max(0, min(items.count - 1, Int(round(x / itemW)))))
    }

    private func scrub(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(coordinateName))
            .updating($physicalTouch) { value, state, transaction in
                let lifting = state == nil
                let predictedTravel = abs(value.predictedEndTranslation.width - value.translation.width)
                let elasticity: CGFloat = reduceMotion ? 0 : min(0.10, predictedTravel * 0.0014)
                state = PhysicalTouch(x: value.location.x, stretch: 1 + elasticity)
                transaction.animation = lifting && !reduceMotion
                    ? .spring(response: 0.18, dampingFraction: 0.80)
                    : nil
            }
            .onEnded { value in
                let target = selectionGeometry(width: width, touch: value.location.x).index
                select(items[target].key)
            }
    }

    private func dockSurface(width: CGFloat, narrow: Bool) -> some View {
        let itemW = max(1, (width - inset * 2) / CGFloat(items.count))
        let lensH = dockHeight - inset * 2
        let touching = physicalTouch != nil
        let position = selectionGeometry(width: width, touch: physicalTouch?.x)
        let selectedIndex: Int? = touching ? position.index : restingIndex
        let stretch = reduceMotion ? 1 : (physicalTouch?.stretch ?? 1)
        let elasticWidth = min(width - 2 * inset, itemW * stretch)
        let elasticHeight = lensH * (1 - (stretch - 1) * 0.18)
        let elasticX = max(inset, min(width - inset - elasticWidth,
            inset + position.x + (itemW - elasticWidth) * 0.5))

        return ZStack(alignment: .leading) {
            if selectedIndex != nil {
                Capsule()
                    .fill(isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.08))
                    .frame(width: elasticWidth, height: elasticHeight)
                    .offset(x: elasticX)
                    .accessibilityHidden(true)
                    .allowsHitTesting(false)
            }

            HStack(spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    let selected = selectedIndex == index
                    Button {
                        select(item.key)
                    } label: {
                        VStack(spacing: 2) {
                            Image(systemName: selected ? item.selectedIcon : item.icon)
                                .font(.system(size: 17, weight: selected ? .semibold : .medium))
                            Text(item.title)
                                .font(.caption2.weight(selected ? .semibold : .medium))
                                .lineLimit(1)
                                .minimumScaleFactor(0.76)
                        }
                        .foregroundStyle(selected
                            ? (isDark ? Color(red: 0.039, green: 0.518, blue: 1.0) : Color(red: 0.0, green: 0.48, blue: 1.0))
                            : (isDark ? Color.white.opacity(0.84) : Color(red: 0.08, green: 0.09, blue: 0.12)))
                        .frame(width: itemW, height: lensH)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(BiroIpadDockFallbackPressStyle(enabled: !reduceMotion))
                    .id(item.key)
                    .accessibilityLabel(item.title)
                    .accessibilityIdentifier("biro.native.ipad.tab.\(item.key)")
                    .accessibilityAddTraits(restingIndex == index ? .isSelected : [])
                    .highPriorityGesture(scrub(width: width), including: narrow && restingIndex == index ? .all : .none)
                }
            }
            .padding(.horizontal, inset)
        }
        .frame(width: width, height: dockHeight, alignment: .leading)
        .background {
            ZStack {
                Capsule().fill(.regularMaterial)
                Capsule().fill(isDark
                    ? Color(red: 0.08, green: 0.09, blue: 0.11).opacity(reduceTransparency ? 1 : 0.55)
                    : Color.white.opacity(reduceTransparency ? 1 : 0.52))
            }
        }
        .overlay {
            Capsule().strokeBorder(isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.08), lineWidth: 0.5)
        }
        .shadow(color: Color.black.opacity(isDark ? 0.36 : 0.10), radius: 14, x: 0, y: 6)
        .contentShape(Capsule())
        .coordinateSpace(name: coordinateName)
        .highPriorityGesture(scrub(width: width), including: narrow ? .none : .all)
        .animation(reduceMotion ? nil : .spring(response: 0.28, dampingFraction: 0.78), value: touching)
        .animation(reduceMotion || touching ? nil : .spring(response: 0.30, dampingFraction: 0.82), value: restingIndex)
    }
}

private struct BiroIpadDockFallbackPressStyle: ButtonStyle {
    let enabled: Bool
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(enabled && configuration.isPressed ? 0.94 : 1)
            .animation(enabled ? .spring(response: 0.22, dampingFraction: 0.76) : nil,
                       value: configuration.isPressed)
    }
}
