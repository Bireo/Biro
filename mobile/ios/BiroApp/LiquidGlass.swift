import SwiftUI
import UIKit

/// Authentic iOS 26+ Liquid Glass modifier using Apple's official `.glassEffect` API
/// on Xcode 26 / iOS 26+ with optical Q-bounce specular `.ultraThinMaterial` fallback on iOS 16–18.
struct BiroLiquidGlassModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    let isDark: Bool
    let interactive: Bool

    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            // Pure Apple iOS 26 / iOS 27+ native Liquid Glass: avoid heavy dark tint wash so
            // optical refraction, specular caustics, and interactive touch deformation stay vivid.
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
                                    Color(red: 0.12, green: 0.15, blue: 0.22).opacity(0.74),
                                    Color(red: 0.05, green: 0.07, blue: 0.11).opacity(0.66)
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
                                Color.white.opacity(0.36),
                                Color.white.opacity(0.14),
                                Color(red: 0.45, green: 0.68, blue: 1.0).opacity(0.18)
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 0.95
                    )
                }
                .shadow(color: Color.black.opacity(0.48), radius: 18, x: 0, y: 10)
                .environment(\.colorScheme, .dark)
        } else {
            content
                .background {
                    ZStack {
                        shape.fill(.ultraThinMaterial)
                        shape.fill(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(0.82),
                                    Color(red: 0.94, green: 0.96, blue: 1.0).opacity(0.68),
                                    Color(red: 0.87, green: 0.93, blue: 1.0).opacity(0.48)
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
                                Color.white.opacity(0.98),
                                Color.white.opacity(0.58),
                                Color(red: 0.68, green: 0.78, blue: 0.95).opacity(0.48)
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1.05
                    )
                }
                .shadow(color: Color.black.opacity(0.11), radius: 18, x: 0, y: 8)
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

/// Native iOS 26 / iOS 27+ Liquid Glass Circular Back Button (with Q-bounce fallback on iOS 16–18).
struct BiroGlassBackCircleButton: View {
    let isDark: Bool
    let action: () -> Void

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            Image(systemName: "chevron.left")
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(isDark ? Color.white : Color(red: 0.08, green: 0.09, blue: 0.12))
                .frame(width: 40, height: 40)
                .biroLiquidGlass(in: Circle(), isDark: isDark, interactive: true)
        }
        .buttonStyle(BiroJellyButtonStyle())
    }
}

/// Native iOS 26 / iOS 27+ Liquid Glass Circular Search Button (top-right on iPhone).
struct BiroGlassSearchCircleButton: View {
    let isDark: Bool
    let action: () -> Void

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(isDark ? Color.white : Color(red: 0.08, green: 0.09, blue: 0.12))
                .frame(width: 38, height: 38)
                .biroLiquidGlass(in: Circle(), isDark: isDark, interactive: true)
        }
        .buttonStyle(BiroJellyButtonStyle())
    }
}

/// Native iPadOS 26 / 27+ Top Floating Liquid Glass Navigation Pill (PC-parity navigation with Apple Liquid Glass).
struct BiroIpadLiquidGlassNavPill: View {
    let activeView: String
    let isDark: Bool
    let onSelect: (String) -> Void

    @Namespace private var ipadGlassNS

    private let items: [(key: String, title: String)] = [
        ("home", "发现"),
        ("all", "全部"),
        ("movie", "电影"),
        ("series", "剧集"),
        ("anime", "动漫"),
        ("variety", "综艺"),
        ("calendar", "新番"),
        ("library", "片库")
    ]

    private var activeKey: String {
        items.contains(where: { $0.key == activeView }) ? activeView : "home"
    }

    var body: some View {
        BiroGlassContainer(spacing: 6) {
            HStack(spacing: 2) {
                ForEach(items, id: \.key) { item in
                    let selected = activeKey == item.key
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        onSelect(item.key)
                    } label: {
                        Text(item.title)
                            .font(.system(size: 13, weight: selected ? .semibold : .medium))
                            .foregroundStyle(
                                selected
                                    ? (isDark ? Color.white : Color(red: 0.06, green: 0.07, blue: 0.10))
                                    : (isDark ? Color.white.opacity(0.68) : Color(red: 0.07, green: 0.08, blue: 0.10).opacity(0.60))
                            )
                            .padding(.horizontal, 12)
                            .padding(.vertical, 7)
                            .background {
                                if selected {
                                    Capsule()
                                        .fill(isDark ? Color.white.opacity(0.18) : Color.black.opacity(0.08))
                                        .matchedGeometryEffect(id: "ipadNavLens", in: ipadGlassNS)
                                }
                            }
                            .contentShape(Capsule())
                    }
                    .buttonStyle(BiroJellyButtonStyle())
                }
            }
            .padding(4)
            .biroLiquidGlass(in: Capsule(), isDark: isDark, interactive: true)
            .animation(.spring(response: 0.34, dampingFraction: 0.72), value: activeKey)
        }
    }
}

/// Q-bounce jelly spring tactile button style.
struct BiroJellyButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(
                x: configuration.isPressed ? 0.91 : 1.0,
                y: configuration.isPressed ? 0.95 : 1.0
            )
            .animation(.spring(response: 0.28, dampingFraction: 0.58), value: configuration.isPressed)
    }
}

/// Native iOS Floating Liquid Glass Tab Bar with Optical Refractive Lens Thumb & Q-Bounce Drag Scrubbing.
/// - On iOS 26+: uses Apple's native `GlassEffectContainer` + `.glassEffect(.regular.interactive(), in: Capsule())`
///   and `.glassEffectID` optical lens morphing!
/// - On iOS 16–18: renders high-craft Q-bounce imitation Liquid Glass with velocity-based jelly stretch & overshoot.
struct BiroLiquidGlassTabBar: View {
    let activeTab: String
    let isDark: Bool
    let onSelect: (String) -> Void

    @Namespace private var glassNS
    @State private var dragIndex: Int? = nil
    @State private var dragStretch: CGFloat = 1.0
    @State private var lastDragX: CGFloat? = nil

    private let items: [(key: String, title: String, icon: String, iconFill: String)] = [
        ("home", "发现", "sparkles", "sparkles"),
        ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
        ("calendar", "新番", "calendar", "calendar"),
        ("library", "片库", "film.stack", "film.stack.fill"),
        ("profile", "我的", "person", "person.fill")
    ]

    private var activeIndex: Int {
        if let d = dragIndex { return d }
        let normalized = activeTab == "settings" ? "profile" : activeTab
        return items.firstIndex(where: { $0.key == normalized }) ?? 0
    }

    @ViewBuilder
    private func lensThumb(width: CGFloat, height: CGFloat) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            Capsule()
                .fill(isDark ? Color.white.opacity(0.15) : Color.white.opacity(0.52))
                .overlay(
                    Capsule()
                        .strokeBorder(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(isDark ? 0.42 : 0.92),
                                    Color.white.opacity(isDark ? 0.10 : 0.34)
                                ],
                                startPoint: .top,
                                endPoint: .bottom
                            ),
                            lineWidth: 0.85
                        )
                )
                .glassEffect(.clear.interactive(), in: Capsule())
                .glassEffectID("biroActiveTabLens", in: glassNS)
                .frame(width: width, height: height)
        } else {
            fallbackLensThumb(width: width, height: height)
        }
        #else
        fallbackLensThumb(width: width, height: height)
        #endif
    }

    private func fallbackLensThumb(width: CGFloat, height: CGFloat) -> some View {
        Capsule()
            .fill(
                isDark
                    ? LinearGradient(
                        colors: [Color.white.opacity(0.28), Color.white.opacity(0.11)],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                    : LinearGradient(
                        colors: [Color.white.opacity(0.98), Color.white.opacity(0.86)],
                        startPoint: .top,
                        endPoint: .bottom
                    )
            )
            .overlay(
                Capsule()
                    .strokeBorder(
                        isDark ? Color.white.opacity(0.38) : Color.white,
                        lineWidth: 1.0
                    )
            )
            .shadow(
                color: Color.black.opacity(isDark ? 0.30 : 0.11),
                radius: 9,
                x: 0,
                y: 3
            )
            .frame(width: width, height: height)
    }

    var body: some View {
        BiroGlassContainer(spacing: 8) {
            GeometryReader { geo in
                let inset: CGFloat = 5
                let innerW = max(1, geo.size.width - inset * 2)
                let itemW = innerW / CGFloat(items.count)
                let thumbH = max(1, geo.size.height - inset * 2)

                ZStack(alignment: .leading) {
                    lensThumb(width: itemW, height: thumbH)
                        .scaleEffect(
                            x: dragIndex != nil ? dragStretch : 1.0,
                            y: dragIndex != nil ? (1.0 / max(1.0, dragStretch)) : 1.0
                        )
                        .offset(x: CGFloat(activeIndex) * itemW)
                        .animation(.spring(response: 0.36, dampingFraction: 0.64), value: activeIndex)
                        .animation(.spring(response: 0.24, dampingFraction: 0.62), value: dragStretch)

                    HStack(spacing: 0) {
                        ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                            let selected = activeIndex == idx
                            Button {
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                                onSelect(item.key)
                            } label: {
                                VStack(spacing: 2.5) {
                                    Image(systemName: selected ? item.iconFill : item.icon)
                                        .font(.system(size: 17, weight: selected ? .semibold : .medium))
                                        .scaleEffect(selected ? 1.10 : 1.0)
                                        .animation(.spring(response: 0.32, dampingFraction: 0.56), value: selected)
                                    Text(item.title)
                                        .font(.system(size: 10, weight: selected ? .semibold : .medium))
                                }
                                .foregroundStyle(
                                    selected
                                        ? (isDark ? Color(red: 0.49, green: 0.77, blue: 1.0) : Color(red: 0.04, green: 0.52, blue: 1.0))
                                        : (isDark ? Color.white.opacity(0.64) : Color(red: 0.07, green: 0.08, blue: 0.10).opacity(0.56))
                                )
                                .frame(width: itemW, height: thumbH)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(inset)
                .contentShape(Capsule())
                .gesture(
                    DragGesture(minimumDistance: 4)
                        .onChanged { value in
                            let raw = Int(floor((value.location.x - inset) / max(1, itemW)))
                            let clamped = max(0, min(items.count - 1, raw))
                            let dx = lastDragX.map { abs(value.location.x - $0) } ?? 0
                            lastDragX = value.location.x
                            dragStretch = min(1.16, 1.05 + dx * 0.008)
                            if dragIndex != clamped {
                                dragIndex = clamped
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                            }
                        }
                        .onEnded { value in
                            let raw = Int(floor((value.location.x - inset) / max(1, itemW)))
                            let clamped = max(0, min(items.count - 1, raw))
                            dragIndex = nil
                            dragStretch = 1.0
                            lastDragX = nil
                            onSelect(items[clamped].key)
                        }
                )
            }
            .frame(maxWidth: 332, maxHeight: 54)
            .frame(height: 54)
            .biroLiquidGlass(in: Capsule(), isDark: isDark, interactive: true)
            .padding(.horizontal, 22)
        }
    }
}
