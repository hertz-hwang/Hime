// Hime input method — the custom candidate window (SPEC_MACOS §3).
//
// `IMKCandidates` cannot show a code line, per-candidate diff colors or an
// animated size change, so the shell owns a small borderless panel instead.
// The Rust engine still decides everything about the content: this file only
// lays out the EngineResponse on a native Liquid Glass / vibrancy surface,
// colors its spans, follows the live caret with an ease-out motion and
// cross-fades the frame between content sizes.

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
        self.pillWidths = pillWidths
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

/// Hairline rim overlay used on the macOS 13–15 vibrancy fallback surface; on
/// macOS 26+, `NSGlassEffectView` supplies its own optical specular edge.
private final class FallbackGlassRimView: NSView {
    var cornerRadius: CGFloat = 14 {
        didSet { needsDisplay = true }
    }

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func draw(_ dirtyRect: NSRect) {
        guard bounds.width > 1, bounds.height > 1 else { return }
        let isDark = effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let lineWidth: CGFloat = 0.75
        let insetRect = bounds.insetBy(dx: lineWidth / 2, dy: lineWidth / 2)
        let radius = max(0, cornerRadius - lineWidth / 2)
        let path = NSBezierPath(roundedRect: insetRect, xRadius: radius, yRadius: radius)
        path.lineWidth = lineWidth

        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        context.addPath(cgPath(from: path))
        context.setLineWidth(lineWidth)
        context.replacePathWithStrokedPath()
        context.clip()

        let colors: [CGColor] = isDark
            ? [NSColor.white.withAlphaComponent(0.24).cgColor,
               NSColor.white.withAlphaComponent(0.07).cgColor]
            : [NSColor.white.withAlphaComponent(0.88).cgColor,
               NSColor.black.withAlphaComponent(0.11).cgColor]
        if let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(),
                                     colors: colors as CFArray,
                                     locations: [0, 1]) {
            context.drawLinearGradient(gradient,
                                       start: CGPoint(x: 0, y: 0),
                                       end: CGPoint(x: 0, y: bounds.height),
                                       options: [])
        }
        context.restoreGState()
    }

    private func cgPath(from bezier: NSBezierPath) -> CGPath {
        let path = CGMutablePath()
        var points = [NSPoint](repeating: .zero, count: 3)
        for i in 0..<bezier.elementCount {
            switch bezier.element(at: i, associatedPoints: &points) {
            case .moveTo:
                path.move(to: points[0])
            case .lineTo:
                path.addLine(to: points[0])
            case .curveTo, .cubicCurveTo:
                path.addCurve(to: points[2], control1: points[0], control2: points[1])
            case .quadraticCurveTo:
                path.addQuadCurve(to: points[1], control: points[0])
            case .closePath:
                path.closeSubpath()
            @unknown default:
                break
            }
        }
        return path
    }
}

/// The foreground content of the candidate panel. The glass/vibrancy surface
/// lives on `HimeCandidatesWindow` itself so resize animations morph the
/// rounded outer rim smoothly without clipping corners, while `alignment` pins
/// this content to the caret-facing edge during frame transitions.
struct CandidatePanelView: View {
    let model: CandidatePanelModel
    let metrics: CandidatePanelMetrics
    let alignment: Alignment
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
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment)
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
                    .background(selectionPlatter(selected: index == model.focus))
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
                        .background(selectionPlatter(selected: index == model.focus))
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

    /// Tinted translucent selection platter with a delicate specular hairline.
    /// Keeping the platter translucent preserves full contrast for orange/red/
    /// green diff spans even when focus moves onto a diff-highlighted item.
    @ViewBuilder
    private func selectionPlatter(selected: Bool) -> some View {
        if selected {
            let shape = RoundedRectangle(cornerRadius: metrics.itemCornerRadius, style: .continuous)
            shape
                .fill(
                    LinearGradient(
                        colors: colorScheme == .dark
                            ? [accent.opacity(0.24), accent.opacity(0.30)]
                            : [accent.opacity(0.11), accent.opacity(0.16)],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )
                .overlay(
                    shape.strokeBorder(
                        LinearGradient(
                            colors: colorScheme == .dark
                                ? [Color.white.opacity(0.18), accent.opacity(0.20)]
                                : [Color.white.opacity(0.65), accent.opacity(0.16)],
                            startPoint: .top,
                            endPoint: .bottom
                        ),
                        lineWidth: CandidatePanelConst.hairlineThickness
                    )
                )
        }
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

/// The floating candidate window: a borderless, non-activating panel that
/// follows the caret in real time and animates every move and size change.
final class HimeCandidatesWindow: NSPanel {
    static let shared = HimeCandidatesWindow(contentRect: .zero)

    weak var panelDelegate: CandidatePanelDelegate?

    private let hostingView = NSHostingView(rootView: AnyView(EmptyView()))
    /// Clipped interior container hosted inside the glass/vibrancy surface;
    /// owns both the live SwiftUI view and any cross-fading resize ghost.
    private let contentClipView = NSView(frame: .zero)
    private var glassSurfaceView: NSView?
    private var fallbackVisualEffectView: NSVisualEffectView?
    private var fallbackRimView: FallbackGlassRimView?
    private var currentCornerRadius: CGFloat = 0

    /// Last requested top-left and frame, so a caret or content update that
    /// changes neither costs no layout.
    private var lastPin: (topLeft: NSPoint, frame: NSRect)?
    /// Size and alignment of the content currently rendered, used to place
    /// the panel between keystrokes without rebuilding the view.
    private var panelModel: CandidatePanelModel?
    private var panelMetrics: CandidatePanelMetrics?
    private var panelAlignment: Alignment = .topLeading
    private var alphaToken = 0
    private var isFadingOut = false
    private var ghostImageView: NSImageView?

    /// Timer that polls the caret while the panel is visible and advances the
    /// frame animation; it exists only for the lifetime of one visible panel.
    private var trackingTimer: Timer?
    private var tickCount = 0
    private var motion: FrameMotion?

    private struct FrameMotion {
        let from: NSRect
        let to: NSRect
        let start: CFTimeInterval
        let duration: CFTimeInterval
    }

    private static let tickInterval: TimeInterval = 1.0 / 60
    /// Poll the host at 30 Hz; the frame is still advanced every tick, so the
    /// window moves smoothly while the caret rect is sampled at a rate that
    /// stays cheap for cross-process clients.
    private static let caretPollStride = 2
    private static let glideDuration: CFTimeInterval = 0.12
    private static let resizeDuration: CFTimeInterval = 0.15
    private static let followTolerance: CGFloat = 0.5
    private static let fadeInDuration: CFTimeInterval = 0.13
    private static let fadeOutDuration: CFTimeInterval = 0.12
    private static let fallbackLineHeight: CGFloat = 16

    private init(contentRect: NSRect) {
        super.init(contentRect: contentRect,
                   styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered,
                   defer: true)
        level = NSWindow.Level(rawValue: NSWindow.Level.RawValue(CGShieldingWindowLevel()))
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isMovable = false

        contentClipView.wantsLayer = true
        contentClipView.layer?.masksToBounds = true
        contentClipView.layer?.cornerCurve = .continuous
        contentClipView.layer?.cornerRadius = currentCornerRadius
        contentClipView.autoresizingMask = [.width, .height]

        // The frame is owned here; the content must not impose a minimum
        // window size when it grows, otherwise the live resize animation
        // would clamp to the final size on its first step.
        hostingView.sizingOptions = []
        hostingView.translatesAutoresizingMaskIntoConstraints = false
        contentClipView.addSubview(hostingView)
        NSLayoutConstraint.activate([
            hostingView.leadingAnchor.constraint(equalTo: contentClipView.leadingAnchor),
            hostingView.trailingAnchor.constraint(equalTo: contentClipView.trailingAnchor),
            hostingView.topAnchor.constraint(equalTo: contentClipView.topAnchor),
            hostingView.bottomAnchor.constraint(equalTo: contentClipView.bottomAnchor),
        ])

        if #available(macOS 26.0, *) {
            let glass = NSGlassEffectView(frame: .zero)
            glass.style = .regular
            glass.cornerRadius = currentCornerRadius
            glass.autoresizingMask = [.width, .height]
            glass.contentView = contentClipView
            glassSurfaceView = glass
            contentView = glass
        } else {
            let effect = NSVisualEffectView(frame: .zero)
            effect.material = .menu
            effect.blendingMode = .behindWindow
            effect.state = .active
            effect.wantsLayer = true
            effect.layer?.masksToBounds = true
            effect.layer?.cornerCurve = .continuous
            effect.layer?.cornerRadius = currentCornerRadius
            effect.autoresizingMask = [.width, .height]

            contentClipView.translatesAutoresizingMaskIntoConstraints = false
            effect.addSubview(contentClipView)

            let rim = FallbackGlassRimView(frame: .zero)
            rim.cornerRadius = currentCornerRadius
            rim.translatesAutoresizingMaskIntoConstraints = false
            effect.addSubview(rim)

            NSLayoutConstraint.activate([
                contentClipView.leadingAnchor.constraint(equalTo: effect.leadingAnchor),
                contentClipView.trailingAnchor.constraint(equalTo: effect.trailingAnchor),
                contentClipView.topAnchor.constraint(equalTo: effect.topAnchor),
                contentClipView.bottomAnchor.constraint(equalTo: effect.bottomAnchor),
                rim.leadingAnchor.constraint(equalTo: effect.leadingAnchor),
                rim.trailingAnchor.constraint(equalTo: effect.trailingAnchor),
                rim.topAnchor.constraint(equalTo: effect.topAnchor),
                rim.bottomAnchor.constraint(equalTo: effect.bottomAnchor),
            ])
            fallbackVisualEffectView = effect
            fallbackRimView = rim
            contentView = effect
        }
    }

    required init?(coder: NSCoder) {
        fatalError("HimeCandidatesWindow is created programmatically")
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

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
        cancelFadeOutIfNeeded()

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
        let newFrame = Self.frame(topLeft: placement.topLeft, size: metrics.size)
        let wasVisible = isVisible
        let previousSize = panelMetrics?.size ?? frame.size
        let needsPlace = lastPin == nil
            || !wasVisible
            || !Self.nearlySame(lastPin!.topLeft, placement.topLeft)
            || lastPin!.frame.size != newFrame.size
        let willResize = needsPlace && wasVisible && newFrame.size != previousSize

        // Snapshot the outgoing content before the root view is replaced.
        let ghost = willResize ? snapshotContent() : nil
        let view = makePanelView(model: model, metrics: metrics, alignment: placement.alignment)
        panelModel = model
        panelMetrics = metrics
        panelAlignment = placement.alignment
        updateCornerRadius(metrics.outerCornerRadius)
        hostingView.rootView = AnyView(view)

        if needsPlace {
            lastPin = (placement.topLeft, newFrame)
            if !wasVisible {
                snap(to: newFrame)
                alphaValue = 0
                orderFront(nil)
                fadeIn()
            } else if newFrame.size != previousSize {
                if let ghost {
                    retarget(to: newFrame, duration: Self.resizeDuration)
                    showGhost(ghost, alignment: placement.alignment,
                              duration: Self.resizeDuration)
                } else {
                    // A failed snapshot must not leave the frame out of step
                    // with the content: jump instead.
                    snap(to: newFrame)
                }
            } else {
                retarget(to: newFrame, duration: Self.glideDuration)
            }
        }
        startTracking()
    }

    /// Fade the panel out and take it off screen. Safe to call when hidden.
    func hide() {
        lastPin = nil
        stopTracking()
        clearGhost()
        guard isVisible, !isFadingOut else { return }
        isFadingOut = true
        alphaToken += 1
        let token = alphaToken
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = Self.fadeOutDuration
            context.timingFunction = CAMediaTimingFunction(name: .easeIn)
            self.animator().alphaValue = 0
        }, completionHandler: { [weak self] in
            guard let self, self.alphaToken == token else { return }
            self.isFadingOut = false
            self.orderOut(nil)
            self.alphaValue = 1
        })
    }

    /// Hide only when `delegate` owns the current content (a controller going
    /// away must not tear down another client's panel).
    func hide(ifDelegate delegate: CandidatePanelDelegate?) {
        if panelDelegate === delegate {
            hide()
        }
    }

    private func updateCornerRadius(_ radius: CGFloat) {
        guard abs(radius - currentCornerRadius) > 0.01 else { return }
        currentCornerRadius = radius
        contentClipView.layer?.cornerRadius = radius
        if #available(macOS 26.0, *), let glass = glassSurfaceView as? NSGlassEffectView {
            glass.cornerRadius = radius
        } else {
            fallbackVisualEffectView?.layer?.cornerRadius = radius
            fallbackRimView?.cornerRadius = radius
        }
        invalidateShadow()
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

    // MARK: - Live caret tracking

    /// One timer drives both jobs while the panel is visible: it asks the
    /// controller for the caret at 30 Hz and advances the frame toward the
    /// latest target on every 60 Hz tick.
    private func startTracking() {
        guard isVisible, trackingTimer == nil else { return }
        let timer = Timer(timeInterval: Self.tickInterval, repeats: true) { [weak self] _ in
            self?.tick()
        }
        RunLoop.main.add(timer, forMode: .common)
        trackingTimer = timer
        tickCount = 0
    }

    private func stopTracking() {
        trackingTimer?.invalidate()
        trackingTimer = nil
        motion = nil
    }

    private func tick() {
        let now = CACurrentMediaTime()
        if isVisible && !isFadingOut {
            tickCount += 1
            if tickCount % Self.caretPollStride == 0 {
                followCaret()
            }
        }
        advanceMotion(at: now)
    }

    /// Re-place the panel at the current caret. A changed alignment only
    /// matters while the frame is between two sizes, so the content is
    /// repinned to the caret-facing corner when it flips.
    private func followCaret() {
        guard let caret = panelDelegate?.candidatePanelCaret(),
              caret != .zero,
              let metrics = panelMetrics,
              let pin = lastPin
        else { return }
        let placement = Self.placement(caret: caret, size: metrics.size)
        guard !Self.nearlySame(pin.topLeft, placement.topLeft) else { return }
        let newFrame = Self.frame(topLeft: placement.topLeft, size: metrics.size)
        lastPin = (placement.topLeft, newFrame)
        updateAlignment(placement.alignment)
        retarget(to: newFrame, duration: Self.glideDuration)
    }

    /// Repin the rendered content (and any in-flight size change) to the edge
    /// facing the caret.
    private func updateAlignment(_ alignment: Alignment) {
        guard alignment != panelAlignment,
              let model = panelModel,
              let metrics = panelMetrics
        else { return }
        panelAlignment = alignment
        hostingView.rootView = AnyView(
            makePanelView(model: model, metrics: metrics, alignment: alignment)
        )
    }

    // MARK: - Frame motion

    /// Jump to a frame immediately, dropping any in-flight motion and ghost.
    private func snap(to newFrame: NSRect) {
        motion = nil
        clearGhost()
        setFrame(newFrame, display: false)
    }

    /// Start an ease-out motion from the current frame. A retarget mid-flight
    /// continues from where the window is drawn, so fast caret updates cannot
    /// yank it back to an older target.
    private func retarget(to newFrame: NSRect, duration: CFTimeInterval) {
        guard frame != newFrame else {
            motion = nil
            return
        }
        motion = FrameMotion(from: frame, to: newFrame,
                             start: CACurrentMediaTime(), duration: duration)
    }

    private func advanceMotion(at now: CFTimeInterval) {
        guard let motion else { return }
        let progress = motion.duration > 0
            ? min(max((now - motion.start) / motion.duration, 0), 1)
            : 1
        let inverse = 1 - CGFloat(progress)
        let eased = 1 - inverse * inverse * inverse
        var next = NSRect(
            x: motion.from.origin.x + (motion.to.origin.x - motion.from.origin.x) * eased,
            y: motion.from.origin.y + (motion.to.origin.y - motion.from.origin.y) * eased,
            width: motion.from.width + (motion.to.width - motion.from.width) * eased,
            height: motion.from.height + (motion.to.height - motion.from.height) * eased
        )
        if progress >= 1 {
            next = motion.to
            self.motion = nil
        }
        guard next != frame else { return }
        setFrame(next, display: true)
    }

    private static func frame(topLeft: NSPoint, size: NSSize) -> NSRect {
        NSRect(x: topLeft.x, y: topLeft.y - size.height, width: size.width, height: size.height)
    }

    private static func nearlySame(_ a: NSPoint, _ b: NSPoint) -> Bool {
        abs(a.x - b.x) < followTolerance && abs(a.y - b.y) < followTolerance
    }

    private func makePanelView(model: CandidatePanelModel,
                               metrics: CandidatePanelMetrics,
                               alignment: Alignment) -> CandidatePanelView {
        CandidatePanelView(
            model: model,
            metrics: metrics,
            alignment: alignment,
            onSelect: { [weak self] index in self?.panelDelegate?.candidatePanelDidSelect(index) },
            onPage: { [weak self] direction in self?.panelDelegate?.candidatePanelDidPage(direction) }
        )
    }

    private func fadeIn() {
        alphaToken += 1
        let token = alphaToken
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = Self.fadeInDuration
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            self.animator().alphaValue = 1
        }, completionHandler: { [weak self] in
            guard let self, self.alphaToken == token else { return }
            self.alphaValue = 1
        })
    }

    private func cancelFadeOutIfNeeded() {
        guard isFadingOut else { return }
        alphaToken += 1
        isFadingOut = false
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

    /// Fade the outgoing snapshot over the new content while the frame moves
    /// between sizes. Both views live inside `contentClipView`, so the glass
    /// surface morphs continuously around them while the snapshot stays pinned
    /// to the caret-facing corner.
    private func showGhost(_ image: NSImage, alignment: Alignment, duration: CFTimeInterval) {
        clearGhost()
        let imageView = NSImageView()
        imageView.image = image
        imageView.imageScaling = .scaleNone
        imageView.translatesAutoresizingMaskIntoConstraints = false
        contentClipView.addSubview(imageView)
        NSLayoutConstraint.activate([
            imageView.widthAnchor.constraint(equalToConstant: image.size.width),
            imageView.heightAnchor.constraint(equalToConstant: image.size.height),
        ])
        switch alignment.vertical {
        case .bottom:
            imageView.bottomAnchor.constraint(equalTo: contentClipView.bottomAnchor).isActive = true
        default:
            imageView.topAnchor.constraint(equalTo: contentClipView.topAnchor).isActive = true
        }
        imageView.leadingAnchor.constraint(equalTo: contentClipView.leadingAnchor).isActive = true
        ghostImageView = imageView
        NSAnimationContext.runAnimationGroup({ context in
            context.duration = duration
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            imageView.animator().alphaValue = 0
        }, completionHandler: {
            imageView.removeFromSuperview()
        })
    }

    private func clearGhost() {
        ghostImageView?.removeFromSuperview()
        ghostImageView = nil
    }
}
