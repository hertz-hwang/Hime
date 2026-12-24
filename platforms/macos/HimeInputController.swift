// Hime input method — per-client input controller (SPEC_MACOS §3).
//
// All typing state lives in the Rust engine; this class only maps NSEvent
// keycodes to the hime-ffi key codes, renders the EngineResponse JSON
// (commit / preedit / candidates / focus) and owns the session lifetime.
// Arrow keys are forwarded like any other key: the engine decides whether an
// axis moves the candidate focus or is swallowed.

import Carbon
import Cocoa
import InputMethodKit

@objc(HimeInputController)
final class HimeInputController: IMKInputController, CandidatePanelDelegate, HimeVoiceTextTarget, HimeSwitchlessTarget {
    /// ASCII codes the engine maps onto candidate indexes 0-8 (SPEC §3:
    /// digits `1`-`N` select candidates on the current page, `N` being the
    /// configured page size, at most 9). A finished mouse selection is
    /// replayed to the engine as the matching digit.
    private let digitKeyCode: [UInt32] = Array(49...57) // "1" ... "9"

    /// Paging keys, replayed when the candidate window's page control is
    /// clicked (SPEC §2.1: `-` up, `=` down).
    private let pageUpKeyCode: UInt32 = 45 // "-"
    private let pageDownKeyCode: UInt32 = 61 // "="

    /// macOS Caps Lock — the 中/英 key of Chinese keyboards (SPEC_MACOS §3.4).
    private let capsLockKeyCode: UInt16 = 57

    private var sessionId: UInt64 = 0

    // MARK: - Lifecycle

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        super.init(server: server, delegate: delegate, client: inputClient)
        sessionId = hime_create_session()
    }

    deinit {
        HimeCandidatesWindow.shared.hide(ifDelegate: self)
        if sessionId != 0 {
            hime_destroy_session(sessionId)
        }
    }

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        VoiceCoordinator.shared.paster.activeIMKTarget = self
        SwitchlessCoordinator.shared.activeTarget = self
        if let modeId = SwitchlessInputSourceHelper.currentInputSourceID() {
            SwitchlessCoordinator.shared.syncFromInputMode(modeId)
        }
    }

    override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        super.setValue(value, forTag: tag, client: sender)
        if tag == Int(kTextServiceInputModePropertyTag), let modeId = value as? String {
            SwitchlessCoordinator.shared.syncFromInputMode(modeId)
        }
    }

    /// A source switch (the 中/英 key), another app or another text field
    /// takes the session away: end any standing composition through the
    /// engine so a typed encoding is committed where it was typed instead of
    /// dangling as Marked Text across the switch. Idle sessions answer Pass,
    /// so this is harmless when there is nothing to commit.
    override func deactivateServer(_ sender: Any!) {
        if VoiceCoordinator.shared.paster.activeIMKTarget === self {
            VoiceCoordinator.shared.paster.activeIMKTarget = nil
        }
        let recoveringCapsBounce = SwitchlessCoordinator.shared.handleDeactivate(for: self)
        if !recoveringCapsBounce {
            endComposition(sender)
        }
        if sessionId != 0 {
            hime_set_context_char(sessionId, 0)
        }
        HimeCandidatesWindow.shared.hide(ifDelegate: self)
        super.deactivateServer(sender)
    }

    var switchlessSessionId: UInt64 { sessionId }
    func switchlessClient() -> IMKTextInput? { client() }
    func switchlessCaretRect() -> NSRect? {
        guard let client = client() else { return nil }
        // When text is selected without active Marked Text, anchor floating
        // Switchless overlays directly to the selection rect rather than index 0.
        let marked = client.markedRange()
        let selection = client.selectedRange()
        if (marked.location == NSNotFound || marked.length == 0),
           selection.location != NSNotFound, selection.length > 0 {
            let rect = client.firstRect(forCharacterRange: selection, actualRange: nil)
            if Self.isUsableCaretRect(rect) {
                return rect
            }
        }
        return caretRect(from: client)
    }

    /// Direct text insertion target used by the voice engine when Hime owns
    /// the active input session, bypassing clipboard round-trips.
    func insertVoiceText(_ text: String) -> Bool {
        guard !text.isEmpty, let client = client() else { return false }
        endComposition(client)
        let notFound = NSRange(location: NSNotFound, length: NSNotFound)
        client.insertText(text, replacementRange: notFound)
        if sessionId != 0, let scalar = text.unicodeScalars.last?.value {
            hime_set_context_char(sessionId, scalar)
        }
        return true
    }

    /// The system wants the composition session to end (a click outside the
    /// composed text, an input-source switch): commit the encoding as typed
    /// and clear the Marked Text (SPEC_MACOS §3.4).
    override func commitComposition(_ sender: Any!) {
        if SwitchlessCoordinator.shared.isEnabled {
            if !SwitchlessCoordinator.shared.isInCapsLockBounceWindow {
                SwitchlessCoordinator.shared.resetDraftForTarget(self, keepRevert: true)
            }
            return
        }
        endComposition(sender)
    }

    // MARK: - Key handling

    /// Whether the event is a letter key whatever Shift or Caps Lock add to
    /// it. `charactersIgnoringModifiers` skips Shift, so letters report a-z.
    private func isLetterKey(_ event: NSEvent) -> Bool {
        guard let scalar = event.charactersIgnoringModifiers?.unicodeScalars.first?.value
        else { return false }
        return (65...90).contains(scalar) || (97...122).contains(scalar)
    }

    /// Maps a macOS virtual key code / character to the ASCII key code
    /// accepted by hime_process_key (SPEC §2.1). Nil = unmapped.
    private func mappedKeyCode(for event: NSEvent) -> UInt32? {
        switch event.keyCode {
        case 36: return UInt32(HIME_KEY_ENTER)      // Return
        case 48: return UInt32(HIME_KEY_TAB)        // Tab
        case 49: return UInt32(HIME_KEY_SPACE)      // Space
        case 51: return UInt32(HIME_KEY_BACKSPACE)  // Delete (Backspace)
        case 53: return UInt32(HIME_KEY_ESCAPE)     // Escape
        case 123: return UInt32(HIME_KEY_ARROW_LEFT)  // Left
        case 124: return UInt32(HIME_KEY_ARROW_RIGHT) // Right
        case 125: return UInt32(HIME_KEY_ARROW_DOWN)  // Down
        case 126: return UInt32(HIME_KEY_ARROW_UP)    // Up
        default: break
        }
        guard let scalar = event.charactersIgnoringModifiers?.unicodeScalars.first?.value
        else { return nil }
        if scalar >= 65, scalar <= 90 { return scalar + 32 } // A-Z -> a-z
        if (97...122).contains(scalar) { return scalar }
        // Other printable keys forward the *final* character, so shifted forms
        // (?, !, :, " …) reach the engine as their own ASCII code; digits are
        // covered by the same branch.
        if let final = event.characters?.unicodeScalars.first?.value, (33...126).contains(final) {
            return final
        }
        return nil
    }

    /// Extracts the unshifted ASCII key code for a Control-chord event.
    /// `event.characters` turns Ctrl+letter into control bytes (0x01..0x1A), so
    /// `charactersIgnoringModifiers` is read instead.
    private func mappedControlKeyCode(for event: NSEvent) -> UInt32? {
        guard let scalar = event.charactersIgnoringModifiers?.unicodeScalars.first?.value
        else { return nil }
        if scalar >= 65, scalar <= 90 { return scalar + 32 } // A-Z -> a-z
        if (33...126).contains(scalar) { return scalar }
        return nil
    }

    private func parseResponse(_ json: String) -> EngineResponse? {
        guard let data = json.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(EngineResponse.self, from: data)
    }

    /// Sends one key (with optional HIME_MOD_* bitmask) to the engine and renders whatever it returns.
    @discardableResult
    private func sendKey(_ keyCode: UInt32, modifiers: UInt32 = 0, to client: IMKTextInput?) -> Bool {
        guard sessionId != 0, let jsonPtr = hime_process_key(sessionId, keyCode, modifiers) else {
            return false
        }
        defer { hime_free_string(jsonPtr) }
        guard let response = parseResponse(String(cString: jsonPtr)) else { return false }
        render(response, to: client)
        return response.handled
    }

    /// Ends the composition through the engine exactly as Enter would: the
    /// raw encoding goes to the host and the Marked Text is cleared. The
    /// engine owns whether there is anything to end, so an idle session
    /// answers Pass and this changes nothing (SPEC_MACOS §3.3/§3.4).
    private func endComposition(_ sender: Any?) {
        guard let client = (sender as? IMKTextInput) ?? client() else { return }
        sendKey(UInt32(HIME_KEY_ENTER), to: client)
    }

    /// Caps Lock (the 中/英 key) arrives as a flags-changed event in the
    /// language-switch configuration, so the controller must receive those
    /// as well as key-down events; the default mask is key-down only.
    override func recognizedEvents(_ sender: Any!) -> Int {
        let events: NSEvent.EventTypeMask = [.keyDown, .flagsChanged]
        return Int(events.rawValue)
    }

    /// Flushes any staged inline pending punctuation (key 0) when a key
    /// event bypasses normal engine processing (Cmd/Ctrl, Caps Lock, unmapped).
    private func flushPendingPunct(to client: IMKTextInput?) {
        guard sessionId != 0, let jsonPtr = hime_process_key(sessionId, 0, 0) else { return }
        defer { hime_free_string(jsonPtr) }
        guard let response = parseResponse(String(cString: jsonPtr)),
              let commit = response.commitText, !commit.isEmpty
        else { return }
        render(response, to: client)
    }

    /// Probes the host for the character immediately before the caret when the
    /// session has no active Marked Text, so `auto_space` sees text entered
    /// under ABC or after caret movement in apps supporting TSMDocumentAccess.
    /// Hosts without reliable document access (`NSNotFound` or `{0, 0}` with
    /// `length <= 0`) leave Rust's session-tracked `last_char` untouched.
    private func syncContextChar(from client: IMKTextInput?) {
        guard sessionId != 0, let client else { return }
        let marked = client.markedRange()
        guard marked.location == NSNotFound || marked.length == 0 else { return }
        let selected = client.selectedRange()
        guard selected.location != NSNotFound else { return }
        if selected.location == 0 {
            let docLen = client.length()
            if docLen != NSNotFound && docLen > 0 {
                hime_set_context_char(sessionId, 0)
            }
            return
        }
        let probeLen = min(2, selected.location)
        let range = NSRange(location: selected.location - probeLen, length: probeLen)
        guard let text = client.attributedSubstring(from: range)?.string,
              let scalar = text.unicodeScalars.last?.value
        else { return }
        hime_set_context_char(sessionId, scalar)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        VoiceCoordinator.shared.paster.activeIMKTarget = self
        SwitchlessCoordinator.shared.activeTarget = self

        if SwitchlessCoordinator.shared.isEnabled {
            return handleSwitchlessEvent(event, client: sender)
        }

        // Field diagnostic: the Caps Lock path is only reachable from real
        // hardware (macOS filters injected Caps Lock events), so the event
        // shape it delivers can only be observed here.
        if event.keyCode == capsLockKeyCode {
            NSLog("Hime: Caps Lock event type=%d capsLockFlag=%d",
                  event.type.rawValue, event.modifierFlags.contains(.capsLock) ? 1 : 0)
            // The 中/英 switch is the system's job (ABC source switch, gated
            // by TICapsLockLanguageSwitchCapable, SPEC_MACOS §2/§3.4) and
            // acts on a Caps Lock event the IME did not consume. The press
            // arrives as flags-changed when the system switches sources and
            // as key-down when it does not; either way, close any standing
            // composition through the engine exactly as Enter would so the
            // typed encoding is on screen before the switch, then release
            // the key untouched.
            if event.type == .keyDown || event.type == .flagsChanged {
                endComposition(sender)
            }
            return false
        }
        guard event.type == .keyDown else { return false }

        let client = (sender as? IMKTextInput) ?? self.client()
        if event.modifierFlags.contains(.command) {
            flushPendingPunct(to: client)
            if sessionId != 0 {
                hime_set_context_char(sessionId, 0)
            }
            return false
        }

        // Control shortcuts (e.g. Moran Shuangpin Ctrl+L/O/T/-/=/I/./U/S/Q/X/K/Shift+G):
        // forward to Rust first. When idle (or on non-Shuangpin schemes), Rust returns
        // handled=false and we fall through cleanly so host/terminal Ctrl chords keep working.
        if event.modifierFlags.contains(.control) {
            if let keyCode = mappedControlKeyCode(for: event) {
                var mods = UInt32(HIME_MOD_CTRL)
                if event.modifierFlags.contains(.shift) {
                    mods |= UInt32(HIME_MOD_SHIFT)
                }
                if sendKey(keyCode, modifiers: mods, to: client) {
                    PreferencesModel.shared.refreshFromEngine()
                    return true
                }
            }
            flushPendingPunct(to: client)
            if sessionId != 0 {
                hime_set_context_char(sessionId, 0)
            }
            return false
        }

        if event.modifierFlags.contains(.capsLock) {
            // 全大写键入 (the switch's long-press state): Caps Lock is held
            // on inside Hime, so every key belongs to the host, which inserts
            // the uppercase characters itself. Folding letters to lowercase
            // into the engine here is what made uppercase untypeable while the
            // light was on.
            flushPendingPunct(to: client)
            if sessionId != 0 {
                if let scalar = event.characters?.unicodeScalars.first?.value,
                   (32...126).contains(scalar) {
                    hime_set_context_char(sessionId, scalar)
                } else {
                    hime_set_context_char(sessionId, 0)
                }
            }
            return false
        }
        // Tab / Shift+Tab: syllable cursor jump while composing in 双拼; passes through when idle.
        if event.keyCode == 48 {
            let mods: UInt32 = event.modifierFlags.contains(.shift) ? UInt32(HIME_MOD_SHIFT) : 0
            return sendKey(UInt32(HIME_KEY_TAB), modifiers: mods, to: client)
        }
        if event.modifierFlags.contains(.shift), isLetterKey(event) {
            // Shift + letter: forwards the uppercase ASCII code plus MOD_SHIFT.
            // Idle 形码/全拼 pass through (or prefix a space when auto_space
            // follows CJK) and track last_char for 英文/数字后英文标点;
            // mid-composition 形码/全拼 top-commit the focused candidate +
            // capital; 双拼 uses it for S/U/N commands, English mixed input,
            // and optional shorthands (or top-commits when English is off).
            guard let final = event.characters?.unicodeScalars.first?.value,
                  (65...90).contains(final)
            else {
                flushPendingPunct(to: client)
                if sessionId != 0 {
                    hime_set_context_char(sessionId, 0)
                }
                return false
            }
            syncContextChar(from: client)
            return sendKey(final, modifiers: UInt32(HIME_MOD_SHIFT), to: client)
        }

        guard let keyCode = mappedKeyCode(for: event) else {
            flushPendingPunct(to: client)
            if sessionId != 0 {
                hime_set_context_char(sessionId, 0)
            }
            return false
        }
        syncContextChar(from: client)
        return sendKey(keyCode, to: client)
    }

    /// Route B Switchless key handler: every ordinary key passes cleanly to the
    /// host as pure ASCII (`return false`) while silently updating the Rust
    /// Shadow Buffer and floating live preview strip.
    private func handleSwitchlessEvent(_ event: NSEvent, client sender: Any?) -> Bool {
        let coord = SwitchlessCoordinator.shared
        let client = (sender as? IMKTextInput) ?? self.client()

        // Never capture Shadow Buffer or show preview inside Secure Input fields
        // (password prompts, sudo in Terminal, Keychain dialogs).
        if IsSecureEventInputEnabled() {
            coord.resetDraftForTarget(self, keepRevert: false)
            return false
        }

        if event.keyCode == capsLockKeyCode {
            let shift = event.modifierFlags.contains(.shift)
            let wantsCaps = (coord.settings.triggerKey == .capsLock)
                || (coord.settings.forceAiKey == .shiftCapsLock && shift)
            if wantsCaps {
                if event.type == .flagsChanged || event.type == .keyDown {
                    coord.noteCapsLockEvent()
                    if !coord.isTapRunning {
                        coord.handleFallbackCapsLock(
                            alphaShift: event.modifierFlags.contains(.capsLock),
                            shiftHeld: shift
                        )
                    } else {
                        coord.ensureCapsLockLedOff()
                    }
                }
                return true
            }
            return false
        }
        guard event.type == .keyDown else { return false }

        // Interactive overlay key handling (5-tab Action Hub & overlays) when
        // CGEventTap is not active.
        if SwitchlessPreviewWindow.shared.isInteractiveOverlayOpen {
            if event.keyCode == 53 {
                coord.dismissOrCancel()
                return true
            }
            let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
            if mods.isEmpty {
                if event.keyCode == 126 {
                    coord.handleHotkeyAction(.navigateUp)
                    return true
                }
                if event.keyCode == 125 {
                    coord.handleHotkeyAction(.navigateDown)
                    return true
                }
                if event.keyCode == 36 {
                    coord.handleHotkeyAction(.confirmSelection)
                    return true
                }
                let limit = SwitchlessPreviewWindow.shared.activeOverlayDigitLimit
                if limit > 0, let ch = event.characters?.first,
                   let num = Int(String(ch)), (1...limit).contains(num) {
                    coord.handleHotkeyAction(.menuSelect(num))
                    return true
                }
            }
        }

        if coord.isBusy && event.keyCode == 53 {
            coord.dismissOrCancel()
            return true
        }

        // Non-CGEventTap fallback hotkeys (so Switchless works out-of-the-box even
        // before Accessibility permission is granted!)
        if !coord.isTapRunning {
            let opt = event.modifierFlags.contains(.option)
            let ctrl = event.modifierFlags.contains(.control)
            let cmd = event.modifierFlags.contains(.command)
            let shift = event.modifierFlags.contains(.shift)

            if opt && !ctrl && !cmd && !shift,
               SwitchlessPreviewWindow.shared.currentCandidatesCount > 1,
               let raw = event.charactersIgnoringModifiers?.unicodeScalars.first?.value,
               (49...57).contains(raw) {
                coord.pickCandidate(index: Int(raw - 49))
                return true
            }
            if event.keyCode == 36 && opt && !ctrl && !cmd {
                if coord.settings.triggerKey == .optionReturn {
                    coord.handleHotkeyAction(shift ? .forceAiConvert : .smartConvert)
                    return true
                } else if coord.settings.forceAiKey == .optionReturn && !shift {
                    coord.handleHotkeyAction(.forceAiConvert)
                    return true
                }
            }
            if event.keyCode == 49 && ctrl && !opt && !cmd && coord.settings.triggerKey == .ctrlSpace {
                coord.handleHotkeyAction(shift ? .forceAiConvert : .smartConvert)
                return true
            }
            if event.keyCode == 36 && ctrl && !opt && !cmd && !shift && coord.settings.forceAiKey == .ctrlReturn {
                coord.handleHotkeyAction(.forceAiConvert)
                return true
            }
        }

        // Command / Control / Option chords reset the Shadow Buffer and pass through.
        if event.modifierFlags.contains(.command)
            || event.modifierFlags.contains(.control)
            || event.modifierFlags.contains(.option) {
            coord.resetDraftForTarget(self, keepRevert: true)
            return false
        }

        // Map exact key for Rust Shadow Buffer while ALWAYS returning false so
        // the host receives unmodified ASCII and zero Marked Text.
        let (keyCode, mods): (UInt32?, UInt32) = {
            switch event.keyCode {
            case 36: return (UInt32(HIME_KEY_ENTER), 0)
            case 48: return (UInt32(HIME_KEY_TAB), 0)
            case 49: return (UInt32(HIME_KEY_SPACE), 0)
            case 51: return (UInt32(HIME_KEY_BACKSPACE), 0)
            case 53: return (UInt32(HIME_KEY_ESCAPE), 0)
            case 123: return (UInt32(HIME_KEY_ARROW_LEFT), 0)
            case 124: return (UInt32(HIME_KEY_ARROW_RIGHT), 0)
            case 125: return (UInt32(HIME_KEY_ARROW_DOWN), 0)
            case 126: return (UInt32(HIME_KEY_ARROW_UP), 0)
            default: break
            }
            if let scalar = event.characters?.unicodeScalars.first?.value, (32...126).contains(scalar) {
                let m: UInt32 = event.modifierFlags.contains(.shift) ? UInt32(HIME_MOD_SHIFT) : 0
                return (scalar, m)
            }
            return (nil, 0)
        }()

        if let keyCode, sessionId != 0,
           let jsonPtr = hime_process_key(sessionId, keyCode, mods) {
            defer { hime_free_string(jsonPtr) }
            if let resp = parseResponse(String(cString: jsonPtr)) {
                let anchor = client.flatMap { caretRect(from: $0) }
                coord.handleEnginePreview(resp.switchless, caret: anchor)
            }
        } else {
            coord.resetDraftForTarget(self, keepRevert: true)
        }
        return false
    }

    // MARK: - Rendering

    private func render(_ response: EngineResponse, to client: IMKTextInput?) {
        // Leave idle passthrough keys completely alone so hosts without
        // marked text receive no redundant `setMarkedText("")` calls.
        guard response.handled
            || response.commitText != nil
            || !response.preedit.isEmpty
            || !response.codeLine.isEmpty
        else { return }
        let notFound = NSRange(location: NSNotFound, length: NSNotFound)
        guard let client else { return }

        if let commit = response.commitText, !commit.isEmpty {
            // A correction replaces the ASCII punctuation the previous press
            // released to the host (SPEC §3.1); everything else inserts at
            // the caret. The replaced range must read exactly that text, so
            // a click or edit in between leaves both characters alone.
            if let replaced = response.replaceText, !replaced.isEmpty,
               let range = replacementRange(for: replaced, in: client) {
                client.insertText(commit, replacementRange: range)
            } else {
                client.insertText(commit, replacementRange: notFound)
            }
        }
        if response.codeInWindow {
            // Non-embedded preedit: the code lives in the candidate window.
            // A one-space marked range keeps the host reporting a caret for
            // placing that window; the composition itself stays in Rust.
            if response.preedit.isEmpty {
                client.setMarkedText("", selectionRange: NSRange(location: 0, length: 0),
                                     replacementRange: notFound)
            } else {
                client.setMarkedText(" ", selectionRange: NSRange(location: 0, length: 1),
                                     replacementRange: notFound)
            }
        } else {
            // The display line may be the focused candidate's word-separated
            // split; the raw encoding remains the engine's own state.
            let display = response.codeLine.isEmpty ? response.preedit : response.codeLine
            client.setMarkedText(display,
                                 selectionRange: NSRange(location: display.utf16.count, length: 0),
                                 replacementRange: notFound)
        }

        let showsCode = response.codeInWindow && !response.codeLine.isEmpty
        guard !response.candidates.isEmpty || showsCode else {
            HimeCandidatesWindow.shared.hide()
            return
        }
        HimeCandidatesWindow.shared.show(
            response,
            caret: caretRect(from: client),
            vertical: PreferencesModel.shared.verticalCandidates,
            fontSize: CGFloat(PreferencesModel.shared.candidateFontSize),
            delegate: self
        )
    }

    /// The host range just before the caret when it holds exactly `text`,
    /// for the correction that overwrites what the previous press inserted.
    /// Nil when the client reports no caret or the range reads something
    /// else: the correction is then inserted at the caret, which keeps the
    /// engine's correction from deleting text the user moved to.
    private func replacementRange(for text: String, in client: IMKTextInput) -> NSRange? {
        let caret = client.selectedRange()
        guard caret.location != NSNotFound, caret.length == 0 else { return nil }
        let length = text.utf16.count
        guard caret.location >= length else { return nil }
        let range = NSRange(location: caret.location - length, length: length)
        guard let actual = client.attributedSubstring(from: range)?.string, actual == text
        else { return nil }
        return range
    }

    /// The line rectangle that anchors the candidate panel, in global screen
    /// coordinates. `attributes(forCharacterIndex:lineHeightRectangle:)` is
    /// the IMKit API meant for candidate placement: the index is relative to
    /// the inline session, so 0 is the start of the composition. Unlike the
    /// end-of-range `firstRect` call, browsers answer it with a usable screen
    /// rect, and the line start stays put while the encoding grows, so the
    /// panel does not slide with every keystroke.
    ///
    /// The rect's origin is the line's lower-left edge. Clients that cannot
    /// provide it fall back to `firstRect`; rects outside the plausible range
    /// are rejected so a host's uninitialised answer cannot park the panel in
    /// a corner.
    private func caretRect(from client: IMKTextInput) -> NSRect? {
        var lineRect = NSRect.zero
        _ = client.attributes(forCharacterIndex: 0, lineHeightRectangle: &lineRect)
        if Self.isUsableCaretRect(lineRect) {
            return lineRect
        }

        let marked = client.markedRange()
        if marked.location != NSNotFound {
            let end = NSRange(location: marked.location + marked.length, length: 0)
            let rect = client.firstRect(forCharacterRange: end, actualRange: nil)
            if Self.isUsableCaretRect(rect) { return rect }
            let head = client.firstRect(forCharacterRange: marked, actualRange: nil)
            if Self.isUsableCaretRect(head) { return head }
        }
        let selection = client.selectedRange()
        if selection.location != NSNotFound {
            let rect = client.firstRect(forCharacterRange: selection, actualRange: nil)
            if Self.isUsableCaretRect(rect) { return rect }
        }
        return nil
    }

    /// A line-height rectangle has at least a point of height and finite,
    /// screen-scale coordinates. Chromium has returned uninitialised structs
    /// from `firstRectForCharacterRange:` (a near-zero width with a huge or
    /// negative height); those must not reach the placement code.
    private static func isUsableCaretRect(_ rect: NSRect) -> Bool {
        rect != .zero
            && rect.origin.x.isFinite && rect.origin.y.isFinite
            && rect.size.width.isFinite && rect.size.height.isFinite
            && rect.size.height >= 1
            && abs(rect.origin.x) < 100_000
            && abs(rect.origin.y) < 100_000
    }

    // MARK: - Input menu

    /// Commands shown in the text input menu, in the section headed by the
    /// app's name group that the text input menu exposes.
    override func menu() -> NSMenu! {
        // Text input menu selections never follow the AppKit target/action
        // rule (`NSMenuItem.target` is ignored). IMK invokes the action
        // selector on the active controller instance: `showPreferences:` is
        // special-cased, any other selector reaches the controller through
        // `doCommandBySelector:commandDictionary:`, so it must be
        // implemented here for the item to do anything.
        let item = NSMenuItem(title: "Hime 首选项…",
                              action: #selector(showPreferences(_:)),
                              keyEquivalent: "")
        let switchlessToggle = NSMenuItem(
            title: SwitchlessCoordinator.shared.isEnabled ? "免切换输入 ✓" : "开启免切换输入",
            action: #selector(toggleSwitchlessMode(_:)),
            keyEquivalent: ""
        )
        let switchlessSettings = NSMenuItem(
            title: "免切换与 BYOK 设置…",
            action: #selector(openSwitchlessSettings(_:)),
            keyEquivalent: ""
        )
        let voiceToggleItem = NSMenuItem(title: VoiceCoordinator.shared.liveStatus.menuTitle,
                                         action: #selector(toggleVoiceInput(_:)),
                                         keyEquivalent: "")
        let voiceStudioItem = NSMenuItem(title: "语音输入设置…",
                                         action: #selector(openVoiceStudio(_:)),
                                         keyEquivalent: "")
        let datchItem = NSMenuItem(title: "打开嗨跟打器",
                                   action: #selector(openPractice(_:)),
                                   keyEquivalent: "")
        let menu = NSMenu(title: "Hime")
        menu.addItem(item)
        menu.addItem(switchlessToggle)
        menu.addItem(switchlessSettings)
        menu.addItem(NSMenuItem.separator())
        menu.addItem(voiceToggleItem)
        menu.addItem(voiceStudioItem)
        if PreferencesModel.shared.hasMissingModels {
            let modelItem = NSMenuItem(title: "下载 / 导入整句模型…",
                                       action: #selector(openModelManager(_:)),
                                       keyEquivalent: "")
            menu.addItem(modelItem)
        }
        menu.addItem(datchItem)
        return menu
    }

    /// Overrides the default nib-loading implementation, which has nothing
    /// to load in this app.
    override func showPreferences(_ sender: Any?) {
        PreferencesWindowController.shared.showPreferences(sender)
    }

    /// Starts or stops local voice dictation from the status bar input menu.
    @objc func toggleVoiceInput(_ sender: Any?) {
        VoiceCoordinator.shared.toggleDictationFromMenu()
    }

    @objc func toggleSwitchlessMode(_ sender: Any?) {
        let next = !SwitchlessCoordinator.shared.isEnabled
        if next {
            endComposition(client())
        }
        SwitchlessCoordinator.shared.setEnabled(next)
        if next {
            HimeCandidatesWindow.shared.hide()
        } else {
            SwitchlessPreviewWindow.shared.hide()
        }
    }

    @objc func openSwitchlessSettings(_ sender: Any?) {
        PreferencesWindowController.shared.showPreferences(sender, section: .switchless)
    }

    /// Opens the Voice Studio configuration, model, vocabulary, and history window.
    @objc func openVoiceStudio(_ sender: Any?) {
        VoiceStudioWindowController.shared.showWindow(sender)
    }

    /// Opens Preferences directly to 高级 → 模型 for online download or offline
    /// import when whole-sentence models are missing.
    @objc func openModelManager(_ sender: Any?) {
        PreferencesWindowController.shared.showPreferences(sender, section: .model)
    }

    /// Opens the bundled 跟打 app (SPEC_MACOS §6). `sender` is IMK's info
    /// dictionary, not the menu item.
    @objc func openPractice(_ sender: Any?) {
        PracticeLauncher.open()
    }

    // MARK: - Candidate panel

    /// A click in the panel is a mouse selection, not a key event: replay it
    /// to the engine as the matching digit so the Rust session stays the only
    /// owner of the composition.
    func candidatePanelDidSelect(_ index: Int) {
        guard index >= 0, index < digitKeyCode.count else { return }
        sendKey(digitKeyCode[index], to: client())
    }

    /// The page control replays the engine's paging keys.
    func candidatePanelDidPage(_ direction: Int) {
        let key = direction < 0 ? pageUpKeyCode : pageDownKeyCode
        sendKey(key, to: client())
    }

    /// The panel polls this while visible so it follows scrolling, window
    /// moves and focus changes between keystrokes. Nil = no known caret.
    func candidatePanelCaret() -> NSRect? {
        guard let client = client() else { return nil }
        return caretRect(from: client)
    }
}
