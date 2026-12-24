// Hime macOS Preferences — "免切换" (Switchless + BYOK) settings pane.

import AppKit
import SwiftUI

struct SwitchlessSettingsView: View {
    @ObservedObject private var coordinator = SwitchlessCoordinator.shared
    @State private var probingModels = false
    @State private var probeMessage: String?
    @State private var probeIsError = false
    @State private var discoveredModels: [String] = []

    var body: some View {
        Form {
            Section {
                Toggle(isOn: binding(\.enabled)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("启用免切换输入（ASCII 直通 + 实时预览）")
                        Text("平时永远保持纯英文/代码直通、不抢单键快捷键；光标旁实时显示形码/双拼/全拼解码预览，按触发键一键原地转换。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Toggle(isOn: binding(\.showLivePreview)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("显示光标旁实时解码预览条")
                        Text("实时预览本地形码/双拼/全拼解码结果，打错码立即橙红标出，支持点击或 ⌥1-5 选重。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                .disabled(!coordinator.settings.enabled)
                Toggle("中文句段智能标点", isOn: binding(\.smartPunctuation))
                    .disabled(!coordinator.settings.enabled)
                Toggle("中英文/数字间自动加空格", isOn: binding(\.autoSpace))
                    .disabled(!coordinator.settings.enabled)
            } header: {
                Text("免切换输入")
            }

            Section {
                Picker("原地转换触发键", selection: binding(\.triggerKey)) {
                    ForEach(SwitchlessTriggerKey.allCases) { key in
                        Text(key.label).tag(key)
                    }
                }
                Picker("强制 AI 转换快捷键", selection: binding(\.forceAiKey)) {
                    ForEach(SwitchlessForceAiKey.allCases) { key in
                        Text(key.label).tag(key)
                    }
                }
                Toggle(isOn: binding(\.doubleTapMenu)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("双击触发键弹出动作栏（1 转换 · 2 润色 · 3 解释 | 4 标点 · 5 表情）")
                        Text("连按两次触发键唤起动作菜单，单按触发智能原地转换；润色支持 4 档风格可选，解释悬浮展示不改写原文。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                if coordinator.settings.doubleTapMenu {
                    HStack {
                        Text("双击判定窗口")
                        Spacer()
                        Slider(
                            value: Binding(
                                get: { Double(coordinator.settings.doubleTapWindowMs) },
                                set: { v in coordinator.updateSettings { $0.doubleTapWindowMs = Int(v.rounded()) } }
                            ),
                            in: 120...450,
                            step: 10
                        )
                        .frame(width: 180)
                        Text("\(coordinator.settings.doubleTapWindowMs) ms")
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .frame(width: 54, alignment: .trailing)
                    }
                }

                // Accessibility + Caps Lock system setup status
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        Image(systemName: coordinator.accessibilityTrusted ? "checkmark.shield.fill" : "exclamationmark.shield.fill")
                            .foregroundStyle(coordinator.accessibilityTrusted ? .green : .orange)
                        Text(
                            coordinator.accessibilityTrusted
                                ? "辅助功能权限已授予（支持 HID 级无灯闪烁拦截与跨应用原地替换）"
                                : "建议授予「辅助功能」权限，以便在终端/浏览器中稳定原地替换并启用 HID 级拦截"
                        )
                        .font(.caption)
                        Spacer()
                        if !coordinator.accessibilityTrusted {
                            Button("请求权限") {
                                coordinator.requestAccessibilityPermission()
                            }
                            .controlSize(.small)
                        }
                        Button("刷新状态") {
                            coordinator.refreshPermissionsAndTap()
                        }
                        .controlSize(.small)
                    }
                    if coordinator.settings.triggerKey == .capsLock {
                        HStack(alignment: .top, spacing: 6) {
                            Image(systemName: coordinator.switchlessModeRegistered ? "checkmark.circle.fill" : "info.circle.fill")
                                .font(.caption)
                                .foregroundStyle(coordinator.switchlessModeRegistered ? .green : .secondary)
                            Text(
                                coordinator.switchlessModeRegistered
                                    ? "免切换独立输入模式（嗨输入法 · 免切换）已注册为「英文」ASCII 输入源：可在系统设置 → 键盘 → 输入法中添加并直接删除系统 ABC，无需关闭「使用「中/英」键切换「ABC」输入法」。"
                                    : "免切换模式已声明为「英文」ASCII 输入源，无需关闭系统「使用「中/英」键切换「ABC」输入法」；首次更新后注销并重新登录 macOS 一次，即可在系统设置「英文」下添加「嗨输入法 · 免切换」并替换/删除 ABC。"
                            )
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        }
                    }
                }
                .padding(.vertical, 2)
            } header: {
                Text("触发键与系统权限")
            }

            Section {
                Picker("单按转换分流策略", selection: binding(\.routingMode)) {
                    ForEach(SwitchlessRoutingMode.allCases) { mode in
                        Text(mode.label).tag(mode)
                    }
                }
                .pickerStyle(.segmented)

                Text("智能分流：纯形码/双拼/全拼高置信句段 0ms 本地秒转；检测到英文混输、多语言或拼写异常时自动走下方 BYOK。")
                    .font(.caption)
                    .foregroundStyle(.secondary)

                VStack(alignment: .leading, spacing: 6) {
                    Text("目标语言（最多选 3 种，英文/代码始终原样保留）")
                        .font(.subheadline)
                    let columns = [GridItem(.adaptive(minimum: 130), spacing: 6)]
                    LazyVGrid(columns: columns, alignment: .leading, spacing: 6) {
                        ForEach(coordinator.languages) { lang in
                            let selected = coordinator.settings.targetLanguages.contains(lang.id)
                            Button {
                                toggleLanguage(lang.id)
                            } label: {
                                HStack(spacing: 4) {
                                    Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                                        .font(.system(size: 11))
                                        .foregroundStyle(selected ? Color.accentColor : .secondary)
                                    Text(lang.name)
                                        .font(.system(size: 12))
                                        .lineLimit(1)
                                }
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(selected ? Color.accentColor.opacity(0.14) : Color.primary.opacity(0.04))
                                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .padding(.vertical, 2)
            } header: {
                Text("分流策略与多语言")
            }

            Section {
                if !coordinator.presets.isEmpty {
                    HStack(spacing: 6) {
                        Text("快捷预设")
                            .foregroundStyle(.secondary)
                        Spacer()
                        ForEach(coordinator.presets) { preset in
                            Button(preset.label) {
                                coordinator.updateSettings { s in
                                    s.endpoint = preset.endpoint
                                    s.model = preset.model
                                    s.protocolKind = preset.protocolKind
                                }
                                probeMessage = nil
                            }
                            .controlSize(.small)
                        }
                    }
                }

                Picker("接口协议", selection: binding(\.protocolKind)) {
                    ForEach(SwitchlessByokProtocol.allCases) { proto in
                        Text(proto.label).tag(proto)
                    }
                }
                if coordinator.settings.protocolKind == .unimeTypeShortV3,
                   !coordinator.settings.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                   !Self.isShortV3TransliterationModel(coordinator.settings.model) {
                    Text("当前模型并非 UnimeType 转写专模；发送转换请求时将自动回退为 OpenAI Chat 协议以避免模型输出大段解释。")
                        .font(.caption)
                        .foregroundStyle(.orange)
                }

                LabeledContent("API 地址") {
                    TextField("https://api.openai.com/v1 或 http://127.0.0.1:11434/v1", text: binding(\.endpoint))
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 420)
                }

                if !coordinator.chatUrlPreview.isEmpty {
                    LabeledContent("实际请求地址") {
                        Text(coordinator.chatUrlPreview)
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }

                LabeledContent("API Key（本地模型可留空）") {
                    SecureField("sk-...", text: binding(\.apiKey))
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 420)
                }

                LabeledContent("模型名称") {
                    HStack(spacing: 6) {
                        TextField("gpt-4o-mini / deepseek-chat / qwen2.5:3b", text: binding(\.model))
                            .textFieldStyle(.roundedBorder)
                            .frame(maxWidth: 280)
                        if !discoveredModels.isEmpty {
                            Menu("选择模型") {
                                ForEach(discoveredModels, id: \.self) { m in
                                    Button(m) {
                                        coordinator.updateSettings { s in
                                            s.model = m
                                            if s.protocolKind == .unimeTypeShortV3
                                                && !Self.isShortV3TransliterationModel(m) {
                                                s.protocolKind = .openAiChat
                                            }
                                        }
                                    }
                                }
                            }
                            .controlSize(.small)
                        }
                        Button(probingModels ? "探测中…" : "测试 / 拉取模型") {
                            probeModels()
                        }
                        .controlSize(.small)
                        .disabled(probingModels || coordinator.settings.endpoint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }

                if let msg = probeMessage {
                    Text(msg)
                        .font(.caption)
                        .foregroundStyle(probeIsError ? .orange : .green)
                }

                Toggle(isOn: binding(\.privacyMasking)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("发送前本地隐私脱敏")
                        Text("自动将 API Key、JWT、银行卡号、邮箱、URL、文件路径与行内代码替换为占位符，返回后在本地还原。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }

                HStack {
                    Text("上下文参考长度")
                    Spacer()
                    Slider(
                        value: Binding(
                            get: { Double(coordinator.settings.contextChars) },
                            set: { v in coordinator.updateSettings { $0.contextChars = Int(v.rounded()) } }
                        ),
                        in: 0...300,
                        step: 20
                    )
                    .frame(width: 180)
                    Text("\(coordinator.settings.contextChars) 字")
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .frame(width: 48, alignment: .trailing)
                }

                Stepper(
                    "请求超时：\(coordinator.settings.timeoutSeconds) 秒",
                    value: binding(\.timeoutSeconds),
                    in: 3...60
                )

                LabeledContent("润色风格偏好（可选）") {
                    TextField("例如：自然简洁、保留技术术语", text: binding(\.polishPrompt))
                        .textFieldStyle(.roundedBorder)
                        .frame(maxWidth: 420)
                }
            } header: {
                Text("BYOK 自定义模型（无云端托管，密钥仅保存在本机 0600 配置文件）")
            }
        }
        .formStyle(.grouped)
        .onAppear {
            coordinator.reloadFromEngine()
            coordinator.refreshPermissionsAndTap()
        }
    }

    private func binding<T>(_ keyPath: WritableKeyPath<SwitchlessSettings, T>) -> Binding<T> {
        Binding(
            get: { coordinator.settings[keyPath: keyPath] },
            set: { newVal in
                coordinator.updateSettings { $0[keyPath: keyPath] = newVal }
            }
        )
    }

    private func toggleLanguage(_ id: String) {
        coordinator.updateSettings { s in
            if let idx = s.targetLanguages.firstIndex(of: id) {
                if s.targetLanguages.count > 1 {
                    s.targetLanguages.remove(at: idx)
                }
            } else {
                if s.targetLanguages.count >= 3 {
                    s.targetLanguages.removeFirst()
                }
                s.targetLanguages.append(id)
            }
        }
    }

    private static func isShortV3TransliterationModel(_ model: String) -> Bool {
        let lower = model.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower.contains("unimetype")
            || lower.contains("transliterat")
            || lower.contains("short-v3")
            || lower.contains("short_v3")
    }

    private func probeModels() {
        probingModels = true
        probeMessage = nil
        let endpoint = coordinator.settings.endpoint
        let apiKey = coordinator.settings.apiKey
        SwitchlessByokClient.fetchModels(endpoint: endpoint, apiKey: apiKey) { result in
            DispatchQueue.main.async {
                probingModels = false
                switch result {
                case .success(let res):
                    discoveredModels = res.models
                    probeIsError = false
                    if res.modelsEndpointMissing {
                        probeMessage = "连接正常（\(res.latencyMs) ms），该端点未暴露 /models，请手动填写模型名。"
                    } else {
                        probeMessage = "连接成功（\(res.latencyMs) ms），发现 \(res.models.count) 个模型。"
                    }
                case .failure(let err):
                    probeIsError = true
                    probeMessage = err.localizedDescription
                }
            }
        }
    }
}
