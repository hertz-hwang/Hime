// Shared visual language: quiet cards, hairline separators, SF Rounded
// digits and the status colors. Light and dark both follow the system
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

    static func pendingText(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(white: 0.92)
            : Color(red: 0.14, green: 0.15, blue: 0.17)
    }

    static func typedText(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(red: 0.56, green: 0.58, blue: 0.60)
            : Color(red: 0.38, green: 0.39, blue: 0.40)
    }

    static func correctBg(_ scheme: ColorScheme) -> Color {
        scheme == .dark
            ? Color(red: 0.239, green: 0.267, blue: 0.310)
            : Color(red: 0.898, green: 0.898, blue: 0.898)
    }

    static func errorBg(_ scheme: ColorScheme) -> Color {
        Color(red: 0.96, green: 0.42, blue: 0.42)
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
