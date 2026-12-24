// Hime macOS Switchless mode — stateless Swift Codable mirrors and C-ABI bridge
// to `hime_switchless_dispatch` (crates/hime-core/src/switchless).

import Foundation

enum SwitchlessTriggerKey: String, Codable, CaseIterable, Identifiable {
    case capsLock = "caps_lock"
    case optionReturn = "option_return"
    case rightOption = "right_option"
    case ctrlSpace = "ctrl_space"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .capsLock: return "Caps Lock（仿 UnimeType，默认）"
        case .optionReturn: return "Option + Return (⌥↩)"
        case .rightOption: return "右 Option 轻按"
        case .ctrlSpace: return "Control + Space (⌃Space)"
        }
    }

    var shortLabel: String {
        switch self {
        case .capsLock: return "Caps Lock"
        case .optionReturn: return "⌥↩"
        case .rightOption: return "右 ⌥"
        case .ctrlSpace: return "⌃Space"
        }
    }
}

enum SwitchlessForceAiKey: String, Codable, CaseIterable, Identifiable {
    case optionReturn = "option_return"
    case shiftCapsLock = "shift_caps_lock"
    case ctrlReturn = "ctrl_return"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .optionReturn: return "Option + Return (⌥↩)"
        case .shiftCapsLock: return "Shift + Caps Lock"
        case .ctrlReturn: return "Control + Return (⌃↩)"
        }
    }
}

enum SwitchlessRoutingMode: String, Codable, CaseIterable, Identifiable {
    case smartAuto = "smart_auto"
    case alwaysByok = "always_byok"
    case localOnly = "local_only"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .smartAuto: return "智能分流（推荐）"
        case .alwaysByok: return "始终走 BYOK"
        case .localOnly: return "仅本地 0ms"
        }
    }
}

enum SwitchlessByokProtocol: String, Codable, CaseIterable, Identifiable {
    case openAiChat = "openai_chat"
    case unimeTypeShortV3 = "unimetype_short_v3"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .openAiChat: return "OpenAI 兼容 Chat（通用云端 / 本地模型）"
        case .unimeTypeShortV3: return "UnimeType short-v3（开源本地转写小模型）"
        }
    }
}

enum SwitchlessActionKind: String, Codable {
    case convert
    case polish
    case translate
    case explain
    case reply

    var busyTitle: String {
        switch self {
        case .convert: return "AI 转换中…"
        case .polish: return "AI 润色中…"
        case .translate: return "AI 翻译中…"
        case .explain: return "AI 解释中…"
        case .reply: return "AI 生成回复中…"
        }
    }
}

struct SwitchlessCategoryPalette: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let items: [String]
}

struct SwitchlessTranslateTarget: Codable, Equatable, Identifiable {
    let id: String
    let label: String
    let promptName: String

    enum CodingKeys: String, CodingKey {
        case id
        case label
        case promptName = "prompt_name"
    }
}

struct SwitchlessToneBucket: Codable, Equatable, Identifiable {
    let tone: Int
    let label: String
    let chars: [String]

    var id: Int { tone }
}

struct SwitchlessSyllableSlot: Codable, Equatable, Identifiable {
    let charIndex: Int?
    let currentChar: String
    let pinyin: String
    let tones: [SwitchlessToneBucket]

    var id: String { "\(charIndex ?? -1)-\(pinyin)" }

    enum CodingKeys: String, CodingKey {
        case charIndex = "char_index"
        case currentChar = "current_char"
        case pinyin
        case tones
    }
}

struct SwitchlessInspectResult: Codable, Equatable {
    let targetText: String
    let expectedOriginal: String
    let replaceUtf16Len: Int
    let fromSelection: Bool
    let schemeLabel: String
    let charPickerTitle: String
    let charPickerHint: String
    let canRevert: Bool
    let syllables: [SwitchlessSyllableSlot]
    let candidates: [String]
    let simplified: String
    let traditional: String
    var memoryEntries: [String]

    enum CodingKeys: String, CodingKey {
        case targetText = "target_text"
        case expectedOriginal = "expected_original"
        case replaceUtf16Len = "replace_utf16_len"
        case fromSelection = "from_selection"
        case schemeLabel = "scheme_label"
        case charPickerTitle = "char_picker_title"
        case charPickerHint = "char_picker_hint"
        case canRevert = "can_revert"
        case syllables
        case candidates
        case simplified
        case traditional
        case memoryEntries = "memory_entries"
    }

    static let empty = SwitchlessInspectResult(
        targetText: "",
        expectedOriginal: "",
        replaceUtf16Len: 0,
        fromSelection: false,
        schemeLabel: "全拼",
        charPickerTitle: "拼音选字",
        charPickerHint: "选中或输入编码或中文后双击触发键，即可按当前方案选字",
        canRevert: false,
        syllables: [],
        candidates: [],
        simplified: "",
        traditional: "",
        memoryEntries: []
    )
}

struct SwitchlessInspectResponse: Decodable {
    let ok: Bool
    let error: String?
    let inspect: SwitchlessInspectResult?
}

struct SwitchlessMemoryResponse: Decodable {
    let ok: Bool
    let error: String?
    let entries: [String]?
}

struct SwitchlessPolishOption: Codable, Equatable, Identifiable {
    let slot: Int
    let label: String
    let text: String

    var id: Int { slot }
}

struct SwitchlessSettings: Codable, Equatable {
    var enabled: Bool = false
    var showLivePreview: Bool = true
    var triggerKey: SwitchlessTriggerKey = .capsLock
    var forceAiKey: SwitchlessForceAiKey = .optionReturn
    var doubleTapMenu: Bool = true
    var doubleTapWindowMs: Int = 220
    var routingMode: SwitchlessRoutingMode = .smartAuto
    var protocolKind: SwitchlessByokProtocol = .openAiChat
    var endpoint: String = ""
    var apiKey: String = ""
    var model: String = ""
    var timeoutSeconds: Int = 15
    var targetLanguages: [String] = ["zh-Hans", "ja"]
    var contextChars: Int = 100
    var privacyMasking: Bool = true
    var smartPunctuation: Bool = true
    var autoSpace: Bool = true
    var polishPrompt: String = ""

    enum CodingKeys: String, CodingKey {
        case enabled
        case showLivePreview = "show_live_preview"
        case triggerKey = "trigger_key"
        case forceAiKey = "force_ai_key"
        case doubleTapMenu = "double_tap_menu"
        case doubleTapWindowMs = "double_tap_window_ms"
        case routingMode = "routing_mode"
        case protocolKind = "protocol"
        case endpoint
        case apiKey = "api_key"
        case model
        case timeoutSeconds = "timeout_seconds"
        case targetLanguages = "target_languages"
        case contextChars = "context_chars"
        case privacyMasking = "privacy_masking"
        case smartPunctuation = "smart_punctuation"
        case autoSpace = "auto_space"
        case polishPrompt = "polish_prompt"
    }

    var hasByokConfigured: Bool {
        !endpoint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

struct SwitchlessLanguageSpec: Codable, Identifiable, Equatable {
    let id: String
    let name: String
    let nativeName: String
    let inputHint: String
    let shortV3Mode: String

    enum CodingKeys: String, CodingKey {
        case id
        case name
        case nativeName = "native_name"
        case inputHint = "input_hint"
        case shortV3Mode = "short_v3_mode"
    }
}

struct SwitchlessByokPreset: Codable, Identifiable, Equatable {
    let id: String
    let label: String
    let endpoint: String
    let model: String
    let protocolKind: SwitchlessByokProtocol
    let requiresKey: Bool

    enum CodingKeys: String, CodingKey {
        case id
        case label
        case endpoint
        case model
        case protocolKind = "protocol"
        case requiresKey = "requires_key"
    }
}

struct SwitchlessSettingsResponse: Decodable {
    let ok: Bool
    let error: String?
    let settings: SwitchlessSettings?
    let languages: [SwitchlessLanguageSpec]?
    let presets: [SwitchlessByokPreset]?
    let quickPunctuation: [String]?
    let quickEmojis: [String]?
    let punctuationCategories: [SwitchlessCategoryPalette]?
    let emojiCategories: [SwitchlessCategoryPalette]?
    let translateTargets: [SwitchlessTranslateTarget]?
    let chatUrl: String?
    let modelsUrl: String?
    let settingsPath: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case error
        case settings
        case languages
        case presets
        case quickPunctuation = "quick_punctuation"
        case quickEmojis = "quick_emojis"
        case punctuationCategories = "punctuation_categories"
        case emojiCategories = "emoji_categories"
        case translateTargets = "translate_targets"
        case chatUrl = "chat_url"
        case modelsUrl = "models_url"
        case settingsPath = "settings_path"
    }
}

struct SwitchlessHttpHeader: Decodable {
    let name: String
    let value: String

    init(from decoder: Decoder) throws {
        var container = try decoder.unkeyedContainer()
        name = try container.decode(String.self)
        value = try container.decode(String.self)
    }
}

struct SwitchlessHttpRequest: Decodable {
    let url: String
    let method: String
    let headers: [SwitchlessHttpHeader]
    let body: String
    let timeoutSeconds: Int

    enum CodingKeys: String, CodingKey {
        case url
        case method
        case headers
        case body
        case timeoutSeconds = "timeout_seconds"
    }
}

struct SwitchlessPrepareOutcome: Decodable {
    let mode: String
    let reason: String?
    let requestId: UInt64?
    let action: SwitchlessActionKind?
    let replaceUtf16Len: Int?
    let expectedOriginal: String?
    let commitText: String?
    let fromSelection: Bool?
    let canRevert: Bool?
    let notice: String?
    let http: SwitchlessHttpRequest?

    enum CodingKeys: String, CodingKey {
        case mode
        case reason
        case requestId = "request_id"
        case action
        case replaceUtf16Len = "replace_utf16_len"
        case expectedOriginal = "expected_original"
        case commitText = "commit_text"
        case fromSelection = "from_selection"
        case canRevert = "can_revert"
        case notice
        case http
    }
}

struct SwitchlessPrepareResponse: Decodable {
    let ok: Bool
    let error: String?
    let outcome: SwitchlessPrepareOutcome?
    let preview: SwitchlessPreview?
}

struct SwitchlessApplyOutcome: Decodable {
    let action: SwitchlessActionKind?
    let replaceUtf16Len: Int
    let expectedOriginal: String
    let commitText: String
    let fromSelection: Bool
    let canRevert: Bool
    let polishOptions: [SwitchlessPolishOption]?
    let explanation: String?
    let replyOptions: [String]?

    enum CodingKeys: String, CodingKey {
        case action
        case replaceUtf16Len = "replace_utf16_len"
        case expectedOriginal = "expected_original"
        case commitText = "commit_text"
        case fromSelection = "from_selection"
        case canRevert = "can_revert"
        case polishOptions = "polish_options"
        case explanation
        case replyOptions = "reply_options"
    }
}

struct SwitchlessApplyResponse: Decodable {
    let ok: Bool
    let error: String?
    let applied: SwitchlessApplyOutcome?
    let preview: SwitchlessPreview?
}

struct SwitchlessRevertOutcome: Decodable {
    let replaceUtf16Len: Int
    let expectedCommitted: String
    let restoreText: String
    let canRevert: Bool

    enum CodingKeys: String, CodingKey {
        case replaceUtf16Len = "replace_utf16_len"
        case expectedCommitted = "expected_committed"
        case restoreText = "restore_text"
        case canRevert = "can_revert"
    }
}

struct SwitchlessRevertResponse: Decodable {
    let ok: Bool
    let error: String?
    let reverted: SwitchlessRevertOutcome?
    let preview: SwitchlessPreview?
}

struct SwitchlessPreviewResponse: Decodable {
    let ok: Bool
    let error: String?
    let preview: SwitchlessPreview?
}

struct SwitchlessResolveUrlsResponse: Decodable {
    let ok: Bool
    let chatUrl: String?
    let modelsUrl: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case chatUrl = "chat_url"
        case modelsUrl = "models_url"
    }
}

enum SwitchlessFFI {
    private static func dispatchRaw(_ payload: [String: Any]) -> Data? {
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let str = String(data: data, encoding: .utf8)
        else { return nil }
        guard let ptr = str.withCString({ hime_switchless_dispatch($0) }) else {
            return nil
        }
        defer { hime_free_string(ptr) }
        return String(cString: ptr).data(using: .utf8)
    }

    static func getSettings() -> SwitchlessSettingsResponse? {
        guard let data = dispatchRaw(["op": "get_settings"]) else { return nil }
        return try? JSONDecoder().decode(SwitchlessSettingsResponse.self, from: data)
    }

    static func setSettings(_ settings: SwitchlessSettings) -> SwitchlessSettingsResponse? {
        guard let encoded = try? JSONEncoder().encode(settings),
              let dict = try? JSONSerialization.jsonObject(with: encoded) as? [String: Any],
              let data = dispatchRaw(["op": "set_settings", "settings": dict])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessSettingsResponse.self, from: data)
    }

    static func setEnabled(_ enabled: Bool) -> SwitchlessSettingsResponse? {
        guard let data = dispatchRaw(["op": "set_enabled", "enabled": enabled]) else { return nil }
        return try? JSONDecoder().decode(SwitchlessSettingsResponse.self, from: data)
    }

    static func preview(sessionId: UInt64) -> SwitchlessPreview? {
        guard sessionId != 0,
              let data = dispatchRaw(["op": "preview", "session_id": sessionId]),
              let resp = try? JSONDecoder().decode(SwitchlessPreviewResponse.self, from: data)
        else { return nil }
        return resp.preview
    }

    static func reset(sessionId: UInt64, keepRevert: Bool = true) -> SwitchlessPreview? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "reset",
                "session_id": sessionId,
                "keep_revert": keepRevert,
              ]),
              let resp = try? JSONDecoder().decode(SwitchlessPreviewResponse.self, from: data)
        else { return nil }
        return resp.preview
    }

    static func pickCandidate(sessionId: UInt64, index: Int) -> SwitchlessApplyResponse? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "pick_candidate",
                "session_id": sessionId,
                "index": index,
              ])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessApplyResponse.self, from: data)
    }

    static func pickPolishOption(sessionId: UInt64, index: Int) -> SwitchlessApplyResponse? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "pick_polish_option",
                "session_id": sessionId,
                "index": index,
              ])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessApplyResponse.self, from: data)
    }

    static func prepareConvert(
        sessionId: UInt64,
        forceAi: Bool,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?,
        appName: String? = nil,
        bundleId: String? = nil
    ) -> SwitchlessPrepareResponse? {
        guard sessionId != 0 else { return nil }
        var payload: [String: Any] = [
            "op": "prepare_convert",
            "session_id": sessionId,
            "force_ai": forceAi,
        ]
        if let selectedText, !selectedText.isEmpty { payload["selected_text"] = selectedText }
        if let contextBefore, !contextBefore.isEmpty { payload["context_before"] = contextBefore }
        if let hostBefore, !hostBefore.isEmpty { payload["host_before"] = hostBefore }
        if let appName, !appName.isEmpty { payload["app_name"] = appName }
        if let bundleId, !bundleId.isEmpty { payload["bundle_id"] = bundleId }
        guard let data = dispatchRaw(payload) else { return nil }
        return try? JSONDecoder().decode(SwitchlessPrepareResponse.self, from: data)
    }

    static func preparePolish(
        sessionId: UInt64,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?
    ) -> SwitchlessPrepareResponse? {
        guard sessionId != 0 else { return nil }
        var payload: [String: Any] = [
            "op": "prepare_polish",
            "session_id": sessionId,
        ]
        if let selectedText, !selectedText.isEmpty { payload["selected_text"] = selectedText }
        if let contextBefore, !contextBefore.isEmpty { payload["context_before"] = contextBefore }
        if let hostBefore, !hostBefore.isEmpty { payload["host_before"] = hostBefore }
        guard let data = dispatchRaw(payload) else { return nil }
        return try? JSONDecoder().decode(SwitchlessPrepareResponse.self, from: data)
    }

    static func inspectText(
        sessionId: UInt64,
        selectedText: String?,
        hostBefore: String?
    ) -> SwitchlessInspectResult? {
        guard sessionId != 0 else { return nil }
        var payload: [String: Any] = [
            "op": "inspect_text",
            "session_id": sessionId,
        ]
        if let selectedText, !selectedText.isEmpty { payload["selected_text"] = selectedText }
        if let hostBefore, !hostBefore.isEmpty { payload["host_before"] = hostBefore }
        guard let data = dispatchRaw(payload),
              let resp = try? JSONDecoder().decode(SwitchlessInspectResponse.self, from: data),
              resp.ok
        else { return nil }
        return resp.inspect
    }

    static func applyLocal(
        sessionId: UInt64,
        expectedOriginal: String,
        commitText: String,
        fromSelection: Bool
    ) -> SwitchlessApplyResponse? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "apply_local",
                "session_id": sessionId,
                "expected_original": expectedOriginal,
                "commit_text": commitText,
                "from_selection": fromSelection,
              ])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessApplyResponse.self, from: data)
    }

    static func memoryAdd(sessionId: UInt64, text: String) -> [String]? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "memory_add",
                "session_id": sessionId,
                "text": text,
              ]),
              let resp = try? JSONDecoder().decode(SwitchlessMemoryResponse.self, from: data),
              resp.ok
        else { return nil }
        return resp.entries
    }

    static func memoryRemove(text: String) -> [String]? {
        guard let data = dispatchRaw([
            "op": "memory_remove",
            "text": text,
        ]),
              let resp = try? JSONDecoder().decode(SwitchlessMemoryResponse.self, from: data),
              resp.ok
        else { return nil }
        return resp.entries
    }

    static func prepareTranslate(
        sessionId: UInt64,
        targetLang: String,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?
    ) -> SwitchlessPrepareResponse? {
        guard sessionId != 0 else { return nil }
        var payload: [String: Any] = [
            "op": "prepare_translate",
            "session_id": sessionId,
            "target_lang": targetLang,
        ]
        if let selectedText, !selectedText.isEmpty { payload["selected_text"] = selectedText }
        if let contextBefore, !contextBefore.isEmpty { payload["context_before"] = contextBefore }
        if let hostBefore, !hostBefore.isEmpty { payload["host_before"] = hostBefore }
        guard let data = dispatchRaw(payload) else { return nil }
        return try? JSONDecoder().decode(SwitchlessPrepareResponse.self, from: data)
    }

    static func prepareExplain(
        sessionId: UInt64,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?,
        appName: String? = nil,
        outputLang: String? = nil,
        replyMode: Bool = false,
        explicitText: String? = nil
    ) -> SwitchlessPrepareResponse? {
        guard sessionId != 0 else { return nil }
        var payload: [String: Any] = [
            "op": "prepare_explain",
            "session_id": sessionId,
        ]
        if let selectedText, !selectedText.isEmpty { payload["selected_text"] = selectedText }
        if let contextBefore, !contextBefore.isEmpty { payload["context_before"] = contextBefore }
        if let hostBefore, !hostBefore.isEmpty { payload["host_before"] = hostBefore }
        if let appName, !appName.isEmpty { payload["app_name"] = appName }
        if let outputLang, !outputLang.isEmpty { payload["output_lang"] = outputLang }
        if replyMode { payload["mode"] = "reply" }
        if let explicitText, !explicitText.isEmpty { payload["explicit_text"] = explicitText }
        guard let data = dispatchRaw(payload) else { return nil }
        return try? JSONDecoder().decode(SwitchlessPrepareResponse.self, from: data)
    }

    static func completeRemote(
        sessionId: UInt64,
        requestId: UInt64,
        rawResponse: String
    ) -> SwitchlessApplyResponse? {
        guard sessionId != 0,
              let data = dispatchRaw([
                "op": "complete_remote",
                "session_id": sessionId,
                "request_id": requestId,
                "raw_response": rawResponse,
              ])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessApplyResponse.self, from: data)
    }

    static func cancelRemote(sessionId: UInt64, requestId: UInt64? = nil) {
        guard sessionId != 0 else { return }
        var payload: [String: Any] = [
            "op": "cancel_remote",
            "session_id": sessionId,
        ]
        if let requestId { payload["request_id"] = requestId }
        _ = dispatchRaw(payload)
    }

    static func revert(sessionId: UInt64) -> SwitchlessRevertResponse? {
        guard sessionId != 0,
              let data = dispatchRaw(["op": "revert", "session_id": sessionId])
        else { return nil }
        return try? JSONDecoder().decode(SwitchlessRevertResponse.self, from: data)
    }

    static func resolveUrls(endpoint: String) -> (chatUrl: String, modelsUrl: String) {
        guard let data = dispatchRaw(["op": "resolve_urls", "endpoint": endpoint]),
              let resp = try? JSONDecoder().decode(SwitchlessResolveUrlsResponse.self, from: data)
        else { return ("", "") }
        return (resp.chatUrl ?? "", resp.modelsUrl ?? "")
    }
}
