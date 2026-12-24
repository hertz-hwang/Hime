// Hime macOS Switchless mode — non-activating Liquid Glass floating preview
// strip, clickable candidate chips, BYOK spinner, Double-Tap Action Bar
// (`1 转换 · 2 润色 · 3 解释 | 4 标点 · 5 表情`), 4-slot Polish Picker,
// Explain Card, and 0ms Quick Punctuation / Emoji Pickers.
//
// Uses the same transparent padded canvas + evenOdd cutout-masked dual-layer
// elevation shadow + macOS 26 NSGlassEffectView (with vibrancy + specular rim
// fallback on macOS 13–15) architecture as `HimeCandidatesWindow`, so the
// shadow never clips into a rectangular edge and never darkens the glass.

import Cocoa
import QuartzCore
import SwiftUI

enum SwitchlessPanelDisplayMode: Equatable {
    case hidden
    case preview(SwitchlessPreview)
    case busy(title: String, rawDraft: String)
    case actionHub
    case actionMenu(canRevert: Bool, schemeLabel: String, hasDraft: Bool)
    case polishOptions([SwitchlessPolishOption])
    case explanation(source: String, text: String)
    case punctuationPicker([String])
    case emojiPicker([String])
    case notice(message: String, isError: Bool)
}

private func switchlessRoundedRectPath(in rect: CGRect, cornerRadius: CGFloat) -> CGPath {
    guard rect.width > 0, rect.height > 0 else {
        return CGPath(rect: .zero, transform: nil)
    }
    let clamped = max(0, min(cornerRadius, min(rect.width, rect.height) / 2))
    return RoundedRectangle(cornerRadius: clamped, style: .continuous)
        .path(in: rect)
        .cgPath
}

private final class SwitchlessFlippedView: NSView {
    override var isFlipped: Bool { true }
}

/// Top-lit 0.75pt specular hairline stroke drawn on the fallback vibrancy
/// surface (macOS 13–15), matching `FallbackGlassRimView` in `CandidatesWindow`.
private final class SwitchlessGlassRimView: NSView {
    private static let lineWidth: CGFloat = 0.75

    private let gradientLayer: CAGradientLayer = {
        let layer = CAGradientLayer()
        layer.startPoint = CGPoint(x: 0.5, y: 0)
        layer.endPoint = CGPoint(x: 0.5, y: 1)
        return layer
    }()

    private let strokeMaskLayer: CAShapeLayer = {
        let layer = CAShapeLayer()
        layer.fillColor = nil
        layer.strokeColor = NSColor.black.cgColor
        layer.lineWidth = SwitchlessGlassRimView.lineWidth
        return layer
    }()

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        gradientLayer.mask = strokeMaskLayer
        layer?.addSublayer(gradientLayer)
        updateScale()
        refreshAppearanceColors()
    }

    required init?(coder: NSCoder) {
        fatalError("SwitchlessGlassRimView is created programmatically")
    }

    func apply(size: CGSize, cornerRadius: CGFloat) {
        let rect = CGRect(origin: .zero, size: size)
        gradientLayer.frame = rect
        strokeMaskLayer.frame = rect
        let inset = Self.lineWidth / 2
        let strokeRect = rect.insetBy(dx: inset, dy: inset)
        strokeMaskLayer.path = switchlessRoundedRectPath(
            in: strokeRect,
            cornerRadius: max(0, cornerRadius - inset)
        )
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        refreshAppearanceColors()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updateScale()
    }

    func refreshAppearanceColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            gradientLayer.colors = isDark
                ? [NSColor.white.withAlphaComponent(0.24).cgColor,
                   NSColor.white.withAlphaComponent(0.07).cgColor]
                : [NSColor.white.withAlphaComponent(0.88).cgColor,
                   NSColor.black.withAlphaComponent(0.11).cgColor]
        }
    }

    private func updateScale() {
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
        gradientLayer.contentsScale = scale
        strokeMaskLayer.contentsScale = scale
    }
}

/// Transparent padded canvas hosting the glass card and a cutout-masked
/// dual-layer elevation shadow. Clicks in the shadow padding pass through.
private final class SwitchlessCanvasView: NSView {
    weak var surfaceView: NSView?

    private let shadowContainerLayer: CALayer = {
        let layer = CALayer()
        layer.zPosition = -1
        return layer
    }()
    private let shadowCutoutMask: CAShapeLayer = {
        let mask = CAShapeLayer()
        mask.fillRule = .evenOdd
        mask.fillColor = NSColor.black.cgColor
        return mask
    }()
    private let ambientShadowLayer: CALayer = {
        let layer = CALayer()
        layer.shadowColor = NSColor.black.cgColor
        layer.masksToBounds = false
        return layer
    }()
    private let keyShadowLayer: CALayer = {
        let layer = CALayer()
        layer.shadowColor = NSColor.black.cgColor
        layer.masksToBounds = false
        return layer
    }()

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        shadowContainerLayer.mask = shadowCutoutMask
        shadowContainerLayer.addSublayer(ambientShadowLayer)
        shadowContainerLayer.addSublayer(keyShadowLayer)
        layer?.insertSublayer(shadowContainerLayer, at: 0)
        updateScale()
        refreshAppearanceColors()
    }

    required init?(coder: NSCoder) {
        fatalError("SwitchlessCanvasView is created programmatically")
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        let localPoint = superview.map { convert(point, from: $0) } ?? point
        guard let surfaceView, surfaceView.frame.contains(localPoint) else { return nil }
        return super.hitTest(point)
    }

    override func didAddSubview(_ subview: NSView) {
        super.didAddSubview(subview)
        if shadowContainerLayer.superlayer === layer {
            layer?.insertSublayer(shadowContainerLayer, at: 0)
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        refreshAppearanceColors()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        updateScale()
    }

    func updateShadow(cardRect: CGRect, cornerRadius: CGFloat) {
        let canvasBounds = bounds
        shadowContainerLayer.frame = canvasBounds
        shadowCutoutMask.frame = canvasBounds
        ambientShadowLayer.frame = canvasBounds
        keyShadowLayer.frame = canvasBounds

        let cardPath = switchlessRoundedRectPath(in: cardRect, cornerRadius: cornerRadius)
        ambientShadowLayer.shadowPath = cardPath
        keyShadowLayer.shadowPath = cardPath

        let cutout = CGMutablePath()
        cutout.addRect(canvasBounds)
        cutout.addPath(cardPath)
        shadowCutoutMask.path = cutout
    }

    func refreshAppearanceColors() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            if isDark {
                ambientShadowLayer.shadowOpacity = 0.36
                ambientShadowLayer.shadowRadius = 15
                ambientShadowLayer.shadowOffset = CGSize(width: 0, height: -3)
                keyShadowLayer.shadowOpacity = 0.22
                keyShadowLayer.shadowRadius = 6
                keyShadowLayer.shadowOffset = CGSize(width: 0, height: -6)
            } else {
                ambientShadowLayer.shadowOpacity = 0.12
                ambientShadowLayer.shadowRadius = 14
                ambientShadowLayer.shadowOffset = CGSize(width: 0, height: -2)
                keyShadowLayer.shadowOpacity = 0.08
                keyShadowLayer.shadowRadius = 5
                keyShadowLayer.shadowOffset = CGSize(width: 0, height: -5)
            }
        }
    }

    private func updateScale() {
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
        shadowContainerLayer.contentsScale = scale
        shadowCutoutMask.contentsScale = scale
    }
}

/// Borderless, non-activating panel whose transparent shadow padding is never
/// constrained away from screen edges (`layoutAndShow` clamps the visible card).
private final class SwitchlessFloatingPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        frameRect
    }
}

private struct SwitchlessFloatingContentView: View {
    let mode: SwitchlessPanelDisplayMode
    let triggerShortLabel: String
    let onConvertClick: () -> Void
    let onForceAiClick: () -> Void
    let onPolishClick: () -> Void
    let onExplainClick: () -> Void
    let onOpenPunctuationClick: () -> Void
    let onOpenEmojiClick: () -> Void
    let onRevertClick: () -> Void
    let onCancelClick: () -> Void
    let onPickCandidate: (Int) -> Void
    let onPickPolishOption: (Int) -> Void
    let onInsertQuickText: (String) -> Void
    let onCopyText: (String) -> Void
    let onOpenSystemEmoji: () -> Void

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Group {
            switch mode {
            case .hidden, .actionHub:
                EmptyView()
            case .preview(let preview):
                previewContent(preview)
            case .busy(let title, let draft):
                busyContent(title: title, draft: draft)
            case .actionMenu(let canRevert, let schemeLabel, let hasDraft):
                actionMenuContent(canRevert: canRevert, schemeLabel: schemeLabel, hasDraft: hasDraft)
            case .polishOptions(let options):
                polishOptionsContent(options)
            case .explanation(let source, let text):
                explanationContent(source: source, text: text)
            case .punctuationPicker(let items):
                quickPickerContent(title: "标点", items: items, showSystemEmojiButton: false)
            case .emojiPicker(let items):
                quickPickerContent(title: "表情", items: items, showSystemEmojiButton: true)
            case .notice(let message, let isError):
                noticeContent(message: message, isError: isError)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .fixedSize()
    }

    private var separatorColor: Color {
        Color(nsColor: .separatorColor).opacity(colorScheme == .dark ? 0.55 : 0.45)
    }

    private var keycapBorderColor: Color {
        Color.primary.opacity(colorScheme == .dark ? 0.24 : 0.16)
    }

    private var keycapFillColor: Color {
        Color.primary.opacity(colorScheme == .dark ? 0.08 : 0.04)
    }

    @ViewBuilder
    private func keycapBadge(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
            .foregroundStyle(.secondary)
            .frame(minWidth: 16, minHeight: 16)
            .padding(.horizontal, 2)
            .background(keycapFillColor)
            .overlay(
                RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                    .strokeBorder(keycapBorderColor, lineWidth: 0.75)
            )
            .clipShape(RoundedRectangle(cornerRadius: 4.5, style: .continuous))
            .fixedSize()
    }

    @ViewBuilder
    private func previewContent(_ preview: SwitchlessPreview) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 8) {
                segmentText(preview.segments, fallback: preview.previewText)
                    .font(.system(size: 14, weight: .medium))
                    .lineLimit(2)
                    .fixedSize(horizontal: preview.previewText.count <= 26, vertical: true)
                    .frame(maxWidth: 380, alignment: .leading)

                Spacer(minLength: 8)

                routeBadge(preview)
                    .fixedSize()

                Button(action: onConvertClick) {
                    Text(triggerShortLabel)
                        .font(.system(size: 10.5, weight: .semibold, design: .monospaced))
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2.5)
                        .background(Color.accentColor.opacity(0.16))
                        .foregroundStyle(Color.accentColor)
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .help("点击或按 \(triggerShortLabel) 原地转换")

                if preview.canRevert {
                    Button(action: onRevertClick) {
                        Text("撤销")
                            .font(.system(size: 10.5, weight: .medium))
                            .lineLimit(1)
                            .fixedSize()
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2.5)
                            .background(Color.secondary.opacity(0.15))
                            .foregroundStyle(.secondary)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }

            if preview.candidates.count > 1 {
                Rectangle()
                    .fill(separatorColor)
                    .frame(height: 0.5)

                HStack(alignment: .center, spacing: 6) {
                    ForEach(Array(preview.candidates.prefix(5).enumerated()), id: \.offset) { idx, cand in
                        Button {
                            onPickCandidate(idx)
                        } label: {
                            HStack(spacing: 4) {
                                Text("\(idx + 1)")
                                    .font(.system(size: 10, weight: .semibold, design: .monospaced))
                                    .foregroundStyle(idx == 0 ? Color.accentColor : Color.secondary)
                                    .fixedSize()
                                Text(cand.text)
                                    .font(.system(size: 13, weight: idx == 0 ? .semibold : .regular))
                                    .foregroundStyle(.primary)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: cand.text.count <= 10, vertical: true)
                                    .frame(maxWidth: cand.text.count > 10 ? 140 : nil, alignment: .leading)
                            }
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2.5)
                            .background(idx == 0 ? Color.accentColor.opacity(0.14) : Color.clear)
                            .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .help("点击或按 ⌥\(idx + 1) 直接采用该候选")
                    }
                }
                .fixedSize()
            }
        }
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
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 2.5)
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
                    .lineLimit(1)
                    .fixedSize()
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
                    .lineLimit(1)
                    .fixedSize()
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
        HStack(alignment: .center, spacing: 6) {
            Text("H")
                .font(.system(size: 12.5, weight: .bold, design: .rounded))
                .foregroundStyle(Color.accentColor)
                .padding(.horizontal, 3)
                .fixedSize()

            Rectangle()
                .fill(separatorColor)
                .frame(width: 0.75, height: 15)

            actionMenuButton(key: "1", title: "转换", action: onForceAiClick)
            actionMenuButton(key: "2", title: "润色", action: onPolishClick)
            actionMenuButton(key: "3", title: "解释", action: onExplainClick)

            Rectangle()
                .fill(separatorColor)
                .frame(width: 0.75, height: 15)

            actionMenuButton(key: "4", title: "标点", action: onOpenPunctuationClick)
            actionMenuButton(key: "5", title: "表情", action: onOpenEmojiClick)

            if canRevert {
                Rectangle()
                    .fill(separatorColor)
                    .frame(width: 0.75, height: 15)
                actionMenuButton(key: "6", title: "撤销", action: onRevertClick)
            }
        }
        .accessibilityLabel(hasDraft ? "免切换动作栏 (\(schemeLabel))" : "免切换动作栏")
    }

    private func actionMenuButton(
        key: String,
        title: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                keycapBadge(key)
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                    .fixedSize()
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 3.5)
            .contentShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private func polishOptionsContent(_ options: [SwitchlessPolishOption]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text("选择润色版本")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .fixedSize()
                Spacer(minLength: 12)
                Text("按 1–\(options.count) 应用 · Esc 取消")
                    .font(.system(size: 10.5))
                    .foregroundStyle(.secondary)
                    .fixedSize()
            }

            Rectangle()
                .fill(separatorColor)
                .frame(height: 0.5)

            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(options.enumerated()), id: \.offset) { idx, opt in
                    Button {
                        onPickPolishOption(idx)
                    } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 7) {
                            keycapBadge("\(idx + 1)")
                            Text(opt.label)
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(Color.accentColor)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1.5)
                                .background(Color.accentColor.opacity(0.13))
                                .clipShape(Capsule())
                                .fixedSize()
                            Text(opt.text)
                                .font(.system(size: 13))
                                .foregroundStyle(.primary)
                                .multilineTextAlignment(.leading)
                                .lineLimit(3)
                                .fixedSize(horizontal: opt.text.count <= 26, vertical: true)
                                .frame(maxWidth: 420, alignment: .leading)
                        }
                        .padding(.horizontal, 6)
                        .padding(.vertical, 4)
                        .background(Color.primary.opacity(idx == 0 ? 0.05 : 0.02))
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    @ViewBuilder
    private func explanationContent(source: String, text: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 8) {
                Image(systemName: "text.bubble.fill")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Color.accentColor)
                Text("解释")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.primary)
                    .fixedSize()
                if !source.isEmpty {
                    Text(source)
                        .font(.system(size: 11, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: 220, alignment: .leading)
                }
                Spacer(minLength: 10)
                Button {
                    onCopyText(text)
                } label: {
                    Text("复制")
                        .font(.system(size: 10.5, weight: .medium))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2.5)
                        .background(Color.accentColor.opacity(0.14))
                        .foregroundStyle(Color.accentColor)
                        .clipShape(Capsule())
                        .fixedSize()
                }
                .buttonStyle(.plain)
                Button(action: onCancelClick) {
                    Text("Esc")
                        .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 2)
                        .background(Color.secondary.opacity(0.12))
                        .clipShape(Capsule())
                        .fixedSize()
                }
                .buttonStyle(.plain)
            }

            Rectangle()
                .fill(separatorColor)
                .frame(height: 0.5)

            Text(text)
                .font(.system(size: 13))
                .foregroundStyle(.primary)
                .lineSpacing(3)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
                .frame(minWidth: 220, maxWidth: 440, alignment: .leading)
        }
    }

    @ViewBuilder
    private func quickPickerContent(
        title: String,
        items: [String],
        showSystemEmojiButton: Bool
    ) -> some View {
        HStack(alignment: .center, spacing: 5) {
            Text(title)
                .font(.system(size: 11.5, weight: .semibold))
                .foregroundStyle(.secondary)
                .fixedSize()

            Rectangle()
                .fill(separatorColor)
                .frame(width: 0.75, height: 15)

            ForEach(Array(items.prefix(9).enumerated()), id: \.offset) { idx, item in
                Button {
                    onInsertQuickText(item)
                } label: {
                    HStack(spacing: 3) {
                        Text("\(idx + 1)")
                            .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .fixedSize()
                        Text(item)
                            .font(.system(size: 14))
                            .foregroundStyle(.primary)
                            .fixedSize()
                    }
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(Color.primary.opacity(0.04))
                    .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.plain)
            }

            if showSystemEmojiButton {
                Rectangle()
                    .fill(separatorColor)
                    .frame(width: 0.75, height: 15)
                Button(action: onOpenSystemEmoji) {
                    Text("更多…")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(Color.accentColor.opacity(0.12))
                        .clipShape(Capsule())
                        .fixedSize()
                }
                .buttonStyle(.plain)
            }
        }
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
                .fixedSize(horizontal: message.count <= 26, vertical: true)
                .frame(maxWidth: 360, alignment: .leading)
        }
    }
}

final class SwitchlessPreviewWindow {
    static let shared = SwitchlessPreviewWindow()

    private static let shadowInsets = NSEdgeInsets(top: 26, left: 32, bottom: 40, right: 32)
    private static let caretGap: CGFloat = 6

    private let panel: SwitchlessFloatingPanel
    private let canvasView = SwitchlessCanvasView(frame: .zero)
    private let contentClipView = SwitchlessFlippedView(frame: .zero)
    private let hosting = NSHostingView(rootView: AnyView(EmptyView()))
    private var surfaceView: NSView?
    private var glassSurfaceView: NSView?
    private var fallbackVisualEffectView: NSVisualEffectView?
    private var fallbackRimView: SwitchlessGlassRimView?

    private(set) var currentMode: SwitchlessPanelDisplayMode = .hidden
    let actionHubModel = SwitchlessActionHubModel()
    var actionHubCallbacks: SwitchlessActionHubCallbacks?
    var onClickOutsideHub: (() -> Void)?

    private var triggerShortLabel: String = "Caps Lock"
    private var noticeDismissWork: DispatchWorkItem?
    private var lastAnchor: NSRect?
    private var outsideClickMonitor: Any?

    var onConvertClick: (() -> Void)?
    var onForceAiClick: (() -> Void)?
    var onPolishClick: (() -> Void)?
    var onExplainClick: (() -> Void)?
    var onOpenPunctuationClick: (() -> Void)?
    var onOpenEmojiClick: (() -> Void)?
    var onRevertClick: (() -> Void)?
    var onCancelClick: (() -> Void)?
    var onPickCandidate: ((Int) -> Void)?
    var onPickPolishOption: ((Int) -> Void)?
    var onInsertQuickText: ((String) -> Void)?
    var onCopyText: ((String) -> Void)?
    var onOpenSystemEmoji: (() -> Void)?

    var isActionHubOpen: Bool {
        currentMode == .actionHub
    }

    var isInteractiveOverlayOpen: Bool {
        switch currentMode {
        case .actionHub, .actionMenu, .polishOptions, .explanation, .punctuationPicker, .emojiPicker:
            return true
        case .hidden, .preview, .busy, .notice:
            return false
        }
    }

    var activeOverlayDigitLimit: Int {
        switch currentMode {
        case .actionHub:
            return 5
        case .actionMenu(let canRevert, _, _):
            return canRevert ? 6 : 5
        case .polishOptions(let opts):
            return min(9, opts.count)
        case .punctuationPicker(let items), .emojiPicker(let items):
            return min(9, items.count)
        case .explanation, .hidden, .preview, .busy, .notice:
            return 0
        }
    }

    var currentCandidatesCount: Int {
        if case .preview(let p) = currentMode { return p.candidates.count }
        return 0
    }

    private init() {
        let p = SwitchlessFloatingPanel(
            contentRect: .zero,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: true
        )
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = false
        p.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()) + 1)
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        p.ignoresMouseEvents = false
        p.isReleasedWhenClosed = false
        p.hidesOnDeactivate = false
        p.isMovable = false
        self.panel = p

        contentClipView.wantsLayer = true
        contentClipView.layer?.masksToBounds = true
        contentClipView.layer?.cornerCurve = .continuous
        contentClipView.layer?.cornerRadius = 14

        // Keep `.intrinsicContentSize` so `fittingSize` reports the exact
        // natural SwiftUI card size while avoiding window size-constraint loops.
        hosting.sizingOptions = [.intrinsicContentSize]
        contentClipView.addSubview(hosting)

        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView(frame: .zero)
            glass.style = .regular
            glass.cornerRadius = 14
            glass.contentView = contentClipView
            canvasView.addSubview(glass)
            glassSurfaceView = glass
            surfaceView = glass
        } else {
            let effect = NSVisualEffectView(frame: .zero)
            effect.material = .menu
            effect.blendingMode = .behindWindow
            effect.state = .active
            effect.wantsLayer = true
            effect.layer?.masksToBounds = true
            effect.layer?.cornerCurve = .continuous
            effect.layer?.cornerRadius = 14

            effect.addSubview(contentClipView)
            let rim = SwitchlessGlassRimView(frame: .zero)
            effect.addSubview(rim)

            canvasView.addSubview(effect)
            fallbackVisualEffectView = effect
            fallbackRimView = rim
            surfaceView = effect
        }
        canvasView.surfaceView = surfaceView
        p.contentView = canvasView
    }

    func updateTriggerLabel(_ label: String) {
        DispatchQueue.main.async {
            self.triggerShortLabel = label
            if self.currentMode != .hidden {
                self.layoutAndShow(caret: self.lastAnchor)
            }
        }
    }

    func showPreview(_ preview: SwitchlessPreview, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            guard preview.active else {
                if case .preview = self.currentMode {
                    self.hideImmediate()
                }
                return
            }
            self.currentMode = .preview(preview)
            self.layoutAndShow(caret: caret)
        }
    }

    func showBusy(title: String, draft: String, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .busy(title: title, rawDraft: draft)
            self.layoutAndShow(caret: caret)
        }
    }

    func showActionHub(caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .actionHub
            self.installOutsideClickMonitor()
            self.layoutAndShow(caret: caret)
        }
    }

    func showActionMenu(canRevert: Bool, schemeLabel: String, hasDraft: Bool, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .actionMenu(
                canRevert: canRevert,
                schemeLabel: schemeLabel,
                hasDraft: hasDraft
            )
            self.layoutAndShow(caret: caret)
        }
    }

    func showPolishOptions(_ options: [SwitchlessPolishOption], caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .polishOptions(options)
            self.layoutAndShow(caret: caret)
        }
    }

    func showExplanation(source: String, text: String, caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .explanation(source: source, text: text)
            self.layoutAndShow(caret: caret)
        }
    }

    func showPunctuationPicker(_ items: [String], caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .punctuationPicker(items)
            self.layoutAndShow(caret: caret)
        }
    }

    func showEmojiPicker(_ items: [String], caret: NSRect?) {
        DispatchQueue.main.async {
            self.noticeDismissWork?.cancel()
            self.noticeDismissWork = nil
            self.currentMode = .emojiPicker(items)
            self.layoutAndShow(caret: caret)
        }
    }

    func showNotice(_ message: String, isError: Bool = false, duration: TimeInterval = 2.6, caret: NSRect?) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.noticeDismissWork?.cancel()
            self.currentMode = .notice(message: message, isError: isError)
            self.layoutAndShow(caret: caret)
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                if case .notice = self.currentMode {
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
        removeOutsideClickMonitor()
        noticeDismissWork?.cancel()
        noticeDismissWork = nil
        currentMode = .hidden
        panel.orderOut(nil)
    }

    private func installOutsideClickMonitor() {
        removeOutsideClickMonitor()
        outsideClickMonitor = NSEvent.addGlobalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown]
        ) { [weak self] _ in
            guard let self, self.currentMode == .actionHub else { return }
            let loc = NSEvent.mouseLocation
            let visibleCardFrame = NSRect(
                x: self.panel.frame.minX + Self.shadowInsets.left,
                y: self.panel.frame.minY + Self.shadowInsets.bottom,
                width: self.panel.frame.width - Self.shadowInsets.left - Self.shadowInsets.right,
                height: self.panel.frame.height - Self.shadowInsets.top - Self.shadowInsets.bottom
            )
            if !visibleCardFrame.contains(loc) {
                DispatchQueue.main.async {
                    self.onClickOutsideHub?()
                }
            }
        }
    }

    private func removeOutsideClickMonitor() {
        if let monitor = outsideClickMonitor {
            NSEvent.removeMonitor(monitor)
            outsideClickMonitor = nil
        }
    }

    private func cornerRadius(for mode: SwitchlessPanelDisplayMode, cardSize: NSSize) -> CGFloat {
        switch mode {
        case .actionHub:
            return 16
        case .preview(let p) where p.candidates.count > 1:
            return 14
        case .polishOptions, .explanation:
            return 14
        case .preview, .busy, .actionMenu, .punctuationPicker, .emojiPicker, .notice:
            // Single-row compact bars get a smooth concentric capsule silhouette.
            return min(18, cardSize.height / 2)
        case .hidden:
            return 14
        }
    }

    private func layoutAndShow(caret: NSRect?) {
        guard currentMode != .hidden else {
            hideImmediate()
            return
        }
        if currentMode != .actionHub {
            removeOutsideClickMonitor()
        }
        if let caret {
            lastAnchor = caret
        }

        let rootAnyView: AnyView
        if currentMode == .actionHub, let callbacks = actionHubCallbacks {
            rootAnyView = AnyView(
                SwitchlessActionHubView(model: actionHubModel, callbacks: callbacks)
            )
        } else {
            let contentView = SwitchlessFloatingContentView(
                mode: currentMode,
                triggerShortLabel: triggerShortLabel,
                onConvertClick: { [weak self] in self?.onConvertClick?() },
                onForceAiClick: { [weak self] in self?.onForceAiClick?() },
                onPolishClick: { [weak self] in self?.onPolishClick?() },
                onExplainClick: { [weak self] in self?.onExplainClick?() },
                onOpenPunctuationClick: { [weak self] in self?.onOpenPunctuationClick?() },
                onOpenEmojiClick: { [weak self] in self?.onOpenEmojiClick?() },
                onRevertClick: { [weak self] in self?.onRevertClick?() },
                onCancelClick: { [weak self] in self?.onCancelClick?() },
                onPickCandidate: { [weak self] idx in self?.onPickCandidate?(idx) },
                onPickPolishOption: { [weak self] idx in self?.onPickPolishOption?(idx) },
                onInsertQuickText: { [weak self] txt in self?.onInsertQuickText?(txt) },
                onCopyText: { [weak self] txt in self?.onCopyText?(txt) },
                onOpenSystemEmoji: { [weak self] in self?.onOpenSystemEmoji?() }
            )
            rootAnyView = AnyView(contentView)
        }

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        canvasView.refreshAppearanceColors()
        fallbackRimView?.refreshAppearanceColors()

        hosting.rootView = rootAnyView
        hosting.invalidateIntrinsicContentSize()
        let cardSize: NSSize
        if currentMode == .actionHub {
            cardSize = NSSize(
                width: SwitchlessActionHubView.panelWidth,
                height: SwitchlessActionHubView.panelHeight
            )
        } else {
            let fitting = hosting.fittingSize
            cardSize = NSSize(
                width: max(120, min(680, ceil(fitting.width))),
                height: max(34, min(520, ceil(fitting.height)))
            )
        }
        let radius = cornerRadius(for: currentMode, cardSize: cardSize)

        let anchor = caret ?? lastAnchor ?? NSRect(origin: NSEvent.mouseLocation, size: NSSize(width: 1, height: 18))
        let screen = NSScreen.screens.first { $0.frame.contains(anchor.origin) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let minX = visible.minX
        let maxX = max(minX, visible.maxX - cardSize.width)
        let cardX = min(max(anchor.minX, minX), maxX)
        let belowY = anchor.minY - Self.caretGap - cardSize.height
        let aboveY = anchor.maxY + Self.caretGap
        let cardY: CGFloat
        if belowY >= visible.minY {
            cardY = belowY
        } else if aboveY + cardSize.height <= visible.maxY {
            cardY = aboveY
        } else {
            let maxY = max(visible.minY, visible.maxY - cardSize.height)
            cardY = min(max(visible.minY, visible.minY), maxY)
        }
        let cardScreenRect = NSRect(x: cardX, y: cardY, width: cardSize.width, height: cardSize.height)
        let windowFrame = NSRect(
            x: cardScreenRect.minX - Self.shadowInsets.left,
            y: cardScreenRect.minY - Self.shadowInsets.bottom,
            width: cardScreenRect.width + Self.shadowInsets.left + Self.shadowInsets.right,
            height: cardScreenRect.height + Self.shadowInsets.top + Self.shadowInsets.bottom
        )
        let localCardRect = NSRect(
            x: Self.shadowInsets.left,
            y: Self.shadowInsets.bottom,
            width: cardSize.width,
            height: cardSize.height
        )

        panel.setFrame(windowFrame, display: false)
        canvasView.frame = NSRect(origin: .zero, size: windowFrame.size)
        surfaceView?.frame = localCardRect

        if #available(macOS 26.0, *), let glass = glassSurfaceView as? NSGlassEffectView {
            glass.cornerRadius = radius
            glass.layoutSubtreeIfNeeded()
            contentClipView.frame = glass.bounds
            contentClipView.layer?.cornerRadius = radius
        } else if let effect = fallbackVisualEffectView {
            effect.layer?.cornerRadius = radius
            contentClipView.frame = effect.bounds
            contentClipView.layer?.cornerRadius = radius
            fallbackRimView?.frame = effect.bounds
            fallbackRimView?.apply(size: effect.bounds.size, cornerRadius: radius)
        }

        hosting.frame = NSRect(origin: .zero, size: cardSize)
        hosting.layoutSubtreeIfNeeded()
        canvasView.updateShadow(cardRect: localCardRect, cornerRadius: radius)

        CATransaction.commit()
        panel.orderFrontRegardless()
    }
}
