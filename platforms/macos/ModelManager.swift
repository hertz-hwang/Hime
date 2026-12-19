// Hime input method — whole-sentence model catalog, ModelScope online
// downloader, offline importer, and first-use onboarding UI (SPEC §7.5,
// SPEC_MACOS §5).
//
// `hime-core` owns the canonical catalog, URLs, paths, and binary header
// validation (`hime_models_status` / `hime_import_model` / `hime_remove_model`);
// this file handles only the macOS HTTPS transfer (`URLSessionDownloadTask`),
// streaming SHA-256 verification against server headers, `NSOpenPanel` file
// picking, and SwiftUI presentation.

import Cocoa
import Combine
import CryptoKit
import SwiftUI
import UniformTypeIdentifiers

// MARK: - FFI JSON Mirrors

/// Mirror of `hime_core::models::ModelAssetStatus`.
struct ModelAssetStatus: Codable, Equatable, Identifiable {
    let id: String
    let name: String
    let fileName: String
    let description: String
    let downloadUrl: String
    let expectedBytes: Int64
    let sha256: String
    let required: Bool
    let targetPath: String?
    let installedPath: String?
    let inDataDir: Bool
    let installed: Bool
    let fileBytes: Int64?
    let error: String?

    enum CodingKeys: String, CodingKey {
        case id
        case name
        case fileName = "file_name"
        case description
        case downloadUrl = "download_url"
        case expectedBytes = "expected_bytes"
        case sha256
        case required
        case targetPath = "target_path"
        case installedPath = "installed_path"
        case inDataDir = "in_data_dir"
        case installed
        case fileBytes = "file_bytes"
        case error
    }
}

/// Mirror of `hime_core::models::ModelsStatus` (`hime_models_status`).
struct ModelsStatus: Codable, Equatable {
    let repoUrl: String
    let dataDir: String?
    let allInstalled: Bool
    let coreInstalled: Bool
    let anyInstalled: Bool
    let anyMissing: Bool
    let missingCount: Int
    let totalBytes: Int64
    let missingBytes: Int64
    let assets: [ModelAssetStatus]

    enum CodingKeys: String, CodingKey {
        case repoUrl = "repo_url"
        case dataDir = "data_dir"
        case allInstalled = "all_installed"
        case coreInstalled = "core_installed"
        case anyInstalled = "any_installed"
        case anyMissing = "any_missing"
        case missingCount = "missing_count"
        case totalBytes = "total_bytes"
        case missingBytes = "missing_bytes"
        case assets
    }
}

/// Mirror of `hime_core::models::ImportedModel`.
struct ImportedModelItem: Codable, Equatable {
    let id: String
    let fileName: String
    let targetPath: String
    let fileBytes: Int64

    enum CodingKeys: String, CodingKey {
        case id
        case fileName = "file_name"
        case targetPath = "target_path"
        case fileBytes = "file_bytes"
    }
}

/// Mirror of `hime_core::models::ModelImportReport` (`hime_import_model`).
struct ModelImportReport: Codable, Equatable {
    let ok: Bool
    let error: String?
    let imported: [ImportedModelItem]
}

/// Mirror of `hime_core::models::ModelRemoveReport` (`hime_remove_model`).
struct ModelRemoveReport: Codable, Equatable {
    let ok: Bool
    let error: String?
    let removed: [String]
}

// MARK: - Download & Offline Import Coordinator

/// Manages online ModelScope downloads and offline file/folder imports into
/// `<user-data-dir>`. Network access only happens when the user explicitly
/// triggers a download action.
final class ModelDownloadManager: NSObject, ObservableObject, URLSessionDownloadDelegate {
    static let shared = ModelDownloadManager()

    @Published private(set) var isDownloading = false
    @Published private(set) var isImporting = false
    @Published private(set) var isVerifying = false
    @Published private(set) var currentAssetId: String?
    @Published private(set) var currentFileName: String = ""
    @Published private(set) var completedCount: Int = 0
    @Published private(set) var totalCount: Int = 0
    @Published private(set) var currentBytesWritten: Int64 = 0
    @Published private(set) var currentBytesExpected: Int64 = 0
    @Published private(set) var completedBytesBaseline: Int64 = 0
    @Published private(set) var totalBytesExpected: Int64 = 0
    @Published private(set) var bytesPerSecond: Double = 0
    @Published private(set) var statusMessage: String?
    @Published private(set) var errorMessage: String?

    var isBusy: Bool { isDownloading || isImporting }

    var overallProgress: Double {
        let total = max(Int64(1), totalBytesExpected)
        let current = min(currentBytesWritten, max(currentBytesExpected, currentBytesWritten))
        let ratio = Double(completedBytesBaseline + current) / Double(total)
        return min(1.0, max(0.0, ratio))
    }

    private let lock = NSLock()
    private var urlSession: URLSession!
    private var activeTask: URLSessionDownloadTask?
    private var pendingAssets: [ModelAssetStatus] = []
    private var currentAsset: ModelAssetStatus?
    private var activeDataDir: String = ""
    private var userCancelled = false
    private var downloadedNgram = false
    private var lastSampleTime: TimeInterval = 0
    private var lastSampleBytes: Int64 = 0

    private override init() {
        super.init()
        let config = URLSessionConfiguration.default
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.timeoutIntervalForRequest = 60
        config.timeoutIntervalForResource = 3600
        config.httpAdditionalHeaders = ["User-Agent": "Hime-macOS/0.2.1"]
        urlSession = URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }

    /// Download all currently missing models from ModelScope into the user data
    /// directory.
    func downloadMissingModels() {
        guard !isBusy else { return }
        PreferencesModel.shared.refreshModelStatus()
        guard let status = PreferencesModel.shared.modelsStatus else {
            errorMessage = "无法读取模型目录配置"
            return
        }
        let missing = status.assets.filter { !$0.installed }
        guard !missing.isEmpty else {
            statusMessage = "全部模型文件已就绪"
            errorMessage = nil
            return
        }
        startDownloads(missing, dataDir: status.dataDir)
    }

    /// Download one specific catalog asset (even to repair/replace an existing
    /// or broken file).
    func downloadAsset(_ asset: ModelAssetStatus) {
        guard !isBusy else { return }
        PreferencesModel.shared.refreshModelStatus()
        startDownloads([asset], dataDir: PreferencesModel.shared.modelsStatus?.dataDir)
    }

    /// Cancel any active download and clean up temporary state.
    func cancelDownload() {
        guard isDownloading else { return }
        lock.lock()
        userCancelled = true
        pendingAssets.removeAll()
        let task = activeTask
        activeTask = nil
        currentAsset = nil
        lock.unlock()
        task?.cancel()
        isDownloading = false
        isVerifying = false
        currentAssetId = nil
        bytesPerSecond = 0
        statusMessage = "已取消下载"
        errorMessage = nil
    }

    private func startDownloads(_ assets: [ModelAssetStatus], dataDir: String?) {
        guard hime_ensure_data_dir(), let dir = dataDir, !dir.isEmpty else {
            errorMessage = "无法创建用户数据目录，请检查磁盘权限或 HOME 设置"
            return
        }
        lock.lock()
        userCancelled = false
        downloadedNgram = false
        activeDataDir = dir
        pendingAssets = assets
        lock.unlock()
        completedCount = 0
        totalCount = assets.count
        completedBytesBaseline = 0
        totalBytesExpected = assets.reduce(0) { $0 + max(0, $1.expectedBytes) }
        currentBytesWritten = 0
        currentBytesExpected = 0
        bytesPerSecond = 0
        errorMessage = nil
        statusMessage = "准备连接魔搭社区下载 \(assets.count) 个模型文件…"
        isDownloading = true
        isVerifying = false
        startNextAsset()
    }

    private func startNextAsset() {
        lock.lock()
        if userCancelled {
            lock.unlock()
            return
        }
        if pendingAssets.isEmpty {
            let didNgram = downloadedNgram
            activeTask = nil
            currentAsset = nil
            lock.unlock()
            DispatchQueue.main.async {
                self.isDownloading = false
                self.isVerifying = false
                self.currentAssetId = nil
                self.currentFileName = ""
                self.bytesPerSecond = 0
                self.statusMessage = "全部模型下载并校验完成，已自动载入引擎"
                self.errorMessage = nil
                PreferencesModel.shared.afterModelsMutated(importedNgram: didNgram)
            }
            return
        }

        let next = pendingAssets.removeFirst()
        guard let url = URL(string: next.downloadUrl) else {
            lock.unlock()
            failDownload("无效的下载地址：\(next.downloadUrl)")
            return
        }

        currentAsset = next
        lastSampleTime = Date.timeIntervalSinceReferenceDate
        lastSampleBytes = 0
        let task = urlSession.downloadTask(with: url)
        activeTask = task
        lock.unlock()

        DispatchQueue.main.async {
            self.currentAssetId = next.id
            self.currentFileName = next.fileName
            self.currentBytesWritten = 0
            self.currentBytesExpected = next.expectedBytes
            self.bytesPerSecond = 0
            self.isVerifying = false
            self.statusMessage = "正在下载 \(next.fileName)（\(self.completedCount + 1)/\(self.totalCount)）…"
        }

        task.resume()
    }

    private func failDownload(_ message: String) {
        lock.lock()
        pendingAssets.removeAll()
        activeTask = nil
        currentAsset = nil
        lock.unlock()
        DispatchQueue.main.async {
            self.currentAssetId = nil
            self.isDownloading = false
            self.isVerifying = false
            self.bytesPerSecond = 0
            self.errorMessage = message
            self.statusMessage = nil
            PreferencesModel.shared.refreshModelStatus()
        }
    }

    // MARK: URLSessionDownloadDelegate

    func urlSession(_ session: URLSession,
                    downloadTask: URLSessionDownloadTask,
                    didWriteData bytesWritten: Int64,
                    totalBytesWritten: Int64,
                    totalBytesExpectedToWrite: Int64) {
        lock.lock()
        if userCancelled {
            lock.unlock()
            return
        }
        let now = Date.timeIntervalSinceReferenceDate
        let dt = now - lastSampleTime
        let expected = totalBytesExpectedToWrite > 0
            ? totalBytesExpectedToWrite
            : (currentAsset?.expectedBytes ?? totalBytesWritten)
        if dt < 0.2 && totalBytesWritten < expected {
            lock.unlock()
            return
        }
        let deltaBytes = max(0, totalBytesWritten - lastSampleBytes)
        let speed = dt > 0 ? Double(deltaBytes) / dt : 0
        lastSampleTime = now
        lastSampleBytes = totalBytesWritten
        lock.unlock()

        DispatchQueue.main.async {
            guard self.isDownloading else { return }
            self.currentBytesWritten = totalBytesWritten
            self.currentBytesExpected = expected
            self.bytesPerSecond = speed
        }
    }

    func urlSession(_ session: URLSession,
                    downloadTask: URLSessionDownloadTask,
                    didFinishDownloadingTo location: URL) {
        lock.lock()
        let cancelled = userCancelled
        let asset = currentAsset
        let dataDir = activeDataDir
        lock.unlock()
        guard !cancelled, let asset else { return }

        // 1. Validate HTTP status code.
        if let http = downloadTask.response as? HTTPURLResponse,
           !(200...299).contains(http.statusCode) {
            failDownload("下载 \(asset.fileName) 失败：HTTP \(http.statusCode)")
            return
        }

        // 2. Verify downloaded size against Content-Length when reported.
        let fileAttrs = try? FileManager.default.attributesOfItem(atPath: location.path)
        let actualBytes = (fileAttrs?[.size] as? NSNumber)?.int64Value ?? 0
        let contentLen = downloadTask.response?.expectedContentLength ?? -1
        if contentLen > 0 && actualBytes != contentLen {
            failDownload("下载 \(asset.fileName) 不完整（收到 \(Self.formatBytes(actualBytes))，期望 \(Self.formatBytes(contentLen))）")
            return
        }

        DispatchQueue.main.async {
            self.currentBytesWritten = actualBytes
            self.currentBytesExpected = max(actualBytes, self.currentBytesExpected)
            self.isVerifying = true
            self.bytesPerSecond = 0
            self.statusMessage = "正在校验并安装 \(asset.fileName)…"
        }

        // 3. Stream SHA-256 verification against server header (falling back
        //    to the catalog digest when the server omits a hash header).
        let serverHash = (downloadTask.response as? HTTPURLResponse)
            .flatMap { Self.extractServerSha256(from: $0) }
        let catalogHash = Self.isHexSha256(asset.sha256) ? asset.sha256.lowercased() : nil
        if let expectedHash = serverHash ?? catalogHash {
            guard let actualHash = Self.sha256Hex(of: location) else {
                failDownload("校验 \(asset.fileName) 失败：无法读取临时文件")
                return
            }
            if actualHash != expectedHash {
                failDownload("下载 \(asset.fileName) 校验失败（SHA-256 不匹配），请重试")
                return
            }
        }

        // 4. Stage into <user-data-dir> before URLSession deletes `location`,
        //    then hand to Rust `hime_import_model` for binary header check &
        //    atomic move.
        let stagingURL = URL(fileURLWithPath: dataDir)
            .appendingPathComponent(".\(asset.fileName).download-\(ProcessInfo.processInfo.processIdentifier).tmp")
        let fm = FileManager.default
        try? fm.removeItem(at: stagingURL)
        do {
            try fm.moveItem(at: location, to: stagingURL)
        } catch {
            do {
                try fm.copyItem(at: location, to: stagingURL)
            } catch let copyError {
                try? fm.removeItem(at: stagingURL)
                failDownload("保存 \(asset.fileName) 到数据目录失败：\(copyError.localizedDescription)")
                return
            }
        }

        let report = Self.invokeImport(path: stagingURL.path, moveFile: true, expectedId: asset.id)
        if !report.ok {
            try? fm.removeItem(at: stagingURL)
            failDownload("安装 \(asset.fileName) 失败：\(report.error ?? "模型格式校验未通过")")
            return
        }

        if asset.id == "sentence_ngram" {
            lock.lock()
            downloadedNgram = true
            lock.unlock()
        }

        let installedBytes = report.imported.first?.fileBytes ?? actualBytes
        DispatchQueue.main.async {
            self.completedCount += 1
            self.completedBytesBaseline += max(asset.expectedBytes, installedBytes)
            self.currentBytesWritten = 0
            self.currentBytesExpected = 0
            self.isVerifying = false
            // Refresh status immediately after each file so UI ticks off 1/2.
            PreferencesModel.shared.refreshModelStatus()
            self.startNextAsset()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error else { return }
        lock.lock()
        let cancelled = userCancelled
        let file = currentAsset?.fileName ?? "模型"
        lock.unlock()
        let nsError = error as NSError
        if cancelled || (nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled) {
            return
        }
        failDownload("下载 \(file) 出错：\(error.localizedDescription)")
    }

    // MARK: Offline Import

    /// Present `NSOpenPanel` allowing single/multiple `.hng`/`.h4d` files or a
    /// folder containing them, then validate and copy into `<user-data-dir>`.
    func presentOfflineImportPanel() {
        guard !isBusy else { return }
        let panel = NSOpenPanel()
        panel.title = "离线导入整句模型"
        panel.message = "选择已下载的 .hng / .hng2 / .hwng / .h4d 模型文件，或选择包含模型文件的目录"
        panel.prompt = "导入"
        panel.allowsMultipleSelection = true
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowedContentTypes = [.data, .folder]
        if let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first {
            panel.directoryURL = downloads
        }
        guard panel.runModal() == .OK, !panel.urls.isEmpty else { return }
        importOfflineURLs(panel.urls)
    }

    /// Validate and copy selected offline files or directories into
    /// `<user-data-dir>` off the main thread.
    func importOfflineURLs(_ urls: [URL]) {
        guard !isBusy, !urls.isEmpty else { return }
        isImporting = true
        errorMessage = nil
        statusMessage = "正在校验并离线导入模型文件…"

        DispatchQueue.global(qos: .userInitiated).async {
            var importedItems: [ImportedModelItem] = []
            var errors: [String] = []

            for url in urls {
                let report = Self.invokeImport(path: url.path, moveFile: false, expectedId: nil)
                if report.ok {
                    importedItems.append(contentsOf: report.imported)
                } else if let err = report.error {
                    errors.append("\(url.lastPathComponent)：\(err)")
                }
            }

            DispatchQueue.main.async {
                self.isImporting = false
                if !importedItems.isEmpty {
                    let names = importedItems.map(\.fileName).joined(separator: "、")
                    let importedNgram = importedItems.contains { $0.id == "sentence_ngram" }
                    if errors.isEmpty {
                        self.statusMessage = "离线导入成功：\(names)（已写入用户数据目录并自动载入）"
                        self.errorMessage = nil
                    } else {
                        self.statusMessage = "已导入：\(names)"
                        self.errorMessage = "部分文件未导入：\(errors.joined(separator: "；"))"
                    }
                    PreferencesModel.shared.afterModelsMutated(importedNgram: importedNgram)
                } else {
                    self.statusMessage = nil
                    self.errorMessage = errors.isEmpty
                        ? "未导入任何有效模型文件"
                        : errors.joined(separator: "；")
                    PreferencesModel.shared.refreshModelStatus()
                }
            }
        }
    }

    func clearMessages() {
        statusMessage = nil
        errorMessage = nil
    }

    // MARK: Helpers

    static func invokeImport(path: String, moveFile: Bool, expectedId: String?) -> ModelImportReport {
        var payload: [String: Any] = ["path": path, "move_file": moveFile]
        if let expectedId {
            payload["expected_id"] = expectedId
        }
        guard let body = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: body, encoding: .utf8),
              let cString = json.cString(using: .utf8),
              let ptr = hime_import_model(cString)
        else {
            return ModelImportReport(ok: false, error: "FFI 调用失败", imported: [])
        }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8),
              let decoded = try? JSONDecoder().decode(ModelImportReport.self, from: data)
        else {
            return ModelImportReport(ok: false, error: "无法解析导入结果", imported: [])
        }
        return decoded
    }

    private static func extractServerSha256(from response: HTTPURLResponse) -> String? {
        var hashFunc: String?
        var hashVal: String?
        var linkedEtag: String?
        for (rawKey, rawValue) in response.allHeaderFields {
            let key = "\(rawKey)".lowercased()
            let val = "\(rawValue)".trimmingCharacters(in: .whitespacesAndNewlines)
            if key == "x-oss-hash-func" { hashFunc = val.lowercased() }
            if key == "x-oss-hash-value" { hashVal = val.lowercased() }
            if key == "x-linked-etag" { linkedEtag = val.trimmingCharacters(in: CharacterSet(charactersIn: "\"")).lowercased() }
        }
        if hashFunc == "sha-256", let val = hashVal, isHexSha256(val) {
            return val
        }
        if let etag = linkedEtag, isHexSha256(etag) {
            return etag
        }
        return nil
    }

    private static func isHexSha256(_ s: String) -> Bool {
        s.count == 64 && s.unicodeScalars.allSatisfy {
            (48...57).contains($0.value) || (97...102).contains($0.value)
        }
    }

    private static func sha256Hex(of url: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        var hasher = SHA256()
        while autoreleasepool(invoking: {
            let chunk = handle.readData(ofLength: 1024 * 1024)
            guard !chunk.isEmpty else { return false }
            hasher.update(data: chunk)
            return true
        }) {}
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    static func formatBytes(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    static func formatSpeed(_ bytesPerSec: Double) -> String {
        guard bytesPerSec > 0 else { return "" }
        return "\(ByteCountFormatter.string(fromByteCount: Int64(bytesPerSec), countStyle: .file))/s"
    }
}

// MARK: - SwiftUI Views (Model Management & First-Use Onboarding)

/// Reusable model asset management section shown at the top of 高级 → 模型.
struct ModelAssetsManagementSection: View {
    @EnvironmentObject private var model: PreferencesModel
    @EnvironmentObject private var downloads: ModelDownloadManager

    var body: some View {
        Section("模型文件管理（魔搭社区）") {
            if let status = model.modelsStatus {
                ForEach(status.assets) { asset in
                    assetRow(asset)
                }

                if downloads.isDownloading {
                    downloadProgressRow
                } else if downloads.isImporting {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(downloads.statusMessage ?? "正在导入模型…")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }

                if let msg = downloads.statusMessage, !downloads.isDownloading, !downloads.isImporting {
                    Label(msg, systemImage: "checkmark.circle.fill")
                        .font(.callout)
                        .foregroundStyle(.green)
                }
                if let err = downloads.errorMessage {
                    Label(err, systemImage: "exclamationmark.triangle.fill")
                        .font(.callout)
                        .foregroundStyle(.red)
                }

                LabeledContent("操作") {
                    HStack(spacing: 8) {
                        if downloads.isDownloading {
                            Button("取消下载", role: .destructive) {
                                downloads.cancelDownload()
                            }
                        } else {
                            if status.anyMissing {
                                Button(status.anyInstalled ? "在线下载缺失模型" : "在线下载全部模型") {
                                    downloads.downloadMissingModels()
                                }
                                .buttonStyle(.borderedProminent)
                                .disabled(downloads.isBusy)
                            }
                            Button("离线导入模型…") {
                                downloads.presentOfflineImportPanel()
                            }
                            .disabled(downloads.isBusy)
                            if status.anyInstalled {
                                Button("移除已装模型", role: .destructive) {
                                    confirmRemoveAll()
                                }
                                .disabled(downloads.isBusy)
                            }
                        }
                    }
                }

                LabeledContent("用户数据目录") {
                    HStack(spacing: 8) {
                        Text(status.dataDir ?? "—")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                        Button("打开目录") {
                            openDataDir(status.dataDir)
                        }
                        .disabled(status.dataDir == nil)
                    }
                }

                LabeledContent("模型仓库") {
                    HStack(spacing: 8) {
                        Text(status.repoUrl)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                        Button("前往魔搭社区") {
                            if let url = URL(string: status.repoUrl) {
                                NSWorkspace.shared.open(url)
                            }
                        }
                    }
                }

                Text("在线下载会将全部模型（字级 3-gram 整句模型 + 字符 4-gram 重排增量表 + 词级 3-gram 语言模型，共约 \(ModelDownloadManager.formatBytes(status.totalBytes))）保存到用户数据目录；也可在魔搭社区手动下载后通过「离线导入模型…」导入文件或目录。")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                Text("无法读取模型目录状态。")
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func assetRow(_ asset: ModelAssetStatus) -> some View {
        let isLegacyHng = asset.id == "sentence_ngram"
            && asset.installed
            && (asset.installedPath?.hasSuffix(".hng") == true)
        return LabeledContent {
            HStack(spacing: 8) {
                if downloads.isDownloading && downloads.currentAssetId == asset.id {
                    ProgressView().controlSize(.small)
                    Text(downloads.isVerifying ? "校验中" : "下载中")
                        .font(.callout)
                        .foregroundStyle(Color.accentColor)
                } else if asset.installed {
                    Label(isLegacyHng ? "旧版 .hng" : "已安装", systemImage: "checkmark.circle.fill")
                        .font(.callout)
                        .foregroundStyle(isLegacyHng ? .orange : .green)
                    Text(ModelDownloadManager.formatBytes(asset.fileBytes ?? asset.expectedBytes))
                        .font(.caption)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                    if isLegacyHng {
                        Button("更新 .hng2") { downloads.downloadAsset(asset) }
                            .disabled(downloads.isBusy)
                    }
                    if asset.inDataDir {
                        Button("移除", role: .destructive) { confirmRemoveAsset(asset) }
                            .disabled(downloads.isBusy)
                    }
                } else if let err = asset.error {
                    Label("校验异常", systemImage: "exclamationmark.triangle.fill")
                        .font(.callout)
                        .foregroundStyle(.red)
                        .help(err)
                    Button("重新下载") { downloads.downloadAsset(asset) }
                        .disabled(downloads.isBusy)
                } else {
                    Text("未安装 · 约 \(ModelDownloadManager.formatBytes(asset.expectedBytes))")
                        .font(.callout)
                        .foregroundStyle(.orange)
                    Button("下载") { downloads.downloadAsset(asset) }
                        .disabled(downloads.isBusy)
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(asset.name)
                    Text(asset.fileName)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                }
                Text(asset.description)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    private var downloadProgressRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(downloads.statusMessage ?? "正在下载模型…")
                    .font(.callout.weight(.medium))
                Spacer()
                if !downloads.isVerifying {
                    Text("\(ModelDownloadManager.formatBytes(downloads.currentBytesWritten)) / \(ModelDownloadManager.formatBytes(max(downloads.currentBytesExpected, downloads.currentBytesWritten)))")
                        .font(.caption)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                    let speed = ModelDownloadManager.formatSpeed(downloads.bytesPerSecond)
                    if !speed.isEmpty {
                        Text("· \(speed)")
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
            }
            if downloads.isVerifying {
                ProgressView()
                    .progressViewStyle(.linear)
            } else {
                ProgressView(value: downloads.overallProgress)
                    .progressViewStyle(.linear)
            }
        }
        .padding(.vertical, 4)
    }

    private func openDataDir(_ path: String?) {
        guard let path else { return }
        _ = hime_ensure_data_dir()
        NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: path)
    }

    private func confirmRemoveAsset(_ asset: ModelAssetStatus) {
        let alert = NSAlert()
        alert.messageText = "移除「\(asset.name)」？"
        alert.informativeText = "将删除用户数据目录中的 \(asset.fileName)（不会影响用户自学习模型 user.hng）。移除后仍可随时重新在线下载或离线导入。"
        alert.alertStyle = .warning
        alert.addButton(withTitle: "移除")
        alert.addButton(withTitle: "取消")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        downloads.clearMessages()
        model.removeInstalledModels(id: asset.id)
    }

    private func confirmRemoveAll() {
        let alert = NSAlert()
        alert.messageText = "移除用户数据目录中的全部整句模型？"
        alert.informativeText = "将删除 ~/.config/hime 中的 sentence-ngram.hng2/.hng、sentence-delta4.h4d 与 word-ngram.hwng（不会影响用户自学习模型 user.hng）。移除后仍可随时重新在线下载或离线导入。"
        alert.alertStyle = .warning
        alert.addButton(withTitle: "移除")
        alert.addButton(withTitle: "取消")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        downloads.clearMessages()
        model.removeInstalledModels(id: "all")
    }
}

/// First-use onboarding sheet presented automatically when Hime launches for
/// the first time and detects missing model files in the user data directory.
struct ModelOnboardingSheet: View {
    @EnvironmentObject private var model: PreferencesModel
    @EnvironmentObject private var downloads: ModelDownloadManager

    var body: some View {
        let status = model.modelsStatus
        let allDone = status?.allInstalled == true && !downloads.isBusy

        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 14) {
                Image(nsImage: NSApp.applicationIconImage)
                    .resizable()
                    .frame(width: 52, height: 52)
                VStack(alignment: .leading, spacing: 4) {
                    Text(allDone ? "整句模型已就绪" : "首次使用：配置整句语言模型")
                        .font(.title2.weight(.bold))
                    Text(allDone
                         ? "全部语言模型已写入用户数据目录并自动载入引擎，现在可以开始离线整句输入。"
                         : "检测到用户数据目录尚未安装整句语言模型。可一键从魔搭社区在线下载全部模型，或离线导入本地模型文件。")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            if let status {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(status.assets) { asset in
                        HStack(spacing: 10) {
                            Image(systemName: asset.installed ? "checkmark.circle.fill" : "arrow.down.circle")
                                .foregroundStyle(asset.installed ? Color.green : Color.orange)
                                .font(.title3)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(asset.name)
                                        .font(.callout.weight(.medium))
                                    Text(asset.fileName)
                                        .font(.caption.monospaced())
                                        .foregroundStyle(.secondary)
                                }
                                Text(asset.description)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Text(asset.installed
                                 ? "已安装"
                                 : "约 \(ModelDownloadManager.formatBytes(asset.expectedBytes))")
                                .font(.caption.weight(.medium))
                                .monospacedDigit()
                                .foregroundStyle(asset.installed ? Color.green : Color.secondary)
                        }
                        if asset.id != status.assets.last?.id {
                            Divider()
                        }
                    }
                }
                .padding(14)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Color.primary.opacity(0.04))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.5)
                )

                HStack(spacing: 6) {
                    Text("下载目录：\(status.dataDir ?? "~/.config/hime")")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer()
                    Button("前往魔搭社区") {
                        if let url = URL(string: status.repoUrl) {
                            NSWorkspace.shared.open(url)
                        }
                    }
                    .buttonStyle(.link)
                    .font(.caption)
                }
            }

            if downloads.isDownloading {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(downloads.statusMessage ?? "正在下载…")
                            .font(.callout.weight(.medium))
                        Spacer()
                        if !downloads.isVerifying {
                            Text("\(ModelDownloadManager.formatBytes(downloads.currentBytesWritten)) / \(ModelDownloadManager.formatBytes(max(downloads.currentBytesExpected, downloads.currentBytesWritten)))")
                                .font(.caption)
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                            let speed = ModelDownloadManager.formatSpeed(downloads.bytesPerSecond)
                            if !speed.isEmpty {
                                Text("· \(speed)")
                                    .font(.caption)
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    if downloads.isVerifying {
                        ProgressView().progressViewStyle(.linear)
                    } else {
                        ProgressView(value: downloads.overallProgress)
                            .progressViewStyle(.linear)
                    }
                }
            } else if downloads.isImporting {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(downloads.statusMessage ?? "正在校验并导入模型…")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
            }

            if let err = downloads.errorMessage {
                Label(err, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let msg = downloads.statusMessage, !downloads.isDownloading, !downloads.isImporting {
                Label(msg, systemImage: "checkmark.circle.fill")
                    .font(.callout)
                    .foregroundStyle(.green)
            }

            Divider()

            HStack(spacing: 10) {
                if downloads.isDownloading {
                    Button("取消下载", role: .destructive) {
                        downloads.cancelDownload()
                    }
                    Spacer()
                    Button("后台下载") {
                        model.markModelOnboardingDismissed()
                    }
                } else if allDone {
                    Spacer()
                    Button("完成并开始使用") {
                        model.markModelOnboardingDismissed()
                    }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                } else {
                    Button("暂不配置") {
                        model.markModelOnboardingDismissed()
                    }
                    .help("先以词库模式使用，之后随时可在「首选项 → 高级 → 模型」下载或导入")
                    Spacer()
                    Button("离线导入模型…") {
                        downloads.presentOfflineImportPanel()
                    }
                    .disabled(downloads.isBusy)
                    Button("在线下载全部模型") {
                        downloads.downloadMissingModels()
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(downloads.isBusy)
                    .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(22)
        .frame(width: 560)
    }
}
