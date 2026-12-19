// Hime macOS voice input — OpenAI-compatible ASR HTTP client (`/v1/audio/transcriptions`
// and `/v1/models`), supporting local inference servers (such as mlx-serve, mlx-audio,
// vllm, whisper.cpp) as well as cloud OpenAI-compatible speech APIs.

import Foundation

struct VoiceOpenAITranscriptResult {
    let text: String
    let detectedLanguage: String?
}

struct VoiceOpenAIModelsProbeResult {
    let models: [String]
    let latencyMs: UInt64
    let statusCode: Int
    let modelsEndpointMissing: Bool
}

enum VoiceOpenAIASRError: LocalizedError {
    case invalidURL(String)
    case cancelled
    case httpError(statusCode: Int, message: String)
    case emptyResponse
    case networkError(String)

    var errorDescription: String? {
        switch self {
        case .invalidURL(let url):
            return "接口地址无效：\(url)"
        case .cancelled:
            return "已取消语音转写"
        case .httpError(let code, let message):
            return "API 错误 (HTTP \(code))：\(message)"
        case .emptyResponse:
            return "API 返回了空的转写结果"
        case .networkError(let msg):
            return "无法连接语音 API：\(msg)"
        }
    }
}

final class VoiceOpenAIASR {
    /// Proactively recycle the URLSession after this many seconds of inactivity so
    /// we never try to send a non-idempotent POST over a long-idle TCP/TLS socket.
    private static let idleSessionRecycleSeconds: TimeInterval = 45.0

    private let lock = NSLock()
    private var session: URLSession?
    private var lastRequestAt: Date = .distantPast
    private var activeTask: URLSessionDataTask?
    private var activeGeneration: UInt64 = 0

    deinit {
        session?.finishTasksAndInvalidate()
    }

    private static func makeEphemeralSession() -> URLSession {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.urlCache = nil
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.httpCookieStorage = nil
        cfg.httpShouldSetCookies = false
        cfg.httpShouldUsePipelining = false
        cfg.waitsForConnectivity = false
        cfg.timeoutIntervalForRequest = 60
        cfg.timeoutIntervalForResource = 320
        return URLSession(configuration: cfg)
    }

    /// Drop any pooled connections (e.g. after system sleep/wake).
    func resetSession() {
        lock.lock()
        let old = session
        session = nil
        lastRequestAt = .distantPast
        lock.unlock()
        old?.finishTasksAndInvalidate()
    }

    private func acquireSession(forceFresh: Bool) -> URLSession {
        lock.lock()
        let now = Date()
        let stale = forceFresh
            || session == nil
            || now.timeIntervalSince(lastRequestAt) >= Self.idleSessionRecycleSeconds
        let old = stale ? session : nil
        if stale {
            session = Self.makeEphemeralSession()
        }
        lastRequestAt = now
        let current = session!
        lock.unlock()
        old?.finishTasksAndInvalidate()
        return current
    }

    /// Errors typical of a pooled HTTP/1.1 or HTTP/2 connection that the server,
    /// NAT, or local proxy silently closed while idle. Safe to retry once on a
    /// brand-new socket for an audio transcription upload.
    static func isRetryableStaleConnectionError(_ error: NSError) -> Bool {
        guard error.domain == NSURLErrorDomain else { return false }
        switch error.code {
        case NSURLErrorNetworkConnectionLost,   // -1005: peer closed/RST pooled socket
             NSURLErrorCannotParseResponse,     // -1017: truncated/EOF header on stale socket
             NSURLErrorZeroByteResource:        // -1014: empty response from closed socket
            return true
        default:
            return false
        }
    }

    // MARK: - URL Normalization (mirrors crates/hime-voice/src/settings.rs)

    static func normalizedBaseURL(_ raw: String) -> String {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while s.hasSuffix("/") { s.removeLast() }
        if s.isEmpty { return "" }
        if !s.contains("://") {
            s = "http://\(s)"
        }
        return s
    }

    static func resolveTranscriptionsURL(_ raw: String) -> String {
        let base = normalizedBaseURL(raw)
        if base.isEmpty { return "" }
        if base.hasSuffix("/audio/transcriptions") { return base }
        if base.hasSuffix("/audio") { return "\(base)/transcriptions" }
        return isBareOrigin(base)
            ? "\(base)/v1/audio/transcriptions"
            : "\(base)/audio/transcriptions"
    }

    static func resolveModelsURL(_ raw: String) -> String {
        let base = normalizedBaseURL(raw)
        if base.isEmpty { return "" }
        if base.hasSuffix("/audio/transcriptions") {
            return String(base.dropLast("/audio/transcriptions".count)) + "/models"
        }
        if base.hasSuffix("/audio") {
            return String(base.dropLast("/audio".count)) + "/models"
        }
        if base.hasSuffix("/models") { return base }
        return isBareOrigin(base) ? "\(base)/v1/models" : "\(base)/models"
    }

    private static func isBareOrigin(_ url: String) -> Bool {
        guard let range = url.range(of: "://") else { return true }
        let rest = url[range.upperBound...]
        return !rest.contains("/")
    }

    // MARK: - 16 kHz Mono WAV Encoding & Silence Gate

    struct EncodedAudio {
        let wavData: Data
        let audioMs: UInt64
        let peakDbfs: Double
        let rmsDbfs: Double
        let isSilence: Bool
    }

    static func encodeWav16kMono(samples: [Float], sampleRate: UInt32) -> EncodedAudio {
        let targetRate: Double = 16_000.0
        guard !samples.isEmpty, sampleRate > 0 else {
            return EncodedAudio(wavData: Data(), audioMs: 0, peakDbfs: -120.0, rmsDbfs: -120.0, isSilence: true)
        }

        let resampled: [Float]
        if sampleRate == 16_000 {
            resampled = samples
        } else {
            let ratio = Double(sampleRate) / targetRate
            let outCount = max(1, Int((Double(samples.count) / ratio).rounded()))
            var out = [Float](repeating: 0, count: outCount)
            let lastIdx = samples.count - 1
            for i in 0..<outCount {
                let srcPos = Double(i) * ratio
                let idx = Int(srcPos)
                if idx >= lastIdx {
                    out[i] = samples[lastIdx]
                } else {
                    let frac = Float(srcPos - Double(idx))
                    out[i] = samples[idx] * (1.0 - frac) + samples[idx + 1] * frac
                }
            }
            resampled = out
        }

        let audioMs = UInt64((Double(resampled.count) * 1000.0 / targetRate).rounded())

        // DC-centered RMS & peak silence check so silent clips don't hit the API.
        var mean: Double = 0
        for s in resampled { mean += Double(s) }
        mean /= Double(resampled.count)

        var sumSq: Double = 0
        var peak: Double = 0
        for s in resampled {
            let centered = Double(s) - mean
            let a = abs(centered)
            if a > peak { peak = a }
            sumSq += centered * centered
        }
        let rms = sqrt(sumSq / Double(resampled.count))
        let peakDbfs = peak > 1e-9 ? 20.0 * log10(peak) : -120.0
        let rmsDbfs = rms > 1e-9 ? 20.0 * log10(rms) : -120.0
        let isSilence = audioMs < 120 || (peakDbfs < -50.0 && rmsDbfs < -56.0)

        // Encode standard 44-byte RIFF/WAVE 16-bit signed PCM little-endian.
        let dataBytes = resampled.count * 2
        var data = Data(capacity: 44 + dataBytes)
        func appendASCII(_ s: String) {
            data.append(contentsOf: s.utf8)
        }
        func appendLE32(_ v: UInt32) {
            var le = v.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }
        func appendLE16(_ v: UInt16) {
            var le = v.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }

        appendASCII("RIFF")
        appendLE32(UInt32(36 + dataBytes))
        appendASCII("WAVE")
        appendASCII("fmt ")
        appendLE32(16)            // PCM chunk size
        appendLE16(1)             // AudioFormat = PCM
        appendLE16(1)             // NumChannels = 1
        appendLE32(16_000)        // SampleRate = 16000
        appendLE32(16_000 * 2)    // ByteRate
        appendLE16(2)             // BlockAlign
        appendLE16(16)            // BitsPerSample
        appendASCII("data")
        appendLE32(UInt32(dataBytes))

        for s in resampled {
            let clamped = max(-1.0, min(1.0, s))
            let i16 = Int16(clamped * 32767.0)
            var le = i16.littleEndian
            withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
        }

        return EncodedAudio(
            wavData: data,
            audioMs: audioMs,
            peakDbfs: peakDbfs,
            rmsDbfs: rmsDbfs,
            isSilence: isSilence
        )
    }

    // MARK: - Transcription (`POST /audio/transcriptions`)

    func cancel() {
        lock.lock()
        activeGeneration &+= 1
        let task = activeTask
        activeTask = nil
        lock.unlock()
        task?.cancel()
    }

    func transcribe(
        wavData: Data,
        plan: VoiceOpenAIRequestPlan,
        completion: @escaping (Result<VoiceOpenAITranscriptResult, VoiceOpenAIASRError>, UInt64) -> Void
    ) {
        let urlStr = plan.transcriptionsUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: urlStr) else {
            completion(.failure(.invalidURL(urlStr)), 0)
            return
        }

        let boundary = "HimeVoiceBoundary-\(UUID().uuidString)"
        var body = Data()
        func appendField(_ name: String, value: String) {
            body.append(Data("--\(boundary)\r\n".utf8))
            body.append(Data("Content-Disposition: form-data; name=\"\(name)\"\r\n\r\n".utf8))
            body.append(Data("\(value)\r\n".utf8))
        }

        appendField("model", value: plan.model)
        appendField("response_format", value: "json")
        if let lang = plan.languageHint, !lang.isEmpty {
            appendField("language", value: lang)
        }
        if let prompt = plan.prompt, !prompt.isEmpty {
            appendField("prompt", value: prompt)
        }

        body.append(Data("--\(boundary)\r\n".utf8))
        body.append(Data("Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n".utf8))
        body.append(Data("Content-Type: audio/wav\r\n\r\n".utf8))
        body.append(wavData)
        body.append(Data("\r\n--\(boundary)--\r\n".utf8))

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.cachePolicy = .reloadIgnoringLocalCacheData
        let timeout = TimeInterval(max(5, min(300, plan.timeoutSeconds)))
        req.timeoutInterval = timeout
        req.setValue("multipart/form-data; boundary=\(boundary)", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        let key = plan.apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if !key.isEmpty {
            req.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }
        req.httpBody = body

        lock.lock()
        activeGeneration &+= 1
        let gen = activeGeneration
        let prevTask = activeTask
        activeTask = nil
        lock.unlock()
        prevTask?.cancel()

        let started = Date()
        let hostDesc = url.host ?? urlStr
        runTranscriptionAttempt(
            request: req,
            generation: gen,
            attempt: 1,
            forceFreshSession: false,
            startedAt: started,
            hostDesc: hostDesc,
            wavBytes: wavData.count,
            completion: completion
        )
    }

    private func runTranscriptionAttempt(
        request: URLRequest,
        generation: UInt64,
        attempt: Int,
        forceFreshSession: Bool,
        startedAt: Date,
        hostDesc: String,
        wavBytes: Int,
        completion: @escaping (Result<VoiceOpenAITranscriptResult, VoiceOpenAIASRError>, UInt64) -> Void
    ) {
        let httpSession = acquireSession(forceFresh: forceFreshSession)
        var attemptReq = request
        if forceFreshSession {
            attemptReq.setValue("close", forHTTPHeaderField: "Connection")
        }

        let task = httpSession.dataTask(with: attemptReq) { data, response, error in
            self.lock.lock()
            let cancelled = (self.activeGeneration != generation)
            if !cancelled {
                self.activeTask = nil
            }
            self.lock.unlock()

            let elapsedMs = UInt64(max(0, Date().timeIntervalSince(startedAt) * 1000))
            if cancelled {
                completion(.failure(.cancelled), elapsedMs)
                return
            }

            if let err = error as NSError? {
                if err.domain == NSURLErrorDomain && err.code == NSURLErrorCancelled {
                    completion(.failure(.cancelled), elapsedMs)
                    return
                }
                if attempt == 1 && Self.isRetryableStaleConnectionError(err) {
                    NSLog(
                        "Hime Voice: OpenAI ASR transient connection error (host=%@ code=%d), retrying with fresh socket",
                        hostDesc,
                        err.code
                    )
                    self.runTranscriptionAttempt(
                        request: request,
                        generation: generation,
                        attempt: 2,
                        forceFreshSession: true,
                        startedAt: startedAt,
                        hostDesc: hostDesc,
                        wavBytes: wavBytes,
                        completion: completion
                    )
                    return
                }
                NSLog(
                    "Hime Voice: OpenAI ASR network failure (host=%@ attempt=%d code=%d ms=%llu): %@",
                    hostDesc,
                    attempt,
                    err.code,
                    elapsedMs,
                    err.localizedDescription
                )
                completion(.failure(.networkError(err.localizedDescription)), elapsedMs)
                return
            }

            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard (200..<300).contains(status) else {
                let msg = Self.extractErrorMessage(from: data) ?? HTTPURLResponse.localizedString(forStatusCode: status)
                NSLog(
                    "Hime Voice: OpenAI ASR HTTP %d (host=%@ attempt=%d bytes=%d ms=%llu): %@",
                    status,
                    hostDesc,
                    attempt,
                    wavBytes,
                    elapsedMs,
                    msg
                )
                completion(.failure(.httpError(statusCode: status, message: msg)), elapsedMs)
                return
            }

            guard let data, !data.isEmpty else {
                NSLog("Hime Voice: OpenAI ASR empty body (host=%@ ms=%llu)", hostDesc, elapsedMs)
                completion(.failure(.emptyResponse), elapsedMs)
                return
            }

            if let parsed = Self.parseTranscriptionResponse(data) {
                NSLog(
                    "Hime Voice: OpenAI ASR ok (host=%@ attempt=%d bytes=%d ms=%llu chars=%d)",
                    hostDesc,
                    attempt,
                    wavBytes,
                    elapsedMs,
                    parsed.text.count
                )
                completion(.success(parsed), elapsedMs)
            } else {
                NSLog("Hime Voice: OpenAI ASR unparseable response (host=%@ ms=%llu)", hostDesc, elapsedMs)
                completion(.failure(.emptyResponse), elapsedMs)
            }
        }

        lock.lock()
        if activeGeneration != generation {
            lock.unlock()
            completion(.failure(.cancelled), UInt64(max(0, Date().timeIntervalSince(startedAt) * 1000)))
            return
        }
        activeTask = task
        lock.unlock()
        task.resume()
    }

    // MARK: - Model Discovery & Connectivity Test (`GET /models`)

    static func fetchModels(
        baseURL: String,
        apiKey: String,
        timeoutSeconds: TimeInterval = 10,
        completion: @escaping (Result<VoiceOpenAIModelsProbeResult, VoiceOpenAIASRError>) -> Void
    ) {
        let urlStr = resolveModelsURL(baseURL)
        guard let url = URL(string: urlStr), !urlStr.isEmpty else {
            completion(.failure(.invalidURL(baseURL)))
            return
        }

        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.timeoutInterval = max(3, timeoutSeconds)
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        let key = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if !key.isEmpty {
            req.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }

        let started = Date()
        let probeSession = makeEphemeralSession()
        probeSession.dataTask(with: req) { data, response, error in
            defer { probeSession.finishTasksAndInvalidate() }
            let elapsedMs = UInt64(max(0, Date().timeIntervalSince(started) * 1000))
            if let err = error as NSError? {
                completion(.failure(.networkError(err.localizedDescription)))
                return
            }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            if status == 404 || status == 405 {
                // Server is reachable, but does not implement /v1/models (common on minimal whisper servers).
                completion(.success(VoiceOpenAIModelsProbeResult(
                    models: [],
                    latencyMs: elapsedMs,
                    statusCode: status,
                    modelsEndpointMissing: true
                )))
                return
            }
            guard (200..<300).contains(status) else {
                let msg = extractErrorMessage(from: data) ?? HTTPURLResponse.localizedString(forStatusCode: status)
                completion(.failure(.httpError(statusCode: status, message: msg)))
                return
            }
            let models = parseModelsList(data)
            completion(.success(VoiceOpenAIModelsProbeResult(
                models: models,
                latencyMs: elapsedMs,
                statusCode: status,
                modelsEndpointMissing: false
            )))
        }.resume()
    }

    // MARK: - Response Parsing

    static func parseTranscriptionResponse(_ data: Data) -> VoiceOpenAITranscriptResult? {
        if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            let text = (obj["text"] as? String)
                ?? (obj["transcription"] as? String)
                ?? (obj["result"] as? String)
            if let text {
                let lang = (obj["language"] as? String)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                return VoiceOpenAITranscriptResult(
                    text: text,
                    detectedLanguage: (lang?.isEmpty == false) ? lang : nil
                )
            }
        }
        if let raw = String(data: data, encoding: .utf8) {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                return VoiceOpenAITranscriptResult(text: trimmed, detectedLanguage: nil)
            }
        }
        return nil
    }

    static func parseModelsList(_ data: Data?) -> [String] {
        guard let data,
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return [] }

        var ids: [String] = []
        if let list = obj["data"] as? [[String: Any]] {
            for item in list {
                if let id = item["id"] as? String, !id.isEmpty {
                    ids.append(id)
                }
            }
        } else if let list = obj["models"] as? [[String: Any]] {
            for item in list {
                if let id = (item["id"] as? String) ?? (item["name"] as? String), !id.isEmpty {
                    ids.append(id)
                }
            }
        } else if let list = obj["models"] as? [String] {
            ids.append(contentsOf: list.filter { !$0.isEmpty })
        }
        return Array(Set(ids)).sorted()
    }

    private static func extractErrorMessage(from data: Data?) -> String? {
        guard let data, !data.isEmpty else { return nil }
        if let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let err = obj["error"] as? [String: Any], let msg = err["message"] as? String, !msg.isEmpty {
                return msg
            }
            if let err = obj["error"] as? String, !err.isEmpty {
                return err
            }
            if let detail = obj["detail"] as? String, !detail.isEmpty {
                return detail
            }
            if let details = obj["detail"] as? [[String: Any]],
               let firstMsg = details.first?["msg"] as? String, !firstMsg.isEmpty {
                return firstMsg
            }
            if let msg = obj["message"] as? String, !msg.isEmpty {
                return msg
            }
        }
        if let raw = String(data: data, encoding: .utf8) {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                return String(trimmed.prefix(240))
            }
        }
        return nil
    }
}
