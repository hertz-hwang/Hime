// Hime macOS Switchless mode — non-activating Liquid Glass floating preview
// strip, clickable candidate chips, BYOK spinner, and Double-Tap Action Bar
// (`1 AI 转换 · 2 润色 · 3 撤销`).

import Cocoa
import SwiftUI

enum SwitchlessPanelDisplayMode: Equatable {
    case hidden
    case preview(SwitchlessPreview)
    case busy(title: String, rawDraft: String)
    case actionMenu(canRevert: Bool, schemeLabel: String, hasDraft: Bool)
    case notice(message: String, isError: Bool)
}

final class SwitchlessPanelState: ObservableObject {
    @Published var mode: SwitchlessPanelDisplayMode = .hidden
    @Published var triggerShortLabel: String = "Caps Lock"
}

private struct SwitchlessFloatingView: View {
    @ObservedObject var state: SwitchlessPanelState
    let onConvertClick: () -> Void
    let onForceAiClick: () -> Void
    let onPolishClick: () -> Void
    let onRevertClick: () -> Void
    let onCancelClick: () -> Void
    let onPickCandidate: (Int) -> Void

    var body: some View {
        Group {
            switch state.mode {
            case .hidden:
                EmptyView()
            case .preview(let preview):
                previewContent(preview)
            case .busy(let title, let draft):
                busyContent(title: title, draft: draft)
            case .actionMenu(let canRevert, let schemeLabel, let hasDraft):
                actionMenuContent(canRevert: canRevert, schemeLabel: schemeLabel, hasDraft: hasDraft)
            case .notice(let message, let isError):
                noticeContent(message: message, isError: isError)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(glassBackground)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.14), lineWidth: 0.75)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .shadow(color: Color.black.opacity(0.18), radius: 12, x: 0, y: 4)
        .padding(14)
    }

    private var glassBackground: some View {
        VisualEffectBlur(material: .menu, blendingMode: .behindWindow)
    }

    @ViewBuilder
    private func previewContent(_ preview: SwitchlessPreview) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                segmentText(preview.segments, fallback: preview.previewText)
                    .font(.system(size: 14, weight: .medium))
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)

                Spacer(minLength: 6)

                routeBadge(preview)

                Button(action: onConvertClick) {
                    Text(state.triggerShortLabel)
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Color.accentColor.opacity(0.16))
                        .foregroundStyle(Color.accentColor)
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .help("点击或按 \(state.triggerShortLabel) 原地转换")

                if preview.canRevert {
                    Button(action: onRevertClick) {
                        Text("撤销")
                            .font(.system(size: 10.5, weight: .medium))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Color.secondary.opacity(0.15))
                            .foregroundStyle(.secondary)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }

            if preview.candidates.count > 1 {
                Divider().opacity(0.35)
                HStack(spacing: 8) {
                    ForEach(Array(preview.candidates.prefix(5).enumerated()), id: \.offset) { idx, cand in
                        Button {
                            onPickCandidate(idx)
                        } label: {
                            HStack(spacing: 3) {
                                Text("\(idx + 1)")
                                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                                    .foregroundStyle(idx == 0 ? Color.accentColor : Color.secondary)
                                Text(cand.text)
                                    .font(.system(size: 13, weight: idx == 0 ? .semibold : .regular))
                                    .foregroundStyle(.primary)
                                    .lineLimit(1)
                            }
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(idx == 0 ? Color.accentColor.opacity(0.12) : Color.clear)
                            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .help("点击或按 ⌥\(idx + 1) 直接采用该候选")
                    }
                }
            }
        }
        .frame(minWidth: 160, maxWidth: 520, alignment: .leading)
    }

    private func segmentText(_ segments: [SwitchlessPreviewSegment], fallback: String) -> Text {
        if segments.isEmpty {
            return Text(fallback)
        }
        var combined = Text("")
        for seg in segments {
            let chunk: Text
            switch seg.kind {
            case .decoded:
                chunk = Text(seg.display).foregroundColor(.primary)
            case .latin:
                chunk = Text(seg.display).foregroundColor(.cyan)
            case .protected:
                chunk = Text(seg.display)
                    .font(.system(size: 13, design: .monospaced))
                    .foregroundColor(.teal)
            case .punctuation:
                chunk = Text(seg.display).foregroundColor(.secondary)
            case .unmatched:
                chunk = Text(seg.display)
                    .foregroundColor(.orange)
                    .underline(true, color: .red)
            }
            combined = combined + chunk
        }
        return combined
    }

    @ViewBuilder
    private func routeBadge(_ preview: SwitchlessPreview) -> some View {
        let color: Color = {
            if preview.hasUnmatched { return .orange }
            switch preview.route {
            case .local: return .green
            case .byok: return .indigo
            case .passthrough: return .secondary
            }
        }()
        HStack(spacing: 4) {
            Circle()
                .fill(color)
                .frame(width: 6, height: 6)
            Text(preview.routeReason.isEmpty ? preview.schemeLabel : preview.routeReason)
                .font(.system(size: 10.5, weight: .medium))
                .foregroundStyle(color)
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .background(color.opacity(0.13))
        .clipShape(Capsule())
    }

    @ViewBuilder
    private func busyContent(title: String, draft: String) -> some View {
        HStack(spacing: 8) {
            ProgressView()
                .controlSize(.small)
                .scaleEffect(0.8)
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(.system(size: 12.5, weight: .semibold))
                if !draft.isEmpty {
                    Text(draft)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: 260, alignment: .leading)
                }
            }
            Button(action: onCancelClick) {
                Text("Esc 取消")
                    .font(.system(size: 10.5, weight: .medium))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.secondary.opacity(0.16))
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
        }
    }

    @ViewBuilder
    private func actionMenuContent(canRevert: Bool, schemeLabel: String, hasDraft: Bool) -> some View {
        HStack(spacing: 6) {
            actionMenuButton(key: "1", title: "AI 转换", symbol: "sparkles", tint: .indigo, enabled: true) {
                onForceAiClick()
            }
            actionMenuButton(key: "2", title: "润色", symbol: "wand.and.stars", tint: .teal, enabled: true) {
                onPolishClick()
            }
            actionMenuButton(key: "3", title: "撤销", symbol: "arrow.uturn.backward", tint: .orange, enabled: canRevert) {
                onRevertClick()
            }
            Divider().frame(height: 16).opacity(0.35)
            Button(action: onCancelClick) {
                Text("Esc")
                    .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 5)
            }
            .buttonStyle(.plain)
        }
        .accessibilityLabel(hasDraft ? "免切换动作菜单 (\(schemeLabel))" : "免切换动作菜单")
    }

    private func actionMenuButton(
        key: String,
        title: String,
        symbol: String,
        tint: Color,
        enabled: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(key)
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .frame(width: 15, height: 15)
                    .background(tint.opacity(enabled ? 0.2 : 0.08))
                    .foregroundStyle(enabled ? tint : .secondary)
                    .clipShape(Circle())
                Image(systemName: symbol)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(enabled ? tint : .secondary)
                Text(title)
                    .font(.system(size: 12.5, weight: .medium))
                    .foregroundStyle(enabled ? .primary : .secondary)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(Color.primary.opacity(enabled ? 0.05 : 0.02))
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1.0 : 0.5)
    }

    @ViewBuilder
    private func noticeContent(message: String, isError: Bool) -> some View {
        HStack(spacing: 6) {
            Image(systemName: isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                .font(.system(size: 12))
                .foregroundStyle(isError ? Color.orange : Color.green)
            Text(message)
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(.primary)
                .lineLimit(2)
                .frame(maxWidth: 360, alignment: .leading)
        }
    }
}

private struct VisualEffectBlur: NSViewRepresentable {
    let material: NSVisualEffectView.Material
    let blendingMode: NSVisualEffectView.BlendingMode

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = material
        view.blendingMode = blendingMode
        view.state = .active
        return view
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {
        nsView.material = material
        nsView.blendingMode = blendingMode
        nsView.state = .active
    }
}

final class SwitchlessPreviewWindow {
    static let shared = SwitchlessPreviewWindow()

    private let panel: NSPanel
    private let state = SwitchlessPanelState()
    private let hosting: NSHostingView<SwitchlessFloatingView>
    private var noticeDismissWork: DispatchWorkItem?
    private var lastAnchor: NSRect?

    var onConvertClick: (() -> Void)?
    var onForceAiClick: (() -> Void)?
    var onPolishClick: (() -> Void)?
    var onRevertClick: (() -> Void)?
    var onCancelClick: (() -> Void)?
    var onPickCandidate: ((Int) -> Void)?

    var isActionMenuOpen: Bool {
        if case .actionMenu = state.mode { return true }
        return false
    }

    var currentCandidatesCount: Int {
        if case .preview(let p) = state.mode { return p.candidates.count }
        return 0
    }

    private init() {
        let p = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 240, height: 64),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = false
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()) + 1)
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        p.ignoresMouseEvents = false
        p.hidesOnDeactivate = false
        self.panel = p

        let stateObj = self.state
        var holder: SwitchlessPreviewWindow?
        let root = SwitchlessFloatingView(
            state: stateObj,
            onConvertClick: { holder?.onConvertClick?() },
            onForceAiClick: { holder?.onForceAiClick?() },
            onPolishClick: { holder?.onPolishClick?() },
            onRevertClick: { holder?.onRevertClick?() },
            onCancelClick: { holder?.onCancelClick?() },
            onPickCandidate: { idx in holder?.onPickCandidate?(idx) }
        )
        let host = NSHostingView(rootView: root)
        host.translatesAutoresizingMaskIntoConstraints = true
        self.hosting = host
        p.contentView = host
        holder = self
    }

    func updateTriggerLabel(_ label: String) {
        DispatchQueue.main.async {
            self.state.triggerShortLabel = label
        }
    }

    func showPreview(_ preview: SwitchlessPreview, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            guard preview.active else {
                if case .preview = self.state.mode {
                    self.hideImmediate()
                }
                return
            }
            self.state.mode = .preview(preview)
            self.layoutAndShow(caret: caret)
        }
    }

    func showBusy(title: String, draft: String, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.state.mode = .busy(title: title, rawDraft: draft)
            self.layoutAndShow(caret: caret)
        }
    }

    func showActionMenu(canRevert: Bool, schemeLabel: String, hasDraft: Bool, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.state.mode = .actionMenu(
                canRevert: canRevert,
                schemeLabel: schemeLabel,
                hasDraft: hasDraft
            )
            self.layoutAndShow(caret: caret)
        }
    }

    func showNotice(_ message: String, isError: Bool = false, duration: TimeInterval = 2.6, caret: NSRect?) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.noticeDismissWork?.cancel()
            self.state.mode = .notice(message: message, isError: isError)
            self.layoutAndShow(caret: caret)
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                if case .notice = self.state.mode {
                    self.hideImmediate()
                }
            }
            self.noticeDismissWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + duration, execute: work)
        }
    }

    func hide() {
        DispatchQueue.main.async {
            self.hideImmediate()
        }
    }

    private func hideImmediate() {
        noticeDismissWork?.cancel()
        noticeDismissWork = nil
        state.mode = .hidden
        panel.orderOut(nil)
    }

    private func layoutAndShow(caret: NSRect?) {
        if let caret {
            lastAnchor = caret
        }
        hosting.invalidateIntrinsicContentSize()
        let fitting = hosting.fittingSize
        let width = max(120, min(560, ceil(fitting.width)))
        let height = max(48, ceil(fitting.height))
        let size = NSSize(width: width, height: height)

        let anchor = caret ?? lastAnchor ?? NSRect(origin: NSEvent.mouseLocation, size: NSSize(width: 1, height: 18))
        let screen = NSScreen.screens.first { $0.frame.contains(anchor.origin) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let gap: CGFloat = 6
        let pad: CGFloat = 14
        var x = anchor.minX - pad
        if x + size.width > visible.maxX {
            x = visible.maxX - size.width
        }
        if x < visible.minX {
            x = visible.minX
        }
        var y = anchor.minY - size.height + pad - gap
        if y < visible.minY {
            y = anchor.maxY - pad + gap
        }
        if y + size.height > visible.maxY {
            y = visible.maxY - size.height
        }

        panel.setFrame(NSRect(origin: NSPoint(x: x, y: y), size: size), display: true)
        hosting.frame = NSRect(origin: .zero, size: size)
        panel.orderFrontRegardless()
    }
}
