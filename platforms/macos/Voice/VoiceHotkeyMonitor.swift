// Hime macOS voice input — global keyboard shortcut monitor & state machine.
//
// Supports Hold-to-Talk (with 300ms hold threshold & chord guard so Option+key
// shortcuts in other apps never collide), Double-Tap Lock for hands-free mode,
// Tap-to-Toggle, Cancel (Escape), Paste Last (Option+Shift+V), Raw Dictation,
// Second Dictation shortcut, Model Switch shortcut, left/right/both modifier
// sides, and interactive shortcut recording for Settings.

import ApplicationServices
import Carbon
import Cocoa

enum VoiceShortcutAction {
    case startRecording(holding: Bool, rawMode: Bool)
    case lockHandsFree
    case finishRecording
    case cancelRecording
    case pasteLast
    case switchModel
}

final class VoiceHotkeyMonitor {
    // Device-dependent macOS modifier flag bits (IOKit/IOLLEvent.h).
    private static let leftControlMask: UInt64 = 0x0000_0001
    private static let leftShiftMask: UInt64 = 0x0000_0002
    private static let rightShiftMask: UInt64 = 0x0000_0004
    private static let leftCommandMask: UInt64 = 0x0000_0008
    private static let rightCommandMask: UInt64 = 0x0000_0010
    private static let leftOptionMask: UInt64 = 0x0000_0020
    private static let rightOptionMask: UInt64 = 0x0000_0040
    private static let rightControlMask: UInt64 = 0x0000_2000

    private static let holdThreshold: TimeInterval = 0.28
    private static let doubleTapWindow: TimeInterval = 0.32

    var onAction: ((VoiceShortcutAction) -> Void)?
    /// When set, the next captured hotkey is delivered here instead of firing actions.
    var onRecordCapture: ((VoiceHotkeyBinding) -> Void)?

    private var settings = VoiceSettings(
        enabled: true,
        shortcutMode: .hold,
        doubleTapLock: true,
        doubleTapOnly: false,
        dictationHotkey: VoiceHotkeyBinding(
            keyCode: nil,
            keyLabel: nil,
            modifiers: VoiceHotkeyModifiers(option: .right)
        ),
        cancelHotkey: VoiceHotkeyBinding(
            keyCode: 53,
            keyLabel: "Esc",
            modifiers: VoiceHotkeyModifiers()
        ),
        cancelInAnyMode: true,
        pasteLastHotkey: VoiceHotkeyBinding(
            keyCode: 9,
            keyLabel: "V",
            modifiers: VoiceHotkeyModifiers(option: .either, shift: .either)
        ),
        rawDictationHotkey: nil,
        secondDictationHotkey: nil,
        modelSwitchHotkey: nil,
        modelSwitchOther: nil,
        selection: VoiceModelChoice(model: "qwen3_asr_0_6b", language: "zh"),
        openaiAsrModels: [],
        computeDevice: .auto,
        chineseScript: .simplified,
        cjkSpacing: true,
        idleUnloadMinutes: 0,
        microphone: nil,
        releaseMicrophoneWhileIdle: true,
        avoidBluetoothMicrophone: true,
        recordingAudioBehavior: .doNothing,
        recordingDuckVolume: 0.2,
        soundEffects: true,
        soundEffectVolume: 0.7,
        soundTheme: .signature,
        indicatorPosition: .top,
        indicatorPlacement: .below,
        hudProcessingStyle: .flow,
        liveTextPreview: true,
        vocabulary: [],
        vocabularyBoost: .normal,
        screenVocabulary: true,
        learnFromCorrections: true,
        removeFillerWords: true,
        spokenFormatting: false,
        spokenSymbols: false,
        dictationStyle: .none,
        stopPhraseEnabled: false,
        stopPhrase: "stop dictation",
        copyOnly: false,
        restoreClipboard: true,
        processing: VoiceProcessingSettings(
            defaultMode: VoiceDictationMode(
                id: "global",
                name: "全局默认",
                applications: [],
                browserHosts: [],
                replacements: [],
                transformations: [],
                vocabulary: [],
                speech: nil,
                rewrite: VoiceRewriteSettings(
                    enabled: false,
                    endpoint: "",
                    apiKey: "",
                    model: "",
                    prompt: "",
                    deadlineSeconds: 20,
                    skipUnderWords: 0
                )
            ),
            modes: []
        ),
        historyRetention: .week,
        keepRecordings: false,
        typingWpm: 45
    )

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var globalMonitor: Any?
    private var localMonitor: Any?

    // Live capture state machine
    private enum CaptureState {
        case idle
        case holdingPending(startedAt: Date, rawMode: Bool, binding: VoiceHotkeyBinding)
        case holdingActive(startedAt: Date, rawMode: Bool, binding: VoiceHotkeyBinding)
        case lockedHandsFree(rawMode: Bool)
    }

    private var state: CaptureState = .idle
    private var isStateIdle: Bool {
        if case .idle = state { return true }
        return false
    }
    private var lastQuickTapTime: Date?
    private var lastQuickTapRaw = false
    private var activeTriggerDown = false
    private var holdTimer: DispatchWorkItem?

    // Shortcut recorder transient state
    private var recordingPeakModifiers = VoiceHotkeyModifiers()
    private var recordingHasKey = false

    static func isAccessibilityTrusted(prompt: Bool = false) -> Bool {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        return AXIsProcessTrustedWithOptions([key: prompt] as CFDictionary)
    }

    func updateSettings(_ next: VoiceSettings) {
        settings = next
    }

    /// Synchronize external state (e.g. user clicked Stop or Lock in HUD or menu).
    func syncExternalState(isRecording: Bool, handsFree: Bool) {
        holdTimer?.cancel()
        holdTimer = nil
        if !isRecording {
            state = .idle
            activeTriggerDown = false
        } else if handsFree {
            state = .lockedHandsFree(rawMode: false)
            activeTriggerDown = false
        }
    }

    func start() {
        stop()
        if installEventTap() {
            return
        }
        // Fallback monitor works even before Accessibility is granted (receives flags/keys).
        let mask: NSEvent.EventTypeMask = [.keyDown, .keyUp, .flagsChanged]
        globalMonitor = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] ev in
            self?.handleNSEvent(ev)
        }
        localMonitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] ev in
            self?.handleNSEvent(ev)
            return ev
        }
    }

    /// Re-try installing or re-enabling the CGEventTap if Accessibility was
    /// granted later or macOS disabled / invalidated the tap while idle.
    func refreshEventTapIfNeeded() {
        if let tap = eventTap {
            if !CFMachPortIsValid(tap) {
                NSLog("Hime Voice: CGEventTap Mach port invalidated, reinstalling")
                start()
            } else if !CGEvent.tapIsEnabled(tap: tap) {
                NSLog("Hime Voice: CGEventTap was disabled, re-enabling")
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            return
        }
        if Self.isAccessibilityTrusted(prompt: false) {
            start()
        }
    }

    /// Recover after system sleep/wake, screen wake, or session switch where
    /// macOS may have dropped key-up events or invalidated the CGEventTap.
    func recoverAfterSystemWake() {
        holdTimer?.cancel()
        holdTimer = nil
        activeTriggerDown = false
        if case .lockedHandsFree = state {
            // Preserve an explicit hands-free session if somehow active.
        } else {
            state = .idle
        }
        start()
    }

    func stop() {
        holdTimer?.cancel()
        holdTimer = nil
        if let src = runLoopSource {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), src, .commonModes)
            runLoopSource = nil
        }
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
            eventTap = nil
        }
        if let g = globalMonitor {
            NSEvent.removeMonitor(g)
            globalMonitor = nil
        }
        if let l = localMonitor {
            NSEvent.removeMonitor(l)
            localMonitor = nil
        }
    }

    private func installEventTap() -> Bool {
        guard Self.isAccessibilityTrusted(prompt: false) else { return false }
        let mask: CGEventMask =
            (1 << CGEventType.keyDown.rawValue)
            | (1 << CGEventType.keyUp.rawValue)
            | (1 << CGEventType.flagsChanged.rawValue)

        let refcon = Unmanaged.passUnretained(self).toOpaque()
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: { _, type, event, userInfo in
                guard let userInfo else { return Unmanaged.passUnretained(event) }
                let monitor = Unmanaged<VoiceHotkeyMonitor>.fromOpaque(userInfo).takeUnretainedValue()
                if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
                    NSLog("Hime Voice: CGEventTap disabled (type=%u), re-enabling", type.rawValue)
                    if let tap = monitor.eventTap {
                        CGEvent.tapEnable(tap: tap, enable: true)
                    }
                    return Unmanaged.passUnretained(event)
                }
                let consume = monitor.processCGEvent(type: type, event: event)
                return consume ? nil : Unmanaged.passUnretained(event)
            },
            userInfo: refcon
        ) else {
            return false
        }

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        eventTap = tap
        runLoopSource = source
        return true
    }

    private func handleNSEvent(_ ev: NSEvent) {
        guard let cg = ev.cgEvent else { return }
        let type: CGEventType
        switch ev.type {
        case .keyDown: type = .keyDown
        case .keyUp: type = .keyUp
        case .flagsChanged: type = .flagsChanged
        default: return
        }
        _ = processCGEvent(type: type, event: cg)
    }

    /// Returns `true` if the event should be swallowed by the CGEventTap.
    private func processCGEvent(type: CGEventType, event: CGEvent) -> Bool {
        let keyCode = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
        let flags = event.flags.rawValue
        let held = extractModifiers(flags)

        // Interactive shortcut recorder mode in Settings
        if let recorder = onRecordCapture {
            return handleShortcutRecorder(type: type, keyCode: keyCode, held: held, callback: recorder)
        }

        guard settings.enabled else { return false }

        // 1. Cancel shortcut while recording
        if type == .keyDown {
            let canCancel: Bool = {
                switch state {
                case .lockedHandsFree: return true
                case .holdingActive, .holdingPending: return settings.cancelInAnyMode
                case .idle: return false
                }
            }()
            if canCancel && matchesKeyCombo(settings.cancelHotkey, keyCode: keyCode, held: held) {
                holdTimer?.cancel()
                holdTimer = nil
                state = .idle
                activeTriggerDown = false
                DispatchQueue.main.async { self.onAction?(.cancelRecording) }
                return true
            }
        }

        // 2. Paste Last Dictation shortcut
        if type == .keyDown, let pasteLast = settings.pasteLastHotkey,
           matchesKeyCombo(pasteLast, keyCode: keyCode, held: held) {
            DispatchQueue.main.async { self.onAction?(.pasteLast) }
            return true
        }

        // 3. Model Switch shortcut
        if type == .keyDown, let modelSwitch = settings.modelSwitchHotkey,
           matchesKeyCombo(modelSwitch, keyCode: keyCode, held: held) {
            DispatchQueue.main.async { self.onAction?(.switchModel) }
            return true
        }

        // 4. Primary / Second / Raw dictation triggers
        let triggers: [(VoiceHotkeyBinding, Bool)] = {
            var list: [(VoiceHotkeyBinding, Bool)] = [(settings.dictationHotkey, false)]
            if let second = settings.secondDictationHotkey {
                list.append((second, false))
            }
            if let raw = settings.rawDictationHotkey {
                list.append((raw, true))
            }
            return list
        }()

        // Chord guard: while holding a modifier-only trigger in Hold mode, another
        // regular key press means the user is invoking an app shortcut (e.g. ⌥+Backspace).
        if type == .keyDown {
            switch state {
            case .holdingPending(_, _, let binding) where binding.isModifierOnly:
                holdTimer?.cancel()
                holdTimer = nil
                state = .idle
                activeTriggerDown = false
                lastQuickTapTime = nil
                return false
            case .holdingActive(let started, _, let binding) where binding.isModifierOnly:
                if Date().timeIntervalSince(started) < 0.85 {
                    state = .idle
                    activeTriggerDown = false
                    DispatchQueue.main.async { self.onAction?(.cancelRecording) }
                }
                return false
            default:
                break
            }
        }

        for (binding, rawMode) in triggers {
            if binding.isModifierOnly {
                if type == .flagsChanged {
                    let isMatched = modifiersMatchExactly(binding.modifiers, held: held)
                    if isMatched {
                        // Self-heal if a prior key-up was lost (e.g. Secure Input / sleep)
                        // while state is already idle.
                        if !activeTriggerDown || isStateIdle {
                            activeTriggerDown = true
                            handleTriggerDown(binding: binding, rawMode: rawMode)
                        }
                        return false
                    } else if activeTriggerDown {
                        // Only release when none of the trigger modifiers remain held (or changed).
                        activeTriggerDown = false
                        handleTriggerUp(binding: binding, rawMode: rawMode)
                        return false
                    }
                }
            } else {
                if type == .keyDown, matchesKeyCombo(binding, keyCode: keyCode, held: held) {
                    if event.getIntegerValueField(.keyboardEventAutorepeat) != 0 {
                        return true
                    }
                    if !activeTriggerDown {
                        activeTriggerDown = true
                        handleTriggerDown(binding: binding, rawMode: rawMode)
                    }
                    return true
                } else if type == .keyUp, binding.keyCode == keyCode, activeTriggerDown {
                    activeTriggerDown = false
                    handleTriggerUp(binding: binding, rawMode: rawMode)
                    return true
                }
            }
        }

        return false
    }

    private func handleTriggerDown(binding: VoiceHotkeyBinding, rawMode: Bool) {
        // Already in locked hands-free mode -> pressing trigger again finishes!
        if case .lockedHandsFree = state {
            state = .idle
            lastQuickTapTime = nil
            DispatchQueue.main.async { self.onAction?(.finishRecording) }
            return
        }

        if settings.shortcutMode == .toggle {
            state = .lockedHandsFree(rawMode: rawMode)
            DispatchQueue.main.async { self.onAction?(.startRecording(holding: false, rawMode: rawMode)) }
            return
        }

        // Hold mode: check for Double-Tap Lock
        let now = Date()
        if settings.doubleTapLock,
           let prev = lastQuickTapTime,
           now.timeIntervalSince(prev) <= Self.doubleTapWindow,
           lastQuickTapRaw == rawMode {
            lastQuickTapTime = nil
            holdTimer?.cancel()
            holdTimer = nil
            state = .lockedHandsFree(rawMode: rawMode)
            DispatchQueue.main.async { self.onAction?(.startRecording(holding: false, rawMode: rawMode)) }
            return
        }

        if settings.doubleTapOnly {
            state = .holdingPending(startedAt: now, rawMode: rawMode, binding: binding)
            return
        }

        // Arm short hold threshold to filter accidental taps / Option chords.
        state = .holdingPending(startedAt: now, rawMode: rawMode, binding: binding)
        holdTimer?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            if case .holdingPending(let started, let raw, let b) = self.state {
                self.state = .holdingActive(startedAt: started, rawMode: raw, binding: b)
                self.onAction?(.startRecording(holding: true, rawMode: raw))
            }
        }
        holdTimer = work
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.holdThreshold, execute: work)
    }

    private func handleTriggerUp(binding: VoiceHotkeyBinding, rawMode: Bool) {
        holdTimer?.cancel()
        holdTimer = nil
        switch state {
        case .holdingPending:
            // Released quickly -> remember timestamp for potential Double-Tap Lock.
            state = .idle
            lastQuickTapTime = Date()
            lastQuickTapRaw = rawMode
        case .holdingActive:
            state = .idle
            lastQuickTapTime = nil
            DispatchQueue.main.async { self.onAction?(.finishRecording) }
        case .lockedHandsFree, .idle:
            break
        }
    }

    // MARK: - Shortcut Recorder

    private func handleShortcutRecorder(
        type: CGEventType,
        keyCode: UInt16,
        held: VoiceHotkeyModifiers,
        callback: @escaping (VoiceHotkeyBinding) -> Void
    ) -> Bool {
        if type == .keyDown {
            // Escape cancels recording without changing shortcut.
            if keyCode == 53 && held.isEmpty {
                recordingPeakModifiers = VoiceHotkeyModifiers()
                recordingHasKey = false
                DispatchQueue.main.async {
                    self.onRecordCapture = nil
                }
                return true
            }
            recordingHasKey = true
            let normalized = collapseNonLoneSides(held)
            let binding = VoiceHotkeyBinding(
                keyCode: keyCode,
                keyLabel: Self.keyLabel(for: keyCode),
                modifiers: normalized
            )
            recordingPeakModifiers = VoiceHotkeyModifiers()
            recordingHasKey = false
            DispatchQueue.main.async {
                self.onRecordCapture = nil
                callback(binding)
            }
            return true
        }
        if type == .flagsChanged {
            if !held.isEmpty {
                recordingPeakModifiers = mergePeakModifiers(recordingPeakModifiers, held)
            } else if !recordingHasKey && !recordingPeakModifiers.isEmpty {
                let binding = VoiceHotkeyBinding(
                    keyCode: nil,
                    keyLabel: nil,
                    modifiers: collapseNonLoneSides(recordingPeakModifiers)
                )
                recordingPeakModifiers = VoiceHotkeyModifiers()
                DispatchQueue.main.async {
                    self.onRecordCapture = nil
                    callback(binding)
                }
            }
            return true
        }
        return false
    }

    private func mergePeakModifiers(_ a: VoiceHotkeyModifiers, _ b: VoiceHotkeyModifiers) -> VoiceHotkeyModifiers {
        func mergeSide(_ x: VoiceModifierSide?, _ y: VoiceModifierSide?) -> VoiceModifierSide? {
            switch (x, y) {
            case (nil, let r): return r
            case (let l, nil): return l
            case (.left, .right), (.right, .left), (.both, _), (_, .both): return .both
            case (let l, _): return l
            }
        }
        return VoiceHotkeyModifiers(
            control: mergeSide(a.control, b.control),
            option: mergeSide(a.option, b.option),
            shift: mergeSide(a.shift, b.shift),
            command: mergeSide(a.command, b.command),
            function: a.function || b.function
        )
    }

    private func collapseNonLoneSides(_ m: VoiceHotkeyModifiers) -> VoiceHotkeyModifiers {
        let count = [m.control != nil, m.option != nil, m.shift != nil, m.command != nil, m.function]
            .filter { $0 }.count
        if count <= 1 { return m }
        func simplify(_ s: VoiceModifierSide?) -> VoiceModifierSide? {
            guard let s else { return nil }
            return s == .both ? .both : .either
        }
        return VoiceHotkeyModifiers(
            control: simplify(m.control),
            option: simplify(m.option),
            shift: simplify(m.shift),
            command: simplify(m.command),
            function: m.function
        )
    }

    // MARK: - Modifier Matching

    private func extractModifiers(_ flags: UInt64) -> VoiceHotkeyModifiers {
        func side(general: UInt64, left: UInt64, right: UInt64) -> VoiceModifierSide? {
            guard (flags & general) != 0 else { return nil }
            let l = (flags & left) != 0
            let r = (flags & right) != 0
            if l && r { return .both }
            if l { return .left }
            if r { return .right }
            return .either
        }
        return VoiceHotkeyModifiers(
            control: side(general: CGEventFlags.maskControl.rawValue, left: Self.leftControlMask, right: Self.rightControlMask),
            option: side(general: CGEventFlags.maskAlternate.rawValue, left: Self.leftOptionMask, right: Self.rightOptionMask),
            shift: side(general: CGEventFlags.maskShift.rawValue, left: Self.leftShiftMask, right: Self.rightShiftMask),
            command: side(general: CGEventFlags.maskCommand.rawValue, left: Self.leftCommandMask, right: Self.rightCommandMask),
            function: (flags & CGEventFlags.maskSecondaryFn.rawValue) != 0
        )
    }

    private func matchesKeyCombo(_ binding: VoiceHotkeyBinding, keyCode: UInt16, held: VoiceHotkeyModifiers) -> Bool {
        guard let targetCode = binding.keyCode, targetCode == keyCode else { return false }
        return modifiersMatchExactly(binding.modifiers, held: held)
    }

    private func modifiersMatchExactly(_ req: VoiceHotkeyModifiers, held: VoiceHotkeyModifiers) -> Bool {
        func sideMatches(_ required: VoiceModifierSide?, _ actual: VoiceModifierSide?) -> Bool {
            switch (required, actual) {
            case (nil, nil): return true
            case (nil, .some), (.some, nil): return false
            case (.either, _): return true
            case (.both, .both): return true
            case (.left, .left), (.left, .either): return true
            case (.right, .right), (.right, .either): return true
            default: return false
            }
        }
        return sideMatches(req.control, held.control)
            && sideMatches(req.option, held.option)
            && sideMatches(req.shift, held.shift)
            && sideMatches(req.command, held.command)
            && req.function == held.function
    }

    static func keyLabel(for keyCode: UInt16) -> String {
        let map: [UInt16: String] = [
            0: "A", 1: "S", 2: "D", 3: "F", 4: "H", 5: "G", 6: "Z", 7: "X", 8: "C", 9: "V",
            11: "B", 12: "Q", 13: "W", 14: "E", 15: "R", 16: "Y", 17: "T", 18: "1", 19: "2",
            20: "3", 21: "4", 22: "6", 23: "5", 24: "=", 25: "9", 26: "7", 27: "-", 28: "8",
            29: "0", 30: "]", 31: "O", 32: "U", 33: "[", 34: "I", 35: "P", 36: "Return",
            37: "L", 38: "J", 39: "'", 40: "K", 41: ";", 42: "\\", 43: ",", 44: "/", 45: "N",
            46: "M", 47: ".", 48: "Tab", 49: "Space", 50: "`", 51: "Delete", 53: "Esc",
            96: "F5", 97: "F6", 98: "F7", 99: "F3", 100: "F8", 101: "F9", 103: "F11",
            105: "F13", 107: "F14", 109: "F10", 111: "F12", 113: "F15", 118: "F4",
            120: "F2", 122: "F1", 123: "←", 124: "→", 125: "↓", 126: "↑",
        ]
        return map[keyCode] ?? "Key\(keyCode)"
    }
}
