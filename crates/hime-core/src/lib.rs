//! Hime input engine core ("Fat Core, Thin Shell", AGENTS.md §1).
//!
//! All typing state and candidate retrieval logic live in this crate. Platform
//! shells forward key codes to [`Session::process_key`] and render the
//! returned [`EngineResponse`] verbatim; they never keep typing state of
//! their own.
//!
//! Retrieval is a pipeline with three roles, so a pinyin source can be added
//! beside the 形码 table without touching the state machine:
//!
//! - [`Processor`] reads a key plus the current composition and decides what
//!   the key means ([`Action`]): append to the encoding, delete, select,
//!   abandon, do nothing, or pass the key to the host.
//! - [`Translator`] turns an encoding into candidates. [`TableTranslator`]
//!   covers the TSV lexicon; a `PinyinTranslator` is the planned second source.
//! - [`Filter`] post-processes the merged candidates: [`DedupFilter`] today,
//!   ranking, script conversion or emoji injection later.
//!
//! [`Pipeline`] wires the configured translators and filters together and is
//! the only thing `Session` consults about candidates.

pub mod cache_lm;
pub mod config;
pub mod delta4;
pub mod dictionary;
pub mod diff;
pub mod eval;
pub(crate) mod equiv;
pub mod filter;
pub mod hdict;
pub mod models;
pub mod ngram;
pub mod paths;
pub mod pinyin;
pub mod pipeline;
pub mod practice;
pub mod processor;
pub mod punct;
pub mod reverse;
pub mod scheme;
pub mod sentence;
pub mod session;
pub mod shuangpin;
pub mod spacing;
pub mod switchless;
pub mod translator;
pub mod types;
pub mod typing;
pub mod user_lexicon;
pub mod user_ngram;
pub mod word_lm;

pub use config::{
    AuxPosition, CodeType, Config, FuzzyPinyin, InjectPrioritize, ShuangpinMode,
    MAX_CODE_LEN_LIMIT, PAGE_SIZE_MAX,
};
pub use dictionary::{Dictionary, TableFormat};
pub use diff::{annotate_candidate_diffs, sentence_diff};
pub use eval::{
    load_corpus, misses_tsv, parse_corpus, CorpusEntry, CorpusError, EvalError, EvalReport,
    Evaluator, SentenceResult, EVAL_CANDIDATES, MISS_TSV_HEADER,
};
pub use filter::{DedupFilter, Filter, LimitFilter};
pub use hdict::HDict;
pub use ngram::NgramModel;
pub use word_lm::WordNgramModel;
pub use paths::{
    articles_dir, bundled_dir_override, config_dir, config_dir_override, delta4_path,
    ensure_articles_dir, ensure_config_layout, ensure_shuangpin_dir, ensure_statistics_dir,
    ensure_switchless_dir, ensure_user_lexicon_dir, ensure_user_ngram_dir, model_path, model_v2_path, practice_path,
    quanpin_pins_path, schemes_dir, set_bundled_dir_override, set_config_dir_override,
    shuangpin_dir, shuangpin_english_user_path, shuangpin_pins_path, statistics_dir,
    switchless_dir, switchless_settings_path, typing_stats_path, user_lexicon_dir,
    user_lexicon_path, user_ngram_dir, user_ngram_path, word_lm_path, DELTA4_FILE_NAME,
    MODEL_FILE_NAME, MODEL_V2_FILE_NAME, SWITCHLESS_SETTINGS_FILE_NAME, USER_LEXICON_FILE_NAME,
    WORD_LM_FILE_NAME,
};
pub use practice::{
    Article, BookItem, Criteria, CriteriaAction, LoadOptions, PracticeHost, PracticeStore, Record,
    SessionInfo, Snapshot, Status, Today,
};
pub use pipeline::Pipeline;
pub use pinyin::{
    DoublePinyin, DoublePinyinTranslator, PinyinLexicon, PinyinMatch, PinyinTranslator,
};
pub use reverse::ReverseLookup;
pub use processor::{Action, Processor};
pub use scheme::{load_scheme, scan_schemes, SchemeError, SchemeInfo, SchemeMetadata};
pub use session::Session;
pub use shuangpin::{PrefixTable, SharedShuangpinTables};
pub use switchless::{
    add_memory_entry, load_memory_entries, remove_memory_entry, ByokHttpRequest, ByokPreset,
    ByokProtocol, CategoryPalette, ForceAiKey, LanguageSpec, PreviewSegment, RouteDecision,
    RoutingMode, SegmentKind, SwitchlessActionKind, SwitchlessApplyOutcome,
    SwitchlessInspectResult, SwitchlessPrepareOutcome, SwitchlessPreview, SwitchlessRevertOutcome,
    SwitchlessSettings, SwitchlessSyllableSlot, SwitchlessToneBucket, TranslateTargetSpec,
    TriggerKey, BYOK_PRESETS, EMOJI_CATEGORIES, PUNCTUATION_CATEGORIES, SUPPORTED_LANGUAGES,
    TRANSLATE_TARGETS,
};
pub use translator::{TableTranslator, Translator};
pub use typing::{
    CharTotals, Counters, Date, DayChars, Finger, FingerShare, FirstChoiceStats, KeyboardStats,
    RunMeter, SpeedStats, TypingStats, TypingStatsInfo, HEATMAP_DAYS, KEY_GAP_CAP, RUN_IDLE_GAP,
    RUN_MIN_CHARS,
};
pub use types::{Candidate, DiffKind, DiffSpan, EngineResponse};
pub use user_lexicon::{
    CommitUndoToken, RecordIntent, UserLexicon, UserLexiconAction, UserLexiconEdit,
    UserLexiconEntryView, UserLexiconHit, UserLexiconInfo, UserLexiconOrigin, UserLexiconQuery,
    UserLexiconQueryResult, UserWordBoost,
};
pub use user_ngram::{
    UserNgram, UserNgramAction, UserNgramEdit, UserNgramEntry, UserNgramInfo, UserNgramQuery,
    UserNgramQueryResult, UserNgramScope,
};

// Virtual key codes (SPEC §2.1). Printable keys use their ASCII code:
// letters are 97..=122, digits are 49..=57.
pub const KEY_BACKSPACE: u32 = 8;
pub const KEY_TAB: u32 = 9;
pub const KEY_ENTER: u32 = 13;
pub const KEY_ESCAPE: u32 = 27;
pub const KEY_SPACE: u32 = 32;

/// Key modifier bitflags accepted by `Session::process_key_with_modifiers` and
/// `hime_process_key(..., modifiers)`.
pub const MOD_SHIFT: u32 = 1 << 0;
pub const MOD_CTRL: u32 = 1 << 1;
pub const MOD_ALT: u32 = 1 << 2;
pub const MOD_SUPER: u32 = 1 << 3;

/// Arrow keys (SPEC §2.1/§3). They sit above the ASCII range so they can
/// never collide with a printable key the shell forwards unchanged. While a
/// candidate stands, the axis matching the candidate-window orientation moves
/// the focus; the other axis is swallowed.
pub const KEY_ARROW_LEFT: u32 = 0x2190;
pub const KEY_ARROW_UP: u32 = 0x2191;
pub const KEY_ARROW_RIGHT: u32 = 0x2192;
pub const KEY_ARROW_DOWN: u32 = 0x2193;

/// Undo the most recent preedit code deletion (Backspace) within the current
/// composition stretch (e.g., mobile Backspace right-swipe). Sits above ASCII
/// so it never collides with printable keys.
pub const KEY_UNDO_DELETE: u32 = 0x21B6;

/// Candidate paging keys (`SPEC` §3): `-` turns to the previous page,
/// `=` to the next. They carry their own ASCII code (the shell forwards
/// printable keys unchanged) and only take effect while a candidate is shown.
pub const KEY_PAGE_UP: u32 = 45; // b'-'
pub const KEY_PAGE_DOWN: u32 = 61; // b'='

/// Default maximum length of a Xingma encoding (`Config::default`).
pub const MAX_CODE_LEN: usize = 4;

/// Default candidates per page (`Config::default`); the user may set a
/// different page size through [`Config`].
pub const MAX_CANDIDATES: usize = 5;

/// Candidates each translator is asked for, before filters run.
///
/// Deliberately larger than [`MAX_CANDIDATES`]: filters drop entries (see
/// [`DedupFilter`]) and add others, so retrieving exactly one page would let
/// the dropped entries shrink the page instead of being replaced by the next
/// matches.
pub const FETCH_CANDIDATES: usize = 32;
