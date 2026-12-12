// Modal sheets for 跟打 compose/parameters/criteria, book library under
// <config_dir>/articles, and result-copy field configuration.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

// MARK: - shared criteria bar

struct DatchCriteriaSection: View {
    @ObservedObject var model: DatchModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                Toggle("开启指标", isOn: binding(\.enabled))
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .font(.system(size: 12, weight: .semibold))
                Text("达标并无当前错字后自动按设定进入下一段或重打")
                    .font(.system(size: 10.5))
                    .foregroundStyle(.secondary)
                Spacer()
            }

            HStack(spacing: 12) {
                metricField("速度 ≥", value: binding(\.speed), format: .number.precision(.fractionLength(0...1)), width: 62)
                metricField("击键 ≥", value: binding(\.keystroke), format: .number.precision(.fractionLength(0...2)), width: 58)
                metricField("键准 ≥ %", value: binding(\.accuracy), format: .number.precision(.fractionLength(0...1)), width: 60)

                HStack(spacing: 5) {
                    Text("达标次数 ≥")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                    TextField("", value: binding(\.targetCount), format: .number)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .frame(width: 44)
                        .disabled(!model.criteria.enabled)
                    Stepper("", value: binding(\.targetCount), in: 1...50)
                        .labelsHidden()
                        .controlSize(.small)
                        .disabled(!model.criteria.enabled)
                }

                Spacer(minLength: 4)

                HStack(spacing: 5) {
                    Text("未达标时")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                    Picker("", selection: binding(\.action)) {
                        Text("乱序").tag("random")
                        Text("重打").tag("retry")
                        Text("不处理").tag("noop")
                    }
                    .labelsHidden()
                    .frame(width: 84)
                    .disabled(!model.criteria.enabled)
                }
            }
            .opacity(model.criteria.enabled ? 1 : 0.55)
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(Color.primary.opacity(0.035))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.06), lineWidth: 1)
        )
    }

    private func metricField<F: ParseableFormatStyle>(
        _ label: String,
        value: Binding<Double>,
        format: F,
        width: CGFloat
    ) -> some View where F.FormatInput == Double, F.FormatOutput == String {
        HStack(spacing: 5) {
            Text(label)
                .font(.system(size: 11))
                .foregroundStyle(.secondary)
            TextField("", value: value, format: format)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 11.5))
                .monospacedDigit()
                .frame(width: width)
                .disabled(!model.criteria.enabled)
        }
    }

    private func binding<T>(_ keyPath: WritableKeyPath<DatchCriteria, T>) -> Binding<T> {
        Binding(
            get: { model.criteria[keyPath: keyPath] },
            set: { newValue in
                var copy = model.criteria
                copy[keyPath: keyPath] = newValue
                model.updateCriteria(copy)
            }
        )
    }
}

// MARK: - compose & parameters sheet

struct DatchComposeSheet: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 11) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(Color.accentColor.opacity(0.12))
                        .frame(width: 38, height: 38)
                    Image(systemName: "doc.text.magnifyingglass")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("发文与指标设置")
                        .font(.system(size: 16, weight: .semibold))
                    Text("载入文本或内置练习，自定义每段字数、开始段数与达标指标。")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                Spacer()
            }

            HStack(spacing: 6) {
                presetButton("自由输入", kind: "")
                presetButton("常用单字前500", kind: "front")
                presetButton("常用单字中500", kind: "middle")
                presetButton("常用单字后500", kind: "end")
                presetButton("随机文章", kind: "random_article")
                Spacer()
                Button("从文件读取…") { model.importIntoCompose() }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11))
                Button("填入剪贴板") { model.fillComposeFromClipboard() }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11))
            }

            TextField("标题（可选）", text: $model.composeTitle)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12))

            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(Color.primary.opacity(0.035))
                TextEditor(text: $model.composeText)
                    .font(.system(size: 13, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(8)
                if model.composeText.isEmpty {
                    Text("在这里写入文章，或点击上方预设练习…")
                        .font(.system(size: 12))
                        .foregroundStyle(.tertiary)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 15)
                        .allowsHitTesting(false)
                }
            }
            .frame(minHeight: 160)
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.07), lineWidth: 1))

            HStack(spacing: 12) {
                Text("总字数 \(model.composeCharCount)")
                    .font(.system(size: 11.5, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(.secondary)

                Picker("", selection: $model.composeFixedParagraphs) {
                    Text("按空行分段").tag(false)
                    Text("按字数分段").tag(true)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 170)

                if model.composeFixedParagraphs {
                    HStack(spacing: 5) {
                        Text("每段字数")
                            .font(.system(size: 11))
                            .foregroundStyle(.secondary)
                        TextField("", value: $model.composeParagraphSize, format: .number)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 11.5))
                            .monospacedDigit()
                            .frame(width: 60)
                        Stepper("", value: $model.composeParagraphSize, in: 1...10_000, step: 10)
                            .labelsHidden()
                            .controlSize(.small)
                    }
                }

                HStack(spacing: 5) {
                    Text("开始段数")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                    TextField("", value: $model.composeStartParagraph, format: .number)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 11.5))
                        .monospacedDigit()
                        .frame(width: 52)
                    Stepper("", value: $model.composeStartParagraph,
                            in: 1...max(1, model.composeParagraphCount))
                        .labelsHidden()
                        .controlSize(.small)
                }

                Spacer()
                Text("共 \(model.composeParagraphCount) 段")
                    .font(.system(size: 11.5, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }

            DatchCriteriaSection(model: model)

            HStack(spacing: 10) {
                Button("取消") { model.sheet = nil }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                Button("全局乱序") { model.shuffleComposeText() }
                    .disabled(model.composeText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("发送全文") { model.submitCompose(fullText: true) }
                    .disabled(model.composeText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Button("开始发文") { model.submitCompose(fullText: false) }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent)
                    .disabled(model.composeText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(22)
        .frame(width: 740, height: 610)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    @ViewBuilder
    private func presetButton(_ title: String, kind: String) -> some View {
        let active = model.composeBuiltinKind == kind
        Button(title) {
            model.loadBuiltinIntoCompose(kind)
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
        .tint(active ? Color.accentColor : nil)
    }
}

// MARK: - books sheet

struct DatchBooksSheet: View {
    @ObservedObject var model: DatchModel
    @State private var dropTargeted = false

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            HStack(spacing: 11) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(Color.accentColor.opacity(0.12))
                        .frame(width: 38, height: 38)
                    Image(systemName: "books.vertical")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("书籍跟打")
                        .font(.system(size: 16, weight: .semibold))
                    Text(model.articlesDir.isEmpty
                         ? "书籍存储在用户配置目录 articles 文件夹中"
                         : "存储目录：\(model.articlesDir)")
                        .font(.system(size: 10.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Spacer()
                Button("打开目录") { model.openArticlesFolder() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button("上传书籍…") { model.uploadBook() }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
            }

            DatchCriteriaSection(model: model)

            Group {
                if model.books.isEmpty {
                    VStack(spacing: 8) {
                        Image(systemName: "book.closed")
                            .font(.system(size: 24, weight: .light))
                            .foregroundStyle(.tertiary)
                        Text("还没有导入书籍")
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(.secondary)
                        Text("点击右上角“上传书籍…”或直接将 UTF-8 / GB18030 纯文本 (.txt) 拖到这里")
                            .font(.system(size: 11))
                            .foregroundStyle(.tertiary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(
                                dropTargeted ? Color.accentColor : Color.primary.opacity(0.10),
                                style: StrokeStyle(lineWidth: 1.5, dash: [5, 4])
                            )
                    )
                } else {
                    ScrollView(.vertical, showsIndicators: true) {
                        LazyVStack(spacing: 8) {
                            ForEach(model.books) { book in
                                DatchBookRow(model: model, book: book)
                            }
                        }
                    }
                }
            }
            .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
                handleDrop(providers)
            }

            HStack {
                Text("共 \(model.books.count) 本书 · 支持将 .txt 文件直接放进 articles 目录")
                    .font(.system(size: 10.5))
                    .foregroundStyle(.tertiary)
                Spacer()
                Button("刷新") { model.refreshBooks() }
                    .buttonStyle(.borderless)
                    .font(.system(size: 11))
                Button("关闭") { model.sheet = nil }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(22)
        .frame(width: 740, height: 560)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    private func handleDrop(_ providers: [NSItemProvider]) -> Bool {
        var accepted = false
        for provider in providers where provider.canLoadObject(ofClass: NSURL.self) {
            accepted = true
            _ = provider.loadObject(ofClass: NSURL.self) { object, _ in
                guard let url = object as? URL else { return }
                DispatchQueue.main.async {
                    model.uploadBook(url: url)
                }
            }
        }
        return accepted
    }
}

struct DatchBookRow: View {
    @ObservedObject var model: DatchModel
    let book: DatchBook

    @State private var showEdit = false
    @State private var editParagraphSize = 300
    @State private var editStartParagraph = 1

    var body: some View {
        let ratio = book.totalChars > 0
            ? min(1, Double(book.currentChars) / Double(book.totalChars))
            : 0
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 5) {
                Text(book.title)
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(1)
                HStack(spacing: 10) {
                    Text("第 \(book.currentParagraph + 1) / \(max(1, book.paragraphCount)) 段")
                    Text("·")
                    Text("每段 \(book.paragraphSize) 字")
                    Text("·")
                    Text("已打 \(DatchModel.grouped(Int64(book.currentChars))) / \(DatchModel.grouped(Int64(book.totalChars))) 字")
                }
                .font(.system(size: 10.5))
                .foregroundStyle(.secondary)
                .monospacedDigit()

                ProgressView(value: ratio)
                    .progressViewStyle(.linear)
                    .controlSize(.small)
            }

            Spacer(minLength: 10)

            HStack(spacing: 6) {
                Button("参数") {
                    editParagraphSize = book.paragraphSize
                    editStartParagraph = book.currentParagraph + 1
                    showEdit = true
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .popover(isPresented: $showEdit, arrowEdge: .bottom) {
                    editPopover
                }

                Button("开始跟打") {
                    model.startBook(book)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)

                Button(role: .destructive) {
                    model.deleteBook(book.fileName)
                } label: {
                    Image(systemName: "trash")
                        .font(.system(size: 11))
                }
                .buttonStyle(.borderless)
                .help("删除这本书")
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 9, style: .continuous)
            .fill(Color.primary.opacity(0.035)))
    }

    private var editPopover: some View {
        let previewCount = max(1, (max(1, book.totalChars) + max(1, editParagraphSize) - 1) / max(1, editParagraphSize))
        return VStack(alignment: .leading, spacing: 12) {
            Text("跟打参数 · \(book.title)")
                .font(.system(size: 12.5, weight: .semibold))
                .lineLimit(1)

            HStack(spacing: 8) {
                Text("每段字数")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                Spacer()
                TextField("", value: $editParagraphSize, format: .number)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 11.5))
                    .monospacedDigit()
                    .frame(width: 72)
                Stepper("", value: $editParagraphSize, in: 1...10_000, step: 50)
                    .labelsHidden()
                    .controlSize(.small)
            }

            HStack(spacing: 8) {
                Text("开始段数")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                Spacer()
                TextField("", value: $editStartParagraph, format: .number)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 11.5))
                    .monospacedDigit()
                    .frame(width: 72)
                Stepper("", value: $editStartParagraph, in: 1...previewCount)
                    .labelsHidden()
                    .controlSize(.small)
            }

            if previewCount > 1 {
                Slider(
                    value: Binding(
                        get: { Double(min(max(1, editStartParagraph), previewCount)) },
                        set: { editStartParagraph = Int($0.rounded()) }
                    ),
                    in: 1...Double(previewCount),
                    step: 1
                )
            }

            Text("共 \(previewCount) 段（当前从第 \(min(max(1, editStartParagraph), previewCount)) 段开始）")
                .font(.system(size: 10.5))
                .foregroundStyle(.tertiary)

            HStack {
                Spacer()
                Button("取消") { showEdit = false }
                Button("保存") {
                    model.updateBook(
                        fileName: book.fileName,
                        paragraphSize: editParagraphSize,
                        startParagraph: max(0, editStartParagraph - 1)
                    )
                    showEdit = false
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(14)
        .frame(width: 280)
    }
}

// MARK: - result copy config sheet

struct DatchResultConfigSheet: View {
    @ObservedObject var model: DatchModel
    @ObservedObject var prefs: DatchPrefs

    private let columns = [
        GridItem(.adaptive(minimum: 120), spacing: 10),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 11) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(Color.accentColor.opacity(0.12))
                        .frame(width: 38, height: 38)
                    Image(systemName: "list.bullet.rectangle")
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Color.accentColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text("成绩复制设置")
                        .font(.system(size: 16, weight: .semibold))
                    Text("勾选跟打完成或手动复制成绩时包含的信息项。")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("全选") { prefs.selectAllResultFields() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                Button("恢复默认") { prefs.resetResultFields() }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
            }

            Divider()

            LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                ForEach(DatchResultField.allCases) { field in
                    Toggle(field.title, isOn: Binding(
                        get: { prefs.hasResultField(field) },
                        set: { _ in prefs.toggleResultField(field) }
                    ))
                    .toggleStyle(.checkbox)
                    .font(.system(size: 11.5))
                    .disabled(field.isLocked)
                }
            }

            Divider()

            HStack(spacing: 16) {
                HStack(spacing: 8) {
                    Toggle("输入法", isOn: $prefs.resultInputMethodEnabled)
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .font(.system(size: 11.5))
                    TextField(model.schemeName.isEmpty ? "输入法名称" : model.schemeName,
                              text: $prefs.resultInputMethodName)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 11.5))
                        .frame(width: 150)
                        .disabled(!prefs.resultInputMethodEnabled)
                }

                HStack(spacing: 8) {
                    Toggle("个性签名", isOn: $prefs.resultSignatureEnabled)
                        .toggleStyle(.switch)
                        .controlSize(.small)
                        .font(.system(size: 11.5))
                    TextField("自定义签名", text: $prefs.resultSignatureText)
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 11.5))
                        .frame(maxWidth: .infinity)
                        .disabled(!prefs.resultSignatureEnabled)
                }
            }

            VStack(alignment: .leading, spacing: 5) {
                Text("预览效果")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.secondary)
                Text(DatchResultFormatter.samplePreview(prefs: prefs, schemeName: model.schemeName))
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(Color.primary.opacity(0.035)))
            }

            HStack {
                Spacer()
                Button("完成") { model.sheet = nil }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent)
            }
        }
        .padding(22)
        .frame(width: 640, height: 520)
        .background(Color(nsColor: .windowBackgroundColor))
    }
}
