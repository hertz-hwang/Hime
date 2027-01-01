// Shell state for the 跟打 window. It forwards events to hime_practice and
// publishes the returned snapshot; the Rust session owns all typing state.

import AppKit
import CryptoKit
import SwiftUI
import UniformTypeIdentifiers

enum DatchSheet: String, Identifiable {
    case compose
    case books
    case continueArticle
    case resultConfig

    var id: String { rawValue }
}

enum DatchResultField: String, CaseIterable, Identifiable {
    case identity
    case speed
    case keystroke
    case codeLength
    case idealLength
    case equivPerKey
    case chars
    case errors
    case usedTime
    case pauseTime
    case accuracy
    case balance
    case leftHand
    case rightHand
    case phraseChars
    case phraseRate
    case selective
    case replaces
    case keys
    case backspaces
    case enters
    case retry
    case firstTry
    case accuracyTip
    case noHints
    case hash
    case version

    var id: String { rawValue }

    var title: String {
        switch self {
        case .identity: return "段号"
        case .speed: return "速度"
        case .keystroke: return "击键"
        case .codeLength: return "码长"
        case .idealLength: return "理想码长"
        case .equivPerKey: return "键均当量"
        case .chars: return "字数"
        case .errors: return "错字"
        case .usedTime: return "用时"
        case .pauseTime: return "暂停时间"
        case .accuracy: return "键准"
        case .balance: return "键法"
        case .leftHand: return "左手"
        case .rightHand: return "右手"
        case .phraseChars: return "打词字数"
        case .phraseRate: return "打词率"
        case .selective: return "选重"
        case .replaces: return "回改"
        case .keys: return "键数"
        case .backspaces: return "退格"
        case .enters: return "回车"
        case .retry: return "重打"
        case .firstTry: return "首打等级提示"
        case .accuracyTip: return "键准等级提示"
        case .noHints: return "词提禁用提示"
        case .hash: return "校验码"
        case .version: return "版本"
        }
    }

    var isLocked: Bool {
        switch self {
        case .identity, .speed, .keystroke, .codeLength: return true
        default: return false
        }
    }

    static let defaultSelection: [String] = [
        "identity", "speed", "keystroke", "codeLength",
        "chars", "errors", "usedTime", "accuracy", "balance",
        "phraseRate", "selective", "firstTry", "accuracyTip", "noHints", "version",
    ]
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
        static let resultFields = "datch.resultFields"
        static let resultIMEnabled = "datch.resultInputMethodEnabled"
        static let resultIMName = "datch.resultInputMethodName"
        static let resultSigEnabled = "datch.resultSignatureEnabled"
        static let resultSigText = "datch.resultSignatureText"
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
    @Published var resultFields: [String] { didSet { store(resultFields, Key.resultFields) } }
    @Published var resultInputMethodEnabled: Bool { didSet { store(resultInputMethodEnabled, Key.resultIMEnabled) } }
    @Published var resultInputMethodName: String { didSet { store(resultInputMethodName, Key.resultIMName) } }
    @Published var resultSignatureEnabled: Bool { didSet { store(resultSignatureEnabled, Key.resultSigEnabled) } }
    @Published var resultSignatureText: String { didSet { store(resultSignatureText, Key.resultSigText) } }

    private let defaults = UserDefaults.standard

    init() {
        showHints = defaults.object(forKey: Key.hints) as? Bool ?? false
        ignoreSpaces = defaults.object(forKey: Key.ignoreSpaces) as? Bool ?? true
        fullWidthPunctuation = defaults.object(forKey: Key.fullWidth) as? Bool ?? true
        blockClipboard = defaults.object(forKey: Key.blockClipboard) as? Bool ?? false
        darkMode = defaults.object(forKey: Key.dark) as? Bool ?? false
        fontName = defaults.string(forKey: Key.fontName) ?? "Kaiti SC"
        fontSize = defaults.object(forKey: Key.fontSize) as? Double ?? 30
        lineSpacing = defaults.object(forKey: Key.lineSpacing) as? Double ?? 2
        autoCopy = defaults.object(forKey: Key.autoCopy) as? Bool ?? true
        resultFields = defaults.stringArray(forKey: Key.resultFields) ?? DatchResultField.defaultSelection
        resultInputMethodEnabled = defaults.object(forKey: Key.resultIMEnabled) as? Bool ?? false
        resultInputMethodName = defaults.string(forKey: Key.resultIMName) ?? ""
        resultSignatureEnabled = defaults.object(forKey: Key.resultSigEnabled) as? Bool ?? false
        resultSignatureText = defaults.string(forKey: Key.resultSigText) ?? ""
    }

    private func store(_ value: Any, _ key: String) {
        defaults.set(value, forKey: key)
    }

    func applyAppearance() {
        NSApp.appearance = NSAppearance(named: darkMode ? .darkAqua : .aqua)
    }

    func resetStyle() {
        fontName = "Kaiti SC"
        fontSize = 30
        lineSpacing = 2
    }

    func hasResultField(_ field: DatchResultField) -> Bool {
        field.isLocked || resultFields.contains(field.rawValue)
    }

    func toggleResultField(_ field: DatchResultField) {
        guard !field.isLocked else { return }
        if let idx = resultFields.firstIndex(of: field.rawValue) {
            resultFields.remove(at: idx)
        } else {
            resultFields.append(field.rawValue)
        }
    }

    func selectAllResultFields() {
        resultFields = DatchResultField.allCases.map(\.rawValue)
    }

    func resetResultFields() {
        resultFields = DatchResultField.defaultSelection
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
        nsArticleFont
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

enum DatchResultFormatter {
    static func format(record: DatchRecord, prefs: DatchPrefs, schemeName: String) -> String {
        let enabled = Set(prefs.resultFields)
        let label = record.label ?? "\(record.identity)"
        var parts: [String] = []

        for field in DatchResultField.allCases {
            guard field.isLocked || enabled.contains(field.rawValue) else { continue }
            switch field {
            case .identity:
                parts.append("第\(label)段")
            case .speed:
                parts.append("速度\(DatchModel.two(record.speed))")
            case .keystroke:
                parts.append("击键\(DatchModel.two(record.keystroke))")
            case .codeLength:
                parts.append("码长\(DatchModel.two(record.codeLength))")
            case .idealLength:
                parts.append("理论码长\(DatchModel.two(record.idealLength))")
            case .equivPerKey:
                let equiv = record.equivPerKey.map(DatchModel.three) ?? "—"
                parts.append("当量\(equiv)")
            case .chars:
                parts.append("字数\(record.chars)")
            case .errors:
                parts.append("错字\(record.errors)")
            case .usedTime:
                parts.append("用时\(formatResultTime(record.usedMs))")
            case .pauseTime:
                parts.append("暂停\(record.pauses)次\(formatResultTime(record.pauseMs))秒")
            case .accuracy:
                parts.append("键准\(DatchModel.two(record.accuracy))%")
            case .balance:
                parts.append("键法\(DatchModel.two(record.balance))%")
            case .leftHand:
                parts.append("左\(record.left)")
            case .rightHand:
                parts.append("右\(record.right)")
            case .phraseChars:
                parts.append("打词数\(record.phraseChars)")
            case .phraseRate:
                parts.append("打词\(DatchModel.two(record.phraseRate))%")
            case .selective:
                parts.append("选重\(record.selective)")
            case .replaces:
                parts.append("回改\(record.replaces)")
            case .keys:
                parts.append("键数\(record.keys)")
            case .backspaces:
                parts.append("退格\(record.backspaces)")
            case .enters:
                parts.append("回车\(record.enters)")
            case .retry:
                parts.append("重打\(record.retry)")
            case .firstTry:
                if record.retry == 0 {
                    parts.append("[首打\(speedRank(record.speed))]")
                }
            case .accuracyTip:
                if record.accuracy >= 90 {
                    parts.append("[\(accuracyRank(record.accuracy))]")
                }
            case .noHints:
                if !prefs.showHints {
                    parts.append("[词提禁用]")
                }
            case .hash:
                let raw = "\(label)-\(DatchModel.two(record.speed))-\(DatchModel.two(record.keystroke))-\(DatchModel.two(record.codeLength))"
                parts.append("校验\(shortDigest(raw))")
            case .version:
                let ver = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.2.2"
                parts.append("嗨跟打v\(ver)")
            }
        }

        if prefs.resultInputMethodEnabled {
            let trimmed = prefs.resultInputMethodName.trimmingCharacters(in: .whitespacesAndNewlines)
            let name = trimmed.isEmpty ? schemeName : trimmed
            if !name.isEmpty {
                parts.append("输入法:\(name)")
            }
        }
        if prefs.resultSignatureEnabled {
            let sig = prefs.resultSignatureText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !sig.isEmpty {
                parts.append("个性签名:\(sig)")
            }
        }
        return parts.joined(separator: " ").replacingOccurrences(of: "] [", with: "][")
    }

    static func samplePreview(prefs: DatchPrefs, schemeName: String) -> String {
        let sample = DatchRecord(
            id: 1,
            identity: 1,
            title: "示例段落",
            chars: 100,
            typed: 100,
            errors: 0,
            speed: 125.32,
            keystroke: 8.50,
            codeLength: 2.15,
            idealLength: 2.00,
            accuracy: 100.0,
            phraseChars: 24,
            phraseRate: 24.0,
            selective: 2,
            replaces: 0,
            backspaces: 0,
            enters: 0,
            balance: 94.50,
            left: 110,
            right: 105,
            keys: 215,
            usedMs: 47_880,
            pauses: 0,
            pauseMs: 0,
            equivPerKey: 1.245,
            label: nil,
            retry: 0,
            finishedSecs: 0
        )
        return format(record: sample, prefs: prefs, schemeName: schemeName)
    }

    private static func formatResultTime(_ ms: UInt64) -> String {
        let total = Double(ms) / 1000.0
        if total < 60 {
            return String(format: "%.3f", total)
        }
        let minutes = Int(total) / 60
        let seconds = total - Double(minutes * 60)
        return String(format: "%d:%06.3f", minutes, seconds)
    }

    private static func speedRank(_ speed: Double) -> String {
        switch speed {
        case ..<30: return "菜鸟"
        case 30..<60: return "新手"
        case 60..<90: return "熟手"
        case 90..<120: return "高手"
        case 120..<150: return "大师"
        case 150..<180: return "大神"
        case 180..<210: return "王者"
        default: return "传奇"
        }
    }

    private static func accuracyRank(_ accuracy: Double) -> String {
        if accuracy >= 100 { return "百准神仙" }
        if accuracy >= 99 { return "键准大神" }
        if accuracy >= 97 { return "键准大师" }
        if accuracy >= 95 { return "键准高手" }
        if accuracy >= 92 { return "键准熟手" }
        return "键准新手"
    }

    private static func shortDigest(_ input: String) -> String {
        let digest = SHA256.hash(data: Data(input.utf8))
        return digest.prefix(4).map { String(format: "%02x", $0) }.joined()
    }
}

final class DatchModel: ObservableObject {
    static let pageSize = 10

    @Published private(set) var snapshot: DatchSnapshot?
    @Published private(set) var records: [DatchRecord] = []
    @Published private(set) var recordsTotal = 0
    @Published private(set) var recordsOffset = 0
    @Published private(set) var progress: [DatchProgress] = []
    @Published private(set) var books: [DatchBook] = []
    @Published private(set) var articlesDir = ""
    @Published var criteria: DatchCriteria = .default
    @Published private(set) var lastFinishedRecord: DatchRecord?
    @Published var sheet: DatchSheet?
    @Published var showStyle = false
    @Published var showStatusMenu = false
    @Published var composeTitle = ""
    @Published var composeText = "" { didSet { clampComposeStart() } }
    @Published var composeFixedParagraphs = false { didSet { clampComposeStart() } }
    @Published var composeParagraphSize = 300 { didSet { clampComposeStart() } }
    @Published var composeStartParagraph = 1
    @Published var composeBuiltinKind = ""

    private func clampComposeStart() {
        let count = composeParagraphCount
        if composeStartParagraph > count {
            composeStartParagraph = max(1, count)
        } else if composeStartParagraph < 1 {
            composeStartParagraph = 1
        }
    }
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
    private var lastHandledRecordId: UInt64 = 0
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
            composeTitle = ""
            composeText = ""
            composeBuiltinKind = ""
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

    var composeCharCount: Int {
        composeText.reduce(into: 0) { count, ch in
            if !ch.isNewline { count += 1 }
        }
    }

    var composeParagraphCount: Int {
        if composeFixedParagraphs {
            let size = max(1, composeParagraphSize)
            return max(1, (max(1, composeCharCount) + size - 1) / size)
        }
        let blocks = composeText
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .components(separatedBy: "\n\n")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return max(1, blocks.count)
    }

    func openCompose() {
        composeTitle = ""
        composeText = ""
        composeFixedParagraphs = false
        composeParagraphSize = 300
        composeStartParagraph = 1
        composeBuiltinKind = ""
        sheet = .compose
    }

    func openBooks() {
        refreshBooks()
        sheet = .books
    }

    func openResultConfig() {
        showStyle = false
        sheet = .resultConfig
    }

    func loadBuiltinIntoCompose(_ kind: String) {
        if kind.isEmpty {
            composeBuiltinKind = ""
            composeTitle = ""
            composeText = ""
            composeFixedParagraphs = false
            composeParagraphSize = 300
            composeStartParagraph = 1
            return
        }
        let response = api.call("builtin_text", ["kind": kind])
        guard response.ok, let text = response.text else {
            showToast(response.error ?? "读取内置练习失败")
            return
        }
        composeBuiltinKind = kind
        composeTitle = response.title ?? ""
        composeText = text
        composeStartParagraph = 1
        if ["front", "middle", "end"].contains(kind) {
            composeFixedParagraphs = true
            composeParagraphSize = 10
        } else {
            composeFixedParagraphs = false
            composeParagraphSize = 300
        }
    }

    func shuffleComposeText() {
        let chars = Array(composeText.filter { !$0.isNewline }).shuffled()
        composeText = String(chars)
        composeBuiltinKind = ""
    }

    func fillComposeFromClipboard() {
        guard !prefs.blockClipboard else {
            showToast("剪贴板访问已关闭")
            return
        }
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else {
            showToast("剪贴板里没有文字")
            return
        }
        composeBuiltinKind = ""
        composeText = text
    }

    func importIntoCompose() {
        guard let loaded = DatchFiles.readText() else { return }
        composeBuiltinKind = ""
        composeText = loaded.text
        if composeTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            composeTitle = loaded.title
        }
    }

    func submitCompose(fullText: Bool = false) {
        guard !composeText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            showToast("先写入一段文字")
            return
        }
        let paragraphSize: Int
        if fullText {
            paragraphSize = max(1, composeCharCount)
        } else if composeFixedParagraphs {
            paragraphSize = max(1, composeParagraphSize)
        } else {
            paragraphSize = 0
        }
        let startIndex = fullText ? 0 : max(0, composeStartParagraph - 1)
        let shuffleAll = !fullText && ["front", "middle", "end"].contains(composeBuiltinKind)
        var fields: [String: Any] = [
            "text": composeText,
            "options": [
                "replace_spaces": prefs.ignoreSpaces,
                "replace_symbols": prefs.fullWidthPunctuation,
                "paragraph_size": paragraphSize,
                "shuffle_all": shuffleAll,
                "index": startIndex,
            ],
        ]
        let trimmedTitle = composeTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedTitle.isEmpty {
            fields["title"] = trimmedTitle
        }
        if apply(api.call("load", fields)) {
            composeTitle = ""
            composeText = ""
            composeBuiltinKind = ""
            sheet = nil
        }
    }

    func importFile() {
        guard let text = DatchFiles.readText() else { return }
        loadText(text.text, title: text.title)
    }

    func updateCriteria(_ updated: DatchCriteria) {
        criteria = updated
        apply(api.call("set_criteria", [
            "criteria": [
                "enabled": updated.enabled,
                "speed": updated.speed,
                "keystroke": updated.keystroke,
                "accuracy": updated.accuracy,
                "target_count": max(1, updated.targetCount),
                "action": updated.action,
            ],
        ]))
    }

    func refreshBooks() {
        apply(api.call("books"))
    }

    func uploadBook() {
        guard let loaded = DatchFiles.readText() else { return }
        uploadBook(title: loaded.title, text: loaded.text)
    }

    func uploadBook(url: URL) {
        guard let loaded = DatchFiles.readText(at: url) else { return }
        uploadBook(title: loaded.title, text: loaded.text)
    }

    func uploadBook(title: String, text: String, paragraphSize: Int = 300) {
        if apply(api.call("upload_book", [
            "title": title,
            "text": text,
            "paragraph_size": max(1, paragraphSize),
        ])) {
            showToast("已保存《\(title)》")
        }
    }

    func updateBook(fileName: String, paragraphSize: Int, startParagraph: Int) {
        if apply(api.call("update_book", [
            "file_name": fileName,
            "paragraph_size": max(1, paragraphSize),
            "start_paragraph": max(0, startParagraph),
        ])) {
            showToast("书籍参数已更新")
        }
    }

    func deleteBook(_ fileName: String) {
        apply(api.call("delete_book", ["file_name": fileName]))
    }

    func startBook(_ book: DatchBook, shuffleAll: Bool = false) {
        if apply(api.call("start_book", [
            "file_name": book.fileName,
            "paragraph_size": book.paragraphSize,
            "start_paragraph": book.currentParagraph,
            "shuffle_all": shuffleAll,
            "options": [
                "replace_spaces": prefs.ignoreSpaces,
                "replace_symbols": prefs.fullWidthPunctuation,
            ],
        ])) {
            sheet = nil
        }
    }

    func openArticlesFolder() {
        if articlesDir.isEmpty { refreshBooks() }
        guard !articlesDir.isEmpty else { return }
        let url = URL(fileURLWithPath: articlesDir)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        NSWorkspace.shared.open(url)
    }

    func loadRandomArticle() {
        drill("random_article")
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
        apply(api.call("drill", [
            "kind": kind,
            "options": [
                "replace_spaces": prefs.ignoreSpaces,
                "replace_symbols": prefs.fullWidthPunctuation,
            ],
        ]))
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
        if let finished = lastFinishedRecord,
           finished.identity == snapshot?.identity || snapshot?.status != "finished" {
            copyRecord(finished, silent: silent)
            return
        }
        if let first = records.first, first.identity == snapshot?.identity {
            copyRecord(first, silent: silent)
            return
        }
        guard let state = snapshot else { return }
        let fallback = DatchRecord(
            id: 0,
            identity: state.identity,
            title: state.title,
            chars: state.chars,
            typed: state.metrics.typed,
            errors: state.wrongTotal,
            speed: state.metrics.speed,
            keystroke: state.metrics.keystroke,
            codeLength: state.metrics.codeLength,
            idealLength: state.idealLength ?? 0,
            accuracy: state.metrics.accuracy,
            phraseChars: state.session.phraseChars,
            phraseRate: state.metrics.phraseRate,
            selective: state.session.selective,
            replaces: state.session.replaces,
            backspaces: state.session.backspaces,
            enters: state.session.enters,
            balance: state.session.balance,
            left: state.session.left,
            right: state.session.right,
            keys: state.session.keys,
            usedMs: state.metrics.usedMs,
            pauses: state.session.pauses,
            pauseMs: state.session.pauseMs,
            equivPerKey: state.metrics.equivPerKey,
            label: state.markerParagraph,
            retry: state.retry,
            finishedSecs: 0
        )
        copyRecord(fallback, silent: silent)
    }

    func copyRecord(_ record: DatchRecord, silent: Bool = false) {
        let formatted = DatchResultFormatter.format(
            record: record,
            prefs: prefs,
            schemeName: schemeName
        )
        copyToPasteboard(formatted)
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
            snapshot = state
            if state.criteria != criteria {
                criteria = state.criteria
            }
            if state.generation != lastGeneration {
                lastGeneration = state.generation
                if state.status != "finished" { focusToken += 1 }
            }
            if let message = state.message, message != lastMessage {
                showToast(message)
            }
            lastMessage = state.message
        }
        if let record = response.finishedRecord, record.id != lastHandledRecordId {
            lastHandledRecordId = record.id
            lastFinishedRecord = record
            loadRecords(offset: 0)
            if prefs.autoCopy {
                copyRecord(record, silent: true)
            }
        }
        if let page = response.records {
            records = page.records
            recordsTotal = page.total
        }
        if let list = response.progress {
            progress = list
        }
        if let list = response.books {
            books = list
        }
        if let dir = response.articlesDir {
            articlesDir = dir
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
        let userInstalled = ("~/Library/Input Methods/Hime.app/Contents/Resources/schemes" as NSString)
            .expandingTildeInPath
        bundledDirs.append(userInstalled)
        bundledDirs.append("/Library/Input Methods/Hime.app/Contents/Resources/schemes")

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
        return readText(at: url)
    }

    static func readText(at url: URL) -> LoadedText? {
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
