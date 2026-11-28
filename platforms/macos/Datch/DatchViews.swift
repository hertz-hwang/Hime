// The 跟打 window. Everything here reads the snapshot returned by Rust; no
// view keeps typing state. Actions are requests, never local mutations of
// the target or the counters.

import AppKit
import SwiftUI

// MARK: - root

struct DatchRootView: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 0) {
            DatchSidebar(model: model, prefs: prefs)
                .frame(width: 254)
                .background(DatchTheme.sidebar(scheme))
            Rectangle()
                .fill(DatchTheme.hairline(scheme))
                .frame(width: 1)
            DatchMainView(model: model, prefs: prefs)
                .background(DatchTheme.main(scheme))
        }
        .frame(minWidth: 1080, minHeight: 720)
        .preferredColorScheme(prefs.darkMode ? .dark : .light)
        .sheet(item: $model.sheet) { sheet in
            switch sheet {
            case .manual:
                DatchManualSheet(model: model)
            case .continueArticle:
                DatchContinueSheet(model: model)
            }
        }
        .overlay(alignment: .topTrailing) {
            if let toast = model.toast {
                DatchToast(text: toast)
                    .padding(.top, 58)
                    .padding(.trailing, 18)
            }
        }
        .animation(.easeOut(duration: 0.18), value: model.toast)
        .onAppear { prefs.applyAppearance() }
    }
}

// MARK: - sidebar

struct DatchSidebar: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        ScrollView(.vertical, showsIndicators: false) {
            VStack(spacing: 12) {
                DatchSpeedCard(model: model)
                DatchHintsCard(model: model, prefs: prefs)
                DatchEquivCard(model: model)
                DatchTodayCard(model: model)
                DatchTogglesCard(prefs: prefs)
            }
            .padding(14)
        }
    }
}

struct DatchSpeedCard: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        let metrics = model.metrics
        DatchCard(padding: 15) {
            VStack(alignment: .leading, spacing: 9) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(DatchModel.two(metrics.speed))
                        .font(.system(size: 52, weight: .light, design: .rounded))
                        .monospacedDigit()
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                    Text("字/分")
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(.tertiary)
                    Spacer(minLength: 0)
                    Circle()
                        .fill(DatchTheme.statusColor(model.status))
                        .frame(width: 6, height: 6)
                        .opacity(model.status == "running" ? 1 : 0.55)
                }
                HStack(spacing: 0) {
                    DatchMiniMetric(label: "击键", value: DatchModel.two(metrics.keystroke))
                    DatchVerticalRule()
                    DatchMiniMetric(label: "码长", value: DatchModel.two(metrics.codeLength))
                    DatchVerticalRule()
                    DatchMiniMetric(label: "理想", value: metrics.idealLength.map(DatchModel.two) ?? "—")
                }
            }
        }
    }
}

struct DatchMiniMetric: View {
    let label: String
    let value: String

    var body: some View {
        VStack(spacing: 2) {
            Text(value)
                .font(.system(size: 13, weight: .medium, design: .rounded))
                .monospacedDigit()
                .foregroundStyle(.primary)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
            Text(label)
                .font(.system(size: 9.5))
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }
}

struct DatchVerticalRule: View {
    var body: some View {
        Rectangle()
            .fill(Color.primary.opacity(0.07))
            .frame(width: 1, height: 22)
    }
}

struct DatchHintsCard: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let snapshot = model.snapshot
        let hints = snapshot?.hints ?? []
        DatchCard(padding: 14) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 6) {
                    Text("编码提示")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Text(model.schemeName.isEmpty ? "无码表" : model.schemeName)
                        .font(.system(size: 9.5))
                        .foregroundStyle(.tertiary)
                        .lineLimit(1)
                }
                if !prefs.showHints {
                    HStack(spacing: 8) {
                        Text("已关闭")
                            .font(.system(size: 11))
                            .foregroundStyle(.tertiary)
                        Spacer(minLength: 0)
                        Button("开启") { prefs.showHints = true }
                            .buttonStyle(.borderless)
                            .font(.system(size: 11, weight: .medium))
                    }
                    .frame(height: 96, alignment: .center)
                } else if snapshot == nil || snapshot?.status == "empty" {
                    Text("载入文字后显示")
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                        .frame(maxWidth: .infinity, minHeight: 96, alignment: .center)
                } else if hints.isEmpty {
                    Text(emptyHintText(snapshot))
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                        .frame(maxWidth: .infinity, minHeight: 96, alignment: .center)
                } else {
                    VStack(spacing: 7) {
                        ForEach(hints) { hint in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 7) {
                                    Text(hint.text)
                                        .font(.system(size: 12.5, weight: .medium))
                                        .lineLimit(1)
                                    Spacer(minLength: 2)
                                    codeChip(hint.code, select: hint.select, primary: true)
                                }
                                if !hint.alternatives.isEmpty {
                                    // A scheme may spell the same word several
                                    // ways; the shortest one leads and the rest
                                    // follow underneath.
                                    HStack(spacing: 4) {
                                        Spacer(minLength: 0)
                                        ForEach(hint.alternatives) { option in
                                            codeChip(option.code, select: option.select, primary: false)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    .frame(minHeight: 96, alignment: .top)
                }
            }
        }
        .help(model.schemeDetail)
    }

    private func codeChip(_ code: String, select: Int, primary: Bool) -> some View {
        HStack(spacing: 3) {
            Text(code)
                .font(.system(size: primary ? 10 : 9, design: .monospaced))
                .foregroundStyle(Color.accentColor.opacity(primary ? 1 : 0.72))
            if select > 1 {
                Text("\(select)")
                    .font(.system(size: 7.5, weight: .bold, design: .rounded))
                    .foregroundStyle(primary ? Color.white : Color.accentColor)
                    .frame(width: primary ? 13 : 11, height: primary ? 13 : 11)
                    .background(
                        Circle().fill(primary ? Color.accentColor
                                             : Color.accentColor.opacity(0.16))
                    )
            }
        }
        .padding(.horizontal, 5)
        .padding(.vertical, 2)
        .background(
            Capsule().fill(Color.accentColor.opacity(primary ? 0.10 : 0.055))
        )
    }

    private func emptyHintText(_ snapshot: DatchSnapshot?) -> String {
        guard let snapshot else { return "载入文字后显示" }
        if !snapshot.hasCoded { return "本段直接键入，没有字词编码" }
        if snapshot.idealLength == nil { return "当前方案没有字词编码" }
        if snapshot.status == "finished" { return "本段已完成" }
        return "接下来的字没有编码"
    }
}

/// The big readout of 键均速度当量: the mean speed equivalent of the
/// consecutive key pairs of the current paragraph, computed by Rust from
/// every forwarded keystroke. Unitless, three decimals; the card keeps the
/// same big-number layout as the speed card.
struct DatchEquivCard: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        DatchCard(padding: 15) {
            VStack(alignment: .leading, spacing: 9) {
                HStack(spacing: 6) {
                    Text("键均速度当量")
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Text("本段")
                        .font(.system(size: 9.5))
                        .foregroundStyle(.tertiary)
                }
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(model.metrics.equivPerKey.map(DatchModel.three) ?? "—")
                        .font(.system(size: 52, weight: .light, design: .rounded))
                        .monospacedDigit()
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                    Spacer(minLength: 0)
                    Circle()
                        .fill(DatchTheme.statusColor(model.status))
                        .frame(width: 6, height: 6)
                        .opacity(model.status == "running" ? 1 : 0.55)
                }
                Text(model.metrics.equivPerKey == nil
                     ? "从本段第二个按键起统计"
                     : "本段连续键入键对的当量均值")
                    .font(.system(size: 9.5))
                    .foregroundStyle(.tertiary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
        }
        .help("按 data/equivalence.txt 的键对速度当量统计：本段连续按键中相邻键对当量的平均值，无单位。退格、空格等表外键会断开连续段，换段或重打后清零。")
    }
}

struct DatchTodayCard: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        let today = model.snapshot?.today ?? .zero
        DatchCard(padding: 14) {
            VStack(spacing: 7) {
                DatchStatRow(label: "今日对 / 错",
                             value: "\(DatchModel.grouped(Int64(today.correct))) / \(DatchModel.grouped(Int64(today.wrong)))")
                DatchStatRow(label: "总字", value: DatchModel.grouped(Int64(today.totalChars)))
                DatchStatRow(label: "天数", value: "\(today.days) 天 · 连续 \(today.streak)")
                DatchStatRow(label: "退格", value: "\(today.backspaces)")
                DatchStatRow(label: "回车", value: "\(today.enters)")
                DatchStatRow(label: "回改", value: "\(today.replaces)")
                DatchStatRow(label: "打词", value: "\(today.phrases)")
                DatchStatRow(label: "选重", value: "\(today.selective)")
                DatchStatRow(label: "均衡",
                             value: "\(today.left) / \(today.right)",
                             help: String(format: "左右手均衡度 %.0f%%", today.balance))
            }
        }
    }
}

struct DatchTogglesCard: View {
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        DatchCard(padding: 13) {
            VStack(alignment: .leading, spacing: 9) {
                row("编码提示", isOn: $prefs.showHints,
                    help: "在词下方显示编码，并在左侧列出接下来的词")
                row("忽略原文空格", isOn: $prefs.ignoreSpaces,
                    help: "载入文字时去掉空格，下次载文生效")
                row("半角标点转全角", isOn: $prefs.fullWidthPunctuation,
                    help: "把英文标点换成中文标点，下次载文生效")
                row("禁止读取剪贴板", isOn: $prefs.blockClipboard,
                    help: "关闭后，⌘V 与粘贴载文不会读取剪贴板")
                row("深色外观", isOn: $prefs.darkMode,
                    help: "强制使用深色界面")
            }
        }
    }

    /// One setting row: label flush left, switch flush right. `Toggle`'s own
    /// layout centers its switch against the whole width, which leaves the
    /// switches off the card's right edge; the label and a right-pinned
    /// switch are laid out explicitly instead.
    private func row(_ title: String, isOn: Binding<Bool>, help: String) -> some View {
        HStack(spacing: 8) {
            Text(title)
                .font(.system(size: 11.5))
                .foregroundStyle(.primary)
                .lineLimit(1)
            Spacer(minLength: 6)
            Toggle("", isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.mini)
                .tint(Color.accentColor)
        }
        .frame(maxWidth: .infinity)
        .help(help)
    }
}

// MARK: - main column

struct DatchMainView: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        VStack(spacing: 0) {
            DatchToolbar(model: model, prefs: prefs)
            VStack(spacing: 14) {
                // The article asks for exactly five lines and keeps that height
                // whatever the window does, so the record table below it is the
                // one that takes whatever the window leaves.
                DatchArticlePane(model: model, prefs: prefs)
                if model.snapshot?.isFinished == true {
                    DatchCompletionBanner(model: model)
                }
                DatchInputPane(model: model, prefs: prefs)
                    .frame(height: 150)
                DatchRecordsPane(model: model)
                    // Its floor is the header and two rows. A large 字号 makes
                    // the article taller, and a short window then gives up
                    // records, which scroll inside their own card.
                    .frame(minHeight: 64, maxHeight: .infinity)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
        }
    }
}

struct DatchToolbar: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 12) {
            DatchMetricsPill(model: model)
            Spacer(minLength: 8)
            HStack(spacing: 0) {
                DatchToolbarButton(title: "重打", symbol: "arrow.counterclockwise",
                                   disabled: model.isEmpty) {
                    model.retry()
                }
                .help("重打本段（F3）")
                DatchToolbarDivider()
                DatchToolbarButton(title: "样式", symbol: "paintbrush.pointed",
                                   active: model.showStyle) {
                    model.showStyle.toggle()
                }
                .popover(isPresented: $model.showStyle, arrowEdge: .bottom) {
                    DatchStylePopover(model: model, prefs: prefs)
                }
                .help("文章字体、字号与行距")
                DatchToolbarDivider()
                DatchToolbarButton(title: "继续发文", symbol: "clock.arrow.circlepath") {
                    model.openContinue()
                }
                .help("打开之前保存的文章")
                DatchToolbarDivider()
                DatchToolbarButton(title: "分享", symbol: "square.and.arrow.up",
                                   disabled: model.isEmpty) {
                    model.shareArticle()
                }
                .help("把当前文章复制到剪贴板")
            }
            .padding(3)
            .background(RoundedRectangle(cornerRadius: 9, style: .continuous)
                .fill(Color.primary.opacity(0.045)))
            DatchStatusMenu(model: model, prefs: prefs)
        }
        .padding(.horizontal, 18)
        .frame(height: 52)
        .background(DatchTheme.main(scheme))
        .overlay(alignment: .bottom) {
            Rectangle().fill(DatchTheme.hairline(scheme)).frame(height: 1)
        }
    }
}

struct DatchMetricsPill: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        let metrics = model.metrics
        HStack(spacing: 0) {
            DatchInlineMetric(label: "速度", value: DatchModel.two(metrics.speed))
            DatchSmallRule()
            DatchInlineMetric(label: "击键", value: DatchModel.two(metrics.keystroke))
            DatchSmallRule()
            DatchInlineMetric(label: "码长", value: DatchModel.two(metrics.codeLength))
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 4)
        .background(RoundedRectangle(cornerRadius: 8, style: .continuous)
            .fill(Color.primary.opacity(0.045)))
    }
}

struct DatchInlineMetric: View {
    let label: String
    let value: String

    var body: some View {
        HStack(spacing: 4) {
            Text(label)
                .font(.system(size: 10))
                .foregroundStyle(.secondary)
            Text(value)
                .font(.system(size: 11.5, weight: .medium, design: .rounded))
                .monospacedDigit()
                .foregroundStyle(.primary)
        }
        .padding(.horizontal, 8)
    }
}

struct DatchSmallRule: View {
    var body: some View {
        Rectangle()
            .fill(Color.primary.opacity(0.08))
            .frame(width: 1, height: 12)
    }
}

struct DatchToolbarDivider: View {
    var body: some View {
        Rectangle()
            .fill(Color.primary.opacity(0.07))
            .frame(width: 1, height: 14)
            .padding(.horizontal, 1)
    }
}

struct DatchToolbarButton: View {
    let title: String
    let symbol: String
    var disabled = false
    var active = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: symbol)
                    .font(.system(size: 10.5, weight: .semibold))
                Text(title)
                    .font(.system(size: 11.5, weight: .medium))
            }
            .foregroundStyle(active ? Color.accentColor
                             : disabled ? Color.secondary.opacity(0.45) : Color.secondary)
            .padding(.horizontal, 9)
            .frame(height: 24)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
    }
}

struct DatchStatusMenu: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        Button {
            model.showStatusMenu.toggle()
        } label: {
            HStack(spacing: 6) {
                Circle()
                    .fill(Color.white.opacity(0.92))
                    .frame(width: 5, height: 5)
                Text(DatchTheme.statusLabel(model.status))
                    .font(.system(size: 11.5, weight: .semibold))
                Image(systemName: "chevron.down")
                    .font(.system(size: 7.5, weight: .bold))
                    .opacity(0.9)
            }
            .foregroundStyle(.white)
            .padding(.horizontal, 13)
            .frame(height: 28)
            .background(Capsule().fill(DatchTheme.statusColor(model.status)))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help("载文、分段与练习菜单")
        .popover(isPresented: $model.showStatusMenu, arrowEdge: .bottom) {
            DatchStatusPopover(model: model, prefs: prefs)
        }
    }
}

struct DatchStatusPopover: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        let snapshot = model.snapshot
        VStack(alignment: .leading, spacing: 2) {
            item("粘贴 - 从剪贴板载文", shortcut: "⌘V") {
                model.loadClipboard()
            }
            .disabled(prefs.blockClipboard)
            item("手动载文…", shortcut: "⌘O") {
                model.openManual()
            }
            item("从文件导入…") {
                model.importFile()
            }
            rule
            item("重打", shortcut: "F3", disabled: model.isEmpty) {
                model.retry()
            }
            item("乱序本段", shortcut: "⌃L", disabled: model.isEmpty) {
                model.shuffle()
            }
            item("上一段", shortcut: "⌃U", disabled: (snapshot?.index ?? 0) == 0) {
                model.previousParagraph()
            }
            item("下一段", shortcut: "⌃P", disabled: snapshot == nil || (snapshot!.index + 1 >= snapshot!.count)) {
                model.nextParagraph()
            }
            rule
            Text("选段练习")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(.tertiary)
                .padding(.horizontal, 9)
                .padding(.top, 3)
            item("开篇 500 字 · 10 字乱序", disabled: snapshot == nil) { model.drill("front") }
            item("中段 500 字 · 10 字乱序", disabled: snapshot == nil) { model.drill("middle") }
            item("篇末 500 字 · 10 字乱序", disabled: snapshot == nil) { model.drill("end") }
            rule
            Text("字母与数字")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(.tertiary)
                .padding(.horizontal, 9)
                .padding(.top, 3)
            item("字母 · 50 字") { model.drill("letters") }
            item("大小写字母 · 50 字") { model.drill("letters_mixed") }
            item("数字 · 50 字") { model.drill("digits") }
            item("字母数字 · 50 字") { model.drill("alnum") }
            if model.status == "running" || model.status == "paused" {
                rule
                item(model.status == "running" ? "暂停计时" : "继续计时") {
                    model.togglePause()
                }
            }
        }
        .padding(7)
        .frame(width: 250)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private var rule: some View {
        Rectangle()
            .fill(Color.primary.opacity(0.07))
            .frame(height: 1)
            .padding(.vertical, 4)
            .padding(.horizontal, 6)
    }

    private func item(_ title: String, shortcut: String = "",
                      disabled: Bool = false,
                      action: @escaping () -> Void) -> some View {
        Button {
            guard !disabled else { return }
            model.showStatusMenu = false
            action()
        } label: {
            HStack(spacing: 8) {
                Text(title)
                    .font(.system(size: 12))
                    .foregroundStyle(disabled ? Color.secondary.opacity(0.45) : Color.primary)
                Spacer(minLength: 12)
                if !shortcut.isEmpty {
                    Text(shortcut)
                        .font(.system(size: 10, weight: .medium, design: .rounded))
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(.horizontal, 9)
            .frame(height: 25)
            .contentShape(Rectangle())
        }
        .buttonStyle(DatchMenuRowStyle())
        .disabled(disabled)
    }
}

struct DatchMenuRowStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(configuration.isPressed ? Color.accentColor.opacity(0.14) : Color.clear)
            )
    }
}

// MARK: - article

struct DatchArticlePane: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        DatchCard(padding: 18) {
            VStack(spacing: 9) {
                if let snapshot = model.snapshot, snapshot.status != "empty" {
                    article(snapshot)
                } else {
                    DatchEmptyArticle(model: model)
                        .frame(height: DatchArticleMetrics.viewportHeight(prefs))
                }
            }
        }
    }

    @ViewBuilder
    private func article(_ snapshot: DatchSnapshot) -> some View {
        HStack(spacing: 8) {
            Text(snapshot.title.isEmpty ? "自由练习" : snapshot.title)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.secondary)
                .lineLimit(1)
            Spacer(minLength: 8)
            Text("第 \(snapshot.identity) / \(snapshot.count) 段")
                .font(.system(size: 10.5))
                .foregroundStyle(.tertiary)
        }

        let chips = DatchArticlePane.makeChips(snapshot)
        let kinds = DatchArticlePane.makeKinds(snapshot)
        let chars = Array(snapshot.text)

        GeometryReader { proxy in
            DatchArticleViewport(snapshot: snapshot, chips: chips, chars: chars,
                                 kinds: kinds, prefs: prefs, width: proxy.size.width)
        }
        .frame(height: DatchArticleMetrics.viewportHeight(prefs))
        // A new paragraph is a new article: the text starts at the top again,
        // with no glide from wherever the previous paragraph had scrolled to.
        .id(snapshot.generation)

        Divider().opacity(0.5)
        HStack(spacing: 8) {
            Text("第 \(snapshot.markerParagraph ?? "\(snapshot.identity)") 段")
                .font(.system(size: 10.5))
                .foregroundStyle(.secondary)
            Spacer()
            if snapshot.truncated {
                Text("长文已截取")
                    .font(.system(size: 10))
                    .foregroundStyle(.tertiary)
            }
            Text("共 \(DatchModel.grouped(Int64(snapshot.chars))) 字")
                .font(.system(size: 10.5))
                .foregroundStyle(.secondary)
        }
    }

    static func makeChips(_ snapshot: DatchSnapshot) -> [DatchChip] {
        let count = snapshot.text.count
        guard count > 0 else { return [] }
        if snapshot.segments.isEmpty {
            return directRuns(Array(snapshot.text), from: 0)
        }
        var chips: [DatchChip] = []
        let chars = Array(snapshot.text)
        var directStart = 0
        for segment in snapshot.segments {
            let start = max(0, min(segment.start, count))
            let end = max(start, min(segment.end, count))
            guard end > start else { continue }
            if segment.code.isEmpty {
                if directStart < start {
                    chips.append(contentsOf: directRuns(chars, from: directStart, to: start))
                }
                chips.append(contentsOf: directRuns(chars, from: start, to: end))
                directStart = end
            } else {
                if directStart < start {
                    chips.append(contentsOf: directRuns(chars, from: directStart, to: start))
                }
                directStart = end
                chips.append(DatchChip(start: start, end: end,
                                       code: segment.code, select: segment.select))
            }
        }
        if directStart < count {
            chips.append(contentsOf: directRuns(chars, from: directStart))
        }
        if chips.isEmpty {
            return (0..<count).map { DatchChip(start: $0, end: $0 + 1, code: "", select: 0) }
        }
        return chips
    }

    /// Group a stretch of directly typed characters into runs; a wide
    /// character or a boundary between word-like and symbol runs starts a
    /// new chip so the text flow stays readable.
    static func directRuns(_ chars: [Character], from start: Int, to end: Int? = nil) -> [DatchChip] {
        let upper = min(end ?? chars.count, chars.count)
        guard start < upper else { return [] }
        var chips: [DatchChip] = []
        var runStart = start
        for index in (start + 1)..<upper {
            let previous = chars[index - 1]
            let current = chars[index]
            // A space stands alone so the flow can break the line there; the
            // other boundaries keep letters, digits and symbols in one run.
            let split = previous.isWhitespace || current.isWhitespace
            if split {
                chips.append(DatchChip(start: runStart, end: index, code: "", select: 0))
                runStart = index
            }
        }
        chips.append(DatchChip(start: runStart, end: upper, code: "", select: 0))
        return chips
    }

    static func makeKinds(_ snapshot: DatchSnapshot) -> [String] {
        var kinds = Array(repeating: "pending", count: snapshot.text.count)
        for mark in snapshot.marks {
            let start = max(0, mark.start)
            let end = min(kinds.count, mark.end)
            guard start < end else { continue }
            for index in start..<end { kinds[index] = mark.kind }
        }
        return kinds
    }
}

/// Line geometry of the article. The article area is always exactly
/// [`visibleLines`] lines tall and the viewport moves the text by whole lines,
/// so every number has to come from the fonts the chips are drawn with:
/// `NSLayoutManager`'s line height and CoreText's advance widths are what
/// SwiftUI reports for a single-line `Text` in those fonts, which lets the
/// lines be measured here instead of left to a wrapping `Layout`. The line
/// breaks then say which characters a line carries, and the scroll position
/// depends on exactly that.
enum DatchArticleMetrics {
    /// Lines the article area shows. The area keeps this height whatever the
    /// article, the window or the typing does.
    static let visibleLines = 5
    /// Air a chip leaves around its text row.
    static let textPadding: CGFloat = 3
    /// Air between a code row and the next line's text. A word reserves it
    /// whether or not the row is drawn, so the switch cannot shift the pitch.
    static let codeGap: CGFloat = 12
    /// A line may only reach this far inside the area's edge, so a difference
    /// between measuring and drawing can never clip the last glyph.
    static let edgeGuard: CGFloat = 1

    static func codeHeight(_ prefs: DatchPrefs) -> CGFloat {
        max(10, prefs.fontSize * 0.42)
    }

    /// Height of one row of article text.
    static func textHeight(_ prefs: DatchPrefs) -> CGFloat {
        NSLayoutManager().defaultLineHeight(for: prefs.nsArticleFont)
    }

    /// Height of one line: text row, code row and the air that belongs to them.
    static func rowHeight(_ prefs: DatchPrefs) -> CGFloat {
        2 * textPadding + textHeight(prefs) + codeHeight(prefs) + codeGap
    }

    /// Distance between the text rows of two consecutive lines.
    static func pitch(_ prefs: DatchPrefs) -> CGFloat {
        rowHeight(prefs) + prefs.lineSpacing
    }

    static func viewportHeight(_ prefs: DatchPrefs) -> CGFloat {
        CGFloat(visibleLines) * rowHeight(prefs)
            + CGFloat(visibleLines - 1) * prefs.lineSpacing
    }

    static func contentHeight(_ lines: [DatchArticleLine], _ prefs: DatchPrefs) -> CGFloat {
        guard !lines.isEmpty else { return 0 }
        return CGFloat(lines.count) * rowHeight(prefs)
            + CGFloat(lines.count - 1) * prefs.lineSpacing
    }

    /// Width a single line of `string` takes in `font`.
    static func width(_ string: String, _ font: NSFont) -> CGFloat {
        ceil(NSAttributedString(string: string, attributes: [.font: font]).size().width)
    }

    /// Break the chips into lines no wider than the area. A chip holds a word
    /// and its code, so it never splits across a line.
    static func wrap(chips: [DatchChip], chars: [Character], prefs: DatchPrefs,
                     width: CGFloat) -> [DatchArticleLine] {
        var lines: [DatchArticleLine] = []
        var row: [DatchChip] = []
        var x: CGFloat = 0
        for chip in chips {
            let chipWidth = chip.drawnWidth(chars, prefs)
            if !row.isEmpty, x + chipWidth > width - edgeGuard {
                lines.append(DatchArticleLine(chips: row))
                row = []
                x = 0
            }
            row.append(chip)
            x += chipWidth
        }
        if !row.isEmpty { lines.append(DatchArticleLine(chips: row)) }
        return lines
    }

    /// How far the top of the article text sits above the top of the area.
    ///
    /// The line being typed holds its place until its middle character is
    /// reached — that character is the line's ruler, and the line sits in the
    /// vertical centre of the area at it. From there the text climbs one whole
    /// line as the rest of the line is typed, so it glides on without a jump
    /// and the next line arrives at the centre already. The first lines and the
    /// last ones cannot travel that far, so the position stays inside the text.
    static func scroll(focus: Int, lines: [DatchArticleLine], prefs: DatchPrefs) -> CGFloat {
        guard let index = lines.firstIndex(where: { focus < $0.end }) ?? lines.indices.last
        else { return 0 }
        let line = lines[index]
        let centre = CGFloat(index) * pitch(prefs) + textPadding + textHeight(prefs) / 2
        let glide = min(1, max(0, CGFloat(focus - line.mid)) / CGFloat(line.end - line.mid))
        let target = centre + glide * pitch(prefs) - viewportHeight(prefs) / 2
        let last = contentHeight(lines, prefs) - viewportHeight(prefs)
        return min(max(0, target), max(0, last))
    }
}

/// One wrapped line of the article: the chips it draws, which stands for the
/// characters it carries.
struct DatchArticleLine: Identifiable {
    let chips: [DatchChip]

    var id: Int { chips.first?.start ?? 0 }
    var start: Int { chips.first?.start ?? 0 }
    /// One past the last character of the line.
    var end: Int { chips.last?.end ?? 0 }
    /// The middle character of the line: the ruler `DatchArticleMetrics.scroll`
    /// centres the line on.
    var mid: Int { (start + end - 1) / 2 }
}

/// The article area itself: a fixed window onto the text, which moves up
/// smoothly as the typing passes each line's middle character.
struct DatchArticleViewport: View {
    let snapshot: DatchSnapshot
    let chips: [DatchChip]
    let chars: [Character]
    let kinds: [String]
    @ObservedObject var prefs: DatchPrefs
    let width: CGFloat

    var body: some View {
        let lines = DatchArticleMetrics.wrap(chips: chips, chars: chars,
                                             prefs: prefs, width: width)
        let scroll = DatchArticleMetrics.scroll(focus: snapshot.focus, lines: lines, prefs: prefs)
        // The clear base is the area itself and keeps the size the shell offers;
        // the text is placed inside it as an overlay, so a column taller than
        // the area starts at its top. A frame around the column would centre
        // the overflow instead, and the whole article would sit too low.
        Color.clear
            .overlay(alignment: .topLeading) {
                column(lines)
                    .fixedSize(horizontal: false, vertical: true)
                    .offset(y: -scroll)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .clipped()
            .animation(.easeOut(duration: 0.18), value: scroll)
    }

    private func column(_ lines: [DatchArticleLine]) -> some View {
        VStack(alignment: .leading, spacing: prefs.lineSpacing) {
            ForEach(lines) { line in
                HStack(spacing: 0) {
                    ForEach(line.chips) { chip in
                        DatchArticleChip(chip: chip, chars: chars, kinds: kinds,
                                         focus: snapshot.focus, showHints: prefs.showHints,
                                         prefs: prefs)
                    }
                }
            }
        }
    }
}

struct DatchChip: Identifiable {
    var start: Int
    var end: Int
    let code: String
    let select: Int
    var id: Int { start }

    /// One key that emits the punctuation of this chip: a mark the table
    /// spells (`！` on `a`) or one typed with its plain key (`.`, `,`).
    /// Ideographs keep the plain code text even when a short code exists,
    /// because a keycap there would read as a stray box in the sentence.
    var isSingleKey: Bool {
        end > start && code.count == 1
    }

    /// Whether every character is punctuation or a symbol, i.e. the run a
    /// keycap reads well under.
    func isSymbolRun(_ chars: [Character]) -> Bool {
        let upper = min(end, chars.count)
        guard start < upper else { return false }
        return !(start..<upper).contains { chars[$0].isLetter || chars[$0].isNumber }
    }

    /// Width the chip draws: the wider of its text row and its code row, plus
    /// the padding on either side. Measured with the fonts `DatchArticleChip`
    /// draws with, so `DatchArticleMetrics.wrap` breaks lines where they break.
    func drawnWidth(_ chars: [Character], _ prefs: DatchPrefs) -> CGFloat {
        let upper = min(end, chars.count)
        guard start < upper else { return 0 }
        var width = DatchArticleMetrics.width(String(chars[start..<upper]), prefs.nsArticleFont)
        if prefs.showHints {
            width = max(width, codeWidth(chars, prefs))
        }
        return width + 2
    }

    /// Width of the code row drawn under the text: the code or keycap, and the
    /// candidate badge when the word is not the first candidate.
    private func codeWidth(_ chars: [Character], _ prefs: DatchPrefs) -> CGFloat {
        let height = DatchArticleMetrics.codeHeight(prefs)
        var width: CGFloat
        if isSingleKey && isSymbolRun(chars) {
            width = max(DatchArticleMetrics.width(code, prefs.nsKeycapFont) + 6, height * 0.95)
        } else {
            width = DatchArticleMetrics.width(code, prefs.nsCodeFont)
        }
        if select > 1 { width += 2 + 11 }
        return width
    }
}

struct DatchArticleChip: View {
    let chip: DatchChip
    let chars: [Character]
    let kinds: [String]
    let focus: Int
    let showHints: Bool
    @ObservedObject var prefs: DatchPrefs

    private var focused: Bool { focus >= chip.start && focus < chip.end }
    private var codeHeight: CGFloat { DatchArticleMetrics.codeHeight(prefs) }

    var body: some View {
        VStack(spacing: 0) {
            text
                .font(prefs.articleFont)
                .fixedSize(horizontal: true, vertical: false)
            // Every word owns its code row and its air whether or not the row
            // is drawn, so a word keeps one height and the 编码提示 switch
            // never moves the text. The row never asks for width: the chip is
            // as wide as its text unless a code is drawn under it, which is
            // what `drawnWidth` measures.
            Group {
                if showHints {
                    code
                } else {
                    Color.clear.frame(width: 0, height: 0)
                }
            }
            .frame(height: codeHeight, alignment: .center)
            .fixedSize()
            .padding(.bottom, DatchArticleMetrics.codeGap)
        }
        .padding(.horizontal, 1)
        .padding(.vertical, DatchArticleMetrics.textPadding)
        .background(
            RoundedRectangle(cornerRadius: 5, style: .continuous)
                .fill(focused ? Color.accentColor.opacity(0.10) : Color.clear)
        )
    }

    @ViewBuilder
    private var code: some View {
        if chip.code.isEmpty {
            Color.clear.frame(width: 0, height: 0)
        } else {
            HStack(spacing: 2) {
                if chip.isSingleKey && chip.isSymbolRun(chars) {
                    // A punctuation mark typed with one key reads
                    // as a lone dot otherwise; a small cap makes
                    // it obvious that this is a key press.
                    Text(chip.code)
                        .font(Font(prefs.nsKeycapFont))
                        .foregroundStyle(Color.accentColor.opacity(0.90))
                        .padding(.horizontal, 3)
                        .frame(minWidth: codeHeight * 0.95, minHeight: codeHeight * 0.82)
                        .background(
                            RoundedRectangle(cornerRadius: 3, style: .continuous)
                                .fill(Color.accentColor.opacity(0.12))
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 3, style: .continuous)
                                .strokeBorder(Color.accentColor.opacity(0.18), lineWidth: 0.6)
                        )
                } else {
                    Text(chip.code)
                        .font(prefs.codeFont)
                        .foregroundStyle(Color.accentColor.opacity(0.78))
                }
                if chip.select > 1 {
                    Text("\(chip.select)")
                        .font(.system(size: 7.5, weight: .bold, design: .rounded))
                        .foregroundStyle(.white)
                        .frame(width: 11, height: 11)
                        .background(Circle().fill(Color.accentColor.opacity(0.85)))
                }
            }
        }
    }

    private var text: Text {
        var result = Text("")
        let upper = min(chip.end, chars.count)
        guard chip.start < upper else { return result }
        for index in chip.start..<upper {
            let kind = index < kinds.count ? kinds[index] : "pending"
            result = result + Text(String(chars[index])).foregroundColor(color(for: kind))
        }
        return result
    }

    private func color(for kind: String) -> Color {
        switch kind {
        case "correct": return .primary
        case "wrong": return Color(nsColor: .systemRed)
        case "current": return Color.accentColor
        default: return Color.primary.opacity(0.58)
        }
    }
}

struct DatchEmptyArticle: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        VStack(spacing: 14) {
            ZStack {
                Circle().fill(Color.accentColor.opacity(0.10)).frame(width: 52, height: 52)
                Image(systemName: "text.alignleft")
                    .font(.system(size: 21, weight: .light))
                    .foregroundStyle(Color.accentColor)
            }
            Text("把一段文字放在眼前")
                .font(.system(size: 17, weight: .semibold))
            Text("从剪贴板、文件或手动输入载入文章，然后照着它敲一遍。")
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            HStack(spacing: 10) {
                Button("读取剪贴板") { model.loadClipboard() }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                Button("手动载文…") { model.openManual() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }
            Text("⌘V 载文 · F3 重打 · ⌃U / ⌃P 换段 · ⌃L 乱序")
                .font(.system(size: 10))
                .foregroundStyle(.tertiary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

// MARK: - input

struct DatchInputPane: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        let snapshot = model.snapshot
        let chars = snapshot?.chars ?? 0
        let typed = snapshot?.metrics.typed ?? 0
        let ratio = chars > 0 ? min(1, Double(typed) / Double(chars)) : 0
        DatchCard(padding: 13) {
            VStack(spacing: 8) {
                ZStack(alignment: .topLeading) {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Color.primary.opacity(0.035))
                    DatchTextEditor(model: model, prefs: prefs)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                    if (snapshot?.input ?? "").isEmpty,
                       snapshot?.status == "ready" || snapshot?.status == "empty" {
                        Text(placeholder(snapshot))
                            .font(.system(size: 16))
                            .foregroundStyle(.tertiary)
                            .padding(.leading, 14)
                            .padding(.top, 12)
                            .allowsHitTesting(false)
                    }
                }
                .frame(height: 88)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(model.typingFocused
                                      ? Color.accentColor.opacity(0.48)
                                      : Color.primary.opacity(0.06),
                                      lineWidth: 1.2)
                )
                HStack(spacing: 10) {
                    Circle()
                        .fill(DatchTheme.statusColor(model.status))
                        .frame(width: 5, height: 5)
                    Text(footer(snapshot))
                        .font(.system(size: 10.5))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 6)
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.primary.opacity(0.08))
                            .frame(width: 78, height: 3)
                        Capsule().fill(Color.accentColor)
                            .frame(width: 78 * ratio, height: 3)
                    }
                    Text("\(typed) / \(chars)")
                        .font(.system(size: 10.5, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private func placeholder(_ snapshot: DatchSnapshot?) -> String {
        if snapshot == nil || snapshot?.status == "empty" {
            return "载入文字后，在这里开始跟打"
        }
        if snapshot?.isFinished == true {
            return "本段已完成"
        }
        return "照着上方的文字输入…"
    }

    private func footer(_ snapshot: DatchSnapshot?) -> String {
        guard let snapshot else { return "等待文章" }
        switch snapshot.status {
        case "ready": return "从第一个字开始 · Esc 暂停"
        case "running": return "Esc 暂停计时"
        case "paused": return "已暂停 · 按任意键或回车继续"
        case "finished":
            return snapshot.index + 1 >= snapshot.count
                ? "本段完成 · 已是最后一段"
                : "本段完成 · 回车进入下一段"
        default: return "先在菜单里载入一段文字"
        }
    }
}

struct DatchCompletionBanner: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        let snapshot = model.snapshot
        let last = snapshot.map { $0.index + 1 >= $0.count } ?? true
        HStack(spacing: 12) {
            ZStack {
                Circle().fill(DatchTheme.statusColor("finished").opacity(0.14))
                    .frame(width: 30, height: 30)
                Image(systemName: "checkmark")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(DatchTheme.statusColor("finished"))
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("第 \(snapshot?.identity ?? 0) 段完成")
                    .font(.system(size: 12.5, weight: .semibold))
                Text("速度 \(DatchModel.two(model.metrics.speed)) 字/分 · 键准 \(DatchModel.two(model.metrics.accuracy))% · 回改 \(snapshot?.session.replaces ?? 0) · 错字 \(snapshot?.wrongTotal ?? 0)")
                    .font(.system(size: 10.5))
                    .foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            Button("重打") { model.retry() }
                .buttonStyle(.bordered)
                .controlSize(.small)
            Button(last ? "已是最后一段" : "下一段") { model.nextParagraph() }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .disabled(last)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous)
            .fill(DatchTheme.statusColor("finished").opacity(0.075)))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
            .strokeBorder(DatchTheme.statusColor("finished").opacity(0.15), lineWidth: 1))
    }
}

// MARK: - records

struct DatchPagerButton: View {
    let symbol: String
    let disabled: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 9, weight: .bold))
                .foregroundStyle(disabled ? Color.secondary.opacity(0.35) : Color.secondary)
                .frame(width: 18, height: 18)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(disabled)
    }
}

struct DatchRecordsPane: View {
    @ObservedObject var model: DatchModel
    @Environment(\.colorScheme) private var scheme

    private let columns = ["段号", "速度", "击键", "码长", "字数", "回改", "错字", "用时(s)", "键数", "键准%"]

    var body: some View {
        DatchCard(padding: 14) {
            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    Text("练习记录")
                        .font(.system(size: 12.5, weight: .semibold))
                    Text("\(model.recordsTotal)")
                        .font(.system(size: 10, weight: .medium, design: .rounded))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Capsule().fill(Color.primary.opacity(0.06)))
                    Spacer()
                    DatchPagerButton(symbol: "chevron.left",
                                     disabled: model.recordsOffset == 0) {
                        model.pageRecords(-1)
                    }
                    Text("\(model.page) / \(model.pageCount)")
                        .font(.system(size: 10, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                    DatchPagerButton(symbol: "chevron.right",
                                     disabled: model.page >= model.pageCount) {
                        model.pageRecords(1)
                    }
                }

                headerRow

                if model.records.isEmpty {
                    VStack(spacing: 5) {
                        Image(systemName: "chart.bar.xaxis")
                            .font(.system(size: 17, weight: .light))
                            .foregroundStyle(.tertiary)
                        Text("暂无记录")
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(.secondary)
                        Text("完成的段落会保存在这里")
                            .font(.system(size: 10))
                            .foregroundStyle(.tertiary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ScrollView(.vertical, showsIndicators: false) {
                        LazyVStack(spacing: 0) {
                            ForEach(model.records) { record in
                                recordRow(record)
                                if record.id != model.records.last?.id {
                                    Rectangle().fill(DatchTheme.hairline(scheme)).frame(height: 1)
                                }
                            }
                            Color.clear.frame(height: 6)
                        }
                    }
                }
            }
        }
    }

    private var headerRow: some View {
        HStack(spacing: 0) {
            ForEach(Array(columns.enumerated()), id: \.offset) { index, title in
                Text(title)
                    .font(.system(size: 10, weight: .medium))
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: index == 0 ? nil : .infinity)
                    .frame(width: index == 0 ? 46 : nil)
            }
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 8)
        .background(RoundedRectangle(cornerRadius: 6, style: .continuous)
            .fill(Color.primary.opacity(0.035)))
    }

    private func recordRow(_ record: DatchRecord) -> some View {
        HStack(spacing: 0) {
            value("\(record.identity)", width: 46)
            value(DatchModel.two(record.speed))
            value(DatchModel.two(record.keystroke))
            value(DatchModel.two(record.codeLength))
            value("\(record.chars)")
            value("\(record.replaces)")
            value("\(record.errors)")
            value(String(format: "%.1f", Double(record.usedMs) / 1000))
            value("\(record.keys)")
            value(String(format: "%.1f", record.accuracy))
        }
        .padding(.vertical, 3)
        .padding(.horizontal, 8)
        .contentShape(Rectangle())
        .help("\(record.title) · 第 \(record.identity) 段")
        .contextMenu {
            Button("删除这条记录", role: .destructive) {
                model.deleteRecord(record.id)
            }
        }
    }

    private func value(_ text: String, width: CGFloat? = nil) -> some View {
        Text(text)
            .font(.system(size: 10.5, design: .rounded))
            .monospacedDigit()
            .foregroundStyle(.primary.opacity(0.86))
            .lineLimit(1)
            .frame(maxWidth: width == nil ? .infinity : nil)
            .frame(width: width)
    }
}

// MARK: - style popover

struct DatchStylePopover: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            Text("文章样式")
                .font(.system(size: 13, weight: .semibold))
            Picker("字体", selection: $prefs.fontName) {
                Text("楷体").tag("Kaiti SC")
                Text("宋体").tag("Songti SC")
                Text("苹方").tag("PingFang SC")
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            VStack(spacing: 5) {
                HStack {
                    Text("字号").font(.system(size: 11)).foregroundStyle(.secondary)
                    Spacer()
                    Text("\(Int(prefs.fontSize))")
                        .font(.system(size: 11, weight: .medium, design: .rounded))
                        .monospacedDigit()
                }
                Slider(value: $prefs.fontSize, in: 18...40, step: 1)
            }

            VStack(spacing: 5) {
                HStack {
                    Text("行距").font(.system(size: 11)).foregroundStyle(.secondary)
                    Spacer()
                    Text("\(Int(prefs.lineSpacing))")
                        .font(.system(size: 11, weight: .medium, design: .rounded))
                        .monospacedDigit()
                }
                Slider(value: $prefs.lineSpacing, in: 2...22, step: 1)
            }

            Divider()
            Toggle("编码提示", isOn: $prefs.showHints)
                .toggleStyle(.switch)
                .controlSize(.mini)
                .font(.system(size: 11.5))
            Toggle("完成后复制成绩", isOn: $prefs.autoCopy)
                .toggleStyle(.switch)
                .controlSize(.mini)
                .font(.system(size: 11.5))

            Divider()
            Text(model.dictionaryEntries.map {
                "码表 · \(model.schemeName) · \(DatchModel.grouped(Int64($0))) 条"
            } ?? model.schemeDetail)
                .font(.system(size: 10))
                .foregroundStyle(.tertiary)
                .lineLimit(2)
            Button("恢复默认样式") { prefs.resetStyle() }
                .buttonStyle(.borderless)
                .font(.system(size: 10.5))
        }
        .padding(16)
        .frame(width: 300)
    }
}

// MARK: - sheets

struct DatchManualSheet: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 11) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(Color.accentColor.opacity(0.12))
                        .frame(width: 38, height: 38)
                    Image(systemName: "square.and.pencil")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("手动载文")
                        .font(.system(size: 16, weight: .semibold))
                    Text("粘贴或写入一段文字，空行会分段。")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                Spacer()
            }

            TextField("标题（可选）", text: $model.manualTitle)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))

            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(Color.primary.opacity(0.035))
                TextEditor(text: $model.manualText)
                    .font(.system(size: 13, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(8)
                if model.manualText.isEmpty {
                    Text("在这里写入文章…")
                        .font(.system(size: 12))
                        .foregroundStyle(.tertiary)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 15)
                        .allowsHitTesting(false)
                }
            }
            .frame(minHeight: 250)
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.07), lineWidth: 1))

            HStack(spacing: 10) {
                Button("从文件读取…") { model.importIntoManual() }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11.5))
                Button("填入剪贴板") { model.fillManualFromClipboard() }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11.5))
                Spacer()
                Button("取消") { model.sheet = nil }
                    .keyboardShortcut(.cancelAction)
                Button("开始练习") { model.submitManual() }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent)
                    .disabled(model.manualText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(22)
        .frame(width: 640, height: 520)
        .background(Color(nsColor: .windowBackgroundColor))
    }
}

struct DatchContinueSheet: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            HStack(spacing: 11) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(Color.accentColor.opacity(0.12))
                        .frame(width: 38, height: 38)
                    Image(systemName: "clock.arrow.circlepath")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("继续发文")
                        .font(.system(size: 16, weight: .semibold))
                    Text("从上次停下的段落接着打。")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    model.refreshProgress()
                } label: {
                    Image(systemName: "arrow.clockwise").font(.system(size: 10, weight: .semibold))
                }
                .buttonStyle(.borderless)
                .help("刷新列表")
            }

            Divider()

            if model.progress.isEmpty {
                VStack(spacing: 6) {
                    Image(systemName: "tray")
                        .font(.system(size: 20, weight: .light))
                        .foregroundStyle(.tertiary)
                    Text("还没有保存的文章")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                    Text("载入并练习一段文字后，进度会出现在这里。")
                        .font(.system(size: 10.5))
                        .foregroundStyle(.tertiary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(spacing: 7) {
                        ForEach(model.progress) { item in
                            Button {
                                model.resumeProgress(item)
                            } label: {
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(item.title.isEmpty ? "未命名" : item.title)
                                            .font(.system(size: 12.5, weight: .medium))
                                            .foregroundStyle(.primary)
                                            .lineLimit(1)
                                        Text(item.preview)
                                            .font(.system(size: 10.5))
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                        Text("第 \(min(item.index + 1, item.count)) / \(item.count) 段 · 已完成 \(item.done) 段 · \(Self.relative(item.updated))")
                                            .font(.system(size: 9.5))
                                            .foregroundStyle(.tertiary)
                                    }
                                    Spacer(minLength: 8)
                                    Image(systemName: "chevron.right")
                                        .font(.system(size: 9, weight: .semibold))
                                        .foregroundStyle(.tertiary)
                                }
                                .padding(11)
                                .background(RoundedRectangle(cornerRadius: 9, style: .continuous)
                                    .fill(Color.primary.opacity(0.035)))
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            HStack {
                Spacer()
                Button("关闭") { model.sheet = nil }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(22)
        .frame(width: 560, height: 460)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private static let formatter: RelativeDateTimeFormatter = {
        let formatter = RelativeDateTimeFormatter()
        formatter.locale = Locale(identifier: "zh_Hans_CN")
        formatter.unitsStyle = .short
        return formatter
    }()

    private static func relative(_ seconds: Int64) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(seconds))
        return formatter.localizedString(for: date, relativeTo: Date())
    }
}
