// Hime macOS voice input — searchable master-detail History pane (copy,
// re-paste, audio playback, re-transcribe with another model, versions
// switcher, two-step delete/clear) and Dictation Statistics modal.

import Cocoa
import SwiftUI

struct VoiceHistoryPaneView: View {
    @EnvironmentObject private var voice: VoiceCoordinator

    @State private var searchQuery: String = ""
    @State private var selectedID: UInt64? = nil
    @State private var deleteArmedID: UInt64? = nil
    @State private var clearArmed: Bool = false
    @State private var copiedID: UInt64? = nil
    @State private var showingStatsSheet = false
    @State private var retranscribingID: UInt64? = nil
    @State private var retranscribeMessage: String? = nil

    private var selectedEntry: VoiceHistoryEntry? {
        guard let id = selectedID else { return voice.historyEntries.first }
        return voice.historyEntries.first(where: { $0.id == id }) ?? voice.historyEntries.first
    }

    private var installedLocalModels: [VoiceModelStatusEntry] {
        (voice.modelsSnapshot?.models ?? []).filter { $0.installed && !$0.isSystem }
    }

    var body: some View {
        VStack(spacing: 0) {
            // Top bar matching master-detail layout
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("历史记录")
                        .font(.title2.weight(.semibold))
                    Text("本地加密权限保存，支持全文搜索、重贴、音频回放与换模型重新转写")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    voice.refreshHistory(query: searchQuery)
                    showingStatsSheet = true
                } label: {
                    Label("听写统计", systemImage: "chart.bar.fill")
                }
                .controlSize(.small)

                Picker("保留时长", selection: Binding(
                    get: { voice.settings.historyRetention },
                    set: { r in voice.commitSettings { $0.historyRetention = r } }
                )) {
                    ForEach(VoiceHistoryRetention.allCases) { r in
                        Text(r.label).tag(r)
                    }
                }
                .labelsHidden()
                .frame(width: 120)

                if clearArmed {
                    Button("取消") { clearArmed = false }
                        .controlSize(.small)
                    Button("确认清空全部", role: .destructive) {
                        VoiceFFI.clearHistory()
                        clearArmed = false
                        selectedID = nil
                        voice.refreshHistory(query: searchQuery)
                    }
                    .controlSize(.small)
                    .buttonStyle(.borderedProminent)
                    .tint(.red)
                } else {
                    Button("清空…") {
                        clearArmed = true
                    }
                    .controlSize(.small)
                    .disabled(voice.historyEntries.isEmpty)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 14)

            Divider()

            HStack(spacing: 0) {
                // Left column: Search + Entry list
                VStack(spacing: 0) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass")
                            .foregroundStyle(.secondary)
                        TextField("搜索历史记录…", text: $searchQuery)
                            .textFieldStyle(.plain)
                            .onChange(of: searchQuery) { q in
                                voice.refreshHistory(query: q)
                            }
                        if !searchQuery.isEmpty {
                            Button {
                                searchQuery = ""
                                voice.refreshHistory(query: "")
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(8)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(Color.primary.opacity(0.05))
                    )
                    .padding(10)

                    if voice.historyEntries.isEmpty {
                        VStack(spacing: 8) {
                            Image(systemName: "waveform")
                                .font(.largeTitle)
                                .foregroundStyle(.tertiary)
                            Text(searchQuery.isEmpty ? "暂无语音输入记录" : "没有匹配的历史记录")
                                .font(.callout)
                                .foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else {
                        List(voice.historyEntries, selection: $selectedID) { entry in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack {
                                    Text(entry.finalText)
                                        .font(.system(size: 13, weight: .medium))
                                        .lineLimit(1)
                                    Spacer(minLength: 6)
                                    Text(relativeAge(entry.timestampMs))
                                        .font(.caption2)
                                        .foregroundStyle(.tertiary)
                                }
                                HStack(spacing: 5) {
                                    Text(entry.kind == "raw" ? "直出" : "语音输入")
                                    if let app = entry.application, !app.isEmpty {
                                        Text("· \(app)")
                                    }
                                    if entry.recordingBytes > 0 {
                                        Image(systemName: "speaker.wave.2.fill")
                                            .font(.caption2)
                                            .foregroundStyle(.orange)
                                    }
                                }
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 3)
                            .tag(entry.id)
                        }
                        .listStyle(.inset)
                    }
                }
                .frame(width: 280)

                Divider()

                // Right column: Detail inspector
                if let entry = selectedEntry {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 16) {
                            // Header + Actions
                            HStack(alignment: .top) {
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(entry.kind == "raw" ? "无处理直出" : "语音输入")
                                        .font(.headline)
                                    Text(formatTimestamp(entry.timestampMs))
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                                HStack(spacing: 8) {
                                    Button {
                                        NSPasteboard.general.clearContents()
                                        NSPasteboard.general.setString(entry.finalText, forType: .string)
                                        copiedID = entry.id
                                        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) {
                                            if copiedID == entry.id { copiedID = nil }
                                        }
                                    } label: {
                                        Label(copiedID == entry.id ? "已复制" : "复制", systemImage: copiedID == entry.id ? "checkmark" : "doc.on.doc")
                                    }
                                    .controlSize(.small)

                                    if entry.recordingBytes > 0 {
                                        Button {
                                            voice.togglePlayHistoryRecording(id: entry.id)
                                        } label: {
                                            Label(
                                                voice.playingHistoryID == entry.id ? "停止播放" : "回放录音",
                                                systemImage: voice.playingHistoryID == entry.id ? "stop.fill" : "play.fill"
                                            )
                                        }
                                        .controlSize(.small)
                                    }

                                    if deleteArmedID == entry.id {
                                        Button("取消") { deleteArmedID = nil }
                                            .controlSize(.small)
                                        Button("确认删除", role: .destructive) {
                                            _ = VoiceFFI.deleteHistory(id: entry.id)
                                            deleteArmedID = nil
                                            selectedID = nil
                                            voice.refreshHistory(query: searchQuery)
                                        }
                                        .controlSize(.small)
                                        .buttonStyle(.borderedProminent)
                                        .tint(.red)
                                    } else {
                                        Button(role: .destructive) {
                                            deleteArmedID = entry.id
                                        } label: {
                                            Image(systemName: "trash")
                                        }
                                        .controlSize(.small)
                                    }
                                }
                            }

                            // Final Text Card
                            Text(entry.finalText)
                                .font(.system(size: 15))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(12)
                                .background(
                                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .fill(Color.primary.opacity(0.04))
                                )

                            // Raw transcript (if different)
                            if entry.rawText != entry.finalText && !entry.rawText.isEmpty {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("原始转写 (Raw transcript)")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(.secondary)
                                    Text(entry.rawText)
                                        .font(.callout)
                                        .foregroundStyle(.secondary)
                                        .textSelection(.enabled)
                                }
                            }

                            // Re-transcribe with another installed model when audio was kept
                            if entry.recordingBytes > 0 && !installedLocalModels.isEmpty {
                                VStack(alignment: .leading, spacing: 6) {
                                    HStack {
                                        Menu {
                                            ForEach(installedLocalModels) { m in
                                                Button(m.name) {
                                                    retranscribingID = entry.id
                                                    retranscribeMessage = nil
                                                    voice.retranscribeHistoryEntry(
                                                        id: entry.id,
                                                        modelId: m.id,
                                                        language: entry.language ?? voice.settings.selection.language
                                                    ) { ok, err in
                                                        retranscribingID = nil
                                                        retranscribeMessage = ok ? "已使用 \(m.name) 重新转写" : (err ?? "重新转写失败")
                                                    }
                                                }
                                            }
                                        } label: {
                                            Label(
                                                retranscribingID == entry.id ? "正在重新转写…" : "使用其他模型重新转写",
                                                systemImage: "arrow.triangle.2.circlepath"
                                            )
                                        }
                                        .disabled(retranscribingID == entry.id)
                                        .frame(maxWidth: 220)

                                        if let msg = retranscribeMessage {
                                            Text(msg)
                                                .font(.caption)
                                                .foregroundStyle(.secondary)
                                        }
                                    }
                                }
                            }

                            // Version history switcher (after re-transcribing)
                            if !entry.versions.isEmpty {
                                VStack(alignment: .leading, spacing: 6) {
                                    Text("历史转写版本")
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(.secondary)
                                    ForEach(Array(entry.versions.enumerated()), id: \.offset) { idx, ver in
                                        HStack(alignment: .top, spacing: 8) {
                                            VStack(alignment: .leading, spacing: 2) {
                                                Text(ver.finalText)
                                                    .font(.caption)
                                                    .lineLimit(2)
                                                Text("\(ver.model ?? "未知模型") · \(ver.inferenceMs) ms")
                                                    .font(.caption2)
                                                    .foregroundStyle(.tertiary)
                                            }
                                            Spacer()
                                            Button("恢复此版本") {
                                                _ = VoiceFFI.restoreHistoryVersion(id: entry.id, index: idx)
                                                voice.refreshHistory(query: searchQuery)
                                            }
                                            .controlSize(.mini)
                                        }
                                        .padding(8)
                                        .background(
                                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                                .fill(Color.primary.opacity(0.03))
                                        )
                                    }
                                }
                            }

                            Divider()

                            // Structured Metadata Table (matching reference detail card)
                            VStack(spacing: 10) {
                                metadataRow("目标应用", entry.application ?? "—")
                                metadataRow(
                                    "处理模式",
                                    "\(entry.modeName ?? "全局默认") · \(entry.processingMs) ms"
                                )
                                metadataRow("语音模型", entry.model ?? "—")
                                metadataRow(
                                    "耗时分解",
                                    "\(entry.audioMs) ms 音频 · \(entry.inferenceMs) ms 推理 · \(entry.totalMs) ms 总计"
                                )
                                if entry.recordingBytes > 0 {
                                    metadataRow("保留录音", formatByteSize(entry.recordingBytes))
                                }
                            }
                        }
                        .padding(20)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    VStack(spacing: 8) {
                        Text("选择一条语音历史查看详情")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .onAppear {
            voice.refreshHistory(query: searchQuery)
            if selectedID == nil {
                selectedID = voice.historyEntries.first?.id
            }
        }
        .sheet(isPresented: $showingStatsSheet) {
            VoiceStatsSheet()
                .environmentObject(voice)
        }
    }

    private func metadataRow(_ title: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(title)
                .font(.callout)
                .foregroundStyle(.secondary)
                .frame(width: 96, alignment: .leading)
            Text(value)
                .font(.callout)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func relativeAge(_ tsMs: UInt64) -> String {
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let diffSec = Int(max(0, Int64(nowMs) - Int64(tsMs)) / 1000)
        if diffSec < 60 { return "刚刚" }
        if diffSec < 3600 { return "\(diffSec / 60) 分钟前" }
        if diffSec < 86_400 { return "\(diffSec / 3600) 小时前" }
        return "\(diffSec / 86_400) 天前"
    }

    private func formatTimestamp(_ tsMs: UInt64) -> String {
        let date = Date(timeIntervalSince1970: Double(tsMs) / 1000.0)
        let fmt = DateFormatter()
        fmt.dateStyle = .medium
        fmt.timeStyle = .medium
        return fmt.string(from: date)
    }
}

// MARK: - Dictation Statistics Sheet

private struct VoiceStatsSheet: View {
    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var voice: VoiceCoordinator

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("语音输入统计")
                    .font(.headline)
                Spacer()
                Button("完成") { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
            .padding(16)
            Divider()

            if let stats = voice.historyStats {
                Form {
                    Section("累计概览") {
                        HStack(spacing: 16) {
                            statCard("总次数", "\(stats.totalDictations)", "次")
                            statCard("总词/字数", "\(stats.totalWords)", "词")
                            statCard("预计节省时间", formatDuration(stats.estimatedTimeSavedSecs), "")
                        }
                        .padding(.vertical, 4)

                        LabeledContent("参考打字速度（用于估算节省时间）") {
                            HStack(spacing: 10) {
                                Slider(
                                    value: Binding(
                                        get: { Double(voice.settings.typingWpm) },
                                        set: { v in
                                            voice.commitSettings { $0.typingWpm = UInt32(v.rounded()) }
                                        }
                                    ),
                                    in: 15...150,
                                    step: 5
                                )
                                .frame(width: 150)
                                Text("\(voice.settings.typingWpm) WPM")
                                    .monospacedDigit()
                                    .frame(width: 68, alignment: .trailing)
                            }
                        }

                        LabeledContent("累计录音时长") {
                            Text(formatDuration(stats.totalAudioMs / 1000))
                        }
                        LabeledContent("当前保留条目 / 音频占用") {
                            Text("\(stats.retainedEntries) 条 · \(formatByteSize(stats.recordingsBytes))")
                        }
                    }

                    if !stats.topApps.isEmpty {
                        Section("常用听写应用") {
                            ForEach(stats.topApps) { row in
                                LabeledContent(row.application) {
                                    Text("\(row.count) 次")
                                        .monospacedDigit()
                                }
                            }
                        }
                    }
                }
                .formStyle(.grouped)
            } else {
                Text("暂无统计数据")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(width: 520, height: 440)
    }

    private func statCard(_ title: String, _ value: String, _ unit: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.caption)
                .foregroundStyle(.secondary)
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text(value)
                    .font(.title2.weight(.semibold))
                    .monospacedDigit()
                if !unit.isEmpty {
                    Text(unit)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(Color.primary.opacity(0.04))
        )
    }

    private func formatDuration(_ secs: UInt64) -> String {
        if secs < 60 { return "\(secs) 秒" }
        let mins = secs / 60
        if mins < 60 { return "\(mins) 分 \(secs % 60) 秒" }
        return "\(mins / 60) 小时 \(mins % 60) 分"
    }
}
