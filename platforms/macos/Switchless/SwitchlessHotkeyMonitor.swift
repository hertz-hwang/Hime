// Hime macOS Switchless mode — global CGEventTap trigger monitor for Caps Lock,
// Option+Return, Right Option, Control+Space, Force-AI chords, Double-Tap Action
// Menu (Convert / Polish / Revert), and Action Menu key handling.

import ApplicationServices
import Carbon
import Cocoa

enum SwitchlessHotkeyAction {
    case smartConvert
    case forceAiConvert
    case openActionMenu
    case menuSelect(Int)    // 1 = Convert (AI), 2 = Polish, 3 = Revert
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
    var isActionMenuOpen: (() -> Bool)?
    var isBusyConverting: (() -> Bool)?
    var hasPreviewCandidates: (() -> Bool)?

    private var settings = SwitchlessSettings()
    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var tapActive = false

    // Caps Lock edge-tracking to prevent key-release duplicate triggers
    private var lastCapsLockFireAt: Date = .distantPast
    private var lastAlphaShiftFlag: Bool?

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
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: { _, type, event, userInfo in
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
            },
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

        // 1. Action menu key interception (1/2/3/Esc) while double-tap menu is visible
        if type == .keyDown, isActionMenuOpen?() == true {
            if keyCode == Self.escapeKeyCode {
                DispatchQueue.main.async { self.onAction?(.dismissOrCancel) }
                return true
            }
            if !cmd && !ctrl && !option && !shift {
                if let digit = Self.digitKeyCodes[keyCode], (0...2).contains(digit) {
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
           let idx = Self.digitKeyCodes[keyCode] {
            DispatchQueue.main.async { self.onAction?(.pickCandidate(idx)) }
            return true
        }

        // 4. Right-Option modifier chord guard
        if type == .keyDown && rightOptionDown {
            rightOptionChorded = true
        }

        // 5. Force-AI dedicated key (instant, bypasses double-tap debounce)
        if matchesForceAi(type: type, keyCode: keyCode, shift: shift, ctrl: ctrl, option: option, cmd: cmd) {
            if event.getIntegerValueField(.keyboardEventAutorepeat) == 0 {
                cancelPendingTap()
                DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
            }
            return true
        }

        // 6. Primary Trigger Key (single tap = Smart Convert, double tap = Action Menu)
        switch settings.triggerKey {
        case .capsLock:
            if keyCode == Self.capsLockKeyCode && (type == .flagsChanged || type == .keyDown) {
                let alphaShift = flags.contains(.maskAlphaShift)
                let now = Date()
                // Ignore key-release flagsChanged when alphaShift didn't change within 120ms.
                if let prev = lastAlphaShiftFlag, prev == alphaShift,
                   now.timeIntervalSince(lastCapsLockFireAt) < 0.12 {
                    return true
                }
                lastAlphaShiftFlag = alphaShift
                lastCapsLockFireAt = now
                if shift && settings.forceAiKey == .shiftCapsLock {
                    cancelPendingTap()
                    DispatchQueue.main.async { self.onAction?(.forceAiConvert) }
                } else {
                    registerPrimaryTap()
                }
                return true
            }

        case .optionReturn:
            if type == .keyDown && keyCode == Self.returnKeyCode && option && !cmd && !ctrl {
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
                    rightOptionDown = true
                    rightOptionChorded = false
                } else if !isRightOpt && rightOptionDown {
                    rightOptionDown = false
                    if !rightOptionChorded {
                        registerPrimaryTap()
                    }
                    rightOptionChorded = false
                }
            }
        }

        return false
    }

    private func matchesForceAi(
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
            return keyCode == Self.capsLockKeyCode && shift && (type == .flagsChanged || type == .keyDown)
        }
    }

    /// Public entry for IMK controller fallback when Accessibility permission is
    /// not yet granted and `CGEventTap` cannot intercept Caps Lock.
    func registerPrimaryTapFromIMK() {
        registerPrimaryTap()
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
