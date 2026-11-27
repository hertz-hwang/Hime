// Shared visual language: quiet cards, hairline separators, SF Rounded
// digits and a pastel keyboard. Light and dark both follow the system
// appearance (or the explicit 深色外观 switch).

import SwiftUI

enum DatchTheme {
    static func sidebar(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(red: 0.085, green: 0.085, blue: 0.095)
            : Color(red: 0.949, green: 0.949, blue: 0.961)
    }

    static func main(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(red: 0.105, green: 0.105, blue: 0.115)
            : Color.white
    }

    static func card(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(red: 0.145, green: 0.145, blue: 0.158)
            : Color.white
    }

    static func hairline(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color.white.opacity(0.075)
            : Color.black.opacity(0.065)
    }

    static func muted(_ scheme: ColorScheme) -> Color {
        scheme == .dark ? Color(white: 0.32) : Color(white: 0.90)
    }

    static func statusColor(_ status: String) -> Color {
        switch status {
        case "ready": return Color(red: 0.24, green: 0.64, blue: 0.36)
        case "running": return Color.accentColor
        case "paused": return Color(red: 0.90, green: 0.55, blue: 0.16)
        case "finished": return Color(red: 0.16, green: 0.58, blue: 0.55)
        default: return Color(white: 0.52)
        }
    }

    static func statusLabel(_ status: String) -> String {
        switch status {
        case "ready": return "准备中"
        case "running": return "跟打中"
        case "paused": return "已暂停"
        case "finished": return "已完成"
        default: return "未载文"
        }
    }
}

struct DatchCard<Content: View>: View {
    @Environment(\.colorScheme) private var scheme
    private let padding: CGFloat
    private let content: Content

    init(padding: CGFloat = 15, @ViewBuilder content: () -> Content) {
        self.padding = padding
        self.content = content()
    }

    var body: some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .fill(DatchTheme.card(scheme))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(DatchTheme.hairline(scheme), lineWidth: 1)
            )
            .shadow(color: Color.black.opacity(scheme == .dark ? 0.18 : 0.045),
                    radius: 9, x: 0, y: 3)
    }
}

struct DatchDottedLeader: View {
    var body: some View {
        GeometryReader { geometry in
            Path { path in
                path.move(to: CGPoint(x: 0, y: 1))
                path.addLine(to: CGPoint(x: geometry.size.width, y: 1))
            }
            .stroke(style: StrokeStyle(lineWidth: 1, dash: [1.2, 3.2]))
            .foregroundStyle(Color.primary.opacity(0.16))
        }
        .frame(height: 2)
    }
}

struct DatchStatRow: View {
    let label: String
    let value: String
    var help: String?

    var body: some View {
        HStack(spacing: 7) {
            Text(label)
                .font(.system(size: 11.5))
                .foregroundStyle(.secondary)
                .fixedSize()
            DatchDottedLeader()
            Text(value)
                .font(.system(size: 11.5, weight: .medium))
                .monospacedDigit()
                .foregroundStyle(.primary)
                .fixedSize()
        }
        .help(help ?? "")
    }
}

struct DatchToast: View {
    let text: String
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "sparkle")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(DatchTheme.statusColor("ready"))
            Text(text)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.primary)
                .lineLimit(2)
        }
        .padding(.horizontal, 15)
        .padding(.vertical, 9)
        .background(
            Capsule().fill(DatchTheme.card(scheme))
        )
        .overlay(Capsule().strokeBorder(DatchTheme.hairline(scheme), lineWidth: 1))
        .shadow(color: Color.black.opacity(0.12), radius: 12, y: 4)
        .padding(.top, 10)
        .transition(.move(edge: .top).combined(with: .opacity))
    }
}

/// Compact ANSI keyboard tinted by the day's key histogram. Each key keeps
/// its finger's hue; presses raise the intensity, so the picture doubles as
/// a finger-work map when no keys have been recorded yet.
struct DatchKeyboard: View {
    let counts: [String: UInt64]
    @Environment(\.colorScheme) private var scheme

    private static let rows: [[String]] = [
        ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
        ["a", "s", "d", "f", "g", "h", "j", "k", "l"],
        ["z", "x", "c", "v", "b", "n", "m"],
    ]

    private static let leading: [CGFloat] = [0, 10.5, 21]

    private let keySide: CGFloat = 17.4
    private let gap: CGFloat = 2.3

    var body: some View {
        let maxCount = max(1, counts.values.max() ?? 0)
        VStack(alignment: .leading, spacing: gap) {
            ForEach(Array(Self.rows.enumerated()), id: \.offset) { index, row in
                HStack(spacing: gap) {
                    ForEach(row, id: \.self) { key in
                        keycap(key, height: keySide, width: keySide, maxCount: maxCount)
                    }
                }
                .padding(.leading, Self.leading[index])
            }
            keycap("Space", height: keySide, width: 88, maxCount: maxCount)
                .frame(maxWidth: .infinity, alignment: .center)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func keycap(_ key: String, height: CGFloat, width: CGFloat, maxCount: UInt64) -> some View {
        let name = key == "Space" ? "Space" : key
        let count = counts[name] ?? 0
        let ratio = maxCount > 0 ? Double(count) / Double(maxCount) : 0
        let hue = hue(for: key)
        let intensity = 0.22 + (count > 0 ? 0.74 * pow(ratio, 0.45) : 0)
        let color = Color(hue: hue, saturation: 0.48, brightness: scheme == .dark ? 0.90 : 0.99)
            .opacity(intensity)
        let label = key == "Space" ? "空格" : key.uppercased()

        return RoundedRectangle(cornerRadius: 4, style: .continuous)
            .fill(color)
            .frame(width: width, height: height)
            .overlay(
                Text(label)
                    .font(.system(size: key == "Space" ? 6.5 : 8,
                                  weight: .medium, design: .rounded))
                    .foregroundStyle(intensity > 0.44 ? Color.white.opacity(0.96)
                                                      : Color.primary.opacity(0.55))
            )
            .help("\(label) · \(count) 次")
    }

    private func hue(for key: String) -> Double {
        switch key {
        case "q", "a", "z": return 0.48
        case "w", "s", "x": return 0.55
        case "e", "d", "c": return 0.62
        case "r", "f", "v", "t", "g", "b": return 0.69
        case "y", "h", "n", "u", "j", "m": return 0.88
        case "i", "k": return 0.06
        case "o", "l": return 0.11
        case "p": return 0.34
        default: return 0.58
        }
    }
}

/// The article flows as word chips. A chip wraps as a unit so a code stays
/// under its word; consecutive punctuation / ASCII segments merge into one
/// run so they do not break apart.
struct DatchFlowLayout: Layout {
    var spacing: CGFloat = 0
    var lineSpacing: CGFloat = 10

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var lineHeight: CGFloat = 0
        var widest: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > width {
                y += lineHeight + lineSpacing
                x = 0
                lineHeight = 0
            }
            x += size.width + spacing
            widest = max(widest, x)
            lineHeight = max(lineHeight, size.height)
        }
        return CGSize(width: proposal.width ?? widest, height: y + lineHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize,
                       subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var lineHeight: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                y += lineHeight + lineSpacing
                x = bounds.minX
                lineHeight = 0
            }
            subview.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            lineHeight = max(lineHeight, size.height)
        }
    }
}
