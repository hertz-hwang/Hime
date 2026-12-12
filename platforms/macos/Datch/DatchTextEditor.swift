// The typing field: a plain NSTextView so the user's own input method
// (Hime or anything else) composes exactly as usual. The view forwards the
// committed text; all matching and timing happen in the Rust session.

import AppKit
import SwiftUI

final class DatchTextView: NSTextView {
    var onPaste: (() -> Void)?

    override func paste(_ sender: Any?) {
        onPaste?()
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        false
    }
}

struct DatchTextEditor: NSViewRepresentable {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    func makeCoordinator() -> Coordinator {
        Coordinator(model: model, prefs: prefs)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSScrollView()
        scrollView.drawsBackground = false
        scrollView.borderType = .noBorder
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.scrollerStyle = .overlay

        let textView = DatchTextView()
        textView.delegate = context.coordinator
        textView.isRichText = false
        textView.importsGraphics = false
        textView.allowsUndo = false
        textView.drawsBackground = false
        textView.isEditable = false
        textView.isSelectable = true
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.textContainerInset = NSSize(width: 2, height: 1)
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: 0,
                                                       height: CGFloat.greatestFiniteMagnitude)
        textView.font = prefs.inputFont
        textView.textColor = .labelColor
        textView.insertionPointColor = .controlAccentColor
        applyTypography(to: textView, coordinator: nil)
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isAutomaticLinkDetectionEnabled = false
        textView.isAutomaticDataDetectionEnabled = false
        textView.isContinuousSpellCheckingEnabled = false
        textView.isGrammarCheckingEnabled = false
        textView.smartInsertDeleteEnabled = false
        textView.usesFindBar = false
        textView.onPaste = { [weak model] in
            model?.loadClipboard()
        }

        scrollView.documentView = textView
        context.coordinator.textView = textView
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? DatchTextView else { return }
        let coordinator = context.coordinator
        let snapshot = model.snapshot
        let input = snapshot?.input ?? ""
        let generation = snapshot?.generation ?? 0

        textView.font = prefs.inputFont
        textView.textColor = .labelColor
        textView.insertionPointColor = .controlAccentColor
        let typographyChanged = coordinator.lastFontName != prefs.fontName
            || coordinator.lastFontSize != prefs.fontSize
            || coordinator.lastLineSpacing != prefs.lineSpacing
        if typographyChanged {
            applyTypography(to: textView, coordinator: coordinator)
        }

        if generation != coordinator.lastGeneration {
            coordinator.programmatic = true
            // unmarkText() commits the marked text into the string and posts
            // textDidChange synchronously; guard it so the discarded preedit
            // never reaches the engine that was just reset for the new text.
            let hadMarkedText = textView.hasMarkedText()
            if hadMarkedText {
                textView.unmarkText()
                // The input method keeps composing on its side: resigning the
                // field editor is what forces it to end the stale session, so
                // the next keystroke starts from a clean encoding.
                textView.window?.makeFirstResponder(nil)
            }
            textView.string = input
            applyTypography(to: textView, coordinator: coordinator)
            coordinator.programmatic = false
            coordinator.lastText = input
            coordinator.lastGeneration = generation
            textView.isEditable = snapshot?.isEditable ?? false
            if let snapshot, snapshot.isEditable {
                let focus = NSRange(location: (input as NSString).length, length: 0)
                if hadMarkedText {
                    DispatchQueue.main.async { [weak textView] in
                        guard let textView, let window = textView.window else { return }
                        window.makeFirstResponder(textView)
                        let range = NSRange(location: (textView.string as NSString).length, length: 0)
                        textView.setSelectedRange(range)
                        textView.scrollRangeToVisible(range)
                    }
                } else {
                    textView.setSelectedRange(focus)
                    textView.scrollRangeToVisible(focus)
                }
            }
        } else {
            if !textView.hasMarkedText(), textView.string != input {
                coordinator.programmatic = true
                textView.string = input
                applyTypography(to: textView, coordinator: coordinator)
                coordinator.programmatic = false
                coordinator.lastText = input
                let length = (input as NSString).length
                let range = NSRange(location: length, length: 0)
                textView.setSelectedRange(range)
                textView.scrollRangeToVisible(range)
            } else if !textView.hasMarkedText() {
                textView.scrollRangeToVisible(textView.selectedRange())
            }
            textView.isEditable = snapshot?.isEditable ?? false
        }

        if model.focusToken != coordinator.lastFocusToken {
            coordinator.lastFocusToken = model.focusToken
            if snapshot?.isEditable == true {
                DispatchQueue.main.async { [weak textView] in
                    guard let textView, let window = textView.window else { return }
                    window.makeFirstResponder(textView)
                    let length = (textView.string as NSString).length
                    textView.setSelectedRange(NSRange(location: length, length: 0))
                }
            }
        }
    }

    private func applyTypography(to textView: DatchTextView, coordinator: Coordinator?) {
        let style = NSMutableParagraphStyle()
        style.lineSpacing = prefs.lineSpacing
        textView.defaultParagraphStyle = style
        var attrs = textView.typingAttributes
        attrs[.font] = prefs.inputFont
        attrs[.paragraphStyle] = style
        attrs[.foregroundColor] = NSColor.labelColor
        textView.typingAttributes = attrs
        if !textView.hasMarkedText(), let storage = textView.textStorage, storage.length > 0 {
            storage.addAttributes([.font: prefs.inputFont, .paragraphStyle: style],
                                  range: NSRange(location: 0, length: storage.length))
        }
        coordinator?.lastFontName = prefs.fontName
        coordinator?.lastFontSize = prefs.fontSize
        coordinator?.lastLineSpacing = prefs.lineSpacing
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        let model: DatchModel
        let prefs: DatchPrefs
        weak var textView: DatchTextView?
        var programmatic = false
        var lastText = ""
        var lastGeneration: UInt64 = .max
        var lastFocusToken = 0
        var lastFontName = ""
        var lastFontSize: Double = 0
        var lastLineSpacing: Double = -1

        init(model: DatchModel, prefs: DatchPrefs) {
            self.model = model
            self.prefs = prefs
        }

        func textDidChange(_ notification: Notification) {
            guard !programmatic, let textView = notification.object as? NSTextView else { return }
            guard !textView.hasMarkedText() else { return }
            let text = textView.string
            guard text != lastText else { return }
            lastText = text
            model.textChanged(text)
        }

        func textDidBeginEditing(_ notification: Notification) {
            model.typingFocused = true
        }

        func textDidEndEditing(_ notification: Notification) {
            model.typingFocused = false
        }
    }
}
