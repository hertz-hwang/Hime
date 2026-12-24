// Hime macOS Switchless mode — non-activating Liquid Glass floating preview
// strip, clickable candidate chips, BYOK spinner, and Double-Tap Action Bar
// (`1 AI 转换 · 2 润色 · 3 撤销`).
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
    case actionMenu(canRevert: Bool, schemeLabel: String, hasDraft: Bool)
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
    let onRevertClick: () -> Void
    let onCancelClick: () -> Void
    let onPickCandidate: (Int) -> Void

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Group {
            switch mode {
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
        .fixedSize()
    }

    private var separatorColor: Color {
        Color(nsColor: .separatorColor).opacity(colorScheme == .dark ? 0.55 : 0.45)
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
            Rectangle()
                .fill(separatorColor)
                .frame(width: 0.5, height: 16)
            Button(action: onCancelClick) {
                Text("Esc")
                    .font(.system(size: 10.5, weight: .medium, design: .monospaced))
                    .foregroundStyle(.secondary)
                    .fixedSize()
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
                    .lineLimit(1)
                    .fixedSize()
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

    private var currentMode: SwitchlessPanelDisplayMode = .hidden
    private var triggerShortLabel: String = "Caps Lock"
    private var noticeDismissWork: DispatchWorkItem?
    private var lastAnchor: NSRect?

    var onConvertClick: (() -> Void)?
    var onForceAiClick: (() -> Void)?
    var onPolishClick: (() -> Void)?
    var onRevertClick: (() -> Void)?
    var onCancelClick: (() -> Void)?
    var onPickCandidate: ((Int) -> Void)?

    var isActionMenuOpen: Bool {
        if case .actionMenu = currentMode { return true }
        return false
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
        noticeDismissWork?.cancel()
        noticeDismissWork = nil
        currentMode = .hidden
        panel.orderOut(nil)
    }

    private func cornerRadius(for mode: SwitchlessPanelDisplayMode, cardSize: NSSize) -> CGFloat {
        switch mode {
        case .preview(let p) where p.candidates.count > 1:
            return 14
        case .preview, .busy, .actionMenu, .notice:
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
        if let caret {
            lastAnchor = caret
        }

        let contentView = SwitchlessFloatingContentView(
            mode: currentMode,
            triggerShortLabel: triggerShortLabel,
            onConvertClick: { [weak self] in self?.onConvertClick?() },
            onForceAiClick: { [weak self] in self?.onForceAiClick?() },
            onPolishClick: { [weak self] in self?.onPolishClick?() },
            onRevertClick: { [weak self] in self?.onRevertClick?() },
            onCancelClick: { [weak self] in self?.onCancelClick?() },
            onPickCandidate: { [weak self] idx in self?.onPickCandidate?(idx) }
        )

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        canvasView.refreshAppearanceColors()
        fallbackRimView?.refreshAppearanceColors()

        hosting.rootView = AnyView(contentView)
        hosting.invalidateIntrinsicContentSize()
        let fitting = hosting.fittingSize
        let cardSize = NSSize(
            width: max(120, min(680, ceil(fitting.width))),
            height: max(34, ceil(fitting.height))
        )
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
