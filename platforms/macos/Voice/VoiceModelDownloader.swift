// Hime macOS voice input — GGUF speech model & Silero VAD downloader with
// streaming CryptoKit SHA-256 verification, real-time progress/rate, cancel,
// and offline local GGUF import via NSOpenPanel.

import Cocoa
import Combine
import CryptoKit
import UniformTypeIdentifiers

final class VoiceModelDownloader: NSObject, ObservableObject, URLSessionDownloadDelegate {
    static let shared = VoiceModelDownloader()

    @Published private(set) var isDownloading = false
    @Published private(set) var currentModelId: String?
    @Published private(set) var currentModelName: String = ""
    @Published private(set) var bytesWritten: Int64 = 0
    @Published private(set) var bytesExpected: Int64 = 0
    @Published private(set) var bytesPerSecond: Double = 0
    @Published private(set) var isVerifying = false
    @Published private(set) var statusMessage: String?
    @Published private(set) var errorMessage: String?

    var progress: Double {
        guard bytesExpected > 0 else { return 0 }
        return min(1.0, max(0.0, Double(bytesWritten) / Double(bytesExpected)))
    }

    private struct DownloadJob {
        let id: String
        let name: String
        let url: URL
        let destPath: String
        let expectedSha256: String
        let expectedBytes: UInt64
    }

    private let lock = NSLock()
    private var session: URLSession!
    private var activeTask: URLSessionDownloadTask?
    private var activeJob: DownloadJob?
    private var queue: [DownloadJob] = []
    private var lastSampleTime: TimeInterval = 0
    private var lastSampleBytes: Int64 = 0
    private var userCancelled = false
    private var onFinished: ((Bool, String?) -> Void)?

    private override init() {
        super.init()
        let cfg = URLSessionConfiguration.default
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.timeoutIntervalForRequest = 60
        cfg.timeoutIntervalForResource = 7200
        cfg.httpAdditionalHeaders = ["User-Agent": "Hime-Voice/0.2.1"]
        session = URLSession(configuration: cfg, delegate: self, delegateQueue: nil)
    }

    private static func isAllowedModelScopeURL(_ url: URL) -> Bool {
        guard url.scheme?.lowercased() == "https",
              let host = url.host?.lowercased()
        else { return false }
        return host == "modelscope.cn" || host.hasSuffix(".modelscope.cn")
    }

    /// Download a catalog model from ModelScope (and automatically queue Silero VAD v6.2 if not yet installed).
    func downloadModel(
        _ entry: VoiceModelStatusEntry,
        snapshot: VoiceModelsSnapshot,
        completion: ((Bool, String?) -> Void)? = nil
    ) {
        guard !isDownloading else { return }
        guard let url = URL(string: entry.downloadUrl), Self.isAllowedModelScopeURL(url) else {
            errorMessage = "下载地址无效（仅允许从魔搭社区 modelscope.cn 下载）"
            completion?(false, errorMessage)
            return
        }

        var jobs: [DownloadJob] = []
        if !snapshot.vadInstalled,
           let vadURL = URL(string: snapshot.vadDownloadUrl),
           Self.isAllowedModelScopeURL(vadURL) {
            jobs.append(DownloadJob(
                id: "silero_vad_v6_2",
                name: "Silero VAD v6.2（静音过滤）",
                url: vadURL,
                destPath: snapshot.vadPath,
                expectedSha256: snapshot.vadSha256,
                expectedBytes: snapshot.vadExpectedBytes
            ))
        }
        jobs.append(DownloadJob(
            id: entry.id,
            name: entry.name,
            url: url,
            destPath: entry.localPath,
            expectedSha256: entry.sha256,
            expectedBytes: entry.expectedBytes
        ))

        lock.lock()
        userCancelled = false
        queue = jobs
        onFinished = completion
        lock.unlock()

        DispatchQueue.main.async {
            self.isDownloading = true
            self.isVerifying = false
            self.errorMessage = nil
            self.statusMessage = nil
            self.startNextJob()
        }
    }

    func cancelDownload() {
        lock.lock()
        userCancelled = true
        queue.removeAll()
        let task = activeTask
        activeTask = nil
        activeJob = nil
        let cb = onFinished
        onFinished = nil
        lock.unlock()
        task?.cancel()
        DispatchQueue.main.async {
            self.isDownloading = false
            self.isVerifying = false
            self.currentModelId = nil
            self.currentModelName = ""
            self.bytesWritten = 0
            self.bytesExpected = 0
            self.bytesPerSecond = 0
            self.statusMessage = "已取消下载"
            cb?(false, "已取消下载")
        }
    }

    /// Present an NSOpenPanel to import a local `.gguf` / `.bin` speech model.
    func presentImportPanel(completion: @escaping (Bool, String?) -> Void) {
        let panel = NSOpenPanel()
        panel.title = "添加本地语音模型文件 (GGUF / GGML)"
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [
            UTType(filenameExtension: "gguf") ?? .data,
            UTType(filenameExtension: "bin") ?? .data,
        ]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        DispatchQueue.global(qos: .userInitiated).async {
            let res = VoiceFFI.registerCustomModel(path: url.path)
            DispatchQueue.main.async {
                completion(res.ok, res.error)
            }
        }
    }

    private func startNextJob() {
        lock.lock()
        if userCancelled || queue.isEmpty {
            let wasCancelled = userCancelled
            let cb = onFinished
            onFinished = nil
            activeJob = nil
            activeTask = nil
            lock.unlock()
            DispatchQueue.main.async {
                self.isDownloading = false
                self.isVerifying = false
                self.currentModelId = nil
                self.currentModelName = ""
                if !wasCancelled {
                    self.statusMessage = "语音模型已下载并校验完成"
                    cb?(true, nil)
                }
            }
            return
        }
        let job = queue.removeFirst()
        activeJob = job
        lastSampleTime = Date.timeIntervalSinceReferenceDate
        lastSampleBytes = 0
        let task = session.downloadTask(with: job.url)
        activeTask = task
        lock.unlock()

        DispatchQueue.main.async {
            self.currentModelId = job.id
            self.currentModelName = job.name
            self.bytesWritten = 0
            self.bytesExpected = Int64(job.expectedBytes)
            self.bytesPerSecond = 0
            self.isVerifying = false
            self.statusMessage = "正在下载 \(job.name)…"
        }
        task.resume()
    }

    // MARK: - URLSessionDownloadDelegate

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        let now = Date.timeIntervalSinceReferenceDate
        lock.lock()
        let dt = now - lastSampleTime
        var speed = bytesPerSecond
        if dt >= 0.35 {
            speed = Double(totalBytesWritten - lastSampleBytes) / dt
            lastSampleTime = now
            lastSampleBytes = totalBytesWritten
        }
        let fallbackExpected = Int64(activeJob?.expectedBytes ?? 0)
        lock.unlock()

        let expected = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : fallbackExpected
        DispatchQueue.main.async {
            self.bytesWritten = totalBytesWritten
            self.bytesExpected = expected
            self.bytesPerSecond = max(0, speed)
        }
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        lock.lock()
        guard let job = activeJob, !userCancelled else {
            lock.unlock()
            return
        }
        lock.unlock()

        if let http = downloadTask.response as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
            failDownload("从魔搭社区下载失败（HTTP \(http.statusCode)），请稍后重试")
            return
        }

        let destURL = URL(fileURLWithPath: job.destPath)
        let dirURL = destURL.deletingLastPathComponent()
        let tmpURL = dirURL.appendingPathComponent(".\(destURL.lastPathComponent).download")
        do {
            try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)
            try? FileManager.default.removeItem(at: tmpURL)
            try FileManager.default.moveItem(at: location, to: tmpURL)
        } catch {
            failDownload("写入模型文件失败：\(error.localizedDescription)")
            return
        }

        DispatchQueue.main.async {
            self.isVerifying = true
            self.statusMessage = "正在校验 \(job.name) 完整性…"
        }

        // Streaming SHA-256 verification
        if !job.expectedSha256.isEmpty {
            do {
                let actual = try Self.sha256File(url: tmpURL)
                if actual.lowercased() != job.expectedSha256.lowercased() {
                    try? FileManager.default.removeItem(at: tmpURL)
                    failDownload("模型 SHA-256 校验失败，请重试下载")
                    return
                }
            } catch {
                try? FileManager.default.removeItem(at: tmpURL)
                failDownload("校验模型失败：\(error.localizedDescription)")
                return
            }
        }

        do {
            try? FileManager.default.removeItem(at: destURL)
            try FileManager.default.moveItem(at: tmpURL, to: destURL)
            _ = VoiceFFI.verifyModel(job.id)
        } catch {
            try? FileManager.default.removeItem(at: tmpURL)
            failDownload("安装模型文件失败：\(error.localizedDescription)")
            return
        }

        startNextJob()
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard let error else { return }
        lock.lock()
        let cancelled = userCancelled
        lock.unlock()
        if cancelled || (error as NSError).code == NSURLErrorCancelled {
            return
        }
        failDownload("网络下载出错：\(error.localizedDescription)")
    }

    private func failDownload(_ message: String) {
        lock.lock()
        queue.removeAll()
        activeJob = nil
        activeTask = nil
        let cb = onFinished
        onFinished = nil
        lock.unlock()
        DispatchQueue.main.async {
            self.isDownloading = false
            self.isVerifying = false
            self.currentModelId = nil
            self.currentModelName = ""
            self.errorMessage = message
            self.statusMessage = nil
            cb?(false, message)
        }
    }

    private static func sha256File(url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while autoreleasepool(invoking: {
            let data = handle.readData(ofLength: 512 * 1024)
            if data.isEmpty { return false }
            hasher.update(data: data)
            return true
        }) {}
        let digest = hasher.finalize()
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}
