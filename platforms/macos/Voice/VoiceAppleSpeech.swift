// Hime macOS voice input — built-in Apple on-device Speech framework bridge
// (`SFSpeechRecognizer`) used when the user selects "Apple 系统语音识别" in the
// speech model picker. Works immediately with zero model download.

import AVFoundation
import Speech

final class VoiceAppleSpeech {
    private var recognizer: SFSpeechRecognizer?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var latestText: String = ""
    private var startedAt: Date = Date()
    private var finishCallback: ((Result<String, Error>, UInt64) -> Void)?
    private let lock = NSLock()
    private var finished = false

    static func authorizationStatus() -> SFSpeechRecognizerAuthorizationStatus {
        SFSpeechRecognizer.authorizationStatus()
    }

    static func requestAuthorization(completion: @escaping (Bool) -> Void) {
        SFSpeechRecognizer.requestAuthorization { status in
            DispatchQueue.main.async {
                completion(status == .authorized)
            }
        }
    }

    func start(
        languageCode: String,
        contextualStrings: [String],
        onPartial: @escaping (String) -> Void
    ) -> Result<Void, Error> {
        cancel()
        let locale = Self.locale(for: languageCode)
        guard let rec = SFSpeechRecognizer(locale: locale), rec.isAvailable else {
            let err = NSError(
                domain: "HimeVoiceAppleSpeech",
                code: -1,
                userInfo: [NSLocalizedDescriptionKey: "当前语言暂不可用系统语音识别，请下载本地 GGUF 模型或切换语言"]
            )
            return .failure(err)
        }
        let req = SFSpeechAudioBufferRecognitionRequest()
        req.shouldReportPartialResults = true
        if rec.supportsOnDeviceRecognition {
            req.requiresOnDeviceRecognition = true
        }
        if !contextualStrings.isEmpty {
            req.contextualStrings = Array(contextualStrings.prefix(100))
        }

        lock.lock()
        recognizer = rec
        request = req
        latestText = ""
        startedAt = Date()
        finished = false
        finishCallback = nil
        lock.unlock()

        let task = rec.recognitionTask(with: req) { [weak self] result, error in
            guard let self else { return }
            if let result {
                let text = result.bestTranscription.formattedString
                self.lock.lock()
                self.latestText = text
                let cb = result.isFinal ? self.finishCallback : nil
                let elapsed = UInt64(max(0, Date().timeIntervalSince(self.startedAt) * 1000))
                if result.isFinal {
                    self.finished = true
                    self.finishCallback = nil
                }
                self.lock.unlock()
                onPartial(text)
                if let cb {
                    cb(.success(text), elapsed)
                }
            } else if let error {
                self.lock.lock()
                let text = self.latestText
                let cb = self.finishCallback
                let elapsed = UInt64(max(0, Date().timeIntervalSince(self.startedAt) * 1000))
                self.finished = true
                self.finishCallback = nil
                self.lock.unlock()
                if let cb {
                    if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        cb(.success(text), elapsed)
                    } else {
                        cb(.failure(error), elapsed)
                    }
                }
            }
        }
        lock.lock()
        self.task = task
        lock.unlock()
        return .success(())
    }

    func appendMonoPCM(_ samples: [Float], sampleRate: UInt32) {
        guard !samples.isEmpty else { return }
        lock.lock()
        let req = request
        lock.unlock()
        guard let req,
              let format = AVAudioFormat(
                  commonFormat: .pcmFormatFloat32,
                  sampleRate: Double(sampleRate),
                  channels: 1,
                  interleaved: false
              ),
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count))
        else { return }
        buffer.frameLength = AVAudioFrameCount(samples.count)
        if let dst = buffer.floatChannelData?[0] {
            samples.withUnsafeBufferPointer { src in
                if let base = src.baseAddress {
                    dst.update(from: base, count: samples.count)
                }
            }
        }
        req.append(buffer)
    }

    func finish(completion: @escaping (Result<String, Error>, UInt64) -> Void) {
        lock.lock()
        let alreadyDone = finished
        let text = latestText
        let elapsed = UInt64(max(0, Date().timeIntervalSince(startedAt) * 1000))
        let req = request
        if !alreadyDone {
            finishCallback = completion
        }
        lock.unlock()

        if alreadyDone {
            completion(.success(text), elapsed)
            return
        }
        req?.endAudio()

        // Guard against stalls: resolve with best accumulated transcript after 1.6s.
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + 1.6) { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let cb = self.finishCallback
            let best = self.latestText
            let ms = UInt64(max(0, Date().timeIntervalSince(self.startedAt) * 1000))
            self.finishCallback = nil
            self.finished = true
            self.lock.unlock()
            if let cb {
                cb(.success(best), ms)
            }
        }
    }

    func cancel() {
        lock.lock()
        let t = task
        let r = request
        task = nil
        request = nil
        recognizer = nil
        finishCallback = nil
        finished = true
        latestText = ""
        lock.unlock()
        r?.endAudio()
        t?.cancel()
    }

    private static func locale(for code: String) -> Locale {
        switch code {
        case "zh", "auto", "": return Locale(identifier: "zh-CN")
        case "yue": return Locale(identifier: "yue-CN")
        case "en": return Locale(identifier: "en-US")
        case "ja": return Locale(identifier: "ja-JP")
        case "ko": return Locale(identifier: "ko-KR")
        case "fr": return Locale(identifier: "fr-FR")
        case "de": return Locale(identifier: "de-DE")
        case "es": return Locale(identifier: "es-ES")
        case "it": return Locale(identifier: "it-IT")
        case "pt": return Locale(identifier: "pt-BR")
        case "ru": return Locale(identifier: "ru-RU")
        default: return Locale(identifier: code)
        }
    }
}
