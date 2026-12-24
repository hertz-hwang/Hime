// Hime macOS Switchless mode — end-to-end coordinator connecting
// HimeInputController (IMK), SwitchlessHotkeyMonitor, SwitchlessByokClient,
// SwitchlessPreviewWindow, and Rust `hime_switchless_dispatch`.
//
// Zero typing state is stored here; Rust owns the Shadow Buffer, routing,
// masking, and Revert snapshots. This coordinator only orchestrates host
// text probes, 3-tier in-place replacement, and async URLSession I/O.

import ApplicationServices
import Cocoa
import InputMethodKit

protocol HimeSwitchlessTarget: AnyObject {
    var switchlessSessionId: UInt64 { get }
    func switchlessClient() -> IMKTextInput?
    func switchlessCaretRect() -> NSRect?
}

final class SwitchlessCoordinator: ObservableObject {
    static let shared = SwitchlessCoordinator()

    @Published private(set) var settings = SwitchlessSettings()
    @Published private(set) var languages: [SwitchlessLanguageSpec] = []
    @Published private(set) var presets: [SwitchlessByokPreset] = []
    @Published private(set) var chatUrlPreview: String = ""
    @Published private(set) var modelsUrlPreview: String = ""
    @Published private(set) var settingsPath: String = ""
    @Published private(set) var accessibilityTrusted: Bool = false
    @Published private(set) var switchlessModeRegistered: Bool = false
    @Published private(set) var isBusy: Bool = false

    weak var activeTarget: HimeSwitchlessTarget?

    private let hotkeyMonitor = SwitchlessHotkeyMonitor()
    private let byokClient = SwitchlessByokClient()
    private var inFlightSessionId: UInt64 = 0
    private var inFlightRequestId: UInt64 = 0
    private var wakeObserver: NSObjectProtocol?
    private var started = false
    private var lastCapsLockEventAt: Date = .distantPast
    private var lastHimeInputSourceID: String?
    private var suppressInputModeSyncUntil: Date = .distantPast
    private var didAutoEnableSwitchlessMode = false
    private var quickPunctuation: [String] = ["，", "。", "？", "！", "：", "；", "、", "——", "……", "「」", "《》", "“”"]
    private var quickEmojis: [String] = ["😂", "👍", "🙏", "❤️", "🎉", "🤔", "😅", "🔥", "✨", "👏", "👌", "😭"]

    var isEnabled: Bool { settings.enabled }
    var isTapRunning: Bool { hotkeyMonitor.isTapRunning }
    var isInCapsLockBounceWindow: Bool {
        settings.enabled
            && (settings.triggerKey == .capsLock || settings.forceAiKey == .shiftCapsLock)
            && Date().timeIntervalSince(lastCapsLockEventAt) < 0.45
    }

    private init() {
        reloadFromEngine()
        wireCallbacks()
    }

    func start() {
        guard !started else {
            refreshPermissionsAndTap()
            return
        }
        started = true
        reloadFromEngine()
        refreshPermissionsAndTap()

        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            self.byokClient.resetSession()
            self.refreshPermissionsAndTap()
        }
    }

    func shutdown() {
        byokClient.cancel()
        hotkeyMonitor.stop()
        SwitchlessPreviewWindow.shared.hide()
        if let obs = wakeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
            wakeObserver = nil
        }
    }

    func refreshPermissionsAndTap() {
        let trusted = VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false)
        DispatchQueue.main.async {
            self.accessibilityTrusted = trusted
            self.switchlessModeRegistered = SwitchlessInputSourceHelper.isSwitchlessModeRegistered()
            if self.settings.enabled,
               SwitchlessInputSourceHelper.currentInputSourceID() == SwitchlessInputSourceHelper.hansModeID,
               self.switchlessModeRegistered {
                self.syncTISModeForUserToggle(enabled: true)
            }
        }
        hotkeyMonitor.updateSettings(settings)
        if settings.enabled {
            hotkeyMonitor.ensureTapEnabled()
        }
    }

    func requestAccessibilityPermission() {
        let trusted = VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: true)
        DispatchQueue.main.async {
            self.accessibilityTrusted = trusted
        }
        if trusted && settings.enabled {
            hotkeyMonitor.start()
        }
    }

    func reloadFromEngine() {
        guard let resp = SwitchlessFFI.getSettings(), resp.ok, let loaded = resp.settings else {
            return
        }
        applySettingsResponse(resp, fallback: loaded)
    }

    func updateSettings(_ mutate: (inout SwitchlessSettings) -> Void) {
        let wasEnabled = settings.enabled
        var next = settings
        mutate(&next)
        guard let resp = SwitchlessFFI.setSettings(next), resp.ok else { return }
        applySettingsResponse(resp, fallback: next)
        let resolvedEnabled = resp.settings?.enabled ?? next.enabled
        if resolvedEnabled != wasEnabled {
            if !resolvedEnabled {
                cancelInFlight()
                SwitchlessPreviewWindow.shared.hide()
            }
            syncTISModeForUserToggle(enabled: resolvedEnabled)
        }
    }

    func setEnabled(_ enabled: Bool) {
        guard let resp = SwitchlessFFI.setEnabled(enabled), resp.ok else { return }
        var next = settings
        next.enabled = enabled
        applySettingsResponse(resp, fallback: next)
        if !enabled {
            cancelInFlight()
            SwitchlessPreviewWindow.shared.hide()
        }
        syncTISModeForUserToggle(enabled: enabled)
    }

    /// Synchronizes macOS TIS input mode (`Hime.Switchless` vs `Hime.Hans`) when
    /// the user toggles Switchless in Preferences or the Hime menu.
    private func syncTISModeForUserToggle(enabled: Bool) {
        let work = {
            self.suppressInputModeSyncUntil = Date().addingTimeInterval(0.45)
            if enabled {
                let wasAlreadyEnabled = SwitchlessInputSourceHelper.isSwitchlessModeEnabled()
                if SwitchlessInputSourceHelper.enableAndSelectSwitchlessMode() {
                    if !wasAlreadyEnabled {
                        self.didAutoEnableSwitchlessMode = true
                    }
                    self.lastHimeInputSourceID = SwitchlessInputSourceHelper.switchlessModeID
                }
            } else {
                // Only auto-disable `.Switchless` if Hime enabled it on demand AND
                // another ASCII-capable source (like ABC) exists; if the user added
                // `.Switchless` under English to replace ABC, keep it enabled.
                let shouldDisable = self.didAutoEnableSwitchlessMode
                self.didAutoEnableSwitchlessMode = false
                if SwitchlessInputSourceHelper.selectHansMode(disableSwitchless: shouldDisable) {
                    self.lastHimeInputSourceID = SwitchlessInputSourceHelper.hansModeID
                }
            }
            self.switchlessModeRegistered = SwitchlessInputSourceHelper.isSwitchlessModeRegistered()
        }
        if Thread.isMainThread {
            work()
        } else {
            DispatchQueue.main.async(execute: work)
        }
    }

    /// Synchronizes Switchless state when the user selects `Hime.Switchless` or
    /// `Hime.Hans` from the macOS Input Menu (or on session activation).
    func syncFromInputMode(_ modeId: String) {
        if isInCapsLockBounceWindow,
           modeId == SwitchlessInputSourceHelper.hansModeID,
           lastHimeInputSourceID == SwitchlessInputSourceHelper.switchlessModeID {
            // macOS attempted a Caps Lock switch from English `.Switchless` into `.Hans`;
            // bounce back to `.Switchless` instead of turning Switchless off.
            suppressInputModeSyncUntil = Date().addingTimeInterval(0.45)
            _ = SwitchlessInputSourceHelper.selectInputSource(id: SwitchlessInputSourceHelper.switchlessModeID)
            return
        }

        if modeId == SwitchlessInputSourceHelper.bundleID
            || modeId.hasPrefix(SwitchlessInputSourceHelper.bundleID + ".") {
            lastHimeInputSourceID = modeId
        }
        guard Date() >= suppressInputModeSyncUntil else { return }

        if modeId == SwitchlessInputSourceHelper.switchlessModeID {
            if !settings.enabled {
                applyModeSyncFromTIS(enabled: true)
            }
        } else if modeId == SwitchlessInputSourceHelper.hansModeID {
            guard settings.enabled else { return }
            if SwitchlessInputSourceHelper.isSwitchlessModeEnabled() {
                // User explicitly chose `Hime.Hans` while `.Switchless` is active
                // in Input Sources: disable Switchless without removing `.Switchless`
                // from the Input Menu.
                applyModeSyncFromTIS(enabled: false)
            } else if SwitchlessInputSourceHelper.isSwitchlessModeRegistered() {
                // First activation after re-login registered `.Switchless` while
                // Switchless was already enabled: seamlessly upgrade the active mode.
                syncTISModeForUserToggle(enabled: true)
            }
        }
    }

    private func applyModeSyncFromTIS(enabled: Bool) {
        guard let resp = SwitchlessFFI.setEnabled(enabled), resp.ok else { return }
        var next = settings
        next.enabled = enabled
        applySettingsResponse(resp, fallback: next)
        if !enabled {
            cancelInFlight()
            SwitchlessPreviewWindow.shared.hide()
        }
    }

    private func applySettingsResponse(_ resp: SwitchlessSettingsResponse, fallback: SwitchlessSettings) {
        let resolved = resp.settings ?? fallback
        let langs = resp.languages ?? languages
        let pres = resp.presets ?? presets
        let puncts = resp.quickPunctuation ?? quickPunctuation
        let emojis = resp.quickEmojis ?? quickEmojis
        let chat = resp.chatUrl ?? ""
        let models = resp.modelsUrl ?? ""
        let path = resp.settingsPath ?? ""

        let assign = {
            self.settings = resolved
            self.languages = langs
            self.presets = pres
            self.quickPunctuation = puncts
            self.quickEmojis = emojis
            self.chatUrlPreview = chat
            self.modelsUrlPreview = models
            self.settingsPath = path
            self.accessibilityTrusted = VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false)
            self.switchlessModeRegistered = SwitchlessInputSourceHelper.isSwitchlessModeRegistered()
            SwitchlessPreviewWindow.shared.updateTriggerLabel(resolved.triggerKey.shortLabel)
            self.hotkeyMonitor.updateSettings(resolved)
            if resolved.enabled {
                HimeCandidatesWindow.shared.hide()
            } else {
                SwitchlessPreviewWindow.shared.hide()
            }
        }
        if Thread.isMainThread {
            assign()
        } else {
            DispatchQueue.main.async(execute: assign)
        }
    }

    private func wireCallbacks() {
        hotkeyMonitor.isInteractiveOverlayOpen = { SwitchlessPreviewWindow.shared.isInteractiveOverlayOpen }
        hotkeyMonitor.activeOverlayDigitLimit = { SwitchlessPreviewWindow.shared.activeOverlayDigitLimit }
        hotkeyMonitor.isBusyConverting = { [weak self] in self?.isBusy == true }
        hotkeyMonitor.hasPreviewCandidates = { SwitchlessPreviewWindow.shared.currentCandidatesCount > 1 }
        hotkeyMonitor.onAction = { [weak self] action in
            self?.handleHotkeyAction(action)
        }
        hotkeyMonitor.onCapsLockObserved = { [weak self] in
            self?.noteCapsLockEvent()
        }

        let win = SwitchlessPreviewWindow.shared
        win.onConvertClick = { [weak self] in self?.triggerConvert(forceAi: false) }
        win.onForceAiClick = { [weak self] in self?.triggerConvert(forceAi: true) }
        win.onPolishClick = { [weak self] in self?.triggerPolish() }
        win.onExplainClick = { [weak self] in self?.triggerExplain() }
        win.onOpenPunctuationClick = { [weak self] in self?.openPunctuationPicker() }
        win.onOpenEmojiClick = { [weak self] in self?.openEmojiPicker() }
        win.onRevertClick = { [weak self] in self?.triggerRevert() }
        win.onCancelClick = { [weak self] in self?.dismissOrCancel() }
        win.onPickCandidate = { [weak self] idx in self?.pickCandidate(index: idx) }
        win.onPickPolishOption = { [weak self] idx in self?.pickPolishOption(index: idx) }
        win.onInsertQuickText = { [weak self] txt in self?.insertQuickText(txt) }
        win.onCopyText = { [weak self] txt in
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(txt, forType: .string)
            SwitchlessPreviewWindow.shared.showNotice(
                "已复制解释内容",
                isError: false,
                duration: 1.5,
                caret: self?.activeTarget?.switchlessCaretRect()
            )
        }
        win.onOpenSystemEmoji = {
            SwitchlessPreviewWindow.shared.hide()
            DispatchQueue.main.async {
                NSApp.orderFrontCharacterPalette(nil)
            }
        }
    }

    // MARK: - Key / Live Preview Lifecycle

    func handleEnginePreview(_ preview: SwitchlessPreview?, caret: NSRect?) {
        guard settings.enabled else { return }
        guard !isBusy else { return }
        if SwitchlessPreviewWindow.shared.isInteractiveOverlayOpen {
            SwitchlessPreviewWindow.shared.hide()
        }
        guard let preview else {
            SwitchlessPreviewWindow.shared.hide()
            return
        }
        if preview.active {
            SwitchlessPreviewWindow.shared.showPreview(preview, caret: caret)
        } else {
            SwitchlessPreviewWindow.shared.hide()
        }
    }

    func resetDraftForTarget(_ target: HimeSwitchlessTarget, keepRevert: Bool = true) {
        if target.switchlessSessionId != 0 {
            _ = SwitchlessFFI.reset(sessionId: target.switchlessSessionId, keepRevert: keepRevert)
        }
        if activeTarget === target {
            SwitchlessPreviewWindow.shared.hide()
        }
    }

    func noteCapsLockEvent() {
        lastCapsLockEventAt = Date()
        if Thread.isMainThread,
           let id = SwitchlessInputSourceHelper.currentInputSourceID(),
           id == SwitchlessInputSourceHelper.bundleID || id.hasPrefix(SwitchlessInputSourceHelper.bundleID + ".") {
            lastHimeInputSourceID = id
        }
    }

    func ensureCapsLockLedOff() {
        hotkeyMonitor.ensureCapsLockLedOff()
    }

    /// Called from `HimeInputController.deactivateServer(_:)`.
    /// Returns `true` when deactivation occurred right after a Switchless Caps Lock
    /// press (e.g. before logout/re-login when macOS TIS still treats `.Hans` as
    /// ABC-switch-capable), preserving the Shadow Buffer and bouncing TIS back to Hime.
    func handleDeactivate(for target: HimeSwitchlessTarget) -> Bool {
        if isInCapsLockBounceWindow {
            let restoreID = lastHimeInputSourceID ?? (
                SwitchlessInputSourceHelper.isSwitchlessModeRegistered()
                    ? SwitchlessInputSourceHelper.switchlessModeID
                    : SwitchlessInputSourceHelper.hansModeID
            )
            let bounceBack = { [weak self] in
                guard let self, self.settings.enabled else { return }
                if SwitchlessInputSourceHelper.currentInputSourceID() != restoreID {
                    self.suppressInputModeSyncUntil = Date().addingTimeInterval(0.45)
                    _ = SwitchlessInputSourceHelper.selectInputSource(id: restoreID)
                }
            }
            DispatchQueue.main.async(execute: bounceBack)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.04, execute: bounceBack)
            return true
        }

        resetDraftForTarget(target, keepRevert: false)
        if activeTarget === target {
            activeTarget = nil
        }
        return false
    }

    /// Fallback entry called from `HimeInputController` when Accessibility
    /// permission is not granted (so `CGEventTap` isn't intercepting Caps Lock).
    @discardableResult
    func handleFallbackCapsLock(alphaShift: Bool, shiftHeld: Bool) -> Bool {
        guard settings.enabled, !hotkeyMonitor.isTapRunning else {
            return false
        }
        return hotkeyMonitor.handleCapsLockTrigger(alphaShift: alphaShift, shift: shiftHeld)
    }

    func handleHotkeyAction(_ action: SwitchlessHotkeyAction) {
        switch action {
        case .smartConvert:
            triggerConvert(forceAi: false)
        case .forceAiConvert:
            triggerConvert(forceAi: true)
        case .openActionMenu:
            openActionMenu()
        case .menuSelect(let num):
            let mode = SwitchlessPreviewWindow.shared.currentMode
            switch mode {
            case .actionMenu:
                switch num {
                case 1:
                    SwitchlessPreviewWindow.shared.hide()
                    triggerConvert(forceAi: true)
                case 2:
                    SwitchlessPreviewWindow.shared.hide()
                    triggerPolish()
                case 3:
                    SwitchlessPreviewWindow.shared.hide()
                    triggerExplain()
                case 4:
                    openPunctuationPicker()
                case 5:
                    openEmojiPicker()
                case 6:
                    SwitchlessPreviewWindow.shared.hide()
                    triggerRevert()
                default: break
                }
            case .polishOptions:
                pickPolishOption(index: num - 1)
            case .punctuationPicker(let items):
                let idx = num - 1
                if idx >= 0 && idx < items.count {
                    insertQuickText(items[idx])
                }
            case .emojiPicker(let items):
                let idx = num - 1
                if idx >= 0 && idx < items.count {
                    insertQuickText(items[idx])
                }
            default:
                break
            }
        case .dismissOrCancel:
            dismissOrCancel()
        case .pickCandidate(let index):
            pickCandidate(index: index)
        }
    }

    func openActionMenu() {
        guard settings.enabled, let target = activeTarget else { return }
        let preview = SwitchlessFFI.preview(sessionId: target.switchlessSessionId) ?? .empty
        let hasSelection = probeHostText(target: target).selectedText?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .isEmpty == false
        SwitchlessPreviewWindow.shared.showActionMenu(
            canRevert: preview.canRevert,
            schemeLabel: preview.schemeLabel,
            hasDraft: !preview.rawDraft.isEmpty || hasSelection,
            caret: target.switchlessCaretRect()
        )
    }

    func dismissOrCancel() {
        if isBusy {
            cancelInFlight()
            SwitchlessPreviewWindow.shared.showNotice("已取消", isError: false, duration: 1.4, caret: activeTarget?.switchlessCaretRect())
        } else {
            SwitchlessPreviewWindow.shared.hide()
        }
    }

    private func cancelInFlight() {
        byokClient.cancel()
        if inFlightSessionId != 0 {
            SwitchlessFFI.cancelRemote(sessionId: inFlightSessionId, requestId: inFlightRequestId)
        }
        inFlightSessionId = 0
        inFlightRequestId = 0
        DispatchQueue.main.async {
            self.isBusy = false
        }
    }

    func openPunctuationPicker() {
        guard settings.enabled else { return }
        SwitchlessPreviewWindow.shared.showPunctuationPicker(
            quickPunctuation,
            caret: activeTarget?.switchlessCaretRect()
        )
    }

    func openEmojiPicker() {
        guard settings.enabled else { return }
        SwitchlessPreviewWindow.shared.showEmojiPicker(
            quickEmojis,
            caret: activeTarget?.switchlessCaretRect()
        )
    }

    func insertQuickText(_ text: String) {
        SwitchlessPreviewWindow.shared.hide()
        guard !text.isEmpty else { return }
        if let target = activeTarget, let client = target.switchlessClient() {
            let notFound = NSRange(location: NSNotFound, length: NSNotFound)
            client.insertText(text, replacementRange: notFound)
        } else {
            VoiceCoordinator.shared.paster.insertText(
                text,
                copyOnly: false,
                restoreClipboard: true,
                watchCorrections: false
            )
        }
    }

    private func frontmostAppInfo() -> (name: String?, bundleId: String?) {
        guard let app = NSWorkspace.shared.frontmostApplication,
              app.bundleIdentifier != SwitchlessInputSourceHelper.bundleID
        else { return (nil, nil) }
        return (app.localizedName, app.bundleIdentifier)
    }

    // MARK: - Convert / Polish / Explain / Pick Candidate / Revert

    func pickCandidate(index: Int) {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        guard let resp = SwitchlessFFI.pickCandidate(sessionId: target.switchlessSessionId, index: index),
              resp.ok,
              let applied = resp.applied
        else { return }

        let replaced = replaceInPlace(
            target: target,
            expectedOriginal: applied.expectedOriginal,
            replaceUtf16Len: applied.replaceUtf16Len,
            replacement: applied.commitText,
            fromSelection: applied.fromSelection
        )
        if !replaced {
            SwitchlessPreviewWindow.shared.showNotice(
                "选区已变化，已取消替换",
                isError: false,
                duration: 1.8,
                caret: target.switchlessCaretRect()
            )
            return
        }
        SwitchlessPreviewWindow.shared.hide()
    }

    func pickPolishOption(index: Int) {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        guard let resp = SwitchlessFFI.pickPolishOption(sessionId: target.switchlessSessionId, index: index),
              resp.ok,
              let applied = resp.applied
        else {
            SwitchlessPreviewWindow.shared.hide()
            return
        }

        let replaced = replaceInPlace(
            target: target,
            expectedOriginal: applied.expectedOriginal,
            replaceUtf16Len: applied.replaceUtf16Len,
            replacement: applied.commitText,
            fromSelection: applied.fromSelection
        )
        if !replaced {
            SwitchlessPreviewWindow.shared.showNotice(
                "选区已变化，已取消替换",
                isError: false,
                duration: 1.8,
                caret: target.switchlessCaretRect()
            )
            return
        }
        SwitchlessPreviewWindow.shared.hide()
    }

    func triggerConvert(forceAi: Bool) {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let caret = target.switchlessCaretRect()
        let probe = probeHostText(target: target)
        let appInfo = frontmostAppInfo()

        guard let resp = SwitchlessFFI.prepareConvert(
            sessionId: target.switchlessSessionId,
            forceAi: forceAi,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore,
            appName: appInfo.name,
            bundleId: appInfo.bundleId
        ) else { return }

        guard resp.ok, let outcome = resp.outcome else {
            SwitchlessPreviewWindow.shared.showNotice(
                resp.error ?? "转换失败",
                isError: true,
                caret: caret
            )
            return
        }

        handlePrepareOutcome(outcome, target: target, caret: caret)
    }

    func triggerPolish() {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let caret = target.switchlessCaretRect()
        let probe = probeHostText(target: target)

        guard let resp = SwitchlessFFI.preparePolish(
            sessionId: target.switchlessSessionId,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore
        ) else { return }

        guard resp.ok, let outcome = resp.outcome else {
            SwitchlessPreviewWindow.shared.showNotice(
                resp.error ?? "润色失败",
                isError: true,
                caret: caret
            )
            return
        }

        handlePrepareOutcome(outcome, target: target, caret: caret)
    }

    func triggerExplain() {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let caret = target.switchlessCaretRect()
        let probe = probeHostText(target: target)
        let appInfo = frontmostAppInfo()

        guard let resp = SwitchlessFFI.prepareExplain(
            sessionId: target.switchlessSessionId,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore,
            appName: appInfo.name
        ) else { return }

        guard resp.ok, let outcome = resp.outcome else {
            SwitchlessPreviewWindow.shared.showNotice(
                resp.error ?? "解释失败",
                isError: true,
                caret: caret
            )
            return
        }

        handlePrepareOutcome(outcome, target: target, caret: caret)
    }

    func triggerRevert() {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let caret = target.switchlessCaretRect()
        guard let resp = SwitchlessFFI.revert(sessionId: target.switchlessSessionId),
              resp.ok,
              let rev = resp.reverted
        else {
            SwitchlessPreviewWindow.shared.showNotice("没有可撤销的转换记录", isError: false, duration: 1.6, caret: caret)
            return
        }

        replaceInPlace(
            target: target,
            expectedOriginal: rev.expectedCommitted,
            replaceUtf16Len: rev.replaceUtf16Len,
            replacement: rev.restoreText,
            fromSelection: false
        )
        if let preview = resp.preview, preview.active {
            SwitchlessPreviewWindow.shared.showPreview(preview, caret: caret)
        } else {
            SwitchlessPreviewWindow.shared.showNotice("已撤销还原原文", isError: false, duration: 1.6, caret: caret)
        }
    }

    private func handlePrepareOutcome(
        _ outcome: SwitchlessPrepareOutcome,
        target: HimeSwitchlessTarget,
        caret: NSRect?
    ) {
        switch outcome.mode {
        case "noop":
            if let reason = outcome.reason, !reason.isEmpty {
                SwitchlessPreviewWindow.shared.showNotice(reason, isError: false, duration: 1.6, caret: caret)
            } else {
                SwitchlessPreviewWindow.shared.hide()
            }

        case "local":
            guard let commit = outcome.commitText,
                  let expected = outcome.expectedOriginal,
                  let len = outcome.replaceUtf16Len
            else { return }
            let replaced = replaceInPlace(
                target: target,
                expectedOriginal: expected,
                replaceUtf16Len: len,
                replacement: commit,
                fromSelection: outcome.fromSelection ?? false
            )
            if !replaced {
                SwitchlessPreviewWindow.shared.showNotice(
                    "选区已变化，已取消替换",
                    isError: false,
                    duration: 1.8,
                    caret: caret
                )
            } else if let notice = outcome.notice, !notice.isEmpty {
                SwitchlessPreviewWindow.shared.showNotice(notice, isError: false, duration: 2.4, caret: caret)
            } else {
                SwitchlessPreviewWindow.shared.hide()
            }

        case "byok":
            guard let reqId = outcome.requestId, let http = outcome.http else { return }
            let action = outcome.action ?? .convert
            let sid = target.switchlessSessionId
            inFlightSessionId = sid
            inFlightRequestId = reqId
            DispatchQueue.main.async { self.isBusy = true }
            SwitchlessPreviewWindow.shared.showBusy(
                title: action.busyTitle,
                draft: outcome.expectedOriginal ?? "",
                caret: caret
            )

            byokClient.execute(plan: http) { [weak self, weak target] result in
                DispatchQueue.main.async {
                    guard let self else { return }
                    guard self.inFlightSessionId == sid && self.inFlightRequestId == reqId else {
                        return
                    }
                    self.inFlightSessionId = 0
                    self.inFlightRequestId = 0
                    self.isBusy = false

                    switch result {
                    case .failure(let err):
                        if case .cancelled = err { return }
                        SwitchlessPreviewWindow.shared.showNotice(
                            err.localizedDescription,
                            isError: true,
                            duration: 3.2,
                            caret: target?.switchlessCaretRect() ?? caret
                        )

                    case .success(let rawBody):
                        guard let resp = SwitchlessFFI.completeRemote(
                            sessionId: sid,
                            requestId: reqId,
                            rawResponse: rawBody
                        ) else {
                            SwitchlessPreviewWindow.shared.showNotice("解析转换结果失败", isError: true, caret: caret)
                            return
                        }
                        guard resp.ok, let applied = resp.applied else {
                            SwitchlessPreviewWindow.shared.showNotice(
                                resp.error ?? "模型返回格式异常",
                                isError: true,
                                duration: 3.2,
                                caret: caret
                            )
                            return
                        }
                        let anchor = target?.switchlessCaretRect() ?? caret
                        if applied.action == .explain, let explanation = applied.explanation {
                            SwitchlessPreviewWindow.shared.showExplanation(
                                source: applied.expectedOriginal,
                                text: explanation,
                                caret: anchor
                            )
                            return
                        }
                        if let opts = applied.polishOptions, opts.count > 1 {
                            SwitchlessPreviewWindow.shared.showPolishOptions(opts, caret: anchor)
                            return
                        }
                        if let target {
                            let replaced = self.replaceInPlace(
                                target: target,
                                expectedOriginal: applied.expectedOriginal,
                                replaceUtf16Len: applied.replaceUtf16Len,
                                replacement: applied.commitText,
                                fromSelection: applied.fromSelection
                            )
                            if !replaced {
                                SwitchlessPreviewWindow.shared.showNotice(
                                    "选区已变化，已取消替换",
                                    isError: false,
                                    duration: 1.8,
                                    caret: anchor
                                )
                                return
                            }
                        }
                        SwitchlessPreviewWindow.shared.hide()
                    }
                }
            }

        default:
            break
        }
    }

    // MARK: - 3-Tier Host Text Probe & In-Place Replacement

    private struct HostTextProbe {
        let selectedText: String?
        let contextBefore: String?
        let hostBefore: String?
    }

    private func probeHostText(target: HimeSwitchlessTarget) -> HostTextProbe {
        var imkSelected: String?
        var imkBefore: String?

        // Tier 1: IMKTextInput (no Accessibility permission needed)
        if let client = target.switchlessClient() {
            let sel = client.selectedRange()
            if sel.location != NSNotFound {
                if sel.length > 0 {
                    let text = client.attributedSubstring(from: sel)?.string
                    if let text, !text.isEmpty {
                        imkSelected = text
                    }
                }
                let lookback = min(sel.location, 220)
                if lookback > 0 {
                    let beforeRange = NSRange(location: sel.location - lookback, length: lookback)
                    imkBefore = client.attributedSubstring(from: beforeRange)?.string
                }
            }
        }

        if let imkSelected {
            return HostTextProbe(
                selectedText: imkSelected,
                contextBefore: imkBefore,
                hostBefore: imkBefore
            )
        }

        // Tier 2: AXUIElement fallback (always checked when Tier 1 did not yield a
        // selection — many Chromium/Electron/custom editors expose `beforeText` or a
        // zero-length range over IMK while still exposing the real selection via AX).
        var axSelected: String?
        var axBefore: String?
        if VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false),
           let ax = focusedAXElement() {
            var selRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(ax, kAXSelectedTextAttribute as CFString, &selRef) == .success,
               let text = selRef as? String, !text.isEmpty {
                axSelected = text
            }

            var valRef: CFTypeRef?
            var rangeRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(ax, kAXValueAttribute as CFString, &valRef) == .success,
               let full = valRef as? String,
               AXUIElementCopyAttributeValue(ax, kAXSelectedTextRangeAttribute as CFString, &rangeRef) == .success,
               let rangeVal = rangeRef {
                var cfRange = CFRange(location: 0, length: 0)
                if AXValueGetValue(rangeVal as! AXValue, .cfRange, &cfRange), cfRange.location >= 0 {
                    let ns = full as NSString
                    let loc = min(cfRange.location, ns.length)
                    if axSelected == nil, cfRange.length > 0, loc + cfRange.length <= ns.length {
                        let sliced = ns.substring(with: NSRange(location: loc, length: cfRange.length))
                        if !sliced.isEmpty {
                            axSelected = sliced
                        }
                    }
                    let lookback = min(loc, 220)
                    if lookback > 0 {
                        axBefore = ns.substring(with: NSRange(location: loc - lookback, length: lookback))
                    }
                }
            }
        }

        if let axSelected {
            let before = axBefore ?? imkBefore
            return HostTextProbe(selectedText: axSelected, contextBefore: before, hostBefore: before)
        }

        let before = imkBefore ?? axBefore
        return HostTextProbe(selectedText: nil, contextBefore: before, hostBefore: before)
    }

    private enum AXReplaceResult {
        case replaced
        case readOnlyMatched
        case unavailable
        case selectionMismatch
    }

    @discardableResult
    private func replaceInPlace(
        target: HimeSwitchlessTarget,
        expectedOriginal: String,
        replaceUtf16Len: Int,
        replacement: String,
        fromSelection: Bool
    ) -> Bool {
        var imkSawEmptySelection = false

        // Tier 1: Direct IMKTextInput atomic replacement (zero clipboard churn)
        if let client = target.switchlessClient() {
            let sel = client.selectedRange()
            if sel.location != NSNotFound {
                if fromSelection {
                    if sel.length > 0 {
                        let actual = client.attributedSubstring(from: sel)?.string
                        if let actual, actual != expectedOriginal {
                            // Selection changed while async BYOK was in flight: refuse to
                            // overwrite unrelated content.
                            return false
                        }
                        client.insertText(replacement, replacementRange: sel)
                        return true
                    }
                    imkSawEmptySelection = true
                }
                if !fromSelection && sel.length == 0 && sel.location >= replaceUtf16Len && replaceUtf16Len > 0 {
                    let targetRange = NSRange(location: sel.location - replaceUtf16Len, length: replaceUtf16Len)
                    if let actual = client.attributedSubstring(from: targetRange)?.string,
                       actual == expectedOriginal {
                        client.insertText(replacement, replacementRange: targetRange)
                        return true
                    }
                }
            }
        }

        // Tier 2: AXUIElement direct replacement (selected-text attribute first for
        // Chromium/Safari/VS Code, then mutable AXValue splice).
        var axConfirmedSelection = false
        if VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false) {
            switch tryAXReplace(
                expectedOriginal: expectedOriginal,
                replaceUtf16Len: replaceUtf16Len,
                replacement: replacement,
                fromSelection: fromSelection
            ) {
            case .replaced:
                return true
            case .readOnlyMatched:
                axConfirmedSelection = true
            case .selectionMismatch:
                return false
            case .unavailable:
                break
            }
        }

        // Tier 3: Universal fallback (Terminal / Ghostty / WeChat / Chromium):
        // - For `fromSelection`: NEVER send Backspaces; only paste when AX
        //   confirmed the read-only selection still matches (or IMK did not
        //   report an empty selection in a native text view).
        // - For Shadow Buffer draft: send exact Backspace count, then insert.
        if fromSelection {
            if imkSawEmptySelection && !axConfirmedSelection {
                return false
            }
            VoiceCoordinator.shared.paster.insertText(
                replacement,
                copyOnly: false,
                restoreClipboard: true,
                watchCorrections: false,
                preferClipboardPaste: true
            )
            return true
        }

        let backspaceCount = expectedOriginal.count
        if backspaceCount > 0 {
            postBackspaces(count: backspaceCount)
        }
        let delay: TimeInterval = backspaceCount > 0 ? min(0.08, 0.015 + Double(backspaceCount) * 0.0012) : 0.0
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
            if let client = target.switchlessClient() {
                let notFound = NSRange(location: NSNotFound, length: NSNotFound)
                client.insertText(replacement, replacementRange: notFound)
            } else {
                VoiceCoordinator.shared.paster.insertText(
                    replacement,
                    copyOnly: false,
                    restoreClipboard: true,
                    watchCorrections: false
                )
            }
        }
        return true
    }

    private func focusedAXElement() -> AXUIElement? {
        let sys = AXUIElementCreateSystemWide()
        var ref: CFTypeRef?
        guard AXUIElementCopyAttributeValue(sys, kAXFocusedUIElementAttribute as CFString, &ref) == .success,
              let elem = ref
        else { return nil }
        return (elem as! AXUIElement)
    }

    private func tryAXReplace(
        expectedOriginal: String,
        replaceUtf16Len: Int,
        replacement: String,
        fromSelection: Bool
    ) -> AXReplaceResult {
        guard let ax = focusedAXElement() else { return .unavailable }

        var matchedSelectedText = false
        if fromSelection {
            // Fast path: replace `kAXSelectedTextAttribute` directly so only the
            // selected range changes without rewriting the whole document value.
            var selTextRef: CFTypeRef?
            if AXUIElementCopyAttributeValue(ax, kAXSelectedTextAttribute as CFString, &selTextRef) == .success,
               let currentSel = selTextRef as? String, !currentSel.isEmpty {
                if currentSel != expectedOriginal {
                    return .selectionMismatch
                }
                matchedSelectedText = true
                if AXUIElementSetAttributeValue(ax, kAXSelectedTextAttribute as CFString, replacement as CFTypeRef) == .success {
                    return .replaced
                }
            }
        }

        var valRef: CFTypeRef?
        var rangeRef: CFTypeRef?
        guard AXUIElementCopyAttributeValue(ax, kAXValueAttribute as CFString, &valRef) == .success,
              let full = valRef as? String,
              AXUIElementCopyAttributeValue(ax, kAXSelectedTextRangeAttribute as CFString, &rangeRef) == .success,
              let rangeVal = rangeRef
        else {
            return matchedSelectedText ? .readOnlyMatched : .unavailable
        }

        var cfRange = CFRange(location: 0, length: 0)
        guard AXValueGetValue(rangeVal as! AXValue, .cfRange, &cfRange), cfRange.location >= 0 else {
            return matchedSelectedText ? .readOnlyMatched : .unavailable
        }
        let ns = full as NSString
        let targetRange: NSRange
        if fromSelection {
            guard cfRange.length > 0, cfRange.location + cfRange.length <= ns.length else {
                return matchedSelectedText ? .readOnlyMatched : .selectionMismatch
            }
            targetRange = NSRange(location: cfRange.location, length: cfRange.length)
            if ns.substring(with: targetRange) != expectedOriginal {
                return .selectionMismatch
            }
            matchedSelectedText = true
        } else if cfRange.length == 0 && cfRange.location >= replaceUtf16Len && replaceUtf16Len > 0 {
            targetRange = NSRange(location: cfRange.location - replaceUtf16Len, length: replaceUtf16Len)
            if ns.substring(with: targetRange) != expectedOriginal {
                return .unavailable
            }
        } else {
            return .unavailable
        }

        let updated = ns.replacingCharacters(in: targetRange, with: replacement)
        guard AXUIElementSetAttributeValue(ax, kAXValueAttribute as CFString, updated as CFTypeRef) == .success else {
            return matchedSelectedText ? .readOnlyMatched : .unavailable
        }
        var newRange = CFRange(location: targetRange.location + replacement.utf16.count, length: 0)
        if let axRange = AXValueCreate(.cfRange, &newRange) {
            _ = AXUIElementSetAttributeValue(ax, kAXSelectedTextRangeAttribute as CFString, axRange)
        }
        return .replaced
    }

    private func postBackspaces(count: Int) {
        guard count > 0, let src = CGEventSource(stateID: .hidSystemState) else { return }
        for _ in 0..<count {
            let down = CGEvent(keyboardEventSource: src, virtualKey: 51, keyDown: true)
            let up = CGEvent(keyboardEventSource: src, virtualKey: 51, keyDown: false)
            down?.post(tap: .cghidEventTap)
            up?.post(tap: .cghidEventTap)
        }
    }
}
