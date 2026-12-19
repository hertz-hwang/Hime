// Hime macOS voice input — Output post-processing pane (Every Dictation steps,
// Word Replacements editor, Built-in transforms, live "试一试" Try box, Per-App
// & Per-Website Modes, Optional LLM Rewrite) and Vocabulary management pane.

import Cocoa
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Output Pane

struct VoiceOutputPaneView: View {
    @EnvironmentObject private var voice: VoiceCoordinator

    @State private var tryInput: String = "Um, today we shipped Hime voice input."
    @State private var newPhrase: String = ""
    @State private var newReplacement: String = ""
    @State private var editingMode: VoiceDictationMode? = nil
    @State private var showingModeEditor = false

    private static let builtinTransforms: [(id: String, title: String, desc: String)] = [
        ("lowercase", "全部小写 (Lowercase)", "将英文字母全部转为小写"),
        ("no-trailing-punctuation", "去除句尾句号 (No final period)", "去掉末尾的 . 或 。，保留 ? 和 !"),
        ("trim", "清理首尾空白 (Trim)", "去除文本首尾多余空格与换行"),
        ("chinese-punct", "转为中文标点", "将常用半角标点转为全角中文标点"),
        ("english-punct", "转为英文标点", "将常用全角标点转为半角英文标点"),
        ("spongebob-case", "大小写交替 (SpongeBob)", "aLtErNaTeS every letter"),
    ]

    private var tryPreviewOutput: String {
        VoiceFFI.processText(tryInput, language: voice.settings.selection.language)?.finalText ?? tryInput
    }

    var body: some View {
        VStack(spacing: 0) {
            VoiceSectionHeader("输出处理", subtitle: "每次语音输入自上而下依次运行的文本清理、词组替换、内置变换与按应用定制规则")
            Divider()
            Form {
                Section("内置语音整理") {
                    Toggle(isOn: Binding(
                        get: { voice.settings.removeFillerWords },
                        set: { v in voice.commitSettings { $0.removeFillerWords = v } }
                    )) {
                        Text("自动去除口语停顿词")
                        Text("自动清理英语听写中的 um / uh / erm / ah 等口头禅，并顺带修复标点与首字母大写")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.cjkSpacing },
                        set: { v in voice.commitSettings { $0.cjkSpacing = v } }
                    )) {
                        Text("中英文 / 数字间自动加空格")
                        Text("例：「我用 Hime 写代码」")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.spokenFormatting },
                        set: { v in voice.commitSettings { $0.spokenFormatting = v } }
                    )) {
                        Text("口述排版指令")
                        Text("说出「换行 / new line」「另起一段 / new paragraph」「open quote / close quote」自动转为换行与引号")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.spokenSymbols },
                        set: { v in voice.commitSettings { $0.spokenSymbols = v } }
                    )) {
                        Text("口述符号指令")
                        Text("说出「hashtag / at sign / underscore / hyphen / slash / comma / colon」自动转为对应符号")
                    }

                    Picker("输出文风", selection: Binding(
                        get: { voice.settings.dictationStyle },
                        set: { st in voice.commitSettings { $0.dictationStyle = st } }
                    )) {
                        ForEach(VoiceDictationStyle.allCases) { st in
                            Text(st.label).tag(st)
                        }
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.stopPhraseEnabled },
                        set: { v in voice.commitSettings { $0.stopPhraseEnabled = v } }
                    )) {
                        Text("语音结束口令（免提模式）")
                        Text("说到口令时自动结束听写，且口令本身不会进入上屏正文")
                    }

                    if voice.settings.stopPhraseEnabled {
                        TextField("结束口令", text: Binding(
                            get: { voice.settings.stopPhrase },
                            set: { v in voice.commitSettings { $0.stopPhrase = v } }
                        ))
                    }
                }

                Section {
                    // 1. Word replacements CRUD
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            Text("1. 词组替换 (Replace words)")
                                .font(.callout.weight(.semibold))
                            Spacer()
                            Text("最长优先 · 忽略大小写 · 留空则删除")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }

                        if !voice.settings.processing.defaultMode.replacements.isEmpty {
                            ForEach(Array(voice.settings.processing.defaultMode.replacements.enumerated()), id: \.offset) { idx, rule in
                                HStack(spacing: 8) {
                                    Text(rule.matchedPhrase)
                                        .font(.callout.monospaced())
                                    Image(systemName: "arrow.right")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                    Text(rule.output.isEmpty ? "（删除）" : rule.output)
                                        .font(.callout)
                                        .foregroundStyle(rule.output.isEmpty ? .secondary : .primary)
                                    Spacer()
                                    Button(role: .destructive) {
                                        voice.commitSettings { s in
                                            if idx < s.processing.defaultMode.replacements.count {
                                                s.processing.defaultMode.replacements.remove(at: idx)
                                            }
                                        }
                                    } label: {
                                        Image(systemName: "minus.circle")
                                    }
                                    .buttonStyle(.borderless)
                                }
                                .padding(.vertical, 2)
                            }
                        }

                        HStack(spacing: 8) {
                            TextField("识别到的词组（如 hi me）", text: $newPhrase)
                                .textFieldStyle(.roundedBorder)
                            Image(systemName: "arrow.right")
                                .foregroundStyle(.secondary)
                            TextField("替换为（留空表示删除）", text: $newReplacement)
                                .textFieldStyle(.roundedBorder)
                            Button("添加") {
                                let p = newPhrase.trimmingCharacters(in: .whitespacesAndNewlines)
                                guard !p.isEmpty else { return }
                                let out = newReplacement
                                voice.commitSettings { s in
                                    s.processing.defaultMode.replacements.append(
                                        VoiceTextReplacement(matchedPhrase: p, output: out)
                                    )
                                }
                                newPhrase = ""
                                newReplacement = ""
                            }
                            .controlSize(.small)
                            .disabled(newPhrase.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        }
                    }

                    // 2. Built-in transformations
                    VStack(alignment: .leading, spacing: 6) {
                        Text("2. 内置文本变换")
                            .font(.callout.weight(.semibold))
                        ForEach(Self.builtinTransforms, id: \.id) { item in
                            let enabled = voice.settings.processing.defaultMode.transformations.contains(item.id)
                            Toggle(isOn: Binding(
                                get: { enabled },
                                set: { on in
                                    voice.commitSettings { s in
                                        s.processing.defaultMode.transformations.removeAll { $0 == item.id }
                                        if on {
                                            s.processing.defaultMode.transformations.append(item.id)
                                        }
                                    }
                                }
                            )) {
                                Text(item.title)
                                Text(item.desc)
                            }
                        }
                    }

                    // 3. Optional OpenAI-compatible AI rewrite
                    DisclosureGroup("3. AI 润色改写（可选 · OpenAI 兼容接口）") {
                        VStack(alignment: .leading, spacing: 8) {
                            Toggle("启用 AI 改写（支持本机 Ollama / LM Studio 或云端接口）", isOn: Binding(
                                get: { voice.settings.processing.defaultMode.rewrite.enabled },
                                set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.enabled = v } }
                            ))
                            TextField("Endpoint URL", text: Binding(
                                get: { voice.settings.processing.defaultMode.rewrite.endpoint },
                                set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.endpoint = v } }
                            ))
                            .textFieldStyle(.roundedBorder)
                            TextField("模型名称（如 qwen2.5:3b / gpt-4o-mini）", text: Binding(
                                get: { voice.settings.processing.defaultMode.rewrite.model },
                                set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.model = v } }
                            ))
                            .textFieldStyle(.roundedBorder)
                            SecureField("API Key（本地 Ollama 可留空）", text: Binding(
                                get: { voice.settings.processing.defaultMode.rewrite.apiKey },
                                set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.apiKey = v } }
                            ))
                            .textFieldStyle(.roundedBorder)
                            TextField("系统提示词", text: Binding(
                                get: { voice.settings.processing.defaultMode.rewrite.prompt },
                                set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.prompt = v } }
                            ))
                            .textFieldStyle(.roundedBorder)
                            Stepper(
                                "短于 \(voice.settings.processing.defaultMode.rewrite.skipUnderWords) 词时跳过改写（0 = 总是改写）",
                                value: Binding(
                                    get: { Int(voice.settings.processing.defaultMode.rewrite.skipUnderWords) },
                                    set: { v in voice.commitSettings { $0.processing.defaultMode.rewrite.skipUnderWords = UInt32(max(0, v)) } }
                                ),
                                in: 0...100
                            )
                        }
                        .padding(.top, 6)
                    }

                    // 4. Live Try box
                    HStack(spacing: 10) {
                        Text("试一试")
                            .font(.callout.weight(.medium))
                            .foregroundStyle(.secondary)
                        TextField("输入示例句子测试实时效果…", text: $tryInput)
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 280)
                        Image(systemName: "arrow.right")
                            .foregroundStyle(.secondary)
                        Text(tryPreviewOutput)
                            .font(.callout)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.vertical, 4)
                } header: {
                    Text("每次语音输入 (Every dictation)")
                }

                Section {
                    if voice.settings.processing.modes.isEmpty {
                        Text("尚未配置特定应用/网站规则。例如为 Slack / 微信 关闭句尾句号，或为终端切换英文模型。")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(voice.settings.processing.modes) { mode in
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(mode.name.isEmpty ? "未命名规则" : mode.name)
                                        .font(.callout.weight(.semibold))
                                    let targets = (mode.applications + mode.browserHosts).joined(separator: " · ")
                                    Text(targets.isEmpty ? "未指定目标应用或域名" : targets)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                Button("编辑") {
                                    editingMode = mode
                                    showingModeEditor = true
                                }
                                .controlSize(.small)
                                Button(role: .destructive) {
                                    voice.commitSettings { s in
                                        s.processing.modes.removeAll { $0.id == mode.id }
                                    }
                                } label: {
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.borderless)
                            }
                        }
                    }

                    Button {
                        editingMode = VoiceDictationMode(
                            id: UUID().uuidString,
                            name: "",
                            applications: [],
                            browserHosts: [],
                            replacements: [],
                            transformations: [],
                            vocabulary: [],
                            speech: nil,
                            rewrite: voice.settings.processing.defaultMode.rewrite
                        )
                        showingModeEditor = true
                    } label: {
                        Label("添加特定应用 / 网站规则…", systemImage: "plus.circle")
                    }
                } header: {
                    Text("特定应用与网站规则 (In some apps)")
                }

                Section("配置文件") {
                    LabeledContent("设置文件路径") {
                        HStack(spacing: 8) {
                            Text(voice.settingsPath)
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Button("打开文件") {
                                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: voice.settingsPath)])
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }
            .formStyle(.grouped)
        }
        .sheet(isPresented: $showingModeEditor) {
            if let mode = editingMode {
                VoiceModeEditorSheet(initialMode: mode) { saved in
                    voice.commitSettings { s in
                        if let idx = s.processing.modes.firstIndex(where: { $0.id == saved.id }) {
                            s.processing.modes[idx] = saved
                        } else {
                            s.processing.modes.append(saved)
                        }
                    }
                }
                .environmentObject(voice)
            }
        }
    }
}

private struct VoiceModeEditorSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var voice: VoiceCoordinator

    @State private var name: String
    @State private var appsText: String
    @State private var hostsText: String
    @State private var transformations: Set<String>
    @State private var replacements: [VoiceTextReplacement]
    @State private var overrideModelId: String
    @State private var overrideLang: String
    @State private var newPhrase: String = ""
    @State private var newOutput: String = ""

    private let modeId: String
    private let existingVocab: [VoiceVocabularyEntry]
    private let existingRewrite: VoiceRewriteSettings
    private let onSave: (VoiceDictationMode) -> Void

    init(initialMode: VoiceDictationMode, onSave: @escaping (VoiceDictationMode) -> Void) {
        self.modeId = initialMode.id
        self.existingVocab = initialMode.vocabulary
        self.existingRewrite = initialMode.rewrite
        self.onSave = onSave
        _name = State(initialValue: initialMode.name)
        _appsText = State(initialValue: initialMode.applications.joined(separator: ", "))
        _hostsText = State(initialValue: initialMode.browserHosts.joined(separator: ", "))
        _transformations = State(initialValue: Set(initialMode.transformations))
        _replacements = State(initialValue: initialMode.replacements)
        _overrideModelId = State(initialValue: initialMode.speech?.model ?? "")
        _overrideLang = State(initialValue: initialMode.speech?.language ?? "zh")
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("编辑特定应用 / 网站规则")
                    .font(.headline)
                Spacer()
                Button("取消") { dismiss() }
                Button("保存") {
                    let apps = appsText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                    let hosts = hostsText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                    let speech: VoiceModelChoice? = overrideModelId.isEmpty
                        ? nil
                        : VoiceModelChoice(model: overrideModelId, language: overrideLang)
                    let saved = VoiceDictationMode(
                        id: modeId,
                        name: name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "自定义规则" : name,
                        applications: apps,
                        browserHosts: hosts,
                        replacements: replacements,
                        transformations: Array(transformations).sorted(),
                        vocabulary: existingVocab,
                        speech: speech,
                        rewrite: existingRewrite
                    )
                    onSave(saved)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(16)
            Divider()
            Form {
                TextField("规则名称（如 聊天软件 / 终端）", text: $name)
                TextField("匹配应用名或 Bundle ID（逗号分隔，如 Slack, WeChat, Terminal）", text: $appsText)
                TextField("匹配浏览器域名（逗号分隔，如 github.com, discord.com）", text: $hostsText)

                Section("专用语音模型（可选）") {
                    Picker("覆盖模型", selection: $overrideModelId) {
                        Text("跟随全局设置").tag("")
                        ForEach(voice.modelsSnapshot?.models ?? []) { m in
                            Text(m.name).tag(m.id)
                        }
                    }
                    if !overrideModelId.isEmpty {
                        Picker("覆盖语言", selection: $overrideLang) {
                            ForEach(voice.modelsSnapshot?.languages ?? []) { l in
                                Text(l.label).tag(l.code)
                            }
                        }
                    }
                }

                Section("内置变换") {
                    Toggle("全部小写 (lowercase)", isOn: Binding(
                        get: { transformations.contains("lowercase") },
                        set: { if $0 { transformations.insert("lowercase") } else { transformations.remove("lowercase") } }
                    ))
                    Toggle("去除句尾句号 (no-trailing-punctuation)", isOn: Binding(
                        get: { transformations.contains("no-trailing-punctuation") },
                        set: { if $0 { transformations.insert("no-trailing-punctuation") } else { transformations.remove("no-trailing-punctuation") } }
                    ))
                    Toggle("转为英文标点 (english-punct)", isOn: Binding(
                        get: { transformations.contains("english-punct") },
                        set: { if $0 { transformations.insert("english-punct") } else { transformations.remove("english-punct") } }
                    ))
                }

                Section("本规则专属词组替换") {
                    ForEach(Array(replacements.enumerated()), id: \.offset) { idx, r in
                        HStack {
                            Text("\(r.matchedPhrase) → \(r.output.isEmpty ? "（删除）" : r.output)")
                            Spacer()
                            Button(role: .destructive) {
                                replacements.remove(at: idx)
                            } label: {
                                Image(systemName: "minus.circle")
                            }
                            .buttonStyle(.borderless)
                        }
                    }
                    HStack {
                        TextField("原词", text: $newPhrase)
                        TextField("替换为", text: $newOutput)
                        Button("添加") {
                            let p = newPhrase.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !p.isEmpty else { return }
                            replacements.append(VoiceTextReplacement(matchedPhrase: p, output: newOutput))
                            newPhrase = ""
                            newOutput = ""
                        }
                        .controlSize(.small)
                    }
                }
            }
            .formStyle(.grouped)
        }
        .frame(width: 560, height: 520)
    }
}

// MARK: - Vocabulary Pane

struct VoiceVocabularyPaneView: View {
    @EnvironmentObject private var voice: VoiceCoordinator

    @State private var searchText: String = ""
    @State private var newTerm: String = ""
    @State private var newAliases: String = ""
    @State private var notice: String?

    private var filteredEntries: [VoiceVocabularyEntry] {
        let q = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return voice.settings.vocabulary }
        return voice.settings.vocabulary.filter { e in
            e.term.lowercased().contains(q)
                || e.soundsLike.contains(where: { $0.lowercased().contains(q) })
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            VoiceSectionHeader("自定义词表", subtitle: "人名、项目名、术语与易听错发音映射（Whisper / Qwen3-ASR / Parakeet / Apple 识别自动读取）")
            Divider()
            Form {
                Section("识别增强策略") {
                    Picker("词表偏置强度", selection: Binding(
                        get: { voice.settings.vocabularyBoost },
                        set: { b in voice.commitSettings { $0.vocabularyBoost = b } }
                    )) {
                        ForEach(VoiceVocabularyBoost.allCases) { b in
                            Text(b.label).tag(b)
                        }
                    }
                    .pickerStyle(.segmented)

                    Toggle(isOn: Binding(
                        get: { voice.settings.screenVocabulary },
                        set: { v in voice.commitSettings { $0.screenVocabulary = v } }
                    )) {
                        Text("自动识别当前屏幕窗口中的专有名词")
                        Text("仅用于当次转写拼写提示，绝不落盘保存")
                    }

                    Toggle(isOn: Binding(
                        get: { voice.settings.learnFromCorrections },
                        set: { v in voice.commitSettings { $0.learnFromCorrections = v } }
                    )) {
                        Text("从粘贴后的手动修改中自动学习新词")
                        Text("当你修正刚上屏的单词时，自动加入自定义词表与易听错映射")
                    }
                }

                Section {
                    HStack(spacing: 8) {
                        TextField("标准拼写（如 Hime / Kubernetes）", text: $newTerm)
                            .textFieldStyle(.roundedBorder)
                        TextField("易听错发音（逗号分隔，可选，如 嗨米, hi me）", text: $newAliases)
                            .textFieldStyle(.roundedBorder)
                        Button("添加词条") {
                            let term = newTerm.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !term.isEmpty else { return }
                            let aliases = newAliases
                                .split(whereSeparator: { $0 == "," || $0 == "，" || $0 == "|" })
                                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                                .filter { !$0.isEmpty }
                            voice.commitSettings { s in
                                if let idx = s.vocabulary.firstIndex(where: { $0.term.caseInsensitiveCompare(term) == .orderedSame }) {
                                    var merged = s.vocabulary[idx].soundsLike
                                    for a in aliases where !merged.contains(a) { merged.append(a) }
                                    s.vocabulary[idx].soundsLike = merged
                                } else {
                                    s.vocabulary.append(VoiceVocabularyEntry(term: term, soundsLike: aliases))
                                }
                            }
                            newTerm = ""
                            newAliases = ""
                        }
                        .controlSize(.small)
                        .disabled(newTerm.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }

                    HStack(spacing: 10) {
                        TextField("筛选词表（共 \(voice.settings.vocabulary.count) / 500 条）…", text: $searchText)
                            .textFieldStyle(.roundedBorder)
                        Button("导入 CSV…") { importCSV() }
                            .controlSize(.small)
                        Button("导出 CSV…") { exportCSV() }
                            .controlSize(.small)
                            .disabled(voice.settings.vocabulary.isEmpty)
                    }

                    if let notice {
                        Text(notice)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }

                    if filteredEntries.isEmpty {
                        Text("暂无词条。添加常用专有名词、项目代号或人名可显著提升中英混说准确率。")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .padding(.vertical, 6)
                    } else {
                        ForEach(filteredEntries) { entry in
                            HStack(alignment: .center, spacing: 8) {
                                Text(entry.term)
                                    .font(.callout.weight(.semibold))
                                if !entry.soundsLike.isEmpty {
                                    Text("≈ \(entry.soundsLike.joined(separator: " · "))")
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                Button(role: .destructive) {
                                    voice.commitSettings { s in
                                        s.vocabulary.removeAll { $0.term == entry.term }
                                    }
                                } label: {
                                    Image(systemName: "trash")
                                }
                                .buttonStyle(.borderless)
                            }
                            .padding(.vertical, 2)
                        }
                    }
                } header: {
                    Text("词条列表")
                }
            }
            .formStyle(.grouped)
        }
    }

    private func importCSV() {
        let panel = NSOpenPanel()
        panel.title = "导入自定义词表 CSV"
        panel.allowedContentTypes = [.commaSeparatedText, .plainText]
        guard panel.runModal() == .OK, let url = panel.url,
              let content = try? String(contentsOf: url, encoding: .utf8)
        else { return }
        let added = VoiceFFI.importVocabularyCSV(content)
        if let reloaded = VoiceFFI.getSettings() {
            voice.settings = reloaded.settings
        }
        notice = "已导入 \(added) 条新词条"
    }

    private func exportCSV() {
        let panel = NSSavePanel()
        panel.title = "导出自定义词表 CSV"
        panel.nameFieldStringValue = "hime-voice-vocabulary.csv"
        panel.allowedContentTypes = [.commaSeparatedText]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let csv = VoiceFFI.exportVocabularyCSV()
        do {
            try csv.write(to: url, atomically: true, encoding: .utf8)
            notice = "已导出至 \(url.lastPathComponent)"
        } catch {
            notice = "导出失败：\(error.localizedDescription)"
        }
    }
}
