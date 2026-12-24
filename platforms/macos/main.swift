// Hime input method — program entry point (SPEC_MACOS §1, §3.2).
//
// Starts the Rust engine on the bundled schemes (Resources/schemes) beside
// the user data folder (SPEC §5.2): the data folders are created, the
// persisted model override is replayed, then the selected scheme's table and
// metadata defaults come up and the persisted preferences are applied. Only
// after that the IMKServer is created and the run loop spins. The process
// stays alive as an IMK server (LSUIElement: no Dock icon, but it can show
// the preferences window).

import Carbon
import Cocoa
import InputMethodKit

private func registerAndEnableInputSource(at bundleURL: URL) -> Int32 {
    let bundlePath = bundleURL.path
    var isDir: ObjCBool = false
    guard FileManager.default.fileExists(atPath: bundlePath, isDirectory: &isDir),
          isDir.boolValue
    else {
        fputs("TISRegisterInputSource(\(bundlePath)): bundle directory not found\n", stderr)
        return 1
    }
    let regStatus = TISRegisterInputSource(bundleURL as CFURL)
    print("TISRegisterInputSource(\(bundlePath)): \(regStatus == noErr ? "ok" : "failed, OSStatus \(regStatus)")")
    if regStatus != noErr { return 1 }

    // The mode id is what System Settings lists; the app-level id may also
    // appear. Enable whichever of the two TIS actually exposes. The dedicated
    // `.Switchless` mode is registered with the bundle above and enabled on
    // demand when the user turns on Switchless mode so traditional users keep
    // a single Hime entry in their input-source cycle.
    let targets: Set<String> = [
        "com.hime.inputmethod.Hime",
        "com.hime.inputmethod.Hime.Hans",
    ]

    guard let listRef = TISCreateInputSourceList(nil, true)?.takeRetainedValue() as? [TISInputSource]
    else {
        fputs("TISCreateInputSourceList returned no list\n", stderr)
        return 1
    }

    func inputSourceID(_ source: TISInputSource) -> String? {
        guard let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return nil }
        return Unmanaged<CFString>.fromOpaque(ptr).takeUnretainedValue() as String
    }

    func isInputSourceEnabled(_ source: TISInputSource) -> Bool {
        guard let ptr = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsEnabled) else {
            return false
        }
        return CFBooleanGetValue(Unmanaged<CFBoolean>.fromOpaque(ptr).takeUnretainedValue())
    }

    var enabled: Set<String> = []
    var failed: Set<String> = []
    for source in listRef {
        guard let id = inputSourceID(source), targets.contains(id) else { continue }
        if isInputSourceEnabled(source) {
            print("TISEnableInputSource(\(id)): already enabled")
            enabled.insert(id)
            continue
        }
        let status = TISEnableInputSource(source)
        if status == noErr {
            print("TISEnableInputSource(\(id)): enabled")
            enabled.insert(id)
        } else {
            print("TISEnableInputSource(\(id)): failed, OSStatus \(status)")
            failed.insert(id)
        }
    }
    for id in targets.subtracting(enabled).subtracting(failed) {
        print("input source not registered in TIS list: \(id)")
    }
    return enabled.isEmpty ? 1 : 0
}

// Packaging & install helper mode: register and enable Hime's TIS input source
// without starting the Rust engine or IMKServer (used by the .pkg postinstall
// script on user Macs without Xcode Command Line Tools and by build.sh --install).
if let flagIndex = CommandLine.arguments.dropFirst().firstIndex(of: "--register-input-source") {
    let nextIndex = CommandLine.arguments.index(after: flagIndex)
    let explicitPath: String? =
        (nextIndex < CommandLine.arguments.endIndex && !CommandLine.arguments[nextIndex].hasPrefix("-"))
        ? CommandLine.arguments[nextIndex]
        : nil
    let bundleURL = explicitPath.map { URL(fileURLWithPath: $0) } ?? Bundle.main.bundleURL
    exit(registerAndEnableInputSource(at: bundleURL))
}

let connectionName = "Hime_1_Connection"
let bundleIdentifier = "com.hime.inputmethod.Hime"

guard let schemesDir = Bundle.main.path(forResource: "schemes", ofType: nil) else {
    fputs("Hime: schemes/ not found in bundle Resources\n", stderr)
    exit(1)
}
// Discovers the schemes, selects the persisted (or first) one, and hands the
// engine the persisted preferences (Preferences.swift); the candidate font
// size stays shell-side.
guard PreferencesModel.shared.startup(schemesDir: schemesDir) else {
    fputs("Hime: engine startup failed for the bundled schemes\n", stderr)
    exit(1)
}

// Reopening the app (open -a Hime) shows the preferences window. The
// delegate lives for the whole process, as NSApplication does not retain it.
let app = NSApplication.shared
let appDelegate = AppDelegate()
app.delegate = appDelegate

let server = IMKServer(name: connectionName, bundleIdentifier: bundleIdentifier)
guard server != nil else {
    fputs("Hime: failed to create IMKServer (\(connectionName))\n", stderr)
    exit(1)
}

// Startup banner: identifies the running build and proves the os_log path
// works — the Caps Lock field diagnostics (HimeInputController) depend on it.
let buildVersion = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "?"
NSLog("Hime %@: engine up, IMK server %@", buildVersion, connectionName)

app.run()
