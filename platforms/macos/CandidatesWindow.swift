// Hime input method — the custom candidate window (SPEC_MACOS §3).
//
// `IMKCandidates` cannot show a code line, per-candidate diff colors or an
// animated size change, so the shell owns a small borderless panel instead.
// The Rust engine still decides everything about the content: this file only
// lays out the EngineResponse on a native vibrancy surface, colors its spans,
// follows the live caret with an ease-out motion and cross-fades the frame
// between content sizes.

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
}

/// Dimensions derived once per response: the panel size used for placement and
/// the fixed column widths that keep the highlight and the footer aligned.
struct CandidatePanelMetrics {
    let size: NSSize
    /// Width of the content area inside the window padding. Vertical rows fill
    /// it so every highlight has the same width, even when the code line or
    /// the page control is the widest element.
    let innerWidth: CGFloat
    let indexWidth: CGFloat
    let rowHeight: CGFloat
    let codeHeight: CGFloat
    let fontSize: CGFloat
    let indexFontSize: CGFloat
    let codeFontSize: CGFloat
    /// Width of each horizontal pill, parallel to `CandidatePanelModel.candidates`.
    let pillWidths: [CGFloat]

    init(model: CandidatePanelModel) {
        let insetX = CandidatePanelConst.panelInsetX
        let insetY = CandidatePanelConst.panelInsetY
        let contentInset = CandidatePanelConst.contentInset
        let indexFontSize = max(10, (model.fontSize * 0.68).rounded())
        let codeFontSize = max(11, (model.fontSize * 0.80).rounded())
        let textFont = NSFont.systemFont(ofSize: model.fontSize)
        let indexFont = NSFont.monospacedDigitSystemFont(ofSize: indexFontSize, weight: .regular)
        let codeFont = NSFont.monospacedSystemFont(ofSize: codeFontSize, weight: .regular)

        let indexWidth = max(himeTextWidth("1", indexFont), himeTextWidth("9", indexFont))
        // A point of slack absorbs the difference between the measured and the
        // rendered width of the last glyph.
        let textWidths = model.candidates.map { himeTextWidth($0.text, textFont) + 2 }
        let noteWidths = model.candidateNotes.map { $0.isEmpty ? 0 : himeTextWidth($0, codeFont) + 2 }
        let noteWidth = noteWidths.max() ?? 0
        let noteGap = CandidatePanelConst.noteGap

        let showsCode = model.showsCodeLine
        let showsSeparator = showsCode && !model.candidates.isEmpty
        let codeLineWidth = showsCode
            ? himeTextWidth(model.codeLine, codeFont)
                + CandidatePanelConst.caretSpacing + CandidatePanelConst.caretWidth + 2
            : 0
        let codeHeight = ceil(himeLineHeight(codeFont)) + 4
        let rowHeight = ceil(himeLineHeight(textFont)) + CandidatePanelConst.rowPadding * 2
        let footerText = "\(max(model.page, 1))/\(max(model.pageCount, 1))"
        let footerLabelWidth = model.showsFooter ? himeTextWidth(footerText, indexFont) + 2 : 0
        let footerWidth = model.showsFooter
            ? CandidatePanelConst.footerChevronWidth * 2
                + CandidatePanelConst.footerSpacing * 2 + footerLabelWidth
            : 0
        let footerHeight = ceil(himeLineHeight(indexFont))
        // The code line is a header only when candidates follow it; alone it
        // is the whole panel and keeps even top and bottom padding.
        let codeBlockHeight = showsCode
            ? codeHeight
                + (!model.candidates.isEmpty ? CandidatePanelConst.codeGap : 0)
                + (showsSeparator ? CandidatePanelConst.separatorHeight
                    + CandidatePanelConst.codeGap : 0)
            : 0

        let pillWidths = model.candidates.indices.map { index -> CGFloat in
            let note = index < noteWidths.count ? noteWidths[index] : 0
            let noteExtra = note > 0 ? noteGap + note : 0
            return contentInset * 2 + indexWidth + CandidatePanelConst.indexGap
                + textWidths[index] + noteExtra
        }

        var width: CGFloat
        var height = insetY * 2
        if model.vertical {
            // The annotation column is shared by every row, so it stays as
            // wide as the widest note and right-aligns like a menu shortcut.
            let widestRow = model.candidates.indices.map { index -> CGFloat in
                let note = index < noteWidths.count ? noteWidths[index] : 0
                return indexWidth + CandidatePanelConst.indexGap + textWidths[index]
                    + (note > 0 ? noteGap + noteWidth : 0)
            }.max() ?? 0
            width = max(widestRow, max(codeLineWidth, footerWidth)) + contentInset * 2
            height += CGFloat(model.candidates.count) * rowHeight
            height += codeBlockHeight
            if footerWidth > 0 { height += footerHeight + CandidatePanelConst.footerGap }
        } else {
            var row = pillWidths.reduce(0, +)
            if pillWidths.count > 1 {
                row += CGFloat(pillWidths.count - 1) * CandidatePanelConst.candidateGap
            }
            if footerWidth > 0 {
                if !pillWidths.isEmpty { row += CandidatePanelConst.footerLeadingGap }
                row += footerWidth + contentInset
            }
            width = max(row, contentInset * 2 + codeLineWidth)
            if !model.candidates.isEmpty { height += rowHeight }
            height += codeBlockHeight
        }

        // One point of slack: SwiftUI's text layout can round a line up past
        // the font metrics the width math uses. The window may be a hair
        // taller than the content; it must never be shorter.
        self.size = NSSize(width: ceil(width + insetX * 2), height: ceil(height) + 1)
        self.innerWidth = ceil(width)
        self.indexWidth = indexWidth
        self.rowHeight = rowHeight
        self.codeHeight = codeHeight
        self.fontSize = model.fontSize
        self.indexFontSize = indexFontSize
        self.codeFontSize = codeFontSize
        self.pillWidths = pillWidths
    }
}

private enum CandidatePanelConst {
    /// Inset of the content from the window edge. Kept small so the focus
    /// highlight sits close to the rim, the way a menu selection does.
    static let panelInsetX: CGFloat = 6
    static let panelInsetY: CGFloat = 6
    /// Inset of the row content inside its highlight.
    static let contentInset: CGFloat = 7
    static let indexGap: CGFloat = 8
    /// Gap between a candidate and its annotation.
    static let noteGap: CGFloat = 10
    static let rowPadding: CGFloat = 5
    static let codeGap: CGFloat = 6
    static let footerGap: CGFloat = 4
    /// Horizontal pills carry their own inset, so the visual gap is this
    /// plus two content insets.
    static let candidateGap: CGFloat = 2
    static let cornerRadius: CGFloat = 13
    static let rowCornerRadius: CGFloat = 8
    static let footerSpacing: CGFloat = 2
    static let footerChevronWidth: CGFloat = 13
    /// Separation between the last horizontal pill and the page control.
    static let footerLeadingGap: CGFloat = 8
    static let separatorHeight: CGFloat = 1
    /// Distance between the panel edge and the caret line.
    static let caretGap: CGFloat = 4
    static let caretWidth: CGFloat = 2
    static let caretSpacing: CGFloat = 3
}

private func himeTextWidth(_ text: String, _ font: NSFont) -> CGFloat {
    guard !text.isEmpty else { return 0 }
    return ceil((text as NSString).size(withAttributes: [.font: font]).width)
}

private func himeLineHeight(_ font: NSFont) -> CGFloat {
    ceil(font.ascender - font.descender + font.leading)
}

/// Native backdrop for the panel: the window borrows the desktop through a
/// vibrancy material instead of painting an opaque slab, the way menus and
/// popovers do. The state stays `.active` because the panel never becomes key
/// (it is a non-activating panel) and the blur must not dim while typing.
private struct CandidatePanelBackdrop: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .popover
        view.blendingMode = .behindWindow
        view.state = .active
        return view
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {}
}

/// The panel body. `alignment` pins the content to the edge the window is
/// anchored to while the frame animates between two sizes.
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
                    .padding(.horizontal, CandidatePanelConst.contentInset)
                    .padding(.bottom, model.candidates.isEmpty ? 0 : CandidatePanelConst.codeGap)
                if !model.candidates.isEmpty {
                    Rectangle()
                        .fill(separator)
                        .frame(height: CandidatePanelConst.separatorHeight)
                        .padding(.horizontal, CandidatePanelConst.contentInset)
                        .padding(.bottom, CandidatePanelConst.codeGap)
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
                // Bottom-right of the vertical panel; the horizontal row
                // already places its indicator after the last candidate.
                pageFooter
                    .padding(.horizontal, CandidatePanelConst.contentInset)
                    .padding(.top, CandidatePanelConst.footerGap)
                    .frame(width: metrics.innerWidth, alignment: .trailing)
            }
        }
        .padding(.horizontal, CandidatePanelConst.panelInsetX)
        .padding(.vertical, CandidatePanelConst.panelInsetY)
        .fixedSize()
        .background(panelTint)
        .background(CandidatePanelBackdrop())
        .clipShape(panelShape)
        .overlay(panelRim)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment)
    }

    /// The encoding line with a drawn caret, so the code is visible in the
    /// candidate window in the non-embedded preedit mode. The caret is an
    /// accent bar the height of the code, matching the text cursor the host
    /// shows when the preedit is inline.
    private var codeLine: some View {
        HStack(alignment: .center, spacing: CandidatePanelConst.caretSpacing) {
            Text(model.codeLine)
                .font(.system(size: metrics.codeFontSize, weight: .medium, design: .monospaced))
                .foregroundColor(primaryText)
                .fixedSize()
            Capsule(style: .continuous)
                .fill(accent)
                .frame(width: CandidatePanelConst.caretWidth,
                       height: metrics.codeHeight - 8)
        }
        .frame(height: metrics.codeHeight, alignment: .leading)
    }

    private var verticalCandidates: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(model.candidates.enumerated()), id: \.offset) { index, candidate in
                candidateRow(candidate, index: index)
                    .padding(.horizontal, CandidatePanelConst.contentInset)
                    .frame(width: metrics.innerWidth, height: metrics.rowHeight,
                           alignment: .leading)
                    .background(
                        Group {
                            if index == model.focus {
                                RoundedRectangle(cornerRadius: CandidatePanelConst.rowCornerRadius,
                                                 style: .continuous)
                                    .fill(selectedBackground)
                            }
                        }
                    )
                    .contentShape(Rectangle())
                    .onTapGesture { onSelect(index) }
            }
        }
    }

    private var horizontalCandidates: some View {
        HStack(alignment: .center, spacing: CandidatePanelConst.candidateGap) {
            ForEach(Array(model.candidates.enumerated()), id: \.offset) { index, candidate in
                candidateRow(candidate, index: index)
                    .padding(.horizontal, CandidatePanelConst.contentInset)
                    .frame(width: index < metrics.pillWidths.count
                           ? metrics.pillWidths[index] : nil,
                           height: metrics.rowHeight, alignment: .leading)
                    .background(
                        Group {
                            if index == model.focus {
                                RoundedRectangle(cornerRadius: CandidatePanelConst.rowCornerRadius,
                                                 style: .continuous)
                                    .fill(selectedBackground)
                            }
                        }
                    )
                    .contentShape(Rectangle())
                    .onTapGesture { onSelect(index) }
            }
            if model.showsFooter {
                pageFooter
                    .padding(.leading, CandidatePanelConst.footerLeadingGap
                        - CandidatePanelConst.candidateGap)
                    .padding(.trailing, CandidatePanelConst.contentInset)
            }
        }
        .frame(height: metrics.rowHeight, alignment: .center)
    }

    private func candidateRow(_ candidate: EngineCandidate, index: Int) -> some View {
        let selected = index == model.focus
        let indexColor = selected ? primaryText.opacity(0.85) : secondaryText
        let textColor = primaryText
        let note = index < model.candidateNotes.count ? model.candidateNotes[index] : ""
        return HStack(alignment: .firstTextBaseline, spacing: 0) {
            Text("\(index + 1)")
                .font(.system(size: metrics.indexFontSize,
                              weight: selected ? .medium : .regular))
                .monospacedDigit()
                .foregroundColor(indexColor)
                .frame(width: metrics.indexWidth, alignment: .leading)
            candidateText(candidate, baseColor: textColor)
                .font(.system(size: metrics.fontSize))
                .lineLimit(1)
                .fixedSize()
                .padding(.leading, CandidatePanelConst.indexGap)
            if !note.isEmpty {
                Spacer(minLength: CandidatePanelConst.noteGap)
                Text(note)
                    .font(.system(size: metrics.codeFontSize, weight: .regular,
                                  design: .monospaced))
                    .foregroundColor(selected ? secondaryText : secondaryText.opacity(0.8))
                    .lineLimit(1)
                    .fixedSize()
            }
        }
    }

    /// Candidate text with diff runs. Spans are relative to the first
    /// candidate; equal runs use the normal (or selected) text color.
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

    /// Page indicator with chevrons. The two chevrons replay the engine's
    /// paging keys, exactly as the plain text halves did.
    private var pageFooter: some View {
        HStack(spacing: CandidatePanelConst.footerSpacing) {
            pageButton("chevron.left", help: "上一页") { onPage(-1) }
            Text("\(model.page)/\(model.pageCount)")
                .font(.system(size: metrics.indexFontSize, weight: .medium))
                .monospacedDigit()
                .foregroundColor(secondaryText)
                .fixedSize()
            pageButton("chevron.right", help: "下一页") { onPage(1) }
        }
    }

    private func pageButton(_ symbol: String, help: String,
                            action: @escaping () -> Void) -> some View {
        Image(systemName: symbol)
            .font(.system(size: max(8, metrics.indexFontSize - 2), weight: .semibold))
            .foregroundColor(secondaryText)
            .frame(width: CandidatePanelConst.footerChevronWidth,
                   height: metrics.indexFontSize)
            .contentShape(Rectangle())
            .onTapGesture(perform: action)
            .help(help)
    }

    private var panelShape: RoundedRectangle {
        RoundedRectangle(cornerRadius: CandidatePanelConst.cornerRadius, style: .continuous)
    }

    /// A veil over the material: the blur comes through, the label colors keep
    /// their contrast over busy desktops. Dark needs a heavier hand because
    /// the popover material itself stays light under a dark appearance.
    private var panelTint: some View {
        colorScheme == .dark
            ? Color.black.opacity(0.42)
            : Color.white.opacity(0.72)
    }

    /// Specular rim: bright at the top edge, a hairline at the bottom, which
    /// is what reads as glass rather than a flat fill.
    private var panelRim: some View {
        panelShape.strokeBorder(
            LinearGradient(
                colors: colorScheme == .dark
                    ? [Color.white.opacity(0.20), Color.white.opacity(0.06)]
                    : [Color.white.opacity(0.95), Color.black.opacity(0.10)],
                startPoint: .top,
                endPoint: .bottom
            ),
            lineWidth: 0.75
        )
    }

    private var primaryText: Color {
        Color(nsColor: .labelColor)
    }

    private var secondaryText: Color {
        Color(nsColor: .secondaryLabelColor)
    }

    /// Hairline between the code line and the candidate list; the same weight
    /// as a menu separator.
    private var separator: Color {
        Color(nsColor: .separatorColor).opacity(colorScheme == .dark ? 0.65 : 0.5)
    }

    private var accent: Color {
        Color(nsColor: .controlAccentColor)
    }

    /// Selection as a tinted pill rather than a solid fill: the diff colors
    /// keep their hues on the focused row, and the panel stays calm. Dark
    /// needs a denser tint to read against the darker surface.
    private var selectedBackground: Color {
        accent.opacity(colorScheme == .dark ? 0.42 : 0.16)
    }

    /// Git-diff style palette, adapted to the current appearance.
    private func diffColor(_ kind: EngineDiffKind) -> Color {
        switch kind {
        case .equal:
            return primaryText
        case .modified:
            return colorScheme == .dark
                ? Color(red: 0.949, green: 0.573, blue: 0.286)
                : Color(red: 0.804, green: 0.322, blue: 0.031)
        case .deleted:
            return colorScheme == .dark
                ? Color(red: 0.973, green: 0.361, blue: 0.333)
                : Color(red: 0.757, green: 0.129, blue: 0.176)
        case .inserted:
            return colorScheme == .dark
                ? Color(red: 0.318, green: 0.749, blue: 0.365)
                : Color(red: 0.086, green: 0.478, blue: 0.196)
        }
    }
}

/// The floating candidate window: a borderless, non-activating panel that
/// follows the caret in real time and animates every move and size change.
final class HimeCandidatesWindow: NSPanel {
    static let shared = HimeCandidatesWindow(contentRect: .zero)

    weak var panelDelegate: CandidatePanelDelegate?

    private let hostingView = NSHostingView(rootView: AnyView(EmptyView()))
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

        let container = NSView(frame: .zero)
        container.wantsLayer = true
        container.layer?.masksToBounds = true
        // The frame is owned here; the content must not impose a minimum
        // window size when it grows, otherwise the live resize animation
        // would clamp to the final size on its first step.
        hostingView.sizingOptions = []
        hostingView.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(hostingView)
        NSLayoutConstraint.activate([
            hostingView.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            hostingView.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            hostingView.topAnchor.constraint(equalTo: container.topAnchor),
            hostingView.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])
        contentView = container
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
    /// between sizes. The snapshot is pinned to the same corner as the new
    /// content, so both stay glued to the caret-facing edge.
    private func showGhost(_ image: NSImage, alignment: Alignment, duration: CFTimeInterval) {
        clearGhost()
        guard let contentView else { return }
        let imageView = NSImageView()
        imageView.image = image
        imageView.imageScaling = .scaleNone
        imageView.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(imageView)
        NSLayoutConstraint.activate([
            imageView.widthAnchor.constraint(equalToConstant: image.size.width),
            imageView.heightAnchor.constraint(equalToConstant: image.size.height),
        ])
        switch alignment.vertical {
        case .bottom:
            imageView.bottomAnchor.constraint(equalTo: contentView.bottomAnchor).isActive = true
        default:
            imageView.topAnchor.constraint(equalTo: contentView.topAnchor).isActive = true
        }
        imageView.leadingAnchor.constraint(equalTo: contentView.leadingAnchor).isActive = true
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
