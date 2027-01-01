// Hime input method — the "Hime 首选项" window.
//
// Layout: a sidebar listing the
// sections, a grouped form with the control right-aligned on each row and a
// grey caption inline after the row title. Pinned to the bottom of the sidebar,
// a 重新载入 footer (⌘R) re-scans the bundled and user scheme folders (SPEC §5.2)
// and reloads the current scheme's table and model; 高级 → 模型 shows the
// n-gram model status (`hime_model_status`) and specifies its path
// (`hime_set_model_path`).
//
// The engine owns every typing-behavior value (AGENTS.md §1): the scheme
// list, the scheme metadata and the engine Config all cross through
// hime_scan_schemes / hime_select_scheme / hime_get_config /
// hime_set_config, and this shell only mirrors them for display, replays the
// user's last request after a restart, and never keeps typing state. A
// scheme switch reloads that scheme's metadata defaults into both engine
// and panel; UserDefaults then stores the newly effective values. The
// candidate font size is a shell rendering detail and never crosses into
// the engine. The candidate layout does cross: the key model needs it to
// choose which arrow keys move the focused candidate.

import Cocoa
import Combine
import SwiftUI
import UniformTypeIdentifiers

/// Mirror of hime-core's `FuzzyPinyin` JSON.
struct FuzzyPinyinConfig: Codable, Equatable {
    var zZh: Bool = false
    var cCh: Bool = false
    var sSh: Bool = false
    var nL: Bool = false
    var hF: Bool = false
    var inIng: Bool = false
    var enEng: Bool = false
    var anAng: Bool = false

    enum CodingKeys: String, CodingKey {
        case zZh = "z_zh"
        case cCh = "c_ch"
        case sSh = "s_sh"
        case nL = "n_l"
        case hF = "h_f"
        case inIng = "in_ing"
        case enEng = "en_eng"
        case anAng = "an_ang"
    }
}

/// Mirror of hime-core's `Config` JSON (SPEC §2.3).
private struct EngineConfig: Codable, Equatable {
    var pageSize: Int
    var maxCodeLen: Int
    var codeType: Int
    var autoCommit: Bool
    var autoCommitLength: Int
    var commitNextCode: Int
    var asciiPunct: Int
    /// The scheme's `metadata.toml` switch: true while commits are learned
    /// and the learned model is blended into ranking (SPEC §7.7).
    var userNgram: Bool
    var englishPunctAfterAlnum: Bool
    var semicolonQuoteSelect: Bool
    var showCodeInWindow: Bool
    var verticalCandidates: Bool
    /// 双拼 encoding display (SPEC §8.5): true shows the converted 全拼.
    var shuangpinPreeditPinyin: Bool
    /// Smart typography: automatically insert a half-width space between CJK
    /// characters and ASCII letters/digits (`auto_space`).
    var autoSpace: Bool

    // Moran Shuangpin settings
    var shuangpinMode: String = "hybrid"
    var shuangpinFlykeys: Bool = true
    var shuangpinFuzzy: FuzzyPinyinConfig = FuzzyPinyinConfig()
    var shuangpinInflexible: Bool = false
    var shuangpinInjectFixedWords: Bool = true
    var shuangpinInjectFixedChars: Bool = false
    var shuangpinInjectPrioritize: String = "any"
    var shuangpinIjrq: Bool = true
    var shuangpinIjrqWord: Bool = false
    var shuangpinWordFilter: Bool = false
    var shuangpinAuxPosition: String = "any"
    var shuangpinAuxPriority: Bool = true
    var shuangpinSentencePriority: Bool = true
    var shuangpinCharPriority: Bool = false
    var shuangpinAuxHint: Bool = false
    var shuangpinQuickCodeHint: Bool = false
    var shuangpinQuickSymbols: Bool = false
    var shuangpinEnglish: Bool = true
    var shuangpinEmoji: Bool = true
    var shuangpinTraditional: Bool = false
    var shuangpinExtendedCharset: Bool = false
    var shuangpinChaifen: Bool = false
    var shuangpinPinyinHint: Bool = false
    var shuangpinUnicodeHint: Bool = false
    var shuangpinShorthands: Bool = false
    var shuangpinPinEnable: Bool = true
    var shuangpinSmartSemicolon: Bool = true

    enum CodingKeys: String, CodingKey {
        case pageSize = "page_size"
        case maxCodeLen = "max_code_len"
        case codeType = "code_type"
        case autoCommit = "auto_commit"
        case autoCommitLength = "auto_commit_length"
        case commitNextCode = "commit_next_code"
        case asciiPunct = "ascii_punct"
        case userNgram = "user_ngram"
        case englishPunctAfterAlnum = "english_punct_after_alnum"
        case semicolonQuoteSelect = "semicolon_quote_select"
        case showCodeInWindow = "show_code_in_window"
        case verticalCandidates = "vertical_candidates"
        case shuangpinPreeditPinyin = "shuangpin_preedit_pinyin"
        case autoSpace = "auto_space"
        case shuangpinMode = "shuangpin_mode"
        case shuangpinFlykeys = "shuangpin_flykeys"
        case shuangpinFuzzy = "shuangpin_fuzzy"
        case shuangpinInflexible = "shuangpin_inflexible"
        case shuangpinInjectFixedWords = "shuangpin_inject_fixed_words"
        case shuangpinInjectFixedChars = "shuangpin_inject_fixed_chars"
        case shuangpinInjectPrioritize = "shuangpin_inject_prioritize"
        case shuangpinIjrq = "shuangpin_ijrq"
        case shuangpinIjrqWord = "shuangpin_ijrq_word"
        case shuangpinWordFilter = "shuangpin_word_filter"
        case shuangpinAuxPosition = "shuangpin_aux_position"
        case shuangpinAuxPriority = "shuangpin_aux_priority"
        case shuangpinSentencePriority = "shuangpin_sentence_priority"
        case shuangpinCharPriority = "shuangpin_char_priority"
        case shuangpinAuxHint = "shuangpin_aux_hint"
        case shuangpinQuickCodeHint = "shuangpin_quick_code_hint"
        case shuangpinQuickSymbols = "shuangpin_quick_symbols"
        case shuangpinEnglish = "shuangpin_english"
        case shuangpinEmoji = "shuangpin_emoji"
        case shuangpinTraditional = "shuangpin_traditional"
        case shuangpinExtendedCharset = "shuangpin_extended_charset"
        case shuangpinChaifen = "shuangpin_chaifen"
        case shuangpinPinyinHint = "shuangpin_pinyin_hint"
        case shuangpinUnicodeHint = "shuangpin_unicode_hint"
        case shuangpinShorthands = "shuangpin_shorthands"
        case shuangpinPinEnable = "shuangpin_pin_enable"
        case shuangpinSmartSemicolon = "shuangpin_smart_semicolon"
    }
}

/// One entry of the `hime_scan_schemes` JSON array (SPEC §6). Only the
/// fields the panel displays are decoded; unknown keys are ignored.
/// Internal (not private) because the internal model exposes it.
struct SchemeInfo: Codable, Identifiable, Equatable {
    /// Folder name; the stable id persisted in UserDefaults.
    let dir: String
    /// Absolute folder path handed to hime_select_scheme.
    let path: String
    let name: String
    let describe: String
    let author: String

    var id: String { dir }
}

/// Mirror of the `hime_model_status` JSON (SPEC §6): the n-gram model state
/// for the 模型 page. Internal because the internal model exposes it.
struct ModelStatus: Codable, Equatable {
    /// The loaded engine decodes with the model (a 形码整句 scheme is up) —
    /// the panel shows this as onAir / offLine.
    let online: Bool
    /// The panel-specified model path (`hime_set_model_path`), when set.
    let overridePath: String?
    /// `<data-dir>/sentence-ngram.hng`, when the data folder resolves.
    let defaultPath: String?
    /// The file the engine loaded, or the one discovery resolves today.
    let path: String?
    /// Why no model is usable; absent when the file loaded.
    let error: String?
    /// Model file modification time in Unix seconds.
    let modifiedSecs: Int64?
    /// HFNGMF header diagnostics; absent when no file loaded.
    let info: NgramModelInfo?

    enum CodingKeys: String, CodingKey {
        case online
        case overridePath = "override_path"
        case defaultPath = "default_path"
        case path
        case error
        case modifiedSecs = "modified_secs"
        case info
    }
}

/// The `info` object of `hime_model_status`: the HFNGMF v1 header fields of
/// a loaded model (SPEC §7.1).
struct NgramModelInfo: Codable, Equatable {
    let format: String
    let headerVersion: Int
    let order: Int
    let vocab: Int
    let hotLimit: Int
    let biRows: Int
    let triRows: Int
    let codeBits: Int
    let codeRangeOct: Int
    let fileBytes: Int64
    let buildId: String
    let meta: String

    enum CodingKeys: String, CodingKey {
        case format
        case headerVersion = "header_version"
        case order
        case vocab
        case hotLimit = "hot_limit"
        case biRows = "bi_rows"
        case triRows = "tri_rows"
        case codeBits = "code_bits"
        case codeRangeOct = "code_range_oct"
        case fileBytes = "file_bytes"
        case buildId = "build_id"
        case meta
    }
}

/// The `info` object of `hime_user_ngram_status` / `hime_user_ngram_query`
/// (SPEC §7.7): the learned model's statistics and the file's on-disk state.
struct UserNgramInfo: Codable, Equatable {
    let format: String
    /// What the row masses mean (`counts`).
    let storage: String
    let path: String
    let exists: Bool
    let fileBytes: Int64
    let modifiedSecs: Int64?
    let unigrams: Int
    let bigrams: Int
    let trigrams: Int
    let vocab: Int
    let unigramTotal: Int64
    let builtUnixtime: Int64
    /// Why the file could not be read; writes stay blocked until a clear.
    let error: String?

    enum CodingKeys: String, CodingKey {
        case format
        case storage
        case path
        case exists
        case fileBytes = "file_bytes"
        case modifiedSecs = "modified_secs"
        case unigrams
        case bigrams
        case trigrams
        case vocab
        case unigramTotal = "unigram_total"
        case builtUnixtime = "built_unixtime"
        case error
    }
}

/// Mirror of `hime_user_ngram_status` (SPEC §7.7).
struct UserNgramStatus: Codable, Equatable {
    /// The selected scheme learns and blends the model.
    let active: Bool
    let path: String
    let folder: String?
    let info: UserNgramInfo?

    enum CodingKeys: String, CodingKey {
        case active
        case path
        case folder
        case info
    }
}

/// One row of `hime_user_ngram_query` (SPEC §7.7). `total` is the context's
/// own count, so a row can render `count / total`.
struct UserNgramEntry: Codable, Equatable, Identifiable {
    let scope: String
    let key: String
    let prev2: String
    let prev: String
    let text: String
    let count: Int64
    let total: Int64

    var id: String { key }

    /// The n-gram as typed: context characters then the counted one.
    var phrase: String { prev2 + prev + text }
}

/// The answer to a `hime_user_ngram_query`, with the model's statistics so
/// one round trip refreshes both the rows and the status block.
struct UserNgramQueryResult: Codable, Equatable {
    let scope: String
    let total: Int
    let entries: [UserNgramEntry]
    let info: UserNgramInfo
}

/// Mirror of `hime_rerank_status` (SPEC §7.3/§7.7, plan Phase 2 items 2/3):
/// the whole-sentence rerank assets the 整句重排 page shows. Every field is
/// observational; nothing here changes the engine.
struct RerankStatus: Codable, Equatable {
    let delta4: Delta4Status
    let wordLm: WordLmStatus?
    let wordEdges: WordEdgesStatus?
    let cacheLm: CacheLmStatus

    enum CodingKeys: String, CodingKey {
        case delta4
        case wordLm = "word_lm"
        case wordEdges = "word_edges"
        case cacheLm = "cache_lm"
    }
}

/// Optional word-level HFNGMF v2 (`.hwng`) model state.
struct WordLmStatus: Codable, Equatable {
    let enabled: Bool
    let path: String?
    let loaded: Bool
    let error: String?
    let info: WordLmInfo?
}

/// Header summary of a mapped `.hwng` word model.
struct WordLmInfo: Codable, Equatable {
    let format: String
    let order: Int
    let vocab: Int
    let hotLimit: Int
    let biRows: Int
    let triRows: Int
    let quantBits: Int
    let bytes: Int64
    let beta: Double
    let buildId: String

    enum CodingKeys: String, CodingKey {
        case format
        case order
        case vocab
        case hotLimit = "hot_limit"
        case biRows = "bi_rows"
        case triRows = "tri_rows"
        case quantBits = "quant_bits"
        case bytes
        case beta
        case buildId = "build_id"
    }
}

/// The char 4-gram delta table (`.h4d`) state.
struct Delta4Status: Codable, Equatable {
    /// False when `HIME_DELTA4=none` switched the rerank off.
    let enabled: Bool
    /// The file override/discovery resolves, whether or not it exists.
    let path: String?
    /// Whether this process has mapped the table (it loads lazily on the
    /// first sentence decode).
    let loaded: Bool
    /// Why nothing is mapped, when `info` is nil.
    let error: String?
    let info: Delta4Info?

    enum CodingKeys: String, CodingKey {
        case enabled
        case path
        case loaded
        case error
        case info
    }
}

/// Header summary of a mapped `.h4d` table.
struct Delta4Info: Codable, Equatable {
    let vocab: Int
    let entries: Int
    let bytes: Int64
    let beta: Double
}

/// The selected scheme's sentence word graph.
struct WordEdgesStatus: Codable, Equatable {
    /// True exactly for a 形码整句 scheme (the graph is the candidate source).
    let active: Bool
    let entries: Int
    let wordEdges: Int
    let fromSidecar: Bool
    let hasAssociation: Bool
    let maxCodeLength: Int
    let source: String?

    enum CodingKeys: String, CodingKey {
        case active
        case entries
        case wordEdges = "word_edges"
        case fromSidecar = "from_sidecar"
        case hasAssociation = "has_association"
        case maxCodeLength = "max_code_length"
        case source
    }
}

/// The session Cache LM: configuration plus the live readout of the newest
/// session's character window.
struct CacheLmStatus: Codable, Equatable {
    /// A session of the selected scheme holds a cache.
    let active: Bool
    /// `HIME_CACHE_LM` did not disable the term.
    let enabled: Bool
    let window: Int
    let maxTracked: Int
    let bonus: Double
    /// Distinct tracked characters in the newest session's window.
    let characters: Int
    /// Total occurrences in that window.
    let total: Int
    /// The most frequent tracked characters, highest first.
    let top: [CacheLmRow]

    enum CodingKeys: String, CodingKey {
        case active
        case enabled
        case window
        case maxTracked = "max_tracked"
        case bonus
        case characters
        case total
        case top
    }
}

struct CacheLmRow: Codable, Equatable, Identifiable {
    let char: String
    let count: Int

    var id: String { char }
}

/// Mirror of `hime_eval_status` (SPEC §11): what the 测评 page may score.
struct EvalStatus: Codable, Equatable {
    /// The corpus file, or nil when no copy was found.
    let corpus: String?
    /// Sentences in it, or nil when it could not be read.
    let corpusLines: Int?
    /// The n-gram model the run would use.
    let model: String?
    /// Whole-sentence schemes only (全拼, 形码整句).
    let schemes: [EvalScheme]

    enum CodingKeys: String, CodingKey {
        case corpus
        case corpusLines = "corpus_lines"
        case model
        case schemes
    }
}

/// One scheme the evaluation can score.
struct EvalScheme: Codable, Equatable, Identifiable {
    let dir: String
    let name: String
    let codeType: Int

    var id: String { dir }

    enum CodingKeys: String, CodingKey {
        case dir
        case name
        case codeType = "code_type"
    }

    /// The scheme family as the page shows it.
    var kindLabel: String {
        switch codeType {
        case 0: return "全拼"
        case 1: return "双拼"
        case 3: return "形码整句"
        default: return "形码"
        }
    }
}

/// The answer to `hime_eval_run` (SPEC §11).
struct EvalResult: Codable, Equatable, Identifiable {
    let scheme: String
    let name: String
    let codeType: Int
    let total: Int
    let unencodable: Int
    let top1: Int
    let top5: Int
    let topAny: Int
    let top1Percent: Double
    let top5Percent: Double
    let topAnyPercent: Double
    let meanKeysPerChar: Double
    /// 键均当量 over the encodable sentences; nil when no key pair was priced.
    let meanEquivPerKey: Double?
    /// Encoded sentences whose first candidate is not the expected text: the
    /// rows `hime_eval_export` writes for this result.
    let misses: Int
    let model: String
    let corpus: String
    let unencodableExamples: [String]

    var id: String { scheme }

    enum CodingKeys: String, CodingKey {
        case scheme
        case name
        case codeType = "code_type"
        case total
        case unencodable
        case top1
        case top5
        case topAny = "top_any"
        case top1Percent = "top1_percent"
        case top5Percent = "top5_percent"
        case topAnyPercent = "top_any_percent"
        case meanKeysPerChar = "mean_keys_per_char"
        case meanEquivPerKey = "mean_equiv_per_key"
        case misses
        case model
        case corpus
        case unencodableExamples = "unencodable_examples"
    }
}

/// The answer to `hime_eval_export` (SPEC §11): the file that was written and
/// how many 错句 rows it holds.
struct EvalExport: Codable, Equatable {
    let path: String
    let misses: Int
}

/// Mirror of `hime_typing_stats` (SPEC §9): the daily counters, the run
/// averages, the first-choice rate and the per-scheme key histograms.
struct TypingStatsInfo: Codable, Equatable {
    let path: String
    let exists: Bool
    let fileBytes: Int64
    let modifiedSecs: Int64?
    let activeScheme: String
    let error: String?
    let firstDay: String?
    let chars: CharTotals
    let speed: SpeedStats
    let firstChoice: FirstChoiceStats
    let keyboard: KeyboardStats
    let keyboards: [KeyboardStats]
    let days: [DayChars]

    enum CodingKeys: String, CodingKey {
        case path
        case exists
        case fileBytes = "file_bytes"
        case modifiedSecs = "modified_secs"
        case activeScheme = "active_scheme"
        case error
        case firstDay = "first_day"
        case chars
        case speed
        case firstChoice = "first_choice"
        case keyboard
        case keyboards
        case days
    }
}

struct CharTotals: Codable, Equatable {
    let total: Int64
    let today: Int64
    let week: Int64
    let month: Int64
    let year: Int64
}

struct SpeedStats: Codable, Equatable {
    let runs: Int64
    let chars: Int64
    let keys: Int64
    let millis: Int64
    let charsPerMin: Double
    let keysPerSec: Double
    let codeLength: Double

    enum CodingKeys: String, CodingKey {
        case runs
        case chars
        case keys
        case millis
        case charsPerMin = "chars_per_min"
        case keysPerSec = "keys_per_sec"
        case codeLength = "code_length"
    }
}

struct FirstChoiceStats: Codable, Equatable {
    let selections: Int64
    let preferred: Int64
    let rate: Double
}

struct DayChars: Codable, Equatable, Identifiable {
    let date: String
    let chars: Int64

    var id: String { date }
}

/// One finger's share of a scheme's recorded keys.
struct FingerShare: Codable, Equatable, Identifiable {
    let id: String
    let name: String
    let hand: String
    let count: Int64
}

/// One scheme's keyboard heat map (SPEC §9). Key names are canonical: the
/// character for printable keys (letters lowercase), `Space`, `Backspace`,
/// `Enter`, `Escape`, `Tab`, `Left` / `Up` / `Right` / `Down`.
struct KeyboardStats: Codable, Equatable, Identifiable {
    let scheme: String
    let total: Int64
    let left: Int64
    let right: Int64
    let thumb: Int64
    let balance: Double
    let keys: [String: Int64]
    let fingers: [FingerShare]

    var id: String { scheme }

    /// Presses of one canonical key name.
    func count(_ key: String) -> Int64 { keys[key] ?? 0 }
}

/// The persisted preferences. Reading them is the shell's job only; the
/// engine keeps its own clamped copy (SPEC_MACOS §5).
final class PreferencesModel: ObservableObject {
    static let shared = PreferencesModel()

    /// Discovered schemes for the 方案码表 picker, and the selected folder.
    @Published private(set) var schemes: [SchemeInfo] = []
    @Published private(set) var schemeDir: String = ""

    /// Candidates per page; digit keys `1`-`N` select them.
    @Published var pageSize: Int { didSet { settingChanged() } }
    /// Maximum letters in one encoding (`max_code`).
    @Published var maxCodeLen: Int { didSet { settingChanged() } }
    /// 编码类型: 0 全拼 / 1 双拼 / 2 形码 / 3 形码整句 (`type`). Owned by the
    /// scheme metadata; the panel only mirrors the engine's value.
    @Published private(set) var codeType: Int

    /// The scheme's `user_ngram` switch (SPEC §7.7): true while the selected
    /// scheme learns commits and blends the learned model into ranking.
    /// Scheme metadata, so it is mirrored and read-only here.
    @Published private(set) var userNgram: Bool

    /// Panel label for `codeType`.
    var codeTypeName: String {
        switch codeType {
        case 0: return "全拼"
        case 1: return "双拼"
        case 3: return "形码整句"
        default: return "形码"
        }
    }
    /// 形码整句 (`code_type = 3`). The word-code knobs — `max_code`,
    /// `auto_commit_length`, `commit_next_code` — are inert under it, so the
    /// panel greys them out; `auto_commit` stays live as the sentence
    /// auto-commit switch (SPEC §7.6).
    var isSentence: Bool { codeType == 3 }
    /// 双拼 (`code_type = 1`). The 双拼显示全拼 & 飞键 knobs are inert under
    /// other code types, so the UI disables them outside 双拼.
    var isShuangpin: Bool { codeType == 1 }
    /// 全拼 (`code_type = 0`).
    var isQuanpin: Bool { codeType == 0 }
    /// 拼音系方案（全拼或双拼）：共用魔然辅助码、简快码、置顶与内建工具集。
    var isPinyinFamily: Bool { codeType == 0 || codeType == 1 }
    /// Commit a unique candidate automatically (`auto_commit`).
    @Published var autoCommit: Bool { didSet { settingChanged() } }
    /// Code length auto-commit needs (`auto_commit_length`).
    @Published var autoCommitLength: Int { didSet { settingChanged() } }
    /// N-th-letter overflow commit; 0 = off (`commit_next_code`).
    @Published var commitNextCode: Int { didSet { settingChanged() } }
    /// Punctuation output (`ascii_punct`): 0 英文标点 / 1 中文标点.
    @Published var asciiPunct: Int { didSet { settingChanged() } }
    /// Keep the first punctuation after letters/digits in English
    /// (`english_punct_after_alnum`), the 12:30 case.
    @Published var englishPunctAfterAlnum: Bool { didSet { settingChanged() } }
    /// `;` / `'` select the 2nd / 3rd candidate while one stands
    /// (`semicolon_quote_select`).
    @Published var semicolonQuoteSelect: Bool { didSet { settingChanged() } }
    /// Show the encoding in the candidate window (`show_code_in_window`)
    /// instead of inline in the input field.
    @Published var showCodeInWindow: Bool { didSet { settingChanged() } }
    /// Point size of the candidate text; applied when the panel renders.
    @Published var candidateFontSize: Double { didSet { persist() } }
    /// Candidate window orientation: `false` lays candidates out in a single
    /// horizontal row, `true` stacks them in a vertical column. The engine
    /// receives it (`vertical_candidates`) because the key model follows the
    /// layout: horizontal candidates move focus with Left/Right, vertical
    /// ones with Up/Down. `HimeInputController` still hands it to the panel on
    /// every response (SPEC_MACOS §3.2/§5).
    @Published var verticalCandidates: Bool { didSet { settingChanged() } }
    /// What the 双拼 composition shows (`shuangpin_preedit_pinyin`): true the
    /// converted 全拼, false (the default) the raw keys as typed (SPEC §8.5).
    /// Under 全拼/形码 schemes the engine ignores it; the panel greys the row.
    @Published var shuangpinPreeditPinyin: Bool { didSet { settingChanged() } }
    /// Automatically insert half-width spaces between CJK characters and ASCII
    /// letters or digits (`auto_space`). Enabled by default.
    @Published var autoSpace: Bool { didSet { settingChanged() } }

    // MARK: - Moran Shuangpin settings
    @Published var shuangpinMode: String { didSet { settingChanged() } }
    @Published var shuangpinFlykeys: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyZZh: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyCCh: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzySSh: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyNL: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyHF: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyInIng: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyEnEng: Bool { didSet { settingChanged() } }
    @Published var shuangpinFuzzyAnAng: Bool { didSet { settingChanged() } }
    @Published var shuangpinInflexible: Bool { didSet { settingChanged() } }
    @Published var shuangpinInjectFixedWords: Bool { didSet { settingChanged() } }
    @Published var shuangpinInjectFixedChars: Bool { didSet { settingChanged() } }
    @Published var shuangpinInjectPrioritize: String { didSet { settingChanged() } }
    @Published var shuangpinIjrq: Bool { didSet { settingChanged() } }
    @Published var shuangpinIjrqWord: Bool { didSet { settingChanged() } }
    @Published var shuangpinWordFilter: Bool { didSet { settingChanged() } }
    @Published var shuangpinAuxPosition: String { didSet { settingChanged() } }
    @Published var shuangpinAuxPriority: Bool { didSet { settingChanged() } }
    @Published var shuangpinSentencePriority: Bool { didSet { settingChanged() } }
    @Published var shuangpinCharPriority: Bool { didSet { settingChanged() } }
    @Published var shuangpinAuxHint: Bool { didSet { settingChanged() } }
    @Published var shuangpinQuickCodeHint: Bool { didSet { settingChanged() } }
    @Published var shuangpinQuickSymbols: Bool { didSet { settingChanged() } }
    @Published var shuangpinEnglish: Bool { didSet { settingChanged() } }
    @Published var shuangpinEmoji: Bool { didSet { settingChanged() } }
    @Published var shuangpinTraditional: Bool { didSet { settingChanged() } }
    @Published var shuangpinExtendedCharset: Bool { didSet { settingChanged() } }
    @Published var shuangpinChaifen: Bool { didSet { settingChanged() } }
    @Published var shuangpinPinyinHint: Bool { didSet { settingChanged() } }
    @Published var shuangpinUnicodeHint: Bool { didSet { settingChanged() } }
    @Published var shuangpinShorthands: Bool { didSet { settingChanged() } }
    @Published var shuangpinPinEnable: Bool { didSet { settingChanged() } }
    @Published var shuangpinSmartSemicolon: Bool { didSet { settingChanged() } }

    /// `hime_model_status` mirror for the 模型 page (SPEC §7.5); refreshed
    /// at startup, on scheme switches, on reload and when the page appears.
    @Published private(set) var modelStatus: ModelStatus?

    /// `hime_models_status` mirror for the official ModelScope catalog
    /// (`sentence-ngram.hng2` + `sentence-delta4.h4d` + `word-ngram.hwng`).
    /// Drives first-use onboarding and the 高级 → 模型 download / offline-import UI.
    /// missing-model detection, online download, and offline import.
    @Published private(set) var modelsStatus: ModelsStatus?

    /// Presents the first-use model setup sheet when models are missing.
    @Published var showingModelOnboarding: Bool = false

    /// `hime_user_ngram_status` mirror for 高级 → 用户模型 (SPEC §7.7);
    /// refreshed on appear, once a second while the page is visible, and
    /// after every edit.
    @Published private(set) var userModelStatus: UserNgramStatus?

    /// `hime_eval_status` mirror for 高级 → 整句测评 (SPEC §11): the corpus,
    /// the model and the schemes the page may score.
    @Published private(set) var evalStatus: EvalStatus?

    /// `hime_rerank_status` mirror for 高级 → 整句重排 (SPEC §7.3/§7.7): the
    /// delta 4-gram table, the scheme's word-edge graph and the session Cache
    /// LM. Refreshed on appear and on scheme switches/reloads.
    @Published private(set) var rerankStatus: RerankStatus?

    /// Results of the current 测评 session, keyed by scheme folder. A run
    /// takes seconds, so each scheme's row fills in as it finishes.
    @Published private(set) var evalResults: [String: EvalResult] = [:]

    /// Scheme folder currently being scored, so its row can show a spinner.
    @Published private(set) var evalRunning: String?

    /// Scheme folder whose 错句 file is being written. The engine may have to
    /// score the corpus first, so this is not instantaneous.
    @Published private(set) var evalExporting: String?

    /// The 错句 file written per scheme, so the card can point at it again.
    @Published private(set) var evalExported: [String: EvalExport] = [:]

    /// A failure the page shows verbatim (missing corpus, unreadable model).
    @Published private(set) var evalError: String?

    /// `hime_typing_stats` mirror for 高级 → 数据指标 and 键盘用指 (SPEC §9);
    /// refreshed when either page appears and after every commit typed in
    /// this window's frames.
    @Published private(set) var typingStats: TypingStatsInfo?

    /// The scheme whose keyboard histogram 键盘用指 draws; empty follows
    /// whichever scheme is active. Shell display state only — the counts and
    /// the finger map stay in the engine.
    @Published var keyboardSchemeChoice: String = ""

    /// Whether 键盘热力 draws and shades Backspace and Enter. Their counts
    /// dwarf the encoding keys, so they stay out of the heat scale by default.
    /// Shell display state only — the engine records them either way.
    @Published var keyboardShowsEditKeys: Bool = false

    /// Drives the live refresh of the 用户模型 page; nil otherwise.
    private var userModelRefreshTimer: Timer?

    /// Drives the live refresh of 数据指标 / 键盘用指; nil while neither page
    /// is visible.
    private var typingStatsRefreshTimer: Timer?

    /// Drives the live refresh of the 整句重排 page's cache readout; nil while
    /// the page is not visible.
    private var rerankRefreshTimer: Timer?

    /// Live status of a sidebar `reload()` request so the footer can show a
    /// spinner while loading and a brief confirmation right after.
    @Published private(set) var isReloading = false
    @Published private(set) var reloadJustCompleted = false
    private var reloadFeedbackWorkItem: DispatchWorkItem?

    /// Engine ranges (SPEC §2.3); the steppers cannot leave them.
    static let pageSizeRange = 2...9
    /// `max_code_len` in the engine. The 全拼 scheme declares 32, the longest
    /// code its table carries (SPEC §8.1), so the panel must be able to display
    /// and keep it; 形码 schemes stay near 4. 全拼/双拼 typing ignores this key —
    /// one of their encodings is a whole sentence (SPEC §8.2).
    static let maxCodeLenRange = 1...32
    static let autoCommitLengthRange = 1...16
    static let commitNextCodeRange = 0...16
    static let fontSizeRange = 14.0...28.0

    private static let pageSizeKey = "enginePageSize"
    private static let maxCodeLenKey = "engineMaxCodeLen"
    private static let autoCommitKey = "engineAutoCommit"
    private static let autoCommitLengthKey = "engineAutoCommitLength"
    private static let commitNextCodeKey = "engineCommitNextCode"
    private static let asciiPunctKey = "engineAsciiPunct"
    private static let englishPunctAfterAlnumKey = "engineEnglishPunctAfterAlnum"
    private static let semicolonQuoteSelectKey = "engineSemicolonQuoteSelect"
    private static let showCodeInWindowKey = "engineShowCodeInWindow"
    private static let schemeDirKey = "schemeDir"
    private static let fontSizeKey = "candidateFontSize"
    private static let verticalCandidatesKey = "candidatePanelVertical"
    private static let shuangpinPreeditPinyinKey = "engineShuangpinPreeditPinyin"
    private static let autoSpaceKey = "engineAutoSpace"
    private static let ngramModelPathKey = "ngramModelPath"
    private static let modelOnboardingDismissedKey = "modelOnboardingDismissed"
    private static let spModeKey = "engineSpMode"
    private static let spFlykeysKey = "engineSpFlykeys"
    private static let spFuzzyZZhKey = "engineSpFuzzyZZh"
    private static let spFuzzyCChKey = "engineSpFuzzyCCh"
    private static let spFuzzySShKey = "engineSpFuzzySSh"
    private static let spFuzzyNLKey = "engineSpFuzzyNL"
    private static let spFuzzyHFKey = "engineSpFuzzyHF"
    private static let spFuzzyInIngKey = "engineSpFuzzyInIng"
    private static let spFuzzyEnEngKey = "engineSpFuzzyEnEng"
    private static let spFuzzyAnAngKey = "engineSpFuzzyAnAng"
    private static let spInflexibleKey = "engineSpInflexible"
    private static let spInjectFixedWordsKey = "engineSpInjectFixedWords"
    private static let spInjectFixedCharsKey = "engineSpInjectFixedChars"
    private static let spInjectPrioritizeKey = "engineSpInjectPrioritize"
    private static let spIjrqKey = "engineSpIjrq"
    private static let spIjrqWordKey = "engineSpIjrqWord"
    private static let spWordFilterKey = "engineSpWordFilter"
    private static let spAuxPositionKey = "engineSpAuxPosition"
    private static let spAuxPriorityKey = "engineSpAuxPriority"
    private static let spSentencePriorityKey = "engineSpSentencePriority"
    private static let spCharPriorityKey = "engineSpCharPriority"
    private static let spAuxHintKey = "engineSpAuxHint"
    private static let spQuickCodeHintKey = "engineSpQuickCodeHint"
    private static let spQuickSymbolsKey = "engineSpQuickSymbols"
    private static let spEnglishKey = "engineSpEnglish"
    private static let spEmojiKey = "engineSpEmoji"
    private static let spTraditionalKey = "engineSpTraditional"
    private static let spExtendedCharsetKey = "engineSpExtendedCharset"
    private static let spChaifenKey = "engineSpChaifen"
    private static let spPinyinHintKey = "engineSpPinyinHint"
    private static let spUnicodeHintKey = "engineSpUnicodeHint"
    private static let spShorthandsKey = "engineSpShorthands"
    private static let spPinEnableKey = "engineSpPinEnable"
    private static let spSmartSemicolonKey = "engineSpSmartSemicolon"

    /// The bundled `Resources/schemes` folder handed to `startup`; the user
    /// data folder's `schemes` is scanned beside it (SPEC §5.2).
    private var bundledSchemesDir: String = ""

    /// Set while engine values are written back into the model, so their
    /// didSet handlers do not echo the engine's numbers back via
    /// set_config.
    private var isApplyingEngineConfig = false

    private let defaults = UserDefaults.standard

    private init() {
        // Placeholders mirroring Config::default; startup() overwrites every
        // one of them before the engine takes a keystroke. didSet does not
        // run during init, so nothing is pushed this early.
        pageSize = 5
        maxCodeLen = 4
        codeType = 2
        userNgram = false
        autoCommit = false
        autoCommitLength = 4
        commitNextCode = 0
        asciiPunct = 0
        englishPunctAfterAlnum = false
        semicolonQuoteSelect = false
        showCodeInWindow = false
        shuangpinPreeditPinyin = false
        autoSpace = true
        shuangpinMode = "hybrid"
        shuangpinFlykeys = true
        shuangpinFuzzyZZh = false
        shuangpinFuzzyCCh = false
        shuangpinFuzzySSh = false
        shuangpinFuzzyNL = false
        shuangpinFuzzyHF = false
        shuangpinFuzzyInIng = false
        shuangpinFuzzyEnEng = false
        shuangpinFuzzyAnAng = false
        shuangpinInflexible = false
        shuangpinInjectFixedWords = true
        shuangpinInjectFixedChars = false
        shuangpinInjectPrioritize = "any"
        shuangpinIjrq = true
        shuangpinIjrqWord = false
        shuangpinWordFilter = false
        shuangpinAuxPosition = "any"
        shuangpinAuxPriority = true
        shuangpinSentencePriority = true
        shuangpinCharPriority = false
        shuangpinAuxHint = false
        shuangpinQuickCodeHint = false
        shuangpinQuickSymbols = false
        shuangpinEnglish = true
        shuangpinEmoji = true
        shuangpinTraditional = false
        shuangpinExtendedCharset = false
        shuangpinChaifen = false
        shuangpinPinyinHint = false
        shuangpinUnicodeHint = false
        shuangpinShorthands = false
        shuangpinPinEnable = true
        shuangpinSmartSemicolon = true
        candidateFontSize = defaults.object(forKey: Self.fontSizeKey) as? Double ?? 16
        verticalCandidates = defaults.object(forKey: Self.verticalCandidatesKey) as? Bool ?? false
    }

    /// Creates the user data folders, replays the persisted model override,
    /// discovers the bundled and user schemes, selects the persisted one (or
    /// the first that loads — a scheme whose table or model broke still lets
    /// the process come up on another one) and aligns the model with the
    /// engine: the scheme's metadata defaults plus whatever the user last
    /// asked for. Returns false when no scheme loads, which leaves the
    /// process unusable (main.swift exits).
    ///
    /// This one scheme load stays on the calling thread: it runs before the
    /// IMKServer exists, so the engine answers the first client instead of
    /// loading a table under it, and the process cannot come up without it. A
    /// 形码 scheme's pinyin table is the one thing it leaves for a background
    /// thread — the engine starts reading that itself (SPEC §8.4).
    @discardableResult
    func startup(schemesDir: String) -> Bool {
        bundledSchemesDir = schemesDir
        hime_ensure_data_dir()
        applyStoredModelOverride()
        let discovered = discoverSchemes()
        let savedDir = defaults.string(forKey: Self.schemeDirKey)
        var ordered: [SchemeInfo] = []
        if let saved = discovered.first(where: { $0.dir == savedDir }) {
            ordered.append(saved)
        }
        ordered.append(contentsOf: discovered.filter { $0.dir != savedDir })
        guard let chosen = ordered.first(where: { hime_select_scheme($0.path) }) else {
            NSLog("Hime: no scheme under %@ or the user folder could be selected", schemesDir)
            return false
        }
        isApplyingEngineConfig = true
        schemes = discovered
        schemeDir = chosen.dir
        applyEngineConfig(storedOverrides: true)
        isApplyingEngineConfig = false
        persist()
        notifySchemeChanged()
        syncEngine() // replay the stored request onto the scheme defaults
        refreshModelStatus()
        return true
    }

    /// Re-scan the bundled and user scheme folders and load the current
    /// scheme's table and model again — after dropping scheme folders or a
    /// `.hng` model into the user data folder, 重新载入 picks them up. The
    /// user's settings survive (a scheme switch discards them); a scheme
    /// that fails to load leaves the engine untouched. The reload itself runs
    /// off the main queue (see `loadScheme`).
    func reload() {
        reloadFeedbackWorkItem?.cancel()
        reloadJustCompleted = false
        isReloading = true
        hime_ensure_data_dir()
        let discovered = discoverSchemes()
        if !discovered.isEmpty {
            schemes = discovered
        }
        let target = discovered.first { $0.dir == schemeDir } ?? discovered.first
        if let target {
            loadScheme(SchemeRequest(target: target, replayStoredOverrides: true))
        } else {
            isReloading = false
        }
        refreshModelStatus()
    }

    /// Point the engine at one explicit `.hng` file, or restore automatic
    /// discovery with nil. The value is persisted and applied through
    /// `reload()`, which is also what a changed path needs to take effect.
    func setModelPath(_ path: String?) {
        let accepted: Bool
        if let path, let cString = path.cString(using: .utf8) {
            accepted = hime_set_model_path(cString)
        } else {
            accepted = hime_set_model_path(nil)
        }
        guard accepted else {
            NSLog("Hime: hime_set_model_path(%@) rejected", path ?? "<clear>")
            refreshModelStatus()
            return
        }
        if let path {
            defaults.set(path, forKey: Self.ngramModelPathKey)
        } else {
            defaults.removeObject(forKey: Self.ngramModelPathKey)
        }
        reload()
    }

    /// Binding for the 方案码表 picker: picking a scheme goes through the
    /// engine, never through a direct field write. While a switch is running the
    /// picker shows the folder it was asked for, so the row does not jump back
    /// to the previous scheme while its table is read.
    var schemeSelection: Binding<String> {
        Binding(get: { self.requestedSchemeDir }, set: { self.selectScheme($0) })
    }

    /// Binding for the 中文标点 switch: the engine key is the number 0/1,
    /// the control is a Bool; only the mapping lives here.
    var asciiPunctSwitch: Binding<Bool> {
        Binding(get: { self.asciiPunct == 1 },
                set: { self.asciiPunct = $0 ? 1 : 0 })
    }

    /// Switch schemes: the engine reloads the table and the metadata
    /// defaults; the panel mirrors those defaults, discarding the previous
    /// scheme's user values exactly as the reload promises. The load runs off
    /// the main queue (see `loadScheme`).
    func selectScheme(_ dir: String) {
        guard dir != requestedSchemeDir, let info = schemes.first(where: { $0.dir == dir }) else {
            return
        }
        loadScheme(SchemeRequest(target: info, replayStoredOverrides: false))
    }

    /// A scheme load the model has asked for: the scheme to hand to
    /// `hime_select_scheme`, and whether the user's stored numbers are replayed
    /// on top of the scheme defaults (重新载入) or dropped (a scheme switch).
    private struct SchemeRequest {
        let target: SchemeInfo
        let replayStoredOverrides: Bool
    }

    /// The switch being read on a background queue; requests that arrive while
    /// it runs wait in `schemeQueue` and go in order, so the scheme the user
    /// asked for last is the one that ends up loaded.
    private var loadingScheme: SchemeRequest?
    @Published private var schemeQueue: [SchemeRequest] = []

    /// The scheme the panel shows as selected: the newest request, whether it is
    /// still being read or already loaded.
    private var requestedSchemeDir: String {
        (schemeQueue.last ?? loadingScheme)?.target.dir ?? schemeDir
    }

    /// Asks for a scheme to be loaded: at once when nothing is being read,
    /// otherwise behind the requests already waiting. Call from the main queue,
    /// as every control does.
    private func loadScheme(_ request: SchemeRequest) {
        guard loadingScheme == nil else {
            schemeQueue.append(request)
            return
        }
        startLoading(request)
    }

    /// Reads a scheme's table on a background queue and takes the result into
    /// the model on the main queue. Selecting a scheme is where the engine reads
    /// a table — 全拼 maps its pinyin table, a 形码整句 scheme loads its model —
    /// and the preferences window has to keep answering while that happens
    /// (SPEC §8.4).
    private func startLoading(_ request: SchemeRequest) {
        loadingScheme = request
        let path = request.target.path
        DispatchQueue.global(qos: .userInitiated).async {
            let loaded = hime_select_scheme(path)
            DispatchQueue.main.async {
                self.loadingScheme = nil
                self.applyScheme(request, loaded: loaded)
                guard !self.schemeQueue.isEmpty else { return }
                self.startLoading(self.schemeQueue.removeFirst())
            }
        }
    }

    /// Takes a finished load into the model: the panel mirrors the engine, the
    /// choice is persisted, and the 模型 page is refreshed because the new
    /// source may have loaded (or dropped) a model. A failed load leaves every
    /// field as it was, which is what the engine guarantees.
    private func applyScheme(_ request: SchemeRequest, loaded: Bool) {
        let hasPendingReload = schemeQueue.contains { $0.replayStoredOverrides }
        if request.replayStoredOverrides && !hasPendingReload {
            isReloading = false
        }
        guard loaded else {
            NSLog("Hime: hime_select_scheme(%@) failed", request.target.path)
            return
        }
        isApplyingEngineConfig = true
        schemeDir = request.target.dir
        applyEngineConfig(storedOverrides: request.replayStoredOverrides)
        isApplyingEngineConfig = false
        persist()
        notifySchemeChanged()
        if request.replayStoredOverrides {
            syncEngine() // replay the stored request onto the scheme defaults
            if !hasPendingReload {
                reloadJustCompleted = true
                let item = DispatchWorkItem { [weak self] in
                    self?.reloadJustCompleted = false
                }
                reloadFeedbackWorkItem = item
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.6, execute: item)
            }
        }
        refreshModelStatus()
    }

    private func notifySchemeChanged() {
        CFPreferencesAppSynchronize(kCFPreferencesCurrentApplication)
        DistributedNotificationCenter.default().postNotificationName(
            NSNotification.Name("com.hime.inputmethod.Hime.schemeChanged"),
            object: nil,
            userInfo: ["schemeDir": schemeDir],
            deliverImmediately: true
        )
    }

    /// The metadata of the selected scheme, for the read-only info rows. It
    /// follows a switch that is still loading, so the rows describe the scheme
    /// the picker shows.
    var selectedScheme: SchemeInfo? {
        schemes.first { $0.dir == requestedSchemeDir }
    }

    /// Write the engine's current Config into the model. `storedOverrides`
    /// replays the user's persisted values on top of the engine's numbers
    /// (first start with no stored value keeps the engine default); without
    /// it the engine values win outright (scheme switch reload).
    private func applyEngineConfig(storedOverrides: Bool) {
        guard let config = engineConfig() else { return }
        func value<T>(_ key: String, _ engineValue: T) -> T {
            guard storedOverrides else { return engineValue }
            guard let object = defaults.object(forKey: key) else { return engineValue }
            return (object as? T) ?? engineValue
        }
        pageSize = value(Self.pageSizeKey, config.pageSize)
        maxCodeLen = value(Self.maxCodeLenKey, config.maxCodeLen)
        // 编码类型 is scheme metadata: the engine value always wins.
        codeType = config.codeType
        userNgram = config.userNgram
        autoCommit = value(Self.autoCommitKey, config.autoCommit)
        autoCommitLength = value(Self.autoCommitLengthKey, config.autoCommitLength)
        commitNextCode = value(Self.commitNextCodeKey, config.commitNextCode)
        asciiPunct = value(Self.asciiPunctKey, config.asciiPunct)
        englishPunctAfterAlnum = value(Self.englishPunctAfterAlnumKey, config.englishPunctAfterAlnum)
        semicolonQuoteSelect = value(Self.semicolonQuoteSelectKey, config.semicolonQuoteSelect)
        showCodeInWindow = value(Self.showCodeInWindowKey, config.showCodeInWindow)
        verticalCandidates = value(Self.verticalCandidatesKey, config.verticalCandidates)
        shuangpinPreeditPinyin = value(Self.shuangpinPreeditPinyinKey, config.shuangpinPreeditPinyin)
        autoSpace = value(Self.autoSpaceKey, config.autoSpace)
        shuangpinMode = value(Self.spModeKey, config.shuangpinMode)
        shuangpinFlykeys = value(Self.spFlykeysKey, config.shuangpinFlykeys)
        shuangpinFuzzyZZh = value(Self.spFuzzyZZhKey, config.shuangpinFuzzy.zZh)
        shuangpinFuzzyCCh = value(Self.spFuzzyCChKey, config.shuangpinFuzzy.cCh)
        shuangpinFuzzySSh = value(Self.spFuzzySShKey, config.shuangpinFuzzy.sSh)
        shuangpinFuzzyNL = value(Self.spFuzzyNLKey, config.shuangpinFuzzy.nL)
        shuangpinFuzzyHF = value(Self.spFuzzyHFKey, config.shuangpinFuzzy.hF)
        shuangpinFuzzyInIng = value(Self.spFuzzyInIngKey, config.shuangpinFuzzy.inIng)
        shuangpinFuzzyEnEng = value(Self.spFuzzyEnEngKey, config.shuangpinFuzzy.enEng)
        shuangpinFuzzyAnAng = value(Self.spFuzzyAnAngKey, config.shuangpinFuzzy.anAng)
        shuangpinInflexible = value(Self.spInflexibleKey, config.shuangpinInflexible)
        shuangpinInjectFixedWords = value(Self.spInjectFixedWordsKey, config.shuangpinInjectFixedWords)
        shuangpinInjectFixedChars = value(Self.spInjectFixedCharsKey, config.shuangpinInjectFixedChars)
        shuangpinInjectPrioritize = value(Self.spInjectPrioritizeKey, config.shuangpinInjectPrioritize)
        shuangpinIjrq = value(Self.spIjrqKey, config.shuangpinIjrq)
        shuangpinIjrqWord = value(Self.spIjrqWordKey, config.shuangpinIjrqWord)
        shuangpinWordFilter = value(Self.spWordFilterKey, config.shuangpinWordFilter)
        shuangpinAuxPosition = value(Self.spAuxPositionKey, config.shuangpinAuxPosition)
        shuangpinAuxPriority = value(Self.spAuxPriorityKey, config.shuangpinAuxPriority)
        shuangpinSentencePriority = value(Self.spSentencePriorityKey, config.shuangpinSentencePriority)
        shuangpinCharPriority = value(Self.spCharPriorityKey, config.shuangpinCharPriority)
        shuangpinAuxHint = value(Self.spAuxHintKey, config.shuangpinAuxHint)
        shuangpinQuickCodeHint = value(Self.spQuickCodeHintKey, config.shuangpinQuickCodeHint)
        shuangpinQuickSymbols = value(Self.spQuickSymbolsKey, config.shuangpinQuickSymbols)
        shuangpinEnglish = value(Self.spEnglishKey, config.shuangpinEnglish)
        shuangpinEmoji = value(Self.spEmojiKey, config.shuangpinEmoji)
        shuangpinTraditional = value(Self.spTraditionalKey, config.shuangpinTraditional)
        shuangpinExtendedCharset = value(Self.spExtendedCharsetKey, config.shuangpinExtendedCharset)
        shuangpinChaifen = value(Self.spChaifenKey, config.shuangpinChaifen)
        shuangpinPinyinHint = value(Self.spPinyinHintKey, config.shuangpinPinyinHint)
        shuangpinUnicodeHint = value(Self.spUnicodeHintKey, config.shuangpinUnicodeHint)
        shuangpinShorthands = value(Self.spShorthandsKey, config.shuangpinShorthands)
        shuangpinPinEnable = value(Self.spPinEnableKey, config.shuangpinPinEnable)
        shuangpinSmartSemicolon = value(Self.spSmartSemicolonKey, config.shuangpinSmartSemicolon)
    }

    /// Re-reads the engine's live config (e.g. after a Shuangpin Ctrl+* live
    /// toggle) and mirrors any changed fields without echoing back to Rust.
    func refreshFromEngine() {
        isApplyingEngineConfig = true
        applyEngineConfig(storedOverrides: false)
        isApplyingEngineConfig = false
        persist()
    }

    /// Engine call: hand the current values to hime_set_config.
    private func settingChanged() {
        guard !isApplyingEngineConfig else { return }
        syncEngine()
    }

    /// Persist the shell-side values and hand the engine its config.
    private func syncEngine() {
        persist()
        let fuzzy = FuzzyPinyinConfig(zZh: shuangpinFuzzyZZh,
                                      cCh: shuangpinFuzzyCCh,
                                      sSh: shuangpinFuzzySSh,
                                      nL: shuangpinFuzzyNL,
                                      hF: shuangpinFuzzyHF,
                                      inIng: shuangpinFuzzyInIng,
                                      enEng: shuangpinFuzzyEnEng,
                                      anAng: shuangpinFuzzyAnAng)
        let config = EngineConfig(pageSize: pageSize,
                                  maxCodeLen: maxCodeLen,
                                  codeType: codeType,
                                  autoCommit: autoCommit,
                                  autoCommitLength: autoCommitLength,
                                  commitNextCode: commitNextCode,
                                  asciiPunct: asciiPunct,
                                  userNgram: userNgram,
                                  englishPunctAfterAlnum: englishPunctAfterAlnum,
                                  semicolonQuoteSelect: semicolonQuoteSelect,
                                  showCodeInWindow: showCodeInWindow,
                                  verticalCandidates: verticalCandidates,
                                  shuangpinPreeditPinyin: shuangpinPreeditPinyin,
                                  autoSpace: autoSpace,
                                  shuangpinMode: shuangpinMode,
                                  shuangpinFlykeys: shuangpinFlykeys,
                                  shuangpinFuzzy: fuzzy,
                                  shuangpinInflexible: shuangpinInflexible,
                                  shuangpinInjectFixedWords: shuangpinInjectFixedWords,
                                  shuangpinInjectFixedChars: shuangpinInjectFixedChars,
                                  shuangpinInjectPrioritize: shuangpinInjectPrioritize,
                                  shuangpinIjrq: shuangpinIjrq,
                                  shuangpinIjrqWord: shuangpinIjrqWord,
                                  shuangpinWordFilter: shuangpinWordFilter,
                                  shuangpinAuxPosition: shuangpinAuxPosition,
                                  shuangpinAuxPriority: shuangpinAuxPriority,
                                  shuangpinSentencePriority: shuangpinSentencePriority,
                                  shuangpinCharPriority: shuangpinCharPriority,
                                  shuangpinAuxHint: shuangpinAuxHint,
                                  shuangpinQuickCodeHint: shuangpinQuickCodeHint,
                                  shuangpinQuickSymbols: shuangpinQuickSymbols,
                                  shuangpinEnglish: shuangpinEnglish,
                                  shuangpinEmoji: shuangpinEmoji,
                                  shuangpinTraditional: shuangpinTraditional,
                                  shuangpinExtendedCharset: shuangpinExtendedCharset,
                                  shuangpinChaifen: shuangpinChaifen,
                                  shuangpinPinyinHint: shuangpinPinyinHint,
                                  shuangpinUnicodeHint: shuangpinUnicodeHint,
                                  shuangpinShorthands: shuangpinShorthands,
                                  shuangpinPinEnable: shuangpinPinEnable,
                                  shuangpinSmartSemicolon: shuangpinSmartSemicolon)
        guard let data = try? JSONEncoder().encode(config),
              let json = String(data: data, encoding: .utf8),
              let cString = json.cString(using: .utf8)
        else { return }
        if !hime_set_config(cString) {
            NSLog("Hime: hime_set_config(%@) failed", json)
        }
    }

    private func persist() {
        defaults.set(pageSize, forKey: Self.pageSizeKey)
        defaults.set(maxCodeLen, forKey: Self.maxCodeLenKey)
        defaults.set(autoCommit, forKey: Self.autoCommitKey)
        defaults.set(autoCommitLength, forKey: Self.autoCommitLengthKey)
        defaults.set(commitNextCode, forKey: Self.commitNextCodeKey)
        defaults.set(asciiPunct, forKey: Self.asciiPunctKey)
        defaults.set(englishPunctAfterAlnum, forKey: Self.englishPunctAfterAlnumKey)
        defaults.set(semicolonQuoteSelect, forKey: Self.semicolonQuoteSelectKey)
        defaults.set(showCodeInWindow, forKey: Self.showCodeInWindowKey)
        defaults.set(schemeDir, forKey: Self.schemeDirKey)
        defaults.set(candidateFontSize, forKey: Self.fontSizeKey)
        defaults.set(verticalCandidates, forKey: Self.verticalCandidatesKey)
        defaults.set(shuangpinPreeditPinyin, forKey: Self.shuangpinPreeditPinyinKey)
        defaults.set(autoSpace, forKey: Self.autoSpaceKey)
        defaults.set(shuangpinMode, forKey: Self.spModeKey)
        defaults.set(shuangpinFlykeys, forKey: Self.spFlykeysKey)
        defaults.set(shuangpinFuzzyZZh, forKey: Self.spFuzzyZZhKey)
        defaults.set(shuangpinFuzzyCCh, forKey: Self.spFuzzyCChKey)
        defaults.set(shuangpinFuzzySSh, forKey: Self.spFuzzySShKey)
        defaults.set(shuangpinFuzzyNL, forKey: Self.spFuzzyNLKey)
        defaults.set(shuangpinFuzzyHF, forKey: Self.spFuzzyHFKey)
        defaults.set(shuangpinFuzzyInIng, forKey: Self.spFuzzyInIngKey)
        defaults.set(shuangpinFuzzyEnEng, forKey: Self.spFuzzyEnEngKey)
        defaults.set(shuangpinFuzzyAnAng, forKey: Self.spFuzzyAnAngKey)
        defaults.set(shuangpinInflexible, forKey: Self.spInflexibleKey)
        defaults.set(shuangpinInjectFixedWords, forKey: Self.spInjectFixedWordsKey)
        defaults.set(shuangpinInjectFixedChars, forKey: Self.spInjectFixedCharsKey)
        defaults.set(shuangpinInjectPrioritize, forKey: Self.spInjectPrioritizeKey)
        defaults.set(shuangpinIjrq, forKey: Self.spIjrqKey)
        defaults.set(shuangpinIjrqWord, forKey: Self.spIjrqWordKey)
        defaults.set(shuangpinWordFilter, forKey: Self.spWordFilterKey)
        defaults.set(shuangpinAuxPosition, forKey: Self.spAuxPositionKey)
        defaults.set(shuangpinAuxPriority, forKey: Self.spAuxPriorityKey)
        defaults.set(shuangpinSentencePriority, forKey: Self.spSentencePriorityKey)
        defaults.set(shuangpinCharPriority, forKey: Self.spCharPriorityKey)
        defaults.set(shuangpinAuxHint, forKey: Self.spAuxHintKey)
        defaults.set(shuangpinQuickCodeHint, forKey: Self.spQuickCodeHintKey)
        defaults.set(shuangpinQuickSymbols, forKey: Self.spQuickSymbolsKey)
        defaults.set(shuangpinEnglish, forKey: Self.spEnglishKey)
        defaults.set(shuangpinEmoji, forKey: Self.spEmojiKey)
        defaults.set(shuangpinTraditional, forKey: Self.spTraditionalKey)
        defaults.set(shuangpinExtendedCharset, forKey: Self.spExtendedCharsetKey)
        defaults.set(shuangpinChaifen, forKey: Self.spChaifenKey)
        defaults.set(shuangpinPinyinHint, forKey: Self.spPinyinHintKey)
        defaults.set(shuangpinUnicodeHint, forKey: Self.spUnicodeHintKey)
        defaults.set(shuangpinShorthands, forKey: Self.spShorthandsKey)
        defaults.set(shuangpinPinEnable, forKey: Self.spPinEnableKey)
        defaults.set(shuangpinSmartSemicolon, forKey: Self.spSmartSemicolonKey)
    }

    /// hime_scan_schemes as structured data ([] when the directory holds no
    /// loadable scheme).
    private func discoveredSchemes(in dir: String) -> [SchemeInfo] {
        guard let ptr = hime_scan_schemes(dir) else { return [] }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return [] }
        return (try? JSONDecoder().decode([SchemeInfo].self, from: data)) ?? []
    }

    /// Bundled schemes plus the user data folder's `schemes` (SPEC §5.2),
    /// merged by folder name — a user folder overrides the bundled one —
    /// sorted by name like `hime_scan_schemes` sorts.
    private func discoverSchemes() -> [SchemeInfo] {
        var byName: [String: SchemeInfo] = [:]
        for info in discoveredSchemes(in: bundledSchemesDir) {
            byName[info.dir] = info
        }
        if let ptr = hime_schemes_dir() {
            defer { hime_free_string(ptr) }
            let dir = String(cString: ptr)
            if !dir.isEmpty {
                for info in discoveredSchemes(in: dir) {
                    byName[info.dir] = info
                }
            }
        }
        return byName.values.sorted { $0.dir < $1.dir }
    }

    /// Replay the persisted 模型路径 onto the engine before any scheme loads
    /// (a path whose file vanished is reported by the 模型 page and simply
    /// left unapplied).
    private func applyStoredModelOverride() {
        guard let path = defaults.string(forKey: Self.ngramModelPathKey), !path.isEmpty else { return }
        guard let cString = path.cString(using: .utf8) else { return }
        if !hime_set_model_path(cString) {
            NSLog("Hime: stored model path %@ is not a readable file", path)
        }
    }

    /// True when at least one official whole-sentence model file is absent or invalid.
    var hasMissingModels: Bool {
        modelsStatus?.anyMissing == true
    }

    /// True on first launch when no/incomplete model files exist in the user data
    /// directory and the user has not dismissed onboarding yet.
    var shouldShowFirstUseModelPrompt: Bool {
        ProcessInfo.processInfo.environment["HIME_DISABLE_MODEL_PROMPT"] == nil
            && hasMissingModels
            && !defaults.bool(forKey: Self.modelOnboardingDismissedKey)
    }

    func markModelOnboardingDismissed() {
        defaults.set(true, forKey: Self.modelOnboardingDismissedKey)
        showingModelOnboarding = false
    }

    /// Called after online download or offline import places models into
    /// `<user-data-dir>`. Clears any stale `.hng` override when `.hng` was
    /// imported, reloads the active scheme so `.hng` and `.h4d` take effect
    /// immediately, and completes onboarding when all models are present.
    func afterModelsMutated(importedNgram: Bool) {
        if importedNgram {
            defaults.removeObject(forKey: Self.ngramModelPathKey)
        }
        refreshModelStatus()
        if modelsStatus?.allInstalled == true {
            defaults.set(true, forKey: Self.modelOnboardingDismissedKey)
        }
        reload()
    }

    /// Remove installed models (`"sentence_ngram"`, `"sentence_delta4"`,
    /// `"word_ngram"`, or `"all"`) from `<user-data-dir>` and reload the engine.
    func removeInstalledModels(id: String?) {
        DispatchQueue.global(qos: .userInitiated).async {
            let ptr: UnsafeMutablePointer<CChar>?
            if let id, let cStr = id.cString(using: .utf8) {
                ptr = hime_remove_model(cStr)
            } else {
                ptr = hime_remove_model(nil)
            }
            if let ptr {
                hime_free_string(ptr)
            }
            DispatchQueue.main.async {
                if id == nil || id == "all" || id == "sentence_ngram" {
                    self.defaults.removeObject(forKey: Self.ngramModelPathKey)
                }
                self.reload()
            }
        }
    }

    /// hime_model_status + hime_models_status as structured data.
    func refreshModelStatus() {
        refreshUserModelStatus()
        refreshRerankStatus()
        if let ptr = hime_models_status() {
            defer { hime_free_string(ptr) }
            if let data = String(cString: ptr).data(using: .utf8),
               let decoded = try? JSONDecoder().decode(ModelsStatus.self, from: data) {
                modelsStatus = decoded
            }
        }
        guard let ptr = hime_model_status() else { return }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return }
        modelStatus = try? JSONDecoder().decode(ModelStatus.self, from: data)
    }

    /// hime_user_ngram_status as structured data (SPEC §7.7). The published
    /// value only changes when the status changes, so the 1 s refresh on the
    /// 用户模型 page does not rebuild the form every tick.
    func refreshUserModelStatus() {
        guard let ptr = hime_user_ngram_status() else { return }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return }
        guard let status = try? JSONDecoder().decode(UserNgramStatus.self, from: data) else { return }
        if status != userModelStatus {
            userModelStatus = status
        }
    }

    /// hime_rerank_status as structured data (SPEC §7.3/§7.7). Called when the
    /// 整句重排 page appears, after a scheme switch or 重新载入, and while the
    /// page is visible (the cache readout follows typing in other apps).
    func refreshRerankStatus() {
        guard let ptr = hime_rerank_status() else { return }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return }
        guard let status = try? JSONDecoder().decode(RerankStatus.self, from: data) else { return }
        if status != rerankStatus {
            rerankStatus = status
        }
    }

    /// hime_typing_stats as structured data (SPEC §9). Called when the 数据
    /// 指标 or 键盘用指 page appears and while it stays visible, so typing in
    /// another app shows up without reopening the window.
    func refreshTypingStats() {
        guard let ptr = hime_typing_stats() else { return }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return }
        guard let stats = try? JSONDecoder().decode(TypingStatsInfo.self, from: data) else { return }
        if stats != typingStats {
            typingStats = stats
        }
    }

    /// Create the statistics folder (`hime_typing_ensure_dir`) and save
    /// whatever the engine holds (`hime_typing_save`). Called when a
    /// statistics page appears and when the preferences window closes.
    func ensureTypingStatsStorage() {
        if let ptr = hime_typing_ensure_dir() {
            hime_free_string(ptr)
        }
        applyTypingStats()
    }

    /// Persist the live counters and republish them.
    private func applyTypingStats() {
        _ = hime_typing_save()
        refreshTypingStats()
    }

    /// Save the counters now (window close, app quit). The engine throttles
    /// saves while typing; this is the explicit flush.
    func flushTypingStats() {
        _ = hime_typing_save()
    }

    // MARK: - 整句测评 (SPEC §11)

    /// hime_eval_status as structured data: the corpus, the model and the
    /// whole-sentence schemes. Called when the 测评 page appears and after a
    /// model change, so the page always describes what a run would use.
    func refreshEvalStatus() {
        guard let ptr = hime_eval_status() else { return }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return }
        guard let status = try? JSONDecoder().decode(EvalStatus.self, from: data) else { return }
        if status != evalStatus {
            evalStatus = status
        }
    }

    /// Score one scheme on a background queue and publish the row when it
    /// lands. A whole-corpus run takes seconds, so it must never block the
    /// panel's main thread.
    func runEvaluation(scheme: String) {
        runEvaluations([scheme])
    }

    /// Score every scheme the page lists, one after another. Sequential on
    /// purpose: each run decodes the whole corpus, and running them in
    /// parallel would only slow every one of them down.
    func runAllEvaluations() {
        runEvaluations(evalStatus?.schemes.map(\.dir) ?? [])
    }

    private func runEvaluations(_ schemes: [String]) {
        guard let scheme = schemes.first, evalRunning == nil else { return }
        let rest = Array(schemes.dropFirst())
        evalError = nil
        evalRunning = scheme
        let request = try? JSONSerialization.data(withJSONObject: ["scheme": scheme])
        let text = request.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        DispatchQueue.global(qos: .userInitiated).async {
            let result: EvalResult? = text.withCString { pointer in
                guard let out = hime_eval_run(pointer) else { return nil }
                defer { hime_free_string(out) }
                guard let data = String(cString: out).data(using: .utf8) else { return nil }
                return try? JSONDecoder().decode(EvalResult.self, from: data)
            }
            DispatchQueue.main.async {
                self.evalRunning = nil
                if let result {
                    self.evalResults[result.scheme] = result
                } else {
                    self.evalError = "测评失败：\(scheme) 没有整句阶段，或语料 / 模型不可用"
                }
                self.runEvaluations(rest)
            }
        }
    }

    /// Forget every result, e.g. after changing the model.
    func clearEvalResults() {
        evalResults = [:]
        evalExported = [:]
        evalError = nil
    }

    /// Write one scheme's 错句 — the sentences whose first candidate is not the
    /// expected text — to `url` as a TSV file (SPEC §11.6), and remember what
    /// was written so the card can point at the file.
    ///
    /// The engine answers from the rows of the run that produced the score on
    /// screen; when no such run is in memory any more it decodes the corpus
    /// first, which takes as long as 测评 itself, so this call belongs on a
    /// background queue too.
    func exportEvalMisses(scheme: String, to url: URL) {
        guard evalExporting == nil else { return }
        evalExporting = scheme
        evalError = nil
        let request = try? JSONSerialization.data(
            withJSONObject: ["scheme": scheme, "path": url.path])
        let text = request.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        DispatchQueue.global(qos: .userInitiated).async {
            let exported: EvalExport? = text.withCString { pointer in
                guard let out = hime_eval_export(pointer) else { return nil }
                defer { hime_free_string(out) }
                guard let data = String(cString: out).data(using: .utf8) else { return nil }
                return try? JSONDecoder().decode(EvalExport.self, from: data)
            }
            DispatchQueue.main.async {
                self.evalExporting = nil
                if let exported {
                    self.evalExported[scheme] = exported
                } else {
                    self.evalError = "导出失败：\(scheme) 没有整句阶段、语料 / 模型不可用，或 \(url.lastPathComponent) 不可写"
                }
            }
        }
    }

    /// Refresh 用户模型 while its page is visible: commits in other apps
    /// change the in-memory counts without any action in this window. Only a
    /// scheme that learns has live counts; otherwise the page keeps the
    /// snapshot taken when it appeared. Paused while the window is hidden.
    func startUserModelRefresh() {
        stopUserModelRefresh()
        refreshUserModelStatus()
        guard userModelStatus?.active == true else { return }
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            guard PreferencesWindowController.shared.isVisible else { return }
            self?.refreshUserModelStatus()
        }
        RunLoop.main.add(timer, forMode: .common)
        userModelRefreshTimer = timer
    }

    func stopUserModelRefresh() {
        userModelRefreshTimer?.invalidate()
        userModelRefreshTimer = nil
    }

    /// Refresh the statistics pages while one of them is visible: typing in
    /// another app changes the live counters with no action in this window.
    /// Paused while the window is hidden or another page is selected.
    func startTypingStatsRefresh() {
        stopTypingStatsRefresh()
        refreshTypingStats()
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            guard PreferencesWindowController.shared.isVisible else { return }
            self?.refreshTypingStats()
        }
        RunLoop.main.add(timer, forMode: .common)
        typingStatsRefreshTimer = timer
    }

    func stopTypingStatsRefresh() {
        typingStatsRefreshTimer?.invalidate()
        typingStatsRefreshTimer = nil
    }

    /// Refresh the 整句重排 page while it is visible: the Cache LM readout
    /// follows typing in other apps, and the delta table reports `loaded`
    /// once the first sentence decode mapped it. Paused while the window is
    /// hidden; a window on another page never starts it.
    func startRerankRefresh() {
        stopRerankRefresh()
        refreshRerankStatus()
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            guard PreferencesWindowController.shared.isVisible else { return }
            self?.refreshRerankStatus()
        }
        RunLoop.main.add(timer, forMode: .common)
        rerankRefreshTimer = timer
    }

    func stopRerankRefresh() {
        rerankRefreshTimer?.invalidate()
        rerankRefreshTimer = nil
    }

    /// Query one table of the learned model (`hime_user_ngram_query`).
    func queryUserModel(scope: String, query: String, limit: Int, offset: Int) -> UserNgramQueryResult? {
        let request: [String: Any] = [
            "scope": scope,
            "query": query,
            "limit": limit,
            "offset": offset,
        ]
        guard let body = try? JSONSerialization.data(withJSONObject: request),
              let json = String(data: body, encoding: .utf8),
              let cString = json.cString(using: .utf8),
              let ptr = hime_user_ngram_query(cString)
        else { return nil }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return nil }
        let result = try? JSONDecoder().decode(UserNgramQueryResult.self, from: data)
        if let info = result?.info {
            userModelStatus = UserNgramStatus(
                active: userModelStatus?.active ?? false,
                path: info.path,
                folder: userModelStatus?.folder,
                info: info
            )
        }
        return result
    }

    /// Apply one edit (`hime_user_ngram_edit`) and refresh the status. The
    /// returned flag is the engine's answer; the panel reports it.
    @discardableResult
    func editUserModel(action: String,
                       scope: String,
                       prev2: String = "",
                       prev: String = "",
                       text: String = "",
                       count: Int = 0) -> Bool {
        let request: [String: Any] = [
            "action": action,
            "scope": scope,
            "prev2": prev2,
            "prev": prev,
            "text": text,
            "count": count,
        ]
        guard let body = try? JSONSerialization.data(withJSONObject: request),
              let json = String(data: body, encoding: .utf8),
              let cString = json.cString(using: .utf8),
              hime_user_ngram_edit(cString)
        else {
            refreshUserModelStatus()
            return false
        }
        refreshUserModelStatus()
        return true
    }

    /// Save the learned model now (`hime_user_ngram_save`), then show the
    /// file's new size and timestamp.
    @discardableResult
    func saveUserModel() -> Bool {
        let saved = hime_user_ngram_save()
        refreshUserModelStatus()
        return saved
    }

    /// Create the `userNgram` folder (`hime_user_ngram_ensure_dir`) and
    /// refresh the status.
    func ensureUserModelFolder() {
        if let ptr = hime_user_ngram_ensure_dir() {
            hime_free_string(ptr)
        }
        refreshUserModelStatus()
    }

    /// Where the learned model lives, for Finder.
    var userModelFolderPath: String? {
        userModelStatus?.folder
    }

    /// hime_get_config as structured data.
    private func engineConfig() -> EngineConfig? {
        guard let ptr = hime_get_config() else { return nil }
        defer { hime_free_string(ptr) }
        guard let data = String(cString: ptr).data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(EngineConfig.self, from: data)
    }
}

/// Opens the preferences window and keeps the process frontmost while it is
/// shown. The IMK server is an accessory app; without activation the window
/// would appear behind the user's application and could not take focus.
@objc final class PreferencesWindowController: NSObject, NSWindowDelegate {
    @objc static let shared = PreferencesWindowController()

    private var window: NSWindow?
    private let panelSelection = PanelSelection()

    /// Whether the preferences window is on screen; the 用户模型 page's
    /// refresh timer idles itself while it is not.
    var isVisible: Bool { window?.isVisible == true }

    /// Window close is the natural flush point for the live counters the
    /// engine only saves on a throttle (SPEC §9).
    func windowWillClose(_ notification: Notification) {
        PreferencesModel.shared.flushTypingStats()
    }

    /// Menu action (`HimeInputController.menu()`) and reopen action.
    @objc func showPreferences(_ sender: Any?) {
        showPreferences(sender, section: nil, showOnboarding: false)
    }

    /// Open Preferences optionally targeting a specific sidebar section and/or
    /// presenting the first-use model setup sheet.
    func showPreferences(_ sender: Any?, section: PanelSection? = nil, showOnboarding: Bool = false) {
        if let section {
            panelSelection.section = section
        }
        if showOnboarding {
            PreferencesModel.shared.refreshModelStatus()
            PreferencesModel.shared.showingModelOnboarding = true
        }
        if window == nil {
            let root = PreferencesRootView()
                .environmentObject(PreferencesModel.shared)
                .environmentObject(ModelDownloadManager.shared)
                .environmentObject(panelSelection)
            let window = NSWindow(contentViewController: NSHostingController(rootView: root))
            window.title = "Hime 首选项"
            window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
            window.isReleasedWhenClosed = false
            // Wide enough for the 用户模型 rows (context, character, counts,
            // share) beside the sidebar; the minimum keeps every page usable
            // when the user drags it smaller.
            window.contentMinSize = NSSize(width: 900, height: 620)
            window.setContentSize(NSSize(width: 1080, height: 720))
            window.setFrameAutosaveName("HimePreferencesWindow")
            // An autosaved frame from an older build can be smaller than the
            // new minimum; the window would silently restore it.
            if window.frame.width < 900 || window.frame.height < 620 {
                window.setContentSize(NSSize(width: 1080, height: 720))
            }
            window.center()
            window.delegate = self
            self.window = window
        }
        window?.makeKeyAndOrderFront(sender)
        // Deferred past the text input menu's dismissal; the forcing form
        // still activates the app (plain activate() was a no-op here).
        DispatchQueue.main.async {
            NSApp.activate(ignoringOtherApps: true)
        }
    }
}

/// Double-clicking Hime.app (or `open -a Hime`) opens the panel instead of
/// doing nothing — the documented way in, since the IME has no Dock icon.
/// On first launch when whole-sentence models are missing from the user data
/// directory, opens the model onboarding sheet automatically.
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        VoiceCoordinator.shared.start()
        SwitchlessCoordinator.shared.start()
        if PreferencesModel.shared.shouldShowFirstUseModelPrompt {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
                guard PreferencesModel.shared.shouldShowFirstUseModelPrompt else { return }
                PreferencesWindowController.shared.showPreferences(
                    nil,
                    section: .model,
                    showOnboarding: true
                )
            }
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        PreferencesWindowController.shared.showPreferences(nil)
        return true
    }

    /// Last chance to persist counters the throttled saves may have missed
    /// (quit, logout, shutdown).
    func applicationWillTerminate(_ notification: Notification) {
        SwitchlessCoordinator.shared.shutdown()
        VoiceCoordinator.shared.shutdown()
        PreferencesModel.shared.flushTypingStats()
    }
}

// MARK: - SwiftUI

enum PanelSection: String, CaseIterable, Identifiable {
    case basic = "基本"
    case switchless = "免切换"
    case shuangpin = "魔然拼音"
    case model = "模型"
    case userModel = "用户模型"
    case rerank = "整句重排"
    case eval = "整句测评"
    case metrics = "数据指标"
    case keyboard = "键盘用指"
    case about = "关于"

    var id: String { rawValue }
}

/// Sidebar selection as an object: the command-line toolchain ships no
/// SwiftUIMacros plugin, so `@State` cannot be used in this target.
private final class PanelSelection: ObservableObject {
    @Published var section: PanelSection? = .basic
}

private struct PreferencesRootView: View {
    @EnvironmentObject private var model: PreferencesModel
    @EnvironmentObject private var downloads: ModelDownloadManager
    @EnvironmentObject private var selection: PanelSelection

    var body: some View {
        NavigationSplitView {
            List(selection: $selection.section) {
                Section("编码与输入") {
                    sidebarRow(.basic, symbol: "gearshape", color: .blue)
                    sidebarRow(.switchless, symbol: "sparkles", color: .indigo)
                    sidebarRow(.shuangpin, symbol: "character.book.closed", color: .cyan)
                }
                Section("高级") {
                    sidebarRow(.metrics, symbol: "chart.bar.xaxis", color: .green)
                    sidebarRow(.keyboard, symbol: "keyboard", color: .indigo)
                    sidebarRow(.model, symbol: "cpu", color: .orange)
                    sidebarRow(.userModel, symbol: "person.crop.circle.badge.checkmark", color: .teal)
                    sidebarRow(.rerank, symbol: "wand.and.stars", color: .mint)
                    sidebarRow(.eval, symbol: "chart.line.uptrend.xyaxis", color: .pink)
                }
                Section("应用") {
                    Button {
                        VoiceStudioWindowController.shared.showWindow(nil)
                    } label: {
                        Label {
                            Text("语音输入")
                        } icon: {
                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                .fill(Color.red)
                                .frame(width: 20, height: 20)
                                .overlay(
                                    Image(systemName: "waveform")
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(.white)
                                )
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("打开语音输入设置、离线模型、词表与历史记录")
                    Button {
                        PracticeLauncher.open()
                    } label: {
                        Label {
                            Text("跟打器")
                        } icon: {
                            RoundedRectangle(cornerRadius: 4, style: .continuous)
                                .fill(Color.orange)
                                .frame(width: 20, height: 20)
                                .overlay(
                                    Image(systemName: "text.alignleft")
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(.white)
                                )
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help("打开嗨跟打器，用自己惯用的输入法练习跟打")
                    sidebarRow(.about, symbol: "info.circle", color: .purple)
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                SidebarReloadFooter()
            }
            .navigationSplitViewColumnWidth(min: 170, ideal: 190)
        } detail: {
            switch selection.section {
            case .switchless: SwitchlessSettingsView()
            case .shuangpin: ShuangpinView()
            case .about: AboutView()
            case .keyboard: KeyboardView()
            case .metrics: MetricsView()
            case .model: ModelView()
            case .userModel: UserModelView()
            case .rerank: RerankView()
            case .eval: EvalView()
            default: BasicView()
            }
        }
        .sheet(isPresented: $model.showingModelOnboarding) {
            ModelOnboardingSheet()
                .environmentObject(model)
                .environmentObject(downloads)
        }
    }

    private func sidebarRow(_ section: PanelSection, symbol: String, color: Color) -> some View {
        HStack(spacing: 6) {
            Label {
                Text(section.rawValue)
            } icon: {
                RoundedRectangle(cornerRadius: 4, style: .continuous)
                    .fill(color)
                    .frame(width: 20, height: 20)
                    .overlay(
                        Image(systemName: symbol)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(.white)
                    )
            }
            if section == .model {
                Spacer(minLength: 4)
                if downloads.isDownloading {
                    ProgressView()
                        .controlSize(.mini)
                        .scaleEffect(0.75)
                } else if model.hasMissingModels {
                    Circle()
                        .fill(Color.orange)
                        .frame(width: 7, height: 7)
                        .help("检测到缺失的整句语言模型，点击下载或离线导入")
                }
            }
        }
        .tag(section)
    }
}

/// Pinned bottom sidebar action for re-scanning schemes and reloading the
/// active scheme's lexicon and model (`⌘R`).
private struct SidebarReloadFooter: View {
    @EnvironmentObject private var model: PreferencesModel
    @State private var hovering = false

    private var surfaceFill: Color {
        if model.reloadJustCompleted {
            return Color.green.opacity(hovering ? 0.14 : 0.10)
        }
        return Color.primary.opacity(hovering ? 0.08 : 0.04)
    }

    private var surfaceBorder: Color {
        if model.reloadJustCompleted {
            return Color.green.opacity(0.24)
        }
        return Color.primary.opacity(hovering ? 0.12 : 0.07)
    }

    var body: some View {
        VStack(spacing: 0) {
            Rectangle()
                .fill(Color.primary.opacity(0.08))
                .frame(height: 0.5)
            Button {
                model.reload()
            } label: {
                HStack(spacing: 8) {
                    ZStack {
                        if model.isReloading {
                            ProgressView()
                                .controlSize(.mini)
                                .scaleEffect(0.85)
                        } else if model.reloadJustCompleted {
                            Image(systemName: "checkmark.circle.fill")
                                .font(.system(size: 12.5, weight: .semibold))
                                .foregroundStyle(.green)
                        } else {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(hovering ? Color.accentColor : Color.secondary)
                        }
                    }
                    .frame(width: 16, height: 16)

                    Text(model.isReloading
                         ? "正在载入…"
                         : (model.reloadJustCompleted ? "已重新载入" : "重新载入"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(model.reloadJustCompleted
                                         ? .primary
                                         : (hovering ? .primary : .secondary))
                        .lineLimit(1)

                    Spacer(minLength: 4)

                    if !model.isReloading && !model.reloadJustCompleted {
                        Text("⌘R")
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(.tertiary)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(surfaceFill)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(surfaceBorder, lineWidth: 0.5)
                )
                .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(model.isReloading)
            .keyboardShortcut("r", modifiers: .command)
            .onHover { hovering = $0 }
            .help("重新扫描应用与用户数据目录的方案，并重载当前方案的码表与模型 (⌘R)")
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
        }
        .animation(.easeOut(duration: 0.16), value: hovering)
        .animation(.easeOut(duration: 0.18), value: model.isReloading)
        .animation(.easeOut(duration: 0.18), value: model.reloadJustCompleted)
    }
}

/// Large section title like the reference layout; the window itself keeps the
/// constant "Hime 首选项" title.
private struct SectionHeading: View {
    let title: String

    var body: some View {
        HStack {
            Text(title)
                .font(.title)
                .fontWeight(.bold)
            Spacer(minLength: 0)
        }
        .padding([.top, .horizontal])
    }
}

private struct BasicView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "基本")
            Form {
                Section("方案") {
                    pickerRow(title: "方案码表",
                              hint: "切换方案将重载其默认设置",
                              selection: model.schemeSelection) {
                        ForEach(model.schemes) { scheme in
                            Text(scheme.name).tag(scheme.dir)
                        }
                    }
                    infoRow(title: "编码类型", value: model.codeTypeName)
                    infoRow(title: "方案说明", value: model.selectedScheme?.describe ?? "—")
                    infoRow(title: "作者", value: model.selectedScheme?.author ?? "—")
                    infoRow(title: "用户模型",
                            value: model.userNgram
                                ? "学习并参与重排"
                                : "不学习，仅用默认模型")
                }
                Section("编码") {
                    stepperRow(title: "最大码长",
                               hint: "单次编码的最长字母数",
                               value: $model.maxCodeLen,
                               range: PreferencesModel.maxCodeLenRange)
                        .disabled(model.isSentence)
                    switchRow(title: "自动上屏",
                              hint: "唯一候选达到码长时直接提交，整句中开启会略微降低准确性",
                              isOn: $model.autoCommit)
                    stepperRow(title: "自动上屏码长",
                               hint: "触发自动上屏的最短码长",
                               value: $model.autoCommitLength,
                               range: PreferencesModel.autoCommitLengthRange)
                        .disabled(!model.autoCommit || model.isSentence)
                    stepperRow(title: "顶屏码长",
                               hint: "将该长度之前的编码候选提交并驻留，0 为关闭",
                               value: $model.commitNextCode,
                               range: PreferencesModel.commitNextCodeRange)
                        .disabled(model.isSentence)
                    switchRow(title: "双拼显示全拼",
                              hint: "双拼编码区显示转换出的全拼，关闭则显示原始双拼按键",
                              isOn: $model.shuangpinPreeditPinyin)
                        .disabled(!model.isShuangpin)
                }
                Section("标点") {
                    switchRow(title: "中文标点",
                              hint: "开启输出中文标点，关闭输出英文标点",
                              isOn: model.asciiPunctSwitch)
                    switchRow(title: "英文/数字后使用英文标点",
                              hint: "输入英文或数字后的首个标点保持英文，如 12:30；同一标点连按两次则改为中文标点",
                              isOn: $model.englishPunctAfterAlnum)
                    switchRow(title: "使用分号/引号二三选",
                              hint: "有候选时分号选第二、引号选第三；候选不足时顺延",
                              isOn: $model.semicolonQuoteSelect)
                }
                Section("排版") {
                    switchRow(title: "中英文/数字间自动加空格",
                              hint: "中文与英文或数字前后自动插入半角空格，如「明天 12 点」「使用 Rust 重写」",
                              isOn: $model.autoSpace)
                }
                Section("候选窗") {
                    stepperRow(title: "候选数量",
                               hint: "每页候选数，数字键 1-N 选词",
                               value: $model.pageSize,
                               range: PreferencesModel.pageSizeRange)
                    switchRow(title: "候选窗显示输入码",
                              hint: "关闭时输入码内嵌在输入框内",
                              isOn: $model.showCodeInWindow)
                    LabeledContent("候选排列") {
                        Picker("候选排列", selection: $model.verticalCandidates) {
                            Text("横排").tag(false)
                            Text("竖排").tag(true)
                        }
                        .labelsHidden()
                        .pickerStyle(.segmented)
                        .fixedSize()
                    }
                    LabeledContent("候选字号") {
                        HStack(spacing: 8) {
                            Slider(value: $model.candidateFontSize,
                                   in: PreferencesModel.fontSizeRange, step: 1)
                                .frame(width: 160)
                            Text("\(Int(model.candidateFontSize))")
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                                .frame(width: 22, alignment: .trailing)
                        }
                    }
                }
            }
            .formStyle(.grouped)
        }
    }

    /// Row shaped like the reference: title with an inline grey caption on
    /// the left, value and up/down stepper right-aligned.
    private func stepperRow(title: String, hint: String,
                            value: Binding<Int>, range: ClosedRange<Int>) -> some View {
        LabeledContent {
            HStack(spacing: 6) {
                Text("\(value.wrappedValue)")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                Stepper("", value: value, in: range)
                    .labelsHidden()
            }
        } label: {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    /// Row with a drop-down on the right; `options` supplies the labeled
    /// tags the selection can take.
    private func pickerRow<Value: Hashable>(title: String, hint: String,
                                            selection: Binding<Value>,
                                            @ViewBuilder options: () -> some View) -> some View {
        LabeledContent {
            Picker("", selection: selection) {
                options()
            }
            .labelsHidden()
            .pickerStyle(.menu)
        } label: {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    /// Row with a switch on the right.
    private func switchRow(title: String, hint: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    /// Read-only metadata row (the scheme's own wording, never editable).
    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
        }
    }
}

/// 编码与输入 → 魔然拼音: Moran experience settings for 全拼 and 双拼.
private struct ShuangpinView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "魔然拼音")
            Form {
                if !model.isPinyinFamily {
                    Section {
                        Text("当前方案为「\(model.codeTypeName)」，以下魔然拼音设置将在切换到全拼或双拼方案后生效。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Section("输入模式") {
                    LabeledContent("辅助码模式") {
                        Picker("辅助码模式", selection: $model.shuangpinMode) {
                            Text("混输").tag("hybrid")
                            Text("辅筛").tag("aux_filter")
                            Text("纯拼音").tag("pure")
                        }
                        .labelsHidden()
                        .pickerStyle(.segmented)
                        .fixedSize()
                    }
                    spSwitch(title: "双拼显示全拼",
                             hint: "编码区显示转换出的全拼，关闭则显示原始双拼按键（仅双拼生效）",
                             isOn: $model.shuangpinPreeditPinyin)
                        .disabled(!model.isShuangpin)
                }
                Section("音形与简码（混输模式）") {
                    spSwitch(title: "固词模式 (Ctrl+X)",
                             hint: "四码优先输出固定词表，关闭则为动态动词模式",
                             isOn: $model.shuangpinInflexible)
                    spSwitch(title: "四码注入长词",
                             hint: "动词模式下将四码简码长词注入到第二候选位",
                             isOn: $model.shuangpinInjectFixedWords)
                    spSwitch(title: "四码注入单字",
                             hint: "将四码全码单字注入到第二候选位",
                             isOn: $model.shuangpinInjectFixedChars)
                    LabeledContent("四码注入优先级") {
                        Picker("四码注入优先级", selection: $model.shuangpinInjectPrioritize) {
                            Text("默认顺序").tag("any")
                            Text("单字优先").tag("char")
                            Text("长词优先").tag("word")
                        }
                        .labelsHidden()
                        .pickerStyle(.menu)
                    }
                    spSwitch(title: "单字出简让全",
                             hint: "已有三码以内简码的单字在四/五码时自动让位并提示简码",
                             isOn: $model.shuangpinIjrq)
                    spSwitch(title: "词级出简让全",
                             hint: "4→5 / 6→7 / 8→9 码时首选词未变则自动下沉一位",
                             isOn: $model.shuangpinIjrqWord)
                    spSwitch(title: "词辅筛选",
                             hint: "在二/三字词末尾追加 1 位辅助码筛选词语",
                             isOn: $model.shuangpinWordFilter)
                }
                .disabled(model.shuangpinMode != "hybrid")

                Section("辅筛设置（辅筛模式）") {
                    LabeledContent("辅码作用位置") {
                        Picker("辅码作用位置", selection: $model.shuangpinAuxPosition) {
                            Text("首尾任意字").tag("any")
                            Text("仅首字").tag("first")
                            Text("仅末字").tag("last")
                        }
                        .labelsHidden()
                        .pickerStyle(.menu)
                    }
                    spSwitch(title: "输入辅码首选下沉",
                             hint: "追加辅码后原首选仍匹配时标记 ▾ 并自动下沉",
                             isOn: $model.shuangpinAuxPriority)
                    spSwitch(title: "长句优先",
                             hint: "输入长句时固定整句在首位，避免候选跳动",
                             isOn: $model.shuangpinSentencePriority)
                    spSwitch(title: "四码单字优先",
                             hint: "前四码优先按「双拼+双辅」检索单字",
                             isOn: $model.shuangpinCharPriority)
                }
                .disabled(model.shuangpinMode != "aux_filter")

                Section("拼写与模糊音") {
                    spSwitch(title: "飞键支持",
                             hint: "自然码双拼支持 qx→qo、xq→xo、wz→wk 舒适键位（仅双拼生效）",
                             isOn: $model.shuangpinFlykeys)
                        .disabled(!model.isShuangpin)
                    spSwitch(title: "z ↔ zh", hint: "平翘舌模糊", isOn: $model.shuangpinFuzzyZZh)
                    spSwitch(title: "c ↔ ch", hint: "平翘舌模糊", isOn: $model.shuangpinFuzzyCCh)
                    spSwitch(title: "s ↔ sh", hint: "平翘舌模糊", isOn: $model.shuangpinFuzzySSh)
                    spSwitch(title: "n ↔ l", hint: "鼻边音模糊", isOn: $model.shuangpinFuzzyNL)
                    spSwitch(title: "h ↔ f", hint: "唇齿/舌根模糊", isOn: $model.shuangpinFuzzyHF)
                    spSwitch(title: "in ↔ ing", hint: "前后鼻音模糊", isOn: $model.shuangpinFuzzyInIng)
                    spSwitch(title: "en ↔ eng", hint: "前后鼻音模糊", isOn: $model.shuangpinFuzzyEnEng)
                    spSwitch(title: "an ↔ ang", hint: "前后鼻音模糊", isOn: $model.shuangpinFuzzyAnAng)
                }

                Section("交互与增强") {
                    spSwitch(title: "智能分号次选",
                             hint: "候选窗首页按 ; 自动跳过 Emoji 选下一中文/英文词",
                             isOn: $model.shuangpinSmartSemicolon)
                    spSwitch(title: "空闲分号快符",
                             hint: "未编码时按 ; 引导快符（;w→？，;d 重复上次上屏），关闭则直接输出；",
                             isOn: $model.shuangpinQuickSymbols)
                    spSwitch(title: "置顶与 // 加词",
                             hint: "支持 Ctrl+T 置顶、Ctrl+-/= 排序以及 编码//词 灵活造词",
                             isOn: $model.shuangpinPinEnable)
                    spSwitch(title: "英文混输",
                             hint: "支持大小写自适应、/ 空格与 /add 造词（Ctrl+K 删词）",
                             isOn: $model.shuangpinEnglish)
                    spSwitch(title: "略码展开",
                             hint: "编码时按 Shift+B/L/Y/V/Q 展开为 X不X / X了X / X一X / X着X着 / X来X去",
                             isOn: $model.shuangpinShorthands)
                }

                Section("滤镜与提示") {
                    spSwitch(title: "简繁切换 (Ctrl+S)",
                             hint: "输出繁体汉字，同时保持简体学习与词频统计",
                             isOn: $model.shuangpinTraditional)
                    spSwitch(title: "Emoji 联想 (Ctrl+Q)",
                             hint: "在中文候选后自动附带匹配表情",
                             isOn: $model.shuangpinEmoji)
                    spSwitch(title: "增广字集 (Ctrl+Shift+G)",
                             hint: "开启显示全部生僻扩展汉字，关闭仅显示常用字集",
                             isOn: $model.shuangpinExtendedCharset)
                    spSwitch(title: "自然码拆分提示 (Ctrl+I)",
                             hint: "单字候选附带部首拆分提示",
                             isOn: $model.shuangpinChaifen)
                    spSwitch(title: "声调拼音提示 (Ctrl+.)",
                             hint: "候选附带带声调全拼读音",
                             isOn: $model.shuangpinPinyinHint)
                    spSwitch(title: "辅助码提示",
                             hint: "单字/词组附带自然码双字母辅码",
                             isOn: $model.shuangpinAuxHint)
                    spSwitch(title: "简码提示",
                             hint: "提示可用更短的固定简码（⚡️）",
                             isOn: $model.shuangpinQuickCodeHint)
                    spSwitch(title: "Unicode 提示 (Ctrl+U)",
                             hint: "单字附带 [U+XXXX] 编码",
                             isOn: $model.shuangpinUnicodeHint)
                }

                Section("快捷键与引导码速查") {
                    spInfo("全拼辅码引导", "音节后加 ` + 1~2 位自然码辅码（如 hao`n / hao`nz）")
                    spInfo("光标跳音节", "Tab / Shift+Tab")
                    spInfo("切分轮换 / 偷辅码", "Ctrl+L / Ctrl+O")
                    spInfo("置顶 / 调整置顶顺位", "Ctrl+T / Ctrl+- / Ctrl+=")
                    spInfo("灵活造词", "编码//输入词（如 tnfb//tounaofengbao 或 tnfb//tbnkfgbk）")
                    spInfo("反查（两分/笔画/通配）", "` 或 olf… / obh… / hk`z / hao`n` / ``nz")
                    spInfo("日期 / 时间 / 节气 / 查日历", "orq / osj / oxq / oww / onl / ojq / N20260217")
                    spInfo("数字金额 / Unicode / 颜文字", "S123.45 / U9b54 / /xl / /orz")
                }
            }
            .formStyle(.grouped)
        }
    }

    private func spSwitch(title: String, hint: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    private func spInfo(_ title: String, _ value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.caption)
                .foregroundStyle(.secondary)
                .textSelection(.enabled)
        }
    }
}

/// 高级 → 模型: the n-gram model page (SPEC §7.5). The 状态 group mirrors
/// `hime_model_status` — the online flag plus every HFNGMF header field the
/// loaded (or resolvable) model carries; the 模型路径 group specifies the
/// `.hng` file via `hime_set_model_path` + `reload()` and shows where
/// automatic discovery looks.
private struct ModelView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "模型")
            Form {
                ModelAssetsManagementSection()
                Section("字级模型状态 (.hng2 / .hng)") {
                    LabeledContent("在线状态") {
                        if let status = model.modelStatus {
                            Text(status.online ? "onAir" : "offLine")
                                .fontWeight(.medium)
                                .foregroundStyle(status.online ? Color.green : Color.secondary)
                        } else {
                            Text("—")
                                .foregroundStyle(.secondary)
                        }
                    }
                    if let status = model.modelStatus {
                        if let error = status.error {
                            infoRow(title: "诊断", value: error)
                        }
                        if let info = status.info {
                            infoRow(title: "模型路径", value: status.path ?? "—")
                            infoRow(title: "格式", value: "\(info.format) (header v\(info.headerVersion))")
                            infoRow(title: "模型阶数", value: "\(info.order) 阶")
                            infoRow(title: "词表规模", value: Self.grouped(info.vocab))
                            infoRow(title: "热区规模", value: Self.grouped(info.hotLimit))
                            infoRow(title: "二元上下文", value: Self.grouped(info.biRows) + " 行")
                            infoRow(title: "三元上下文", value: Self.grouped(info.triRows) + " 行")
                            infoRow(title: "后继编码位宽",
                                    value: info.codeBits == 8
                                        ? "8-bit 量化（动态范围 \(info.codeRangeOct) 个倍频程）"
                                        : "\(info.codeBits)-bit")
                            infoRow(title: "文件大小", value: Self.fileSize(info.fileBytes))
                            infoRow(title: "修改时间", value: Self.timestamp(status.modifiedSecs))
                            infoRow(title: "构建标识", value: info.buildId)
                            infoRow(title: "构建信息", value: info.meta)
                        }
                        if let override = status.overridePath, override != status.path {
                            Text("指定路径尚未生效：点击侧栏「重新载入」后应用")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                Section("字级模型路径") {
                    infoRow(title: "指定路径", value: model.modelStatus?.overridePath ?? "自动查找")
                    infoRow(title: "默认位置", value: model.modelStatus?.defaultPath ?? "—")
                    LabeledContent("模型文件") {
                        HStack(spacing: 8) {
                            Button("选择…") { chooseModelPath() }
                            Button("恢复默认") { model.setModelPath(nil) }
                                .disabled(model.modelStatus?.overridePath == nil)
                        }
                    }
                    Text("未指定时在默认位置查找 sentence-ngram.hng2 / sentence-ngram.hng；指定路径拥有最高优先级，修改后经「重新载入」生效。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Section("词级模型状态 (.hwng)") {
                    if let wlm = model.rerankStatus?.wordLm {
                        LabeledContent("运行状态") {
                            Text(Self.wordLmState(wlm))
                                .fontWeight(.medium)
                                .foregroundStyle(wlm.loaded || wlm.info != nil ? Color.green : Color.secondary)
                        }
                        if let error = wlm.error, wlm.info == nil {
                            infoRow(title: "诊断", value: error)
                        }
                        if let info = wlm.info {
                            infoRow(title: "模型路径", value: wlm.path ?? "—")
                            infoRow(title: "格式", value: "\(info.format) · \(info.order)-gram")
                            infoRow(title: "词表规模", value: Self.grouped(info.vocab) + " 词")
                            infoRow(title: "热区规模", value: Self.grouped(info.hotLimit))
                            infoRow(title: "二元上下文", value: Self.grouped(info.biRows) + " 行")
                            infoRow(title: "三元上下文", value: Self.grouped(info.triRows) + " 行")
                            infoRow(title: "量化位宽", value: "\(info.quantBits)-bit")
                            infoRow(title: "文件大小", value: Self.fileSize(info.bytes))
                            infoRow(title: "构建标识", value: info.buildId)
                        } else {
                            infoRow(title: "模型路径", value: wlm.path ?? "未安装")
                        }
                        Text("词级模型通过上方「模型文件管理」在线下载或离线导入；首次整句解码时按需映射到内存，与字级模型联合解码/重排以提升词语搭配精度。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        infoRow(title: "运行状态", value: "—")
                    }
                }
            }
            .formStyle(.grouped)
        }
        .onAppear { model.refreshModelStatus() }
    }

    /// NSOpenPanel for the `.hng` / `.hng2` file; the selection is applied through
    /// `setModelPath`, which persists it and reloads the scheme.
    private func chooseModelPath() {
        let panel = NSOpenPanel()
        panel.title = "选择 HFNGMF 模型"
        panel.message = "选择 .hng / .hng2 整句语言模型文件"
        panel.prompt = "指定"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.allowedContentTypes = [.data]
        if let defaultPath = model.modelStatus?.defaultPath {
            panel.directoryURL = URL(fileURLWithPath: defaultPath).deletingLastPathComponent()
        }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        model.setModelPath(url.path)
    }

    /// Read-only value row; values are paths, numbers or build JSON, so the
    /// text stays selectable and middle-truncated.
    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .help(value)
        }
    }

    private static func wordLmState(_ status: WordLmStatus) -> String {
        if !status.enabled { return "已禁用" }
        if status.loaded { return "已加载" }
        if status.info != nil || status.path != nil { return "已安装（待首次整句解码）" }
        return "未安装"
    }

    private static func grouped(_ value: Int) -> String {
        value.formatted()
    }

    private static func fileSize(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    private static func timestamp(_ secs: Int64?) -> String {
        guard let secs, secs > 0 else { return "—" }
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        return formatter.string(from: Date(timeIntervalSince1970: TimeInterval(secs)))
    }
}

/// 高级 → 用户模型: the learned n-gram page (SPEC §7.7). The 状态 group
/// mirrors `hime_user_ngram_status` — whether the selected scheme learns,
/// what the file holds, and why it could not be read. The 路径 group shows
/// where `userNgram/user.hng` lives and opens the folder; 管理 opens the
/// CRUD window that edits the same file through `hime_user_ngram_edit`.
private struct UserModelView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "用户模型")
            Form {
                Section("状态") {
                    LabeledContent("学习状态") {
                        if let status = model.userModelStatus {
                            Text(status.active ? "学习中" : "未启用")
                                .fontWeight(.medium)
                                .foregroundStyle(status.active ? Color.green : Color.secondary)
                        } else {
                            Text("—").foregroundStyle(.secondary)
                        }
                    }
                    Text(model.userNgram
                         ? "当前方案把已上屏文字学进用户模型，并在排序时与默认模型混合。"
                         : "当前方案不学习用户输入；切到形码整句或全拼方案后生效。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    if let info = model.userModelStatus?.info {
                        if let error = info.error {
                            infoRow(title: "诊断", value: error)
                        }
                        infoRow(title: "格式", value: "\(info.format) · \(info.storage)")
                        infoRow(title: "字符条目", value: "\(info.unigrams) / 总计 \(info.unigramTotal) 次")
                        infoRow(title: "二元条目", value: Self.grouped(info.bigrams) + " 条")
                        infoRow(title: "三元条目", value: Self.grouped(info.trigrams) + " 条")
                        infoRow(title: "词表规模", value: Self.grouped(info.vocab))
                        infoRow(title: "文件大小", value: Self.fileSize(info.fileBytes))
                        infoRow(title: "修改时间", value: Self.timestamp(info.modifiedSecs))
                        infoRow(title: "构建时间", value: Self.timestamp(Int64(info.builtUnixtime)))
                    } else {
                        infoRow(title: "文件", value: "尚未创建")
                    }
                }
                Section("模型路径") {
                    infoRow(title: "模型文件", value: model.userModelStatus?.path ?? "—")
                    infoRow(title: "所在目录", value: model.userModelStatus?.folder ?? "—")
                    LabeledContent("管理") {
                        HStack(spacing: 8) {
                            Button("用户模型管理…") {
                                UserModelWindowController.shared.show(nil)
                            }
                            Button("打开目录") { openFolder() }
                            Button("立即保存") { model.saveUserModel() }
                                .disabled(model.userModelStatus?.info?.exists != true)
                        }
                    }
                    Text("用户模型按用户保存，跨方案共用同一份文件；清空或修改后，下一次候选即按新数据排序。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)
        }
        .onAppear {
            model.ensureUserModelFolder()
            model.startUserModelRefresh()
        }
        .onDisappear { model.stopUserModelRefresh() }
    }

    private func openFolder() {
        guard let path = model.userModelFolderPath else { return }
        NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: path)
    }

    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .help(value)
        }
    }

    private static func grouped(_ value: Int) -> String {
        value.formatted()
    }

    private static func fileSize(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    private static func timestamp(_ secs: Int64?) -> String {
        guard let secs, secs > 0 else { return "—" }
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        return formatter.string(from: Date(timeIntervalSince1970: TimeInterval(secs)))
    }
}

/// 高级 → 整句重排: the whole-sentence rerank assets (SPEC §7.3/§7.7). The
/// three groups mirror `hime_rerank_status` — the char 4-gram delta table, the
/// selected scheme's word-edge graph and the session Cache LM. Every value is
/// observational; the page only formats what Rust reports, and the live
/// cache readout follows typing in other apps while it stays visible.
private struct RerankView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "整句重排")
            Form {
                Section("字符 4-gram") {
                    if let status = model.rerankStatus?.delta4 {
                        LabeledContent("状态") {
                            Text(Self.delta4State(status))
                                .fontWeight(.medium)
                                .foregroundStyle(status.info != nil ? Color.green : Color.secondary)
                        }
                        if let error = status.error {
                            infoRow(title: "诊断", value: error)
                        }
                        if let info = status.info {
                            infoRow(title: "词表规模", value: Self.grouped(info.vocab))
                            infoRow(title: "表项", value: Self.grouped(info.entries) + " 条")
                            infoRow(title: "文件大小", value: Self.fileSize(info.bytes))
                            infoRow(title: "权重", value: String(format: "%.2f", info.beta))
                        }
                        infoRow(title: "文件路径", value: status.path ?? "未找到")
                        Text("首次整句解码时才映射；未解码前状态为「待加载」属于正常。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        infoRow(title: "状态", value: "—")
                    }
                }
                Section("词级 N-gram (.hwng)") {
                    if let wlm = model.rerankStatus?.wordLm {
                        LabeledContent("状态") {
                            Text(Self.wordLmState(wlm))
                                .fontWeight(.medium)
                                .foregroundStyle(wlm.loaded || wlm.info != nil ? Color.green : Color.secondary)
                        }
                        if let error = wlm.error, wlm.info == nil {
                            infoRow(title: "诊断", value: error)
                        }
                        if let info = wlm.info {
                            infoRow(title: "格式", value: "\(info.format) · \(info.order)-gram")
                            infoRow(title: "词表规模", value: Self.grouped(info.vocab) + " 词")
                            infoRow(title: "转移上下文", value: "\(Self.grouped(info.biRows)) bi / \(Self.grouped(info.triRows)) tri")
                            infoRow(title: "文件大小", value: Self.fileSize(info.bytes))
                        }
                        infoRow(title: "文件路径", value: wlm.path ?? "未安装")
                        Text("首次整句解码时按需映射；未解码前状态为「已安装（待加载）」属于正常。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        infoRow(title: "状态", value: "—")
                    }
                }
                Section("整句词边") {
                    if let edges = model.rerankStatus?.wordEdges {
                        LabeledContent("状态") {
                            Text(edges.active ? "在线" : "未启用")
                                .fontWeight(.medium)
                                .foregroundStyle(edges.active ? Color.green : Color.secondary)
                        }
                        if let source = edges.source {
                            infoRow(title: "来源", value: source)
                        }
                        infoRow(title: "词边格式",
                                value: edges.fromSidecar ? "码表旁车（PMI）" : "码表内嵌")
                        infoRow(title: "条目", value: Self.grouped(edges.entries) + " 条")
                        infoRow(title: "词语边", value: Self.grouped(edges.wordEdges) + " 条")
                        infoRow(title: "字间关联",
                                value: edges.hasAssociation ? "已启用" : "未启用")
                        infoRow(title: "最长码", value: "\(edges.maxCodeLength) 码")
                    } else {
                        Text("当前方案没有整句阶段；切到形码整句方案后显示其词边图。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Section("会话缓存") {
                    if let cache = model.rerankStatus?.cacheLm {
                        LabeledContent("状态") {
                            Text(cache.active ? "在线" : "未启用")
                                .fontWeight(.medium)
                                .foregroundStyle(cache.active ? Color.green : Color.secondary)
                        }
                        infoRow(title: "开关", value: cache.enabled ? "开启" : "关闭（HIME_CACHE_LM）")
                        infoRow(title: "窗口", value: "\(cache.window) 字")
                        infoRow(title: "跟踪上限", value: Self.grouped(cache.maxTracked))
                        infoRow(title: "加分", value: String(format: "%.2f", cache.bonus))
                        infoRow(title: "当前窗口",
                                value: "\(cache.characters) 字 · 共 \(cache.total) 次")
                        infoRow(title: "高频字符", value: Self.topCharacters(cache.top))
                        Text("会话缓存随最近一次输入更新；「会话」指最近创建的输入会话。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        infoRow(title: "状态", value: "—")
                    }
                }
            }
            .formStyle(.grouped)
        }
        .onAppear { model.startRerankRefresh() }
        .onDisappear { model.stopRerankRefresh() }
    }

    private static func delta4State(_ status: Delta4Status) -> String {
        if !status.enabled { return "已禁用" }
        if status.info != nil { return "已加载" }
        return "待加载"
    }

    private static func wordLmState(_ status: WordLmStatus) -> String {
        if !status.enabled { return "已禁用" }
        if status.loaded { return "已加载" }
        return (status.info != nil || status.path != nil) ? "已安装（待加载）" : "未安装"
    }

    private static func topCharacters(_ rows: [CacheLmRow]) -> String {
        guard !rows.isEmpty else { return "—" }
        return rows.map { "\($0.char)×\($0.count)" }.joined(separator: "  ")
    }

    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .help(value)
        }
    }

    private static func grouped(_ value: Int) -> String {
        value.formatted()
    }

    private static func fileSize(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }
}

/// 高级 → 数据指标 (SPEC §9): the typing averages, the first-choice rate and
/// the daily character grid. All numbers come from `hime_typing_stats`; the
/// page only formats and draws them.
private struct MetricsView: View {
    @EnvironmentObject private var model: PreferencesModel

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "数据指标")
            Form {
                Section("输入表现") {
                    if let speed = model.typingStats?.speed, speed.runs > 0 {
                        metricRow(title: "速度",
                                  hint: "每分钟上屏字数，取每次超过 15 字的输入",
                                  value: Self.decimal(speed.charsPerMin),
                                  unit: "字/分")
                        metricRow(title: "击键",
                                  hint: "每秒敲键次数，含上屏与编码键",
                                  value: Self.decimal(speed.keysPerSec),
                                  unit: "次/秒")
                        metricRow(title: "码长",
                                  hint: "平均每个字消耗的击键数",
                                  value: Self.decimal(speed.codeLength),
                                  unit: "键/字")
                        infoRow(title: "样本",
                                value: "\(Self.grouped(speed.runs)) 段 · \(Self.grouped(speed.chars)) 字 · \(Self.duration(speed.millis))")
                    } else {
                        metricRow(title: "速度", hint: "每分钟上屏字数，取每次超过 15 字的输入", value: "—", unit: "字/分")
                        metricRow(title: "击键", hint: "每秒敲键次数，含上屏与编码键", value: "—", unit: "次/秒")
                        metricRow(title: "码长", hint: "平均每个字消耗的击键数", value: "—", unit: "键/字")
                        Text("累计输入超过 15 字的段落才会进入速度、击键与码长的统计。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if let choice = model.typingStats?.firstChoice {
                        metricRow(title: "首选率",
                                  hint: "选词时直接上屏首选的比例",
                                  value: choice.selections > 0 ? Self.decimal(choice.rate) : "—",
                                  unit: "%")
                        infoRow(title: "选词",
                                value: "首选 \(Self.grouped(choice.preferred)) 次 / 共 \(Self.grouped(choice.selections)) 次")
                    }
                }
                Section("输入字数") {
                    if let chars = model.typingStats?.chars {
                        totalRow(title: "历史输入", value: chars.total)
                        totalRow(title: "今日", value: chars.today)
                        totalRow(title: "本周", value: chars.week)
                        totalRow(title: "本月", value: chars.month)
                        totalRow(title: "今年", value: chars.year)
                    } else {
                        Text("尚无统计数据。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if let stats = model.typingStats {
                        ActivityGrid(days: stats.days)
                            .padding(.vertical, 4)
                        if let error = stats.error {
                            infoRow(title: "诊断", value: error)
                        }
                        Text("标点、字母、数字都计为字数；颜色越深当天输入越多。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                if let stats = model.typingStats {
                    Section("统计文件") {
                        infoRow(title: "位置", value: stats.path.isEmpty ? "—" : stats.path)
                        infoRow(title: "文件大小", value: Self.fileSize(stats.fileBytes))
                        infoRow(title: "修改时间", value: Self.timestamp(stats.modifiedSecs))
                        LabeledContent("数据") {
                            Button("立即保存") { model.ensureTypingStatsStorage() }
                        }
                    }
                }
            }
            .formStyle(.grouped)
        }
        .onAppear {
            model.ensureTypingStatsStorage()
            model.startTypingStatsRefresh()
        }
        .onDisappear { model.stopTypingStatsRefresh() }
    }

    private func metricRow(title: String, hint: String, value: String, unit: String) -> some View {
        LabeledContent {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(value)
                    .font(.title3)
                    .fontWeight(.semibold)
                    .monospacedDigit()
                Text(unit)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        } label: {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    private func totalRow(title: String, value: Int64) -> some View {
        LabeledContent(title) {
            Text(Self.grouped(value))
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
    }

    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .help(value)
        }
    }

    static func grouped(_ value: Int64) -> String {
        value.formatted()
    }

    static func decimal(_ value: Double) -> String {
        String(format: "%.2f", value)
    }

    static func duration(_ millis: Int64) -> String {
        let seconds = millis / 1000
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }

    static func fileSize(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    static func timestamp(_ secs: Int64?) -> String {
        guard let secs, secs > 0 else { return "—" }
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        return formatter.string(from: Date(timeIntervalSince1970: TimeInterval(secs)))
    }
}

/// The daily character grid of 数据指标 (SPEC §9): GitHub-style weeks. Each
/// column is one week starting Monday, each cell one day shaded by that
/// day's character count. The grid sizes itself to the panel width.
private struct ActivityGrid: View {
    let days: [DayChars]

    private let gap: CGFloat = 2.5
    private let weekdayLabelWidth: CGFloat = 14
    private let headerHeight: CGFloat = 13

    /// Four shading steps above "nothing recorded".
    private static let levels: [Color] = [
        Color.accentColor.opacity(0.18),
        Color.accentColor.opacity(0.38),
        Color.accentColor.opacity(0.62),
        Color.accentColor.opacity(0.88),
    ]

    private struct Column: Identifiable {
        let id: Int
        let cells: [DayChars?]
    }

    /// The weeks of the grid, oldest first; the first and last columns may
    /// hold fewer than seven days, padded with nil.
    private var columns: [Column] {
        guard !days.isEmpty else { return [] }
        let calendar = Calendar(identifier: .gregorian)
        let parsedFirst = Self.date(days[0].date)
        // Pad the first week in front of its first day so Monday is on top.
        let weekday = parsedFirst.map { (calendar.component(.weekday, from: $0) + 5) % 7 } ?? 0
        var cells: [DayChars?] = Array(repeating: nil, count: weekday)
        for day in days {
            cells.append(day)
        }
        while cells.count % 7 != 0 {
            cells.append(nil)
        }
        return stride(from: 0, to: cells.count, by: 7).enumerated().map { index, start in
            Column(id: index, cells: Array(cells[start..<start + 7]))
        }
    }

    /// Character count thresholds: the 20th, 40th, 60th and 80th percentile of
    /// the recorded days, so the shading adapts to the user's volume.
    private var thresholds: [Int64] {
        let values = days.map(\.chars).filter { $0 > 0 }.sorted()
        guard !values.isEmpty else { return [1, 2, 3, 4] }
        func percentile(_ fraction: Double) -> Int64 {
            let index = min(values.count - 1, Int(Double(values.count) * fraction))
            return max(1, values[index])
        }
        return [percentile(0.2), percentile(0.4), percentile(0.6), percentile(0.8)]
    }

    private var maxChars: Int64 {
        days.map(\.chars).max() ?? 0
    }

    private var totalChars: Int64 {
        days.map(\.chars).reduce(0, +)
    }

    private static func date(_ key: String) -> Date? {
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd"
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        return formatter.date(from: key)
    }

    private func shade(_ chars: Int64) -> Color {
        guard chars > 0 else {
            return Color.secondary.opacity(0.12)
        }
        let limits = thresholds
        if chars <= limits[0] { return Self.levels[0] }
        if chars <= limits[1] { return Self.levels[1] }
        if chars <= limits[2] { return Self.levels[2] }
        return Self.levels[3]
    }

    private struct MonthLabel {
        let text: String
        let column: Int
    }

    private var monthLabels: [MonthLabel] {
        let calendar = Calendar(identifier: .gregorian)
        var labels: [MonthLabel] = []
        var lastMonth = -1
        for (index, column) in columns.enumerated() {
            guard let first = column.cells.compactMap({ $0 }).first,
                  let date = Self.date(first.date) else { continue }
            let month = calendar.component(.month, from: date)
            if month != lastMonth {
                labels.append(MonthLabel(text: "\(month)月", column: index))
                lastMonth = month
            }
        }
        return labels
    }

    private var weekdayLabels: [String] {
        ["一", "", "三", "", "五", "", "日"]
    }

    /// Cell edge computed from the panel width: the whole year fits without
    /// scrolling at any window size the panel allows.
    private func cellSize(for width: CGFloat) -> CGFloat {
        let count = CGFloat(max(columns.count, 1))
        let available = width - weekdayLabelWidth - 6
        let size = (available - (count - 1) * gap) / count
        return min(13, max(6, size))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            GeometryReader { proxy in
                let cell = cellSize(for: proxy.size.width)
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .trailing, spacing: gap) {
                        ForEach(Array(weekdayLabels.enumerated()), id: \.offset) { _, label in
                            Text(label)
                                .font(.system(size: 8))
                                .foregroundStyle(.tertiary)
                                .frame(width: weekdayLabelWidth, height: cell)
                        }
                    }
                    .padding(.top, headerHeight)
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(alignment: .top, spacing: gap) {
                            ForEach(columns) { column in
                                Color.clear
                                    .frame(width: cell, height: headerHeight)
                                    .overlay(alignment: .leading) {
                                        if let label = monthLabels.first(where: { $0.column == column.id }) {
                                            Text(label.text)
                                                .font(.system(size: 9))
                                                .foregroundStyle(.tertiary)
                                                .fixedSize()
                                        }
                                    }
                            }
                        }
                        HStack(spacing: gap) {
                            ForEach(columns) { column in
                                VStack(spacing: gap) {
                                    ForEach(Array(column.cells.enumerated()), id: \.offset) { _, day in
                                        RoundedRectangle(cornerRadius: 2, style: .continuous)
                                            .fill(day.map { shade($0.chars) } ?? Color.clear)
                                            .frame(width: cell, height: cell)
                                            .help(day.map { "\($0.date) · \(Self.format($0.chars)) 字" } ?? "")
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .frame(height: headerHeight + 3 + 7 * 13 + 6 * gap)
            HStack(spacing: 6) {
                Text("近 \(days.count) 天 · \(Self.format(totalChars)) 字")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Text("少")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                ForEach(0..<4) { level in
                    RoundedRectangle(cornerRadius: 2, style: .continuous)
                        .fill(Self.levels[level])
                        .frame(width: 9, height: 9)
                }
                Text("多")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    static func format(_ value: Int64) -> String {
        value.formatted()
    }
}

/// 高级 → 键盘用指 (SPEC §9): a drawn Mac keyboard shaded by the selected
/// scheme's key histogram, beside the left/right balance (键法) and the
/// per-finger shares (用指分布). Scheme choice only selects which block of
/// `hime_typing_stats` to draw; the engine owns every count and the finger
/// map.
private struct KeyboardView: View {
    @EnvironmentObject private var model: PreferencesModel

    /// The scheme whose histogram is drawn. An explicit choice wins; the
    /// engine's active scheme is the default, so the page opens on the
    /// scheme being typed with.
    private var selected: KeyboardStats? {
        guard let stats = model.typingStats else { return nil }
        let dir = model.keyboardSchemeChoice
        guard !dir.isEmpty else { return stats.keyboard }
        return stats.keyboards.first { $0.scheme == dir } ?? stats.keyboard
    }

    /// Every recorded press, arrows and function keys included; `total` only
    /// counts the keys that map to a finger.
    private var recordedPresses: Int64 {
        selected?.keys.values.reduce(0, +) ?? 0
    }

    /// Folder names offered by the picker: every scheme with recorded
    /// presses, plus the active scheme even before its first keystroke.
    private var schemeChoices: [String] {
        guard let stats = model.typingStats else { return [] }
        var dirs = stats.keyboards.map(\.scheme)
        if !stats.activeScheme.isEmpty && !dirs.contains(stats.activeScheme) {
            dirs.append(stats.activeScheme)
        }
        return dirs
    }

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "键盘用指")
            Form {
                Section("方案统计") {
                    pickerRow(title: "统计方案",
                              hint: "按方案分别统计热力分布",
                              selection: $model.keyboardSchemeChoice) {
                        Text("跟随当前方案（\(schemeName(model.typingStats?.activeScheme ?? ""))）")
                            .tag("")
                        ForEach(schemeChoices, id: \.self) { dir in
                            Text(schemeName(dir)).tag(dir)
                        }
                    }
                    LabeledContent("击键总数") {
                        Text("\(MetricsView.grouped(recordedPresses)) 次")
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
                Section("键盘热力") {
                    switchRow(title: "展示退格/回车键",
                              hint: "两者击键数通常高过编码键，关闭时深浅按其余键归一",
                              isOn: $model.keyboardShowsEditKeys)
                    MacKeyboardHeatmap(stats: selected,
                                       showsEditKeys: model.keyboardShowsEditKeys)
                        .padding(.vertical, 6)
                    HStack(spacing: 6) {
                        Text("浅")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                        ForEach(1..<6) { level in
                            RoundedRectangle(cornerRadius: 3, style: .continuous)
                                .fill(MacKeyboardHeatmap.shade(level: level))
                                .frame(width: 22, height: 10)
                        }
                        Text("深")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                        Text("箭头与功能键不计入手掌、手指分布。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .padding(.leading, 6)
                    }
                }
                Section("键法") {
                    if let keyboard = selected, keyboard.left + keyboard.right > 0 {
                        LabeledContent("左右手均衡") {
                            Text("\(String(format: "%.2f", keyboard.balance))%")
                                .font(.title3)
                                .fontWeight(.semibold)
                                .monospacedDigit()
                        }
                        HandBalanceBar(left: keyboard.left,
                                       right: keyboard.right,
                                       thumb: keyboard.thumb)
                            .padding(.vertical, 4)
                        infoRow(title: "左手", value: "\(MetricsView.grouped(keyboard.left)) 次")
                        infoRow(title: "右手", value: "\(MetricsView.grouped(keyboard.right)) 次")
                        infoRow(title: "拇指", value: "\(MetricsView.grouped(keyboard.thumb)) 次")
                    } else {
                        Text("切换方案并打几个字后，这里显示左右手的分担。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Section("用指分布") {
                    if let keyboard = selected {
                        FingerBars(fingers: keyboard.fingers, total: recordedPresses)
                    } else {
                        Text("尚无击键记录。")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                if let stats = model.typingStats, let error = stats.error {
                    Section("统计文件") { infoRow(title: "诊断", value: error) }
                }
            }
            .formStyle(.grouped)
        }
        .onAppear {
            model.ensureTypingStatsStorage()
            model.startTypingStatsRefresh()
        }
        .onDisappear { model.stopTypingStatsRefresh() }
    }

    private func schemeName(_ dir: String) -> String {
        model.schemes.first { $0.dir == dir }?.name ?? (dir.isEmpty ? "—" : dir)
    }

    /// Row with a drop-down on the right, titled and hinted on the left.
    private func pickerRow<Value: Hashable>(title: String, hint: String,
                                            selection: Binding<Value>,
                                            @ViewBuilder options: () -> some View) -> some View {
        LabeledContent {
            Picker("", selection: selection) { options() }
                .labelsHidden()
                .pickerStyle(.menu)
        } label: {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    /// Row with a switch on the right.
    private func switchRow(title: String, hint: String,
                           isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            HStack(spacing: 8) {
                Text(title)
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
    }

    private func infoRow(title: String, value: String) -> some View {
        LabeledContent(title) {
            Text(value)
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
    }
}

/// Drawn ANSI Mac keyboard: the function row, the main block and the arrow
/// pad, each key filled by its share of the scheme's presses. Drawn in a
/// fixed design space and scaled to whatever width the form offers, so the
/// board always fits; only counts and canonical key names cross from Rust
/// (SPEC §9).
private struct MacKeyboardHeatmap: View {
    let stats: KeyboardStats?
    /// Draws and shades Backspace and Enter; off leaves them decoration and
    /// out of the heat scale, so the encoding keys keep their contrast.
    let showsEditKeys: Bool

    /// A 15-unit ANSI block; every main row is stretched to end on
    /// `mainRight`, so the board has one clean right edge.
    private static let designWidth: CGFloat = 598
    private static let designHeight: CGFloat = 206
    private static let inset: CGFloat = 16
    private static let key: CGFloat = 34
    private static let gap: CGFloat = 4
    private static let rowHeight: CGFloat = 27
    private static let functionHeight: CGFloat = 16
    private static let functionGap: CGFloat = 7
    private static var mainWidth: CGFloat { 15 * key + 14 * gap }
    private static var mainRight: CGFloat { inset + mainWidth }

    /// Five heat steps plus the untouched base.
    static let shades: [Color] = [
        Color.secondary.opacity(0.10),
        Color.accentColor.opacity(0.20),
        Color.accentColor.opacity(0.40),
        Color.accentColor.opacity(0.62),
        Color.accentColor.opacity(0.84),
    ]

    static func shade(level: Int) -> Color {
        shades[min(max(level, 0), shades.count - 1)]
    }

    /// The two editing keys the 键盘热力 toggle controls. The engine records
    /// them as any other key; their counts are the highest on the board.
    private static let editKeys: Set<String> = ["Backspace", "Enter"]

    /// Hottest key of the drawn set; the heat scale is normalised against it.
    private var maxCount: Int64 {
        guard let stats else { return 0 }
        return stats.keys
            .filter { showsEditKeys || !Self.editKeys.contains($0.key) }
            .values
            .max() ?? 0
    }

    private func level(_ key: String) -> Int {
        guard let stats, maxCount > 0, stats.count(key) > 0 else { return 0 }
        let ratio = Double(stats.count(key)) / Double(maxCount)
        return min(4, 1 + Int(ratio * 4.0 - 0.0001))
    }

    /// Text stays readable on the two darkest steps.
    private static func textColor(level: Int) -> Color {
        level >= 4 ? .white : .primary
    }

    private struct Cap {
        let name: String
        let label: String
        var width: CGFloat = 1
        /// Records key presses; modifier and function keys are decoration.
        var recorded = true
        /// Absorbs the width left over by this row's key count, so all rows
        /// start and end on the same edges.
        var stretch = false
    }

    private var functionRow: [Cap] {
        [
            Cap(name: "Escape", label: "esc"),
            Cap(name: "BrightnessDown", label: "☀︎", recorded: false),
            Cap(name: "BrightnessUp", label: "☀︎", recorded: false),
            Cap(name: "MissionControl", label: "▦", recorded: false),
            Cap(name: "Launchpad", label: "◫", recorded: false),
            Cap(name: "KeyboardBacklight", label: "☼", recorded: false),
            Cap(name: "PrevTrack", label: "◀◀", recorded: false),
            Cap(name: "PlayPause", label: "▶︎❙❙", recorded: false),
            Cap(name: "NextTrack", label: "▶▶", recorded: false),
            Cap(name: "Mute", label: "⊘", recorded: false),
            Cap(name: "VolumeDown", label: "−", recorded: false),
            Cap(name: "VolumeUp", label: "+", recorded: false),
            Cap(name: "Eject", label: "⏏", recorded: false),
        ]
    }

    private var mainRows: [[Cap]] {
        [
            [
                Cap(name: "`", label: "`"), Cap(name: "1", label: "1"),
                Cap(name: "2", label: "2"), Cap(name: "3", label: "3"),
                Cap(name: "4", label: "4"), Cap(name: "5", label: "5"),
                Cap(name: "6", label: "6"), Cap(name: "7", label: "7"),
                Cap(name: "8", label: "8"), Cap(name: "9", label: "9"),
                Cap(name: "0", label: "0"), Cap(name: "-", label: "-"),
                Cap(name: "=", label: "="),
                Cap(name: "Backspace", label: "delete", width: 2,
                    recorded: showsEditKeys, stretch: true),
            ],
            [
                Cap(name: "Tab", label: "⇥", width: 1.5), Cap(name: "q", label: "q"),
                Cap(name: "w", label: "w"), Cap(name: "e", label: "e"), Cap(name: "r", label: "r"),
                Cap(name: "t", label: "t"), Cap(name: "y", label: "y"), Cap(name: "u", label: "u"),
                Cap(name: "i", label: "i"), Cap(name: "o", label: "o"), Cap(name: "p", label: "p"),
                Cap(name: "[", label: "["), Cap(name: "]", label: "]"),
                Cap(name: "\\", label: "\\", width: 1.5, stretch: true),
            ],
            [
                Cap(name: "CapsLock", label: "⇪", width: 1.75, recorded: false),
                Cap(name: "a", label: "a"), Cap(name: "s", label: "s"), Cap(name: "d", label: "d"),
                Cap(name: "f", label: "f"), Cap(name: "g", label: "g"), Cap(name: "h", label: "h"),
                Cap(name: "j", label: "j"), Cap(name: "k", label: "k"), Cap(name: "l", label: "l"),
                Cap(name: ";", label: ";"), Cap(name: "'", label: "'"),
                Cap(name: "Enter", label: "return", width: 2.25,
                    recorded: showsEditKeys, stretch: true),
            ],
            [
                Cap(name: "ShiftLeft", label: "⇧", width: 2.25, recorded: false),
                Cap(name: "z", label: "z"), Cap(name: "x", label: "x"), Cap(name: "c", label: "c"),
                Cap(name: "v", label: "v"), Cap(name: "b", label: "b"), Cap(name: "n", label: "n"),
                Cap(name: "m", label: "m"), Cap(name: ",", label: ","), Cap(name: ".", label: "."),
                Cap(name: "/", label: "/"),
                Cap(name: "ShiftRight", label: "⇧", width: 2.75, recorded: false,
                    stretch: true),
            ],
            [
                Cap(name: "fn", label: "fn", recorded: false),
                Cap(name: "Control", label: "⌃", recorded: false),
                Cap(name: "Option", label: "⌥", recorded: false),
                Cap(name: "Command", label: "⌘", width: 1.25, recorded: false),
                Cap(name: "Space", label: "", width: 5.25, stretch: true),
                Cap(name: "CommandRight", label: "⌘", width: 1.25, recorded: false),
                Cap(name: "OptionRight", label: "⌥", recorded: false),
            ],
        ]
    }

    var body: some View {
        Canvas { context, size in
            let scale = size.width / Self.designWidth
            context.scaleBy(x: scale, y: scale)
            draw(&context)
        }
        .frame(maxWidth: .infinity)
        .aspectRatio(Self.designWidth / Self.designHeight, contentMode: .fit)
    }

    private func draw(_ context: inout GraphicsContext) {
        let board = CGRect(x: 0, y: 0, width: Self.designWidth, height: Self.designHeight)
        context.fill(
            Path(roundedRect: board, cornerRadius: 12),
            with: .color(Color.secondary.opacity(0.055))
        )
        context.stroke(
            Path(roundedRect: board.insetBy(dx: 0.25, dy: 0.25), cornerRadius: 12),
            with: .color(Color.secondary.opacity(0.18)),
            lineWidth: 0.5
        )

        // Function row: thirteen decorative caps spread across the block.
        let functionWidth =
            (Self.mainWidth - CGFloat(functionRow.count - 1) * Self.gap)
            / CGFloat(functionRow.count)
        var functionX = Self.inset
        for cap in functionRow {
            let rect = CGRect(x: functionX, y: Self.inset,
                              width: functionWidth, height: Self.functionHeight)
            drawKey(&context, rect: rect, fill: Color.secondary.opacity(0.07),
                    stroke: Color.secondary.opacity(0.14),
                    label: cap.label, labelColor: Color.secondary.opacity(0.6),
                    count: nil, fontSize: 7.5)
            functionX += functionWidth + Self.gap
        }

        // Main block. The bottom row stops one gap before the arrow cluster.
        let arrowWidth = Self.key * 0.9
        let clusterWidth = arrowWidth * 3 + Self.gap * 2
        let arrowLeft = Self.mainRight - clusterWidth
        let mainY = Self.inset + Self.functionHeight + Self.functionGap
        for (index, row) in mainRows.enumerated() {
            let y = mainY + CGFloat(index) * (Self.rowHeight + Self.gap)
            let limit = index == mainRows.count - 1 ? arrowLeft - Self.gap : Self.mainRight
            drawRow(&context, row, y: y, limit: limit)
        }

        // Arrow pad: the inverted-T cluster, half height like on the Mac.
        let padTop = mainY + 4 * (Self.rowHeight + Self.gap)
        let half = (Self.rowHeight - Self.gap) * 0.5
        let column = { (index: Int) in arrowLeft + CGFloat(index) * (arrowWidth + Self.gap) }
        drawArrow(&context, rect: CGRect(x: column(1), y: padTop,
                                        width: arrowWidth, height: half),
                  name: "Up", label: "▲")
        for (index, cap) in [Cap(name: "Left", label: "◀"), Cap(name: "Down", label: "▼"),
                             Cap(name: "Right", label: "▶")].enumerated() {
            drawArrow(&context,
                      rect: CGRect(x: column(index), y: padTop + half + Self.gap,
                                   width: arrowWidth, height: half),
                      name: cap.name, label: cap.label)
        }
    }

    /// Lay out one main row: keys keep their unit widths and the stretch cap
    /// absorbs the difference to `limit`, so every row ends on the same edge.
    private func drawRow(_ context: inout GraphicsContext, _ caps: [Cap],
                         y: CGFloat, limit: CGFloat) {
        let base = caps.reduce(0) { $0 + $1.width * Self.key }
        let gaps = CGFloat(caps.count - 1) * Self.gap
        let extra = limit - Self.inset - base - gaps
        let stretchUnits = caps.filter(\.stretch).reduce(0) { $0 + $1.width }
        var x = Self.inset
        for cap in caps {
            let extraWidth = cap.stretch && stretchUnits > 0
                ? extra * cap.width / stretchUnits : 0
            let width = cap.width * Self.key + extraWidth
            let rect = CGRect(x: x, y: y, width: width, height: Self.rowHeight)
            let heat = cap.recorded ? level(cap.name) : 0
            let count = cap.recorded ? stats?.count(cap.name) ?? 0 : 0
            drawKey(&context, rect: rect, fill: Self.shade(level: heat),
                    stroke: Color.secondary.opacity(0.22),
                    label: cap.label,
                    labelColor: Self.textColor(level: heat).opacity(0.8),
                    count: count > 0 ? Self.format(count) : nil,
                    fontSize: 10)
            x += width + Self.gap
        }
    }

    private func drawArrow(_ context: inout GraphicsContext, rect: CGRect,
                           name: String, label: String) {
        let heat = level(name)
        drawKey(&context, rect: rect, fill: Self.shade(level: heat),
                stroke: Color.secondary.opacity(0.22), label: label,
                labelColor: Self.textColor(level: heat).opacity(0.8),
                count: nil, fontSize: 9, centered: true)
    }

    private func drawKey(_ context: inout GraphicsContext, rect: CGRect, fill: Color,
                         stroke: Color, label: String, labelColor: Color,
                         count: String?, fontSize: CGFloat, countSize: CGFloat = 8,
                         centered: Bool = false) {
        let path = Path(roundedRect: rect, cornerRadius: 3.5)
        context.fill(path, with: .color(fill))
        context.stroke(path, with: .color(stroke), lineWidth: 0.5)
        if !label.isEmpty {
            let text = Text(label)
                .font(.system(size: fontSize, weight: .medium))
                .foregroundColor(labelColor)
            context.draw(text,
                         at: centered
                            ? CGPoint(x: rect.midX, y: rect.midY)
                            : CGPoint(x: rect.minX + 4, y: rect.minY + 3),
                         anchor: centered ? .center : .topLeading)
        }
        if let count {
            let text = Text(count)
                .font(.system(size: countSize, weight: .semibold).monospacedDigit())
                .foregroundColor(labelColor)
            context.draw(text,
                         at: CGPoint(x: rect.maxX - 5, y: rect.maxY - 3),
                         anchor: .bottomTrailing)
        }
    }

    static func format(_ value: Int64) -> String {
        value.formatted()
    }
}

/// 键法: the left / right balance with the thumbs as their own segment.
private struct HandBalanceBar: View {
    let left: Int64
    let right: Int64
    let thumb: Int64

    private var total: Double {
        Double(max(1, left + right + thumb))
    }

    var body: some View {
        GeometryReader { proxy in
            let width = proxy.size.width
            HStack(spacing: 2) {
                segment(width: width * Double(left) / total, color: .blue.opacity(0.75))
                segment(width: width * Double(thumb) / total, color: .green.opacity(0.55))
                segment(width: width * Double(right) / total, color: .orange.opacity(0.75))
            }
        }
        .frame(height: 14)
        .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
    }

    private func segment(width: CGFloat, color: Color) -> some View {
        RoundedRectangle(cornerRadius: 3, style: .continuous)
            .fill(color)
            .frame(width: max(width - 2, 0))
    }
}

/// 用指分布: one bar per finger in draw order, sized by its share of the
/// scheme's placed presses.
private struct FingerBars: View {
    let fingers: [FingerShare]
    let total: Int64

    private var placed: Int64 {
        fingers.map(\.count).reduce(0, +)
    }

    private func color(_ hand: String) -> Color {
        switch hand {
        case "left": return .blue.opacity(0.75)
        case "right": return .orange.opacity(0.75)
        default: return .green.opacity(0.6)
        }
    }

    /// Largest finger count, so the longest bar fills the track; the label
    /// still reports the true percentage of placed presses.
    private var peak: Double {
        Double(fingers.map(\.count).max() ?? 0)
    }

    var body: some View {
        if placed == 0 {
            Text("尚无击键记录。")
                .font(.caption)
                .foregroundStyle(.secondary)
        } else {
            ForEach(fingers) { finger in
                let share = Double(finger.count) / Double(placed) * 100
                let bar = peak > 0 ? Double(finger.count) / peak : 0
                LabeledContent {
                    HStack(spacing: 8) {
                        GeometryReader { proxy in
                            ZStack(alignment: .leading) {
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(Color.secondary.opacity(0.10))
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(color(finger.hand))
                                    .frame(width: max(proxy.size.width * bar, 2))
                            }
                        }
                        .frame(width: 260, height: 11)
                        Text(String(format: "%.2f%%", share))
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                            .frame(width: 52, alignment: .trailing)
                        Text(MetricsView.grouped(finger.count))
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.tertiary)
                            .frame(width: 56, alignment: .trailing)
                    }
                } label: {
                    Text(finger.name)
                }
            }
            Text("击键总数 \(MetricsView.grouped(total))，其中 \(MetricsView.grouped(placed)) 次落在主键区。")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}

/// Opens the bundled 跟打 app. It is a separate process ("Higen Datch") so
/// its window, menu bar name and lifetime are independent of the IME server.
enum PracticeLauncher {
    private static let helperBundle = "Contents/Helpers/Higen Datch.app"
    private static let helperIdentifier = "com.hime.inputmethod.HigenDatch"

    static func open() {
        if let running = NSRunningApplication
            .runningApplications(withBundleIdentifier: helperIdentifier)
            .first {
            running.activate(options: [.activateAllWindows])
            return
        }
        let url = Bundle.main.bundleURL.appendingPathComponent(helperBundle)
        guard FileManager.default.fileExists(atPath: url.path) else {
            present("跟打器组件缺失",
                    "当前安装里没有 Higen Datch。请重新安装嗨输入法，或运行 platforms/macos/build.sh --install 后再试。")
            return
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        configuration.addsToRecentItems = false
        NSWorkspace.shared.openApplication(at: url, configuration: configuration) { _, error in
            guard let error else { return }
            DispatchQueue.main.async {
                present("无法打开跟打器", error.localizedDescription)
            }
        }
    }

    private static func present(_ title: String, _ message: String) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .warning
        alert.runModal()
    }
}

/// 高级 → 整句测评 (SPEC §11): score every whole-sentence scheme against the
/// bundled corpus, so a new n-gram model or a new sentence table is compared on
/// one number. The learned user model is never involved, which is what makes
/// two machines' numbers comparable.
///
/// The page is a dashboard: an environment card (what a run would use), one
/// scorecard per scheme (hero 首选率, the three hit rates as one shared-scale
/// bar, the run details), a leaderboard shown once two results exist, and the
/// scoring method as a footnote.
private struct EvalView: View {
    @EnvironmentObject private var model: PreferencesModel

    /// Scheme folder currently showing a result; drives the "最新" chip.
    @State private var lastScoredScheme = ""
    /// Result keys already seen; a key appearing for the first time is the
    /// freshest run, which the struct itself does not record.
    @State private var seenResultKeys = Set<String>()
    /// Method note expanded; the short form answers most readers.
    @State private var methodExpanded = false

    /// Scored schemes first, best 首选率 on top; unscored schemes keep the
    /// engine's order below them.
    private var sortedSchemes: [EvalScheme] {
        (model.evalStatus?.schemes ?? []).sorted { lhs, rhs in
            let l = model.evalResults[lhs.dir]?.top1Percent
            let r = model.evalResults[rhs.dir]?.top1Percent
            switch (l, r) {
            case let (l?, r?): return l > r
            case (.some, .none): return true
            default: return false
            }
        }
    }

    /// Results in the same order as the cards, so the bars line up with them.
    private var scoredResults: [EvalResult] {
        sortedSchemes.compactMap { model.evalResults[$0.dir] }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Form {
                Section("测评环境") {
                    EnvCard(status: model.evalStatus)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 12)
                }

                if let error = model.evalError {
                    Section {
                        ErrorBanner(text: error)
                            .padding([.horizontal, .vertical], 12)
                    }
                }

                if model.evalStatus?.schemes.isEmpty == false {
                    ForEach(sortedSchemes) { scheme in
                        Section {
                            schemeBody(scheme)
                                .padding(.horizontal, 14)
                                .padding(.vertical, 12)
                        }
                    }
                } else {
                    Section {
                        Text("没有可测评的整句方案（全拼 / 形码整句）。")
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .center)
                            .padding(.vertical, 10)
                    }
                }

                if scoredResults.count >= 2 {
                    Section("首选率对比") {
                        ForEach(scoredResults) { result in
                            CompareRow(result: result,
                                       name: schemeName(for: result),
                                       leader: result.top1Percent
                                           >= (scoredResults.map(\.top1Percent).max() ?? 0),
                                       leaderCount: scoredResults.filter {
                                           $0.top1Percent == (scoredResults.map(\.top1Percent).max() ?? 0)
                                       }.count)
                                .padding([.horizontal, .vertical], 9)
                        }
                    }
                }

                Section {
                    MethodNote(expanded: $methodExpanded)
                        .padding([.horizontal, .vertical], 12)
                }
            }
            .formStyle(.grouped)
        }
        .onAppear { model.refreshEvalStatus() }
        .onChange(of: model.evalResults) { results in
            let keys = Set(results.keys)
            if let newest = keys.subtracting(seenResultKeys).first {
                lastScoredScheme = newest
            }
            seenResultKeys = keys
        }
    }

    /// Title, one-line purpose and the two run actions; the primary action
    /// belongs where it is read, not at the bottom of a scroll view.
    private var header: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("整句测评")
                .font(.system(.largeTitle, design: .default, weight: .bold))
            Text("在内置语料上运行整句解码，只用方案自身的码表与默认 n-gram 模型打分；结果只取决于方案与模型，换机器也可复现。")
                .font(.callout)
                .foregroundStyle(.secondary)
            HStack(spacing: 10) {
                Button {
                    model.runAllEvaluations()
                } label: {
                    if model.evalRunning == nil {
                        Label("测评全部方案", systemImage: "play.fill")
                    } else {
                        HStack(spacing: 6) {
                            ProgressView()
                                .controlSize(.small)
                            Text("正在测评…")
                        }
                    }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(model.evalRunning != nil || model.evalStatus?.schemes.isEmpty != false)
                Button("清空结果", action: model.clearEvalResults)
                    .controlSize(.large)
                    .disabled(model.evalResults.isEmpty && model.evalError == nil)
                Spacer()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 20)
        .padding(.top, 18)
        .padding(.bottom, 4)
    }

    /// One scheme: header line, the score (or the empty state), and the
    /// details line, flat inside its own section card. Running dims the body
    /// and adds a progress rail along the card's top edge.
    @ViewBuilder
    private func schemeBody(_ scheme: EvalScheme) -> some View {
        let result = model.evalResults[scheme.dir]
        let running = model.evalRunning == scheme.dir
        VStack(alignment: .leading, spacing: running ? 8 : 14) {
            if running {
                ProgressView()
                    .progressViewStyle(.linear)
                    .tint(.accentColor)
            }
            VStack(alignment: .leading, spacing: 14) {
                SchemeHeader(scheme: scheme,
                             result: result,
                             isLatest: scheme.dir == lastScoredScheme,
                             running: running,
                             anyRunning: model.evalRunning != nil) {
                    model.runEvaluation(scheme: scheme.dir)
                }
                Divider()
                if let result {
                    ScoreBlock(result: result, leaderCount: leaderCount)
                    Divider()
                    ScoreBar(result: result)
                    Divider()
                    DetailsLine(result: result,
                                exported: model.evalExported[scheme.dir],
                                exporting: model.evalExporting == scheme.dir,
                                busy: model.evalRunning != nil || model.evalExporting != nil) {
                        exportMisses(scheme: scheme, result: result)
                    }
                } else if running {
                    Text("正在逐句解码整句，请稍候。")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                } else {
                    HStack(spacing: 10) {
                        Image(systemName: "gauge.with.dots.needle.bottom.50percent")
                            .font(.title2)
                            .foregroundStyle(.tertiary)
                        Text("尚未测评——得分后这里显示首选率与逐句统计。")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .opacity(running ? 0.55 : 1)
        }
    }

    /// NSSavePanel for one scheme's 错句, then the engine writes the file (the
    /// rows come from the run that produced this card's score). The suggested
    /// name carries the scheme and the day, so exports of two schemes or two
    /// days sit side by side in Downloads instead of overwriting each other.
    private func exportMisses(scheme: EvalScheme, result: EvalResult) {
        let panel = NSSavePanel()
        panel.title = "导出错句"
        panel.message = "\(displayName(scheme))：\(result.misses) 句首选非正确。导出的 TSV 四列：原句、编码串、实际首选、正确候选实际排位（0 = 不在候选内）。"
        panel.prompt = "导出"
        panel.nameFieldStringValue = "错句-\(scheme.dir)-\(Self.day()).tsv"
        panel.allowedContentTypes = [UTType(filenameExtension: "tsv") ?? .plainText]
        if let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first {
            panel.directoryURL = downloads
        }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        model.exportEvalMisses(scheme: scheme.dir, to: url)
    }

    /// Today as `2026-12-07`, for file names.
    private static func day() -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        return formatter.string(from: Date())
    }

    /// How many schemes share the top 首选率; 1 means the leader is unique
    /// and its number is drawn in the accent colour.
    private var leaderCount: Int {
        let scores = scoredResults.map(\.top1Percent)
        guard let best = scores.max() else { return 0 }
        return scores.filter { $0 == best }.count
    }

    /// The card title: the engine's name when it has one, else the folder.
    private func displayName(_ scheme: EvalScheme) -> String {
        scheme.name.isEmpty ? scheme.dir : scheme.name
    }

    private func schemeName(for result: EvalResult) -> String {
        if !result.name.isEmpty { return result.name }
        if let scheme = model.evalStatus?.schemes.first(where: { $0.dir == result.scheme }) {
            return displayName(scheme)
        }
        return result.scheme
    }
}

// MARK: - 整句测评 building blocks

/// The 测评环境 card: the three facts that make a score comparable, then the
/// exact files a run would open.
private struct EnvCard: View {
    let status: EvalStatus?

    private var corpusPath: String? { status?.corpus }
    private var modelPath: String? { status?.model }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Grid(alignment: .leading, horizontalSpacing: 28, verticalSpacing: 12) {
                GridRow {
                    EnvValue(text: status?.corpusLines.map { $0.formatted() } ?? "—",
                             tint: corpusPath == nil ? .orange : .primary)
                    EnvValue(text: modelPath.map { ($0 as NSString).lastPathComponent } ?? "未找到",
                             tint: modelPath == nil ? .orange : .primary)
                    EnvValue(text: "不参与", tint: .green)
                }
                GridRow {
                    EnvCaption(text: "语料句数", path: corpusPath, missing: "未找到语料文件")
                    EnvCaption(text: "n-gram 模型", path: modelPath, missing: "整句解码不可用")
                    EnvCaption(text: "用户模型")
                }
            }
        }
    }
}

private struct EnvValue: View {
    let text: String
    let tint: Color

    var body: some View {
        Text(text)
            .font(.title3.weight(.semibold))
            .monospacedDigit()
            .foregroundStyle(tint)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(text)
    }
}

private struct EnvCaption: View {
    let text: String
    var path: String? = nil
    var missing: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(text)
                .font(.caption)
                .foregroundStyle(.secondary)
            if let path {
                FileLink(path: path)
            } else if let missing {
                Text(missing)
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
        }
    }
}

/// Opens the file in Finder. Paths stay out of the layout; the file name and
/// one click are enough to locate them.
private struct FileLink: View {
    let path: String
    @State private var hovering = false

    private var name: String { (path as NSString).lastPathComponent }

    var body: some View {
        Button {
            // The engine reports the bundled corpus through a `.../MacOS/../`
            // path; Finder would open the unnormalised folder unless the URL
            // is standardised first.
            let url = URL(fileURLWithPath: path).standardizedFileURL
            NSWorkspace.shared.selectFile(url.path, inFileViewerRootedAtPath: "")
        } label: {
            HStack(spacing: 3) {
                Image(systemName: "doc")
                    .font(.system(size: 9))
                Text(name)
                    .font(.caption)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .foregroundStyle(hovering ? Color.accentColor : Color.secondary)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(path)
        .onHover { hovering = $0 }
    }
}

/// Card header: kind, name, why the number is comparable — and the one
/// action for this scheme.
private struct SchemeHeader: View {
    let scheme: EvalScheme
    let result: EvalResult?
    let isLatest: Bool
    let running: Bool
    /// Any scheme's run in flight; the model scores one at a time, so a
    /// second click would only be queued behind the first.
    let anyRunning: Bool
    let onRun: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Chip(text: scheme.kindLabel, color: EvalColors.kind(scheme.codeType))
            Text(scheme.name.isEmpty ? scheme.dir : scheme.name)
                .font(.title3.weight(.semibold))
                .lineLimit(1)
            if result != nil && isLatest && !running {
                Chip(text: "最新", color: .accentColor)
            }
            Spacer(minLength: 8)
            Text("不含用户模型")
                .font(.caption)
                .foregroundStyle(.tertiary)
            Button(running ? "测评中" : (result == nil ? "测评" : "重新测评"), action: onRun)
                .disabled(anyRunning)
        }
    }
}

private struct Chip: View {
    let text: String
    let color: Color

    var body: some View {
        Text(text)
            .font(.caption2.weight(.medium))
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(Capsule(style: .continuous).fill(color.opacity(0.14)))
            .overlay(Capsule(style: .continuous).strokeBorder(color.opacity(0.28), lineWidth: 1))
    }
}

enum EvalColors {
    static func kind(_ codeType: Int) -> Color {
        switch codeType {
        case 0: return .blue
        case 1: return .purple
        case 3: return .pink
        default: return .brown
        }
    }

    static func score(_ percent: Double) -> Color {
        percent < 90 ? .orange : .primary
    }
}

/// The hero number and the three supporting figures, on one aligned grid.
private struct ScoreBlock: View {
    let result: EvalResult
    let leaderCount: Int

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 30, verticalSpacing: 3) {
            GridRow {
                Text(String(format: "%.2f%%", result.top1Percent))
                    .font(.system(size: 30, weight: .bold, design: .default))
                    .monospacedDigit()
                    .foregroundStyle(result.top1Percent >= 99.5 && leaderCount == 1
                                     ? Color.accentColor
                                     : EvalColors.score(result.top1Percent))
                    // Five columns share one row; a flexible hero number is the
                    // first thing the grid compresses, and it must never ellipsize.
                    .fixedSize()
                    .gridColumnAlignment(.leading)
                HeroMetric(value: String(format: "%.2f", result.top5Percent), unit: "%", label: "前五")
                HeroMetric(value: String(format: "%.2f", result.topAnyPercent), unit: "%", label: "进候选")
                HeroMetric(value: String(format: "%.2f", result.meanKeysPerChar), unit: "键/字", label: "平均码长")
                HeroMetric(value: result.meanEquivPerKey.map { String(format: "%.3f", $0) } ?? "—",
                           unit: "",
                           label: "键均当量")
                    .help("按 data/equivalence.txt 的键对速度当量统计：可编码句子的连续按键中，相邻键对当量的平均值，无单位。一句之内跨词照算，句与句之间不成键对；没有可计价的键对时显示「—」。")
            }
            GridRow {
                Text("首选率")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Color.clear.frame(height: 0)
                Color.clear.frame(height: 0)
                Color.clear.frame(height: 0)
                Color.clear.frame(height: 0)
            }
        }
    }
}

private struct HeroMetric: View {
    let value: String
    let unit: String
    let label: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .lastTextBaseline, spacing: 3) {
                Text(value)
                    .font(.title3.weight(.semibold))
                    .monospacedDigit()
                Text(unit)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Text(label)
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}

/// 首选 / 前五 / 进候选 on one shared 0–100 % track: the three segments nest
/// by definition, so one bar shows all three relations at once.
private struct ScoreBar: View {
    let result: EvalResult

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule(style: .continuous)
                        .fill(Color.secondary.opacity(0.15))
                    Capsule(style: .continuous)
                        .fill(Color.accentColor.opacity(0.25))
                        .frame(width: barWidth(result.topAnyPercent, proxy.size.width))
                    Capsule(style: .continuous)
                        .fill(Color.accentColor.opacity(0.45))
                        .frame(width: barWidth(result.top5Percent, proxy.size.width))
                    Capsule(style: .continuous)
                        .fill(Color.accentColor)
                        .frame(width: barWidth(result.top1Percent, proxy.size.width))
                }
            }
            .frame(height: 8)
            HStack(spacing: 16) {
                Legend(color: Color.accentColor, text: "首选")
                Legend(color: Color.accentColor.opacity(0.45), text: "前五")
                Legend(color: Color.accentColor.opacity(0.25), text: "进候选")
            }
            .font(.caption2)
            .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .help("首选 \(String(format: "%.2f", result.top1Percent))% · 前五 \(String(format: "%.2f", result.top5Percent))% · 进候选 \(String(format: "%.2f", result.topAnyPercent))%")
    }

    private func barWidth(_ percent: Double, _ track: CGFloat) -> CGFloat {
        max(0, min(1, percent / 100)) * track
    }

    private struct Legend: View {
        let color: Color
        let text: String

        var body: some View {
            HStack(spacing: 5) {
                RoundedRectangle(cornerRadius: 2, style: .continuous)
                    .fill(color)
                    .frame(width: 8, height: 8)
                Text(text)
            }
        }
    }
}

/// 句数 / 失败句 / 错句, with the unencodable sentences behind a disclosure and
/// the 错句 export on its own line, where the row count it writes is visible.
private struct DetailsLine: View {
    let result: EvalResult
    /// The file written for this scheme, if the page wrote one.
    var exported: EvalExport?
    /// This scheme's export is in flight (it may have to score the corpus).
    var exporting = false
    /// A run or an export is in flight; a second one would only queue behind it.
    var busy = false
    var onExport: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                MetricRun(title: "句子", value: Self.grouped(result.total))
                Text("·").foregroundStyle(.tertiary)
                if result.unencodable > 0 {
                    MetricRun(title: "无法编码", value: Self.grouped(result.unencodable), tint: .orange)
                } else {
                    Label("全部句子可编码", systemImage: "checkmark.circle.fill")
                        .font(.callout)
                        .foregroundStyle(.green)
                }
            }
            if result.unencodable > 0 {
                DisclosureGroup {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 4) {
                            ForEach(Array(result.unencodableExamples.enumerated()), id: \.offset) { index, example in
                                Text("\(index + 1). \(example)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                        .padding(.top, 6)
                    }
                    .frame(maxHeight: 110)
                    .textSelection(.enabled)
                } label: {
                    Text("查看无法编码的句子（示例 \(result.unencodableExamples.count) 句）")
                        .font(.callout)
                }
            }
            HStack(spacing: 8) {
                MetricRun(title: "错句", value: Self.grouped(result.misses),
                          tint: result.misses > 0 ? .orange : .green)
                    .help("首选不是原句的句子数。无法编码的句子没有编码串，不计算在内。")
                if let exported {
                    Text("已导出").font(.caption).foregroundStyle(.tertiary)
                    FileLink(path: exported.path)
                }
                Spacer(minLength: 8)
                Button(exporting ? "导出中…" : "导出错句…", action: onExport)
                    .disabled(result.misses == 0 || busy)
                    .help("导出 TSV：原句、编码串、实际首选、正确候选实际排位")
            }
        }
    }

    private static func grouped(_ value: Int) -> String {
        value.formatted()
    }

    private struct MetricRun: View {
        let title: String
        let value: String
        var tint: Color = .primary

        var body: some View {
            HStack(spacing: 4) {
                Text(title)
                    .foregroundStyle(.secondary)
                Text(value)
                    .monospacedDigit()
                    .foregroundStyle(tint)
            }
            .font(.callout)
        }
    }
}

/// One leaderboard row: 0–100 % track, the leader solid and labelled inside.
private struct CompareRow: View {
    let result: EvalResult
    let name: String
    let leader: Bool
    let leaderCount: Int

    var body: some View {
        HStack(spacing: 12) {
            Text(name)
                .font(.callout)
                .lineLimit(1)
                .frame(width: 120, alignment: .leading)
            GeometryReader { proxy in
                let width = max(0, min(1, result.top1Percent / 100)) * proxy.size.width
                ZStack(alignment: .leading) {
                    Capsule(style: .continuous)
                        .fill(Color.secondary.opacity(0.12))
                    Capsule(style: .continuous)
                        .fill(leader && leaderCount == 1
                              ? Color.accentColor
                              : Color.accentColor.opacity(0.35))
                        .frame(width: width)
                }
            }
            .frame(height: 8)
            Text(String(format: "%.2f%%", result.top1Percent))
                .font(.callout.weight(leader && leaderCount == 1 ? .semibold : .regular))
                .monospacedDigit()
                .foregroundStyle(leader && leaderCount == 1 ? Color.accentColor : .secondary)
                .frame(width: 72, alignment: .trailing)
        }
    }
}

/// A run that could not score: colour says it before the text is read.
private struct ErrorBanner: View {
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "exclamationmark.octagon.fill")
                .foregroundStyle(.red)
            VStack(alignment: .leading, spacing: 4) {
                Text("测评失败")
                    .font(.callout.weight(.semibold))
                Text(text)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
    }
}

/// The scoring method, one line by default.
private struct MethodNote: View {
    @Binding var expanded: Bool

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            Text("全拼取连写拼音，形码整句取该表首选简码的逐字最长匹配；随后整句解码并对照期望句子。无法编码的句子计入失败并单独列出，不会被静默跳过。")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.top, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            Label("评分方法", systemImage: "info.circle")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }
}


private struct AboutView: View {
    private var version: String {
        Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0"
    }

    var body: some View {
        VStack(spacing: 0) {
            SectionHeading(title: "关于")
            VStack(spacing: 10) {
                Image(nsImage: NSApp.applicationIconImage)
                    .resizable()
                    .frame(width: 96, height: 96)
                Text("嗨输入法")
                    .font(.title2)
                    .fontWeight(.semibold)
                Text("版本 \(version)")
                    .foregroundStyle(.secondary)
                Text("Rust 引擎")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
