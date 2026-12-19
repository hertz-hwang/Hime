// Hime macOS voice input — General settings pane, Speech Model Picker sheet,
// Sound Themes sheet, and Shortcuts overview pane.

import Cocoa
import SwiftUI

struct VoiceGeneralPaneView: View {
    @EnvironmentObject private var voice: VoiceCoordinator
    @EnvironmentObject private var downloader: VoiceModelDownloader

    @State private var showingModelPicker = false
    @State private var showingSoundSheet = false
    @State private var showingOpenAIEditor = false
    @State private var editingOpenAIEndpoint: VoiceOpenAIAsrEndpoint? = nil
    @State private var demoHudActive = false

    private var activeModelEntry: VoiceModelStatusEntry? {
        voice.selectedModelEntry()
    }

    var body: some View {
        VStack(spacing: 0) {
            VoiceSectionHeader("通用", subtitle: "本地离线语音识别、全局快捷键、音频环境与悬浮指示器")
            Divider()
            Form {
                if !voice.micAuthorized || !voice.accessibilityTrusted {
                    Section("系统权限") {
                        if !voice.micAuthorized {
                            LabeledContent {
                                Button("授予权限") {
                                    voice.requestMicrophonePermission()
                                }
                            } label: {
                                Label("麦克风权限", systemImage: "mic.slash.fill")
                                    .foregroundStyle(.orange)
                                Text("用于采集语音并本地转写，音频不会离开本机")
                            }
                        }
                        if !voice.accessibilityTrusted {
                            LabeledContent {
                                Button("打开辅助功能设置") {
                                    voice.requestAccessibilityPermission()
                                }
                            } label: {
                                Label("辅助功能权限（全局快捷键与跨应用上屏）", systemImage: "hand.raised.fill")
                                    .foregroundStyle(.orange)
                                Text("未开启时仍可在嗨输入法菜单中触发并直接上屏；开启后支持任意应用按住说话")
                            }
                        }
                    }
                }

                Section("语音识别与快捷键") {
                    Toggle(isOn: Binding(
                        get: { voice.settings.enabled },
                        set: { v in voice.commitSettings { $0.enabled = v } }
                    )) {
                        Text("启用全局语音输入快捷键")
                        Text("按住或单击快捷键即可在任意输入框语音听写")
                    }

                    LabeledContent("语音输入快捷键") {
                        VoiceShortcutRecorderControl(
                            slot: "dictation",
                            binding: voice.settings.dictationHotkey,
                            allowClear: false
                        ) { next in
                            if let next {
                                voice.commitSettings { $0.dictationHotkey = next }
                            }
                        }
                    }

                    Picker("触发方式", selection: Binding(
                        get: { voice.settings.shortcutMode },
                        set: { v in voice.commitSettings { $0.shortcutMode = v } }
                    )) {
                        ForEach(VoiceShortcutMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .pickerStyle(.segmented)

                    if let lone = voice.settings.dictationHotkey.modifiers.loneSidedModifier,
                       voice.settings.dictationHotkey.isModifierOnly {
                        Picker("修饰键位置", selection: Binding(
                            get: { lone.side },
                            set: { side in
                                voice.commitSettings { s in
                                    switch lone.kind {
                                    case "control": s.dictationHotkey.modifiers.control = side
                                    case "option": s.dictationHotkey.modifiers.option = side
                                    case "shift": s.dictationHotkey.modifiers.shift = side
                                    case "command": s.dictationHotkey.modifiers.command = side
                                    default: break
                                    }
                                }
                            }
                        )) {
                            ForEach(VoiceModifierSide.allCases) { side in
                                Text(side.label).tag(side)
                            }
                        }
                    }

                    if voice.settings.shortcutMode == .hold {
                        Toggle(isOn: Binding(
                            get: { voice.settings.doubleTapLock },
                            set: { v in voice.commitSettings { $0.doubleTapLock = v } }
                        )) {
                            Text("双击快捷键锁定免提录音")
                            Text("300ms 内连按两次快捷键进入免提模式，再按一次结束并上屏")
                        }
                    }

                    Picker("识别语言", selection: Binding(
                        get: { voice.settings.selection.language },
                        set: { lang in
                            voice.commitSettings { $0.selection.language = lang }
                        }
                    )) {
                        ForEach(voice.modelsSnapshot?.languages ?? [
                            VoiceLanguageOption(code: "zh", label: "中文 (普通话)"),
                            VoiceLanguageOption(code: "en", label: "英语 (English)"),
                            VoiceLanguageOption(code: "auto", label: "自动检测 (Auto)"),
                        ]) { opt in
                            Text(opt.label).tag(opt.code)
                        }
                    }

                    if ["zh", "yue", "auto"].contains(voice.settings.selection.language) {
                        Picker("中文字体标准", selection: Binding(
                            get: { voice.settings.chineseScript },
                            set: { sc in voice.commitSettings { $0.chineseScript = sc } }
                        )) {
                            ForEach(VoiceChineseScript.allCases) { sc in
                                Text(sc.label).tag(sc)
                            }
                        }
                    }

                    LabeledContent {
                        HStack(spacing: 8) {
                            if downloader.isDownloading && downloader.currentModelId == voice.settings.selection.model {
                                ProgressView(value: downloader.progress)
                                    .frame(width: 90)
                                Text("\(Int(downloader.progress * 100))%")
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(.secondary)
                                Button("取消") {
                                    downloader.cancelDownload()
                                }
                                .controlSize(.small)
                            } else if let entry = activeModelEntry, !entry.installed && !entry.isSystem && !entry.isRemote,
                                      let snap = voice.modelsSnapshot {
                                Button("下载模型 (\(formatByteSize(entry.expectedBytes)))") {
                                    downloader.downloadModel(entry, snapshot: snap) { ok, _ in
                                        voice.refreshModels()
                                        if ok { voice.prepareActiveModelInBackground() }
                                    }
                                }
                                .controlSize(.small)
                                .buttonStyle(.borderedProminent)
                            }
                            Button {
                                showingModelPicker = true
                            } label: {
                                HStack(spacing: 4) {
                                    Text(activeModelEntry?.name ?? voice.settings.selection.model)
                                    Image(systemName: "chevron.right")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                            }
                            .buttonStyle(.bordered)
                        }
                    } label: {
                        Text("语音识别模型")
                        if let entry = activeModelEntry {
                            if entry.isRemote {
                                Text("OpenAI API · \(entry.apiModel) · \(entry.localPath)")
                            } else if entry.isSystem {
                                Text("macOS 系统内置，无需下载即可使用")
                            } else if entry.installed {
                                let backend = voice.engineStatus?.backend ?? "Metal GPU"
                                Text("已安装 · \(formatByteSize(entry.installedBytes ?? entry.expectedBytes)) · 推理后端：\(backend)")
                            } else {
                                Text("尚未下载本地模型；可点击下载、添加自定义 OpenAI API，或选择「Apple 系统语音识别」")
                                    .foregroundStyle(.orange)
                            }
                        }
                    }

                    LabeledContent {
                        HStack(spacing: 8) {
                            if let entry = activeModelEntry, entry.isRemote,
                               let cfg = voice.openAIModelConfig(for: entry.id) {
                                Button("编辑当前 API…") {
                                    editingOpenAIEndpoint = cfg
                                    showingOpenAIEditor = true
                                }
                                .controlSize(.small)
                            }
                            Button("添加 OpenAI API…") {
                                editingOpenAIEndpoint = nil
                                showingOpenAIEditor = true
                            }
                            .controlSize(.small)
                        }
                    } label: {
                        Text("自定义 OpenAI API")
                        if voice.settings.openaiAsrModels.isEmpty {
                            Text("支持本地 mlx-serve / mlx-audio / vLLM 或云端 /v1/audio/transcriptions 接口")
                        } else {
                            Text("已配置 \(voice.settings.openaiAsrModels.count) 个 OpenAI 兼容语音接口，可在模型列表中直接选用")
                        }
                    }

                    if activeModelEntry?.isSystem != true && activeModelEntry?.isRemote != true {
                        Picker("推理计算设备", selection: Binding(
                            get: { voice.settings.computeDevice },
                            set: { dev in voice.commitSettings { $0.computeDevice = dev } }
                        )) {
                            ForEach(VoiceComputeDevice.allCases) { dev in
                                Text(dev.label).tag(dev)
                            }
                        }
                    }
                }

                Section("音频与麦克风") {
                    LabeledContent("麦克风设备") {
                        HStack(spacing: 8) {
                            VoiceMicLevelBars(
                                level: voice.liveMicLevel,
                                active: !voice.settings.releaseMicrophoneWhileIdle || voice.liveStatus.isRecording
                            )
                            Picker("", selection: Binding(
                                get: { voice.settings.microphone ?? "" },
                                set: { uid in
                                    voice.commitSettings { $0.microphone = uid.isEmpty ? nil : uid }
                                }
                            )) {
                                Text("跟随系统默认").tag("")
                                ForEach(voice.audioDevices) { dev in
                                    Text(dev.isBluetooth ? "\(dev.name) (蓝牙)" : dev.name)
                                        .tag(dev.uid)
                                }
                            }
                            .labelsHidden()
                            .frame(maxWidth: 230)
                        }
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.releaseMicrophoneWhileIdle },
                        set: { v in voice.commitSettings { $0.releaseMicrophoneWhileIdle = v } }
                    )) {
                        Text("空闲时关闭麦克风")
                        Text("仅在语音输入时打开麦克风（不常驻橙色圆点）；关闭后可零延迟启动并带 450ms 预录缓存")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.avoidBluetoothMicrophone },
                        set: { v in voice.commitSettings { $0.avoidBluetoothMicrophone = v } }
                    )) {
                        Text("系统默认时优先使用 Mac 内置麦克风（避开蓝牙耳机）")
                        Text("避免 AirPods 等蓝牙耳机切入通话音质模式导致背景音乐变糊")
                    }

                    Picker("听写时的其他系统音频", selection: Binding(
                        get: { voice.settings.recordingAudioBehavior },
                        set: { b in voice.commitSettings { $0.recordingAudioBehavior = b } }
                    )) {
                        ForEach(VoiceRecordingAudioBehavior.allCases) { b in
                            Text(b.label).tag(b)
                        }
                    }

                    if voice.settings.recordingAudioBehavior == .duck {
                        LabeledContent("压低后音量比例") {
                            HStack(spacing: 10) {
                                Slider(
                                    value: Binding(
                                        get: { Double(voice.settings.recordingDuckVolume) },
                                        set: { v in voice.commitSettings { $0.recordingDuckVolume = Float(v) } }
                                    ),
                                    in: 0.0...0.8,
                                    step: 0.05
                                )
                                .frame(width: 150)
                                Text("\(Int((voice.settings.recordingDuckVolume * 100).rounded()))%")
                                    .monospacedDigit()
                                    .frame(width: 38, alignment: .trailing)
                            }
                        }
                    }

                    LabeledContent("提示音效") {
                        Button {
                            showingSoundSheet = true
                        } label: {
                            HStack(spacing: 4) {
                                Text(voice.settings.soundEffects
                                     ? "\(voice.settings.soundTheme.label) · \(Int((voice.settings.soundEffectVolume * 100).rounded()))%"
                                     : "已关闭")
                                Image(systemName: "chevron.right")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .buttonStyle(.bordered)
                    }
                }

                Section("悬浮指示器 (声波点阵 HUD)") {
                    Picker("显示位置", selection: Binding(
                        get: { voice.settings.indicatorPosition },
                        set: { p in voice.commitSettings { $0.indicatorPosition = p } }
                    )) {
                        ForEach(VoiceIndicatorPosition.allCases) { p in
                            Text(p.label).tag(p)
                        }
                    }

                    if voice.settings.indicatorPosition == .top {
                        Picker("顶部形态", selection: Binding(
                            get: { voice.settings.indicatorPlacement },
                            set: { p in voice.commitSettings { $0.indicatorPlacement = p } }
                        )) {
                            ForEach(VoiceIndicatorPlacement.allCases) { p in
                                Text(p.label).tag(p)
                            }
                        }
                    }

                    Picker("转写动画样式", selection: Binding(
                        get: { voice.settings.hudProcessingStyle },
                        set: { s in voice.commitSettings { $0.hudProcessingStyle = s } }
                    )) {
                        ForEach(VoiceHudProcessingStyle.allCases) { s in
                            Text(s.label).tag(s)
                        }
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.liveTextPreview },
                        set: { v in voice.commitSettings { $0.liveTextPreview = v } }
                    )) {
                        Text("流式模型实时预览文字")
                        Text("使用流式模型（Nemotron / Parakeet / Apple 系统识别）时在浮窗下方实时显示候选句")
                    }

                    LabeledContent("预览指示器动画") {
                        Button(demoHudActive ? "停止预览" : "播放模拟人声波形") {
                            demoHudActive.toggle()
                            voice.previewHudDemo(enabled: demoHudActive)
                        }
                        .controlSize(.small)
                    }
                }

                Section("上屏与历史记录") {
                    Toggle(isOn: Binding(
                        get: { voice.settings.restoreClipboard },
                        set: { v in voice.commitSettings { $0.restoreClipboard = v } }
                    )) {
                        Text("跨应用粘贴后自动恢复原剪贴板")
                        Text("嗨输入法处于当前输入框时直接无痕上屏；在其他应用通过剪贴板粘贴后自动还原")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.copyOnly },
                        set: { v in voice.commitSettings { $0.copyOnly = v } }
                    )) {
                        Text("仅复制到剪贴板（不自动粘贴）")
                    }

                    Picker("历史保留时长", selection: Binding(
                        get: { voice.settings.historyRetention },
                        set: { r in voice.commitSettings { $0.historyRetention = r } }
                    )) {
                        ForEach(VoiceHistoryRetention.allCases) { r in
                            Text(r.label).tag(r)
                        }
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.keepRecordings },
                        set: { v in voice.commitSettings { $0.keepRecordings = v } }
                    )) {
                        Text("保留语音录音文件（用于回放与换模型重新转写）")
                        Text("仅保存在本机 owner-only 目录，总上限 256 MB，随历史自动清理")
                    }
                }
            }
            .formStyle(.grouped)
        }
        .sheet(isPresented: $showingModelPicker) {
            VoiceModelPickerSheet()
                .environmentObject(voice)
                .environmentObject(downloader)
        }
        .sheet(isPresented: $showingSoundSheet) {
            VoiceSoundThemesSheet()
                .environmentObject(voice)
        }
        .sheet(isPresented: $showingOpenAIEditor) {
            VoiceOpenAIModelEditorSheet(initial: editingOpenAIEndpoint)
                .environmentObject(voice)
        }
    }
}

// MARK: - Speech Model Picker Sheet

struct VoiceModelPickerSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var voice: VoiceCoordinator
    @EnvironmentObject private var downloader: VoiceModelDownloader

    @State private var filterText: String = ""
    @State private var showAllLanguages: Bool = true
    @State private var importNotice: String?
    @State private var showingOpenAIEditor = false
    @State private var editingOpenAIEndpoint: VoiceOpenAIAsrEndpoint? = nil

    private var filteredModels: [VoiceModelStatusEntry] {
        let all = voice.modelsSnapshot?.models ?? []
        let lang = voice.settings.selection.language
        let q = filterText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return all.filter { entry in
            let langOK = showAllLanguages || entry.isSystem || entry.isRemote || entry.supports(language: lang)
            let searchOK = q.isEmpty
                || entry.name.lowercased().contains(q)
                || entry.summary.lowercased().contains(q)
                || entry.architecture.lowercased().contains(q)
                || entry.apiModel.lowercased().contains(q)
                || entry.apiBaseUrl.lowercased().contains(q)
            return langOK && searchOK
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("选择语音识别模型")
                        .font(.headline)
                    Text("支持本地 GGUF（Metal GPU / CPU）、自定义 OpenAI API（如 mlx-serve）与 Apple 系统语音识别")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("添加 OpenAI API…") {
                    editingOpenAIEndpoint = nil
                    showingOpenAIEditor = true
                }
                .controlSize(.small)
                Button("添加本地 GGUF…") {
                    downloader.presentImportPanel { ok, err in
                        voice.refreshModels()
                        importNotice = ok ? "已添加自定义模型" : (err ?? "导入失败")
                    }
                }
                .controlSize(.small)
                Button("完成") {
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(16)

            Divider()

            HStack(spacing: 12) {
                TextField("搜索模型名称或特性…", text: $filterText)
                    .textFieldStyle(.roundedBorder)
                Toggle("显示全部语种", isOn: $showAllLanguages)
                    .toggleStyle(.checkbox)
                Picker("下载源", selection: Binding(
                    get: {
                        voice.settings.hfEndpoint.contains("hf-mirror") ? "https://hf-mirror.com" : "https://huggingface.co"
                    },
                    set: { ep in
                        voice.commitSettings { $0.hfEndpoint = ep }
                    }
                )) {
                    Text("Hugging Face").tag("https://huggingface.co")
                    Text("HF-Mirror（国内镜像）").tag("https://hf-mirror.com")
                }
                .frame(width: 205)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)

            if downloader.isDownloading {
                HStack(spacing: 10) {
                    ProgressView(value: downloader.progress)
                    Text(downloader.isVerifying
                         ? "正在校验 SHA-256…"
                         : "\(downloader.currentModelName) · \(Int(downloader.progress * 100))% · \(ByteCountFormatter.string(fromByteCount: Int64(downloader.bytesPerSecond), countStyle: .file))/s")
                        .font(.caption.monospacedDigit())
                        .lineLimit(1)
                    Button("取消") {
                        downloader.cancelDownload()
                    }
                    .controlSize(.small)
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 8)
            }

            if let err = downloader.errorMessage ?? importNotice {
                Text(err)
                    .font(.caption)
                    .foregroundStyle(downloader.errorMessage != nil ? .red : .green)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 6)
            }

            Divider()

            List(filteredModels) { entry in
                HStack(alignment: .center, spacing: 12) {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 6) {
                            Text(entry.name)
                                .font(.system(size: 13.5, weight: .semibold))
                            if entry.isRemote {
                                Text("OpenAI API")
                                    .font(.system(size: 10.5, weight: .medium))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1.5)
                                    .background(Capsule().fill(Color.purple.opacity(0.16)))
                                    .foregroundStyle(.purple)
                            }
                            if let badge = entry.badgeLabel {
                                Text(badge)
                                    .font(.system(size: 10.5, weight: .medium))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1.5)
                                    .background(Capsule().fill(Color.orange.opacity(0.16)))
                                    .foregroundStyle(.orange)
                            }
                            if entry.streams {
                                Text("实时流式")
                                    .font(.system(size: 10.5, weight: .medium))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1.5)
                                    .background(Capsule().fill(Color.blue.opacity(0.14)))
                                    .foregroundStyle(.blue)
                            }
                            if entry.id == voice.settings.selection.model {
                                Text("当前使用")
                                    .font(.system(size: 10.5, weight: .semibold))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 1.5)
                                    .background(Capsule().fill(Color.green.opacity(0.16)))
                                    .foregroundStyle(.green)
                            }
                        }
                        Text(entry.summary)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        HStack(spacing: 10) {
                            if entry.isRemote {
                                Text(entry.apiModel)
                                Text(entry.localPath)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            } else {
                                if !entry.isSystem {
                                    Text(formatByteSize(entry.expectedBytes))
                                }
                                Text(entry.architecture)
                            }
                            if entry.supportsAuto {
                                Text("自动语种")
                            }
                        }
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                    }
                    Spacer()
                    if entry.installed || entry.isSystem || entry.isRemote {
                        if entry.isRemote, let cfg = voice.openAIModelConfig(for: entry.id) {
                            Button {
                                editingOpenAIEndpoint = cfg
                                showingOpenAIEditor = true
                            } label: {
                                Image(systemName: "square.and.pencil")
                            }
                            .buttonStyle(.borderless)
                            .help("编辑 OpenAI API 配置")
                        }
                        if entry.id != voice.settings.selection.model {
                            Button("选用") {
                                voice.selectModel(id: entry.id)
                            }
                            .controlSize(.small)
                            .buttonStyle(.borderedProminent)
                        } else {
                            Image(systemName: "checkmark.circle.fill")
                                .foregroundStyle(.green)
                        }
                        if !entry.isSystem {
                            Button(role: .destructive) {
                                voice.removeModel(id: entry.id)
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                            .help(entry.isRemote ? "删除 OpenAI API 配置" : "删除本地模型文件")
                        }
                    } else if let snap = voice.modelsSnapshot {
                        Button("下载并选用") {
                            voice.selectModel(id: entry.id)
                            downloader.downloadModel(entry, snapshot: snap) { ok, _ in
                                voice.refreshModels()
                                if ok { voice.prepareActiveModelInBackground() }
                            }
                        }
                        .controlSize(.small)
                        .disabled(downloader.isDownloading)
                    }
                }
                .padding(.vertical, 4)
            }

            Divider()
            HStack {
                if let dir = voice.modelsSnapshot?.modelsDir {
                    Button("打开模型目录") {
                        NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: dir)
                    }
                    .controlSize(.small)
                }
                Spacer()
                Text(voice.modelsSnapshot?.vadInstalled == true ? "Silero VAD v6.2 已就绪" : "下载模型时自动附带 Silero VAD (1.2 MB)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .padding(12)
        }
        .frame(width: 760, height: 560)
        .sheet(isPresented: $showingOpenAIEditor) {
            VoiceOpenAIModelEditorSheet(initial: editingOpenAIEndpoint)
                .environmentObject(voice)
        }
    }
}

// MARK: - OpenAI-Compatible ASR Model Editor Sheet

struct VoiceOpenAIModelEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var voice: VoiceCoordinator

    private let existingId: String
    @State private var name: String
    @State private var baseUrl: String
    @State private var apiKey: String
    @State private var model: String
    @State private var timeoutSeconds: Int
    @State private var sendPrompt: Bool
    @State private var sendLanguage: Bool

    @State private var isProbing: Bool = false
    @State private var discoveredModels: [String] = []
    @State private var probeStatusText: String? = nil
    @State private var probeStatusIsError: Bool = false
    @State private var saveError: String? = nil

    init(initial: VoiceOpenAIAsrEndpoint?) {
        let ep = initial ?? VoiceOpenAIAsrEndpoint()
        self.existingId = ep.id
        _name = State(initialValue: ep.name)
        _baseUrl = State(initialValue: ep.baseUrl)
        _apiKey = State(initialValue: ep.apiKey)
        _model = State(initialValue: ep.model)
        _timeoutSeconds = State(initialValue: Int(ep.timeoutSeconds == 0 ? 60 : ep.timeoutSeconds))
        _sendPrompt = State(initialValue: ep.sendPrompt)
        _sendLanguage = State(initialValue: ep.sendLanguage)
    }

    private var resolvedPostURL: String {
        VoiceOpenAIASR.resolveTranscriptionsURL(baseUrl)
    }

    private var canSave: Bool {
        !baseUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(existingId.isEmpty ? "添加 OpenAI 兼容语音模型" : "编辑 OpenAI 兼容语音模型")
                        .font(.headline)
                    Text("兼容 /v1/audio/transcriptions 接口（支持本地 mlx-serve、mlx-audio、vLLM、whisper.cpp 与云端 API）")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("取消") { dismiss() }
                Button("保存并选用") {
                    save(selectImmediately: true)
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent)
                .disabled(!canSave)
            }
            .padding(16)

            Divider()

            Form {
                Section("快捷预设") {
                    HStack(spacing: 8) {
                        Button("mlx-serve (11234)") {
                            baseUrl = "http://127.0.0.1:11234/v1"
                            model = "mlx-community/Qwen3-ASR-1.7B-8bit"
                            if name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                name = "MLX Qwen3-ASR 1.7B"
                            }
                            apiKey = ""
                        }
                        .controlSize(.small)
                        Button("OpenAI") {
                            baseUrl = "https://api.openai.com/v1"
                            model = "gpt-4o-transcribe"
                            name = "OpenAI gpt-4o-transcribe"
                        }
                        .controlSize(.small)
                        Button("Groq") {
                            baseUrl = "https://api.groq.com/openai/v1"
                            model = "whisper-large-v3-turbo"
                            name = "Groq Whisper Turbo"
                        }
                        .controlSize(.small)
                        Button("SiliconFlow") {
                            baseUrl = "https://api.siliconflow.cn/v1"
                            model = "FunAudioLLM/SenseVoiceSmall"
                            name = "SiliconFlow SenseVoice"
                        }
                        .controlSize(.small)
                    }
                }

                Section("接口与模型") {
                    VStack(alignment: .leading, spacing: 4) {
                        TextField("接口地址 (Base URL，如 http://127.0.0.1:11234/v1)", text: $baseUrl)
                        if !resolvedPostURL.isEmpty {
                            Text("请求地址：POST \(resolvedPostURL)")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                        }
                    }

                    HStack(spacing: 8) {
                        TextField("模型名称（如 mlx-community/Qwen3-ASR-1.7B-8bit）", text: $model)
                        Button {
                            probeServer(fillFirstIfEmpty: true)
                        } label: {
                            if isProbing {
                                ProgressView()
                                    .controlSize(.small)
                            } else {
                                Text("拉取模型")
                            }
                        }
                        .controlSize(.small)
                        .disabled(isProbing || baseUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }

                    if !discoveredModels.isEmpty {
                        Picker("服务已加载模型", selection: $model) {
                            if !discoveredModels.contains(model) && !model.isEmpty {
                                Text("\(model)（当前填写）").tag(model)
                            }
                            ForEach(discoveredModels, id: \.self) { m in
                                Text(m).tag(m)
                            }
                        }
                    }

                    TextField("显示名称（可选，留空则使用模型名称）", text: $name)

                    VStack(alignment: .leading, spacing: 4) {
                        SecureField("API Key（可选，本地 mlx-serve 留空即可）", text: $apiKey)
                        Text("Bearer Token 保存在本机 0600 权限配置文件中，留空时不附带 Authorization 请求头")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }

                Section("请求选项") {
                    Toggle(isOn: $sendPrompt) {
                        Text("传递自定义词表提示 (prompt)")
                        Text("把自定义词表与当前屏幕词汇作为 prompt 字段发给接口，提升专有名词准确率")
                    }
                    Toggle(isOn: $sendLanguage) {
                        Text("传递语言提示 (language)")
                        Text("听写语言设为「自动检测」时自动省略；部分多语种模型关闭后中英混说效果更好")
                    }
                    Stepper("请求超时：\(timeoutSeconds) 秒", value: $timeoutSeconds, in: 5...300, step: 5)
                }

                if let status = probeStatusText {
                    Section("连接检测") {
                        Text(status)
                            .font(.caption)
                            .foregroundStyle(probeStatusIsError ? .red : .green)
                            .textSelection(.enabled)
                    }
                }

                if let err = saveError {
                    Section {
                        Text(err)
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }
            }
            .formStyle(.grouped)

            Divider()
            HStack {
                Button("测试连接") {
                    probeServer(fillFirstIfEmpty: false)
                }
                .controlSize(.small)
                .disabled(isProbing || baseUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Spacer()
                Button("仅保存") {
                    save(selectImmediately: false)
                }
                .controlSize(.small)
                .disabled(!canSave)
            }
            .padding(12)
        }
        .frame(width: 580, height: 560)
    }

    private func probeServer(fillFirstIfEmpty: Bool) {
        isProbing = true
        probeStatusText = nil
        probeStatusIsError = false
        VoiceOpenAIASR.fetchModels(baseURL: baseUrl, apiKey: apiKey) { result in
            DispatchQueue.main.async {
                isProbing = false
                switch result {
                case .failure(let err):
                    probeStatusIsError = true
                    probeStatusText = err.localizedDescription
                case .success(let res):
                    discoveredModels = res.models
                    if res.modelsEndpointMissing {
                        probeStatusIsError = false
                        probeStatusText = "服务可达（\(res.latencyMs) ms），该服务未提供 /models 列表接口，保存后可直接试录。"
                        return
                    }
                    if fillFirstIfEmpty && model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                       let first = res.models.first {
                        model = first
                    }
                    let trimmedModel = model.trimmingCharacters(in: .whitespacesAndNewlines)
                    if res.models.isEmpty {
                        probeStatusIsError = false
                        probeStatusText = "连接成功（\(res.latencyMs) ms），/models 返回空列表。"
                    } else if !trimmedModel.isEmpty && res.models.contains(trimmedModel) {
                        probeStatusIsError = false
                        probeStatusText = "连接成功（\(res.latencyMs) ms），已匹配模型「\(trimmedModel)」（共 \(res.models.count) 个可用模型）。"
                    } else if !trimmedModel.isEmpty {
                        probeStatusIsError = false
                        probeStatusText = "连接成功（\(res.latencyMs) ms），发现 \(res.models.count) 个模型；当前填写的「\(trimmedModel)」不在列表中，可在上方下拉框直接选择。"
                    } else {
                        probeStatusIsError = false
                        probeStatusText = "连接成功（\(res.latencyMs) ms），拉取到 \(res.models.count) 个可用模型。"
                    }
                }
            }
        }
    }

    private func save(selectImmediately: Bool) {
        saveError = nil
        let endpoint = VoiceOpenAIAsrEndpoint(
            id: existingId,
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            baseUrl: baseUrl.trimmingCharacters(in: .whitespacesAndNewlines),
            apiKey: apiKey.trimmingCharacters(in: .whitespacesAndNewlines),
            model: model.trimmingCharacters(in: .whitespacesAndNewlines),
            timeoutSeconds: UInt64(max(5, min(300, timeoutSeconds))),
            sendPrompt: sendPrompt,
            sendLanguage: sendLanguage
        )
        if let err = voice.saveOpenAIModel(endpoint, select: selectImmediately) {
            saveError = err
            return
        }
        dismiss()
    }
}

// MARK: - Sound Themes Sheet

struct VoiceSoundThemesSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var voice: VoiceCoordinator

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("提示音效设置")
                    .font(.headline)
                Spacer()
                Button("完成") { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(16)
            Divider()
            Form {
                Toggle("开启录音开始 / 结束 / 取消提示音", isOn: Binding(
                    get: { voice.settings.soundEffects },
                    set: { v in voice.commitSettings { $0.soundEffects = v } }
                ))

                LabeledContent("音量") {
                    HStack(spacing: 10) {
                        Slider(
                            value: Binding(
                                get: { Double(voice.settings.soundEffectVolume) },
                                set: { v in voice.commitSettings { $0.soundEffectVolume = Float(v) } }
                            ),
                            in: 0.05...1.0,
                            step: 0.05
                        )
                        .frame(width: 180)
                        Text("\(Int((voice.settings.soundEffectVolume * 100).rounded()))%")
                            .monospacedDigit()
                            .frame(width: 38, alignment: .trailing)
                    }
                }

                Section("音效主题（点击试听）") {
                    ForEach(VoiceSoundTheme.allCases) { theme in
                        HStack {
                            Button {
                                voice.commitSettings { $0.soundTheme = theme }
                                voice.previewSound(theme: theme, cue: "start")
                            } label: {
                                HStack {
                                    Image(systemName: voice.settings.soundTheme == theme ? "checkmark.circle.fill" : "circle")
                                        .foregroundStyle(voice.settings.soundTheme == theme ? Color.orange : Color.secondary)
                                    Text(theme.label)
                                        .foregroundStyle(.primary)
                                }
                            }
                            .buttonStyle(.plain)
                            Spacer()
                            HStack(spacing: 6) {
                                Button("开始") { voice.previewSound(theme: theme, cue: "start") }
                                Button("结束") { voice.previewSound(theme: theme, cue: "stop") }
                                Button("完成") { voice.previewSound(theme: theme, cue: "done") }
                                Button("取消") { voice.previewSound(theme: theme, cue: "cancel") }
                            }
                            .controlSize(.mini)
                        }
                    }
                }
            }
            .formStyle(.grouped)
        }
        .frame(width: 520, height: 480)
    }
}

// MARK: - Shortcuts Pane

struct VoiceShortcutsPaneView: View {
    @EnvironmentObject private var voice: VoiceCoordinator

    var body: some View {
        VStack(spacing: 0) {
            VoiceSectionHeader("快捷键", subtitle: "配置按住说话、免提取消、重贴上一条、直出听写与双模型快速切换")
            Divider()
            Form {
                Section("核心语音快捷键") {
                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-dictation",
                            binding: voice.settings.dictationHotkey,
                            allowClear: false
                        ) { next in
                            if let next { voice.commitSettings { $0.dictationHotkey = next } }
                        }
                    } label: {
                        Text("主语音输入快捷键")
                        Text("默认右 Option；按住说话松手转写，或双击锁定免提")
                    }

                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-cancel",
                            binding: voice.settings.cancelHotkey,
                            allowClear: false
                        ) { next in
                            if let next { voice.commitSettings { $0.cancelHotkey = next } }
                        }
                    } label: {
                        Text("取消当前录音")
                        Text("丢弃本次录音，不进行转写与粘贴")
                    }

                    Toggle("在按住模式下也允许取消快捷键生效", isOn: Binding(
                        get: { voice.settings.cancelInAnyMode },
                        set: { v in voice.commitSettings { $0.cancelInAnyMode = v } }
                    ))

                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-paste-last",
                            binding: voice.settings.pasteLastHotkey,
                            allowClear: true
                        ) { next in
                            voice.commitSettings { $0.pasteLastHotkey = next }
                        }
                    } label: {
                        Text("重新粘贴上一条语音结果")
                        Text("默认 ⌥⇧V，快速再次输入刚才的听写内容")
                    }
                }

                Section("扩展快捷键") {
                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-raw",
                            binding: voice.settings.rawDictationHotkey,
                            allowClear: true
                        ) { next in
                            voice.commitSettings { $0.rawDictationHotkey = next }
                        }
                    } label: {
                        Text("无处理直出听写（Raw）")
                        Text("跳过全部文本清理、替换与改写步骤，直接输出原始转写")
                    }

                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-second",
                            binding: voice.settings.secondDictationHotkey,
                            allowClear: true
                        ) { next in
                            voice.commitSettings { $0.secondDictationHotkey = next }
                        }
                    } label: {
                        Text("第二语音输入快捷键")
                        Text("适合外接键盘与笔记本内置键盘各自绑定顺手按键")
                    }

                    LabeledContent {
                        VoiceShortcutRecorderControl(
                            slot: "sc-switch-model",
                            binding: voice.settings.modelSwitchHotkey,
                            allowClear: true
                        ) { next in
                            voice.commitSettings { $0.modelSwitchHotkey = next }
                        }
                    } label: {
                        Text("切换备用语音模型")
                        Text("在当前模型与下方备用模型之间一键来回切换")
                    }

                    Picker("备用语音模型", selection: Binding(
                        get: { voice.settings.modelSwitchOther?.model ?? "" },
                        set: { id in
                            voice.commitSettings { s in
                                if id.isEmpty {
                                    s.modelSwitchOther = nil
                                } else {
                                    let lang = s.modelSwitchOther?.language ?? s.selection.language
                                    s.modelSwitchOther = VoiceModelChoice(model: id, language: lang)
                                }
                            }
                        }
                    )) {
                        Text("未设置").tag("")
                        ForEach(voice.modelsSnapshot?.models ?? []) { m in
                            Text(m.name).tag(m.id)
                        }
                    }
                }
            }
            .formStyle(.grouped)
        }
    }
}
