import SwiftUI
import UIKit

/// Authentic iOS 26+ Liquid Glass modifier using Apple's official `.glassEffect` API
/// on Xcode 26 / iOS 26+ with optical specular `.ultraThinMaterial` fallback on iOS 16–18.
/// Aligned with Qlink's iOS 26 Liquid Glass design architecture.
struct BiroLiquidGlassModifier<S: InsettableShape>: ViewModifier {
    let shape: S
    let isDark: Bool
    let interactive: Bool

    func body(content: Content) -> some View {
        #if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            content
                .glassEffect(
                    isDark
                        ? (interactive
                            ? .regular.tint(Color.black.opacity(0.30)).interactive()
                            : .regular.tint(Color.black.opacity(0.30)))
                        : (interactive ? .regular.interactive() : .regular),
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
                                    Color(red: 0.11, green: 0.13, blue: 0.18).opacity(0.72),
                                    Color(red: 0.05, green: 0.06, blue: 0.09).opacity(0.68)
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
                                Color.white.opacity(0.28),
                                Color.white.opacity(0.10),
                                Color.white.opacity(0.06)
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 0.9
                    )
                }
                .shadow(color: Color.black.opacity(0.46), radius: 18, x: 0, y: 10)
                .environment(\.colorScheme, .dark)
        } else {
            content
                .background {
                    ZStack {
                        shape.fill(.ultraThinMaterial)
                        shape.fill(
                            LinearGradient(
                                colors: [
                                    Color.white.opacity(0.76),
                                    Color(red: 0.94, green: 0.96, blue: 0.99).opacity(0.64),
                                    Color(red: 0.88, green: 0.93, blue: 1.0).opacity(0.45)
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
                                Color.white.opacity(0.55),
                                Color(red: 0.72, green: 0.80, blue: 0.95).opacity(0.45)
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        lineWidth: 1.0
                    )
                }
                .shadow(color: Color.black.opacity(0.10), radius: 18, x: 0, y: 8)
                .environment(\.colorScheme, .light)
        }
    }
}

/// Wraps grouped controls in Apple's official iOS 26 `GlassEffectContainer` for smooth glass morphing.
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
}

/// Native iOS Floating Liquid Glass Tab Bar with Optical Sliding Lens Thumb & Interactive Drag Scrubbing.
/// Uses Apple's official iOS 26 `.glassEffect(.regular.interactive(), in: Capsule())` on iOS 26+
/// and optical specular frost fallback on iOS 16–18.
struct BiroLiquidGlassTabBar: View {
    let activeTab: String
    let isDark: Bool
    let onSelect: (String) -> Void

    @State private var dragIndex: Int? = nil

    private let items: [(key: String, title: String, icon: String, iconFill: String)] = [
        ("home", "发现", "sparkles", "sparkles"),
        ("all", "分类", "square.grid.2x2", "square.grid.2x2.fill"),
        ("calendar", "新番", "calendar", "calendar"),
        ("library", "片库", "film.stack", "film.stack.fill"),
        ("settings", "设置", "gearshape", "gearshape.fill")
    ]

    private var activeIndex: Int {
        if let d = dragIndex { return d }
        return items.firstIndex(where: { $0.key == activeTab }) ?? 0
    }

    var body: some View {
        BiroGlassContainer(spacing: 8) {
            GeometryReader { geo in
                let inset: CGFloat = 5
                let innerW = max(1, geo.size.width - inset * 2)
                let itemW = innerW / CGFloat(items.count)

                ZStack(alignment: .leading) {
                    // Refractive sliding lens thumb
                    Capsule()
                        .fill(
                            isDark
                                ? LinearGradient(
                                    colors: [Color.white.opacity(0.24), Color.white.opacity(0.12)],
                                    startPoint: .top,
                                    endPoint: .bottom
                                )
                                : LinearGradient(
                                    colors: [Color.white.opacity(0.96), Color.white.opacity(0.84)],
                                    startPoint: .top,
                                    endPoint: .bottom
                                )
                        )
                        .overlay(
                            Capsule()
                                .strokeBorder(
                                    isDark ? Color.white.opacity(0.32) : Color.white,
                                    lineWidth: 1.0
                                )
                        )
                        .shadow(
                            color: Color.black.opacity(isDark ? 0.28 : 0.10),
                            radius: 8,
                            x: 0,
                            y: 3
                        )
                        .frame(width: itemW, height: geo.size.height - inset * 2)
                        .scaleEffect(x: dragIndex != nil ? 1.07 : 1.0, y: dragIndex != nil ? 0.95 : 1.0)
                        .offset(x: CGFloat(activeIndex) * itemW)
                        .animation(.spring(response: 0.30, dampingFraction: 0.78), value: activeIndex)
                        .animation(.spring(response: 0.22, dampingFraction: 0.75), value: dragIndex != nil)

                    HStack(spacing: 0) {
                        ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                            let selected = activeIndex == idx
                            Button {
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                                onSelect(item.key)
                            } label: {
                                VStack(spacing: 3) {
                                    Image(systemName: selected ? item.iconFill : item.icon)
                                        .font(.system(size: 17, weight: selected ? .semibold : .medium))
                                        .scaleEffect(selected ? 1.08 : 1.0)
                                    Text(item.title)
                                        .font(.system(size: 10.5, weight: selected ? .semibold : .medium))
                                }
                                .foregroundStyle(
                                    selected
                                        ? (isDark ? Color(red: 0.49, green: 0.77, blue: 1.0) : Color(red: 0.04, green: 0.52, blue: 1.0))
                                        : (isDark ? Color.white.opacity(0.68) : Color(red: 0.07, green: 0.08, blue: 0.10).opacity(0.60))
                                )
                                .frame(width: itemW, height: geo.size.height - inset * 2)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(inset)
                .contentShape(Capsule())
                .gesture(
                    DragGesture(minimumDistance: 6)
                        .onChanged { value in
                            let raw = Int(floor((value.location.x - inset) / max(1, itemW)))
                            let clamped = max(0, min(items.count - 1, raw))
                            if dragIndex != clamped {
                                dragIndex = clamped
                                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                            }
                        }
                        .onEnded { value in
                            let raw = Int(floor((value.location.x - inset) / max(1, itemW)))
                            let clamped = max(0, min(items.count - 1, raw))
                            dragIndex = nil
                            onSelect(items[clamped].key)
                        }
                )
            }
            .frame(height: 62)
            .biroLiquidGlass(in: Capsule(), isDark: isDark, interactive: true)
            .padding(.horizontal, 14)
        }
    }
}
