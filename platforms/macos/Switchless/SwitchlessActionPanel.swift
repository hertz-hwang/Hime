// Hime macOS Switchless mode — Unified 5-tab Action Hub popover UI
// (double-tap trigger key):
//   [1] 转换  — 拼音选字 (syllable + 5-tone grid) / 候选词 / 简繁字体 / 词库记忆
//   [2] 润色  — 改写润色 (4 styled cards) / 换语言 (multi-language translate)
//   [3] 解释  — 当前内容 / 剪贴板 / 回复  +  [中 | EN] toggle
//   [4] 标点  — 6 categorized punctuation grids + 标点快打 strip
//   [5] 表情  — 6 categorized emoji grids + 更多系统表情 (^⌘Space)

import Cocoa
import SwiftUI

enum SwitchlessHubTab: Int, CaseIterable, Identifiable {
    case convert = 1
    case polish = 2
    case explain = 3
    case punctuation = 4
    case emoji = 5

    var id: Int { rawValue }

    var title: String {
        switch self {
        case .convert: return "转换"
        case .polish: return "润色"
        case .explain: return "解释"
        case .punctuation: return "标点"
        case .emoji: return "表情"
        }
    }
}

enum SwitchlessConvertSection: String, CaseIterable, Identifiable {
    case schemeChar = "按码选字"
    case candidates = "候选词"
    case translate = "翻译"
    case script = "简繁字体"
    case memory = "词库记忆"

    var id: String { rawValue }
}

enum SwitchlessPolishSection: String, CaseIterable, Identifiable {
    case rewrite = "改写润色"
    case translate = "换语言"

    var id: String { rawValue }
}

enum SwitchlessExplainSection: String, CaseIterable, Identifiable {
    case current = "当前内容"
    case clipboard = "剪贴板"
    case reply = "回复"

    var id: String { rawValue }
}

enum SwitchlessExplainLang: String, CaseIterable {
    case zh = "zh"
    case en = "en"

    var label: String {
        switch self {
        case .zh: return "中"
        case .en: return "EN"
        }
    }
}

/// Pure UI view-model snapshot driving the 5-tab Action Hub popover.
final class SwitchlessActionHubModel: ObservableObject {
    @Published var activeTab: SwitchlessHubTab = .convert

    // Tab 1: 转换
    @Published var convertSection: SwitchlessConvertSection = .schemeChar
    @Published var inspect: SwitchlessInspectResult = .empty
    @Published var selectedSyllableIndex: Int = 0
    @Published var selectedTone: Int = 0 // 0 = 全部, 1..5 = tones
    @Published var focusedCandidateIndex: Int = 0
    @Published var focusedScriptIndex: Int = 0

    // Tab 2: 润色
    @Published var polishSection: SwitchlessPolishSection = .rewrite
    @Published var polishOptions: [SwitchlessPolishOption] = []
    @Published var polishLoading: Bool = false
    @Published var polishError: String?
    @Published var focusedPolishIndex: Int = 0

    @Published var translateTargets: [SwitchlessTranslateTarget] = [
        SwitchlessTranslateTarget(id: "en", label: "English", promptName: "English"),
        SwitchlessTranslateTarget(id: "zh-Hans", label: "简体中文", promptName: "Simplified Chinese"),
        SwitchlessTranslateTarget(id: "zh-Hant", label: "繁體中文", promptName: "Traditional Chinese"),
        SwitchlessTranslateTarget(id: "ja", label: "日本語", promptName: "Japanese"),
        SwitchlessTranslateTarget(id: "ko", label: "한국어", promptName: "Korean"),
        SwitchlessTranslateTarget(id: "fr", label: "Français", promptName: "French"),
        SwitchlessTranslateTarget(id: "de", label: "Deutsch", promptName: "German"),
        SwitchlessTranslateTarget(id: "es", label: "Español", promptName: "Spanish"),
    ]
    @Published var selectedTranslateLangId: String = "en"
    @Published var translateResult: String?
    @Published var translateExpectedOriginal: String = ""
    @Published var translateFromSelection: Bool = false
    @Published var translateLoading: Bool = false
    @Published var translateError: String?

    // Tab 3: 解释
    @Published var explainSection: SwitchlessExplainSection = .current
    @Published var explainLang: SwitchlessExplainLang = .zh
    @Published var explainSource: String = ""
    @Published var explainText: String?
    @Published var explainLoading: Bool = false
    @Published var explainError: String?
    @Published var replyOptions: [String] = []
    @Published var focusedReplyIndex: Int = 0
    @Published var copiedToast: Bool = false

    // Tab 4: 标点
    @Published var punctuationCategories: [SwitchlessCategoryPalette] = []
    @Published var selectedPunctCategoryId: String = "common"

    // Tab 5: 表情
    @Published var emojiCategories: [SwitchlessCategoryPalette] = []
    @Published var selectedEmojiCategoryId: String = "frequent"

    func resetTransientOutputs() {
        polishOptions = []
        polishLoading = false
        polishError = nil
        focusedPolishIndex = 0

        translateResult = nil
        translateLoading = false
        translateError = nil

        explainText = nil
        explainLoading = false
        explainError = nil
        replyOptions = []
        focusedReplyIndex = 0
        copiedToast = false
    }

    func updateInspect(_ next: SwitchlessInspectResult) {
        inspect = next
        if selectedSyllableIndex >= next.syllables.count {
            selectedSyllableIndex = 0
        }
        selectedTone = 0
        focusedCandidateIndex = 0
        focusedScriptIndex = 0
    }

    func moveVerticalFocus(_ delta: Int) {
        switch activeTab {
        case .convert:
            switch convertSection {
            case .candidates:
                let count = inspect.candidates.count
                guard count > 0 else { return }
                focusedCandidateIndex = (focusedCandidateIndex + delta + count) % count
            case .script:
                focusedScriptIndex = (focusedScriptIndex + delta + 2) % 2
            case .schemeChar, .translate, .memory:
                let all = SwitchlessConvertSection.allCases
                if let idx = all.firstIndex(of: convertSection) {
                    convertSection = all[(idx + delta + all.count) % all.count]
                }
            }
        case .polish:
            if polishSection == .rewrite, !polishOptions.isEmpty {
                let count = polishOptions.count
                focusedPolishIndex = (focusedPolishIndex + delta + count) % count
            }
        case .explain:
            if explainSection == .reply, !replyOptions.isEmpty {
                let count = replyOptions.count
                focusedReplyIndex = (focusedReplyIndex + delta + count) % count
            }
        case .punctuation:
            let cats = punctuationCategories
            if let idx = cats.firstIndex(where: { $0.id == selectedPunctCategoryId }), !cats.isEmpty {
                selectedPunctCategoryId = cats[(idx + delta + cats.count) % cats.count].id
            }
        case .emoji:
            let cats = emojiCategories
            if let idx = cats.firstIndex(where: { $0.id == selectedEmojiCategoryId }), !cats.isEmpty {
                selectedEmojiCategoryId = cats[(idx + delta + cats.count) % cats.count].id
            }
        }
    }
}

/// Callback bundle wired by `SwitchlessCoordinator` (keeps SwiftUI view completely stateless).
struct SwitchlessActionHubCallbacks {
    var onSelectTab: (SwitchlessHubTab) -> Void
    var onSelectConvertSection: (SwitchlessConvertSection) -> Void
    var onPickSyllableChar: (_ slotIndex: Int, _ replacementChar: String) -> Void
    var onPickCandidateText: (_ candidate: String) -> Void
    var onTriggerForceAiConvert: () -> Void
    var onTriggerRevert: () -> Void
    var onApplyScriptVariant: (_ text: String) -> Void
    var onAddMemory: (_ phrase: String) -> Void
    var onRemoveMemory: (_ phrase: String) -> Void
    var onInsertMemory: (_ phrase: String) -> Void

    var onSelectPolishSection: (SwitchlessPolishSection) -> Void
    var onRefreshPolish: () -> Void
    var onPickPolishOption: (_ index: Int) -> Void
    var onSelectTranslateLang: (_ langId: String) -> Void
    var onApplyTranslation: () -> Void

    var onSelectExplainSection: (SwitchlessExplainSection) -> Void
    var onSelectExplainLang: (SwitchlessExplainLang) -> Void
    var onCopyText: (_ text: String) -> Void
    var onInsertReply: (_ text: String) -> Void

    var onInsertQuickText: (_ text: String) -> Void
    var onOpenSystemEmoji: () -> Void
    var onDismiss: () -> Void
}

/// Native SwiftUI geometry matching `platforms/macos/assets/hime-mark.svg`.
private struct HimeMarkIcon: View {
    var body: some View {
        Canvas { ctx, size in
            let sx = size.width / 100.0
            let sy = size.height / 100.0
            let leftBar = Path(
                roundedRect: CGRect(x: 12 * sx, y: 10 * sy, width: 17 * sx, height: 80 * sy),
                cornerRadius: 8.5 * min(sx, sy)
            )
            let rightBar = Path(
                roundedRect: CGRect(x: 71 * sx, y: 10 * sy, width: 17 * sx, height: 80 * sy),
                cornerRadius: 8.5 * min(sx, sy)
            )
            var smile = Path()
            smile.move(to: CGPoint(x: 22 * sx, y: 46 * sy))
            smile.addQuadCurve(
                to: CGPoint(x: 78 * sx, y: 46 * sy),
                control: CGPoint(x: 50 * sx, y: 66 * sy)
            )
            ctx.fill(leftBar, with: .foreground)
            ctx.fill(rightBar, with: .foreground)
            ctx.stroke(
                smile,
                with: .foreground,
                style: StrokeStyle(lineWidth: 16 * min(sx, sy), lineCap: .round)
            )
        }
    }
}

/// Complete 5-tab UnimeType-inspired floating Action Hub popover.
struct SwitchlessActionHubView: View {
    @ObservedObject var model: SwitchlessActionHubModel
    let callbacks: SwitchlessActionHubCallbacks

    @Environment(\.colorScheme) private var colorScheme

    static let panelWidth: CGFloat = 588
    static let panelHeight: CGFloat = 334
    private static let sidebarWidth: CGFloat = 148
    private static let bottomBarHeight: CGFloat = 48

    // Warm paper-ivory Light palette + warm charcoal Dark palette
    private var canvasBg: Color {
        colorScheme == .dark
            ? Color(red: 0.12, green: 0.12, blue: 0.11)
            : Color(red: 0.992, green: 0.988, blue: 0.976)
    }

    private var sidebarBg: Color {
        colorScheme == .dark
            ? Color(red: 0.105, green: 0.105, blue: 0.098)
            : Color(red: 0.976, green: 0.972, blue: 0.955)
    }

    private var activePillBg: Color {
        colorScheme == .dark
            ? Color(red: 0.19, green: 0.185, blue: 0.165)
            : Color(red: 0.942, green: 0.932, blue: 0.896)
    }

    private var cardBg: Color {
        colorScheme == .dark
            ? Color(red: 0.155, green: 0.155, blue: 0.145)
            : Color.white
    }

    private var hairline: Color {
        colorScheme == .dark
            ? Color.white.opacity(0.11)
            : Color(red: 0.885, green: 0.872, blue: 0.835)
    }

    private var cardBorder: Color {
        colorScheme == .dark
            ? Color.white.opacity(0.13)
            : Color(red: 0.87, green: 0.858, blue: 0.822)
    }

    private var solidInk: Color {
        colorScheme == .dark
            ? Color(red: 0.94, green: 0.93, blue: 0.89)
            : Color(red: 0.095, green: 0.095, blue: 0.092)
    }

    private var solidInkText: Color {
        colorScheme == .dark
            ? Color(red: 0.095, green: 0.095, blue: 0.092)
            : Color.white
    }

    private var secondaryInk: Color {
        colorScheme == .dark
            ? Color(red: 0.72, green: 0.70, blue: 0.65)
            : Color(red: 0.36, green: 0.345, blue: 0.31)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                leftSidebar
                    .frame(width: Self.sidebarWidth)
                    .frame(maxHeight: .infinity)
                    .background(sidebarBg)

                Rectangle()
                    .fill(hairline)
                    .frame(width: 1)

                rightWorkspace
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(canvasBg)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            Rectangle()
                .fill(hairline)
                .frame(height: 1)

            bottomTabBar
                .frame(height: Self.bottomBarHeight)
                .background(canvasBg)
        }
        .frame(width: Self.panelWidth, height: Self.panelHeight)
        .background(canvasBg)
    }

    // MARK: - Left Sidebar

    @ViewBuilder
    private var leftSidebar: some View {
        switch model.activeTab {
        case .convert:
            VStack(alignment: .leading, spacing: 4) {
                ForEach(SwitchlessConvertSection.allCases) { sec in
                    let title = (sec == .schemeChar && !model.inspect.charPickerTitle.isEmpty)
                        ? model.inspect.charPickerTitle
                        : sec.rawValue
                    sidebarRow(
                        title: title,
                        isSelected: model.convertSection == sec
                    ) {
                        callbacks.onSelectConvertSection(sec)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(10)

        case .polish:
            VStack(alignment: .leading, spacing: 4) {
                ForEach(SwitchlessPolishSection.allCases) { sec in
                    sidebarRow(
                        title: sec.rawValue,
                        isSelected: model.polishSection == sec
                    ) {
                        callbacks.onSelectPolishSection(sec)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(10)

        case .explain:
            VStack(alignment: .leading, spacing: 4) {
                ForEach(SwitchlessExplainSection.allCases) { sec in
                    sidebarRow(
                        title: sec.rawValue,
                        isSelected: model.explainSection == sec
                    ) {
                        callbacks.onSelectExplainSection(sec)
                    }
                }
                Spacer(minLength: 0)

                // Segmented [ 中 | EN ] language switch pinned at bottom-left
                HStack(spacing: 0) {
                    ForEach(SwitchlessExplainLang.allCases, id: \.rawValue) { lang in
                        let selected = model.explainLang == lang
                        Button {
                            callbacks.onSelectExplainLang(lang)
                        } label: {
                            Text(lang.label)
                                .font(.system(size: 12.5, weight: selected ? .semibold : .medium))
                                .foregroundStyle(selected ? solidInkText : secondaryInk)
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .background(selected ? solidInk : Color.clear)
                                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(2)
                .frame(height: 30)
                .background(activePillBg)
                .overlay(
                    RoundedRectangle(cornerRadius: 8.5, style: .continuous)
                        .strokeBorder(cardBorder, lineWidth: 0.8)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8.5, style: .continuous))
            }
            .padding(10)

        case .punctuation:
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(model.punctuationCategories) { cat in
                        sidebarRow(
                            title: cat.label,
                            isSelected: model.selectedPunctCategoryId == cat.id
                        ) {
                            model.selectedPunctCategoryId = cat.id
                        }
                    }
                }
                .padding(10)
            }

        case .emoji:
            ScrollView(.vertical, showsIndicators: true) {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(model.emojiCategories) { cat in
                        sidebarRow(
                            title: cat.label,
                            isSelected: model.selectedEmojiCategoryId == cat.id
                        ) {
                            model.selectedEmojiCategoryId = cat.id
                        }
                    }
                }
                .padding(10)
            }
        }
    }

    private func sidebarRow(
        title: String,
        isSelected: Bool,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if isSelected {
                    Capsule()
                        .fill(solidInk)
                        .frame(width: 2.5, height: 17)
                } else {
                    Color.clear
                        .frame(width: 2.5, height: 17)
                }
                Text(title)
                    .font(.system(size: 13.5, weight: isSelected ? .semibold : .regular))
                    .foregroundStyle(isSelected ? solidInk : secondaryInk)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if isSelected {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(solidInk)
                }
            }
            .padding(.leading, 4)
            .padding(.trailing, 10)
            .frame(height: 34)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(isSelected ? activePillBg : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    // MARK: - Right Workspace

    @ViewBuilder
    private var rightWorkspace: some View {
        switch model.activeTab {
        case .convert:
            convertRightPane
        case .polish:
            polishRightPane
        case .explain:
            explainRightPane
        case .punctuation:
            punctuationRightPane
        case .emoji:
            emojiRightPane
        }
    }

    // MARK: Tab 1 — 转换

    @ViewBuilder
    private var convertRightPane: some View {
        switch model.convertSection {
        case .schemeChar:
            schemeCharPickerPane
        case .candidates:
            candidatesPane
        case .translate:
            polishTranslatePane
        case .script:
            scriptConverterPane
        case .memory:
            memoryPane
        }
    }

    @ViewBuilder
    private var schemeCharPickerPane: some View {
        if model.inspect.syllables.isEmpty {
            let emptyTitle = model.inspect.targetText.isEmpty
                ? "先输入或选中\(model.inspect.schemeLabel)编码 / 中文"
                : "当前文本暂无可按\(model.inspect.schemeLabel)拆分的编码"
            let emptySub = model.inspect.targetText.isEmpty
                ? model.inspect.charPickerHint
                : "可切换左侧「候选词」「翻译」或点击下方按钮直接 AI 转换"
            emptyStateView(
                icon: "character.textbox",
                title: emptyTitle,
                subtitle: emptySub,
                actionTitle: model.inspect.targetText.isEmpty ? nil : "AI 转换当前内容",
                action: callbacks.onTriggerForceAiConvert
            )
        } else {
            let safeIdx = min(model.selectedSyllableIndex, model.inspect.syllables.count - 1)
            let activeSlot = model.inspect.syllables[safeIdx]
            let activeBucket = activeSlot.tones.first(where: { $0.tone == model.selectedTone })
                ?? activeSlot.tones.first

            VStack(spacing: 0) {
                // Header: Row 1 syllables + Row 2 tones
                VStack(alignment: .leading, spacing: 8) {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            ForEach(Array(model.inspect.syllables.enumerated()), id: \.offset) { idx, slot in
                                let selected = idx == safeIdx
                                Button {
                                    model.selectedSyllableIndex = idx
                                    model.selectedTone = 0
                                } label: {
                                    Text(slot.pinyin)
                                        .font(.system(size: 13.5, weight: selected ? .semibold : .regular))
                                        .foregroundStyle(selected ? solidInkText : secondaryInk)
                                        .padding(.horizontal, 11)
                                        .frame(height: 28)
                                        .background(selected ? solidInk : cardBg)
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                                .strokeBorder(selected ? Color.clear : cardBorder, lineWidth: 1)
                                        )
                                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 6) {
                            ForEach(activeSlot.tones) { bucket in
                                let selected = bucket.tone == model.selectedTone
                                let disabled = bucket.tone != 0 && bucket.chars.isEmpty
                                Button {
                                    if !disabled {
                                        model.selectedTone = bucket.tone
                                    }
                                } label: {
                                    Text(bucket.label)
                                        .font(.system(size: 12, weight: selected ? .semibold : .regular))
                                        .foregroundStyle(
                                            selected
                                                ? solidInkText
                                                : (disabled ? secondaryInk.opacity(0.38) : secondaryInk)
                                        )
                                        .padding(.horizontal, 10)
                                        .frame(height: 24)
                                        .background(selected ? solidInk : cardBg)
                                        .overlay(
                                            Capsule()
                                                .strokeBorder(selected ? Color.clear : cardBorder, lineWidth: 0.9)
                                        )
                                        .clipShape(Capsule())
                                }
                                .buttonStyle(.plain)
                                .disabled(disabled)
                            }
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)

                Rectangle()
                    .fill(hairline)
                    .frame(height: 1)

                // Character 7-column grid
                if let bucket = activeBucket, !bucket.chars.isEmpty {
                    let cols = Array(repeating: GridItem(.flexible(), spacing: 7), count: 7)
                    ScrollView(.vertical, showsIndicators: true) {
                        LazyVGrid(columns: cols, spacing: 7) {
                            ForEach(bucket.chars, id: \.self) { ch in
                                let isCurrent = ch == activeSlot.currentChar
                                Button {
                                    callbacks.onPickSyllableChar(safeIdx, ch)
                                } label: {
                                    Text(ch)
                                        .font(.system(size: 18, weight: isCurrent ? .semibold : .regular))
                                        .foregroundStyle(solidInk)
                                        .frame(maxWidth: .infinity)
                                        .frame(height: 41)
                                        .background(cardBg)
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 9, style: .continuous)
                                                .strokeBorder(
                                                    isCurrent ? solidInk : cardBorder,
                                                    lineWidth: isCurrent ? 1.5 : 1
                                                )
                                        )
                                        .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(12)
                    }
                } else {
                    Spacer()
                    Text("该分组暂无候选字")
                        .font(.system(size: 12.5))
                        .foregroundStyle(secondaryInk)
                    Spacer()
                }
            }
        }
    }

    @ViewBuilder
    private var candidatesPane: some View {
        VStack(spacing: 0) {
            if model.inspect.candidates.isEmpty {
                emptyStateView(
                    icon: "list.bullet.rectangle",
                    title: "暂无本地词组候选",
                    subtitle: "可直接点击下方按钮使用 AI 整句转换当前草稿或选区",
                    actionTitle: model.inspect.targetText.isEmpty ? nil : "AI 转换",
                    action: callbacks.onTriggerForceAiConvert
                )
            } else {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(spacing: 8) {
                        ForEach(Array(model.inspect.candidates.enumerated()), id: \.offset) { idx, cand in
                            let focused = idx == model.focusedCandidateIndex
                            Button {
                                callbacks.onPickCandidateText(cand)
                            } label: {
                                HStack(spacing: 10) {
                                    Text(cand)
                                        .font(.system(size: 14, weight: focused ? .medium : .regular))
                                        .foregroundStyle(solidInk)
                                        .lineLimit(2)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Text(idx == 0 ? "首选" : "#\(idx + 1)")
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(secondaryInk)
                                        .padding(.horizontal, 8)
                                        .padding(.vertical, 3)
                                        .background(activePillBg)
                                        .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
                                }
                                .padding(.horizontal, 13)
                                .padding(.vertical, 10)
                                .background(cardBg)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 11, style: .continuous)
                                        .strokeBorder(focused ? solidInk : cardBorder, lineWidth: focused ? 1.5 : 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(12)
                }
            }

            Rectangle()
                .fill(hairline)
                .frame(height: 1)

            HStack(spacing: 8) {
                Text(model.inspect.schemeLabel)
                    .font(.system(size: 11.5))
                    .foregroundStyle(secondaryInk)
                Spacer()
                if model.inspect.canRevert {
                    footerActionButton(title: "撤销还原", action: callbacks.onTriggerRevert)
                }
                footerActionButton(title: "AI 重新转换", primary: true, action: callbacks.onTriggerForceAiConvert)
            }
            .padding(.horizontal, 12)
            .frame(height: 40)
        }
    }

    @ViewBuilder
    private var scriptConverterPane: some View {
        if model.inspect.targetText.isEmpty {
            emptyStateView(
                icon: "textformat.abc",
                title: "暂无可转换简繁的文本",
                subtitle: "选中或输入任意中文后即可 0 ms 本地一键切换简繁字体",
                actionTitle: nil,
                action: {}
            )
        } else {
            let items: [(label: String, text: String)] = [
                ("简体中文", model.inspect.simplified),
                ("繁體中文", model.inspect.traditional),
            ]
            VStack(spacing: 10) {
                ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                    let focused = idx == model.focusedScriptIndex
                    Button {
                        callbacks.onApplyScriptVariant(item.text)
                    } label: {
                        HStack(alignment: .center, spacing: 10) {
                            Text(item.text)
                                .font(.system(size: 14.5))
                                .foregroundStyle(solidInk)
                                .multilineTextAlignment(.leading)
                                .lineLimit(3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Text(item.label)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(secondaryInk)
                                .padding(.horizontal, 9)
                                .padding(.vertical, 4)
                                .background(activePillBg)
                                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                                .fixedSize()
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 13)
                        .background(cardBg)
                        .overlay(
                            RoundedRectangle(cornerRadius: 11, style: .continuous)
                                .strokeBorder(focused ? solidInk : cardBorder, lineWidth: focused ? 1.5 : 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
                Spacer(minLength: 0)
            }
            .padding(12)
        }
    }

    @ViewBuilder
    private var memoryPane: some View {
        VStack(spacing: 0) {
            if !model.inspect.targetText.isEmpty {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("当前词条")
                            .font(.system(size: 11))
                            .foregroundStyle(secondaryInk)
                        Text(model.inspect.targetText)
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(solidInk)
                            .lineLimit(1)
                    }
                    Spacer()
                    Button {
                        callbacks.onAddMemory(model.inspect.targetText)
                    } label: {
                        Text("记住词条")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(solidInkText)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 6)
                            .background(solidInk)
                            .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)

                Rectangle()
                    .fill(hairline)
                    .frame(height: 1)
            }

            if model.inspect.memoryEntries.isEmpty {
                emptyStateView(
                    icon: "bookmark",
                    title: "还没有记忆词条",
                    subtitle: "点击「记住词条」将常用人名、术语写入 Hime 本地词库并立即提升词频",
                    actionTitle: nil,
                    action: {}
                )
            } else {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(spacing: 7) {
                        ForEach(model.inspect.memoryEntries, id: \.self) { phrase in
                            HStack(spacing: 8) {
                                Button {
                                    callbacks.onInsertMemory(phrase)
                                } label: {
                                    Text(phrase)
                                        .font(.system(size: 13.5))
                                        .foregroundStyle(solidInk)
                                        .lineLimit(1)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.plain)

                                Button {
                                    callbacks.onRemoveMemory(phrase)
                                } label: {
                                    Image(systemName: "xmark")
                                        .font(.system(size: 10.5, weight: .medium))
                                        .foregroundStyle(secondaryInk)
                                        .frame(width: 22, height: 22)
                                        .background(activePillBg)
                                        .clipShape(Circle())
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .background(cardBg)
                            .overlay(
                                RoundedRectangle(cornerRadius: 9, style: .continuous)
                                    .strokeBorder(cardBorder, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                        }
                    }
                    .padding(12)
                }
            }
        }
    }

    // MARK: Tab 2 — 润色

    @ViewBuilder
    private var polishRightPane: some View {
        switch model.polishSection {
        case .rewrite:
            polishRewritePane
        case .translate:
            polishTranslatePane
        }
    }

    @ViewBuilder
    private var polishRewritePane: some View {
        if model.polishLoading {
            loadingStateView(title: "正在生成 4 档润色方案…")
        } else if let err = model.polishError {
            emptyStateView(
                icon: "exclamationmark.triangle",
                title: err,
                subtitle: "可在 Hime 首选项 → 免切换 中检查 BYOK API 配置",
                actionTitle: "重试",
                action: callbacks.onRefreshPolish
            )
        } else if model.polishOptions.isEmpty {
            emptyStateView(
                icon: "wand.and.stars",
                title: "点击生成 4 档改写润色",
                subtitle: "仅改错字 · 去水精简 · 职场专业 · 委婉得体",
                actionTitle: "开始润色",
                action: callbacks.onRefreshPolish
            )
        } else {
            ScrollView(.vertical, showsIndicators: true) {
                VStack(spacing: 9) {
                    ForEach(Array(model.polishOptions.enumerated()), id: \.offset) { idx, opt in
                        let focused = idx == model.focusedPolishIndex
                        Button {
                            callbacks.onPickPolishOption(idx)
                        } label: {
                            HStack(alignment: .center, spacing: 10) {
                                Text(opt.text)
                                    .font(.system(size: 14))
                                    .foregroundStyle(solidInk)
                                    .multilineTextAlignment(.leading)
                                    .lineLimit(3)
                                    .frame(maxWidth: .infinity, alignment: .leading)

                                Text(opt.label)
                                    .font(.system(size: 11.5, weight: .medium))
                                    .foregroundStyle(secondaryInk)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(activePillBg)
                                    .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                                    .fixedSize()
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 12)
                            .background(cardBg)
                            .overlay(
                                RoundedRectangle(cornerRadius: 11, style: .continuous)
                                    .strokeBorder(focused ? solidInk : cardBorder, lineWidth: focused ? 1.5 : 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(12)
            }
        }
    }

    @ViewBuilder
    private var polishTranslatePane: some View {
        VStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(model.translateTargets) { target in
                        let selected = target.id == model.selectedTranslateLangId
                        Button {
                            callbacks.onSelectTranslateLang(target.id)
                        } label: {
                            Text(target.label)
                                .font(.system(size: 12.5, weight: selected ? .semibold : .regular))
                                .foregroundStyle(selected ? solidInkText : secondaryInk)
                                .padding(.horizontal, 10)
                                .frame(height: 26)
                                .background(selected ? solidInk : cardBg)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(selected ? Color.clear : cardBorder, lineWidth: 0.9)
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            }

            Rectangle()
                .fill(hairline)
                .frame(height: 1)

            if model.translateLoading {
                loadingStateView(title: "正在翻译…")
            } else if let err = model.translateError {
                emptyStateView(
                    icon: "exclamationmark.triangle",
                    title: err,
                    subtitle: "请确认已选中文本或存在可翻译内容",
                    actionTitle: "重试",
                    action: { callbacks.onSelectTranslateLang(model.selectedTranslateLangId) }
                )
            } else if let translated = model.translateResult, !translated.isEmpty {
                VStack(spacing: 10) {
                    Button {
                        callbacks.onApplyTranslation()
                    } label: {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack(spacing: 8) {
                                let langLabel = model.translateTargets
                                    .first(where: { $0.id == model.selectedTranslateLangId })?.label
                                    ?? model.selectedTranslateLangId
                                Text("\(langLabel) · 点击原地替换")
                                    .font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(solidInkText)
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 3)
                                    .background(solidInk)
                                    .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                                Spacer()
                                Button {
                                    callbacks.onSelectTranslateLang(model.selectedTranslateLangId)
                                } label: {
                                    Text("重译")
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(secondaryInk)
                                }
                                .buttonStyle(.plain)
                                Button {
                                    callbacks.onCopyText(translated)
                                } label: {
                                    Text(model.copiedToast ? "✓ 已复制" : "复制")
                                        .font(.system(size: 12, weight: .medium))
                                        .foregroundStyle(secondaryInk)
                                }
                                .buttonStyle(.plain)
                            }
                            Text(translated)
                                .font(.system(size: 14))
                                .foregroundStyle(solidInk)
                                .lineSpacing(3)
                                .multilineTextAlignment(.leading)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(14)
                        .background(cardBg)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(solidInk, lineWidth: 1.5)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    Spacer(minLength: 0)
                }
                .padding(12)
            } else {
                emptyStateView(
                    icon: "globe",
                    title: "选择目标语言立即翻译",
                    subtitle: "支持一键原地替换当前选区或草稿",
                    actionTitle: "开始翻译",
                    action: { callbacks.onSelectTranslateLang(model.selectedTranslateLangId) }
                )
            }
        }
    }

    // MARK: Tab 3 — 解释

    @ViewBuilder
    private var explainRightPane: some View {
        if model.explainLoading {
            loadingStateView(
                title: model.explainSection == .reply ? "正在构思建议回复…" : "正在分析解释…"
            )
        } else if let err = model.explainError {
            emptyStateView(
                icon: "exclamationmark.triangle",
                title: err,
                subtitle: model.explainSection == .clipboard
                    ? "请先复制一段文字到剪贴板"
                    : "可在 Hime 首选项 → 免切换 中检查 BYOK API 配置",
                actionTitle: "重试",
                action: { callbacks.onSelectExplainSection(model.explainSection) }
            )
        } else if model.explainSection == .reply {
            if model.replyOptions.isEmpty {
                emptyStateView(
                    icon: "arrowshape.turn.up.left",
                    title: "暂无建议回复",
                    subtitle: "选中对方消息或复制后即可一键生成 3 条自然回复",
                    actionTitle: "生成回复",
                    action: { callbacks.onSelectExplainSection(.reply) }
                )
            } else {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(spacing: 9) {
                        ForEach(Array(model.replyOptions.enumerated()), id: \.offset) { idx, reply in
                            let focused = idx == model.focusedReplyIndex
                            HStack(alignment: .center, spacing: 10) {
                                Button {
                                    callbacks.onInsertReply(reply)
                                } label: {
                                    Text(reply)
                                        .font(.system(size: 13.5))
                                        .foregroundStyle(solidInk)
                                        .multilineTextAlignment(.leading)
                                        .lineSpacing(2)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.plain)

                                Button {
                                    callbacks.onCopyText(reply)
                                } label: {
                                    Text("复制")
                                        .font(.system(size: 11.5, weight: .medium))
                                        .foregroundStyle(secondaryInk)
                                        .padding(.horizontal, 8)
                                        .padding(.vertical, 4)
                                        .background(activePillBg)
                                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                                }
                                .buttonStyle(.plain)
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 12)
                            .background(cardBg)
                            .overlay(
                                RoundedRectangle(cornerRadius: 11, style: .continuous)
                                    .strokeBorder(focused ? solidInk : cardBorder, lineWidth: focused ? 1.5 : 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                        }
                    }
                    .padding(12)
                }
            }
        } else if let text = model.explainText, !text.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .center) {
                    Text(model.explainSection == .clipboard ? "剪贴板" : "解释")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(solidInkText)
                        .padding(.horizontal, 9)
                        .padding(.vertical, 4)
                        .background(solidInk)
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))

                    Spacer()

                    Button {
                        callbacks.onCopyText(text)
                    } label: {
                        Text(model.copiedToast ? "✓ 已复制" : "复制")
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(secondaryInk)
                    }
                    .buttonStyle(.plain)
                }

                ScrollView(.vertical, showsIndicators: true) {
                    Text(text)
                        .font(.system(size: 13.5))
                        .foregroundStyle(solidInk)
                        .lineSpacing(4)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(cardBg)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(cardBorder, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .padding(12)
        } else {
            emptyStateView(
                icon: "text.bubble",
                title: "点击生成自然语言解释",
                subtitle: "支持解释当前内容、剪贴板文本或生成回复建议",
                actionTitle: "立即解释",
                action: { callbacks.onSelectExplainSection(model.explainSection) }
            )
        }
    }

    // MARK: Tab 4 — 标点

    @ViewBuilder
    private var punctuationRightPane: some View {
        let activeCat = model.punctuationCategories.first(where: { $0.id == model.selectedPunctCategoryId })
            ?? model.punctuationCategories.first
        let items = activeCat?.items ?? []
        let cols = Array(repeating: GridItem(.flexible(), spacing: 7), count: 7)

        VStack(spacing: 0) {
            ScrollView(.vertical, showsIndicators: true) {
                LazyVGrid(columns: cols, spacing: 7) {
                    ForEach(items, id: \.self) { sym in
                        Button {
                            callbacks.onInsertQuickText(sym)
                        } label: {
                            Text(sym)
                                .font(.system(size: 17))
                                .foregroundStyle(solidInk)
                                .frame(maxWidth: .infinity)
                                .frame(height: 44)
                                .background(cardBg)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                                        .strokeBorder(cardBorder, lineWidth: 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(12)
            }

            Rectangle()
                .fill(hairline)
                .frame(height: 1)

            HStack {
                Text("标点快打")
                    .font(.system(size: 12.5))
                    .foregroundStyle(secondaryInk)
                Spacer()
                HStack(spacing: 10) {
                    quickPunctHintButton(label: "\\\\", insert: "、")
                    quickPunctHintButton(label: "<<", insert: "《》")
                    quickPunctHintButton(label: "...", insert: "……")
                }
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(cardBg)
                .overlay(
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .strokeBorder(cardBorder, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
            }
            .padding(.horizontal, 14)
            .frame(height: 44)
        }
    }

    private func quickPunctHintButton(label: String, insert: String) -> some View {
        Button {
            callbacks.onInsertQuickText(insert)
        } label: {
            Text(label)
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                .foregroundStyle(secondaryInk)
        }
        .buttonStyle(.plain)
        .help("插入 \(insert)")
    }

    // MARK: Tab 5 — 表情

    @ViewBuilder
    private var emojiRightPane: some View {
        let activeCat = model.emojiCategories.first(where: { $0.id == model.selectedEmojiCategoryId })
            ?? model.emojiCategories.first
        let items = activeCat?.items ?? []
        let cols = Array(repeating: GridItem(.flexible(), spacing: 2), count: 8)

        VStack(spacing: 0) {
            ScrollView(.vertical, showsIndicators: true) {
                LazyVGrid(columns: cols, spacing: 6) {
                    ForEach(items, id: \.self) { emoji in
                        Button {
                            callbacks.onInsertQuickText(emoji)
                        } label: {
                            Text(emoji)
                                .font(.system(size: 23))
                                .lineLimit(1)
                                .minimumScaleFactor(0.8)
                                .frame(maxWidth: .infinity)
                                .frame(height: 40)
                                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 12)
            }

            Rectangle()
                .fill(hairline)
                .frame(height: 1)

            HStack {
                Text("更多系统表情")
                    .font(.system(size: 12.5))
                    .foregroundStyle(secondaryInk)
                Spacer()
                Button(action: callbacks.onOpenSystemEmoji) {
                    Text("^⌘Space")
                        .font(.system(size: 12, weight: .medium, design: .monospaced))
                        .foregroundStyle(secondaryInk)
                        .padding(.horizontal, 10)
                        .frame(height: 26)
                        .background(cardBg)
                        .overlay(
                            RoundedRectangle(cornerRadius: 7, style: .continuous)
                                .strokeBorder(cardBorder, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 14)
            .frame(height: 44)
        }
    }

    // MARK: - Bottom Tab Bar

    private var bottomTabBar: some View {
        HStack(spacing: 8) {
            Spacer(minLength: 4)

            HimeMarkIcon()
                .foregroundStyle(solidInk)
                .frame(width: 14, height: 14)
                .padding(.trailing, 2)

            Rectangle()
                .fill(hairline)
                .frame(width: 1, height: 16)

            bottomTabButton(.convert)
            bottomTabButton(.polish)
            bottomTabButton(.explain)

            Rectangle()
                .fill(hairline)
                .frame(width: 1, height: 16)

            bottomTabButton(.punctuation)
            bottomTabButton(.emoji)

            Spacer(minLength: 4)
        }
        .padding(.horizontal, 12)
    }

    private func bottomTabButton(_ tab: SwitchlessHubTab) -> some View {
        let isActive = model.activeTab == tab
        return Button {
            callbacks.onSelectTab(tab)
        } label: {
            VStack(spacing: 0) {
                HStack(spacing: 6) {
                    Text("\(tab.rawValue)")
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(isActive ? solidInk : secondaryInk)
                        .frame(width: 18, height: 18)
                        .background(cardBg)
                        .overlay(
                            RoundedRectangle(cornerRadius: 4.5, style: .continuous)
                                .strokeBorder(cardBorder, lineWidth: 0.9)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 4.5, style: .continuous))

                    Text(tab.title)
                        .font(.system(size: 13.5, weight: isActive ? .semibold : .medium))
                        .foregroundStyle(isActive ? solidInk : secondaryInk)
                        .lineLimit(1)
                        .fixedSize()
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(isActive ? activePillBg : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                Rectangle()
                    .fill(isActive ? solidInk : Color.clear)
                    .frame(width: 58, height: 2)
                    .padding(.top, 2)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // MARK: - Shared Helpers

    private func footerActionButton(
        title: String,
        primary: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 11.5, weight: primary ? .semibold : .medium))
                .foregroundStyle(primary ? solidInkText : solidInk)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(primary ? solidInk : cardBg)
                .overlay(
                    RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .strokeBorder(primary ? Color.clear : cardBorder, lineWidth: 0.9)
                )
                .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    private func loadingStateView(title: String) -> some View {
        VStack(spacing: 10) {
            ProgressView()
                .controlSize(.small)
            Text(title)
                .font(.system(size: 13))
                .foregroundStyle(secondaryInk)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func emptyStateView(
        icon: String,
        title: String,
        subtitle: String,
        actionTitle: String?,
        action: @escaping () -> Void
    ) -> some View {
        VStack(spacing: 8) {
            Image(systemName: icon)
                .font(.system(size: 22))
                .foregroundStyle(secondaryInk.opacity(0.65))
            Text(title)
                .font(.system(size: 13.5, weight: .semibold))
                .foregroundStyle(solidInk)
                .multilineTextAlignment(.center)
            Text(subtitle)
                .font(.system(size: 12))
                .foregroundStyle(secondaryInk)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 320)
            if let actionTitle {
                Button(action: action) {
                    Text(actionTitle)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(solidInkText)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 6)
                        .background(solidInk)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .padding(.top, 4)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
