// Hime macOS Switchless mode — OpenAI-compatible & UnimeType short-v3 BYOK
// HTTP client (executes request plans constructed by Rust `hime-core`).

import Foundation

enum SwitchlessByokError: LocalizedError {
    case invalidURL(String)
    case cancelled
    case httpError(statusCode: Int, message: String)
    case emptyResponse
    case networkError(String)

    var errorDescription: String? {
        switch self {
        case .invalidURL(let url):
            return "API 地址无效：\(url)"
        case .cancelled:
            return "已取消转换"
        case .httpError(let code, let msg):
            return "API 错误 (HTTP \(code))：\(msg)"
        case .emptyResponse:
            return "API 返回空响应"
        case .networkError(let msg):
            return "无法连接 API：\(msg)"
        }
    }
}

final class SwitchlessByokClient {
    private static let idleRecycleSeconds: TimeInterval = 45.0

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
        cfg.timeoutIntervalForRequest = 30
        cfg.timeoutIntervalForResource = 60
        return URLSession(configuration: cfg)
    }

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
            || now.timeIntervalSince(lastRequestAt) >= Self.idleRecycleSeconds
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

    func cancel() {
        lock.lock()
        activeGeneration &+= 1
        let task = activeTask
        activeTask = nil
        lock.unlock()
        task?.cancel()
    }

    func execute(
        plan: SwitchlessHttpRequest,
        completion: @escaping (Result<String, SwitchlessByokError>) -> Void
    ) {
        guard let url = URL(string: plan.url) else {
            completion(.failure(.invalidURL(plan.url)))
            return
        }

        var req = URLRequest(url: url)
        req.httpMethod = plan.method
        req.cachePolicy = .reloadIgnoringLocalCacheData
        req.timeoutInterval = TimeInterval(max(3, min(60, plan.timeoutSeconds)))
        for header in plan.headers {
            req.setValue(header.value, forHTTPHeaderField: header.name)
        }
        req.httpBody = plan.body.data(using: .utf8)

        lock.lock()
        activeGeneration &+= 1
        let gen = activeGeneration
        let prev = activeTask
        activeTask = nil
        lock.unlock()
        prev?.cancel()

        runAttempt(request: req, generation: gen, attempt: 1, forceFresh: false, completion: completion)
    }

    private func runAttempt(
        request: URLRequest,
        generation: UInt64,
        attempt: Int,
        forceFresh: Bool,
        completion: @escaping (Result<String, SwitchlessByokError>) -> Void
    ) {
        let httpSession = acquireSession(forceFresh: forceFresh)
        var attemptReq = request
        if forceFresh {
            attemptReq.setValue("close", forHTTPHeaderField: "Connection")
        }

        let task = httpSession.dataTask(with: attemptReq) { data, response, error in
            self.lock.lock()
            let cancelled = (self.activeGeneration != generation)
            if !cancelled {
                self.activeTask = nil
            }
            self.lock.unlock()

            if cancelled {
                completion(.failure(.cancelled))
                return
            }

            if let err = error as NSError? {
                if err.domain == NSURLErrorDomain && err.code == NSURLErrorCancelled {
                    completion(.failure(.cancelled))
                    return
                }
                if attempt == 1 && VoiceOpenAIASR.isRetryableStaleConnectionError(err) {
                    self.runAttempt(
                        request: request,
                        generation: generation,
                        attempt: 2,
                        forceFresh: true,
                        completion: completion
                    )
                    return
                }
                completion(.failure(.networkError(err.localizedDescription)))
                return
            }

            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard let data, !data.isEmpty else {
                if (200..<300).contains(status) {
                    completion(.failure(.emptyResponse))
                } else {
                    completion(.failure(.httpError(
                        statusCode: status,
                        message: HTTPURLResponse.localizedString(forStatusCode: status)
                    )))
                }
                return
            }

            let rawString = String(data: data, encoding: .utf8) ?? ""
            guard (200..<300).contains(status) else {
                let msg = Self.extractErrorMessage(from: data)
                    ?? HTTPURLResponse.localizedString(forStatusCode: status)
                completion(.failure(.httpError(statusCode: status, message: msg)))
                return
            }

            completion(.success(rawString))
        }

        lock.lock()
        if activeGeneration != generation {
            lock.unlock()
            completion(.failure(.cancelled))
            return
        }
        activeTask = task
        lock.unlock()
        task.resume()
    }

    static func fetchModels(
        endpoint: String,
        apiKey: String,
        completion: @escaping (Result<VoiceOpenAIModelsProbeResult, SwitchlessByokError>) -> Void
    ) {
        let resolved = SwitchlessFFI.resolveUrls(endpoint: endpoint).modelsUrl
        guard !resolved.isEmpty, let url = URL(string: resolved) else {
            completion(.failure(.invalidURL(endpoint)))
            return
        }

        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.timeoutInterval = 10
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
                completion(.success(VoiceOpenAIModelsProbeResult(
                    models: [],
                    latencyMs: elapsedMs,
                    statusCode: status,
                    modelsEndpointMissing: true
                )))
                return
            }
            guard (200..<300).contains(status) else {
                let msg = extractErrorMessage(from: data)
                    ?? HTTPURLResponse.localizedString(forStatusCode: status)
                completion(.failure(.httpError(statusCode: status, message: msg)))
                return
            }
            let models = VoiceOpenAIASR.parseModelsList(data)
            completion(.success(VoiceOpenAIModelsProbeResult(
                models: models,
                latencyMs: elapsedMs,
                statusCode: status,
                modelsEndpointMissing: false
            )))
        }.resume()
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
            if let msg = obj["message"] as? String, !msg.isEmpty {
                return msg
            }
        }
        if let raw = String(data: data, encoding: .utf8) {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { return String(trimmed.prefix(240)) }
        }
        return nil
    }
}
