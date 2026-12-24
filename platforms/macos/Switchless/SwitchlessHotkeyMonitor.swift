// Hime macOS Switchless mode — TIS input-mode & IOKit Caps Lock LED helpers,
// plus HID/session CGEventTap trigger monitor for Caps Lock, Option+Return,
// Right Option, Control+Space, Force-AI chords, Double-Tap Action Menu
// (Convert / Polish / Revert), and Action Menu key handling.

import ApplicationServices
import Carbon
import Cocoa
import IOKit
import IOKit.hidsystem

/// Manages Hime's dedicated `.Switchless` TIS input mode (`TICapsLockLanguageSwitchCapable = false`,
/// `Hans + Latn`) and IOKit Caps Lock lock-state reset so Switchless triggers cleanly on Caps Lock
/// without requiring users to disable macOS's "Use Caps Lock to switch to and from ABC" setting.
enum SwitchlessInputSourceHelper {
    static let bundleID = "com.hime.inputmethod.Hime"
    static let hansModeID = "com.hime.inputmethod.Hime.Hans"
    static let switchlessModeID = "com.hime.inputmethod.Hime.Switchless"

    private static func sourceID(_ source: TISInputSource) -> String? {
        guard let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else {
            return nil
        }
        return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
    }

    private static func isSourceEnabled(_ source: TISInputSource) -> Bool {
        guard let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsEnabled) else {
            return false
        }
        return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(ptr).takeUnretainedValue())
    }

    private static func findSource(id: String) -> TISInputSource? {
        let filter = [kTISPropertyInputSourceID as String: id] as CFDictionary
        guard let list = TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource] else {
            return nil
        }
        return list.first
    }

    /// Returns the active keyboard input source ID. Must be called on the main thread.
    static func currentInputSourceID() -> String? {
        guard let current = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue() else {
            return nil
        }
        return sourceID(current)
    }

    /// Returns true if any Hime input source/mode is currently active. Must be called on the main thread.
    static func isHimeActive() -> Bool {
        guard let id = currentInputSourceID() else { return false }
        return id == bundleID || id.hasPrefix(bundleID + ".")
    }

    /// Returns true once macOS TIS has registered the dedicated `Hime.Switchless` mode.
    static func isSwitchlessModeRegistered() -> Bool {
        findSource(id: switchlessModeID) != nil
    }

    /// Returns true when `Hime.Switchless` is registered AND enabled in Input Sources.
    static func isSwitchlessModeEnabled() -> Bool {
        guard let src = findSource(id: switchlessModeID) else { return false }
        return isSourceEnabled(src)
    }

    /// Enables (only if not yet enabled) and selects `Hime.Switchless` if TIS knows about it.
    /// Avoiding redundant `TISEnableInputSource` calls prevents macOS Sequoia/Tahoe+ from
    /// opening System Settings' third-party input source consent alert on already-enabled modes.
    @discardableResult
    static func enableAndSelectSwitchlessMode() -> Bool {
        guard let src = findSource(id: switchlessModeID) else { return false }
        if !isSourceEnabled(src) {
            _ = TISEnableInputSource(src)
        }
        return TISSelectInputSource(src) == noErr
    }

    /// Returns true if another enabled ASCII-capable input source (such as ABC)
    /// exists besides `Hime.Switchless`. Prevents disabling `.Switchless` when the
    /// user deleted ABC and relies on `.Switchless` as their sole English source.
    static func hasOtherEnabledASCIICapableSource() -> Bool {
        guard let list = TISCreateASCIICapableInputSourceList()?.takeRetainedValue() as? [TISInputSource] else {
            return false
        }
        return list.contains { src in
            guard let id = sourceID(src) else { return false }
            return id != switchlessModeID
        }
    }

    /// Selects `Hime.Hans` and optionally disables `Hime.Switchless` when safe
    /// (never disables `.Switchless` if it is the sole enabled ASCII-capable source).
    @discardableResult
    static func selectHansMode(disableSwitchless: Bool) -> Bool {
        var selected = false
        if let hans = findSource(id: hansModeID) {
            if !isSourceEnabled(hans) {
                _ = TISEnableInputSource(hans)
            }
            selected = (TISSelectInputSource(hans) == noErr)
        }
        if disableSwitchless,
           hasOtherEnabledASCIICapableSource(),
           let sw = findSource(id: switchlessModeID) {
            _ = TISDisableInputSource(sw)
        }
        return selected
    }

    /// Selects an already-enabled TIS input source ID (used to recover from transient
    /// Caps Lock / ABC bounces). Must never call `TISEnableInputSource`, because modern
    /// macOS pops up a System Settings confirmation sheet on every `TISEnableInputSource`
    /// call for third-party input sources even when already enabled.
    @discardableResult
    static func selectInputSource(id: String) -> Bool {
        guard let src = findSource(id: id), isSourceEnabled(src) else { return false }
        return TISSelectInputSource(src) == noErr
    }

    /// Clears the HID Caps Lock lock state (and keyboard LED) if currently ON.
    /// Returns `true` when it actually transitioned Caps Lock from ON to OFF
    /// (which emits one synthetic `flagsChanged(alphaShift: false)` event).
    @discardableResult
    static func clearCapsLockModifierState() -> Bool {
        let matching = IOServiceMatching(kIOHIDSystemClass)
        let service = IOServiceGetMatchingService(kIOMainPortDefault, matching)
        guard service != 0 else { return false }
        defer { IOObjectRelease(service) }

        var connect: io_connect_t = 0
        let openErr = IOServiceOpen(service, mach_task_self_, UInt32(kIOHIDParamConnectType), &connect)
        guard openErr == KERN_SUCCESS, connect != 0 else { return false }
        defer { IOServiceClose(connect) }

        var state = false
        let getErr = IOHIDGetModifierLockState(connect, Int32(kIOHIDCapsLockState), &state)
        if getErr == KERN_SUCCESS && !state {
            return false
        }
        let setErr = IOHIDSetModifierLockState(connect, Int32(kIOHIDCapsLockState), false)
        return setErr == KERN_SUCCESS
    }
}

enum SwitchlessHotkeyAction {
    case smartConvert
    case forceAiConvert
    case openActionMenu
    case menuSelect(Int)    // 1..5 = Action Hub tabs (or legacy menu digits)
    case navigateUp
    case navigateDown
    case confirmSelection
    case dismissOrCancel
    case pickCandidate(Int) // 0-based candidate index via Option+1..9
}

final class SwitchlessHotkeyMonitor {
    private static let capsLockKeyCode: UInt16 = 57
    private static let returnKeyCode: UInt16 = 36
    private static let spaceKeyCode: UInt16 = 49
    private static let escapeKeyCode: UInt16 = 53
    private static let rightOptionMask: UInt64 = 0x0000_0040
    private static let digitKeyCodes: [UInt16: Int] = [
        18: 0, // 1
        19: 1, // 2
        20: 2, // 3
        21: 3, // 4
        23: 4, // 5
        22: 5, // 6
        26: 6, // 7
        28: 7, // 8
        25: 8, // 9
    ]

    var onAction: ((SwitchlessHotkeyAction) -> Void)?
    var onCapsLockObserved: (() -> Void)?
    var isInteractiveOverlayOpen: (() -> Bool)?
    var activeOverlayDigitLimit: (() -> Int)?
    var isBusyConverting: (() -> Bool)?
    var hasPreviewCandidates: (() -> Bool)?

    private var settings = SwitchlessSettings()
    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var tapActive = false

    // Caps Lock edge-tracking + synthetic IOKit LED-reset suppression
    private var lastCapsLockFireAt: Date = .distantPast
    private var lastAlphaShiftFlag: Bool?
    private var pendingSyntheticCapsOff = false
    private var suppressCapsLockOffUntil: Date = .distantPast

    // Right Option tap tracking (ignore Option chords like ⌥Backspace)
    private var rightOptionDown = false
    private var rightOptionChorded = false

    // Single-tap vs double-tap debounce timer
    private var pendingSingleTapWork: DispatchWorkItem?
    private var lastPrimaryTapAt: Date?

    var isTapRunning: Bool { tapActive }

    func updateSettings(_ next: SwitchlessSettings) {
        let wasEnabled = settings.enabled
        settings = next
        if next.enabled && !wasEnabled {
            start()
        } else if !next.enabled && wasEnabled {
            cancelPendingTap()
            stop()
        }
    }

    func start() {
        guard settings.enabled else { return }
        if eventTap != nil {
            ensureTapEnabled()
            return
        }
        guard VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false) else {
            tapActive = false
            return
        }

        let mask: CGEventMask =
            (1 << CGEventType.keyDown.rawValue)
            | (1 << CGEventType.keyUp.rawValue)
            | (1 << CGEventType.flagsChanged.rawValue)

        let refcon = Unmanaged.passUnretained(self).toOpaque()
        let callback: CGEventTapCallBack = { _, type, event, userInfo in
            guard let userInfo else { return Unmanaged.passUnretained(event) }
            let monitor = Unmanaged<SwitchlessHotkeyMonitor>.fromOpaque(userInfo).takeUnretainedValue()
            if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
                if let tap = monitor.eventTap {
                    CGEvent.tapEnable(tap: tap, enable: true)
                }
                return Unmanaged.passUnretained(event)
            }
            let consume = monitor.processCGEvent(type: type, event: event)
            return consume ? nil : Unmanaged.passUnretained(event)
        }

        // Prefer HID-level tap so Caps Lock can be intercepted before WindowServer/TIS;
        // fall back to session tap if the OS restricts HID tap without Input Monitoring.
        guard let tap = CGEvent.tapCreate(
            tap: .cghidEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: callback,
            userInfo: refcon
        ) ?? CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: callback,
            userInfo: refcon
        ) else {
            tapActive = false
            return
        }

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        eventTap = tap
        runLoopSource = source
        tapActive = true
    }

    func ensureTapEnabled() {
        guard settings.enabled else { return }
        if let tap = eventTap {
            if !CFMachPortIsValid(tap) {
                stop()
                start()
                return
            }
            if !CGEvent.tapIsEnabled(tap: tap) {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            tapActive = CGEvent.tapIsEnabled(tap: tap)
        } else {
            start()
        }
    }

    func stop() {
        cancelPendingTap()
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
        }
        if let source = runLoopSource {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes)
        }
        eventTap = nil
        runLoopSource = nil
        tapActive = false
    }

    private func cancelPendingTap() {
        pendingSingleTapWork?.cancel()
        pendingSingleTapWork = nil
        lastPrimaryTapAt = nil
    }

    /// Returns `true` when the CGEvent should be swallowed.
    private func processCGEvent(type: CGEventType, event: CGEvent) -> Bool {
        guard settings.enabled else { return false }

        let keyCode = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
        let flags = event.flags
        let shift = flags.contains(.maskShift)
        let ctrl = flags.contains(.maskControl)
        let option = flags.contains(.maskAlternate)
        let cmd = flags.contains(.maskCommand)

        // 1. Interactive overlay key interception (5-tab Action Hub & overlays:
        // 1..N tabs/options, ↑/↓ navigate, Return confirm, Esc dismiss)
        if type == .keyDown, isInteractiveOverlayOpen?() == true {
            if keyCode == Self.escapeKeyCode {
                DispatchQueue.main.async { self.onAction?(.dismissOrCancel) }
                return true
            }
            if !cmd && !ctrl && !option && !shift {
                if keyCode == 126 { // Up Arrow
                    DispatchQueue.main.async { self.onAction?(.navigateUp) }
                    return true
                }
                if keyCode == 125 { // Down Arrow
                    DispatchQueue.main.async { self.onAction?(.navigateDown) }
                    return true
                }
                if keyCode == Self.returnKeyCode {
                    DispatchQueue.main.async { self.onAction?(.confirmSelection) }
                    return true
                }
                let limit = activeOverlayDigitLimit?() ?? 0
                if limit > 0, let digit = Self.digitKeyCodes[keyCode], digit < limit {
                    DispatchQueue.main.async { self.onAction?(.menuSelect(digit + 1)) }
                    return true
                }
            }
        }

        // 2. Escape cancels in-flight BYOK request immediately
        if type == .keyDown, keyCode == Self.escapeKeyCode, isBusyConverting?() == true {
            DispatchQueue.main.async { self.onAction?(.dismissOrCancel) }
            return true
        }

        // 3. Option + 1..9 quick candidate pick when preview has candidates
        if type == .keyDown, option && !cmd && !ctrl && !shift,
           hasPreviewCandidates?() == true,
           let idx = Self.digitKeyCodes[keyCode],
           SwitchlessInputSourceHelper.isHimeActive() {
            DispatchQueue.main.async { self.onAction?(.pickCandidate(idx)) }
            return true
        }

        // 4. Right-Option modifier chord guard
        if type == .keyDown && rightOptionDown {
            rightOptionChorded = true
        }

        // 5. Unified Caps Lock handling (primary trigger or Shift+CapsLock Force-AI)
        // Strictly scoped to when Hime is the active input source so Caps Lock
        // behaves normally under ABC or other input methods.
        if keyCode == Self.capsLockKeyCode && (type == .flagsChanged || type == .keyDown) {
            let wantsCaps = (settings.triggerKey == .capsLock)
                || (settings.forceAiKey == .shiftCapsLock && shift)
            if wantsCaps && SwitchlessInputSourceHelper.isHimeActive() {
                return handleCapsLockTrigger(
                    alphaShift: flags.contains(.maskAlphaShift),
                    shift: shift
                )
            }
            return false
        }

        // 6. Non-CapsLock Force-AI dedicated key (instant, bypasses double-tap debounce)
        if matchesNonCapsForceAi(type: type, keyCode: keyCode, shift: shift, ctrl: ctrl, option: option, cmd: cmd) {
            guard SwitchlessInputSourceHelper.isHimeActive() else { return false }
            if event.getIntegerValueField(.keyboardEventAutorepeat) == 0 {
                cancelPendingTap()
                DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
            }
            return true
        }

        // 7. Non-CapsLock Primary Trigger Key (single tap = Smart Convert, double tap = Action Menu)
        switch settings.triggerKey {
        case .capsLock:
            break

        case .optionReturn:
            if type == .keyDown && keyCode == Self.returnKeyCode && option && !cmd && !ctrl {
                guard SwitchlessInputSourceHelper.isHimeActive() else { return false }
                if event.getIntegerValueField(.keyboardEventAutorepeat) == 0 {
                    if shift {
                        cancelPendingTap()
                        DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
                    } else {
                        registerPrimaryTap()
                    }
                }
                return true
            }

        case .ctrlSpace:
            if type == .keyDown && keyCode == Self.spaceKeyCode && ctrl && !cmd && !option {
                guard SwitchlessInputSourceHelper.isHimeActive() else { return false }
                if event.getIntegerValueField(.keyboardEventAutorepeat) == 0 {
                    if shift {
                        cancelPendingTap()
                        DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
                    } else {
                        registerPrimaryTap()
                    }
                }
                return true
            }

        case .rightOption:
            if type == .flagsChanged {
                let isRightOpt = (flags.rawValue & Self.rightOptionMask) != 0
                if isRightOpt && !rightOptionDown && !cmd && !ctrl && !shift {
                    if SwitchlessInputSourceHelper.isHimeActive() {
                        rightOptionDown = true
                        rightOptionChorded = false
                    }
                } else if !isRightOpt && rightOptionDown {
                    rightOptionDown = false
                    if !rightOptionChorded && SwitchlessInputSourceHelper.isHimeActive() {
                        registerPrimaryTap()
                    }
                    rightOptionChorded = false
                }
            }
        }

        return false
    }

    private func matchesNonCapsForceAi(
        type: CGEventType,
        keyCode: UInt16,
        shift: Bool,
        ctrl: Bool,
        option: Bool,
        cmd: Bool
    ) -> Bool {
        // Avoid colliding with primary trigger when both are Option+Return.
        if settings.forceAiKey == .optionReturn && settings.triggerKey == .optionReturn {
            return false
        }
        switch settings.forceAiKey {
        case .optionReturn:
            return type == .keyDown && keyCode == Self.returnKeyCode && option && !cmd && !ctrl && !shift
        case .ctrlReturn:
            return type == .keyDown && keyCode == Self.returnKeyCode && ctrl && !cmd && !option && !shift
        case .shiftCapsLock:
            return false
        }
    }

    /// Unified Caps Lock trigger filter + hardware LED reset shared by both
    /// CGEventTap and `HimeInputController` fallback (when Accessibility is not granted).
    /// Returns `true` when the event belongs to Switchless and should be consumed.
    @discardableResult
    func handleCapsLockTrigger(alphaShift: Bool, shift: Bool) -> Bool {
        let handlesBare = (settings.triggerKey == .capsLock)
        let handlesShift = (settings.forceAiKey == .shiftCapsLock) && shift
        guard handlesBare || handlesShift else { return false }

        let now = Date()
        // Consume & ignore the synthetic `alphaShift == false` event produced
        // immediately after we reset the hardware Caps Lock state via IOKit.
        if !alphaShift && pendingSyntheticCapsOff && now < suppressCapsLockOffUntil {
            pendingSyntheticCapsOff = false
            return true
        }
        // Ignore rapid bounce / release duplicate with identical state (< 90ms).
        if let prev = lastAlphaShiftFlag, prev == alphaShift,
           now.timeIntervalSince(lastCapsLockFireAt) < 0.09 {
            return true
        }

        lastAlphaShiftFlag = alphaShift
        lastCapsLockFireAt = now
        onCapsLockObserved?()

        // Ensure Caps Lock LED & lock state stay OFF so Switchless never
        // drops the user into ALL CAPS.
        clearCapsLockLedAndScheduleFollowup(resetImmediately: alphaShift)

        if handlesShift {
            cancelPendingTap()
            DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
        } else {
            registerPrimaryTap()
        }
        return true
    }

    /// Ensures hardware Caps Lock lock state is cleared (used when IMK observes
    /// Caps Lock while CGEventTap is already handling the action).
    func ensureCapsLockLedOff() {
        clearCapsLockLedAndScheduleFollowup(resetImmediately: true)
    }

    private func clearCapsLockLedOnce() {
        if SwitchlessInputSourceHelper.clearCapsLockModifierState() {
            pendingSyntheticCapsOff = true
            suppressCapsLockOffUntil = Date().addingTimeInterval(0.25)
            lastAlphaShiftFlag = false
        }
    }

    private func clearCapsLockLedAndScheduleFollowup(resetImmediately: Bool) {
        if resetImmediately {
            clearCapsLockLedOnce()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.025) { [weak self] in
            self?.clearCapsLockLedOnce()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) { [weak self] in
            self?.clearCapsLockLedOnce()
        }
    }

    private func registerPrimaryTap() {
        let now = Date()
        let windowSec = TimeInterval(max(120, min(500, settings.doubleTapWindowMs))) / 1000.0

        if !settings.doubleTapMenu {
            cancelPendingTap()
            DispatchQueue.main.async { self.onAction?(.smartConvert) }
            return
        }

        if let prev = lastPrimaryTapAt, now.timeIntervalSince(prev) <= windowSec {
            cancelPendingTap()
            DispatchQueue.main.async { self.onAction?(.openActionMenu) }
            return
        }

        lastPrimaryTapAt = now
        pendingSingleTapWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.pendingSingleTapWork = nil
            self.lastPrimaryTapAt = nil
            self.onAction?(.smartConvert)
        }
        pendingSingleTapWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + windowSec, execute: work)
    }
}
