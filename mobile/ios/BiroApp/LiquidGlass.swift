import SwiftUI
import UIKit
import WebKit

/// A single source of truth for a build that can actually call the public
/// iOS 26 system Liquid Glass API. OS version alone is not enough when an app
/// was built by an older compiler/SDK.
enum BiroLiquidGlassCapabilities {
    static var systemGlassAvailable: Bool {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) { return true }
        #endif
        return false
    }
}

/// Authentic iOS 26+ Liquid Glass modifier using Apple's official `.glassEffect` API
/// on Xcode 26 / iOS 26+ with optical Q-bounce specular `.ultraThinMaterial` fallback on iOS 16–18.
struct BiroLiquidGlassModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    let isDark: Bool
    let interactive: Bool

    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            content
                .glassEffect(
                    interactive ? .regular.interactive() : .regular,
                    in: shape
                )
        } else {
            fallbackGlass(content)
        }
        #else
        fallbackGlass(content)
        #endif
    }

    @ViewBuilder
    private func fallbackGlass(_ content: Content) -> some View {
        if isDark {
            content
                .background {
                    ZStack {
                        shape.fill(.ultraThinMaterial)
                        shape.fill(
                            LinearGradient(
                                colors: [
                                    Color(red: 0.14, green: 0.16, blue: 0.22).opacity(0.76),
                                    Color(red: 0.06, green: 0.08, blue: 0.12).opacity(0.68)
                                ],
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                    }
                }
                .overlay {
                    shape.strokeBorder(
                        LinearGradient(
                            colors: [
                                Color.white.opacity(0.32),
                                Color.white.opacity(0.12)
                            ],
                            startPoint: .top,
                            endPoint: .bottom
                        ),
                        lineWidth: 0.75
                    )
                }
                .shadow(color: Color.black.opacity(0.42), radius: 18, x: 0, y: 8)
                .environment(\.colorScheme, .dark)
        } else {
            content
                .background {
                    ZStack {
                        shape.fill(.ultraThinMaterial)
                        shape.fill(Color.white.opacity(0.76))
                    }
                }
                .overlay {
                    shape.strokeBorder(Color.white.opacity(0.92), lineWidth: 0.85)
                }
                .shadow(color: Color.black.opacity(0.10), radius: 16, x: 0, y: 6)
                .environment(\.colorScheme, .light)
        }
    }
}

/// Wraps grouped controls in Apple's official iOS 26 `GlassEffectContainer` for real-time optical glass morphing.
struct BiroGlassContainer<Content: View>: View {
    var spacing: CGFloat = 10
    @ViewBuilder let content: () -> Content

    var body: some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            GlassEffectContainer(spacing: spacing) {
                content()
            }
        } else {
            content()
        }
        #else
        content()
        #endif
    }
}

extension View {
    func biroLiquidGlass<S: InsettableShape>(
        in shape: S,
        isDark: Bool,
        interactive: Bool = true
    ) -> some View {
        modifier(BiroLiquidGlassModifier(shape: shape, isDark: isDark, interactive: interactive))
    }

    @ViewBuilder
    func biroGlassId(_ id: String, in namespace: Namespace.ID) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            self.glassEffectID(id, in: namespace)
        } else {
            self
        }
        #else
        self
        #endif
    }
}

/// Authentic Apple iOS 26+ Native `UITabBarController` Shell hosting ONE persistent `WKWebView`.
/// Recompiling with Xcode 26 automatically activates Apple's 100% genuine system Liquid Glass
/// floating capsule tab bar — complete with real continuous linear finger-drag lens scrubbing,
/// optical refraction magnification, adaptive dark/light specular rim, and ZERO double borders!
struct BiroNativeLiquidTabShell: UIViewControllerRepresentable {
    let url: URL
    let isIpad: Bool
    @ObservedObject var bridgeState: BiroWebBridgeState
    let showTabBar: Bool

    func makeCoordinator() -> Coordinator {
        Coordinator(bridgeState: bridgeState)
    }

    func makeUIViewController(context: Context) -> UITabBarController {
        let tabController = BiroPersistentWebTabController()
        tabController.delegate = context.coordinator

        let tabs: [(key: String, title: String, icon: String, selectedIcon: String)] = [
            ("home", "发现", "sparkles", "sparkles"),
            ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
            ("calendar", "新番", "calendar", "calendar"),
            ("library", "片库", "film.stack", "film.stack.fill"),
            ("profile", "我的", "person", "person.fill")
        ]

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
            return vc
        }

        tabController.viewControllers = vcs
        tabController.selectedIndex = context.coordinator.indexForTab(bridgeState.activeTab)

        // Mount ONE persistent Biro WKWebView inside the active tab's child VC view so
        // UITabBarController keeps its native iOS 26 floating Liquid Glass capsule on top
        // while tab switches reparent the single WKWebView instantaneously with zero reload.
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

        let targetIdx = context.coordinator.indexForTab(bridgeState.activeTab)
        if host.selectedIndex != targetIdx {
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

        private let tabKeys = ["home", "all", "calendar", "library", "profile"]

        init(bridgeState: BiroWebBridgeState) {
            self.bridgeState = bridgeState
            self.webCoordinator = BiroWebCoordinator(bridgeState: bridgeState)
        }

        func indexForTab(_ tab: String) -> Int {
            let norm = tab == "settings" ? "profile" : tab
            return tabKeys.firstIndex(of: norm) ?? 0
        }

        func tabBarController(_ tabBarController: UITabBarController, didSelect viewController: UIViewController) {
            (tabBarController as? BiroPersistentWebTabController)?.reparentWebView(to: viewController)
            guard !suppressNextDelegate else { return }
            let idx = tabBarController.selectedIndex
            guard idx >= 0 && idx < tabKeys.count else { return }
            let key = tabKeys[idx]
            bridgeState.navigateTo(key)
        }
    }
}

/// Custom UITabBarController subclass keeping the single persistent WKWebView cleanly reparented
/// inside the active child UIViewController so Apple's iOS 26 Liquid Glass tab container stays on top.
final class BiroPersistentWebTabController: UITabBarController {
    private var persistentWebView: UIView?
    private var webViewConstraints: [NSLayoutConstraint] = []
    private var lastBarVisible: Bool = true

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.02, green: 0.024, blue: 0.032, alpha: 1.0)
        // On iOS 26+, leave UITabBarAppearance untouched so Apple renders the 100% genuine
        // floating Liquid Glass capsule with real continuous drag refraction lens!
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            tabBar.tintColor = .systemBlue
        } else {
            let appearance = UITabBarAppearance()
            appearance.configureWithDefaultBackground()
            tabBar.standardAppearance = appearance
            tabBar.scrollEdgeAppearance = appearance
            tabBar.tintColor = .systemBlue
        }
        #else
        let appearance = UITabBarAppearance()
        appearance.configureWithDefaultBackground()
        tabBar.standardAppearance = appearance
        tabBar.scrollEdgeAppearance = appearance
        tabBar.tintColor = .systemBlue
        #endif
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
        overrideUserInterfaceStyle = isDark ? .dark : .light
        let bg = isDark
            ? UIColor(red: 0.02, green: 0.024, blue: 0.032, alpha: 1.0)
            : UIColor(red: 0.96, green: 0.96, blue: 0.97, alpha: 1.0)
        view.backgroundColor = bg
        if let wv = persistentWebView as? WKWebView {
            wv.backgroundColor = bg
            wv.scrollView.backgroundColor = bg
        }
        tabBar.tintColor = isDark
            ? UIColor(red: 0.16, green: 0.62, blue: 1.0, alpha: 1.0)
            : UIColor.systemBlue
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            // Preserve Apple's native iOS 26 adaptive glass contrast for unselected icons
            tabBar.unselectedItemTintColor = nil
        } else {
            tabBar.unselectedItemTintColor = isDark
                ? UIColor.white.withAlphaComponent(0.72)
                : UIColor(red: 0.06, green: 0.07, blue: 0.10, alpha: 0.72)
        }
        #else
        tabBar.unselectedItemTintColor = isDark
            ? UIColor.white.withAlphaComponent(0.72)
            : UIColor(red: 0.06, green: 0.07, blue: 0.10, alpha: 0.72)
        #endif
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

/// Native iOS 26 / iOS 27+ Liquid Glass Circular Back Button (with Q-bounce fallback on iOS 16–18).
struct BiroGlassBackCircleButton: View {
    let isDark: Bool
    let action: () -> Void

    var body: some View {
        Button {
            action()
        } label: {
            Image(systemName: "chevron.left")
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(isDark ? Color.white : Color(red: 0.08, green: 0.09, blue: 0.12))
                .frame(width: 40, height: 40)
                .contentShape(Circle())
                .biroLiquidGlass(in: Circle(), isDark: isDark, interactive: true)
        }
        .biroGlassCircleButtonStyle()
        .accessibilityLabel(Text("返回"))
        .accessibilityIdentifier("biro.native.detail.back")
    }
}

/// Native iOS 26 / iOS 27+ Liquid Glass Circular Search Button (top-right on iPhone).
struct BiroGlassSearchCircleButton: View {
    let isDark: Bool
    let action: () -> Void

    var body: some View {
        Button {
            action()
        } label: {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(isDark ? Color.white : Color(red: 0.08, green: 0.09, blue: 0.12))
                .frame(width: 38, height: 38)
                .contentShape(Circle())
                .biroLiquidGlass(in: Circle(), isDark: isDark, interactive: true)
        }
        .biroGlassCircleButtonStyle()
        .accessibilityLabel(Text("搜索"))
        .accessibilityIdentifier("biro.native.search")
    }
}

private extension View {
    @ViewBuilder
    func biroGlassCircleButtonStyle() -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            self.buttonStyle(.plain)
        } else {
            self.buttonStyle(BiroJellyButtonStyle())
        }
        #else
        self.buttonStyle(BiroJellyButtonStyle())
        #endif
    }
}

/// Native iPad bottom Dock: nine original first-level destinations, with
/// separate global search/profile actions remaining in the web header.
/// iOS 26+ uses one stable Apple glass plane; earlier OSes use native material.
struct BiroIpadBottomGlassDock: View {
    let activeView: String
    let isDark: Bool
    let onSelect: (String) -> Void

    @Namespace private var dockGlassNS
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
        // A selected tab already owns the page. Do not restart its feed or
        // send a duplicate bridge navigation just because the lens was tapped.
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
                            materialSurface(width: contentWidth, narrow: true)
                        }
                        .frame(width: viewportWidth, height: dockHeight)
                        .clipShape(Capsule())
                        // The selected button scrubs the lens; other buttons
                        // remain normal native taps and permit horizontal scrolling.
                        // Programmatic scroll only follows an actual destination change.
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
                    materialSurface(width: contentWidth, narrow: false)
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

    @ViewBuilder
    private func materialSurface(width: CGFloat, narrow: Bool) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            GlassEffectContainer(spacing: 0) {
                surface(width: width, narrow: narrow)
            }
        } else {
            surface(width: width, narrow: narrow)
        }
        #else
        surface(width: width, narrow: narrow)
        #endif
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
                // One short lift spring on actual touch-down, then direct
                // geometry on every physical finger update. No per-frame
                // animation, async route work, or velocity-driven Web bridge.
                let lifting = state == nil
                let predictedTravel = abs(value.predictedEndTranslation.width - value.translation.width)
                let elasticity: CGFloat = reduceMotion ? 0 : min(0.12, predictedTravel * 0.0016)
                state = PhysicalTouch(x: value.location.x, stretch: 1 + elasticity)
                transaction.animation = lifting && !reduceMotion
                    ? .spring(response: 0.18, dampingFraction: 0.78)
                    : nil
            }
            .onEnded { value in
                let target = selectionGeometry(width: width, touch: value.location.x).index
                select(items[target].key)
            }
    }

    private func surface(width: CGFloat, narrow: Bool) -> some View {
        let itemW = max(1, (width - inset * 2) / CGFloat(items.count))
        let lensH = dockHeight - inset * 2
        let touching = physicalTouch != nil
        let position = selectionGeometry(width: width, touch: physicalTouch?.x)
        let selectedIndex: Int? = touching ? position.index : restingIndex
        let stretch = reduceMotion ? 1 : (physicalTouch?.stretch ?? 1)
        let elasticWidth = min(width - 2 * inset, itemW * stretch)
        let elasticHeight = lensH * (1 - (stretch - 1) * 0.20)
        // Keep the lens center aligned with its linear selection geometry,
        // except at the safe physical edges where the shape must be contained.
        let elasticX = max(inset, min(width - inset - elasticWidth,
            inset + position.x + (itemW - elasticWidth) * 0.5))
        return ZStack(alignment: .leading) {
            materialPlane(width: width, lensWidth: elasticWidth, lensHeight: elasticHeight,
                          touching: touching, x: elasticX)
                .accessibilityHidden(true)
            // Real buttons stay above the material in hit-test order. The
            // official interactive glass itself is not replaced by a CSS layer.

            // A single true glass element at rest; selected tint is a plain
            // capsule, not a second competing glass layer. Legacy material
            // keeps the same touch geometry and plain tint.
            if selectedIndex != nil && (!touching || !BiroLiquidGlassCapabilities.systemGlassAvailable) {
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
                            ? (isDark ? Color(red: 0.25, green: 0.65, blue: 1.0) : Color(red: 0.0, green: 0.48, blue: 1.0))
                            : (isDark ? Color.white.opacity(0.74) : Color(red: 0.06, green: 0.07, blue: 0.10)))
                        .frame(width: itemW, height: lensH)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(BiroIpadDockFallbackPressStyle(enabled: !BiroLiquidGlassCapabilities.systemGlassAvailable && !reduceMotion))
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
        .contentShape(Capsule())
        .coordinateSpace(name: coordinateName)
        .highPriorityGesture(scrub(width: width), including: narrow ? .none : .all)
        .animation(reduceMotion ? nil : .spring(response: 0.29, dampingFraction: 0.75), value: touching)
        .animation(reduceMotion || touching ? nil : .spring(response: 0.31, dampingFraction: 0.80), value: restingIndex)
    }

    @ViewBuilder
    private func materialPlane(width: CGFloat, lensWidth: CGFloat, lensHeight: CGFloat, touching: Bool, x: CGFloat) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            ZStack(alignment: .leading) {
                if touching {
                    Capsule()
                        .fill(isDark ? Color(red: 0.08, green: 0.10, blue: 0.14).opacity(reduceTransparency ? 1 : 0.74)
                              : Color.white.opacity(reduceTransparency ? 1 : 0.78))
                        .frame(width: width, height: dockHeight)
                }
                Color.clear
                    .frame(width: touching ? lensWidth : width, height: touching ? lensHeight : dockHeight)
                    .contentShape(Capsule())
                    .glassEffect(.regular.interactive(), in: Capsule())
                    .glassEffectID("biro-ipad-bottom-dock-plane", in: dockGlassNS)
                    .offset(x: touching ? x : 0)
            }
            .frame(width: width, height: dockHeight, alignment: .leading)
        } else {
            fallbackPlane(width: width)
        }
        #else
        fallbackPlane(width: width)
        #endif
    }

    private func fallbackPlane(width: CGFloat) -> some View {
        ZStack {
            Capsule().fill(.regularMaterial)
            Capsule().fill(isDark
                ? Color.black.opacity(reduceTransparency ? 1 : 0.30)
                : Color.white.opacity(reduceTransparency ? 1 : 0.25))
        }
        .frame(width: width, height: dockHeight)
    }
}

// Older iPadOS native Material only: a lightweight press approximation for
// ordinary taps (including non-selected narrow scroll items). System Liquid
// Glass uses its own genuine interactive effect, no extra spring button scale.
private struct BiroIpadDockFallbackPressStyle: ButtonStyle {
    let enabled: Bool
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(enabled && configuration.isPressed ? 0.94 : 1)
            .animation(enabled ? .spring(response: 0.22, dampingFraction: 0.76) : nil,
                       value: configuration.isPressed)
    }
}

/// Q-bounce jelly spring tactile button style.
struct BiroJellyButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(
                x: configuration.isPressed ? 0.92 : 1.0,
                y: configuration.isPressed ? 0.96 : 1.0
            )
            .animation(.spring(response: 0.28, dampingFraction: 0.58), value: configuration.isPressed)
    }
}

/// Six-destination linear-scrubbing glass tab bar. The existing material uses
/// Apple's system glassEffect on iOS 26+ and the established material fallback on older iOS.
struct BiroLiquidGlassTabBar: View {
    let activeTab: String
    let isDark: Bool
    let onSelect: (String) -> Void

    @State private var dragThumbX: CGFloat? = nil
    @State private var dragHoverIndex: Int? = nil
    @State private var dragStretch: CGFloat = 1.0
    @State private var lastDragX: CGFloat? = nil
    @Namespace private var nativeGlassNS
    @GestureState private var nativeTouchX: CGFloat? = nil
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    private let items: [(key: String, title: String, icon: String, iconFill: String)] = [
        ("home", "发现", "sparkles", "sparkles"),
        ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
        ("ai_short_drama", "AI短剧", "film", "film.fill"),
        ("calendar", "新番", "calendar", "calendar"),
        ("library", "片库", "film.stack", "film.stack.fill"),
        ("profile", "我的", "person", "person.fill")
    ]

    private var activeIndex: Int {
        if let d = dragHoverIndex { return d }
        let normalized = activeTab == "settings" ? "profile" : activeTab
        return items.firstIndex(where: { $0.key == normalized }) ?? 0
    }

    // iOS 26+ uses one official, interactive glass plane. In steady state the
    // whole bar retains the system material; a touch lifts that same plane
    // into a moving selection lens. A thin ordinary fill keeps the base
    // readable while the lens is active. No glass-on-glass or CSS lens.
    // Legacy body below remains unchanged.
    @ViewBuilder var body: some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            nativeGlassBody
        } else {
            legacyBody
        }
        #else
        legacyBody
        #endif
    }

    #if compiler(>=6.2)
    @available(iOS 26.0, *)
    private var nativeGlassBody: some View {
        GlassEffectContainer(spacing: 0) {
            GeometryReader { geo in
                let inset: CGFloat = 4
                let innerW = max(1, geo.size.width - inset * 2)
                let itemW = innerW / CGFloat(items.count)
                let thumbH = max(1, geo.size.height - inset * 2)
                let maxThumbX = max(0, innerW - itemW)
                let restingIndex = activeIndex
                let touching = nativeTouchX != nil
                let rawX = nativeTouchX.map { $0 - inset - itemW * 0.5 }
                    ?? CGFloat(restingIndex) * itemW
                let currentX = max(0, min(maxThumbX, rawX))
                let selectedIndex = touching
                    ? max(0, min(items.count - 1, Int(round(currentX / max(1, itemW)))))
                    : restingIndex

                ZStack(alignment: .leading) {
                    if touching {
                        Capsule()
                            .fill(isDark
                                ? Color(red: 0.08, green: 0.10, blue: 0.14).opacity(reduceTransparency ? 1 : 0.70)
                                : Color.white.opacity(reduceTransparency ? 1 : 0.76))
                            .frame(width: geo.size.width, height: geo.size.height)
                            .accessibilityHidden(true)
                            .allowsHitTesting(false)
                    }

                    // Exactly one Apple glass effect: same stable identity and
                    // real geometry at rest/while tracking the finger.
                    Color.clear
                        .frame(width: touching ? itemW : geo.size.width,
                               height: touching ? thumbH : geo.size.height)
                        .contentShape(Capsule())
                        .glassEffect(.regular.interactive(), in: Capsule())
                        .glassEffectID("biro-bottom-navigation-plane", in: nativeGlassNS)
                        .offset(x: touching ? inset + currentX : 0)
                        .accessibilityHidden(true)

                    if !touching {
                        // Apple recommends a thin fill rather than stacking
                        // another Liquid Glass element upon an existing one.
                        Capsule()
                            .fill(isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.08))
                            .frame(width: itemW, height: thumbH)
                            .offset(x: inset + currentX)
                            .accessibilityHidden(true)
                            .allowsHitTesting(false)
                    }

                    HStack(spacing: 0) {
                        ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                            let selected = selectedIndex == idx
                            Button {
                                onSelect(item.key)
                            } label: {
                                VStack(spacing: 2.5) {
                                    Image(systemName: selected ? item.iconFill : item.icon)
                                        .font(.system(size: 18, weight: selected ? .semibold : .medium))
                                    Text(item.title)
                                        .font(.system(size: 10, weight: selected ? .semibold : .medium))
                                }
                                .foregroundStyle(
                                    selected
                                        ? (isDark ? Color(red: 0.25, green: 0.65, blue: 1.0) : Color(red: 0.0, green: 0.48, blue: 1.0))
                                        : (isDark ? Color.white.opacity(0.74) : Color(red: 0.06, green: 0.07, blue: 0.10))
                                )
                                .frame(width: itemW, height: thumbH)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(item.title)
                            .accessibilityIdentifier("biro.native.tab.\(item.key)")
                            .accessibilityAddTraits(restingIndex == idx ? .isSelected : [])
                        }
                    }
                    .padding(.horizontal, inset)
                }
                .frame(width: geo.size.width, height: geo.size.height, alignment: .leading)
                .contentShape(Capsule())
                // A single native gesture owns physical touch from down to up:
                // tap and drag share one exact index calculation. GestureState
                // resets on cancellation; VoiceOver/keyboard retain Buttons.
                .highPriorityGesture(
                    DragGesture(minimumDistance: 0)
                        .updating($nativeTouchX) { value, state, transaction in
                            state = value.location.x
                            // No synthetic spring lag while moving the native lens.
                            transaction.animation = nil
                        }
                        .onEnded { value in
                            let x = max(0, min(maxThumbX, value.location.x - inset - itemW * 0.5))
                            let idx = max(0, min(items.count - 1, Int(round(x / max(1, itemW)))))
                            onSelect(items[idx].key)
                        }
                )
                .animation(reduceMotion ? nil : .spring(response: 0.30, dampingFraction: 0.84), value: touching)
                .animation(reduceMotion || touching ? nil : .spring(response: 0.34, dampingFraction: 0.76), value: restingIndex)
            }
            .frame(maxWidth: 378, maxHeight: 58)
            .frame(height: 58)
        }
        .padding(.horizontal, 18)
    }
    #endif

    private var legacyBody: some View {
        GeometryReader { geo in
            let inset: CGFloat = 4
            let innerW = max(1, geo.size.width - inset * 2)
            let itemW = innerW / CGFloat(items.count)
            let thumbH = max(1, geo.size.height - inset * 2)
            let maxThumbX = max(0, innerW - itemW)
            let currentX = dragThumbX ?? (CGFloat(activeIndex) * itemW)

            ZStack(alignment: .leading) {
                // Soft borderless inner selection pill matching Apple iOS 26 Liquid Glass aesthetics
                Capsule()
                    .fill(isDark ? Color.white.opacity(0.16) : Color.black.opacity(0.08))
                    .frame(width: itemW, height: thumbH)
                    .scaleEffect(
                        x: dragThumbX != nil ? dragStretch : 1.0,
                        y: dragThumbX != nil ? 1.04 : 1.0
                    )
                    .offset(x: max(0, min(maxThumbX, currentX)))
                    .animation(
                        dragThumbX != nil
                            ? .interactiveSpring(response: 0.14, dampingFraction: 0.86)
                            : .spring(response: 0.34, dampingFraction: 0.76),
                        value: currentX
                    )

                HStack(spacing: 0) {
                    ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                        let selected = activeIndex == idx
                        Button {
                            onSelect(item.key)
                        } label: {
                            VStack(spacing: 2.5) {
                                Image(systemName: selected ? item.iconFill : item.icon)
                                    .font(.system(size: 18, weight: selected ? .semibold : .medium))
                                Text(item.title)
                                    .font(.system(size: 10, weight: selected ? .semibold : .medium))
                            }
                            .foregroundStyle(
                                selected
                                    ? (isDark ? Color(red: 0.25, green: 0.65, blue: 1.0) : Color(red: 0.0, green: 0.48, blue: 1.0))
                                    : (isDark ? Color.white.opacity(0.74) : Color(red: 0.06, green: 0.07, blue: 0.10))
                            )
                            .frame(width: itemW, height: thumbH)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(item.title)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                    }
                }
            }
            .padding(inset)
            .contentShape(Capsule())
            .highPriorityGesture(
                DragGesture(minimumDistance: 3)
                    .onChanged { value in
                        // True continuous linear scrubbing tracking the finger 1:1!
                        let centeredX = value.location.x - inset - itemW * 0.5
                        let clampedX = max(0, min(maxThumbX, centeredX))
                        let dx = lastDragX.map { abs(value.location.x - $0) } ?? 0
                        lastDragX = value.location.x
                        dragThumbX = clampedX
                        dragStretch = min(1.14, 1.04 + dx * 0.006)
                        let idx = max(0, min(items.count - 1, Int(round(clampedX / max(1, itemW)))))
                        if dragHoverIndex != idx {
                            dragHoverIndex = idx
                        }
                    }
                    .onEnded { value in
                        let centeredX = value.location.x - inset - itemW * 0.5
                        let clampedX = max(0, min(maxThumbX, centeredX))
                        let idx = max(0, min(items.count - 1, Int(round(clampedX / max(1, itemW)))))
                        dragThumbX = nil
                        dragHoverIndex = nil
                        dragStretch = 1.0
                        lastDragX = nil
                        onSelect(items[idx].key)
                    }
            )
        }
        .frame(maxWidth: 378, maxHeight: 58)
        .frame(height: 58)
        .biroLiquidGlass(in: Capsule(), isDark: isDark, interactive: true)
        .padding(.horizontal, 18)
    }
}
