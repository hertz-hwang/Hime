// Shell state for the 跟打 window. It forwards events to hime_practice and
// publishes the returned snapshot; the Rust session owns all typing state.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

enum DatchSheet: String, Identifiable {
    case manual
    case continueArticle

    var id: String { rawValue }
}

final class DatchPrefs: ObservableObject {
    private enum Key {
        static let hints = "datch.hints"
        static let ignoreSpaces = "datch.ignoreSpaces"
        static let fullWidth = "datch.fullWidthPunctuation"
        static let blockClipboard = "datch.blockClipboard"
        static let dark = "datch.darkAppearance"
        static let fontName = "datch.fontName"
        static let fontSize = "datch.fontSize"
        static let lineSpacing = "datch.lineSpacing"
        static let autoCopy = "datch.autoCopy"
    }

    @Published var showHints: Bool { didSet { store(showHints, Key.hints) } }
    @Published var ignoreSpaces: Bool { didSet { store(ignoreSpaces, Key.ignoreSpaces) } }
    @Published var fullWidthPunctuation: Bool { didSet { store(fullWidthPunctuation, Key.fullWidth) } }
    @Published var blockClipboard: Bool { didSet { store(blockClipboard, Key.blockClipboard) } }
    @Published var darkMode: Bool {
        didSet {
            store(darkMode, Key.dark)
            applyAppearance()
        }
    }
    @Published var fontName: String { didSet { store(fontName, Key.fontName) } }
    @Published var fontSize: Double { didSet { store(fontSize, Key.fontSize) } }
    @Published var lineSpacing: Double { didSet { store(lineSpacing, Key.lineSpacing) } }
    @Published var autoCopy: Bool { didSet { store(autoCopy, Key.autoCopy) } }

    private let defaults = UserDefaults.standard

    init() {
        showHints = defaults.object(forKey: Key.hints) as? Bool ?? false
        ignoreSpaces = defaults.object(forKey: Key.ignoreSpaces) as? Bool ?? true
        fullWidthPunctuation = defaults.object(forKey: Key.fullWidth) as? Bool ?? true
        blockClipboard = defaults.object(forKey: Key.blockClipboard) as? Bool ?? false
        darkMode = defaults.object(forKey: Key.dark) as? Bool ?? false
        fontName = defaults.string(forKey: Key.fontName) ?? "Kaiti SC"
        fontSize = defaults.object(forKey: Key.fontSize) as? Double ?? 28
        lineSpacing = defaults.object(forKey: Key.lineSpacing) as? Double ?? 11
        autoCopy = defaults.object(forKey: Key.autoCopy) as? Bool ?? false
    }

    private func store(_ value: Any, _ key: String) {
        defaults.set(value, forKey: key)
    }

    func applyAppearance() {
        NSApp.appearance = NSAppearance(named: darkMode ? .darkAqua : .aqua)
    }

    func resetStyle() {
        fontName = "Kaiti SC"
        fontSize = 28
        lineSpacing = 11
    }

    // The article fonts are `NSFont`s so the article layout can measure the
    // text it is about to draw with the very same font (see
    // `DatchArticleMetrics`); the `Font` views are drawn with are made here.

    var nsArticleFont: NSFont {
        NSFont(name: fontName, size: fontSize) ?? NSFont.systemFont(ofSize: fontSize)
    }

    var articleFont: Font {
        Font(nsArticleFont)
    }

    var inputFont: NSFont {
        NSFont.systemFont(ofSize: 21, weight: .regular)
    }

    var nsCodeFont: NSFont {
        .monospacedSystemFont(ofSize: max(9, fontSize * 0.33), weight: .regular)
    }

    var codeFont: Font {
        Font(nsCodeFont)
    }

    /// Font of a punctuation keycap, one step larger than a code string.
    var nsKeycapFont: NSFont {
        .monospacedSystemFont(ofSize: max(9, fontSize * 0.34), weight: .medium)
    }
}

final class DatchModel: ObservableObject {
    static let pageSize = 10

    @Published private(set) var snapshot: DatchSnapshot?
    @Published private(set) var records: [DatchRecord] = []
    @Published private(set) var recordsTotal = 0
    @Published private(set) var recordsOffset = 0
    @Published private(set) var progress: [DatchProgress] = []
    @Published var sheet: DatchSheet?
    @Published var showStyle = false
    @Published var showStatusMenu = false
    @Published var manualTitle = ""
    @Published var manualText = ""
    @Published var toast: String?
    @Published var focusToken = 0
    @Published var typingFocused = false
    @Published private(set) var schemeName = ""
    @Published private(set) var schemeDetail = "正在读取码表"
    @Published private(set) var dictionaryEntries: Int?

    let prefs: DatchPrefs
    private let api = DatchAPI()
    private var toastWork: DispatchWorkItem?
    private var timer: Timer?
    private var schemeObserver: NSObjectProtocol?
    private var activeSchemeDir: String?
    private var lastGeneration: UInt64 = 0
    private var lastStatus: String?
    private var lastMessage: String?
    init(prefs: DatchPrefs) {
        self.prefs = prefs
        self.schemeObserver = DistributedNotificationCenter.default().addObserver(
            forName: NSNotification.Name("com.hime.inputmethod.Hime.schemeChanged"),
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.syncSchemeIfNeeded(force: true)
        }
    }

    deinit {
        timer?.invalidate()
        if let schemeObserver {
            DistributedNotificationCenter.default().removeObserver(schemeObserver)
        }
    }

    var status: String { snapshot?.status ?? "empty" }
    var metrics: DatchMetrics { snapshot?.metrics ?? .zero }
    var isEmpty: Bool { snapshot == nil || snapshot?.status == "empty" }

    var page: Int { recordsOffset / Self.pageSize + 1 }
    var pageCount: Int { max(1, Int(ceil(Double(recordsTotal) / Double(Self.pageSize)))) }

    // MARK: lifecycle

    func boot() {
        apply(api.call("welcome"))
        loadRecords(offset: 0)
        resolveScheme()
        timer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            self?.tick()
        }
    }

    func shutdown() {
        timer?.invalidate()
        timer = nil
        _ = api.call("close")
        _ = hime_practice_save()
    }

    private func tick() {
        guard status == "running" else { return }
        if let state = api.call("state").state {
            snapshot = state
        }
    }

    // MARK: scheme table

    func syncSchemeIfNeeded(force: Bool = false) {
        let saved = DatchSchemeDiscovery.savedSchemeDir()
        if force || saved != activeSchemeDir {
            resolveScheme()
        }
    }

    private func resolveScheme() {
        let saved = DatchSchemeDiscovery.savedSchemeDir()
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let schemes = DatchSchemeDiscovery.scan()
            var ordered: [DatchScheme] = []
            if let saved, let match = schemes.first(where: { $0.dir == saved }) {
                ordered.append(match)
            }
            ordered += schemes.filter { $0.dir != saved && $0.type >= 2 }
            ordered += schemes.filter { $0.type <= 1 }

            var chosen: DatchScheme?
            var entries: Int?
            var savedFailed = false
            for scheme in ordered {
                var fields: [String: Any] = ["kind": scheme.type]
                if scheme.type >= 2 {
                    guard let table = scheme.table else {
                        if scheme.dir == saved { savedFailed = true }
                        continue
                    }
                    fields["table"] = table
                    fields["max_code"] = scheme.maxCode
                }
                let response = DatchAPI().call("configure", fields)
                if response.ok {
                    chosen = scheme
                    entries = response.entries
                    break
                }
                if scheme.dir == saved { savedFailed = true }
            }
            if chosen == nil {
                _ = DatchAPI().call("configure", ["kind": 0])
            }
            DispatchQueue.main.async {
                guard let self else { return }
                self.dictionaryEntries = entries
                self.activeSchemeDir = chosen?.dir
                if let chosen {
                    self.schemeName = chosen.name
                    if chosen.type >= 2 {
                        if let entries {
                            self.schemeDetail = "\(chosen.name) · \(Self.grouped(Int64(entries))) 条"
                        } else {
                            self.schemeDetail = chosen.name
                        }
                    } else {
                        self.schemeDetail = "\(chosen.name) · 拼音方案，无编码提示"
                    }
                    if savedFailed, let saved, chosen.dir != saved {
                        self.showToast("已改用「\(chosen.name)」的码表")
                    }
                } else {
                    self.schemeName = ""
                    self.schemeDetail = "未找到可用的方案码表"
                    if savedFailed { self.showToast("没能读取当前方案的码表") }
                }
                if let state = DatchAPI().call("state").state {
                    self.snapshot = state
                }
            }
        }
    }

    // MARK: requests

    func loadText(_ text: String, title: String? = nil) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            showToast("这段文字是空的")
            return
        }
        var fields: [String: Any] = [
            "text": text,
            "options": [
                "replace_spaces": prefs.ignoreSpaces,
                "replace_symbols": prefs.fullWidthPunctuation,
                "shuffle": false,
                "index": 0,
            ],
        ]
        if let title, !title.trimmingCharacters(in: .whitespaces).isEmpty {
            fields["title"] = title
        }
        if apply(api.call("load", fields)) {
            manualTitle = ""
            manualText = ""
            sheet = nil
        }
    }

    func loadClipboard() {
        guard !prefs.blockClipboard else {
            showToast("剪贴板访问已关闭")
            return
        }
        guard let text = NSPasteboard.general.string(forType: .string),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            showToast("剪贴板里没有文字")
            return
        }
        loadText(text)
    }

    func openManual() {
        manualTitle = ""
        manualText = ""
        sheet = .manual
    }

    func fillManualFromClipboard() {
        guard !prefs.blockClipboard else {
            showToast("剪贴板访问已关闭")
            return
        }
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else {
            showToast("剪贴板里没有文字")
            return
        }
        manualText = text
    }

    func submitManual() {
        guard !manualText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            showToast("先写入一段文字")
            return
        }
        loadText(manualText, title: manualTitle.isEmpty ? nil : manualTitle)
    }

    func importFile() {
        guard let text = DatchFiles.readText() else { return }
        loadText(text.text, title: text.title)
    }

    func importIntoManual() {
        guard let text = DatchFiles.readText() else { return }
        manualText = text.text
        if manualTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            manualTitle = text.title
        }
    }

    func retry() {
        apply(api.call("retry"))
    }

    func nextParagraph() {
        apply(api.call("next"))
    }

    func previousParagraph() {
        apply(api.call("previous"))
    }

    func shuffle() {
        apply(api.call("shuffle"))
    }

    func drill(_ kind: String) {
        apply(api.call("drill", ["kind": kind]))
    }

    /// Close the lightweight popovers when the app goes to the background.
    /// Sheets stay open: the user often switches away to copy source text.
    func dismissPopovers() {
        if showStyle { showStyle = false }
        if showStatusMenu { showStatusMenu = false }
    }

    func pauseIfRunning() {
        guard status == "running" else { return }
        apply(api.call("pause"))
    }

    func togglePause() {
        switch status {
        case "running": apply(api.call("pause"))
        case "paused": apply(api.call("resume"))
        default: break
        }
    }

    func resumeRun() {
        guard status == "paused" else { return }
        apply(api.call("resume"))
    }

    func forwardKey(_ name: String, composing: Bool = false) {
        guard ["ready", "running", "paused"].contains(status) else { return }
        apply(api.call("key", ["name": name, "composing": composing]))
    }

    func textChanged(_ text: String) {
        guard ["ready", "running", "paused"].contains(status) else { return }
        apply(api.call("text", ["text": text]))
    }

    // MARK: records and progress

    func loadRecords(offset: Int) {
        let clamped = max(0, offset)
        let response = api.call("records", ["offset": clamped, "limit": Self.pageSize])
        guard let page = response.records else {
            showToast(response.error ?? "记录读取失败")
            return
        }
        records = page.records
        recordsTotal = page.total
        recordsOffset = min(clamped, max(0, page.total - 1) / Self.pageSize * Self.pageSize)
    }

    func pageRecords(_ delta: Int) {
        let next = recordsOffset + delta * Self.pageSize
        guard next >= 0, next < max(recordsTotal, 1) else { return }
        loadRecords(offset: next)
    }

    func deleteRecord(_ id: UInt64) {
        let response = api.call("delete_record", ["id": id])
        if let page = response.records {
            records = page.records
            recordsTotal = page.total
            recordsOffset = 0
        }
        if let error = response.error, !response.ok { showToast(error) }
    }

    func refreshProgress() {
        let response = api.call("progress")
        if let list = response.progress {
            progress = list
        } else if let error = response.error {
            showToast(error)
        }
    }

    func openContinue() {
        refreshProgress()
        sheet = .continueArticle
    }

    func resumeProgress(_ item: DatchProgress) {
        if apply(api.call("resume_progress", ["id": item.id])) {
            sheet = nil
        }
    }

    // MARK: sharing

    func shareArticle() {
        guard !prefs.blockClipboard else {
            showToast("剪贴板访问已关闭")
            return
        }
        let response = api.call("share")
        if let text = response.text {
            copyToPasteboard(text)
            showToast("文章已复制")
        } else if let error = response.error {
            showToast(error)
        }
    }

    func copyResult(silent: Bool = false) {
        guard let state = snapshot else { return }
        let lines = [
            "嗨跟打器 · 本段成绩",
            "",
            "\(state.title.isEmpty ? "自由练习" : state.title) · 第 \(state.identity) 段",
            String(format: "速度 %.2f 字/分 · 击键 %.2f 键/秒 · 码长 %.2f", state.metrics.speed, state.metrics.keystroke, state.metrics.codeLength),
            "字数 \(state.chars) · 错字 \(state.wrongTotal) · 用时 \(String(format: "%.1f", Double(state.metrics.usedMs) / 1000)) 秒 · 键数 \(state.session.keys)",
            String(format: "键准 %.1f%%", state.metrics.accuracy) + " · 回改 \(state.session.replaces) · 打词 \(state.session.phrases)",
        ]
        copyToPasteboard(lines.joined(separator: "\n"))
        if !silent { showToast("成绩已复制") }
    }

    private func copyToPasteboard(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    // MARK: response handling

    @discardableResult
    func apply(_ response: DatchResponse) -> Bool {
        if !response.ok {
            showToast(response.error ?? "操作没有完成")
            return false
        }
        if let error = response.error { showToast(error) }
        if let state = response.state {
            let previousStatus = lastStatus
            snapshot = state
            if state.generation != lastGeneration {
                lastGeneration = state.generation
                if state.status != "finished" { focusToken += 1 }
            }
            if state.status == "finished" && previousStatus != "finished" {
                loadRecords(offset: 0)
                if prefs.autoCopy { copyResult(silent: true) }
            }
            if let message = state.message, message != lastMessage {
                showToast(message)
            }
            lastMessage = state.message
            lastStatus = state.status
        }
        if let page = response.records {
            records = page.records
            recordsTotal = page.total
        }
        if let list = response.progress {
            progress = list
        }
        return true
    }

    func showToast(_ message: String) {
        toastWork?.cancel()
        withAnimation(.easeOut(duration: 0.18)) { toast = message }
        let work = DispatchWorkItem { [weak self] in
            withAnimation(.easeIn(duration: 0.2)) { self?.toast = nil }
        }
        toastWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.6, execute: work)
    }

    // MARK: formatting

    static func grouped(_ value: Int64) -> String {
        let formatter = NumberFormatter()
        formatter.numberStyle = .decimal
        formatter.groupingSeparator = ","
        return formatter.string(from: NSNumber(value: value)) ?? String(value)
    }

    static func two(_ value: Double) -> String {
        String(format: "%.2f", value)
    }

    static func three(_ value: Double) -> String {
        String(format: "%.3f", value)
    }

    static func clock(_ milliseconds: UInt64) -> String {
        let seconds = Double(milliseconds) / 1000
        if seconds < 60 { return String(format: "%.1f", seconds) }
        return String(format: "%d:%04.1f", Int(seconds) / 60, seconds.truncatingRemainder(dividingBy: 60))
    }
}

enum DatchSchemeDiscovery {
    static func savedSchemeDir() -> String? {
        let suite = "com.hime.inputmethod.Hime" as CFString
        CFPreferencesAppSynchronize(suite)
        if let value = CFPreferencesCopyAppValue("schemeDir" as CFString, suite) as? String,
           !value.isEmpty {
            return value
        }
        return UserDefaults(suiteName: "com.hime.inputmethod.Hime")?.string(forKey: "schemeDir")
    }

    static func scan() -> [DatchScheme] {
        var bundledDirs: [String] = []
        let environment = ProcessInfo.processInfo.environment
        if let override = environment["HIME_SCHEMES_DIR"], !override.isEmpty {
            bundledDirs.append(override)
        }
        // The helper lives at Hime.app/Contents/Helpers/Higen Datch.app.
        let helper = Bundle.main.bundleURL
        let outer = helper.deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        bundledDirs.append(outer.appendingPathComponent("Contents/Resources/schemes").path)
        let installed = ("~/Library/Input Methods/Hime.app/Contents/Resources/schemes" as NSString)
            .expandingTildeInPath
        bundledDirs.append(installed)

        var userDir: String?
        if let ptr = hime_schemes_dir() {
            let dir = String(cString: ptr)
            hime_free_string(ptr)
            if !dir.isEmpty { userDir = dir }
        }
        if userDir == nil {
            userDir = ("~/.config/hime/schemes" as NSString).expandingTildeInPath
        }

        var byDir: [String: DatchScheme] = [:]
        var seenDirs = Set<String>()
        if let firstBundled = bundledDirs.first(where: { dir in
            let standardized = (dir as NSString).standardizingPath
            var isDirectory: ObjCBool = false
            return FileManager.default.fileExists(atPath: standardized, isDirectory: &isDirectory)
                && isDirectory.boolValue
        }) {
            let standardized = (firstBundled as NSString).standardizingPath
            seenDirs.insert(standardized)
            for scheme in scanOne(standardized) {
                byDir[scheme.dir] = scheme
            }
        }
        if let userDir {
            let standardized = (userDir as NSString).standardizingPath
            var isDirectory: ObjCBool = false
            if seenDirs.insert(standardized).inserted,
               FileManager.default.fileExists(atPath: standardized, isDirectory: &isDirectory),
               isDirectory.boolValue {
                for scheme in scanOne(standardized) {
                    byDir[scheme.dir] = scheme
                }
            }
        }
        return byDir.values.sorted { $0.dir < $1.dir }
    }

    private static func scanOne(_ dir: String) -> [DatchScheme] {
        dir.withCString { pointer in
            guard let raw = hime_scan_schemes(pointer) else { return [] }
            let json = String(cString: raw)
            hime_free_string(raw)
            guard let data = json.data(using: .utf8) else { return [] }
            let decoder = JSONDecoder()
            decoder.keyDecodingStrategy = .convertFromSnakeCase
            return (try? decoder.decode([DatchScheme].self, from: data)) ?? []
        }
    }
}

enum DatchFiles {
    struct LoadedText {
        let text: String
        let title: String
    }

    static func readText() -> LoadedText? {
        let panel = NSOpenPanel()
        panel.title = "选择练习文本"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.plainText, .text]
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        let data = (try? Data(contentsOf: url)) ?? Data()
        if let text = String(data: data, encoding: .utf8) {
            return LoadedText(text: text, title: url.deletingPathExtension().lastPathComponent)
        }
        let gb = String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(
            CFStringEncoding(CFStringEncodings.GB_18030_2000.rawValue)))
        if let text = String(data: data, encoding: gb) {
            return LoadedText(text: text, title: url.deletingPathExtension().lastPathComponent)
        }
        let alert = NSAlert()
        alert.messageText = "无法读取这份文件"
        alert.informativeText = "请选择 UTF-8 或 GB18030 编码的纯文本。"
        alert.alertStyle = .warning
        alert.runModal()
        return nil
    }
}
