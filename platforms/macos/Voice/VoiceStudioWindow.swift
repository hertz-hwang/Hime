// Hime macOS voice input — Voice Studio window controller, sidebar navigation,
// and shared SwiftUI controls (keycaps, shortcut recorder, live 3-bar mic meter).

import Cocoa
import Combine
import SwiftUI

enum VoiceStudioPane: String, CaseIterable, Identifiable {
    case general = "通用"
    case output = "输出处理"
    case vocabulary = "自定义词表"
    case history = "历史记录"
    case shortcuts = "快捷键"

    var id: String { rawValue }

    var symbol: String {
        switch self {
        case .general: return "waveform.badge.mic"
        case .output: return "text.badge.checkmark"
        case .vocabulary: return "character.book.closed"
        case .history: return "clock.arrow.circlepath"
        case .shortcuts: return "keyboard"
        }
    }

    var tint: Color {
        switch self {
        case .general: return .orange
        case .output: return .blue
        case .vocabulary: return .teal
        case .history: return .indigo
        case .shortcuts: return .purple
        }
    }
}

final class VoiceStudioSelection: ObservableObject {
    @Published var pane: VoiceStudioPane? = .general
}

@objc final class VoiceStudioWindowController: NSObject, NSWindowDelegate {
    @objc static let shared = VoiceStudioWindowController()

    private var window: NSWindow?
    private let selection = VoiceStudioSelection()

    var isVisible: Bool { window?.isVisible == true }

    @objc func showWindow(_ sender: Any?) {
        showWindow(sender, pane: nil)
    }

    func showWindow(_ sender: Any?, pane: VoiceStudioPane? = nil) {
        if let pane {
            selection.pane = pane
        }
        VoiceCoordinator.shared.refreshPermissions()
        VoiceCoordinator.shared.refreshAudioDevices()
        VoiceCoordinator.shared.refreshModels()
        VoiceCoordinator.shared.refreshHistory()

        if window == nil {
            let root = VoiceStudioRootView()
                .environmentObject(VoiceCoordinator.shared)
                .environmentObject(VoiceModelDownloader.shared)
                .environmentObject(selection)
            let w = NSWindow(contentViewController: NSHostingController(rootView: root))
            w.title = "Hime 语音输入"
            w.styleMask = [.titled, .closable, .miniaturizable, .resizable]
            w.isReleasedWhenClosed = false
            w.contentMinSize = NSSize(width: 860, height: 580)
            w.setContentSize(NSSize(width: 1020, height: 680))
            w.setFrameAutosaveName("HimeVoiceStudioWindow")
            if w.frame.width < 860 || w.frame.height < 580 {
                w.setContentSize(NSSize(width: 1020, height: 680))
            }
            w.center()
            w.delegate = self
            window = w
        }
        window?.makeKeyAndOrderFront(sender)
        DispatchQueue.main.async {
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    func windowWillClose(_ notification: Notification) {
        VoiceCoordinator.shared.cancelRecordingShortcut()
        VoiceCoordinator.shared.previewHudDemo(enabled: false)
    }
}

// MARK: - Root Split View

private struct VoiceStudioRootView: View {
    @EnvironmentObject private var voice: VoiceCoordinator
    @EnvironmentObject private var downloader: VoiceModelDownloader
    @EnvironmentObject private var selection: VoiceStudioSelection

    var body: some View {
        NavigationSplitView {
            List(selection: $selection.pane) {
                Section("语音输入") {
                    ForEach(VoiceStudioPane.allCases) { pane in
                        HStack(spacing: 8) {
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .fill(pane.tint)
                                .frame(width: 22, height: 22)
                                .overlay(
                                    Image(systemName: pane.symbol)
                                        .font(.system(size: 11, weight: .semibold))
                                        .foregroundStyle(.white)
                                )
                            Text(pane.rawValue)
                                .font(.system(size: 13))
                            Spacer(minLength: 4)
                            if pane == .general && downloader.isDownloading {
                                ProgressView()
                                    .controlSize(.mini)
                                    .scaleEffect(0.72)
                            }
                        }
                        .tag(pane)
                    }
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VoiceSidebarFooter()
            }
            .navigationSplitViewColumnWidth(min: 175, ideal: 195)
        } detail: {
            switch selection.pane {
            case .output:
                VoiceOutputPaneView()
            case .vocabulary:
                VoiceVocabularyPaneView()
            case .history:
                VoiceHistoryPaneView()
            case .shortcuts:
                VoiceShortcutsPaneView()
            default:
                VoiceGeneralPaneView()
            }
        }
    }
}

private struct VoiceSidebarFooter: View {
    @EnvironmentObject private var voice: VoiceCoordinator

    var body: some View {
        VStack(spacing: 8) {
            Divider()
            Button {
                voice.toggleDictationFromMenu()
            } label: {
                HStack(spacing: 8) {
                    Circle()
                        .fill(voice.liveStatus.isRecording ? Color.red : Color.orange)
                        .frame(width: 8, height: 8)
                    Text(voice.liveStatus.menuTitle)
                        .font(.system(size: 12.5, weight: .semibold))
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(voice.liveStatus.isRecording
                              ? Color.red.opacity(0.14)
                              : Color.orange.opacity(0.12))
                )
            }
            .buttonStyle(.plain)

            HStack {
                Text(voice.settings.dictationHotkey.displayString)
                    .font(.caption2.monospaced())
                    .foregroundStyle(.secondary)
                Spacer()
                Text(voice.settings.shortcutMode.label)
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 4)
        }
        .padding(.horizontal, 10)
        .padding(.bottom, 10)
    }
}

// MARK: - Shared UI Components

struct VoiceSectionHeader: View {
    let title: String
    let subtitle: String?

    init(_ title: String, subtitle: String? = nil) {
        self.title = title
        self.subtitle = subtitle
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.title2.weight(.semibold))
            if let subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 24)
        .padding(.top, 18)
        .padding(.bottom, 10)
    }
}

struct VoiceKeycapView: View {
    let binding: VoiceHotkeyBinding?

    var body: some View {
        HStack(spacing: 4) {
            if let binding, !binding.keycapLabels.isEmpty {
                ForEach(Array(binding.keycapLabels.enumerated()), id: \.offset) { _, label in
                    Text(label)
                        .font(.system(size: 11.5, weight: .medium, design: .rounded))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .fill(Color.primary.opacity(0.07))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 5, style: .continuous)
                                .stroke(Color.primary.opacity(0.14), lineWidth: 0.75)
                        )
                }
            } else {
                Text("未设置")
                    .font(.callout)
                    .foregroundStyle(.tertiary)
            }
        }
    }
}

struct VoiceShortcutRecorderControl: View {
    @EnvironmentObject private var voice: VoiceCoordinator
    let slot: String
    let binding: VoiceHotkeyBinding?
    let allowClear: Bool
    let onUpdate: (VoiceHotkeyBinding?) -> Void

    private var isListening: Bool {
        voice.isRecordingShortcut && voice.recordingShortcutSlot == slot
    }

    var body: some View {
        HStack(spacing: 8) {
            if isListening {
                Text("请按下快捷键… (Esc 取消)")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.orange)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(Color.orange.opacity(0.12))
                    )
                Button("取消") {
                    voice.cancelRecordingShortcut()
                }
                .controlSize(.small)
            } else {
                VoiceKeycapView(binding: binding)
                Button("录制") {
                    voice.beginRecordingShortcut(slot: slot) { captured in
                        onUpdate(captured)
                    }
                }
                .controlSize(.small)
                if allowClear && binding != nil {
                    Button("清除") {
                        onUpdate(nil)
                    }
                    .controlSize(.small)
                }
            }
        }
    }
}

/// Three live volume bars rendered beside the Microphone picker.
struct VoiceMicLevelBars: View {
    let level: Float
    let active: Bool

    private let weights: [CGFloat] = [0.6, 1.0, 0.75]

    var body: some View {
        HStack(alignment: .center, spacing: 2) {
            ForEach(0..<3, id: \.self) { i in
                let w = weights[i]
                let lv = CGFloat(min(1.0, max(0.0, level)))
                let h = 3.0 + w * 4.0 + lv * w * 9.0
                RoundedRectangle(cornerRadius: 1.2, style: .continuous)
                    .fill(lv > 0.05 ? Color.orange : (active ? Color.secondary.opacity(0.45) : Color.secondary.opacity(0.2)))
                    .frame(width: 2.5, height: h)
                    .animation(.easeOut(duration: 0.08), value: level)
            }
        }
        .frame(width: 14, height: 16)
    }
}

func formatByteSize(_ bytes: UInt64) -> String {
    let formatter = ByteCountFormatter()
    formatter.allowedUnits = [.useMB, .useGB]
    formatter.countStyle = .file
    return formatter.string(fromByteCount: Int64(bytes))
}
