// Hime macOS voice input — central coordinator connecting global hotkeys,
// CoreAudio capture, local GGUF / Apple Speech transcription, optional LLM
// rewrite, 120 Hz WaveMatrix HUD, feedback sounds, clipboard/IMK insertion,
// history, and the Voice Studio UI.

import AVFoundation
import Cocoa
import Combine
import Speech

enum VoiceLiveStatus: Equatable {
    case idle
    case recording(holding: Bool, rawMode: Bool)
    case transcribing
    case error(String)

    var isRecording: Bool {
        if case .recording = self { return true }
        return false
    }

    var menuTitle: String {
        switch self {
        case .recording: return "停止语音输入"
        case .transcribing: return "取消语音转写…"
        default: return "开始语音输入"
        }
    }
}

final class VoiceCoordinator: ObservableObject {
    static let shared = VoiceCoordinator()

    @Published var settings: VoiceSettings
    @Published private(set) var settingsPath: String = ""
    @Published private(set) var modelsSnapshot: VoiceModelsSnapshot?
    @Published private(set) var engineStatus: VoiceEngineStatus?
    @Published private(set) var historyEntries: [VoiceHistoryEntry] = []
    @Published private(set) var historyStats: VoiceHistoryStats?
    @Published private(set) var audioDevices: [VoiceAudioDevice] = []
    @Published private(set) var liveStatus: VoiceLiveStatus = .idle
    @Published private(set) var liveMicLevel: Float = 0.0
    @Published private(set) var liveTranscript: String = ""
    @Published private(set) var micAuthorized: Bool = false
    @Published private(set) var accessibilityTrusted: Bool = false
    @Published private(set) var speechAuthorized: Bool = false
    @Published private(set) var isRecordingShortcut: Bool = false
    @Published private(set) var recordingShortcutSlot: String? = nil
    @Published private(set) var isPreparingModel: Bool = false
    @Published private(set) var lastNotice: String?

    let paster = VoicePaster()
    private let audioCapture = VoiceAudioCapture()
    private let audioEnv = VoiceAudioEnvironment()
    private let soundPlayer = VoiceSoundPlayer()
    private let hotkeyMonitor = VoiceHotkeyMonitor()
    private let appleSpeech = VoiceAppleSpeech()
    private let openAIASR = VoiceOpenAIASR()
    private let retranscribeOpenAIASR = VoiceOpenAIASR()

    private let workerQueue = DispatchQueue(label: "com.hime.voice.worker", qos: .userInitiated)
    private let streamQueue = DispatchQueue(label: "com.hime.voice.stream", qos: .userInitiated)
    private let contextQueue = DispatchQueue(label: "com.hime.voice.context", qos: .userInitiated)
    private let contextLock = NSLock()
    private var contextGroup: DispatchGroup?
    private var wakeObservers: [NSObjectProtocol] = []
    private var started = false
    private var activeContext = VoiceAppContext()
    private var activeRawMode = false
    private var usingAppleSpeech = false
    private var usingOpenAIASR = false
    private var activeOpenAIModelId = ""
    private var usingLiveStreaming = false
    private var recordingStartedAt = Date()
    private var streamChunkBuffer: [Float] = []
    private var streamSampleRate: UInt32 = 48_000
    private var streamInFlight = false
    private var lastActivityAt = Date()
    private var idleUnloadTimer: Timer?
    private var historyAudioPlayer: AVAudioPlayer?
    @Published private(set) var playingHistoryID: UInt64?

    private init() {
        if let loaded = VoiceFFI.getSettings() {
            settings = loaded.settings
            settingsPath = loaded.settingsPath
        } else {
            settings = Self.fallbackSettings()
        }
        refreshPermissions()
        refreshAudioDevices()
        refreshModels()
        refreshHistory()
    }

    /// Start background voice listeners (global hotkeys, HUD wiring, idle timer).
    /// Safe to call multiple times from `main.swift` / `AppDelegate`.
    func start() {
        guard !started else { return }
        started = true

        hotkeyMonitor.updateSettings(settings)
        hotkeyMonitor.onAction = { [weak self] action in
            self?.handleShortcutAction(action)
        }
        hotkeyMonitor.start()

        VoiceHudController.shared.configure(
            position: settings.indicatorPosition,
            placement: settings.indicatorPlacement,
            processingStyle: settings.hudProcessingStyle
        )
        VoiceHudController.shared.onLockPressed = { [weak self] in
            self?.lockCurrentRecording()
        }
        VoiceHudController.shared.onSubmitPressed = { [weak self] in
            self?.finishRecording()
        }
        VoiceHudController.shared.onCancelPressed = { [weak self] in
            self?.cancelRecording()
        }

        audioCapture.onMeter = { [weak self] dbfs, peak in
            guard let self else { return }
            VoiceHudController.shared.pushMeter(dbfs: dbfs)
            let normalized = min(1.0, max(0.0, peak * 3.0))
            DispatchQueue.main.async {
                self.liveMicLevel = max(normalized, self.liveMicLevel * 0.78)
            }
        }

        audioCapture.onLiveChunk = { [weak self] chunk, sr in
            self?.handleLiveAudioChunk(chunk, sampleRate: sr)
        }

        audioCapture.configureIdleWarm(
            keepWarm: settings.enabled && !settings.releaseMicrophoneWhileIdle,
            preferredMic: settings.microphone,
            avoidBluetooth: settings.avoidBluetoothMicrophone
        )

        // Periodic idle unload + permission & event-tap self-healing check.
        let timer = Timer(timeInterval: 15.0, repeats: true) { [weak self] _ in
            guard let self else { return }
            self.refreshPermissions()
            self.hotkeyMonitor.refreshEventTapIfNeeded()
            if self.settings.idleUnloadMinutes > 0,
               self.liveStatus == .idle,
               Date().timeIntervalSince(self.lastActivityAt) >= Double(self.settings.idleUnloadMinutes) * 60.0 {
                self.workerQueue.async {
                    VoiceFFI.unloadModel()
                    DispatchQueue.main.async {
                        self.engineStatus = VoiceFFI.engineStatus()
                    }
                }
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        idleUnloadTimer = timer

        let wsCenter = NSWorkspace.shared.notificationCenter
        let wakeNames: [(Notification.Name, String)] = [
            (NSWorkspace.didWakeNotification, "system_wake"),
            (NSWorkspace.screensDidWakeNotification, "screen_wake"),
            (NSWorkspace.sessionDidBecomeActiveNotification, "session_active"),
        ]
        wakeObservers = wakeNames.map { name, label in
            wsCenter.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                self?.handleSystemWake(reason: label)
            }
        }
    }

    func shutdown() {
        idleUnloadTimer?.invalidate()
        idleUnloadTimer = nil
        let wsCenter = NSWorkspace.shared.notificationCenter
        for obs in wakeObservers {
            wsCenter.removeObserver(obs)
        }
        wakeObservers.removeAll()
        hotkeyMonitor.stop()
        audioCapture.stopEngine()
        audioEnv.restore()
        openAIASR.resetSession()
        retranscribeOpenAIASR.resetSession()
    }

    private func handleSystemWake(reason: String) {
        NSLog("Hime Voice: wake recovery (%@), refreshing event tap, audio engine, and API session", reason)
        refreshPermissions()
        hotkeyMonitor.recoverAfterSystemWake()
        audioCapture.resetAfterWake(
            keepWarm: settings.enabled && !settings.releaseMicrophoneWhileIdle,
            preferredMic: settings.microphone,
            avoidBluetooth: settings.avoidBluetoothMicrophone
        )
        openAIASR.resetSession()
    }

    // MARK: - Settings & State Updates

    func commitSettings(_ mutate: (inout VoiceSettings) -> Void) {
        var next = settings
        mutate(&next)
        applySettings(next)
    }

    func applySettings(_ next: VoiceSettings) {
        let saved = VoiceFFI.saveSettings(next) ?? next
        settings = saved
        hotkeyMonitor.updateSettings(saved)
        VoiceHudController.shared.configure(
            position: saved.indicatorPosition,
            placement: saved.indicatorPlacement,
            processingStyle: saved.hudProcessingStyle
        )
        audioCapture.configureIdleWarm(
            keepWarm: saved.enabled && !saved.releaseMicrophoneWhileIdle,
            preferredMic: saved.microphone,
            avoidBluetooth: saved.avoidBluetoothMicrophone
        )
        refreshModels()
        refreshHistory()
    }

    func refreshPermissions() {
        micAuthorized = VoiceAudioCapture.permissionStatus() == .authorized
        accessibilityTrusted = VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: false)
        speechAuthorized = VoiceAppleSpeech.authorizationStatus() == .authorized
    }

    func requestMicrophonePermission() {
        VoiceAudioCapture.requestPermission { [weak self] granted in
            self?.micAuthorized = granted
            if !granted {
                self?.openPrivacySettings(anchor: "Privacy_Microphone")
            }
        }
    }

    func requestAccessibilityPermission() {
        _ = VoiceHotkeyMonitor.isAccessibilityTrusted(prompt: true)
        openPrivacySettings(anchor: "Privacy_Accessibility")
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
            self?.refreshPermissions()
            self?.hotkeyMonitor.refreshEventTapIfNeeded()
        }
    }

    func openPrivacySettings(anchor: String) {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(anchor)") {
            NSWorkspace.shared.open(url)
        }
    }

    func refreshAudioDevices() {
        audioDevices = VoiceAudioDevices.listInputs()
    }

    func refreshModels() {
        modelsSnapshot = VoiceFFI.listModels(language: settings.selection.language)
        engineStatus = VoiceFFI.engineStatus()
    }

    func refreshHistory(query: String = "") {
        historyEntries = VoiceFFI.queryHistory(query: query, limit: 150)
        historyStats = VoiceFFI.historyStats()
    }

    func selectedModelEntry() -> VoiceModelStatusEntry? {
        modelsSnapshot?.models.first(where: { $0.id == settings.selection.model })
    }

    func selectModel(id: String, language: String? = nil) {
        commitSettings { s in
            s.selection.model = id
            if let language {
                s.selection.language = language
            }
        }
        if id != "apple_speech",
           let entry = modelsSnapshot?.models.first(where: { $0.id == id }),
           entry.installed,
           !entry.isRemote {
            prepareActiveModelInBackground()
        }
    }

    func saveOpenAIModel(_ endpoint: VoiceOpenAIAsrEndpoint, select: Bool) -> String? {
        let res = VoiceFFI.upsertOpenAIModel(endpoint, select: select)
        if let err = res.error {
            return err
        }
        if let savedSettings = res.settings {
            settings = savedSettings
            hotkeyMonitor.updateSettings(savedSettings)
        }
        refreshModels()
        return nil
    }

    func removeModel(id: String) {
        let res = VoiceFFI.removeModel(id)
        if let updated = res.settings {
            settings = updated
            hotkeyMonitor.updateSettings(updated)
        }
        refreshModels()
    }

    func openAIModelConfig(for id: String) -> VoiceOpenAIAsrEndpoint? {
        settings.openaiAsrModels.first(where: { $0.id == id })
    }

    func prepareActiveModelInBackground() {
        let modelId = settings.selection.model
        guard modelId != "apple_speech",
              !settings.openaiAsrModels.contains(where: { $0.id == modelId })
        else { return }
        isPreparingModel = true
        workerQueue.async {
            let res = VoiceFFI.prepareModel(modelId)
            DispatchQueue.main.async {
                self.isPreparingModel = false
                self.engineStatus = res.status ?? VoiceFFI.engineStatus()
                if !res.ok, let err = res.error {
                    self.lastNotice = err
                }
            }
        }
    }

    // MARK: - Interactive Shortcut Recording

    func beginRecordingShortcut(slot: String, onCaptured: @escaping (VoiceHotkeyBinding) -> Void) {
        isRecordingShortcut = true
        recordingShortcutSlot = slot
        hotkeyMonitor.onRecordCapture = { [weak self] binding in
            self?.isRecordingShortcut = false
            self?.recordingShortcutSlot = nil
            onCaptured(binding)
        }
    }

    func cancelRecordingShortcut() {
        hotkeyMonitor.onRecordCapture = nil
        isRecordingShortcut = false
        recordingShortcutSlot = nil
    }

    // MARK: - Sound & HUD Preview Helpers

    func previewSound(theme: VoiceSoundTheme, cue: String) {
        soundPlayer.play(theme: theme, cue: cue, volume: settings.soundEffectVolume, enabled: true)
    }

    func previewHudDemo(enabled: Bool) {
        VoiceHudController.shared.configure(
            position: settings.indicatorPosition == .hidden ? .top : settings.indicatorPosition,
            placement: settings.indicatorPlacement,
            processingStyle: settings.hudProcessingStyle
        )
        VoiceHudController.shared.sendEvent(["event": "demo_voice", "enabled": enabled])
    }

    // MARK: - History Audio Playback & Re-transcribe

    func togglePlayHistoryRecording(id: UInt64) {
        if playingHistoryID == id {
            historyAudioPlayer?.stop()
            historyAudioPlayer = nil
            playingHistoryID = nil
            return
        }
        historyAudioPlayer?.stop()
        historyAudioPlayer = nil
        playingHistoryID = nil
        guard let path = VoiceFFI.recordingPath(for: id) else { return }
        guard let player = try? AVAudioPlayer(contentsOf: URL(fileURLWithPath: path)) else { return }
        player.volume = 1.0
        historyAudioPlayer = player
        playingHistoryID = id
        player.play()
        DispatchQueue.main.asyncAfter(deadline: .now() + player.duration + 0.1) { [weak self] in
            if self?.playingHistoryID == id, self?.historyAudioPlayer?.isPlaying == false {
                self?.playingHistoryID = nil
            }
        }
    }

    func retranscribeHistoryEntry(id: UInt64, modelId: String, language: String, completion: @escaping (Bool, String?) -> Void) {
        if settings.openaiAsrModels.contains(where: { $0.id == modelId }) {
            workerQueue.async {
                guard let path = VoiceFFI.recordingPath(for: id),
                      let wavData = try? Data(contentsOf: URL(fileURLWithPath: path))
                else {
                    DispatchQueue.main.async {
                        completion(false, "该条历史记录未保存录音文件，无法重新转写")
                    }
                    return
                }
                let prep = VoiceFFI.prepareOpenAIRequest(model: modelId, language: language)
                guard let plan = prep.plan else {
                    DispatchQueue.main.async {
                        completion(false, prep.error ?? "未找到 OpenAI API 模型配置")
                    }
                    return
                }
                self.retranscribeOpenAIASR.transcribe(wavData: wavData, plan: plan) { result, inferenceMs in
                    switch result {
                    case .failure(let err):
                        DispatchQueue.main.async {
                            completion(false, err.localizedDescription)
                        }
                    case .success(let transcript):
                        self.workerQueue.async {
                            let effLang = transcript.detectedLanguage ?? language
                            let res = VoiceFFI.applyExternalRetranscription(
                                id: id,
                                text: transcript.text,
                                modelName: plan.displayName,
                                language: effLang,
                                inferenceMs: inferenceMs
                            )
                            DispatchQueue.main.async {
                                self.refreshHistory()
                                completion(res.entry != nil, res.error)
                            }
                        }
                    }
                }
            }
            return
        }
        workerQueue.async {
            let res = VoiceFFI.retranscribeEntry(id: id, model: modelId, language: language)
            DispatchQueue.main.async {
                self.refreshHistory()
                completion(res.entry != nil, res.error)
            }
        }
    }

    // MARK: - Menu & Shortcut Dictation Lifecycle

    /// Entry point for the macOS status bar top-level menu item ("开始语音输入 / 停止语音输入").
    func toggleDictationFromMenu() {
        switch liveStatus {
        case .recording:
            finishRecording()
        case .transcribing:
            cancelRecording()
        default:
            startRecording(holding: false, rawMode: false)
        }
    }

    private func handleShortcutAction(_ action: VoiceShortcutAction) {
        switch action {
        case .startRecording(let holding, let rawMode):
            startRecording(holding: holding, rawMode: rawMode)
        case .lockHandsFree:
            lockCurrentRecording()
        case .finishRecording:
            finishRecording()
        case .cancelRecording:
            cancelRecording()
        case .pasteLast:
            pasteLastDictation()
        case .switchModel:
            switchAlternateModel()
        }
    }

    func startRecording(holding: Bool, rawMode: Bool) {
        guard !liveStatus.isRecording && liveStatus != .transcribing else { return }

        // Check microphone permission first.
        let micStatus = VoiceAudioCapture.permissionStatus()
        if micStatus == .notDetermined {
            VoiceAudioCapture.requestPermission { [weak self] granted in
                self?.micAuthorized = granted
                if granted {
                    self?.startRecording(holding: holding, rawMode: rawMode)
                } else {
                    self?.reportFailure("需要麦克风权限才能语音输入")
                }
            }
            return
        }
        if micStatus != .authorized {
            reportFailure("麦克风权限未开启，请在语音输入设置中授权")
            return
        }

        // Capture lightweight foreground app info immediately (< 0.1 ms) so microphone
        // startup never blocks on cross-process AppleScript / Accessibility IPC.
        let immediateCtx = paster.captureImmediateContext()
        let needsSyncBrowserHost = settings.processing.modes.contains {
            !$0.browserHosts.isEmpty && $0.speech != nil
        }
        let initialCtx: VoiceAppContext
        if needsSyncBrowserHost {
            initialCtx = paster.enrichContext(immediateCtx, includeScreenVocabulary: settings.screenVocabulary)
            contextLock.lock()
            activeContext = initialCtx
            contextGroup = nil
            contextLock.unlock()
        } else {
            initialCtx = immediateCtx
            let group = DispatchGroup()
            group.enter()
            contextLock.lock()
            activeContext = immediateCtx
            contextGroup = group
            contextLock.unlock()
            let includeScreen = settings.screenVocabulary
            contextQueue.async { [weak self] in
                defer { group.leave() }
                guard let self else { return }
                let enriched = self.paster.enrichContext(immediateCtx, includeScreenVocabulary: includeScreen)
                self.contextLock.lock()
                if self.contextGroup === group {
                    self.activeContext = enriched
                }
                self.contextLock.unlock()
            }
        }

        activeRawMode = rawMode
        let resolvedSelection = resolveModelForContext(initialCtx)
        let targetModelId = resolvedSelection.model
        let targetLang = resolvedSelection.language

        if targetModelId == "apple_speech" {
            let speechStatus = VoiceAppleSpeech.authorizationStatus()
            if speechStatus == .notDetermined {
                VoiceAppleSpeech.requestAuthorization { [weak self] ok in
                    self?.speechAuthorized = ok
                    if ok {
                        self?.startRecording(holding: holding, rawMode: rawMode)
                    } else {
                        self?.reportFailure("未授权 Apple 语音识别，可改用本地 GGUF 模型")
                    }
                }
                return
            }
            if speechStatus != .authorized {
                reportFailure("未授权 Apple 语音识别，请在系统设置开启或下载本地模型")
                return
            }
            usingAppleSpeech = true
            usingOpenAIASR = false
            usingLiveStreaming = false
        } else if settings.openaiAsrModels.contains(where: { $0.id == targetModelId }) {
            usingAppleSpeech = false
            usingOpenAIASR = true
            activeOpenAIModelId = targetModelId
            usingLiveStreaming = false
        } else {
            // Only hit disk (`refreshModels`) if the cached snapshot does not already confirm install.
            var entry = modelsSnapshot?.models.first(where: { $0.id == targetModelId })
            if entry?.installed != true {
                refreshModels()
                entry = modelsSnapshot?.models.first(where: { $0.id == targetModelId })
            }
            guard let entry, entry.installed else {
                VoiceHudController.shared.showNotice("尚未下载所选语音模型，请先下载或切换为 Apple 系统识别 / OpenAI API", duration: 3.2)
                VoiceStudioWindowController.shared.showWindow(nil, pane: .general)
                hotkeyMonitor.syncExternalState(isRecording: false, handsFree: false)
                return
            }
            usingAppleSpeech = false
            usingOpenAIASR = false
        }

        // Engage audio environment (mute / duck / pause media) & play start tone.
        let includePreRoll = settings.recordingAudioBehavior == .doNothing
        audioEnv.engage(behavior: settings.recordingAudioBehavior, duckFraction: settings.recordingDuckVolume)
        soundPlayer.play(
            theme: settings.soundTheme,
            cue: "start",
            volume: settings.soundEffectVolume,
            enabled: settings.soundEffects
        )

        if usingAppleSpeech {
            let vocab = settings.vocabulary.map(\.term) + initialCtx.screenTerms
            let res = appleSpeech.start(languageCode: targetLang, contextualStrings: vocab) { [weak self] partial in
                guard let self else { return }
                DispatchQueue.main.async {
                    self.liveTranscript = partial
                    if self.settings.liveTextPreview {
                        VoiceHudController.shared.setLiveTranscript(partial)
                    }
                    self.checkStopPhrase(partial: partial)
                }
            }
            if case .failure(let err) = res {
                audioEnv.restore()
                reportFailure(err.localizedDescription)
                return
            }
        } else if !usingOpenAIASR {
            streamChunkBuffer.removeAll(keepingCapacity: true)
            streamInFlight = false
            workerQueue.async { [weak self] in
                guard let self else { return }
                let ctx = self.resolvedActiveContext(maxWaitMs: 120)
                let streams = VoiceFFI.streamBegin(context: ctx)
                DispatchQueue.main.async {
                    self.usingLiveStreaming = streams
                }
            }
        }

        let capRes = audioCapture.startRecording(
            preferredMic: settings.microphone,
            avoidBluetooth: settings.avoidBluetoothMicrophone,
            includePreRoll: includePreRoll
        )
        switch capRes {
        case .failure(let err):
            audioEnv.restore()
            if usingAppleSpeech { appleSpeech.cancel() }
            reportFailure(err.localizedDescription)
        case .success(let sr):
            NSLog(
                "Hime Voice: recording started (holding=%d raw=%d model=%@ sr=%u openAI=%d)",
                holding ? 1 : 0,
                rawMode ? 1 : 0,
                targetModelId,
                sr,
                usingOpenAIASR ? 1 : 0
            )
            streamSampleRate = sr
            recordingStartedAt = Date()
            liveTranscript = ""
            liveStatus = .recording(holding: holding, rawMode: rawMode)
            hotkeyMonitor.syncExternalState(isRecording: true, handsFree: !holding)
            VoiceHudController.shared.sendEvent(["event": "start", "holding": holding])
        }
    }

    func lockCurrentRecording() {
        guard case .recording(_, let raw) = liveStatus else { return }
        liveStatus = .recording(holding: false, rawMode: raw)
        hotkeyMonitor.syncExternalState(isRecording: true, handsFree: true)
        VoiceHudController.shared.sendEvent(["event": "holding", "holding": false])
    }

    func cancelRecording() {
        guard liveStatus.isRecording || liveStatus == .transcribing else { return }
        audioCapture.cancelRecording(releaseEngineWhenDone: settings.releaseMicrophoneWhileIdle)
        audioEnv.restore()
        if usingAppleSpeech {
            appleSpeech.cancel()
        } else if usingOpenAIASR {
            openAIASR.cancel()
        } else {
            VoiceFFI.cancelInflight()
            VoiceFFI.streamCancel()
        }
        usingLiveStreaming = false
        usingAppleSpeech = false
        usingOpenAIASR = false
        liveStatus = .idle
        liveTranscript = ""
        liveMicLevel = 0
        hotkeyMonitor.syncExternalState(isRecording: false, handsFree: false)
        VoiceHudController.shared.setLiveTranscript("")
        VoiceHudController.shared.sendEvent(["event": "cancel"])
        soundPlayer.play(
            theme: settings.soundTheme,
            cue: "cancel",
            volume: settings.soundEffectVolume,
            enabled: settings.soundEffects
        )
    }

    func finishRecording() {
        guard liveStatus.isRecording else { return }
        let rawMode = activeRawMode
        let isApple = usingAppleSpeech
        let isOpenAI = usingOpenAIASR
        let openAIModelId = activeOpenAIModelId
        let audioMs = UInt64(max(0, Date().timeIntervalSince(recordingStartedAt) * 1000))

        liveStatus = .transcribing
        lastActivityAt = Date()
        hotkeyMonitor.syncExternalState(isRecording: false, handsFree: false)
        VoiceHudController.shared.sendEvent(["event": "processing"])
        soundPlayer.play(
            theme: settings.soundTheme,
            cue: "stop",
            volume: settings.soundEffectVolume,
            enabled: settings.soundEffects
        )

        audioCapture.stopRecording(
            releaseTailMs: 200,
            releaseEngineWhenDone: settings.releaseMicrophoneWhileIdle
        ) { [weak self] samples, sampleRate in
            guard let self else { return }
            self.audioEnv.restore()
            DispatchQueue.main.async { self.liveMicLevel = 0 }

            if isApple {
                self.appleSpeech.finish { result, inferenceMs in
                    switch result {
                    case .failure(let err):
                        DispatchQueue.main.async {
                            self.reportFailure(err.localizedDescription)
                        }
                    case .success(let text):
                        self.workerQueue.async {
                            let ctx = self.resolvedActiveContext(maxWaitMs: 150)
                            let lang = self.resolveModelForContext(ctx).language
                            guard let outcome = VoiceFFI.finalizeExternalTranscript(
                                text: text,
                                language: lang,
                                modelName: "Apple 系统语音识别",
                                audioMs: audioMs,
                                inferenceMs: inferenceMs,
                                context: ctx,
                                rawMode: rawMode
                            ) else {
                                DispatchQueue.main.async { self.reportFailure("后处理失败") }
                                return
                            }
                            self.deliverOutcome(outcome, context: ctx, rawMode: rawMode)
                        }
                    }
                }
            } else if isOpenAI {
                let keepRec = self.settings.keepRecordings
                self.workerQueue.async {
                    let ctx = self.resolvedActiveContext(maxWaitMs: 150)
                    let encoded = VoiceOpenAIASR.encodeWav16kMono(samples: samples, sampleRate: sampleRate)
                    if encoded.isSilence {
                        NSLog(
                            "Hime Voice: OpenAI clip rejected as silence (samples=%d sr=%u heldMs=%llu audioMs=%llu peak=%.1fdB rms=%.1fdB)",
                            samples.count,
                            sampleRate,
                            audioMs,
                            encoded.audioMs,
                            encoded.peakDbfs,
                            encoded.rmsDbfs
                        )
                        DispatchQueue.main.async {
                            self.usingOpenAIASR = false
                            self.liveStatus = .idle
                            self.liveTranscript = ""
                            VoiceHudController.shared.setLiveTranscript("")
                            VoiceHudController.shared.sendEvent(["event": "cancel"])
                            if samples.isEmpty {
                                VoiceHudController.shared.showNotice("未采集到麦克风音频，请重试", duration: 2.4)
                            } else if audioMs >= 450 {
                                VoiceHudController.shared.showNotice("未检测到有效语音，请检查麦克风或重试", duration: 2.2)
                            }
                        }
                        return
                    }
                    let prep = VoiceFFI.prepareOpenAIRequest(model: openAIModelId, language: nil, context: ctx)
                    guard let plan = prep.plan else {
                        DispatchQueue.main.async {
                            self.usingOpenAIASR = false
                            self.reportFailure(prep.error ?? "OpenAI API 模型配置无效")
                        }
                        return
                    }
                    var tempWavPath: String? = nil
                    if keepRec {
                        let tmp = FileManager.default.temporaryDirectory
                            .appendingPathComponent("hime-voice-\(UUID().uuidString).wav")
                        if (try? encoded.wavData.write(to: tmp, options: .atomic)) != nil {
                            tempWavPath = tmp.path
                        }
                    }
                    self.openAIASR.transcribe(wavData: encoded.wavData, plan: plan) { result, inferenceMs in
                        switch result {
                        case .failure(let err):
                            if let p = tempWavPath {
                                try? FileManager.default.removeItem(atPath: p)
                            }
                            if case .cancelled = err {
                                return
                            }
                            DispatchQueue.main.async {
                                self.usingOpenAIASR = false
                                self.reportFailure(err.localizedDescription)
                            }
                        case .success(let transcript):
                            self.workerQueue.async {
                                let effLang = transcript.detectedLanguage ?? plan.language
                                guard let outcome = VoiceFFI.finalizeExternalTranscript(
                                    text: transcript.text,
                                    language: effLang,
                                    modelName: plan.displayName,
                                    audioMs: encoded.audioMs,
                                    inferenceMs: inferenceMs,
                                    context: ctx,
                                    rawMode: rawMode,
                                    wavPath: tempWavPath
                                ) else {
                                    if let p = tempWavPath {
                                        try? FileManager.default.removeItem(atPath: p)
                                    }
                                    DispatchQueue.main.async {
                                        self.usingOpenAIASR = false
                                        self.reportFailure("后处理失败")
                                    }
                                    return
                                }
                                DispatchQueue.main.async {
                                    self.usingOpenAIASR = false
                                }
                                self.deliverOutcome(outcome, context: ctx, rawMode: rawMode)
                            }
                        }
                    }
                }
            } else {
                self.workerQueue.async {
                    let ctx = self.resolvedActiveContext(maxWaitMs: 150)
                    if samples.isEmpty {
                        NSLog("Hime Voice: local clip has 0 samples (heldMs=%llu sr=%u)", audioMs, sampleRate)
                        DispatchQueue.main.async {
                            self.liveStatus = .idle
                            self.liveTranscript = ""
                            VoiceHudController.shared.setLiveTranscript("")
                            VoiceHudController.shared.sendEvent(["event": "cancel"])
                            VoiceHudController.shared.showNotice("未采集到麦克风音频，请重试", duration: 2.4)
                        }
                        return
                    }
                    guard let outcome = VoiceFFI.transcribePCM(
                        samples: samples,
                        sampleRate: sampleRate,
                        context: ctx,
                        rawMode: rawMode
                    ) else {
                        DispatchQueue.main.async { self.reportFailure("本地语音推理失败") }
                        return
                    }
                    self.deliverOutcome(outcome, context: ctx, rawMode: rawMode)
                }
            }
        }
    }

    /// Wait briefly for background browser-host & screen-vocabulary enrichment
    /// launched in `startRecording`, never blocking the Main Thread.
    private func resolvedActiveContext(maxWaitMs: Int) -> VoiceAppContext {
        contextLock.lock()
        let group = contextGroup
        let current = activeContext
        contextLock.unlock()
        if let group {
            _ = group.wait(timeout: .now() + .milliseconds(maxWaitMs))
            contextLock.lock()
            let updated = activeContext
            contextLock.unlock()
            return updated
        }
        return current
    }

    private func deliverOutcome(_ outcome: VoiceDictationOutcome, context: VoiceAppContext, rawMode: Bool) {
        if !outcome.ok {
            DispatchQueue.main.async {
                self.reportFailure(outcome.error ?? "转写失败")
            }
            return
        }
        if !outcome.speechDetected || outcome.insertText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            NSLog(
                "Hime Voice: empty/no-speech outcome (speechDetected=%d rawLen=%d audioMs=%llu inferMs=%llu)",
                outcome.speechDetected ? 1 : 0,
                outcome.rawText.count,
                outcome.audioMs,
                outcome.inferenceMs
            )
            DispatchQueue.main.async {
                self.liveStatus = .idle
                self.liveTranscript = ""
                VoiceHudController.shared.setLiveTranscript("")
                VoiceHudController.shared.sendEvent(["event": "cancel"])
            }
            return
        }

        // Check optional LLM rewrite on the resolved mode (skipped in Raw mode).
        let mode = resolveMode(for: context)
        let shouldRewrite = !rawMode
            && mode.rewrite.enabled
            && !mode.rewrite.endpoint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !mode.rewrite.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && (mode.rewrite.skipUnderWords == 0 || wordCount(outcome.finalText) >= Int(mode.rewrite.skipUnderWords))

        if shouldRewrite {
            runOpenAIRewrite(text: outcome.finalText, config: mode.rewrite) { [weak self] rewritten in
                guard let self else { return }
                let finalToInsert = (rewritten?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap {
                    $0.isEmpty ? nil : $0
                } ?? outcome.insertText
                self.finishDelivery(insertText: finalToInsert)
            }
        } else {
            finishDelivery(insertText: outcome.insertText)
        }
    }

    private func finishDelivery(insertText: String) {
        DispatchQueue.main.async {
            self.paster.insertText(
                insertText,
                copyOnly: self.settings.copyOnly,
                restoreClipboard: self.settings.restoreClipboard,
                watchCorrections: self.settings.learnFromCorrections
            )
            self.liveStatus = .idle
            self.liveTranscript = ""
            self.lastActivityAt = Date()
            VoiceHudController.shared.setLiveTranscript("")
            VoiceHudController.shared.sendEvent(["event": "done"])
            self.soundPlayer.play(
                theme: self.settings.soundTheme,
                cue: "done",
                volume: self.settings.soundEffectVolume,
                enabled: self.settings.soundEffects
            )
            self.refreshHistory()
            self.engineStatus = VoiceFFI.engineStatus()
        }
    }

    func pasteLastDictation() {
        guard let text = VoiceFFI.lastPasteText(), !text.isEmpty else {
            VoiceHudController.shared.showNotice("暂无可粘贴的语音历史", duration: 1.8)
            return
        }
        paster.insertText(
            text,
            copyOnly: false,
            restoreClipboard: settings.restoreClipboard,
            watchCorrections: false
        )
        soundPlayer.play(
            theme: settings.soundTheme,
            cue: "done",
            volume: settings.soundEffectVolume,
            enabled: settings.soundEffects
        )
    }

    private func switchAlternateModel() {
        guard let other = settings.modelSwitchOther else { return }
        let current = settings.selection
        commitSettings { s in
            s.selection = other
            s.modelSwitchOther = current
        }
        let name = modelsSnapshot?.models.first(where: { $0.id == other.model })?.name ?? other.model
        VoiceHudController.shared.showNotice("已切换模型：\(name)", duration: 1.8)
    }

    private func handleLiveAudioChunk(_ chunk: [Float], sampleRate: UInt32) {
        if usingAppleSpeech {
            appleSpeech.appendMonoPCM(chunk, sampleRate: sampleRate)
            return
        }
        guard usingLiveStreaming else { return }
        streamQueue.async { [weak self] in
            guard let self else { return }
            self.streamChunkBuffer.append(contentsOf: chunk)
            self.streamSampleRate = sampleRate
            // Feed streaming models every ~240ms to keep GPU overhead low.
            let minBatch = Int(Double(sampleRate) * 0.24)
            guard !self.streamInFlight, self.streamChunkBuffer.count >= minBatch else { return }
            let batch = self.streamChunkBuffer
            self.streamChunkBuffer.removeAll(keepingCapacity: true)
            self.streamInFlight = true
            let partial = VoiceFFI.streamFeed(samples: batch, sampleRate: sampleRate)
            self.streamInFlight = false
            if let partial, !partial.full.isEmpty {
                DispatchQueue.main.async {
                    self.liveTranscript = partial.full
                    if self.settings.liveTextPreview {
                        VoiceHudController.shared.setLiveTranscript(partial.full)
                    }
                    self.checkStopPhrase(partial: partial.full)
                }
            }
        }
    }

    private func checkStopPhrase(partial: String) {
        guard settings.stopPhraseEnabled,
              case .recording(let holding, _) = liveStatus,
              !holding
        else { return }
        let phrase = settings.stopPhrase.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !phrase.isEmpty else { return }
        let cleaned = partial
            .trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(.punctuationCharacters))
            .lowercased()
        if cleaned.hasSuffix(phrase) {
            finishRecording()
        }
    }

    private func reportFailure(_ message: String) {
        NSLog("Hime Voice: failure: %@", message)
        liveStatus = .error(message)
        lastNotice = message
        liveMicLevel = 0
        hotkeyMonitor.syncExternalState(isRecording: false, handsFree: false)
        VoiceHudController.shared.sendEvent(["event": "failed"])
        VoiceHudController.shared.showNotice(message, duration: 3.0)
        soundPlayer.play(
            theme: settings.soundTheme,
            cue: "error",
            volume: settings.soundEffectVolume,
            enabled: settings.soundEffects
        )
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { [weak self] in
            if case .error = self?.liveStatus {
                self?.liveStatus = .idle
            }
        }
    }

    // MARK: - Mode Resolution & Optional LLM Rewrite

    private func resolveMode(for ctx: VoiceAppContext) -> VoiceDictationMode {
        for mode in settings.processing.modes {
            if let host = ctx.browserHost?.lowercased(),
               mode.browserHosts.contains(where: {
                   let p = $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                   return !p.isEmpty && (host == p || host.hasSuffix(".\(p)"))
               }) {
                return mode
            }
            let app = ctx.appName?.lowercased()
            let bundle = ctx.bundleId?.lowercased()
            if mode.applications.contains(where: {
                let t = $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                return !t.isEmpty && (t == app || t == bundle)
            }) {
                return mode
            }
        }
        return settings.processing.defaultMode
    }

    private func resolveModelForContext(_ ctx: VoiceAppContext) -> VoiceModelChoice {
        resolveMode(for: ctx).speech ?? settings.selection
    }

    private func wordCount(_ text: String) -> Int {
        let latin = text.split(whereSeparator: { $0.isWhitespace }).count
        let cjk = text.unicodeScalars.filter { (0x4E00...0x9FFF).contains($0.value) }.count
        return max(latin, cjk)
    }

    private func runOpenAIRewrite(
        text: String,
        config: VoiceRewriteSettings,
        completion: @escaping (String?) -> Void
    ) {
        guard let url = URL(string: config.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            completion(nil)
            return
        }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.timeoutInterval = TimeInterval(max(5, config.deadlineSeconds))
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if !config.apiKey.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            req.setValue("Bearer \(config.apiKey.trimmingCharacters(in: .whitespacesAndNewlines))", forHTTPHeaderField: "Authorization")
        }
        let body: [String: Any] = [
            "model": config.model,
            "temperature": 0.1,
            "messages": [
                ["role": "system", "content": config.prompt],
                ["role": "user", "content": text],
            ],
        ]
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)

        URLSession.shared.dataTask(with: req) { data, _, _ in
            guard let data,
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let choices = obj["choices"] as? [[String: Any]],
                  let msg = choices.first?["message"] as? [String: Any],
                  let content = msg["content"] as? String
            else {
                completion(nil)
                return
            }
            completion(content)
        }.resume()
    }

    private static func fallbackSettings() -> VoiceSettings {
        VoiceSettings(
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
                        endpoint: "http://127.0.0.1:11434/v1/chat/completions",
                        apiKey: "",
                        model: "",
                        prompt: "将语音转写整理为自然、准确、无口癖的书面表达，保持原意不变。",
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
    }
}
