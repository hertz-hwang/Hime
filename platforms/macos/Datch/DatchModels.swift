// JSON mirrors of the Rust practice API (crates/hime-core/src/practice.rs).
// Decoding uses snake_case conversion, so names here stay camelCase.

import Foundation

struct DatchMark: Decodable {
    let start: Int
    let end: Int
    let kind: String
}

struct DatchCodeOption: Decodable, Identifiable {
    let code: String
    let select: Int
    /// The code as the engine wants it drawn: `code` plus a trailing `_`
    /// for the space key a 形码 scheme still needs after a code shorter
    /// than its declared `max_code`.
    let display: String

    var id: String { code }
}

struct DatchSegment: Decodable, Identifiable {
    let start: Int
    let end: Int
    /// The shortest spelling; this is what the article draws.
    let code: String
    let select: Int
    /// Every spelling the table lists, shortest first.
    let codes: [DatchCodeOption]
    /// `code` as drawn, space padding included.
    let display: String

    var id: Int { start }
}

struct DatchHint: Decodable, Identifiable {
    let text: String
    /// The shortest spelling, the same one the article shows.
    let code: String
    let select: Int
    /// Every spelling, shortest first; the panel draws them all on one line.
    let codes: [DatchCodeOption]
    /// `code` as drawn, space padding included.
    let display: String

    var id: String { "\(text)|\(code)|\(select)" }
}

struct DatchMetrics: Decodable {
    let typed: Int
    let errors: Int
    let speed: Double
    let keystroke: Double
    let codeLength: Double
    let idealLength: Double?
    let accuracy: Double
    let phraseRate: Double
    /// 键均速度当量: mean key-pair speed equivalent of the run's continuous
    /// keystrokes, unitless; nil before a second priced key was typed.
    let equivPerKey: Double?
    let usedMs: UInt64

    static let zero = DatchMetrics(typed: 0, errors: 0, speed: 0, keystroke: 0,
                                   codeLength: 0, idealLength: nil, accuracy: 0,
                                   phraseRate: 0, equivPerKey: nil, usedMs: 0)

    private init(typed: Int, errors: Int, speed: Double, keystroke: Double,
                 codeLength: Double, idealLength: Double?, accuracy: Double,
                 phraseRate: Double, equivPerKey: Double?, usedMs: UInt64) {
        self.typed = typed
        self.errors = errors
        self.speed = speed
        self.keystroke = keystroke
        self.codeLength = codeLength
        self.idealLength = idealLength
        self.accuracy = accuracy
        self.phraseRate = phraseRate
        self.equivPerKey = equivPerKey
        self.usedMs = usedMs
    }
}

struct DatchCriteria: Codable, Equatable {
    var enabled: Bool
    var speed: Double
    var keystroke: Double
    var accuracy: Double
    var targetCount: Int
    var action: String

    static let `default` = DatchCriteria(
        enabled: false,
        speed: 40.0,
        keystroke: 4.0,
        accuracy: 100.0,
        targetCount: 1,
        action: "random"
    )
}

struct DatchBook: Decodable, Identifiable, Equatable {
    let fileName: String
    let title: String
    let path: String
    let totalChars: Int
    let paragraphSize: Int
    let paragraphCount: Int
    let currentParagraph: Int
    let currentChars: Int
    let updated: Int64

    var id: String { fileName }
}

struct DatchSession: Decodable {
    let keys: UInt64
    let backspaces: UInt64
    let enters: UInt64
    let replaces: UInt64
    let phrases: UInt64
    let phraseChars: UInt64
    let selective: UInt64
    let pauses: UInt64
    let pauseMs: UInt64
    let left: UInt64
    let right: UInt64
    let balance: Double
    let keysByKey: [String: UInt64]

    static let zero = DatchSession(keys: 0, backspaces: 0, enters: 0, replaces: 0,
                                   phrases: 0, phraseChars: 0, selective: 0,
                                   pauses: 0, pauseMs: 0, left: 0, right: 0, balance: 0,
                                   keysByKey: [:])

    private init(keys: UInt64, backspaces: UInt64, enters: UInt64, replaces: UInt64,
                 phrases: UInt64, phraseChars: UInt64, selective: UInt64,
                 pauses: UInt64, pauseMs: UInt64, left: UInt64, right: UInt64, balance: Double,
                 keysByKey: [String: UInt64]) {
        self.keys = keys
        self.backspaces = backspaces
        self.enters = enters
        self.replaces = replaces
        self.phrases = phrases
        self.phraseChars = phraseChars
        self.selective = selective
        self.pauses = pauses
        self.pauseMs = pauseMs
        self.left = left
        self.right = right
        self.balance = balance
        self.keysByKey = keysByKey
    }
}

struct DatchToday: Decodable {
    let correct: UInt64
    let wrong: UInt64
    let chars: UInt64
    let totalChars: UInt64
    let days: UInt64
    let streak: UInt64
    let backspaces: UInt64
    let enters: UInt64
    let replaces: UInt64
    let phrases: UInt64
    let selective: UInt64
    let left: UInt64
    let right: UInt64
    let balance: Double
    let keys: [String: UInt64]

    static let zero = DatchToday(correct: 0, wrong: 0, chars: 0, totalChars: 0,
                                 days: 0, streak: 0, backspaces: 0, enters: 0,
                                 replaces: 0, phrases: 0, selective: 0, left: 0,
                                 right: 0, balance: 0, keys: [:])

    private init(correct: UInt64, wrong: UInt64, chars: UInt64, totalChars: UInt64,
                 days: UInt64, streak: UInt64, backspaces: UInt64, enters: UInt64,
                 replaces: UInt64, phrases: UInt64, selective: UInt64,
                 left: UInt64, right: UInt64, balance: Double,
                 keys: [String: UInt64]) {
        self.correct = correct
        self.wrong = wrong
        self.chars = chars
        self.totalChars = totalChars
        self.days = days
        self.streak = streak
        self.backspaces = backspaces
        self.enters = enters
        self.replaces = replaces
        self.phrases = phrases
        self.selective = selective
        self.left = left
        self.right = right
        self.balance = balance
        self.keys = keys
    }
}

struct DatchSnapshot: Decodable {
    let status: String
    let generation: UInt64
    let title: String
    let identity: Int
    /// 段 label quoted by a posted block's marker line (digits or letters);
    /// set only while the article is that one 段. The footer shows it in
    /// place of `identity`.
    let markerParagraph: String?
    let index: Int
    let count: Int
    let chars: Int
    let wrongTotal: Int
    let text: String
    let input: String
    let marks: [DatchMark]
    let segments: [DatchSegment]
    let hints: [DatchHint]
    let focus: Int
    let idealKeys: UInt64
    let idealLength: Double?
    let hasCoded: Bool
    let metrics: DatchMetrics
    let session: DatchSession
    let today: DatchToday
    let truncated: Bool
    let retry: Int
    let criteria: DatchCriteria
    let achievedCount: Int
    let message: String?

    var isFinished: Bool { status == "finished" }
    var isRunning: Bool { status == "running" }
    var isPaused: Bool { status == "paused" }
    var isReady: Bool { status == "ready" }
    var isEditable: Bool { status == "ready" || status == "running" || status == "paused" }
}

struct DatchRecord: Decodable, Identifiable {
    let id: UInt64
    let identity: Int
    let title: String
    let chars: Int
    let typed: Int
    let errors: Int
    let speed: Double
    let keystroke: Double
    let codeLength: Double
    let idealLength: Double
    let accuracy: Double
    let phraseChars: UInt64
    let phraseRate: Double
    let selective: UInt64
    let replaces: UInt64
    let backspaces: UInt64
    let enters: UInt64
    let balance: Double
    let left: UInt64
    let right: UInt64
    let keys: UInt64
    let usedMs: UInt64
    let pauses: UInt64
    let pauseMs: UInt64
    let equivPerKey: Double?
    let label: String?
    let retry: Int
    let finishedSecs: Int64
}

struct DatchRecordPage: Decodable {
    let total: Int
    let records: [DatchRecord]
}

struct DatchProgress: Decodable, Identifiable {
    let id: UInt64
    let title: String
    let index: Int
    let count: Int
    let done: Int
    let updated: Int64
    let preview: String
}

struct DatchResponse: Decodable {
    let ok: Bool
    let error: String?
    let state: DatchSnapshot?
    let finishedRecord: DatchRecord?
    let records: DatchRecordPage?
    let progress: [DatchProgress]?
    let books: [DatchBook]?
    let articlesDir: String?
    let title: String?
    let text: String?
    let table: String?
    let entries: Int?

    static func failure(_ message: String) -> DatchResponse {
        DatchResponse(ok: false, error: message, state: nil, finishedRecord: nil,
                      records: nil, progress: nil, books: nil, articlesDir: nil,
                      title: nil, text: nil, table: nil, entries: nil)
    }
}

struct DatchScheme: Decodable {
    let dir: String
    let path: String
    let table: String?
    let name: String
    let type: Int
    /// The scheme's declared code length (`max_code`); a 形码 scheme's
    /// shorter codes are space-padded in the hints and the ideal length.
    let maxCode: Int
}

/// Thin wrapper around `hime_practice`: one request in, one decoded answer.
struct DatchAPI {
    private static let decoder: JSONDecoder = {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }()

    func call(_ op: String, _ fields: [String: Any] = [:]) -> DatchResponse {
        var payload = fields
        payload["op"] = op
        guard let body = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: body, encoding: .utf8) else {
            return .failure("无法生成跟打请求")
        }
        let answer: String? = json.withCString { pointer in
            guard let raw = hime_practice(pointer) else { return nil }
            let text = String(cString: raw)
            hime_free_string(raw)
            return text
        }
        guard let answer,
              let data = answer.data(using: .utf8),
              let response = try? Self.decoder.decode(DatchResponse.self, from: data) else {
            return .failure("跟打引擎没有响应")
        }
        return response
    }
}
