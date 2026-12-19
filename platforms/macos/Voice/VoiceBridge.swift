// Hime macOS voice input — Codable JSON mirrors & minimal C-ABI bridge to
// `crates/hime-ffi` (`hime_voice_*`).

import Foundation

// MARK: - Settings Mirrors

enum VoiceShortcutMode: String, Codable, CaseIterable, Identifiable {
    case hold
    case toggle
    var id: String { rawValue }
    var label: String {
        switch self {
        case .hold: return "按住说话"
        case .toggle: return "单击切换"
        }
    }
}

enum VoiceModifierSide: String, Codable, CaseIterable, Identifiable {
    case left
    case right
    case either
    case both
    var id: String { rawValue }
    var label: String {
        switch self {
        case .left: return "仅左侧"
        case .right: return "仅右侧"
        case .either: return "任意一侧"
        case .both: return "左右同时按"
        }
    }
}

struct VoiceHotkeyModifiers: Codable, Equatable {
    var control: VoiceModifierSide?
    var option: VoiceModifierSide?
    var shift: VoiceModifierSide?
    var command: VoiceModifierSide?
    var function: Bool

    init(
        control: VoiceModifierSide? = nil,
        option: VoiceModifierSide? = nil,
        shift: VoiceModifierSide? = nil,
        command: VoiceModifierSide? = nil,
        function: Bool = false
    ) {
        self.control = control
        self.option = option
        self.shift = shift
        self.command = command
        self.function = function
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        control = try c.decodeIfPresent(VoiceModifierSide.self, forKey: .control)
        option = try c.decodeIfPresent(VoiceModifierSide.self, forKey: .option)
        shift = try c.decodeIfPresent(VoiceModifierSide.self, forKey: .shift)
        command = try c.decodeIfPresent(VoiceModifierSide.self, forKey: .command)
        function = try c.decodeIfPresent(Bool.self, forKey: .function) ?? false
    }

    var isEmpty: Bool {
        control == nil && option == nil && shift == nil && command == nil && !function
    }

    /// When exactly one sided modifier is bound (excluding Fn), returns its name & side.
    var loneSidedModifier: (kind: String, side: VoiceModifierSide)? {
        var found: [(String, VoiceModifierSide)] = []
        if let s = control { found.append(("control", s)) }
        if let s = option { found.append(("option", s)) }
        if let s = shift { found.append(("shift", s)) }
        if let s = command { found.append(("command", s)) }
        if function || found.count != 1 { return nil }
        return found[0]
    }
}

struct VoiceHotkeyBinding: Codable, Equatable {
    var keyCode: UInt16?
    var keyLabel: String?
    var modifiers: VoiceHotkeyModifiers

    enum CodingKeys: String, CodingKey {
        case keyCode = "key_code"
        case keyLabel = "key_label"
        case modifiers
    }

    var isModifierOnly: Bool {
        keyCode == nil && !modifiers.isEmpty
    }

    /// Display tokens rendered as keycaps in the Settings UI.
    var keycapLabels: [String] {
        var caps: [String] = []
        if modifiers.function { caps.append("Fn") }
        func appendMod(_ sym: String, _ side: VoiceModifierSide?) {
            guard let side else { return }
            switch side {
            case .left: caps.append("左\(sym)")
            case .right: caps.append("右\(sym)")
            case .either: caps.append(sym)
            case .both:
                caps.append("左\(sym)")
                caps.append("右\(sym)")
            }
        }
        appendMod("⌃", modifiers.control)
        appendMod("⌥", modifiers.option)
        appendMod("⇧", modifiers.shift)
        appendMod("⌘", modifiers.command)
        if let label = keyLabel, !label.isEmpty {
            caps.append(label)
        }
        return caps
    }

    var displayString: String {
        let caps = keycapLabels
        return caps.isEmpty ? "未设置" : caps.joined(separator: " ")
    }
}

enum VoiceChineseScript: String, Codable, CaseIterable, Identifiable {
    case simplified
    case traditionalTw = "traditional_tw"
    case traditionalHk = "traditional_hk"
    var id: String { rawValue }
    var label: String {
        switch self {
        case .simplified: return "简体中文"
        case .traditionalTw: return "繁體中文（台灣）"
        case .traditionalHk: return "繁體中文（香港）"
        }
    }
}

enum VoiceRecordingAudioBehavior: String, Codable, CaseIterable, Identifiable {
    case doNothing = "do_nothing"
    case mute
    case duck
    case pauseMedia = "pause_media"
    var id: String { rawValue }
    var label: String {
        switch self {
        case .doNothing: return "保持不变"
        case .mute: return "静音系统音频"
        case .duck: return "压低系统音量"
        case .pauseMedia: return "暂停媒体播放"
        }
    }
}

enum VoiceSoundTheme: String, Codable, CaseIterable, Identifiable {
    case signature
    case classic
    case click
    case soft
    case wood
    case analog
    case thock
    case riseAndFall = "rise_and_fall"
    var id: String { rawValue }
    var label: String {
        switch self {
        case .signature: return "招牌清音 (Signature)"
        case .classic: return "经典提示 (Classic)"
        case .click: return "清脆微动 (Click)"
        case .soft: return "柔和轻鸣 (Soft)"
        case .wood: return "温润木鱼 (Wood)"
        case .analog: return "模拟合成 (Analog)"
        case .thock: return "机械低鸣 (Thock)"
        case .riseAndFall: return "起落流韵 (Rise & Fall)"
        }
    }
}

enum VoiceIndicatorPosition: String, Codable, CaseIterable, Identifiable {
    case top
    case bottom
    case hidden
    var id: String { rawValue }
    var label: String {
        switch self {
        case .top: return "屏幕顶部"
        case .bottom: return "屏幕底部"
        case .hidden: return "隐藏"
        }
    }
}

enum VoiceIndicatorPlacement: String, Codable, CaseIterable, Identifiable {
    case below
    case menuBar = "menu_bar"
    case notch
    var id: String { rawValue }
    var label: String {
        switch self {
        case .below: return "菜单栏下方浮窗"
        case .menuBar: return "嵌入菜单栏"
        case .notch: return "刘海灵动岛"
        }
    }
}

enum VoiceHudProcessingStyle: String, Codable, CaseIterable, Identifiable {
    case flow
    case sweep
    case pulse
    var id: String { rawValue }
    var label: String {
        switch self {
        case .flow: return "流光 (Flow)"
        case .sweep: return "扫描 (Sweep)"
        case .pulse: return "脉冲 (Pulse)"
        }
    }
}

enum VoiceComputeDevice: String, Codable, CaseIterable, Identifiable {
    case auto
    case gpu
    case cpu
    var id: String { rawValue }
    var label: String {
        switch self {
        case .auto: return "自动（优先 Metal GPU）"
        case .gpu: return "强制 Metal GPU"
        case .cpu: return "仅使用 CPU"
        }
    }
}

enum VoiceVocabularyBoost: String, Codable, CaseIterable, Identifiable {
    case off
    case light
    case normal
    case strong
    var id: String { rawValue }
    var label: String {
        switch self {
        case .off: return "关闭"
        case .light: return "轻度"
        case .normal: return "标准"
        case .strong: return "强力"
        }
    }
}

enum VoiceDictationStyle: String, Codable, CaseIterable, Identifiable {
    case none
    case verbatim
    case polished
    case casual
    case notes
    var id: String { rawValue }
    var label: String {
        switch self {
        case .none: return "默认（不额外改写）"
        case .verbatim: return "原样直出 (Verbatim)"
        case .polished: return "书面润色 (Polished)"
        case .casual: return "日常聊天 (Casual)"
        case .notes: return "要点笔记 (Notes)"
        }
    }
}

enum VoiceHistoryRetention: String, Codable, CaseIterable, Identifiable {
    case off
    case day
    case week
    case month
    case forever
    var id: String { rawValue }
    var label: String {
        switch self {
        case .off: return "不保存"
        case .day: return "保留 24 小时"
        case .week: return "保留 7 天"
        case .month: return "保留 30 天"
        case .forever: return "永久保留"
        }
    }
}

struct VoiceVocabularyEntry: Codable, Equatable, Identifiable {
    var term: String
    var soundsLike: [String]

    var id: String { term }

    enum CodingKeys: String, CodingKey {
        case term
        case soundsLike = "sounds_like"
    }

    init(term: String, soundsLike: [String] = []) {
        self.term = term
        self.soundsLike = soundsLike
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        term = try c.decode(String.self, forKey: .term)
        soundsLike = try c.decodeIfPresent([String].self, forKey: .soundsLike) ?? []
    }
}

struct VoiceTextReplacement: Codable, Equatable, Identifiable {
    var matchedPhrase: String
    var output: String

    var id: String { "\(matchedPhrase)->\(output)" }

    enum CodingKeys: String, CodingKey {
        case matchedPhrase = "matched_phrase"
        case output
    }
}

struct VoiceModelChoice: Codable, Equatable {
    var model: String
    var language: String
}

struct VoiceOpenAIAsrEndpoint: Codable, Equatable, Identifiable {
    var id: String
    var name: String
    var baseUrl: String
    var apiKey: String
    var model: String
    var timeoutSeconds: UInt64
    var sendPrompt: Bool
    var sendLanguage: Bool

    enum CodingKeys: String, CodingKey {
        case id, name, model
        case baseUrl = "base_url"
        case apiKey = "api_key"
        case timeoutSeconds = "timeout_seconds"
        case sendPrompt = "send_prompt"
        case sendLanguage = "send_language"
    }

    init(
        id: String = "",
        name: String = "",
        baseUrl: String = "http://127.0.0.1:11234/v1",
        apiKey: String = "",
        model: String = "",
        timeoutSeconds: UInt64 = 60,
        sendPrompt: Bool = true,
        sendLanguage: Bool = true
    ) {
        self.id = id
        self.name = name
        self.baseUrl = baseUrl
        self.apiKey = apiKey
        self.model = model
        self.timeoutSeconds = timeoutSeconds
        self.sendPrompt = sendPrompt
        self.sendLanguage = sendLanguage
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? ""
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        baseUrl = try c.decodeIfPresent(String.self, forKey: .baseUrl) ?? ""
        apiKey = try c.decodeIfPresent(String.self, forKey: .apiKey) ?? ""
        model = try c.decodeIfPresent(String.self, forKey: .model) ?? ""
        timeoutSeconds = try c.decodeIfPresent(UInt64.self, forKey: .timeoutSeconds) ?? 60
        sendPrompt = try c.decodeIfPresent(Bool.self, forKey: .sendPrompt) ?? true
        sendLanguage = try c.decodeIfPresent(Bool.self, forKey: .sendLanguage) ?? true
    }
}

struct VoiceOpenAIRequestPlan: Codable, Equatable {
    let id: String
    let displayName: String
    let transcriptionsUrl: String
    let modelsUrl: String
    let apiKey: String
    let model: String
    let language: String
    let languageHint: String?
    let prompt: String?
    let timeoutSeconds: UInt64

    enum CodingKeys: String, CodingKey {
        case id, model, language, prompt
        case displayName = "display_name"
        case transcriptionsUrl = "transcriptions_url"
        case modelsUrl = "models_url"
        case apiKey = "api_key"
        case languageHint = "language_hint"
        case timeoutSeconds = "timeout_seconds"
    }
}

struct VoiceRewriteSettings: Codable, Equatable {
    var enabled: Bool
    var endpoint: String
    var apiKey: String
    var model: String
    var prompt: String
    var deadlineSeconds: UInt64
    var skipUnderWords: UInt32

    enum CodingKeys: String, CodingKey {
        case enabled
        case endpoint
        case apiKey = "api_key"
        case model
        case prompt
        case deadlineSeconds = "deadline_seconds"
        case skipUnderWords = "skip_under_words"
    }
}

struct VoiceDictationMode: Codable, Equatable, Identifiable {
    var id: String
    var name: String
    var applications: [String]
    var browserHosts: [String]
    var replacements: [VoiceTextReplacement]
    var transformations: [String]
    var vocabulary: [VoiceVocabularyEntry]
    var speech: VoiceModelChoice?
    var rewrite: VoiceRewriteSettings

    enum CodingKeys: String, CodingKey {
        case id
        case name
        case applications
        case browserHosts = "browser_hosts"
        case replacements
        case transformations
        case vocabulary
        case speech
        case rewrite
    }
}

struct VoiceProcessingSettings: Codable, Equatable {
    var defaultMode: VoiceDictationMode
    var modes: [VoiceDictationMode]

    enum CodingKeys: String, CodingKey {
        case defaultMode = "default_mode"
        case modes
    }
}

struct VoiceSettings: Codable, Equatable {
    var enabled: Bool
    var shortcutMode: VoiceShortcutMode
    var doubleTapLock: Bool
    var doubleTapOnly: Bool
    var dictationHotkey: VoiceHotkeyBinding
    var cancelHotkey: VoiceHotkeyBinding
    var cancelInAnyMode: Bool
    var pasteLastHotkey: VoiceHotkeyBinding?
    var rawDictationHotkey: VoiceHotkeyBinding?
    var secondDictationHotkey: VoiceHotkeyBinding?
    var modelSwitchHotkey: VoiceHotkeyBinding?
    var modelSwitchOther: VoiceModelChoice?

    var selection: VoiceModelChoice
    var openaiAsrModels: [VoiceOpenAIAsrEndpoint]
    var computeDevice: VoiceComputeDevice
    var chineseScript: VoiceChineseScript
    var cjkSpacing: Bool
    var hfEndpoint: String
    var idleUnloadMinutes: UInt32

    var microphone: String?
    var releaseMicrophoneWhileIdle: Bool
    var avoidBluetoothMicrophone: Bool
    var recordingAudioBehavior: VoiceRecordingAudioBehavior
    var recordingDuckVolume: Float

    var soundEffects: Bool
    var soundEffectVolume: Float
    var soundTheme: VoiceSoundTheme

    var indicatorPosition: VoiceIndicatorPosition
    var indicatorPlacement: VoiceIndicatorPlacement
    var hudProcessingStyle: VoiceHudProcessingStyle
    var liveTextPreview: Bool

    var vocabulary: [VoiceVocabularyEntry]
    var vocabularyBoost: VoiceVocabularyBoost
    var screenVocabulary: Bool
    var learnFromCorrections: Bool

    var removeFillerWords: Bool
    var spokenFormatting: Bool
    var spokenSymbols: Bool
    var dictationStyle: VoiceDictationStyle
    var stopPhraseEnabled: Bool
    var stopPhrase: String
    var copyOnly: Bool
    var restoreClipboard: Bool
    var processing: VoiceProcessingSettings

    var historyRetention: VoiceHistoryRetention
    var keepRecordings: Bool
    var typingWpm: UInt32

    enum CodingKeys: String, CodingKey {
        case enabled
        case shortcutMode = "shortcut_mode"
        case doubleTapLock = "double_tap_lock"
        case doubleTapOnly = "double_tap_only"
        case dictationHotkey = "dictation_hotkey"
        case cancelHotkey = "cancel_hotkey"
        case cancelInAnyMode = "cancel_in_any_mode"
        case pasteLastHotkey = "paste_last_hotkey"
        case rawDictationHotkey = "raw_dictation_hotkey"
        case secondDictationHotkey = "second_dictation_hotkey"
        case modelSwitchHotkey = "model_switch_hotkey"
        case modelSwitchOther = "model_switch_other"
        case selection
        case openaiAsrModels = "openai_asr_models"
        case computeDevice = "compute_device"
        case chineseScript = "chinese_script"
        case cjkSpacing = "cjk_spacing"
        case hfEndpoint = "hf_endpoint"
        case idleUnloadMinutes = "idle_unload_minutes"
        case microphone
        case releaseMicrophoneWhileIdle = "release_microphone_while_idle"
        case avoidBluetoothMicrophone = "avoid_bluetooth_microphone"
        case recordingAudioBehavior = "recording_audio_behavior"
        case recordingDuckVolume = "recording_duck_volume"
        case soundEffects = "sound_effects"
        case soundEffectVolume = "sound_effect_volume"
        case soundTheme = "sound_theme"
        case indicatorPosition = "indicator_position"
        case indicatorPlacement = "indicator_placement"
        case hudProcessingStyle = "hud_processing_style"
        case liveTextPreview = "live_text_preview"
        case vocabulary
        case vocabularyBoost = "vocabulary_boost"
        case screenVocabulary = "screen_vocabulary"
        case learnFromCorrections = "learn_from_corrections"
        case removeFillerWords = "remove_filler_words"
        case spokenFormatting = "spoken_formatting"
        case spokenSymbols = "spoken_symbols"
        case dictationStyle = "dictation_style"
        case stopPhraseEnabled = "stop_phrase_enabled"
        case stopPhrase = "stop_phrase"
        case copyOnly = "copy_only"
        case restoreClipboard = "restore_clipboard"
        case processing
        case historyRetention = "history_retention"
        case keepRecordings = "keep_recordings"
        case typingWpm = "typing_wpm"
    }
}

// MARK: - Models, History, Engine & HUD Mirrors

struct VoiceLanguageOption: Codable, Equatable, Identifiable {
    let code: String
    let label: String
    var id: String { code }
}

struct VoiceModelStatusEntry: Codable, Equatable, Identifiable {
    let id: String
    let name: String
    let summary: String
    let architecture: String
    let fileName: String
    let downloadUrl: String
    let sha256: String
    let expectedBytes: UInt64
    let installed: Bool
    let installedBytes: UInt64?
    let localPath: String
    let isCustom: Bool
    let isSystem: Bool
    let isRemote: Bool
    let apiBaseUrl: String
    let apiModel: String
    let streams: Bool
    let supportsAuto: Bool
    let vocabMode: String
    let languages: [String]
    let badge: String?

    enum CodingKeys: String, CodingKey {
        case id, name, summary, architecture
        case fileName = "file_name"
        case downloadUrl = "download_url"
        case sha256
        case expectedBytes = "expected_bytes"
        case installed
        case installedBytes = "installed_bytes"
        case localPath = "local_path"
        case isCustom = "is_custom"
        case isSystem = "is_system"
        case isRemote = "is_remote"
        case apiBaseUrl = "api_base_url"
        case apiModel = "api_model"
        case streams
        case supportsAuto = "supports_auto"
        case vocabMode = "vocab_mode"
        case languages, badge
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        summary = try c.decode(String.self, forKey: .summary)
        architecture = try c.decode(String.self, forKey: .architecture)
        fileName = try c.decode(String.self, forKey: .fileName)
        downloadUrl = try c.decode(String.self, forKey: .downloadUrl)
        sha256 = try c.decode(String.self, forKey: .sha256)
        expectedBytes = try c.decode(UInt64.self, forKey: .expectedBytes)
        installed = try c.decode(Bool.self, forKey: .installed)
        installedBytes = try c.decodeIfPresent(UInt64.self, forKey: .installedBytes)
        localPath = try c.decode(String.self, forKey: .localPath)
        isCustom = try c.decodeIfPresent(Bool.self, forKey: .isCustom) ?? false
        isSystem = try c.decodeIfPresent(Bool.self, forKey: .isSystem) ?? false
        isRemote = try c.decodeIfPresent(Bool.self, forKey: .isRemote) ?? false
        apiBaseUrl = try c.decodeIfPresent(String.self, forKey: .apiBaseUrl) ?? ""
        apiModel = try c.decodeIfPresent(String.self, forKey: .apiModel) ?? ""
        streams = try c.decodeIfPresent(Bool.self, forKey: .streams) ?? false
        supportsAuto = try c.decodeIfPresent(Bool.self, forKey: .supportsAuto) ?? false
        vocabMode = try c.decodeIfPresent(String.self, forKey: .vocabMode) ?? "none"
        languages = try c.decodeIfPresent([String].self, forKey: .languages) ?? []
        badge = try c.decodeIfPresent(String.self, forKey: .badge)
    }

    var badgeLabel: String? {
        switch badge {
        case "recommended": return "推荐"
        case "fastest": return "最快"
        case "most_accurate": return "最准"
        case "vocabulary": return "词表增强"
        default: return nil
        }
    }

    func supports(language: String) -> Bool {
        if language == "auto" { return supportsAuto }
        return languages.contains("*") || languages.contains(language)
    }
}

struct VoiceModelsSnapshot: Codable, Equatable {
    let modelsDir: String
    let hfEndpoint: String
    let vadInstalled: Bool
    let vadPath: String
    let vadDownloadUrl: String
    let vadSha256: String
    let vadExpectedBytes: UInt64
    let activeModel: String
    let activeLanguage: String
    let languages: [VoiceLanguageOption]
    let models: [VoiceModelStatusEntry]

    enum CodingKeys: String, CodingKey {
        case modelsDir = "models_dir"
        case hfEndpoint = "hf_endpoint"
        case vadInstalled = "vad_installed"
        case vadPath = "vad_path"
        case vadDownloadUrl = "vad_download_url"
        case vadSha256 = "vad_sha256"
        case vadExpectedBytes = "vad_expected_bytes"
        case activeModel = "active_model"
        case activeLanguage = "active_language"
        case languages, models
    }
}

struct VoiceEngineStatus: Codable, Equatable {
    let nativeAsrAvailable: Bool
    let loadedModelId: String?
    let loadedModelPath: String?
    let backend: String
    let supportsStreaming: Bool
    let vadLoaded: Bool
    let lastLoadMs: UInt64
    let lastError: String?

    enum CodingKeys: String, CodingKey {
        case nativeAsrAvailable = "native_asr_available"
        case loadedModelId = "loaded_model_id"
        case loadedModelPath = "loaded_model_path"
        case backend
        case supportsStreaming = "supports_streaming"
        case vadLoaded = "vad_loaded"
        case lastLoadMs = "last_load_ms"
        case lastError = "last_error"
    }
}

struct VoiceAppContext: Codable, Equatable {
    var appName: String?
    var bundleId: String?
    var browserHost: String?
    var screenTerms: [String]

    enum CodingKeys: String, CodingKey {
        case appName = "app_name"
        case bundleId = "bundle_id"
        case browserHost = "browser_host"
        case screenTerms = "screen_terms"
    }

    init(
        appName: String? = nil,
        bundleId: String? = nil,
        browserHost: String? = nil,
        screenTerms: [String] = []
    ) {
        self.appName = appName
        self.bundleId = bundleId
        self.browserHost = browserHost
        self.screenTerms = screenTerms
    }
}

struct VoiceProcessedOutput: Codable, Equatable {
    let rawText: String
    let finalText: String
    let modeId: String
    let modeName: String
    let appliedSteps: [String]

    enum CodingKeys: String, CodingKey {
        case rawText = "raw_text"
        case finalText = "final_text"
        case modeId = "mode_id"
        case modeName = "mode_name"
        case appliedSteps = "applied_steps"
    }
}

struct VoiceHistoryVersion: Codable, Equatable, Identifiable {
    let timestampMs: UInt64
    let rawText: String
    let finalText: String
    let model: String?
    let language: String?
    let inferenceMs: UInt64

    var id: UInt64 { timestampMs }

    enum CodingKeys: String, CodingKey {
        case timestampMs = "timestamp_ms"
        case rawText = "raw_text"
        case finalText = "final_text"
        case model, language
        case inferenceMs = "inference_ms"
    }
}

struct VoiceHistoryEntry: Codable, Equatable, Identifiable {
    let id: UInt64
    let timestampMs: UInt64
    let kind: String
    let rawText: String
    let finalText: String
    let application: String?
    let modeName: String?
    let processingMs: UInt64
    let audioMs: UInt64
    let inferenceMs: UInt64
    let totalMs: UInt64
    let recordingBytes: UInt64
    let model: String?
    let language: String?
    let versions: [VoiceHistoryVersion]

    enum CodingKeys: String, CodingKey {
        case id
        case timestampMs = "timestamp_ms"
        case kind
        case rawText = "raw_text"
        case finalText = "final_text"
        case application
        case modeName = "mode_name"
        case processingMs = "processing_ms"
        case audioMs = "audio_ms"
        case inferenceMs = "inference_ms"
        case totalMs = "total_ms"
        case recordingBytes = "recording_bytes"
        case model, language, versions
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(UInt64.self, forKey: .id)
        timestampMs = try c.decode(UInt64.self, forKey: .timestampMs)
        kind = try c.decode(String.self, forKey: .kind)
        rawText = try c.decode(String.self, forKey: .rawText)
        finalText = try c.decode(String.self, forKey: .finalText)
        application = try c.decodeIfPresent(String.self, forKey: .application)
        modeName = try c.decodeIfPresent(String.self, forKey: .modeName)
        processingMs = try c.decodeIfPresent(UInt64.self, forKey: .processingMs) ?? 0
        audioMs = try c.decodeIfPresent(UInt64.self, forKey: .audioMs) ?? 0
        inferenceMs = try c.decodeIfPresent(UInt64.self, forKey: .inferenceMs) ?? 0
        totalMs = try c.decodeIfPresent(UInt64.self, forKey: .totalMs) ?? 0
        recordingBytes = try c.decodeIfPresent(UInt64.self, forKey: .recordingBytes) ?? 0
        model = try c.decodeIfPresent(String.self, forKey: .model)
        language = try c.decodeIfPresent(String.self, forKey: .language)
        versions = try c.decodeIfPresent([VoiceHistoryVersion].self, forKey: .versions) ?? []
    }
}

struct VoiceDailyUsage: Codable, Equatable, Identifiable {
    let date: String
    let dictations: UInt64
    let words: UInt64
    let chars: UInt64
    let audioMs: UInt64

    var id: String { date }

    enum CodingKeys: String, CodingKey {
        case date, dictations, words, chars
        case audioMs = "audio_ms"
    }
}

struct VoiceAppUsageCount: Codable, Equatable, Identifiable {
    let application: String
    let count: UInt64
    var id: String { application }
}

struct VoiceHistoryStats: Codable, Equatable {
    let totalDictations: UInt64
    let totalWords: UInt64
    let totalChars: UInt64
    let totalAudioMs: UInt64
    let estimatedTimeSavedSecs: UInt64
    let typingWpm: UInt32
    let retainedEntries: Int
    let recordingsBytes: UInt64
    let topApps: [VoiceAppUsageCount]
    let recentDays: [VoiceDailyUsage]

    enum CodingKeys: String, CodingKey {
        case totalDictations = "total_dictations"
        case totalWords = "total_words"
        case totalChars = "total_chars"
        case totalAudioMs = "total_audio_ms"
        case estimatedTimeSavedSecs = "estimated_time_saved_secs"
        case typingWpm = "typing_wpm"
        case retainedEntries = "retained_entries"
        case recordingsBytes = "recordings_bytes"
        case topApps = "top_apps"
        case recentDays = "recent_days"
    }
}

struct VoiceDictationOutcome: Codable, Equatable {
    let ok: Bool
    let speechDetected: Bool
    let rawText: String
    let finalText: String
    let insertText: String
    let modeId: String
    let modeName: String
    let appliedSteps: [String]
    let modelName: String
    let language: String
    let audioMs: UInt64
    let inferenceMs: UInt64
    let processingMs: UInt64
    let totalMs: UInt64
    let entry: VoiceHistoryEntry?
    let error: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case speechDetected = "speech_detected"
        case rawText = "raw_text"
        case finalText = "final_text"
        case insertText = "insert_text"
        case modeId = "mode_id"
        case modeName = "mode_name"
        case appliedSteps = "applied_steps"
        case modelName = "model_name"
        case language
        case audioMs = "audio_ms"
        case inferenceMs = "inference_ms"
        case processingMs = "processing_ms"
        case totalMs = "total_ms"
        case entry, error
    }
}

struct VoiceStreamPartial: Codable, Equatable {
    let committed: String
    let tentative: String
    let full: String
    let active: Bool
}

struct VoiceHudFrame: Codable, Equatable {
    let phase: String
    let visible: Bool
    let active: Bool
    let holding: Bool
    let width: Float
    let height: Float
    let opacity: Float
    let scale: Float
    let glow: Float
    let live: Float
    let cool: Float
    let fail: Float
    let done: Float
    let level: Float
    let clock: Float
    let columns: Int
    let rows: Int
    let brightness: [UInt8]
    let freshness: [UInt8]
}

// MARK: - Thin FFI Client

enum VoiceFFI {
    static func dispatch(_ payload: [String: Any]) -> Data? {
        guard let body = try? JSONSerialization.data(withJSONObject: payload),
              let str = String(data: body, encoding: .utf8),
              let ptr = str.withCString({ hime_voice_dispatch($0) })
        else { return nil }
        defer { hime_free_string(ptr) }
        return String(cString: ptr).data(using: .utf8)
    }

    static func dispatchRawJSON(_ json: String) -> Data? {
        guard let ptr = json.withCString({ hime_voice_dispatch($0) }) else { return nil }
        defer { hime_free_string(ptr) }
        return String(cString: ptr).data(using: .utf8)
    }

    static func getSettings() -> (settings: VoiceSettings, settingsPath: String)? {
        struct Resp: Codable {
            let ok: Bool
            let settings: VoiceSettings?
            let settingsPath: String?
            enum CodingKeys: String, CodingKey {
                case ok, settings
                case settingsPath = "settings_path"
            }
        }
        guard let data = dispatch(["op": "get_settings"]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok, let s = decoded.settings
        else { return nil }
        return (s, decoded.settingsPath ?? "")
    }

    @discardableResult
    static func saveSettings(_ settings: VoiceSettings) -> VoiceSettings? {
        struct Req: Codable {
            let op: String
            let settings: VoiceSettings
        }
        struct Resp: Codable {
            let ok: Bool
            let settings: VoiceSettings?
        }
        guard let encoded = try? JSONEncoder().encode(Req(op: "set_settings", settings: settings)),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.settings
    }

    static func listModels(language: String? = nil) -> VoiceModelsSnapshot? {
        struct Resp: Codable {
            let ok: Bool
            let models: VoiceModelsSnapshot?
        }
        var req: [String: Any] = ["op": "list_models"]
        if let language { req["language"] = language }
        guard let data = dispatch(req),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.models
    }

    static func engineStatus() -> VoiceEngineStatus? {
        struct Resp: Codable {
            let ok: Bool
            let status: VoiceEngineStatus?
        }
        guard let data = dispatch(["op": "engine_status"]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.status
    }

    static func prepareModel(_ modelId: String) -> (ok: Bool, error: String?, status: VoiceEngineStatus?) {
        struct Resp: Codable {
            let ok: Bool
            let error: String?
            let status: VoiceEngineStatus?
        }
        guard let data = dispatch(["op": "prepare_model", "model": modelId]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (false, "引擎通信失败", nil) }
        return (decoded.ok, decoded.error, decoded.status)
    }

    static func unloadModel() {
        _ = dispatch(["op": "unload_model"])
    }

    static func cancelInflight() {
        _ = dispatch(["op": "cancel_inflight"])
    }

    static func verifyModel(_ id: String) -> Bool {
        struct Resp: Codable { let ok: Bool; let valid: Bool? }
        guard let data = dispatch(["op": "verify_model", "id": id]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return false }
        return decoded.ok && (decoded.valid ?? false)
    }

    static func registerCustomModel(path: String, name: String? = nil) -> (ok: Bool, error: String?) {
        struct Resp: Codable { let ok: Bool; let error: String? }
        var req: [String: Any] = ["op": "register_custom_model", "path": path]
        if let name, !name.isEmpty { req["name"] = name }
        guard let data = dispatch(req),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (false, "导入自定义模型失败") }
        return (decoded.ok, decoded.error)
    }

    static func removeModel(_ id: String) -> (ok: Bool, settings: VoiceSettings?) {
        struct Resp: Codable { let ok: Bool; let removed: Bool?; let settings: VoiceSettings? }
        guard let data = dispatch(["op": "remove_model", "id": id]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (false, nil) }
        return (decoded.ok, decoded.settings)
    }

    static func upsertOpenAIModel(
        _ endpoint: VoiceOpenAIAsrEndpoint,
        select: Bool
    ) -> (endpoint: VoiceOpenAIAsrEndpoint?, settings: VoiceSettings?, error: String?) {
        struct Req: Codable {
            let op: String
            let endpoint: VoiceOpenAIAsrEndpoint
            let select: Bool
        }
        struct Resp: Codable {
            let ok: Bool
            let endpoint: VoiceOpenAIAsrEndpoint?
            let settings: VoiceSettings?
            let error: String?
        }
        let req = Req(op: "upsert_openai_model", endpoint: endpoint, select: select)
        guard let encoded = try? JSONEncoder().encode(req),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (nil, nil, "保存 OpenAI API 模型配置失败") }
        if !decoded.ok {
            return (nil, nil, decoded.error ?? "保存 OpenAI API 模型配置失败")
        }
        return (decoded.endpoint, decoded.settings, nil)
    }

    static func prepareOpenAIRequest(
        model: String? = nil,
        language: String? = nil,
        context: VoiceAppContext = VoiceAppContext()
    ) -> (plan: VoiceOpenAIRequestPlan?, error: String?) {
        struct Req: Codable {
            let op: String
            let model: String?
            let language: String?
            let context: VoiceAppContext
        }
        struct Resp: Codable {
            let ok: Bool
            let request: VoiceOpenAIRequestPlan?
            let error: String?
        }
        let req = Req(op: "prepare_openai_request", model: model, language: language, context: context)
        guard let encoded = try? JSONEncoder().encode(req),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (nil, "准备 OpenAI API 请求失败") }
        if !decoded.ok {
            return (nil, decoded.error ?? "未找到 OpenAI API 模型配置")
        }
        return (decoded.request, nil)
    }

    static func streamBegin(context: VoiceAppContext) -> Bool {
        struct Req: Codable { let op: String; let context: VoiceAppContext }
        struct Resp: Codable { let ok: Bool; let streaming: Bool? }
        guard let encoded = try? JSONEncoder().encode(Req(op: "stream_begin", context: context)),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return false }
        return decoded.ok && (decoded.streaming ?? false)
    }

    static func streamFeed(samples: [Float], sampleRate: UInt32) -> VoiceStreamPartial? {
        guard !samples.isEmpty else { return nil }
        let ptr: UnsafeMutablePointer<CChar>? = samples.withUnsafeBufferPointer { buf in
            hime_voice_stream_feed(buf.baseAddress, UInt32(buf.count), sampleRate)
        }
        guard let ptr else { return nil }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(VoiceStreamPartial.self, from: data)
    }

    static func streamCancel() {
        _ = dispatch(["op": "stream_cancel"])
    }

    static func transcribePCM(
        samples: [Float],
        sampleRate: UInt32,
        context: VoiceAppContext,
        rawMode: Bool
    ) -> VoiceDictationOutcome? {
        struct Opts: Codable { let context: VoiceAppContext; let raw: Bool }
        let optsStr: String = {
            if let data = try? JSONEncoder().encode(Opts(context: context, raw: rawMode)),
               let s = String(data: data, encoding: .utf8) {
                return s
            }
            return "{}"
        }()
        let ptr: UnsafeMutablePointer<CChar>? = samples.withUnsafeBufferPointer { buf in
            optsStr.withCString { cOpts in
                hime_voice_transcribe_pcm(buf.baseAddress, UInt32(buf.count), sampleRate, cOpts)
            }
        }
        guard let ptr else { return nil }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(VoiceDictationOutcome.self, from: data)
    }

    static func finalizeExternalTranscript(
        text: String,
        language: String,
        modelName: String,
        audioMs: UInt64,
        inferenceMs: UInt64,
        context: VoiceAppContext,
        rawMode: Bool,
        wavPath: String? = nil
    ) -> VoiceDictationOutcome? {
        struct Req: Codable {
            let op: String
            let text: String
            let language: String
            let modelName: String
            let audioMs: UInt64
            let inferenceMs: UInt64
            let raw: Bool
            let context: VoiceAppContext
            let wavPath: String?
            let deleteWavAfter: Bool
            enum CodingKeys: String, CodingKey {
                case op, text, language, raw, context
                case modelName = "model_name"
                case audioMs = "audio_ms"
                case inferenceMs = "inference_ms"
                case wavPath = "wav_path"
                case deleteWavAfter = "delete_wav_after"
            }
        }
        struct Resp: Codable { let ok: Bool; let outcome: VoiceDictationOutcome? }
        let req = Req(
            op: "finalize_external_transcript",
            text: text,
            language: language,
            modelName: modelName,
            audioMs: audioMs,
            inferenceMs: inferenceMs,
            raw: rawMode,
            context: context,
            wavPath: wavPath,
            deleteWavAfter: true
        )
        guard let encoded = try? JSONEncoder().encode(req),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return nil }
        return decoded.outcome
    }

    static func applyExternalRetranscription(
        id: UInt64,
        text: String,
        modelName: String,
        language: String,
        inferenceMs: UInt64
    ) -> (entry: VoiceHistoryEntry?, error: String?) {
        struct Req: Codable {
            let op: String
            let id: UInt64
            let text: String
            let modelName: String
            let language: String
            let inferenceMs: UInt64
            enum CodingKeys: String, CodingKey {
                case op, id, text, language
                case modelName = "model_name"
                case inferenceMs = "inference_ms"
            }
        }
        struct Resp: Codable { let ok: Bool; let entry: VoiceHistoryEntry?; let error: String? }
        let req = Req(
            op: "apply_external_retranscription",
            id: id,
            text: text,
            modelName: modelName,
            language: language,
            inferenceMs: inferenceMs
        )
        guard let encoded = try? JSONEncoder().encode(req),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (nil, "写入重转写结果失败") }
        return (decoded.entry, decoded.error)
    }

    static func processText(
        _ text: String,
        language: String? = nil,
        context: VoiceAppContext = VoiceAppContext(),
        raw: Bool = false
    ) -> VoiceProcessedOutput? {
        struct Req: Codable {
            let op: String
            let text: String
            let language: String?
            let raw: Bool
            let context: VoiceAppContext
        }
        struct Resp: Codable { let ok: Bool; let result: VoiceProcessedOutput? }
        let req = Req(op: "process_text", text: text, language: language, raw: raw, context: context)
        guard let encoded = try? JSONEncoder().encode(req),
              let str = String(data: encoded, encoding: .utf8),
              let data = dispatchRawJSON(str),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.result
    }

    static func queryHistory(query: String = "", limit: Int = 120) -> [VoiceHistoryEntry] {
        struct Resp: Codable { let ok: Bool; let entries: [VoiceHistoryEntry]? }
        guard let data = dispatch(["op": "history_query", "query": query, "limit": limit]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return [] }
        return decoded.entries ?? []
    }

    static func deleteHistory(id: UInt64) -> Bool {
        struct Resp: Codable { let ok: Bool; let deleted: Bool? }
        guard let data = dispatch(["op": "history_delete", "id": id]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return false }
        return decoded.ok && (decoded.deleted ?? false)
    }

    static func clearHistory() {
        _ = dispatch(["op": "history_clear"])
    }

    static func historyStats() -> VoiceHistoryStats? {
        struct Resp: Codable { let ok: Bool; let stats: VoiceHistoryStats? }
        guard let data = dispatch(["op": "history_stats"]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.stats
    }

    static func lastPasteText() -> String? {
        struct Resp: Codable { let ok: Bool; let text: String? }
        guard let data = dispatch(["op": "history_last_paste"]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.text
    }

    static func recordingPath(for id: UInt64) -> String? {
        struct Resp: Codable { let ok: Bool; let exists: Bool?; let path: String? }
        guard let data = dispatch(["op": "history_recording_path", "id": id]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok, decoded.exists == true
        else { return nil }
        return decoded.path
    }

    static func retranscribeEntry(id: UInt64, model: String, language: String) -> (entry: VoiceHistoryEntry?, error: String?) {
        struct Resp: Codable { let ok: Bool; let entry: VoiceHistoryEntry?; let error: String? }
        guard let data = dispatch(["op": "retranscribe_entry", "id": id, "model": model, "language": language]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return (nil, "重新转写失败") }
        return (decoded.entry, decoded.error)
    }

    static func restoreHistoryVersion(id: UInt64, index: Int) -> VoiceHistoryEntry? {
        struct Resp: Codable { let ok: Bool; let entry: VoiceHistoryEntry? }
        guard let data = dispatch(["op": "history_restore_version", "id": id, "index": index]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.entry
    }

    static func soundWavPath(theme: VoiceSoundTheme, cue: String) -> String? {
        struct Resp: Codable { let ok: Bool; let path: String? }
        guard let data = dispatch(["op": "sound_wav_file", "theme": theme.rawValue, "cue": cue]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return nil }
        return decoded.path
    }

    static func exportVocabularyCSV() -> String {
        struct Resp: Codable { let ok: Bool; let csv: String? }
        guard let data = dispatch(["op": "vocabulary_export_csv"]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return "" }
        return decoded.csv ?? ""
    }

    static func importVocabularyCSV(_ csv: String) -> Int {
        struct Resp: Codable { let ok: Bool; let added: Int? }
        guard let data = dispatch(["op": "vocabulary_import_csv", "csv": csv]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data),
              decoded.ok
        else { return 0 }
        return decoded.added ?? 0
    }

    static func learnCorrection(wrong: String, right: String) -> Bool {
        struct Resp: Codable { let ok: Bool; let learned: Bool? }
        guard let data = dispatch(["op": "learn_correction", "wrong": wrong, "right": right]),
              let decoded = try? JSONDecoder().decode(Resp.self, from: data)
        else { return false }
        return decoded.ok && (decoded.learned ?? false)
    }

    // MARK: - Lock-isolated HUD FFI

    static func sendHudEvent(_ payload: [String: Any]) {
        guard let body = try? JSONSerialization.data(withJSONObject: payload),
              let str = String(data: body, encoding: .utf8)
        else { return }
        _ = str.withCString { hime_voice_hud_event($0) }
    }

    static func stepHud(dt: Float, meterDbfs: Float?, hasMeter: Bool) -> VoiceHudFrame? {
        guard let ptr = hime_voice_hud_step(dt, meterDbfs ?? -120.0, hasMeter) else { return nil }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(VoiceHudFrame.self, from: data)
    }
}
