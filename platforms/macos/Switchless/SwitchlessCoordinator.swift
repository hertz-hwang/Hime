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
    private var punctuationCategories: [SwitchlessCategoryPalette] = []
    private var emojiCategories: [SwitchlessCategoryPalette] = []
    private var translateTargets: [SwitchlessTranslateTarget] = []
    private var hubProbe: HostTextProbe?
    private var copiedToastWork: DispatchWorkItem?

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
        let punctCats = resp.punctuationCategories ?? punctuationCategories
        let emojiCats = resp.emojiCategories ?? emojiCategories
        let trTargets = resp.translateTargets ?? translateTargets
        let chat = resp.chatUrl ?? ""
        let models = resp.modelsUrl ?? ""
        let path = resp.settingsPath ?? ""

        let assign = {
            self.settings = resolved
            self.languages = langs
            self.presets = pres
            self.quickPunctuation = puncts
            self.quickEmojis = emojis
            self.punctuationCategories = punctCats
            self.emojiCategories = emojiCats
            self.translateTargets = trTargets
            let hub = SwitchlessPreviewWindow.shared.actionHubModel
            if !punctCats.isEmpty {
                hub.punctuationCategories = punctCats
                if !punctCats.contains(where: { $0.id == hub.selectedPunctCategoryId }) {
                    hub.selectedPunctCategoryId = punctCats[0].id
                }
            }
            if !emojiCats.isEmpty {
                hub.emojiCategories = emojiCats
                if !emojiCats.contains(where: { $0.id == hub.selectedEmojiCategoryId }) {
                    hub.selectedEmojiCategoryId = emojiCats[0].id
                }
            }
            if !trTargets.isEmpty {
                hub.translateTargets = trTargets
            }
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
        win.onClickOutsideHub = { [weak self] in
            self?.dismissActionHub()
        }
        win.actionHubCallbacks = SwitchlessActionHubCallbacks(
            onSelectTab: { [weak self] tab in self?.selectHubTab(tab) },
            onSelectConvertSection: { [weak self] sec in self?.selectHubConvertSection(sec) },
            onPickSyllableChar: { [weak self] slotIdx, ch in self?.applyHubSyllableChar(slotIndex: slotIdx, char: ch) },
            onPickCandidateText: { [weak self] cand in self?.applyHubDirectReplacement(cand) },
            onTriggerForceAiConvert: { [weak self] in
                SwitchlessPreviewWindow.shared.hide()
                self?.triggerConvert(forceAi: true)
            },
            onTriggerRevert: { [weak self] in
                SwitchlessPreviewWindow.shared.hide()
                self?.triggerRevert()
            },
            onApplyScriptVariant: { [weak self] text in self?.applyHubDirectReplacement(text) },
            onAddMemory: { [weak self] phrase in self?.addHubMemory(phrase) },
            onRemoveMemory: { [weak self] phrase in self?.removeHubMemory(phrase) },
            onInsertMemory: { [weak self] phrase in self?.insertQuickText(phrase) },
            onSelectPolishSection: { [weak self] sec in self?.selectHubPolishSection(sec) },
            onRefreshPolish: { [weak self] in self?.runHubPolish(force: true) },
            onPickPolishOption: { [weak self] idx in self?.pickPolishOption(index: idx) },
            onSelectTranslateLang: { [weak self] langId in self?.runHubTranslate(langId: langId) },
            onApplyTranslation: { [weak self] in self?.applyHubTranslation() },
            onSelectExplainSection: { [weak self] sec in self?.selectHubExplainSection(sec) },
            onSelectExplainLang: { [weak self] lang in self?.selectHubExplainLang(lang) },
            onCopyText: { [weak self] txt in self?.copyFromHub(txt) },
            onInsertReply: { [weak self] txt in self?.insertQuickText(txt) },
            onInsertQuickText: { [weak self] txt in self?.insertQuickText(txt) },
            onOpenSystemEmoji: {
                SwitchlessPreviewWindow.shared.hide()
                DispatchQueue.main.async {
                    NSApp.orderFrontCharacterPalette(nil)
                }
            },
            onDismiss: { [weak self] in self?.dismissActionHub() }
        )
    }

    // MARK: - Key / Live Preview Lifecycle

    func handleEnginePreview(_ preview: SwitchlessPreview?, caret: NSRect?) {
        guard settings.enabled else { return }
        guard !isBusy else { return }
        if SwitchlessPreviewWindow.shared.isInteractiveOverlayOpen {
            dismissActionHub()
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
            case .actionHub:
                if let tab = SwitchlessHubTab(rawValue: num) {
                    selectHubTab(tab)
                }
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
        case .navigateUp:
            if SwitchlessPreviewWindow.shared.isActionHubOpen {
                SwitchlessPreviewWindow.shared.actionHubModel.moveVerticalFocus(-1)
            }
        case .navigateDown:
            if SwitchlessPreviewWindow.shared.isActionHubOpen {
                SwitchlessPreviewWindow.shared.actionHubModel.moveVerticalFocus(1)
            }
        case .confirmSelection:
            if SwitchlessPreviewWindow.shared.isActionHubOpen {
                confirmHubFocusedItem()
            }
        case .dismissOrCancel:
            dismissOrCancel()
        case .pickCandidate(let index):
            pickCandidate(index: index)
        }
    }

    func openActionMenu() {
        guard settings.enabled, let target = activeTarget else { return }
        cancelInFlight()
        let probe = probeHostText(target: target)
        hubProbe = probe

        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        hub.resetTransientOutputs()
        hub.activeTab = .convert
        hub.convertSection = .schemeChar
        hub.polishSection = .rewrite
        hub.explainSection = .current

        if let inspected = SwitchlessFFI.inspectText(
            sessionId: target.switchlessSessionId,
            selectedText: probe.selectedText,
            hostBefore: probe.hostBefore
        ) {
            hub.updateInspect(inspected)
        } else {
            hub.updateInspect(.empty)
        }

        if !punctuationCategories.isEmpty {
            hub.punctuationCategories = punctuationCategories
        }
        if !emojiCategories.isEmpty {
            hub.emojiCategories = emojiCategories
        }
        if !translateTargets.isEmpty {
            hub.translateTargets = translateTargets
        }

        SwitchlessPreviewWindow.shared.showActionHub(caret: target.switchlessCaretRect())
    }

    private func dismissActionHub() {
        cancelInFlight()
        hubProbe = nil
        SwitchlessPreviewWindow.shared.hide()
    }

    private func selectHubTab(_ tab: SwitchlessHubTab) {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        if hub.activeTab != tab {
            cancelInFlight()
            hub.activeTab = tab
        }
        switch tab {
        case .convert:
            if hub.convertSection == .translate && hub.translateResult == nil && !hub.translateLoading {
                runHubTranslate(langId: hub.selectedTranslateLangId)
            }
        case .polish:
            if hub.polishSection == .rewrite {
                if hub.polishOptions.isEmpty && !hub.polishLoading {
                    runHubPolish(force: false)
                }
            } else if hub.translateResult == nil && !hub.translateLoading {
                runHubTranslate(langId: hub.selectedTranslateLangId)
            }
        case .explain:
            if hub.explainSection == .reply {
                if hub.replyOptions.isEmpty && !hub.explainLoading {
                    runHubExplain()
                }
            } else if hub.explainText == nil && !hub.explainLoading {
                runHubExplain()
            }
        case .punctuation, .emoji:
            break
        }
    }

    private func selectHubConvertSection(_ section: SwitchlessConvertSection) {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        hub.convertSection = section
        if section == .translate && hub.translateResult == nil && !hub.translateLoading {
            runHubTranslate(langId: hub.selectedTranslateLangId)
        }
    }

    private func selectHubPolishSection(_ section: SwitchlessPolishSection) {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        hub.polishSection = section
        if section == .rewrite {
            if hub.polishOptions.isEmpty && !hub.polishLoading {
                runHubPolish(force: false)
            }
        } else {
            if hub.translateResult == nil && !hub.translateLoading {
                runHubTranslate(langId: hub.selectedTranslateLangId)
            }
        }
    }

    private func selectHubExplainSection(_ section: SwitchlessExplainSection) {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        cancelInFlight()
        hub.explainSection = section
        hub.explainText = nil
        hub.explainError = nil
        hub.replyOptions = []
        hub.focusedReplyIndex = 0
        runHubExplain()
    }

    private func selectHubExplainLang(_ lang: SwitchlessExplainLang) {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        guard hub.explainLang != lang else { return }
        cancelInFlight()
        hub.explainLang = lang
        hub.explainText = nil
        hub.explainError = nil
        hub.replyOptions = []
        runHubExplain()
    }

    private func copyFromHub(_ text: String) {
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        hub.copiedToast = true
        copiedToastWork?.cancel()
        let work = DispatchWorkItem { [weak hub] in
            hub?.copiedToast = false
        }
        copiedToastWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5, execute: work)
    }

    private func confirmHubFocusedItem() {
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        switch hub.activeTab {
        case .convert:
            switch hub.convertSection {
            case .candidates:
                if hub.focusedCandidateIndex >= 0 && hub.focusedCandidateIndex < hub.inspect.candidates.count {
                    applyHubDirectReplacement(hub.inspect.candidates[hub.focusedCandidateIndex])
                }
            case .translate:
                if hub.translateResult != nil {
                    applyHubTranslation()
                }
            case .script:
                let chosen = hub.focusedScriptIndex == 0 ? hub.inspect.simplified : hub.inspect.traditional
                if !chosen.isEmpty {
                    applyHubDirectReplacement(chosen)
                }
            case .schemeChar, .memory:
                break
            }
        case .polish:
            if hub.polishSection == .rewrite {
                if hub.focusedPolishIndex >= 0 && hub.focusedPolishIndex < hub.polishOptions.count {
                    pickPolishOption(index: hub.focusedPolishIndex)
                }
            } else if hub.translateResult != nil {
                applyHubTranslation()
            }
        case .explain:
            if hub.explainSection == .reply,
               hub.focusedReplyIndex >= 0 && hub.focusedReplyIndex < hub.replyOptions.count {
                insertQuickText(hub.replyOptions[hub.focusedReplyIndex])
            }
        case .punctuation, .emoji:
            break
        }
    }

    private func preserveSelectionBoundaryWhitespace(expectedOriginal: String, newCore: String) -> String {
        guard !expectedOriginal.isEmpty else { return newCore }
        var lead = ""
        for ch in expectedOriginal {
            if ch.isWhitespace { lead.append(ch) } else { break }
        }
        var trailReversed = ""
        for ch in expectedOriginal.reversed() {
            if ch.isWhitespace { trailReversed.append(ch) } else { break }
        }
        let trail = String(trailReversed.reversed())
        if lead.count + trail.count >= expectedOriginal.count {
            return newCore
        }
        return lead + newCore + trail
    }

    private func applyHubSyllableChar(slotIndex: Int, char replacementChar: String) {
        guard let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        let inspect = hub.inspect
        guard slotIndex >= 0 && slotIndex < inspect.syllables.count else { return }
        let slot = inspect.syllables[slotIndex]

        let newCore: String
        if let charIdx = slot.charIndex, charIdx < inspect.targetText.count {
            var chars = Array(inspect.targetText)
            chars[charIdx] = Character(replacementChar)
            newCore = String(chars)
        } else {
            // Raw scheme code mode: replace with the chosen single Hanzi directly.
            newCore = replacementChar
        }

        let commitText = preserveSelectionBoundaryWhitespace(
            expectedOriginal: inspect.expectedOriginal,
            newCore: newCore
        )

        guard let resp = SwitchlessFFI.applyLocal(
            sessionId: target.switchlessSessionId,
            expectedOriginal: inspect.expectedOriginal,
            commitText: commitText,
            fromSelection: inspect.fromSelection
        ), resp.ok, let applied = resp.applied else {
            return
        }

        let replaced = replaceInPlace(
            target: target,
            expectedOriginal: applied.expectedOriginal,
            replaceUtf16Len: applied.replaceUtf16Len,
            replacement: applied.commitText,
            fromSelection: applied.fromSelection
        )
        guard replaced else {
            SwitchlessPreviewWindow.shared.showNotice(
                "选区已变化，已取消替换",
                isError: false,
                duration: 1.8,
                caret: target.switchlessCaretRect()
            )
            return
        }

        // Refresh inspect state in-place so the user can keep refining other
        // syllables or switch to Tab 2/3 on the updated phrase without reopening.
        hubProbe = HostTextProbe(
            selectedText: nil,
            contextBefore: hubProbe?.contextBefore,
            hostBefore: applied.commitText
        )
        hub.resetTransientOutputs()
        if let refreshed = SwitchlessFFI.inspectText(
            sessionId: target.switchlessSessionId,
            selectedText: nil,
            hostBefore: applied.commitText
        ) {
            let keepSyl = min(slotIndex, max(0, refreshed.syllables.count - 1))
            hub.updateInspect(refreshed)
            hub.selectedSyllableIndex = keepSyl
        }
    }

    private func applyHubDirectReplacement(_ newCore: String) {
        guard let target = activeTarget, target.switchlessSessionId != 0, !newCore.isEmpty else { return }
        let inspect = SwitchlessPreviewWindow.shared.actionHubModel.inspect
        guard !inspect.expectedOriginal.isEmpty else {
            insertQuickText(newCore)
            return
        }

        let commitText = preserveSelectionBoundaryWhitespace(
            expectedOriginal: inspect.expectedOriginal,
            newCore: newCore
        )
        guard let resp = SwitchlessFFI.applyLocal(
            sessionId: target.switchlessSessionId,
            expectedOriginal: inspect.expectedOriginal,
            commitText: commitText,
            fromSelection: inspect.fromSelection
        ), resp.ok, let applied = resp.applied else {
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
        dismissActionHub()
    }

    private func addHubMemory(_ phrase: String) {
        guard let target = activeTarget, target.switchlessSessionId != 0 else { return }
        if let entries = SwitchlessFFI.memoryAdd(sessionId: target.switchlessSessionId, text: phrase) {
            SwitchlessPreviewWindow.shared.actionHubModel.inspect.memoryEntries = entries
        }
    }

    private func removeHubMemory(_ phrase: String) {
        if let entries = SwitchlessFFI.memoryRemove(text: phrase) {
            SwitchlessPreviewWindow.shared.actionHubModel.inspect.memoryEntries = entries
        }
    }

    private func runHubPolish(force: Bool) {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        if !force && !hub.polishOptions.isEmpty { return }
        cancelInFlight()

        let probe = hubProbe ?? probeHostText(target: target)
        guard let resp = SwitchlessFFI.preparePolish(
            sessionId: target.switchlessSessionId,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore
        ) else {
            hub.polishError = "润色请求初始化失败"
            return
        }
        guard resp.ok, let outcome = resp.outcome else {
            hub.polishError = resp.error ?? "润色失败"
            return
        }
        if outcome.mode == "noop" {
            hub.polishError = outcome.reason ?? "当前没有可润色的文本"
            return
        }
        guard outcome.mode == "byok", let reqId = outcome.requestId, let http = outcome.http else {
            hub.polishError = "润色请求构建失败"
            return
        }

        let sid = target.switchlessSessionId
        inFlightSessionId = sid
        inFlightRequestId = reqId
        hub.polishLoading = true
        hub.polishError = nil
        hub.polishOptions = []
        hub.focusedPolishIndex = 0
        isBusy = true

        byokClient.execute(plan: http) { [weak self] result in
            DispatchQueue.main.async {
                guard let self, self.inFlightSessionId == sid && self.inFlightRequestId == reqId else { return }
                self.inFlightSessionId = 0
                self.inFlightRequestId = 0
                self.isBusy = false
                hub.polishLoading = false

                switch result {
                case .failure(let err):
                    if case .cancelled = err { return }
                    hub.polishError = err.localizedDescription
                case .success(let rawBody):
                    guard let done = SwitchlessFFI.completeRemote(
                        sessionId: sid,
                        requestId: reqId,
                        rawResponse: rawBody
                    ), done.ok, let applied = done.applied else {
                        hub.polishError = "模型返回格式异常"
                        return
                    }
                    if let opts = applied.polishOptions, !opts.isEmpty {
                        hub.polishOptions = opts
                        hub.focusedPolishIndex = 0
                    } else if !applied.commitText.isEmpty {
                        hub.polishOptions = [
                            SwitchlessPolishOption(slot: 1, label: "仅改错字", text: applied.commitText)
                        ]
                        hub.focusedPolishIndex = 0
                    } else {
                        hub.polishError = "模型返回了空润色结果"
                    }
                }
            }
        }
    }

    private func runHubTranslate(langId: String) {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        hub.selectedTranslateLangId = langId
        cancelInFlight()

        let probe = hubProbe ?? probeHostText(target: target)
        guard let resp = SwitchlessFFI.prepareTranslate(
            sessionId: target.switchlessSessionId,
            targetLang: langId,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore
        ) else {
            hub.translateError = "翻译请求初始化失败"
            return
        }
        guard resp.ok, let outcome = resp.outcome else {
            hub.translateError = resp.error ?? "翻译失败"
            return
        }
        if outcome.mode == "noop" {
            hub.translateError = outcome.reason ?? "当前没有可翻译的文本"
            return
        }
        guard outcome.mode == "byok", let reqId = outcome.requestId, let http = outcome.http else {
            hub.translateError = "翻译请求构建失败"
            return
        }

        let sid = target.switchlessSessionId
        inFlightSessionId = sid
        inFlightRequestId = reqId
        hub.translateLoading = true
        hub.translateError = nil
        hub.translateResult = nil
        isBusy = true

        byokClient.execute(plan: http) { [weak self] result in
            DispatchQueue.main.async {
                guard let self, self.inFlightSessionId == sid && self.inFlightRequestId == reqId else { return }
                self.inFlightSessionId = 0
                self.inFlightRequestId = 0
                self.isBusy = false
                hub.translateLoading = false

                switch result {
                case .failure(let err):
                    if case .cancelled = err { return }
                    hub.translateError = err.localizedDescription
                case .success(let rawBody):
                    guard let done = SwitchlessFFI.completeRemote(
                        sessionId: sid,
                        requestId: reqId,
                        rawResponse: rawBody
                    ), done.ok, let applied = done.applied else {
                        hub.translateError = "翻译解析失败"
                        return
                    }
                    hub.translateResult = applied.commitText
                    hub.translateExpectedOriginal = applied.expectedOriginal
                    hub.translateFromSelection = applied.fromSelection
                }
            }
        }
    }

    private func applyHubTranslation() {
        guard let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        guard let translated = hub.translateResult, !translated.isEmpty else { return }
        guard let resp = SwitchlessFFI.applyLocal(
            sessionId: target.switchlessSessionId,
            expectedOriginal: hub.translateExpectedOriginal,
            commitText: translated,
            fromSelection: hub.translateFromSelection
        ), resp.ok, let applied = resp.applied else {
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
        dismissActionHub()
    }

    private func runHubExplain() {
        guard settings.enabled, let target = activeTarget, target.switchlessSessionId != 0 else { return }
        let hub = SwitchlessPreviewWindow.shared.actionHubModel
        cancelInFlight()

        let probe = hubProbe ?? probeHostText(target: target)
        let appInfo = frontmostAppInfo()
        let isReply = (hub.explainSection == .reply)
        var explicitText: String?
        if hub.explainSection == .clipboard {
            let clip = NSPasteboard.general.string(forType: .string)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard let clip, !clip.isEmpty else {
                hub.explainError = "剪贴板中没有文本内容"
                return
            }
            explicitText = clip
        }

        guard let resp = SwitchlessFFI.prepareExplain(
            sessionId: target.switchlessSessionId,
            selectedText: probe.selectedText,
            contextBefore: probe.contextBefore,
            hostBefore: probe.hostBefore,
            appName: appInfo.name,
            outputLang: hub.explainLang.rawValue,
            replyMode: isReply,
            explicitText: explicitText
        ) else {
            hub.explainError = isReply ? "回复建议请求初始化失败" : "解释请求初始化失败"
            return
        }
        guard resp.ok, let outcome = resp.outcome else {
            hub.explainError = resp.error ?? "请求失败"
            return
        }
        if outcome.mode == "noop" {
            hub.explainError = outcome.reason ?? "当前没有可处理的文本"
            return
        }
        guard outcome.mode == "byok", let reqId = outcome.requestId, let http = outcome.http else {
            hub.explainError = "请求构建失败"
            return
        }

        let sid = target.switchlessSessionId
        inFlightSessionId = sid
        inFlightRequestId = reqId
        hub.explainLoading = true
        hub.explainError = nil
        hub.explainSource = outcome.expectedOriginal ?? ""
        isBusy = true

        byokClient.execute(plan: http) { [weak self] result in
            DispatchQueue.main.async {
                guard let self, self.inFlightSessionId == sid && self.inFlightRequestId == reqId else { return }
                self.inFlightSessionId = 0
                self.inFlightRequestId = 0
                self.isBusy = false
                hub.explainLoading = false

                switch result {
                case .failure(let err):
                    if case .cancelled = err { return }
                    hub.explainError = err.localizedDescription
                case .success(let rawBody):
                    guard let done = SwitchlessFFI.completeRemote(
                        sessionId: sid,
                        requestId: reqId,
                        rawResponse: rawBody
                    ), done.ok, let applied = done.applied else {
                        hub.explainError = "模型返回格式异常"
                        return
                    }
                    if isReply {
                        let replies = applied.replyOptions ?? []
                        if replies.isEmpty {
                            hub.explainError = "模型返回了空回复建议"
                        } else {
                            hub.replyOptions = replies
                            hub.focusedReplyIndex = 0
                        }
                    } else if let explanation = applied.explanation, !explanation.isEmpty {
                        hub.explainText = explanation
                    } else {
                        hub.explainError = "模型返回了空解释"
                    }
                }
            }
        }
    }

    func dismissOrCancel() {
        if SwitchlessPreviewWindow.shared.isActionHubOpen {
            dismissActionHub()
            return
        }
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
            let hub = SwitchlessPreviewWindow.shared.actionHubModel
            if SwitchlessPreviewWindow.shared.isActionHubOpen,
               index >= 0, index < hub.polishOptions.count {
                applyHubDirectReplacement(hub.polishOptions[index].text)
            } else {
                SwitchlessPreviewWindow.shared.hide()
            }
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
