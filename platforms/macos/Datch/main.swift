// Higen Datch — the 跟打 window, launched from Hime's preferences.
//
// A regular AppKit application with a single SwiftUI window. The process
// name is "Higen Datch"; the window carries the Chinese title. All typing
// state lives in the Rust practice session, reached through hime_practice.

import AppKit
import SwiftUI

final class DatchAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private var window: NSWindow!
    private var model: DatchModel!
    private var prefs: DatchPrefs!
    private var keyMonitor: Any?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)

        prefs = DatchPrefs()
        prefs.applyAppearance()
        model = DatchModel(prefs: prefs)

        let root = DatchRootView(model: model, prefs: prefs)
        let hosting = NSHostingView(rootView: root)
        let rect = NSRect(x: 0, y: 0, width: 1240, height: 900)
        window = NSWindow(contentRect: rect,
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered,
                          defer: false)
        window.title = "嗨跟打器(Higen Datch)"
        window.titlebarAppearsTransparent = true
        // The article keeps the height of five lines whatever the window does,
        // and the input keeps its height, so this is the smallest frame that
        // still shows both panes and the record card entire.
        window.minSize = NSSize(width: 1080, height: 900)
        window.contentView = hosting
        window.isReleasedWhenClosed = false
        window.delegate = self
        let autosaveKey = "NSWindow Frame HigenDatchWindow"
        let hasSavedFrame = UserDefaults.standard.object(forKey: autosaveKey) != nil
        window.setFrameAutosaveName("HigenDatchWindow")
        if !hasSavedFrame { window.center() }

        buildMenu()
        installKeyMonitor()

        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        model.boot()
    }

    func applicationWillTerminate(_ notification: Notification) {
        model?.shutdown()
        if let keyMonitor { NSEvent.removeMonitor(keyMonitor) }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { window.makeKeyAndOrderFront(nil) }
        return true
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        model?.syncSchemeIfNeeded()
    }

    func applicationDidResignActive(_ notification: Notification) {
        model?.dismissPopovers()
        model?.pauseIfRunning()
    }

    // MARK: - shortcuts

    private func installKeyMonitor() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown]) { [weak self] event in
            guard let self, event.window === self.window else { return event }
            return self.handle(event) ? nil : event
        }
    }

    /// Returns true when the event was consumed.
    private func handle(_ event: NSEvent) -> Bool {
        guard let model else { return false }
        let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let command = flags.contains(.command)
        let control = flags.contains(.control)
        let option = flags.contains(.option)
        let typingView = window.firstResponder as? DatchTextView
        let marked = typingView?.hasMarkedText() ?? false
        let typing = typingView != nil && ["ready", "running", "paused"].contains(model.status)

        if command {
            switch event.keyCode {
            case 9: // V
                model.loadClipboard()
                return true
            case 31: // O
                model.openManual()
                return true
            default:
                return false
            }
        }
        if control {
            if let chars = event.charactersIgnoringModifiers?.lowercased() {
                switch chars {
                case "l":
                    model.shuffle()
                    return true
                case "u":
                    model.previousParagraph()
                    return true
                case "p":
                    model.nextParagraph()
                    return true
                default:
                    break
                }
            }
            return false
        }
        if option { return false }

        if event.keyCode == 99 { // F3
            model.retry()
            return true
        }
        if event.keyCode == 53 { // Esc
            if marked { return false }
            model.togglePause()
            return true
        }
        if event.keyCode == 36 || event.keyCode == 76 { // Return / keypad Enter
            if marked { return false }
            if model.status == "paused" {
                model.resumeRun()
                return true
            }
            if model.status == "finished" {
                model.nextParagraph()
                return true
            }
            if typing {
                model.forwardKey("Enter")
            }
            return true
        }
        if event.keyCode == 48 { // Tab
            if typing {
                model.forwardKey("Tab", composing: marked)
                return true
            }
            return false
        }

        guard typing else { return false }
        if let name = Self.keyName(for: event) {
            model.forwardKey(name, composing: marked)
        }
        return false
    }

    private static func keyName(for event: NSEvent) -> String? {
        switch event.keyCode {
        case 51, 117: return "Backspace"
        case 36, 76: return "Enter"
        case 48: return "Tab"
        case 53: return "Escape"
        case 123: return "Left"
        case 124: return "Right"
        case 125: return "Down"
        case 126: return "Up"
        default:
            guard let chars = event.charactersIgnoringModifiers, let first = chars.first else {
                return nil
            }
            return String(first)
        }
    }

    // MARK: - menu

    private func buildMenu() {
        let mainMenu = NSMenu()

        let appItem = NSMenuItem()
        mainMenu.addItem(appItem)
        let appMenu = NSMenu()
        appItem.submenu = appMenu
        appMenu.addItem(withTitle: "关于 Higen Datch",
                        action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
                        keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "隐藏 Higen Datch",
                        action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        let hideOthers = NSMenuItem(title: "隐藏其他",
                                    action: #selector(NSApplication.hideOtherApplications(_:)),
                                    keyEquivalent: "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(hideOthers)
        appMenu.addItem(withTitle: "显示全部",
                        action: #selector(NSApplication.unhideAllApplications(_:)),
                        keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "退出 Higen Datch",
                        action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")

        let editItem = NSMenuItem()
        mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: "编辑")
        editItem.submenu = editMenu
        editMenu.addItem(withTitle: "撤销", action: Selector(("undo:")), keyEquivalent: "z")
        editMenu.addItem(withTitle: "重做", action: Selector(("redo:")), keyEquivalent: "Z")
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "剪切", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "拷贝", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "粘贴", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "全选", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")

        let windowItem = NSMenuItem()
        mainMenu.addItem(windowItem)
        let windowMenu = NSMenu(title: "窗口")
        windowItem.submenu = windowMenu
        windowMenu.addItem(withTitle: "最小化",
                           action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windowMenu.addItem(withTitle: "缩放",
                           action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        NSApp.windowsMenu = windowMenu

        NSApp.mainMenu = mainMenu
    }
}

let application = NSApplication.shared
let delegate = DatchAppDelegate()
application.delegate = delegate
application.run()
