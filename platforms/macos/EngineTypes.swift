// JSON mirror of hime-core's EngineResponse (SPEC §2.2).
//
// The Rust session owns all typing state; this Swift layer only decodes the
// per-keystroke response and renders it. Keep these fields in step with
// crates/hime-core/src/types.rs.

import Foundation

/// How one run of candidate text differs from the first candidate.
enum EngineDiffKind: String, Decodable {
    case equal
    case modified
    case deleted
    case inserted
}

/// One colored run of candidate text.
struct EngineDiffSpan: Decodable, Equatable {
    let text: String
    let kind: EngineDiffKind
}

/// One selectable entry in the candidate window.
struct EngineCandidate: Decodable, Equatable {
    /// Text committed when this candidate is selected.
    let text: String
    /// Short annotation the engine attaches to this entry: the remaining
    /// coding (`~d`) for a table prefix match, the active scheme's complete
    /// code for a 反查 result. Empty means nothing to draw.
    let comment: String
    /// Word-separated code split behind a whole-sentence or pinyin candidate.
    let code: String
    /// Diff runs relative to the first candidate; empty = one normal run.
    let spans: [EngineDiffSpan]

    /// The annotation drawn after the text. The shell only renders it; what it
    /// says is entirely the engine's decision (AGENTS.md §1).
    var panelNote: String { comment }
}

/// Visual classification of one run inside a Switchless live preview.
enum SwitchlessSegmentKind: String, Decodable, Equatable {
    case decoded
    case latin
    case protected
    case punctuation
    case unmatched
}

/// One color-coded segment inside a Switchless live preview.
struct SwitchlessPreviewSegment: Decodable, Equatable {
    let raw: String
    let display: String
    let kind: SwitchlessSegmentKind
}

/// Predicted conversion route when Convert is triggered.
enum SwitchlessRouteDecision: String, Decodable, Equatable {
    case local
    case byok
    case passthrough
}

/// Live non-intrusive Switchless preview snapshot emitted by Rust (`hime-core`).
struct SwitchlessPreview: Decodable, Equatable {
    let active: Bool
    let rawDraft: String
    let rawUtf16Len: Int
    let previewText: String
    let segments: [SwitchlessPreviewSegment]
    let candidates: [EngineCandidate]
    let route: SwitchlessRouteDecision
    let routeReason: String
    let hasUnmatched: Bool
    let canRevert: Bool
    let schemeLabel: String

    enum CodingKeys: String, CodingKey {
        case active
        case rawDraft = "raw_draft"
        case rawUtf16Len = "raw_utf16_len"
        case previewText = "preview_text"
        case segments
        case candidates
        case route
        case routeReason = "route_reason"
        case hasUnmatched = "has_unmatched"
        case canRevert = "can_revert"
        case schemeLabel = "scheme_label"
    }

    static let empty = SwitchlessPreview(
        active: false,
        rawDraft: "",
        rawUtf16Len: 0,
        previewText: "",
        segments: [],
        candidates: [],
        route: .passthrough,
        routeReason: "",
        hasUnmatched: false,
        canRevert: false,
        schemeLabel: ""
    )
}

/// Everything the shell needs to render after one keystroke.
struct EngineResponse: Decodable {
    let handled: Bool
    let commitText: String?
    /// Text already in the host that `commitText` replaces: the ASCII
    /// punctuation the engine released on the previous press, corrected to
    /// 中文标点 (SPEC §3.1). The shell replaces the characters before the
    /// caret only when they read exactly this, and inserts otherwise.
    let replaceText: String?
    /// Raw encoding as typed.
    let preedit: String
    /// Display line: the focused candidate's word-separated split when it
    /// covers the raw encoding, otherwise `preedit`.
    let codeLine: String
    /// Render `codeLine` in the candidate window instead of inline.
    let codeInWindow: Bool
    let candidates: [EngineCandidate]
    /// Zero-based focused candidate in `candidates`; Space commits it.
    let focus: Int
    /// One-based page number; 0 when no candidate stands.
    let page: Int
    /// Pages the retrieved window spans; 0 when no candidate stands.
    let pageCount: Int
    /// Optional non-intrusive Switchless live preview snapshot.
    let switchless: SwitchlessPreview?

    enum CodingKeys: String, CodingKey {
        case handled
        case commitText = "commit_text"
        case replaceText = "replace_text"
        case preedit
        case codeLine = "code_line"
        case codeInWindow = "code_in_window"
        case candidates
        case focus
        case page
        case pageCount = "page_count"
        case switchless
    }
}
