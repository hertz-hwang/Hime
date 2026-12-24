// Hime macOS voice input — foreground context capture (app, browser host,
// on-screen vocabulary via AX), dual-path text insertion (direct IMKTextInput
// fast path + universal clipboard-snapshot/Cmd+V/restore + paced typing for
// remote desktop clients), and post-paste correction learning.

import ApplicationServices
import Cocoa
import InputMethodKit

/// Protocol implemented by `HimeInputController` so the voice engine can insert
/// dictated text directly into the active IMK client without touching the clipboard.
protocol HimeVoiceTextTarget: AnyObject {
    func insertVoiceText(_ text: String) -> Bool
}

final class VoicePaster {
    private static let remoteDesktopBundleIDs: Set<String> = [
        "com.microsoft.rdc.macos",
        "com.microsoft.windowsapp",
        "com.omnissa.horizon.client.mac",
    ]

    private static let promisedFlavorPrefixes: [String] = [
        "com.apple.pasteboard.promised-",
        "com.apple.NSFilePromiseItemMetaData",
    ]

    private struct PasteboardItemSnapshot {
        let typesAndData: [(NSPasteboard.PasteboardType, Data)]
    }

    private struct ClipboardSnapshot {
        let items: [PasteboardItemSnapshot]
    }

    /// Weak reference to the most recently active Hime IMK controller.
    weak var activeIMKTarget: HimeVoiceTextTarget?

    private var restoreWorkItem: DispatchWorkItem?
    private var savedSnapshot: ClipboardSnapshot?
    private var expectedPasteboardChangeCount: Int?
    private var correctionWorkItem: DispatchWorkItem?

    /// Fast, non-blocking foreground app snapshot (< 0.1 ms on Main Thread).
    func captureImmediateContext() -> VoiceAppContext {
        let front = NSWorkspace.shared.frontmostApplication
        return VoiceAppContext(
            appName: front?.localizedName,
            bundleId: front?.bundleIdentifier,
            browserHost: nil,
            screenTerms: []
        )
    }

    /// Resolve slower cross-process browser URL (AppleScript) and focused window
    /// vocabulary (Accessibility) off the Main Thread so microphone start never stalls.
    func enrichContext(_ base: VoiceAppContext, includeScreenVocabulary: Bool) -> VoiceAppContext {
        let browserHost = base.bundleId.flatMap { Self.readActiveBrowserHost(bundleId: $0) }
        let screenTerms = includeScreenVocabulary
            ? Self.readFocusedWindowTerms()
            : []
        return VoiceAppContext(
            appName: base.appName,
            bundleId: base.bundleId,
            browserHost: browserHost,
            screenTerms: screenTerms
        )
    }

    /// Capture foreground app name, bundle ID, active browser URL host, and
    /// optional on-screen terms from the focused window.
    func captureContext(includeScreenVocabulary: Bool) -> VoiceAppContext {
        enrichContext(captureImmediateContext(), includeScreenVocabulary: includeScreenVocabulary)
    }

    /// Insert dictated text into the active input field.
    ///
    /// Order:
    /// 1. `copyOnly` -> write directly to pasteboard without pasting or restoring.
    /// 2. Active Hime `IMKTextInput` client -> direct `insertText` (instant, no
    ///    clipboard churn, works even without Accessibility permission!).
    /// 3. Remote desktop apps -> paced Unicode CGEvent typing.
    /// 4. Universal fallback -> snapshot pasteboard -> write text -> synthetic `⌘V`
    ///    -> restore pasteboard after settle delay if untouched by user.
    func insertText(
        _ text: String,
        copyOnly: Bool,
        restoreClipboard: Bool,
        watchCorrections: Bool,
        preferClipboardPaste: Bool = false
    ) {
        guard !text.isEmpty else { return }
        let pb = NSPasteboard.general

        if copyOnly {
            cancelPendingRestore()
            pb.clearContents()
            pb.setString(text, forType: .string)
            return
        }

        // Fast path: direct IMK insertion when Hime owns the active text session.
        // Skipped when the caller explicitly requests clipboard paste (e.g. to
        // replace a host selection detected via AX in an app whose IMKTextInput
        // does not track selectedRange).
        if !preferClipboardPaste, let target = activeIMKTarget, target.insertVoiceText(text) {
            if watchCorrections {
                scheduleCorrectionWatch(insertedText: text)
            }
            return
        }

        // Remote desktop clients often intercept synthetic Cmd+V; type paced Unicode instead.
        if let bundle = NSWorkspace.shared.frontmostApplication?.bundleIdentifier,
           Self.remoteDesktopBundleIDs.contains(bundle) {
            typeUnicodeText(text)
            return
        }

        // Snapshot existing clipboard before overwriting (reusing any already-saved
        // user snapshot if a rapid follow-up dictation lands before restore fires).
        let snapshot: ClipboardSnapshot?
        if restoreClipboard {
            if let existing = savedSnapshot, expectedPasteboardChangeCount == pb.changeCount {
                snapshot = existing
            } else {
                snapshot = captureClipboard(pb)
            }
        } else {
            snapshot = nil
        }

        restoreWorkItem?.cancel()
        restoreWorkItem = nil

        pb.clearContents()
        pb.setString(text, forType: .string)
        let afterWriteCount = pb.changeCount

        postCommandV()

        if restoreClipboard, let snapshot {
            savedSnapshot = snapshot
            expectedPasteboardChangeCount = afterWriteCount
            let work = DispatchWorkItem { [weak self] in
                guard let self else { return }
                let board = NSPasteboard.general
                if board.changeCount == self.expectedPasteboardChangeCount {
                    self.restoreClipboardSnapshot(snapshot, to: board)
                }
                self.savedSnapshot = nil
                self.expectedPasteboardChangeCount = nil
                self.restoreWorkItem = nil
            }
            restoreWorkItem = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.35, execute: work)
        }

        if watchCorrections {
            scheduleCorrectionWatch(insertedText: text)
        }
    }

    private func cancelPendingRestore() {
        restoreWorkItem?.cancel()
        restoreWorkItem = nil
        savedSnapshot = nil
        expectedPasteboardChangeCount = nil
    }

    private func captureClipboard(_ pb: NSPasteboard) -> ClipboardSnapshot {
        guard let items = pb.pasteboardItems else {
            return ClipboardSnapshot(items: [])
        }
        var snapped: [PasteboardItemSnapshot] = []
        for item in items {
            var pairs: [(NSPasteboard.PasteboardType, Data)] = []
            for type in item.types {
                let raw = type.rawValue
                if Self.promisedFlavorPrefixes.contains(where: { raw.hasPrefix($0) }) {
                    continue
                }
                if let data = item.data(forType: type) {
                    pairs.append((type, data))
                }
            }
            if !pairs.isEmpty {
                snapped.append(PasteboardItemSnapshot(typesAndData: pairs))
            }
        }
        return ClipboardSnapshot(items: snapped)
    }

    private func restoreClipboardSnapshot(_ snapshot: ClipboardSnapshot, to pb: NSPasteboard) {
        pb.clearContents()
        guard !snapshot.items.isEmpty else { return }
        var restored: [NSPasteboardItem] = []
        for entry in snapshot.items {
            let item = NSPasteboardItem()
            for (type, data) in entry.typesAndData {
                item.setData(data, forType: type)
            }
            restored.append(item)
        }
        pb.writeObjects(restored)
    }

    private func postCommandV() {
        guard let src = CGEventSource(stateID: .hidSystemState) else { return }
        // Virtual key code 9 = 'V'
        let down = CGEvent(keyboardEventSource: src, virtualKey: 9, keyDown: true)
        down?.flags = .maskCommand
        let up = CGEvent(keyboardEventSource: src, virtualKey: 9, keyDown: false)
        up?.flags = .maskCommand
        down?.post(tap: .cghidEventTap)
        up?.post(tap: .cghidEventTap)
    }

    private func typeUnicodeText(_ text: String) {
        guard let src = CGEventSource(stateID: .hidSystemState) else { return }
        let utf16 = Array(text.utf16)
        DispatchQueue.global(qos: .userInteractive).async {
            for unit in utf16 {
                var u = unit
                if let down = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: true) {
                    down.keyboardSetUnicodeString(stringLength: 1, unicodeString: &u)
                    down.post(tap: .cghidEventTap)
                }
                if let up = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: false) {
                    up.keyboardSetUnicodeString(stringLength: 1, unicodeString: &u)
                    up.post(tap: .cghidEventTap)
                }
                usleep(4_000)
            }
        }
    }

    // MARK: - Foreground Browser Host & Screen Vocabulary

    private static func readActiveBrowserHost(bundleId: String) -> String? {
        let scriptSource: String?
        switch bundleId {
        case "com.apple.Safari":
            scriptSource = "tell application \"Safari\" to get URL of current tab of front window"
        case "com.google.Chrome":
            scriptSource = "tell application \"Google Chrome\" to get URL of active tab of front window"
        case "company.thebrowser.Browser":
            scriptSource = "tell application \"Arc\" to get URL of active tab of front window"
        case "com.brave.Browser":
            scriptSource = "tell application \"Brave Browser\" to get URL of active tab of front window"
        case "com.microsoft.edgemac":
            scriptSource = "tell application \"Microsoft Edge\" to get URL of active tab of front window"
        default:
            scriptSource = nil
        }
        guard let source = scriptSource, let script = NSAppleScript(source: source) else {
            return nil
        }
        var err: NSDictionary?
        let result = script.executeAndReturnError(&err)
        guard err == nil, let urlStr = result.stringValue, let url = URL(string: urlStr) else {
            return nil
        }
        return url.host
    }

    private static func readFocusedWindowTerms() -> [String] {
        guard VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false) else { return [] }
        let sys = AXUIElementCreateSystemWide()
        var focusedRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(sys, kAXFocusedUIElementAttribute as CFString, &focusedRef) == .success,
              let elem = focusedRef
        else { return [] }
        let axElem = elem as! AXUIElement

        var pieces: [String] = []
        for attr in [kAXValueAttribute, kAXTitleAttribute, kAXDescriptionAttribute] {
            var val: CFTypeRef?
            if AXUIElementCopyAttributeValue(axElem, attr as CFString, &val) == .success,
               let str = val as? String, !str.isEmpty {
                pieces.append(String(str.prefix(2000)))
            }
        }
        guard !pieces.isEmpty else { return [] }
        return extractProperTerms(from: pieces.joined(separator: " "))
    }

    /// Extract CamelCase, ALLCAPS, technical identifiers, and capitalized proper
    /// nouns from visible window text (ephemeral, never stored to disk).
    private static func extractProperTerms(from text: String) -> [String] {
        let tokens = text.components(separatedBy: CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "_-")).inverted)
        var seen = Set<String>()
        var terms: [String] = []
        for raw in tokens {
            let t = raw.trimmingCharacters(in: CharacterSet(charactersIn: "_-"))
            guard t.count >= 3, t.count <= 36 else { continue }
            let hasUpper = t.contains { $0.isUppercase }
            let hasLower = t.contains { $0.isLowercase }
            let hasDigitOrSep = t.contains { $0.isNumber || $0 == "_" || $0 == "-" }
            let isCamel = hasUpper && hasLower && t.dropFirst().contains { $0.isUppercase }
            let isAcronym = hasUpper && !hasLower && t.count <= 8
            if isCamel || isAcronym || (hasUpper && hasDigitOrSep) {
                let key = t.lowercased()
                if seen.insert(key).inserted {
                    terms.append(t)
                    if terms.count >= 40 { break }
                }
            }
        }
        return terms
    }

    // MARK: - Post-Paste Correction Learning

    private func scheduleCorrectionWatch(insertedText: String) {
        correctionWorkItem?.cancel()
        guard VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false) else { return }
        let initialField = readFocusedFieldValue()
        let words = insertedText.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !words.isEmpty, words.count <= 24 else { return }

        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            guard let laterField = self.readFocusedFieldValue(),
                  let before = initialField,
                  laterField != before
            else { return }
            if let (wrong, right) = Self.detectSingleTokenFix(original: insertedText, beforeField: before, afterField: laterField) {
                DispatchQueue.global(qos: .utility).async {
                    _ = VoiceFFI.learnCorrection(wrong: wrong, right: right)
                }
            }
        }
        correctionWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 6.0, execute: work)
    }

    private func readFocusedFieldValue() -> String? {
        let sys = AXUIElementCreateSystemWide()
        var focusedRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(sys, kAXFocusedUIElementAttribute as CFString, &focusedRef) == .success,
              let elem = focusedRef
        else { return nil }
        var val: CFTypeRef?
        guard AXUIElementCopyAttributeValue(elem as! AXUIElement, kAXValueAttribute as CFString, &val) == .success,
              let str = val as? String
        else { return nil }
        return str
    }

    private static func detectSingleTokenFix(original: String, beforeField: String, afterField: String) -> (String, String)? {
        let bWords = beforeField.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        let aWords = afterField.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard bWords.count == aWords.count else { return nil }
        var diffs: [(String, String)] = []
        for (b, a) in zip(bWords, aWords) where b != a {
            diffs.append((b, a))
            if diffs.count > 1 { return nil }
        }
        guard let (wrong, right) = diffs.first,
              original.contains(wrong),
              right.count >= 2, right.count <= 36
        else { return nil }
        return (wrong, right)
    }
}
