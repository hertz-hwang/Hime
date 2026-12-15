// Hime input method — the custom candidate window (SPEC_MACOS §3).
//
// `IMKCandidates` cannot show a code line, per-candidate diff colors, a
// sliding focus highlight or an animated size change, so the shell owns a
// borderless transparent-canvas panel instead. The Rust engine still decides
// everything about the content: this file lays out the EngineResponse on a
// native Liquid Glass / vibrancy surface, colors its spans, follows the live
// caret, morphs card dimensions and slides the selection platter on GPU layers
// driven by a 120 Hz ProMotion display link.

import Cocoa
import QuartzCore
import SwiftUI

/// Commands a mouse click in the panel sends back through the engine. The
/// window never keeps typing state; every action is replayed as a key.
protocol CandidatePanelDelegate: AnyObject {
    /// Click on the candidate at `index` (0-based, current page).
    func candidatePanelDidSelect(_ index: Int)
    /// Page control click: -1 previous page, +1 next page.
    func candidatePanelDidPage(_ direction: Int)
    /// Caret line in global screen coordinates, asked while the panel is
    /// visible so it can follow scrolling, window moves and focus changes
    /// without waiting for the next keystroke. Nil keeps the current spot.
    func candidatePanelCaret() -> NSRect?
}

/// Everything the panel renders for one response.
struct CandidatePanelModel {
    var candidates: [EngineCandidate]
    /// Per-candidate annotation to draw behind the text, parallel to
    /// `candidates`. The engine decides what it says: the remaining coding
    /// (`~d`) for a prefix match, the active scheme's complete code for a 反查
    /// result. Empty strings draw nothing.
    var candidateNotes: [String]
    /// Zero-based focused candidate, the one Space commits.
    var focus: Int
    var codeLine: String
    var showCodeLine: Bool
    var page: Int
    var pageCount: Int
    var vertical: Bool
    var fontSize: CGFloat

    /// Whether the code line has anything to draw. Only a non-embedded
    /// preedit with a non-empty code puts it in the window.
    var showsCodeLine: Bool {
        showCodeLine && !codeLine.isEmpty
    }

    /// Whether the page indicator has more than one page to move between.
    var showsFooter: Bool {
        pageCount > 1
    }

    /// Single-row horizontal bar with no code header takes a concentric
    /// capsule silhouette, matching macOS floating glass pills.
    var isHorizontalCapsule: Bool {
        !vertical && !showsCodeLine && !candidates.isEmpty
    }
}

/// Dimensions derived once per response: the panel size used for placement,
/// concentric corner radii, and fixed column widths so moving focus never
/// shifts text or triggers a resize.
struct CandidatePanelMetrics {
    let size: NSSize
    /// Content area width inside the outer panel inset. Vertical rows and the
    /// horizontal container span this width so selection highlights and
    /// hairlines align cleanly even when the code line is widest.
    let innerWidth: CGFloat
    let panelInset: CGFloat
    let outerCornerRadius: CGFloat
    let itemCornerRadius: CGFloat
    let badgeSize: CGFloat
    let rowHeight: CGFloat
    let rowSpacing: CGFloat
    let codeHeight: CGFloat
    let codeBlockHeight: CGFloat
    let footerHeight: CGFloat
    let fontSize: CGFloat
    let indexFontSize: CGFloat
    let codeFontSize: CGFloat
    let noteFontSize: CGFloat
    let footerFontSize: CGFloat
    let indexGap: CGFloat
    let inlineNoteGap: CGFloat
    let verticalNoteGap: CGFloat
    let pillPadLeading: CGFloat
    let pillPadTrailing: CGFloat
    let verticalRowPadLeading: CGFloat
    let verticalRowPadTrailing: CGFloat
    let codePadX: CGFloat
    let footerChevronWidth: CGFloat
    let isVertical: Bool
    let candidateCount: Int
    /// Width of each horizontal pill, parallel to `CandidatePanelModel.candidates`.
    let pillWidths: [CGFloat]

    init(model: CandidatePanelModel) {
        let fontSize = model.fontSize
        let panelInset = max(5, min(8, (fontSize * 0.3125).rounded()))
        let indexFontSize = max(10, (fontSize * 0.68).rounded())
        let codeFontSize = max(11, (fontSize * 0.78).rounded())
        let noteFontSize = max(10, (fontSize * 0.72).rounded())
        let footerFontSize = max(10, (fontSize * 0.6875).rounded())

        let textFont = NSFont.systemFont(ofSize: fontSize, weight: .regular)
        let codeFont = NSFont.monospacedSystemFont(ofSize: codeFontSize, weight: .medium)
        let noteFont = NSFont.monospacedSystemFont(ofSize: noteFontSize, weight: .regular)
        let footerFont = NSFont.monospacedDigitSystemFont(ofSize: footerFontSize, weight: .medium)

        // Match the index circle diameter closely to the CJK em-box so the
        // numeral centers optically against Chinese glyphs at every font size.
        let badgeSize = max(16, (fontSize * 1.06).rounded())
        let textLineHeight = himeSampleLineHeight("汉Ag", textFont)
        let rowPadY = max(4, min(7, (fontSize * 0.28).rounded()))
        let rawRowHeight = max(badgeSize + 10, ceil(textLineHeight) + rowPadY * 2)
        // Even row height gives horizontal capsules exact semicircular end caps.
        let rowHeight = rawRowHeight.truncatingRemainder(dividingBy: 2) == 0
            ? rawRowHeight
            : rawRowHeight + 1
        let rowSpacing: CGFloat = CandidatePanelConst.verticalRowSpacing

        // Concentric geometry (Apple HIG): R_outer = R_inner + panelInset.
        // A single-row horizontal bar uses a full concentric capsule whose
        // circular index badge also sits concentric with the left arc.
        let isCapsule = model.isHorizontalCapsule
        let itemCornerRadius: CGFloat = isCapsule
            ? rowHeight / 2
            : max(8, min(12, (fontSize * 0.5625).rounded()))
        let outerCornerRadius = itemCornerRadius + panelInset

        let capsuleEdgeInset = max(6, ((rowHeight - badgeSize) / 2).rounded())
        let pillPadLeading: CGFloat = isCapsule
            ? capsuleEdgeInset
            : max(6, (fontSize * 0.375).rounded())
        let pillPadTrailing: CGFloat = isCapsule
            ? max(10, (fontSize * 0.625).rounded())
            : max(9, (fontSize * 0.5625).rounded())
        let verticalRowPadLeading = max(7, (fontSize * 0.4375).rounded())
        let verticalRowPadTrailing = max(10, (fontSize * 0.625).rounded())
        let showsCandidates = !model.candidates.isEmpty
        let codePadX: CGFloat = showsCandidates
            ? (model.vertical ? verticalRowPadLeading : pillPadLeading)
            : max(10, (fontSize * 0.625).rounded())

        let indexGap: CGFloat = model.vertical
            ? max(7, (fontSize * 0.4375).rounded())
            : max(5, (fontSize * 0.3125).rounded())
        let inlineNoteGap = max(4, (fontSize * 0.25).rounded())
        let verticalNoteGap = max(14, (fontSize * 0.875).rounded())

        // A small width slack absorbs subpixel rounding between AppKit glyph
        // measurement and SwiftUI text layout so labels never clip or wrap.
        let textWidths = model.candidates.map { himeTextWidth($0.text, textFont) + 2 }
        let noteWidths = model.candidateNotes.map { $0.isEmpty ? 0 : himeTextWidth($0, noteFont) + 2 }
        let maxNoteWidth = noteWidths.max() ?? 0

        let showsCode = model.showsCodeLine
        let showsCodeDivider = showsCode && showsCandidates
        let codeLineWidth = showsCode
            ? himeTextWidth(model.codeLine, codeFont)
                + CandidatePanelConst.caretSpacing
                + CandidatePanelConst.caretWidth + 2
            : 0
        let codeLineFullWidth = showsCode ? codeLineWidth + codePadX * 2 : 0
        let codeTextHeight = himeSampleLineHeight("Ag`", codeFont)
        let codeHeight = ceil(codeTextHeight) + (showsCandidates ? 4 : 6)
        let codeBlockHeight: CGFloat = showsCode
            ? codeHeight
                + (showsCodeDivider
                    ? CandidatePanelConst.codeDividerTopGap
                        + CandidatePanelConst.hairlineLayoutThickness
                        + CandidatePanelConst.codeDividerBottomGap
                    : 0)
            : 0

        let footerChevronWidth = max(18, (fontSize * 1.125).rounded())
        let footerText = "\(max(model.page, 1))/\(max(model.pageCount, 1))"
        let footerLabelWidth = model.showsFooter ? himeTextWidth(footerText, footerFont) + 2 : 0
        let footerControlsWidth = model.showsFooter
            ? footerChevronWidth * 2
                + CandidatePanelConst.footerSpacing * 2
                + footerLabelWidth
            : 0
        let footerTextHeight = himeSampleLineHeight("1/9", footerFont)
        let footerHeight = max(18, ceil(footerTextHeight) + 2)
        let horizontalFooterTrailingPad: CGFloat = isCapsule
            ? CandidatePanelConst.horizontalCapsuleFooterTrailingPad
            : CandidatePanelConst.horizontalFooterTrailingPad

        let pillWidths = model.candidates.indices.map { index -> CGFloat in
            let note = index < noteWidths.count ? noteWidths[index] : 0
            let noteExtra = note > 0 ? inlineNoteGap + note : 0
            return pillPadLeading + badgeSize + indexGap + textWidths[index]
                + noteExtra + pillPadTrailing
        }

        var width: CGFloat
        var height = panelInset * 2
        if model.vertical {
            // The annotation column shares the widest note across rows and
            // right-aligns like a macOS menu shortcut.
            let widestRow = model.candidates.indices.map { index -> CGFloat in
                let note = index < noteWidths.count ? noteWidths[index] : 0
                return verticalRowPadLeading + badgeSize + indexGap + textWidths[index]
                    + (note > 0 ? verticalNoteGap + maxNoteWidth : 0)
                    + verticalRowPadTrailing
            }.max() ?? 0
            let footerFullWidth = footerControlsWidth > 0
                ? footerControlsWidth + verticalRowPadLeading * 2
                : 0
            width = max(widestRow, max(codeLineFullWidth, footerFullWidth))
            if showsCandidates {
                height += CGFloat(model.candidates.count) * rowHeight
                if model.candidates.count > 1 {
                    height += CGFloat(model.candidates.count - 1) * rowSpacing
                }
            }
            height += codeBlockHeight
            if footerControlsWidth > 0 {
                height += CandidatePanelConst.footerDividerTopGap
                    + CandidatePanelConst.hairlineLayoutThickness
                    + CandidatePanelConst.footerDividerBottomGap
                    + footerHeight
            }
        } else {
            var row = pillWidths.reduce(0, +)
            if pillWidths.count > 1 {
                row += CGFloat(pillWidths.count - 1) * CandidatePanelConst.candidateGap
            }
            if footerControlsWidth > 0 {
                if !pillWidths.isEmpty {
                    row += CandidatePanelConst.horizontalFooterDividerLeading
                        + CandidatePanelConst.hairlineLayoutThickness
                        + CandidatePanelConst.horizontalFooterDividerTrailing
                }
                row += footerControlsWidth + horizontalFooterTrailingPad
            }
            width = max(row, codeLineFullWidth)
            if showsCandidates { height += rowHeight }
            height += codeBlockHeight
        }

        // Exact height for horizontal capsules preserves perfect semicircular
        // end caps; multi-row panels keep 1pt slack against layout rounding.
        let hasContent = showsCandidates || showsCode
        let finalHeight = isCapsule ? ceil(height) : ceil(height) + 1
        self.size = hasContent
            ? NSSize(width: ceil(width + panelInset * 2), height: finalHeight)
            : .zero
        self.innerWidth = ceil(width)
        self.panelInset = panelInset
        self.outerCornerRadius = outerCornerRadius
        self.itemCornerRadius = itemCornerRadius
        self.badgeSize = badgeSize
        self.rowHeight = rowHeight
        self.rowSpacing = rowSpacing
        self.codeHeight = codeHeight
        self.codeBlockHeight = codeBlockHeight
        self.footerHeight = footerHeight
        self.fontSize = fontSize
        self.indexFontSize = indexFontSize
        self.codeFontSize = codeFontSize
        self.noteFontSize = noteFontSize
        self.footerFontSize = footerFontSize
        self.indexGap = indexGap
        self.inlineNoteGap = inlineNoteGap
        self.verticalNoteGap = verticalNoteGap
        self.pillPadLeading = pillPadLeading
        self.pillPadTrailing = pillPadTrailing
        self.verticalRowPadLeading = verticalRowPadLeading
        self.verticalRowPadTrailing = verticalRowPadTrailing
        self.codePadX = codePadX
        self.footerChevronWidth = footerChevronWidth
        self.isVertical = model.vertical
        self.candidateCount = model.candidates.count
        self.pillWidths = pillWidths
    }

    /// Frame of candidate `index` in top-down content coordinates so the
    /// GPU-backed selection platter matches the SwiftUI row or pill geometry.
    func itemRect(at index: Int) -> CGRect? {
        guard index >= 0, index < candidateCount else { return nil }
        let yStart = panelInset + codeBlockHeight
        if isVertical {
            let y = yStart + CGFloat(index) * (rowHeight + rowSpacing)
            return CGRect(x: panelInset, y: y, width: innerWidth, height: rowHeight)
        }
        guard index < pillWidths.count else { return nil }
        var x = panelInset
        for i in 0..<index {
            x += pillWidths[i] + CandidatePanelConst.candidateGap
        }
        return CGRect(x: x, y: yStart, width: pillWidths[index], height: rowHeight)
    }
}

private enum CandidatePanelConst {
    static let verticalRowSpacing: CGFloat = 2
    /// Horizontal gap between adjacent candidate pills.
    static let candidateGap: CGFloat = 3
    /// Drawn hairline stroke (1px on Retina) and its integer layout budget.
    static let hairlineThickness: CGFloat = 0.5
    static let hairlineLayoutThickness: CGFloat = 1
    static let hairlineInsetX: CGFloat = 6
    static let codeDividerTopGap: CGFloat = 3
    static let codeDividerBottomGap: CGFloat = 5
    static let footerDividerTopGap: CGFloat = 4
    static let footerDividerBottomGap: CGFloat = 3
    static let footerSpacing: CGFloat = 1
    static let horizontalFooterDividerLeading: CGFloat = 5
    static let horizontalFooterDividerTrailing: CGFloat = 4
    static let horizontalFooterTrailingPad: CGFloat = 3
    static let horizontalCapsuleFooterTrailingPad: CGFloat = 5
    /// Distance between the panel edge and the caret line.
    static let caretGap: CGFloat = 4
    static let caretWidth: CGFloat = 1.5
    static let caretSpacing: CGFloat = 2.5
}

private func himeTextWidth(_ text: String, _ font: NSFont) -> CGFloat {
    guard !text.isEmpty else { return 0 }
    return ceil((text as NSString).size(withAttributes: [.font: font]).width)
}

private func himeSampleLineHeight(_ sample: String, _ font: NSFont) -> CGFloat {
    let measured = (sample as NSString).size(withAttributes: [.font: font]).height
    let metrics = font.ascender - font.descender + font.leading
    return ceil(max(measured, metrics))
}

private func himeContinuousRoundedRectPath(in rect: CGRect, cornerRadius: CGFloat) -> CGPath {
    guard rect.width > 0, rect.height > 0 else {
        return CGPath(rect: .zero, transform: nil)
    }
    let clamped = max(0, min(cornerRadius, min(rect.width, rect.height) / 2))
    return RoundedRectangle(cornerRadius: clamped, style: .continuous)
        .path(in: rect)
        .cgPath
}

private func himeMakeVerticalGradientLayer() -> CAGradientLayer {
    let layer = CAGradientLayer()
    layer.startPoint = CGPoint(x: 0.5, y: 0)
    layer.endPoint = CGPoint(x: 0.5, y: 1)
    return layer
}

private func himeMakeStrokeMaskLayer(lineWidth: CGFloat) -> CAShapeLayer {
    let mask = CAShapeLayer()
    mask.fillColor = nil
    mask.strokeColor = NSColor.black.cgColor
    mask.lineWidth = lineWidth
    return mask
}

private func himeUpdateStrokeMask(_ mask: CAShapeLayer,
                                  bounds: CGRect,
                                  cornerRadius: CGFloat,
                                  lineWidth: CGFloat) {
    mask.frame = bounds
    guard bounds.width > lineWidth, bounds.height > lineWidth else {
        mask.path = nil
        return
    }
    let insetRect = bounds.insetBy(dx: lineWidth / 2, dy: lineWidth / 2)
    let radius = max(0, cornerRadius - lineWidth / 2)
    mask.path = himeContinuousRoundedRectPath(in: insetRect, cornerRadius: radius)
}

/// Closed-form damped harmonic oscillator evaluated analytically per frame so
/// step size changes between 60 Hz, 120 Hz and ProMotion idle rates never
/// drift or destabilize.
private struct AnalyticSpring1D {
    var value: CGFloat
    var velocity: CGFloat = 0
    var target: CGFloat
    var response: CFTimeInterval
    var dampingRatio: CGFloat

    init(value: CGFloat, response: CFTimeInterval = 0.16, dampingRatio: CGFloat = 1) {
        self.value = value
        self.target = value
        self.response = response
        self.dampingRatio = dampingRatio
    }

    var omega: CGFloat {
        2 * .pi / CGFloat(max(response, 0.001))
    }

    var isSettled: Bool {
        abs(value - target) < 0.15 && abs(velocity) < 0.5
    }

    mutating func snap(to newValue: CGFloat) {
        value = newValue
        target = newValue
        velocity = 0
    }

    mutating func retarget(to newTarget: CGFloat,
                          response: CFTimeInterval,
                          dampingRatio: CGFloat,
                          clampNoOvershoot: Bool) {
        target = newTarget
        self.response = response
        self.dampingRatio = dampingRatio
        if clampNoOvershoot {
            let delta = newTarget - value
            if delta == 0 || velocity * delta < 0 {
                velocity = 0
            } else {
                let maxSpeed = omega * abs(delta)
                if abs(velocity) > maxSpeed {
                    velocity = velocity >= 0 ? maxSpeed : -maxSpeed
                }
            }
        }
    }

    mutating func step(dt: CFTimeInterval) {
        guard dt > 0 else { return }
        let d0 = value - target
        let v0 = velocity
        let w = omega
        let t = CGFloat(dt)
        if dampingRatio >= 1 {
            let c1 = d0
            let c2 = v0 + w * d0
            let e = exp(-w * t)
            let d = (c1 + c2 * t) * e
            value = target + d
            velocity = (c2 - w * (c1 + c2 * t)) * e
        } else {
            let zeta = max(dampingRatio, 0.01)
            let wd = w * sqrt(1 - zeta * zeta)
            let a = d0
            let b = (v0 + zeta * w * d0) / wd
            let e = exp(-zeta * w * t)
            let c = cos(wd * t)
            let s = sin(wd * t)
            value = target + e * (a * c + b * s)
            velocity = e * ((b * wd - zeta * w * a) * c - (a * wd + zeta * w * b) * s)
        }
    }
}

private final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

private final class NonInteractiveImageView: NSImageView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// GPU-composited hairline rim overlay used on the macOS 13–15 vibrancy
/// fallback surface; on macOS 26+, `NSGlassEffectView` supplies its own optical
/// specular edge.
private final class FallbackGlassRimView: NSView {
    private static let lineWidth: CGFloat = 0.75
    private let gradientLayer = himeMakeVerticalGradientLayer()
    private let strokeMaskLayer = himeMakeStrokeMaskLayer(lineWidth: FallbackGlassRimView.lineWidth)
    private var currentCornerRadius: CGFloat = 14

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
        fatalError("FallbackGlassRimView is created programmatically")
    }

    func apply(size: CGSize, cornerRadius: CGFloat) {
        currentCornerRadius = cornerRadius
        let rect = CGRect(origin: .zero, size: size)
        gradientLayer.frame = rect
        himeUpdateStrokeMask(strokeMaskLayer,
                             bounds: rect,
                             cornerRadius: cornerRadius,
                             lineWidth: Self.lineWidth)
    }

    override func layout() {
        super.layout()
        apply(size: bounds.size, cornerRadius: currentCornerRadius)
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

/// GPU-composited tinted translucent selection platter that slides at 120 Hz
/// behind the candidate text layer. Keeping the platter translucent preserves
/// full contrast for orange/red/green diff spans as focus glides across items.
private final class SelectionPlatterView: NSView {
    private let fillLayer: CAGradientLayer = {
        let layer = himeMakeVerticalGradientLayer()
        layer.cornerCurve = .continuous
        layer.masksToBounds = true
        return layer
    }()
    private let borderGradientLayer = himeMakeVerticalGradientLayer()
    private let borderMaskLayer = himeMakeStrokeMaskLayer(lineWidth: CandidatePanelConst.hairlineThickness)

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.masksToBounds = false
        borderGradientLayer.mask = borderMaskLayer
        layer?.addSublayer(fillLayer)
        layer?.addSublayer(borderGradientLayer)
        updateScale()
        refreshAppearanceColors()
    }

    required init?(coder: NSCoder) {
        fatalError("SelectionPlatterView is created programmatically")
    }

    func apply(frame newFrame: CGRect, cornerRadius: CGFloat) {
        let width = max(newFrame.width, 1)
        let height = max(newFrame.height, 1)
        let clampedRadius = max(0, min(cornerRadius, min(width, height) / 2))
        frame = CGRect(x: newFrame.origin.x, y: newFrame.origin.y, width: width, height: height)
        let rect = CGRect(x: 0, y: 0, width: width, height: height)
        fillLayer.frame = rect
        fillLayer.cornerRadius = clampedRadius
        borderGradientLayer.frame = rect
        himeUpdateStrokeMask(borderMaskLayer,
                             bounds: rect,
                             cornerRadius: clampedRadius,
                             lineWidth: CandidatePanelConst.hairlineThickness)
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
            let accent = NSColor.controlAccentColor
            fillLayer.colors = isDark
                ? [accent.withAlphaComponent(0.24).cgColor, accent.withAlphaComponent(0.30).cgColor]
                : [accent.withAlphaComponent(0.11).cgColor, accent.withAlphaComponent(0.16).cgColor]
            borderGradientLayer.colors = isDark
                ? [NSColor.white.withAlphaComponent(0.18).cgColor, accent.withAlphaComponent(0.20).cgColor]
                : [NSColor.white.withAlphaComponent(0.65).cgColor, accent.withAlphaComponent(0.16).cgColor]
        }
    }

    private func updateScale() {
        let scale = window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
        fillLayer.contentsScale = scale
        borderGradientLayer.contentsScale = scale
        borderMaskLayer.contentsScale = scale
    }
}

/// Transparent padded canvas hosting the morphing glass card and a cutout-masked
/// dual-layer drop shadow. Pixels outside `surfaceView` pass clicks through to
/// underlying applications.
private final class CandidateCanvasView: NSView {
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
        fatalError("CandidateCanvasView is created programmatically")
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

        let cardPath = himeContinuousRoundedRectPath(in: cardRect, cornerRadius: cornerRadius)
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

/// On-demand VSync driver requesting up to 120 Hz on ProMotion displays while
/// any candidate panel animation is active, then pausing so ProMotion can
/// drop its refresh rate at idle.
private final class CandidateFrameDriver: NSObject {
    weak var window: NSWindow?
    var onFrame: ((CFTimeInterval) -> Void)?

    private var displayLinkStorage: AnyObject?
    private var fallbackTimer: Timer?
    private(set) var isActive = false

    var canDriveDisplay: Bool {
        window?.screen != nil
    }

    func start() {
        isActive = true
        if #available(macOS 14.0, *) {
            ensureDisplayLink()?.isPaused = false
            updatePreferredFrameRate()
        } else {
            guard fallbackTimer == nil else { return }
            let maxFPS = Double(max(60, (window?.screen ?? NSScreen.main)?.maximumFramesPerSecond ?? 120))
            let timer = Timer(timeInterval: 1.0 / maxFPS, repeats: true) { [weak self] _ in
                guard let self, self.isActive else { return }
                self.onFrame?(CACurrentMediaTime())
            }
            RunLoop.main.add(timer, forMode: .common)
            fallbackTimer = timer
        }
    }

    func pause() {
        isActive = false
        if #available(macOS 14.0, *) {
            (displayLinkStorage as? CADisplayLink)?.isPaused = true
        } else {
            fallbackTimer?.invalidate()
            fallbackTimer = nil
        }
    }

    func invalidate() {
        isActive = false
        if #available(macOS 14.0, *) {
            (displayLinkStorage as? CADisplayLink)?.invalidate()
            displayLinkStorage = nil
        } else {
            fallbackTimer?.invalidate()
            fallbackTimer = nil
        }
    }

    func updatePreferredFrameRateIfAvailable() {
        if #available(macOS 14.0, *) {
            updatePreferredFrameRate()
        }
    }

    @available(macOS 14.0, *)
    private func ensureDisplayLink() -> CADisplayLink? {
        if let existing = displayLinkStorage as? CADisplayLink {
            return existing
        }
        guard let window else { return nil }
        let link = window.displayLink(target: self, selector: #selector(handleDisplayLink(_:)))
        link.add(to: .main, forMode: .common)
        displayLinkStorage = link
        return link
    }

    @available(macOS 14.0, *)
    private func updatePreferredFrameRate() {
        guard let link = displayLinkStorage as? CADisplayLink else { return }
        let maxFPS = Float(max(60, (window?.screen ?? NSScreen.main)?.maximumFramesPerSecond ?? 120))
        let minFPS = min(Float(80), maxFPS)
        link.preferredFrameRateRange = CAFrameRateRange(minimum: minFPS,
                                                        maximum: maxFPS,
                                                        preferred: maxFPS)
    }

    @available(macOS 14.0, *)
    @objc private func handleDisplayLink(_ link: CADisplayLink) {
        guard isActive else { return }
        onFrame?(link.targetTimestamp)
    }
}

/// The foreground content of the candidate panel. The glass/vibrancy surface
/// and sliding selection platter live in AppKit/CoreAnimation behind this view
/// so both resize morphs and focus changes animate at native ProMotion rates
/// without triggering SwiftUI layout passes.
struct CandidatePanelView: View {
    let model: CandidatePanelModel
    let metrics: CandidatePanelMetrics
    let onSelect: (Int) -> Void
    let onPage: (Int) -> Void

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if model.showsCodeLine {
                codeLine
                    .padding(.horizontal, metrics.codePadX)
                if !model.candidates.isEmpty {
                    horizontalHairline
                        .padding(.top, CandidatePanelConst.codeDividerTopGap)
                        .padding(.bottom, CandidatePanelConst.codeDividerBottomGap)
                }
            }
            if !model.candidates.isEmpty {
                if model.vertical {
                    verticalCandidates
                } else {
                    horizontalCandidates
                }
            }
            if model.showsFooter && model.vertical {
                horizontalHairline
                    .padding(.top, CandidatePanelConst.footerDividerTopGap)
                    .padding(.bottom, CandidatePanelConst.footerDividerBottomGap)
                pageFooter
                    .frame(height: metrics.footerHeight)
                    .padding(.horizontal, metrics.verticalRowPadLeading)
                    .frame(width: metrics.innerWidth, alignment: .trailing)
            }
        }
        .padding(metrics.panelInset)
        .fixedSize()
        .frame(width: metrics.size.width, height: metrics.size.height, alignment: .topLeading)
    }

    /// Encoding header with a sleek insertion caret, matching the inline
    /// composition cursor when preedit is rendered inside the panel.
    private var codeLine: some View {
        HStack(alignment: .center, spacing: CandidatePanelConst.caretSpacing) {
            Text(model.codeLine)
                .font(.system(size: metrics.codeFontSize, weight: .medium, design: .monospaced))
                .foregroundColor(primaryText.opacity(0.92))
                .lineLimit(1)
                .fixedSize()
            Capsule(style: .continuous)
                .fill(accent)
                .frame(width: CandidatePanelConst.caretWidth,
                       height: max(12, (metrics.codeFontSize * 1.18).rounded()))
        }
        .frame(height: metrics.codeHeight, alignment: .leading)
    }

    private var horizontalHairline: some View {
        Rectangle()
            .fill(separator)
            .frame(width: max(0, metrics.innerWidth - CandidatePanelConst.hairlineInsetX * 2),
                   height: CandidatePanelConst.hairlineThickness)
            .padding(.horizontal, CandidatePanelConst.hairlineInsetX)
            .frame(height: CandidatePanelConst.hairlineLayoutThickness, alignment: .center)
    }

    private var verticalCandidates: some View {
        VStack(alignment: .leading, spacing: metrics.rowSpacing) {
            ForEach(Array(model.candidates.enumerated()), id: \.offset) { index, candidate in
                verticalCandidateRow(candidate, index: index)
                    .padding(.leading, metrics.verticalRowPadLeading)
                    .padding(.trailing, metrics.verticalRowPadTrailing)
                    .frame(width: metrics.innerWidth, height: metrics.rowHeight, alignment: .leading)
                    .contentShape(RoundedRectangle(cornerRadius: metrics.itemCornerRadius,
                                                   style: .continuous))
                    .onTapGesture { onSelect(index) }
            }
        }
    }

    private var horizontalCandidates: some View {
        HStack(alignment: .center, spacing: 0) {
            HStack(alignment: .center, spacing: CandidatePanelConst.candidateGap) {
                ForEach(Array(model.candidates.enumerated()), id: \.offset) { index, candidate in
                    horizontalCandidateRow(candidate, index: index)
                        .padding(.leading, metrics.pillPadLeading)
                        .padding(.trailing, metrics.pillPadTrailing)
                        .frame(width: index < metrics.pillWidths.count
                               ? metrics.pillWidths[index] : nil,
                               height: metrics.rowHeight, alignment: .leading)
                        .contentShape(RoundedRectangle(cornerRadius: metrics.itemCornerRadius,
                                                       style: .continuous))
                        .onTapGesture { onSelect(index) }
                }
            }
            if model.showsFooter {
                Spacer(minLength: 0)
                if !model.candidates.isEmpty {
                    Rectangle()
                        .fill(separator)
                        .frame(width: CandidatePanelConst.hairlineThickness,
                               height: max(12, (metrics.rowHeight * 0.52).rounded()))
                        .frame(width: CandidatePanelConst.hairlineLayoutThickness)
                        .padding(.leading, CandidatePanelConst.horizontalFooterDividerLeading)
                        .padding(.trailing, CandidatePanelConst.horizontalFooterDividerTrailing)
                }
                pageFooter
                    .padding(.trailing, model.isHorizontalCapsule
                             ? CandidatePanelConst.horizontalCapsuleFooterTrailingPad
                             : CandidatePanelConst.horizontalFooterTrailingPad)
            }
        }
        .frame(width: metrics.innerWidth, height: metrics.rowHeight, alignment: .leading)
    }

    private func verticalCandidateRow(_ candidate: EngineCandidate, index: Int) -> some View {
        let selected = index == model.focus
        let note = index < model.candidateNotes.count ? model.candidateNotes[index] : ""
        return HStack(alignment: .center, spacing: 0) {
            indexBadge(index: index, selected: selected)
            candidateText(candidate, baseColor: primaryText)
                .font(.system(size: metrics.fontSize, weight: .regular))
                .lineLimit(1)
                .fixedSize()
                .padding(.leading, metrics.indexGap)
            if !note.isEmpty {
                Spacer(minLength: metrics.verticalNoteGap)
                Text(note)
                    .font(.system(size: metrics.noteFontSize, weight: .regular, design: .monospaced))
                    .foregroundColor(selected ? secondaryText : tertiaryText)
                    .lineLimit(1)
                    .fixedSize()
            }
        }
    }

    private func horizontalCandidateRow(_ candidate: EngineCandidate, index: Int) -> some View {
        let selected = index == model.focus
        let note = index < model.candidateNotes.count ? model.candidateNotes[index] : ""
        return HStack(alignment: .center, spacing: 0) {
            indexBadge(index: index, selected: selected)
            candidateText(candidate, baseColor: primaryText)
                .font(.system(size: metrics.fontSize, weight: .regular))
                .lineLimit(1)
                .fixedSize()
                .padding(.leading, metrics.indexGap)
            if !note.isEmpty {
                Text(note)
                    .font(.system(size: metrics.noteFontSize, weight: .regular, design: .monospaced))
                    .foregroundColor(selected ? secondaryText : tertiaryText)
                    .lineLimit(1)
                    .fixedSize()
                    .padding(.leading, metrics.inlineNoteGap)
            }
        }
    }

    /// Circular accent badge on the focused item; quiet bare numeral on others.
    /// Both share the exact `badgeSize` footprint so moving focus with arrow
    /// keys never shifts a single pixel of candidate text.
    private func indexBadge(index: Int, selected: Bool) -> some View {
        ZStack {
            if selected {
                Circle()
                    .fill(accent)
                    .overlay(
                        Circle()
                            .strokeBorder(Color.white.opacity(colorScheme == .dark ? 0.22 : 0.28),
                                          lineWidth: 0.5)
                    )
            }
            Text("\(index + 1)")
                .font(.system(size: metrics.indexFontSize,
                              weight: selected ? .semibold : .medium))
                .monospacedDigit()
                .foregroundColor(selected
                                 ? .white
                                 : secondaryText.opacity(colorScheme == .dark ? 0.72 : 0.68))
        }
        .frame(width: metrics.badgeSize, height: metrics.badgeSize)
    }

    /// Candidate text with diff runs. Spans are relative to the first
    /// candidate; equal runs use the normal text color.
    private func candidateText(_ candidate: EngineCandidate, baseColor: Color) -> Text {
        guard !candidate.spans.isEmpty else {
            return Text(candidate.text).foregroundColor(baseColor)
        }
        var attributed = AttributedString()
        for span in candidate.spans {
            var run = AttributedString(span.text)
            run.foregroundColor = span.kind == .equal ? baseColor : diffColor(span.kind)
            attributed.append(run)
        }
        return Text(attributed)
    }

    /// Page indicator with chevrons. Boundary chevrons dim smoothly on the
    /// first or last page while still replaying the engine's paging keys.
    private var pageFooter: some View {
        let canPagePrev = model.page > 1
        let canPageNext = model.page < model.pageCount
        return HStack(alignment: .center, spacing: CandidatePanelConst.footerSpacing) {
            pageButton("chevron.left", enabled: canPagePrev, help: "上一页") { onPage(-1) }
            Text("\(model.page)/\(model.pageCount)")
                .font(.system(size: metrics.footerFontSize, weight: .medium))
                .monospacedDigit()
                .foregroundColor(secondaryText)
                .fixedSize()
            pageButton("chevron.right", enabled: canPageNext, help: "下一页") { onPage(1) }
        }
    }

    private func pageButton(_ symbol: String,
                            enabled: Bool,
                            help: String,
                            action: @escaping () -> Void) -> some View {
        Image(systemName: symbol)
            .font(.system(size: max(9, metrics.footerFontSize - 1.5), weight: .semibold))
            .foregroundColor(enabled ? secondaryText : tertiaryText.opacity(0.45))
            .frame(width: metrics.footerChevronWidth,
                   height: model.vertical ? metrics.footerHeight : metrics.rowHeight)
            .contentShape(Rectangle())
            .onTapGesture(perform: action)
            .help(help)
    }

    private var primaryText: Color {
        Color(nsColor: .labelColor)
    }

    private var secondaryText: Color {
        Color(nsColor: .secondaryLabelColor)
    }

    private var tertiaryText: Color {
        Color(nsColor: .tertiaryLabelColor)
    }

    private var separator: Color {
        Color(nsColor: .separatorColor).opacity(colorScheme == .dark ? 0.55 : 0.45)
    }

    private var accent: Color {
        Color(nsColor: .controlAccentColor)
    }

    /// Semantic diff palette harmonized with Apple system hues for high
    /// contrast across both Light/Dark glass and the focused selection platter.
    private func diffColor(_ kind: EngineDiffKind) -> Color {
        switch kind {
        case .equal:
            return primaryText
        case .modified:
            return colorScheme == .dark
                ? Color(red: 1.000, green: 0.624, blue: 0.251)
                : Color(red: 0.784, green: 0.310, blue: 0.000)
        case .deleted:
            return colorScheme == .dark
                ? Color(red: 1.000, green: 0.412, blue: 0.380)
                : Color(red: 0.788, green: 0.141, blue: 0.196)
        case .inserted:
            return colorScheme == .dark
                ? Color(red: 0.251, green: 0.808, blue: 0.416)
                : Color(red: 0.094, green: 0.486, blue: 0.208)
        }
    }
}

/// The floating candidate window: a borderless, non-activating panel that hosts
/// a transparent padded canvas so the glass card, cutout drop shadow, outgoing
/// ghost snapshot, and sliding selection platter all animate on GPU layers at
/// native ProMotion frame rates (up to 120 Hz) without per-frame window
/// backing store reallocations or SwiftUI layout passes.
final class HimeCandidatesWindow: NSPanel {
    static let shared = HimeCandidatesWindow(contentRect: .zero)

    weak var panelDelegate: CandidatePanelDelegate?

    private let canvasView = CandidateCanvasView(frame: .zero)
    /// Clipped interior container inside the glass/vibrancy surface; clips
    /// `contentStageView` and any fading ghost snapshot to the morphing rounded
    /// silhouette.
    private let contentClipView = FlippedView(frame: .zero)
    /// Fixed-size stage inside `contentClipView`, pinned to the caret-facing
    /// edge so `hostingView` and `selectionPlatterView` never relayout or slide
    /// while the outer card changes size.
    private let contentStageView = FlippedView(frame: .zero)
    private let selectionPlatterView = SelectionPlatterView(frame: .zero)
    private let hostingView = NSHostingView(rootView: AnyView(EmptyView()))
    private var surfaceView: NSView?
    private var glassSurfaceView: NSView?
    private var fallbackVisualEffectView: NSVisualEffectView?
    private var fallbackRimView: FallbackGlassRimView?
    private var ghostImageView: NonInteractiveImageView?

    private var currentCardScreenRect: NSRect = .zero
    private var currentCornerRadius: CGFloat = 0
    private var currentPlatterRect: CGRect = .zero
    private var currentPlatterRadius: CGFloat = 0
    private var platterHasPosition = false

    /// Last requested top-left and card frame, so a caret or content update
    /// that changes neither costs no placement work.
    private var lastPin: (topLeft: NSPoint, frame: NSRect)?
    private var panelModel: CandidatePanelModel?
    private var panelMetrics: CandidatePanelMetrics?
    private var panelAlignment: Alignment = .topLeading
    private var isFadingOut = false

    private let frameDriver = CandidateFrameDriver()
    private var caretTimer: Timer?
    private var canvasShrinkTimer: Timer?
    private var lastFrameTimestamp: CFTimeInterval?

    private var cardMotion: CardMotion?
    private var platterMotion: PlatterMotion?
    private var alphaFade: AlphaFade?
    private var ghostFade: GhostFade?

    private struct CardMotion {
        var anchorX: AnalyticSpring1D
        var anchorY: AnalyticSpring1D
        var width: AnalyticSpring1D
        var height: AnalyticSpring1D
        var cornerRadius: AnalyticSpring1D
        var alignment: Alignment
        var pureTranslation: Bool

        init(rect: NSRect, cornerRadius: CGFloat, alignment: Alignment, response: CFTimeInterval, pureTranslation: Bool) {
            self.anchorX = AnalyticSpring1D(value: rect.minX, response: response, dampingRatio: 1)
            let y = alignment.vertical == .bottom ? rect.minY : rect.maxY
            self.anchorY = AnalyticSpring1D(value: y, response: response, dampingRatio: 1)
            self.width = AnalyticSpring1D(value: max(rect.width, 1), response: response, dampingRatio: 1)
            self.height = AnalyticSpring1D(value: max(rect.height, 1), response: response, dampingRatio: 1)
            self.cornerRadius = AnalyticSpring1D(value: cornerRadius, response: response, dampingRatio: 1)
            self.alignment = alignment
            self.pureTranslation = pureTranslation
        }

        var currentRect: NSRect {
            let w = max(width.value, 1)
            let h = max(height.value, 1)
            let y = alignment.vertical == .bottom ? anchorY.value : anchorY.value - h
            return NSRect(x: anchorX.value, y: y, width: w, height: h)
        }

        var isSettled: Bool {
            anchorX.isSettled && anchorY.isSettled && width.isSettled && height.isSettled && cornerRadius.isSettled
        }

        mutating func step(dt: CFTimeInterval) {
            anchorX.step(dt: dt)
            anchorY.step(dt: dt)
            width.step(dt: dt)
            height.step(dt: dt)
            cornerRadius.step(dt: dt)
        }

        mutating func snapToTargets() {
            anchorX.snap(to: anchorX.target)
            anchorY.snap(to: anchorY.target)
            width.snap(to: width.target)
            height.snap(to: height.target)
            cornerRadius.snap(to: cornerRadius.target)
        }

        mutating func reanchor(to newAlignment: Alignment) {
            let wasBottom = alignment.vertical == .bottom
            let isBottom = newAlignment.vertical == .bottom
            guard wasBottom != isBottom else { return }
            if isBottom {
                anchorY.value -= height.value
                anchorY.target -= height.target
                anchorY.velocity -= height.velocity
            } else {
                anchorY.value += height.value
                anchorY.target += height.target
                anchorY.velocity += height.velocity
            }
            alignment = newAlignment
        }

        mutating func retarget(to rect: NSRect,
                               cornerRadius targetRadius: CGFloat,
                               alignment newAlignment: Alignment,
                               response: CFTimeInterval,
                               pureTranslation: Bool) {
            reanchor(to: newAlignment)
            let targetY = newAlignment.vertical == .bottom ? rect.minY : rect.maxY
            anchorX.retarget(to: rect.minX, response: response, dampingRatio: 1, clampNoOvershoot: true)
            anchorY.retarget(to: targetY, response: response, dampingRatio: 1, clampNoOvershoot: true)
            width.retarget(to: max(rect.width, 1), response: response, dampingRatio: 1, clampNoOvershoot: true)
            height.retarget(to: max(rect.height, 1), response: response, dampingRatio: 1, clampNoOvershoot: true)
            cornerRadius.retarget(to: targetRadius, response: response, dampingRatio: 1, clampNoOvershoot: true)
            self.pureTranslation = pureTranslation
        }
    }

    private struct PlatterMotion {
        var x: AnalyticSpring1D
        var y: AnalyticSpring1D
        var width: AnalyticSpring1D
        var height: AnalyticSpring1D
        var cornerRadius: AnalyticSpring1D

        init(rect: CGRect, cornerRadius: CGFloat, response: CFTimeInterval, dampingRatio: CGFloat) {
            self.x = AnalyticSpring1D(value: rect.minX, response: response, dampingRatio: dampingRatio)
            self.y = AnalyticSpring1D(value: rect.minY, response: response, dampingRatio: dampingRatio)
            self.width = AnalyticSpring1D(value: max(rect.width, 1), response: response, dampingRatio: dampingRatio)
            self.height = AnalyticSpring1D(value: max(rect.height, 1), response: response, dampingRatio: dampingRatio)
            self.cornerRadius = AnalyticSpring1D(value: cornerRadius, response: response, dampingRatio: dampingRatio)
        }

        var currentRect: CGRect {
            CGRect(x: x.value, y: y.value, width: max(width.value, 1), height: max(height.value, 1))
        }

        var isSettled: Bool {
            x.isSettled && y.isSettled && width.isSettled && height.isSettled && cornerRadius.isSettled
        }

        mutating func step(dt: CFTimeInterval) {
            x.step(dt: dt)
            y.step(dt: dt)
            width.step(dt: dt)
            height.step(dt: dt)
            cornerRadius.step(dt: dt)
        }

        mutating func snapToTargets() {
            x.snap(to: x.target)
            y.snap(to: y.target)
            width.snap(to: width.target)
            height.snap(to: height.target)
            cornerRadius.snap(to: cornerRadius.target)
        }

        mutating func retarget(to rect: CGRect,
                               cornerRadius targetRadius: CGFloat,
                               response: CFTimeInterval,
                               dampingRatio: CGFloat) {
            x.retarget(to: rect.minX, response: response, dampingRatio: dampingRatio, clampNoOvershoot: false)
            y.retarget(to: rect.minY, response: response, dampingRatio: dampingRatio, clampNoOvershoot: false)
            width.retarget(to: max(rect.width, 1), response: response, dampingRatio: dampingRatio, clampNoOvershoot: false)
            height.retarget(to: max(rect.height, 1), response: response, dampingRatio: dampingRatio, clampNoOvershoot: false)
            cornerRadius.retarget(to: targetRadius, response: response, dampingRatio: dampingRatio, clampNoOvershoot: false)
        }
    }

    private struct AlphaFade {
        let from: CGFloat
        let to: CGFloat
        let start: CFTimeInterval
        let duration: CFTimeInterval
        let isEaseIn: Bool
        let orderOutOnFinish: Bool
    }

    private struct GhostFade {
        let start: CFTimeInterval
        let duration: CFTimeInterval
        let size: NSSize
        let alignment: Alignment
    }

    private static let shadowInsets = NSEdgeInsets(top: 26, left: 32, bottom: 40, right: 32)
    private static let maxCanvasDimension: CGFloat = 1400
    private static let canvasShrinkDelay: CFTimeInterval = 0.35
    /// Poll the host caret at 30 Hz on its own timer so cross-process clients
    /// stay cheap while frame animations run independently at 120 Hz.
    private static let caretPollInterval: TimeInterval = 1.0 / 30.0
    private static let resizeResponse: CFTimeInterval = 0.16
    private static let glideResponse: CFTimeInterval = 0.13
    private static let platterResponse: CFTimeInterval = 0.20
    private static let platterDampingRatio: CGFloat = 0.88
    private static let followTolerance: CGFloat = 0.5
    private static let fadeInDuration: CFTimeInterval = 0.13
    private static let fadeOutDuration: CFTimeInterval = 0.12
    private static let ghostFadeDuration: CFTimeInterval = 0.15
    private static let fallbackLineHeight: CGFloat = 16

    private var hasActiveAnimations: Bool {
        cardMotion != nil || platterMotion != nil || alphaFade != nil || ghostFade != nil
    }

    private init(contentRect: NSRect) {
        super.init(contentRect: contentRect,
                   styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered,
                   defer: true)
        level = NSWindow.Level(rawValue: NSWindow.Level.RawValue(CGShieldingWindowLevel()))
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        // The transparent canvas draws its own cutout-masked elevation shadow
        // around the morphing card so WindowServer never recomputes shadows
        // per frame.
        hasShadow = false
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isMovable = false

        contentClipView.wantsLayer = true
        contentClipView.layer?.masksToBounds = true
        contentClipView.layer?.cornerCurve = .continuous
        contentClipView.layer?.cornerRadius = currentCornerRadius

        contentStageView.wantsLayer = true
        contentClipView.addSubview(contentStageView)

        selectionPlatterView.isHidden = true
        contentStageView.addSubview(selectionPlatterView)

        // The frame is owned here; the content must not impose a minimum
        // window size or trigger SwiftUI relayout while the card morphs.
        hostingView.sizingOptions = []
        contentStageView.addSubview(hostingView)

        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView(frame: .zero)
            glass.style = .regular
            glass.cornerRadius = currentCornerRadius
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
            effect.layer?.cornerRadius = currentCornerRadius

            effect.addSubview(contentClipView)
            let rim = FallbackGlassRimView(frame: .zero)
            effect.addSubview(rim)

            canvasView.addSubview(effect)
            fallbackVisualEffectView = effect
            fallbackRimView = rim
            surfaceView = effect
        }
        canvasView.surfaceView = surfaceView
        contentView = canvasView

        frameDriver.window = self
        frameDriver.onFrame = { [weak self] timestamp in
            self?.stepFrame(at: timestamp)
        }
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleScreenChange),
            name: NSWindow.didChangeScreenNotification,
            object: self
        )
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
        caretTimer?.invalidate()
        canvasShrinkTimer?.invalidate()
        frameDriver.invalidate()
    }

    required init?(coder: NSCoder) {
        fatalError("HimeCandidatesWindow is created programmatically")
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    /// Preserve transparent shadow padding even when the visible card sits
    /// right against the menu bar, Dock, or screen edge; `Self.placement`
    /// already clamps the visible card rect into `visibleFrame`.
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        frameRect
    }

    /// Render one response. The caller supplies the caret line in global
    /// coordinates; the panel hangs below it, or above it when there is no
    /// room, and clamps into the screen. While visible, the panel keeps
    /// polling the caret so scrolls, window moves and focus changes move it
    /// even without a keystroke.
    func show(_ response: EngineResponse,
              caret: NSRect?,
              vertical: Bool,
              fontSize: CGFloat,
              delegate: CandidatePanelDelegate) {
        panelDelegate = delegate
        let wasVisible = isVisible
        let wasFadingOut = isFadingOut
        cancelFadeOutIfNeeded()

        let previousModel = panelModel
        let previousSize = panelMetrics?.size ?? currentCardScreenRect.size

        let model = CandidatePanelModel(candidates: response.candidates,
                                        candidateNotes: response.candidates.map(\.panelNote),
                                        focus: response.focus,
                                        codeLine: response.codeLine,
                                        showCodeLine: response.codeInWindow,
                                        page: response.page,
                                        pageCount: response.pageCount,
                                        vertical: vertical,
                                        fontSize: fontSize)
        let metrics = CandidatePanelMetrics(model: model)
        guard metrics.size.width > 0, metrics.size.height > 0 else {
            hide()
            return
        }

        let placement = Self.placement(caret: caret, size: metrics.size)
        let targetCardRect = Self.frame(topLeft: placement.topLeft, size: metrics.size)
        let needsPlace = lastPin == nil
            || !wasVisible
            || !Self.nearlySame(lastPin!.topLeft, placement.topLeft)
            || lastPin!.frame.size != targetCardRect.size
            || abs(metrics.outerCornerRadius - currentCornerRadius) > 0.01
        let willResize = needsPlace && wasVisible && targetCardRect.size != previousSize

        // Snapshot the outgoing content before replacing rootView / hostingView frame.
        let ghost = willResize ? snapshotContent() : nil

        panelModel = model
        panelMetrics = metrics
        panelAlignment = placement.alignment

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        canvasView.refreshAppearanceColors()
        selectionPlatterView.refreshAppearanceColors()
        fallbackRimView?.refreshAppearanceColors()

        hostingView.frame = NSRect(origin: .zero, size: metrics.size)
        hostingView.rootView = AnyView(makePanelView(model: model, metrics: metrics))
        updateContentStageOrigin()
        hostingView.layoutSubtreeIfNeeded()

        updateSelectionPlatter(for: model,
                               metrics: metrics,
                               previousModel: previousModel,
                               wasVisible: wasVisible,
                               wasFadingOut: wasFadingOut)

        if needsPlace {
            lastPin = (placement.topLeft, targetCardRect)
            if !wasVisible {
                snapCard(to: targetCardRect,
                         cornerRadius: metrics.outerCornerRadius,
                         alignment: placement.alignment)
                alphaValue = 0
                orderFront(nil)
                startFadeIn()
            } else if targetCardRect.size != previousSize {
                if let ghost {
                    retargetCard(to: targetCardRect,
                                 cornerRadius: metrics.outerCornerRadius,
                                 alignment: placement.alignment,
                                 isResize: true)
                    showGhost(ghost,
                              size: previousSize,
                              alignment: placement.alignment,
                              duration: Self.ghostFadeDuration)
                } else {
                    // A failed snapshot must not leave the card out of step
                    // with the content: jump instead.
                    snapCard(to: targetCardRect,
                             cornerRadius: metrics.outerCornerRadius,
                             alignment: placement.alignment)
                }
                if wasFadingOut {
                    startFadeIn()
                }
            } else {
                retargetCard(to: targetCardRect,
                             cornerRadius: metrics.outerCornerRadius,
                             alignment: placement.alignment,
                             isResize: false)
                if wasFadingOut {
                    startFadeIn()
                }
            }
        } else if wasFadingOut {
            startFadeIn()
        }

        CATransaction.commit()

        startCaretTracking()
        syncAnimationLoop()
    }

    /// Fade the panel out and take it off screen. Safe to call when hidden.
    func hide() {
        lastPin = nil
        stopCaretTracking()
        cancelCanvasShrink()
        clearGhost()
        guard isVisible, !isFadingOut else { return }
        isFadingOut = true
        guard frameDriver.canDriveDisplay else {
            finishHide()
            return
        }
        alphaFade = AlphaFade(from: alphaValue,
                              to: 0,
                              start: CACurrentMediaTime(),
                              duration: Self.fadeOutDuration,
                              isEaseIn: true,
                              orderOutOnFinish: true)
        syncAnimationLoop()
    }

    /// Hide only when `delegate` owns the current content (a controller going
    /// away must not tear down another client's panel).
    func hide(ifDelegate delegate: CandidatePanelDelegate?) {
        if panelDelegate === delegate {
            hide()
        }
    }

    // MARK: - Placement

    private struct Placement {
        let topLeft: NSPoint
        let alignment: Alignment
    }

    /// Window top-left plus the content corner to pin while animating. A panel
    /// below the caret keeps its top edge; one flipped above it (or clamped to
    /// the screen bottom) keeps its bottom edge.
    private static func placement(caret: NSRect?, size: NSSize) -> Placement {
        let mouse = NSEvent.mouseLocation
        let anchor: NSRect
        if let caret, caret != .zero {
            anchor = caret
        } else {
            anchor = NSRect(x: mouse.x, y: mouse.y, width: 0, height: fallbackLineHeight)
        }
        let visible = (NSScreen.screens.first {
            $0.frame.contains(NSPoint(x: anchor.midX, y: anchor.midY))
        }?.visibleFrame)
            ?? NSScreen.main?.visibleFrame
            ?? NSRect(x: 0, y: 0, width: 1440, height: 900)

        let minX = visible.minX
        let maxX = max(minX, visible.maxX - size.width)
        let x = min(max(anchor.minX, minX), maxX)
        let belowBottom = anchor.minY - CandidatePanelConst.caretGap - size.height
        let aboveBottom = anchor.maxY + CandidatePanelConst.caretGap
        let bottom: CGFloat
        let alignment: Alignment
        if belowBottom >= visible.minY {
            bottom = belowBottom
            alignment = .topLeading
        } else if aboveBottom + size.height <= visible.maxY {
            bottom = aboveBottom
            alignment = .bottomLeading
        } else {
            bottom = visible.minY
            alignment = .bottomLeading
        }
        let maxBottom = max(visible.minY, visible.maxY - size.height)
        let clampedBottom = min(max(bottom, visible.minY), maxBottom)
        return Placement(topLeft: NSPoint(x: x, y: clampedBottom + size.height),
                         alignment: alignment)
    }

    // MARK: - Live caret tracking (30 Hz)

    private func startCaretTracking() {
        guard isVisible, caretTimer == nil else { return }
        let timer = Timer(timeInterval: Self.caretPollInterval, repeats: true) { [weak self] _ in
            self?.followCaret()
        }
        timer.tolerance = 0.008
        RunLoop.main.add(timer, forMode: .common)
        caretTimer = timer
    }

    private func stopCaretTracking() {
        caretTimer?.invalidate()
        caretTimer = nil
    }

    /// Re-place the panel at the current caret. A changed alignment only
    /// matters while the card is between two sizes, so the content stage is
    /// repinned to the caret-facing edge when it flips.
    private func followCaret() {
        guard isVisible, !isFadingOut,
              let caret = panelDelegate?.candidatePanelCaret(),
              caret != .zero,
              let metrics = panelMetrics,
              let pin = lastPin
        else { return }
        let placement = Self.placement(caret: caret, size: metrics.size)
        guard !Self.nearlySame(pin.topLeft, placement.topLeft)
            || placement.alignment != panelAlignment
        else { return }
        let newCardRect = Self.frame(topLeft: placement.topLeft, size: metrics.size)
        lastPin = (placement.topLeft, newCardRect)
        panelAlignment = placement.alignment
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        updateContentStageOrigin()
        retargetCard(to: newCardRect,
                     cornerRadius: metrics.outerCornerRadius,
                     alignment: placement.alignment,
                     isResize: false)
        CATransaction.commit()
        syncAnimationLoop()
    }

    // MARK: - Canvas & Card presentation

    private func paddedWindowFrame(for cardRect: NSRect) -> NSRect {
        NSRect(
            x: cardRect.minX - Self.shadowInsets.left,
            y: cardRect.minY - Self.shadowInsets.bottom,
            width: cardRect.width + Self.shadowInsets.left + Self.shadowInsets.right,
            height: cardRect.height + Self.shadowInsets.top + Self.shadowInsets.bottom
        )
    }

    private func updateContentStageOrigin() {
        let stageSize = panelMetrics?.size ?? contentStageView.frame.size
        let y: CGFloat = panelAlignment.vertical == .bottom
            ? contentClipView.bounds.height - stageSize.height
            : 0
        contentStageView.frame = NSRect(x: 0, y: y, width: stageSize.width, height: stageSize.height)
    }

    private func updateGhostFrame() {
        guard let ghostImageView, let ghostFade else { return }
        let y: CGFloat = ghostFade.alignment.vertical == .bottom
            ? contentClipView.bounds.height - ghostFade.size.height
            : 0
        ghostImageView.frame = NSRect(x: 0,
                                      y: y,
                                      width: ghostFade.size.width,
                                      height: ghostFade.size.height)
    }

    private func applyCardPresentation(screenRect: NSRect, cornerRadius: CGFloat) {
        let localRect = NSRect(
            x: screenRect.minX - frame.minX,
            y: screenRect.minY - frame.minY,
            width: max(screenRect.width, 1),
            height: max(screenRect.height, 1)
        )
        let clampedRadius = max(0, min(cornerRadius, min(localRect.width, localRect.height) / 2))
        currentCardScreenRect = screenRect
        currentCornerRadius = clampedRadius

        surfaceView?.frame = localRect
        if #available(macOS 26.0, *), let glass = glassSurfaceView as? NSGlassEffectView {
            glass.cornerRadius = clampedRadius
            glass.layoutSubtreeIfNeeded()
            contentClipView.frame = glass.bounds
            contentClipView.layer?.cornerRadius = clampedRadius
        } else if let effect = fallbackVisualEffectView {
            effect.layer?.cornerRadius = clampedRadius
            contentClipView.frame = effect.bounds
            contentClipView.layer?.cornerRadius = clampedRadius
            fallbackRimView?.frame = effect.bounds
            fallbackRimView?.apply(size: effect.bounds.size, cornerRadius: clampedRadius)
        }

        updateContentStageOrigin()
        updateGhostFrame()
        canvasView.updateShadow(cardRect: localRect, cornerRadius: clampedRadius)
    }

    private func applyCardFrameDuringStep(rect: NSRect, cornerRadius: CGFloat, pureTranslation: Bool) {
        if pureTranslation, let surfaceOrigin = surfaceView?.frame.origin {
            let desiredOrigin = NSPoint(x: rect.minX - surfaceOrigin.x, y: rect.minY - surfaceOrigin.y)
            if desiredOrigin != frame.origin {
                setFrameOrigin(desiredOrigin)
            }
            currentCardScreenRect = rect
            return
        }
        let needed = paddedWindowFrame(for: rect)
        if !frame.contains(needed) {
            setFrame(frame.union(needed), display: false)
        }
        applyCardPresentation(screenRect: rect, cornerRadius: cornerRadius)
    }

    /// Jump to a card frame immediately, dropping any in-flight motion and ghost.
    private func snapCard(to targetCardRect: NSRect, cornerRadius: CGFloat, alignment: Alignment) {
        cardMotion = nil
        clearGhost()
        cancelCanvasShrink()
        let tight = paddedWindowFrame(for: targetCardRect)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        setFrame(tight, display: false)
        applyCardPresentation(screenRect: targetCardRect, cornerRadius: cornerRadius)
        CATransaction.commit()
    }

    /// Start or retarget a critically damped spring motion from the card's
    /// current screen rect and corner radius. When resizing, expand the
    /// transparent canvas once to cover the start/end union so WindowServer
    /// performs zero backing-store reallocations during the 120 Hz morph.
    private func retargetCard(to targetCardRect: NSRect,
                              cornerRadius: CGFloat,
                              alignment: Alignment,
                              isResize: Bool) {
        cancelCanvasShrink()
        if cardMotion == nil,
           abs(targetCardRect.minX - currentCardScreenRect.minX) <= 0.1,
           abs(targetCardRect.minY - currentCardScreenRect.minY) <= 0.1,
           abs(targetCardRect.width - currentCardScreenRect.width) <= 0.1,
           abs(targetCardRect.height - currentCardScreenRect.height) <= 0.1,
           abs(cornerRadius - currentCornerRadius) <= 0.1 {
            return
        }

        let changingShape = isResize
            || abs(targetCardRect.width - currentCardScreenRect.width) > 0.1
            || abs(targetCardRect.height - currentCardScreenRect.height) > 0.1
            || abs(cornerRadius - currentCornerRadius) > 0.1
            || (cardMotion != nil && !cardMotion!.pureTranslation)

        if changingShape {
            let neededWindow = paddedWindowFrame(for: currentCardScreenRect.union(targetCardRect))
            if !frame.contains(neededWindow) {
                let candidateWindow = frame.union(neededWindow)
                let newWindow = (candidateWindow.width <= Self.maxCanvasDimension
                    && candidateWindow.height <= Self.maxCanvasDimension)
                    ? candidateWindow
                    : neededWindow
                if newWindow.width > Self.maxCanvasDimension
                    || newWindow.height > Self.maxCanvasDimension {
                    snapCard(to: targetCardRect, cornerRadius: cornerRadius, alignment: alignment)
                    return
                }
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                setFrame(newWindow, display: false)
                applyCardPresentation(screenRect: currentCardScreenRect, cornerRadius: currentCornerRadius)
                CATransaction.commit()
            }
        }

        let response = changingShape ? Self.resizeResponse : Self.glideResponse
        if var existing = cardMotion {
            existing.retarget(to: targetCardRect,
                              cornerRadius: cornerRadius,
                              alignment: alignment,
                              response: response,
                              pureTranslation: !changingShape)
            cardMotion = existing
        } else {
            var created = CardMotion(rect: currentCardScreenRect,
                                     cornerRadius: currentCornerRadius,
                                     alignment: alignment,
                                     response: response,
                                     pureTranslation: !changingShape)
            created.retarget(to: targetCardRect,
                             cornerRadius: cornerRadius,
                             alignment: alignment,
                             response: response,
                             pureTranslation: !changingShape)
            cardMotion = created
        }
    }

    private func scheduleCanvasShrinkIfNeeded() {
        guard isVisible, !isFadingOut, !hasActiveAnimations else { return }
        let tight = paddedWindowFrame(for: currentCardScreenRect)
        guard abs(frame.width - tight.width) > 1
            || abs(frame.height - tight.height) > 1
            || abs(frame.origin.x - tight.origin.x) > 1
            || abs(frame.origin.y - tight.origin.y) > 1
        else { return }
        guard canvasShrinkTimer == nil else { return }
        let timer = Timer(timeInterval: Self.canvasShrinkDelay, repeats: false) { [weak self] _ in
            self?.collapseCanvasToCard()
        }
        RunLoop.main.add(timer, forMode: .common)
        canvasShrinkTimer = timer
    }

    private func cancelCanvasShrink() {
        canvasShrinkTimer?.invalidate()
        canvasShrinkTimer = nil
    }

    private func collapseCanvasToCard() {
        canvasShrinkTimer = nil
        guard isVisible, !isFadingOut, !hasActiveAnimations else { return }
        let tight = paddedWindowFrame(for: currentCardScreenRect)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        setFrame(tight, display: false)
        applyCardPresentation(screenRect: currentCardScreenRect, cornerRadius: currentCornerRadius)
        CATransaction.commit()
    }

    // MARK: - Selection platter motion

    private func updateSelectionPlatter(for model: CandidatePanelModel,
                                        metrics: CandidatePanelMetrics,
                                        previousModel: CandidatePanelModel?,
                                        wasVisible: Bool,
                                        wasFadingOut: Bool) {
        guard let targetRect = metrics.itemRect(at: model.focus) else {
            selectionPlatterView.isHidden = true
            platterMotion = nil
            platterHasPosition = false
            return
        }
        selectionPlatterView.isHidden = false
        let shouldSnap = !wasVisible
            || wasFadingOut
            || !platterHasPosition
            || previousModel?.vertical != model.vertical
            || previousModel?.page != model.page
            || previousModel?.fontSize != model.fontSize
        if shouldSnap {
            snapPlatter(to: targetRect, cornerRadius: metrics.itemCornerRadius)
        } else {
            retargetPlatter(to: targetRect, cornerRadius: metrics.itemCornerRadius)
        }
    }

    private func applyPlatterPresentation(rect: CGRect, cornerRadius: CGFloat) {
        currentPlatterRect = rect
        currentPlatterRadius = cornerRadius
        platterHasPosition = true
        selectionPlatterView.apply(frame: rect, cornerRadius: cornerRadius)
    }

    private func snapPlatter(to rect: CGRect, cornerRadius: CGFloat) {
        platterMotion = nil
        applyPlatterPresentation(rect: rect, cornerRadius: cornerRadius)
    }

    private func retargetPlatter(to targetRect: CGRect, cornerRadius: CGFloat) {
        if platterMotion == nil,
           abs(targetRect.minX - currentPlatterRect.minX) <= 0.1,
           abs(targetRect.minY - currentPlatterRect.minY) <= 0.1,
           abs(targetRect.width - currentPlatterRect.width) <= 0.1,
           abs(targetRect.height - currentPlatterRect.height) <= 0.1,
           abs(cornerRadius - currentPlatterRadius) <= 0.1 {
            return
        }
        if var existing = platterMotion {
            existing.retarget(to: targetRect,
                              cornerRadius: cornerRadius,
                              response: Self.platterResponse,
                              dampingRatio: Self.platterDampingRatio)
            platterMotion = existing
        } else {
            var created = PlatterMotion(rect: currentPlatterRect,
                                        cornerRadius: currentPlatterRadius,
                                        response: Self.platterResponse,
                                        dampingRatio: Self.platterDampingRatio)
            created.retarget(to: targetRect,
                             cornerRadius: cornerRadius,
                             response: Self.platterResponse,
                             dampingRatio: Self.platterDampingRatio)
            platterMotion = created
        }
    }

    // MARK: - 120 Hz animation driver

    private func syncAnimationLoop() {
        guard hasActiveAnimations else {
            frameDriver.pause()
            lastFrameTimestamp = nil
            scheduleCanvasShrinkIfNeeded()
            return
        }
        guard frameDriver.canDriveDisplay else {
            snapActiveAnimationsOffscreen()
            return
        }
        cancelCanvasShrink()
        if !frameDriver.isActive {
            lastFrameTimestamp = CACurrentMediaTime()
            frameDriver.start()
        }
    }

    private func snapActiveAnimationsOffscreen() {
        if let fade = alphaFade {
            alphaFade = nil
            if fade.orderOutOnFinish {
                finishHide()
                return
            }
            alphaValue = fade.to
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if var motion = cardMotion {
            motion.snapToTargets()
            cardMotion = nil
            snapCard(to: motion.currentRect,
                     cornerRadius: motion.cornerRadius.value,
                     alignment: motion.alignment)
        }
        if var platter = platterMotion {
            platter.snapToTargets()
            platterMotion = nil
            applyPlatterPresentation(rect: platter.currentRect, cornerRadius: platter.cornerRadius.value)
        }
        clearGhost()
        CATransaction.commit()
        frameDriver.pause()
        lastFrameTimestamp = nil
    }

    private func stepFrame(at now: CFTimeInterval) {
        let dt: CFTimeInterval
        if let last = lastFrameTimestamp {
            dt = min(max(now - last, 0), 0.05)
            lastFrameTimestamp = max(now, last)
        } else {
            dt = 1.0 / 120.0
            lastFrameTimestamp = now
        }

        CATransaction.begin()
        CATransaction.setDisableActions(true)

        if let fade = alphaFade {
            let raw = fade.duration > 0 ? min(max((now - fade.start) / fade.duration, 0), 1) : 1
            let t = CGFloat(raw)
            let eased = fade.isEaseIn ? (t * t * t) : (1 - pow(1 - t, 3))
            alphaValue = fade.from + (fade.to - fade.from) * eased
            if raw >= 1 {
                alphaValue = fade.to
                let shouldOrderOut = fade.orderOutOnFinish
                alphaFade = nil
                if shouldOrderOut {
                    CATransaction.commit()
                    finishHide()
                    return
                }
            }
        }

        if var motion = cardMotion {
            motion.step(dt: dt)
            if motion.isSettled {
                motion.snapToTargets()
                let finalRect = motion.currentRect
                let finalRadius = motion.cornerRadius.value
                let wasPureTranslation = motion.pureTranslation
                cardMotion = nil
                applyCardFrameDuringStep(rect: finalRect,
                                         cornerRadius: finalRadius,
                                         pureTranslation: wasPureTranslation)
            } else {
                cardMotion = motion
                applyCardFrameDuringStep(rect: motion.currentRect,
                                         cornerRadius: motion.cornerRadius.value,
                                         pureTranslation: motion.pureTranslation)
            }
        }

        if var platter = platterMotion {
            platter.step(dt: dt)
            if platter.isSettled {
                platter.snapToTargets()
                let finalRect = platter.currentRect
                let finalRadius = platter.cornerRadius.value
                platterMotion = nil
                applyPlatterPresentation(rect: finalRect, cornerRadius: finalRadius)
            } else {
                platterMotion = platter
                applyPlatterPresentation(rect: platter.currentRect, cornerRadius: platter.cornerRadius.value)
            }
        }

        if let ghost = ghostFade {
            let raw = ghost.duration > 0 ? min(max((now - ghost.start) / ghost.duration, 0), 1) : 1
            let t = CGFloat(raw)
            let eased = 1 - pow(1 - t, 3)
            ghostImageView?.alphaValue = 1 - eased
            if raw >= 1 {
                clearGhost()
            }
        }

        CATransaction.commit()

        if !hasActiveAnimations {
            frameDriver.pause()
            lastFrameTimestamp = nil
            scheduleCanvasShrinkIfNeeded()
        }
    }

    @objc private func handleScreenChange() {
        frameDriver.updatePreferredFrameRateIfAvailable()
    }

    private static func frame(topLeft: NSPoint, size: NSSize) -> NSRect {
        NSRect(x: topLeft.x, y: topLeft.y - size.height, width: size.width, height: size.height)
    }

    private static func nearlySame(_ a: NSPoint, _ b: NSPoint) -> Bool {
        abs(a.x - b.x) < followTolerance && abs(a.y - b.y) < followTolerance
    }

    private func makePanelView(model: CandidatePanelModel,
                               metrics: CandidatePanelMetrics) -> CandidatePanelView {
        CandidatePanelView(
            model: model,
            metrics: metrics,
            onSelect: { [weak self] index in self?.panelDelegate?.candidatePanelDidSelect(index) },
            onPage: { [weak self] direction in self?.panelDelegate?.candidatePanelDidPage(direction) }
        )
    }

    private func startFadeIn() {
        guard frameDriver.canDriveDisplay else {
            alphaFade = nil
            alphaValue = 1
            return
        }
        let remaining = Double(max(0.25, 1 - alphaValue))
        alphaFade = AlphaFade(from: alphaValue,
                              to: 1,
                              start: CACurrentMediaTime(),
                              duration: Self.fadeInDuration * remaining,
                              isEaseIn: false,
                              orderOutOnFinish: false)
    }

    private func cancelFadeOutIfNeeded() {
        guard isFadingOut else { return }
        isFadingOut = false
        alphaFade = nil
    }

    private func finishHide() {
        isFadingOut = false
        alphaFade = nil
        cardMotion = nil
        platterMotion = nil
        platterHasPosition = false
        lastFrameTimestamp = nil
        cancelCanvasShrink()
        clearGhost()
        frameDriver.invalidate()
        orderOut(nil)
        alphaValue = 1
    }

    // MARK: - Old-content snapshot

    private func snapshotContent() -> NSImage? {
        let bounds = hostingView.bounds
        guard bounds.width > 0, bounds.height > 0 else { return nil }
        let scale = isVisible ? backingScaleFactor : (NSScreen.main?.backingScaleFactor ?? 2)
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: Int((bounds.width * scale).rounded()),
            pixelsHigh: Int((bounds.height * scale).rounded()),
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return nil }
        rep.size = bounds.size
        hostingView.cacheDisplay(in: bounds, to: rep)
        guard let image = rep.cgImage else { return nil }
        return NSImage(cgImage: image, size: bounds.size)
    }

    /// Fade the outgoing snapshot over the new content while the glass card
    /// morphs between sizes. Both views live inside `contentClipView`, so the
    /// glass surface morphs continuously around them while the snapshot stays
    /// pinned to the caret-facing corner.
    private func showGhost(_ image: NSImage,
                           size: NSSize,
                           alignment: Alignment,
                           duration: CFTimeInterval) {
        clearGhost()
        let imageView = NonInteractiveImageView()
        imageView.wantsLayer = true
        imageView.image = image
        imageView.imageScaling = .scaleNone
        imageView.alphaValue = 1
        contentClipView.addSubview(imageView)
        ghostImageView = imageView
        ghostFade = GhostFade(start: CACurrentMediaTime(),
                              duration: duration,
                              size: size,
                              alignment: alignment)
        updateGhostFrame()
    }

    private func clearGhost() {
        ghostFade = nil
        ghostImageView?.removeFromSuperview()
        ghostImageView = nil
    }
}
