//! Session state machine (SPEC §3).
//!
//! `Session` is the only owner of typing state. It keeps the encoding and the
//! rendered candidate list, asks [`Processor`] what a key means and applies
//! the answer, and asks [`Pipeline`] for candidates whenever the encoding
//! changes. Nothing here knows where candidates come from, so adding a pinyin
//! source or a converter touches the pipeline and not this file.

use std::mem;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::{CodeType, Config};
use crate::delta4::Delta4;
use crate::dictionary::Dictionary;
use crate::diff::annotate_candidate_diffs;
use crate::pinyin::{DoublePinyin, PinyinLexicon, MAX_QUERY_LEN as PINYIN_MAX_QUERY_LEN};
use crate::pipeline::Pipeline;
use crate::processor::{Action, Processor, ReverseState};
use crate::punct::{self, QuotePair};
use crate::reverse::ReverseLookup;
use crate::sentence::auto_commit::SentenceAutoCommit;
use crate::sentence::SentenceEngine;
use crate::shuangpin::{
    apply_shorthand, pick_smart_semicolon, rotate_segmentation, special as sp_special, CandSource,
    ConfirmedSegment, HybridEngine, ShuangpinAssets, ShuangpinComposer,
};
use crate::spacing;
use crate::switchless::{
    add_memory_entry, build_convert_request, build_explain_request, build_inspect_candidates,
    build_inspect_syllables, build_polish_request, build_sentence_inspect_slots,
    build_shuangpin_inspect_slots, build_translate_request, build_xingma_inspect_slots,
    char_picker_empty_hint, char_picker_title, clamp_context, evaluate_preview,
    extract_and_clean_response, extract_explain_response, extract_polish_options,
    extract_reply_options, extract_trailing_clause, load_memory_entries, mask_text,
    remove_memory_entry, scheme_label, split_boundary_whitespace, unmask_text, ConvertRequestInput,
    EvaluatedDraft, ExplainRequestInput, PendingByokTask, PendingPolishSelection,
    PolishRequestInput, RouteDecision, RoutingMode, SwitchlessActionKind, SwitchlessApplyOutcome,
    SwitchlessInspectResult, SwitchlessPrepareOutcome, SwitchlessPreview, SwitchlessRevertOutcome,
    SwitchlessSessionState, SwitchlessSettings, TokenDecodeResult, TranslateRequestInput,
};
use crate::types::{Candidate, EngineResponse};
use crate::typing::{RunMeter, TypingStats};
use crate::user_lexicon::{
    self, CommitUndoToken, RecordIntent, UserLexicon, UNDO_WINDOW_SECS,
};
use crate::user_ngram::UserNgram;
use crate::{
    KEY_ARROW_DOWN, KEY_ARROW_LEFT, KEY_ARROW_RIGHT, KEY_ARROW_UP, KEY_BACKSPACE, KEY_ENTER,
    KEY_ESCAPE, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_SPACE, KEY_TAB, KEY_UNDO_DELETE, MOD_ALT, MOD_CTRL,
    MOD_SHIFT, MOD_SUPER,
};

/// Marker that opens 反查 (SPEC §8.3). The session keeps it out of the
/// encoding itself: `input_buffer` only ever holds the pinyin query, so the
/// translator, paging and digits work on it unchanged.
const REVERSE_PREFIX: char = '`';

/// Characters of committed text the session keeps as the left context. Both
/// consumers read only this many: the trigram model's [`context_tail`] and the
/// 形码整句 decoder's history seeding. A longer tail was measured and carries no
/// signal (the 4-gram `boundary` term is a wash end-to-end), so the window
/// stays at what the models actually read.
const CONTEXT_CHARS: usize = 2;

/// 形码整句 auto-commit state plus the engine it re-decodes with. Present only
/// for a [`Session::sentence`] session; the auto-commit itself is inert unless
/// `Config::auto_commit` is on (SPEC §7.6).
#[derive(Debug)]
struct SentenceComposer {
    engine: Arc<SentenceEngine>,
    auto_commit: SentenceAutoCommit,
}

/// Maximum Backspace snapshots retained for [`KEY_UNDO_DELETE`].
const MAX_PREEDIT_UNDO: usize = 64;

/// Snapshot of in-flight composition state captured immediately before a
/// Backspace deletion so [`KEY_UNDO_DELETE`] (e.g. mobile Backspace right-swipe)
/// can restore codes, reverse-lookup state, or unconfirmed Shuangpin segments
/// bit-for-bit without keeping any typing state in platform shells.
#[derive(Debug, Clone)]
struct PreeditSnapshot {
    input_buffer: String,
    reversing: bool,
    pending_punct: Option<u8>,
    sp_confirmed: Vec<ConfirmedSegment>,
    sp_cursor_pos: usize,
    sp_quick_symbol_pending: bool,
}

/// Which way a paging key turns the candidate list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageDirection {
    Previous,
    Next,
}

/// One typing session. All typing state lives here; shells just render the
/// [`EngineResponse`] they get back.
#[derive(Debug)]
pub struct Session {
    /// The lexicon behind a table pipeline; `None` for a
    /// [`Session::with_pipeline`] session, whose pipeline cannot be rebuilt.
    dict: Option<Arc<Dictionary>>,
    config: Config,
    pipeline: Pipeline,
    input_buffer: String,
    /// Every candidate for the encoding after the pipeline's filters: wider
    /// than one page, so paging has somewhere to go.
    window: Vec<Candidate>,
    /// Zero-based index into the pages of `window`; resets to 0 whenever the
    /// encoding changes. `candidates` is the page this selects.
    page: usize,
    /// The page `page` selects: the list the shell numbers 1.. and the one
    /// `Processor` validates digits and the paging keys against.
    candidates: Vec<Candidate>,
    /// Zero-based focused candidate within `candidates`; Space commits it.
    /// Resets to the first entry whenever the encoding or page changes, and
    /// stays clamped to the rendered page.
    focus: usize,
    /// Quote pairing for 中文标点; deliberately survives [`Session::clear`]
    /// so a quote opened before a commit still closes after it.
    quotes: QuotePair,
    /// The character immediately before the host's caret as last observed by
    /// the session — the shared state read by `english_punct_after_alnum`
    /// (SPEC §3.1) and `auto_space`. Updated on commits, released printable
    /// keys, and optional host context probes (`set_context_char`); cleared by
    /// non-printable passthrough keys (Enter, Backspace, arrows). Survives
    /// [`Session::clear`]: a committed `12` or `我` still arms the next key.
    last_char: Option<char>,
    /// The punctuation key [`Config::english_punct_after_alnum`] is staging
    /// as inline Marked Text, awaiting either a second press (correction to
    /// 中文标点), Backspace (discard) or any other key (flush ASCII) (SPEC §3.1).
    pending_punct: Option<u8>,
    /// 形码整句 probabilistic/empty-code auto-commit state; `None` for every
    /// non-sentence session, which keeps the sentence path fully gated.
    sentence: Option<SentenceComposer>,
    /// 反查 source (SPEC §8.3): present exactly when the scheme has an
    /// encoding worth looking up, i.e. 形码 or 形码整句. A 全拼 session never
    /// has one, so `` ` `` keeps its punctuation meaning there.
    reverse: Option<Arc<ReverseLookup>>,
    /// Whether 反查 is open. Held here rather than as a `` ` `` inside
    /// `input_buffer`, so the query alone reaches the pipeline and the
    /// encoding grows exactly like a 全拼 one.
    reversing: bool,
    /// 双拼 spelling map of a 双拼 session (SPEC §8.5). The pipeline converts
    /// codes for retrieval; the session keeps the map so the composition can
    /// show the converted full pinyin when [`Config::shuangpin_preedit_pinyin`]
    /// asks for it.
    shuangpin: Option<DoublePinyin>,
    /// Moran-style composer (`Some` for `CodeType::Quanpin` and `CodeType::Shuangpin`).
    sp_composer: Option<ShuangpinComposer>,
    /// The learned per-user n-gram model, when the scheme declares
    /// `user_ngram = true` (SPEC §7.7). Committed text is recorded here and
    /// the sources behind the pipeline blend it into their score.
    user_ngram: Option<Arc<UserNgram>>,
    /// Dynamic word-level user lexicon (Hime-BMR), enabled alongside
    /// `user_ngram = true` for Quanpin and Shuangpin schemes.
    user_lexicon: Option<Arc<UserLexicon>>,
    /// Pending short-window undo state for the most recently recorded user
    /// lexicon commit: `(token, consecutive_idle_backspaces)`.
    last_lex_undo: Option<(CommitUndoToken, usize)>,
    /// Session-local character cache (plan Phase 2 item 3, [`crate::cache_lm`]):
    /// the characters this session has already produced, used as a cheap
    /// recurrence prior for the next sentence. Plain memory, never persisted;
    /// `None` for non-pinyin sessions and for a session whose pipeline was
    /// built without one.
    cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
    /// The previous keystroke's beam for 全拼/双拼 whole-sentence decoding
    /// (plan Phase 2 item 1, the incremental lattice). Appending a letter
    /// continues this DP instead of re-running every earlier position; the
    /// result is bit-identical to a fresh decode (`decoder::Frontier`). Only
    /// pinyin sessions have a slot, and [`Self::clear`] empties it so a new
    /// composition never continues an abandoned one.
    frontier: Option<Arc<std::sync::Mutex<Vec<crate::pinyin::decoder::Frontier>>>>,
    /// The tail (at most two characters) of what this session committed, used
    /// as model history for ranking and as the learning chain's seed. A new
    /// session starts empty (BOS), so one session's end never chains into the
    /// next session's beginning.
    commit_context: String,
    /// Where the typing statistics collect (SPEC §9); `None` for a session
    /// created without them (tests, tools).
    stats: Option<Arc<TypingStats>>,
    /// Timing and character counters of the stretch being typed right now,
    /// folded into [`Self::stats`] when it ends.
    run: RunMeter,
    /// Whether the commit this response carries took the first candidate;
    /// `None` while the response commits no candidate (raw text, punctuation).
    /// Set by the selection paths just before they build the response.
    pending_choice: Option<bool>,
    /// LIFO stack of pre-Backspace composition snapshots for [`KEY_UNDO_DELETE`].
    /// Cleared whenever any non-Backspace, non-Undo key is processed.
    preedit_undo_stack: Vec<PreeditSnapshot>,
    /// Shared Switchless / BYOK configuration (Route B: ASCII pass-through +
    /// live local preview + smart Local/BYOK in-place conversion).
    switchless_settings: Arc<SwitchlessSettings>,
    /// Per-session Switchless state (Shadow Buffer, live preview cache, revert
    /// snapshot, pending remote BYOK task).
    switchless: SwitchlessSessionState,
    /// Optional shared English word table (`english.hdict`) for Switchless
    /// mixed-language detection across 形码 / 形码整句 / 全拼 schemes.
    switchless_english: Option<Arc<crate::shuangpin::PrefixTable>>,
    /// Optional shared tone/script tables (`pinyinhint`, `s2t`, `t2s`) for
    /// Switchless Action Hub (`拼音选字` + `简繁字体`) across all schemes.
    switchless_shared: Option<Arc<crate::shuangpin::SharedTables>>,
    /// Optional shared `PinyinLexicon` for Switchless Action Hub syllable &
    /// candidate lookup across all schemes.
    switchless_pinyin: Option<Arc<PinyinLexicon>>,
}

impl Session {
    /// Session over a lexicon with the default configuration, using the default
    /// pipeline (table lookup, then de-duplicate, then cut the page).
    pub fn new(dict: Arc<Dictionary>) -> Self {
        Self::with_config(dict, Config::default())
    }

    /// Session over a lexicon with a user configuration (see
    /// [`Config`]). Values outside the supported range are clamped.
    pub fn with_config(dict: Arc<Dictionary>, config: Config) -> Self {
        let config = config.sanitized();
        let pipeline = Pipeline::table(Arc::clone(&dict));
        Self {
            dict: Some(dict),
            config,
            pipeline,
            input_buffer: String::new(),
            window: Vec::new(),
            page: 0,
            candidates: Vec::new(),
            focus: 0,
            quotes: QuotePair::default(),
            last_char: None,
            pending_punct: None,
            sentence: None,
            reverse: None,
            reversing: false,
            shuangpin: None,
            sp_composer: None,
            user_ngram: None,
            user_lexicon: None,
            last_lex_undo: None,
            cache_lm: None,
            frontier: None,
            commit_context: String::new(),
            stats: None,
            run: RunMeter::new(Instant::now()),
            pending_choice: None,
            preedit_undo_stack: Vec::new(),
            switchless_settings: Arc::new(SwitchlessSettings::default()),
            switchless: SwitchlessSessionState::default(),
            switchless_english: None,
            switchless_shared: None,
            switchless_pinyin: None,
        }
    }

    /// Session over a custom pipeline, for a shell or test that wants to pick
    /// the candidate sources and post-processing itself.
    pub fn with_pipeline(pipeline: Pipeline) -> Self {
        Self {
            dict: None,
            config: Config::default(),
            pipeline,
            input_buffer: String::new(),
            window: Vec::new(),
            page: 0,
            candidates: Vec::new(),
            focus: 0,
            quotes: QuotePair::default(),
            last_char: None,
            pending_punct: None,
            sentence: None,
            reverse: None,
            reversing: false,
            shuangpin: None,
            sp_composer: None,
            user_ngram: None,
            user_lexicon: None,
            last_lex_undo: None,
            cache_lm: None,
            frontier: None,
            commit_context: String::new(),
            stats: None,
            run: RunMeter::new(Instant::now()),
            pending_choice: None,
            preedit_undo_stack: Vec::new(),
            switchless_settings: Arc::new(SwitchlessSettings::default()),
            switchless: SwitchlessSessionState::default(),
            switchless_english: None,
            switchless_shared: None,
            switchless_pinyin: None,
        }
    }

    /// Session for 形码整句: encodings decode to whole sentences through
    /// `engine` instead of being looked up as words. This switches the key
    /// model to sentence mode — a code runs to the decoder's length limit and
    /// never overflow-commits — by forcing
    /// [`Config::code_type`] to [`CodeType::XingmaSentence`]; every other
    /// knob (page size, punctuation) comes from `config`. Paging, digit
    /// select and Space then list and commit the sentences exactly like table
    /// candidates.
    pub fn sentence(engine: Arc<SentenceEngine>, config: Config) -> Self {
        let config = Config {
            code_type: CodeType::XingmaSentence,
            ..config
        }
        .sanitized();
        // The session-local character cache (plan Phase 2 item 3) shares one
        // slot with the sentence translator, so a sentence typed after an
        // earlier one mentioning the same characters re-ranks toward them. The
        // slot is in-memory only and never persisted (SPEC §7.7).
        let cache = Arc::new(std::sync::Mutex::new(crate::cache_lm::CacheLm::new()));
        let pipeline = Pipeline::sentence_with_cache(Arc::clone(&engine), Some(Arc::clone(&cache)));
        let user_ngram = engine.user_ngram().cloned();
        Self {
            dict: None,
            config,
            pipeline,
            input_buffer: String::new(),
            window: Vec::new(),
            page: 0,
            candidates: Vec::new(),
            focus: 0,
            quotes: QuotePair::default(),
            last_char: None,
            pending_punct: None,
            sentence: Some(SentenceComposer {
                engine,
                auto_commit: SentenceAutoCommit::default(),
            }),
            reverse: None,
            reversing: false,
            shuangpin: None,
            sp_composer: None,
            user_ngram,
            user_lexicon: None,
            last_lex_undo: None,
            cache_lm: Some(cache),
            frontier: None,
            commit_context: String::new(),
            stats: None,
            run: RunMeter::new(Instant::now()),
            pending_choice: None,
            preedit_undo_stack: Vec::new(),
            switchless_settings: Arc::new(SwitchlessSettings::default()),
            switchless: SwitchlessSessionState::default(),
            switchless_english: None,
            switchless_shared: None,
            switchless_pinyin: None,
        }
    }

    /// Session for 全拼: encodings are full pinyin and candidates come from
    /// `lexicon`. The key model is the table one, with the longer pinyin code
    /// cap and no overflow commit (`Processor` reads `code_type`); paging,
    /// digits, Space and punctuation behave exactly as they do for 形码.
    ///
    /// This constructor serves table words (including 简拼) with empty Moran
    /// assets. Use [`Self::pinyin_with_assets`] or [`Self::pinyin_sentence_with_assets`]
    /// to supply the bundled/user Moran tables and pins.
    pub fn pinyin(lexicon: Arc<PinyinLexicon>, config: Config) -> Self {
        Self::pinyin_with_assets(lexicon, ShuangpinAssets::empty(), config)
    }

    /// 全拼 session with Moran data assets (aux codes, fixed quick codes,
    /// reverse tables, emoji, English, symbols, pins).
    pub fn pinyin_with_assets(
        lexicon: Arc<PinyinLexicon>,
        assets: ShuangpinAssets,
        config: Config,
    ) -> Self {
        let pipeline = Pipeline::pinyin(Arc::clone(&lexicon));
        let shared = Arc::clone(&assets.shared);
        let engine = HybridEngine::new_quanpin(
            Arc::clone(&lexicon),
            None,
            None,
            None,
            None,
            assets,
        );
        let mut session = Self::pinyin_with(pipeline, config);
        session.sp_composer = Some(ShuangpinComposer::new(engine));
        session.switchless_shared = Some(shared);
        session.switchless_pinyin = Some(lexicon);
        session
    }

    /// Session for 全拼 with whole-sentence decoding: a word the table does
    /// not contain still becomes a candidate when `model` scores the
    /// character chain well (`huangzhao` → 皇朝 / 黄照). The sentence
    /// candidates head the window; table words, 简拼 and prefix words follow.
    /// `user` is the learned n-gram model the scheme's `user_ngram` key
    /// enables; both it and the default model re-rank single characters.
    pub fn pinyin_sentence(
        lexicon: Arc<PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<UserNgram>>,
        config: Config,
    ) -> Self {
        Self::pinyin_sentence_with_assets(
            lexicon,
            model,
            user,
            None,
            ShuangpinAssets::empty(),
            config,
        )
    }

    /// 全拼 session with whole-sentence decoding, optional delta 4-gram, and
    /// full Moran data assets.
    pub fn pinyin_sentence_with_assets(
        lexicon: Arc<PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<UserNgram>>,
        delta4: Option<Arc<Delta4>>,
        assets: ShuangpinAssets,
        config: Config,
    ) -> Self {
        // The session-local character cache (plan Phase 2 item 3) exists by
        // default: it is plain memory, never persisted, and its bonus is zero
        // until the session commits something, so a fresh session ranks
        // exactly like the baseline. `HIME_CACHE_LM=none` disables the term
        // for A/B without touching the code path.
        let cache = Arc::new(std::sync::Mutex::new(crate::cache_lm::CacheLm::new()));
        let frontier = Arc::new(std::sync::Mutex::new(Vec::new()));
        let pipeline = Pipeline::pinyin_sentence_with_cache(
            Arc::clone(&lexicon),
            Arc::clone(&model),
            user.clone(),
            Some(Arc::clone(&cache)),
            Some(Arc::clone(&frontier)),
        );
        let shared = Arc::clone(&assets.shared);
        let engine = HybridEngine::new_quanpin(
            Arc::clone(&lexicon),
            Some(model),
            user.clone(),
            delta4,
            Some(Arc::clone(&cache)),
            assets,
        )
        .with_word_lm(crate::word_lm::shared());
        let mut session = Self::pinyin_with(pipeline, config);
        session.user_ngram = user;
        session.cache_lm = Some(cache);
        session.frontier = Some(frontier);
        session.sp_composer = Some(ShuangpinComposer::new(engine));
        session.switchless_shared = Some(shared);
        session.switchless_pinyin = Some(lexicon);
        session
    }

    fn pinyin_with(pipeline: Pipeline, config: Config) -> Self {
        Self::pinyin_family(CodeType::Quanpin, pipeline, config, None)
    }

    /// 双拼 session: `map` decodes the two-key codes into full pinyin and
    /// `lexicon` — the 全拼 table — serves words, inline aux codes, quick codes,
    /// and sentences (SPEC §8.5).
    pub fn shuangpin(map: DoublePinyin, lexicon: Arc<PinyinLexicon>, config: Config) -> Self {
        Self::shuangpin_with_assets(map, lexicon, ShuangpinAssets::empty(), config)
    }

    /// 双拼 session with Moran data assets (aux codes, fixed quick codes,
    /// reverse tables, emoji, English, symbols, pins).
    pub fn shuangpin_with_assets(
        map: DoublePinyin,
        lexicon: Arc<PinyinLexicon>,
        assets: ShuangpinAssets,
        config: Config,
    ) -> Self {
        let pipeline = Pipeline::shuangpin(map.clone(), Arc::clone(&lexicon));
        let shared = Arc::clone(&assets.shared);
        let engine = HybridEngine::new(map.clone(), Arc::clone(&lexicon), None, None, None, None, assets);
        let mut session = Self::pinyin_family(CodeType::Shuangpin, pipeline, config, Some(map));
        session.sp_composer = Some(ShuangpinComposer::new(engine));
        session.switchless_shared = Some(shared);
        session.switchless_pinyin = Some(lexicon);
        session
    }

    /// 双拼 session with whole-sentence decoding: the converted readings get
    /// the Moran hybrid/aux-filter lattice scored by `model`, `user`, and the
    /// session cache LM (SPEC §8.5).
    pub fn shuangpin_sentence(
        map: DoublePinyin,
        lexicon: Arc<PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<UserNgram>>,
        config: Config,
    ) -> Self {
        Self::shuangpin_sentence_with_assets(
            map,
            lexicon,
            model,
            user,
            None,
            ShuangpinAssets::empty(),
            config,
        )
    }

    /// 双拼 session with whole-sentence decoding, optional delta 4-gram, and
    /// full Moran data assets.
    pub fn shuangpin_sentence_with_assets(
        map: DoublePinyin,
        lexicon: Arc<PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<UserNgram>>,
        delta4: Option<Arc<Delta4>>,
        assets: ShuangpinAssets,
        config: Config,
    ) -> Self {
        let cache = Arc::new(std::sync::Mutex::new(crate::cache_lm::CacheLm::new()));
        let frontier = Arc::new(std::sync::Mutex::new(Vec::new()));
        let pipeline = Pipeline::shuangpin_sentence_with_cache(
            map.clone(),
            Arc::clone(&lexicon),
            Arc::clone(&model),
            user.clone(),
            Some(Arc::clone(&cache)),
            Some(Arc::clone(&frontier)),
        );
        let shared = Arc::clone(&assets.shared);
        let engine = HybridEngine::new(
            map.clone(),
            Arc::clone(&lexicon),
            Some(model),
            user.clone(),
            delta4,
            Some(Arc::clone(&cache)),
            assets,
        )
        .with_word_lm(crate::word_lm::shared());
        let mut session = Self::pinyin_family(CodeType::Shuangpin, pipeline, config, Some(map));
        session.user_ngram = user;
        session.cache_lm = Some(cache);
        session.frontier = Some(frontier);
        session.sp_composer = Some(ShuangpinComposer::new(engine));
        session.switchless_shared = Some(shared);
        session.switchless_pinyin = Some(lexicon);
        session
    }

    /// Shared wiring for the pinyin-family sessions: force the key model to
    /// `code_type` and keep the spelling map (only 双拼 has one) for the
    /// preedit display.
    fn pinyin_family(
        code_type: CodeType,
        pipeline: Pipeline,
        config: Config,
        shuangpin: Option<DoublePinyin>,
    ) -> Self {
        let config = Config {
            code_type,
            ..config
        }
        .sanitized();
        Self {
            dict: None,
            config,
            pipeline,
            input_buffer: String::new(),
            window: Vec::new(),
            page: 0,
            candidates: Vec::new(),
            focus: 0,
            quotes: QuotePair::default(),
            last_char: None,
            pending_punct: None,
            sentence: None,
            reverse: None,
            reversing: false,
            shuangpin,
            sp_composer: None,
            user_ngram: None,
            user_lexicon: None,
            last_lex_undo: None,
            cache_lm: None,
            frontier: None,
            commit_context: String::new(),
            stats: None,
            run: RunMeter::new(Instant::now()),
            pending_choice: None,
            preedit_undo_stack: Vec::new(),
            switchless_settings: Arc::new(SwitchlessSettings::default()),
            switchless: SwitchlessSessionState::default(),
            switchless_english: None,
            switchless_shared: None,
            switchless_pinyin: None,
        }
    }

    /// Enable 反查 for this session (SPEC §8.3): `` ` `` then full pinyin
    /// lists pinyin words with the active scheme's codes in their comment.
    /// Only a scheme that has codes to look up should call this — a 全拼
    /// session must not, or `` ` `` would stop being the punctuation key the
    /// mapping table defines.
    #[must_use]
    pub fn with_reverse(mut self, lookup: Arc<ReverseLookup>) -> Self {
        self.reverse = Some(lookup);
        self
    }

    /// Attach the learned user model (SPEC §7.7). The pipeline sources must
    /// already share it — [`Session::sentence`] and
    /// [`Session::pinyin_sentence`] take it directly; this setter serves a
    /// session whose sources read the model through their own handle.
    #[must_use]
    pub fn with_user_ngram(mut self, model: Option<Arc<UserNgram>>) -> Self {
        if let Some(sp) = self.sp_composer.as_mut() {
            if sp.engine.user.is_none() {
                sp.engine.user = model.clone();
            }
        }
        self.user_ngram = model;
        self
    }

    /// The user model this session records into, if any.
    #[must_use]
    pub fn user_ngram(&self) -> Option<&Arc<UserNgram>> {
        self.user_ngram.as_ref()
    }

    /// Attach the dynamic word-level [`UserLexicon`] (Hime-BMR) to this
    /// session and its active Moran pinyin/shuangpin engine.
    #[must_use]
    pub fn with_user_lexicon(mut self, lexicon: Option<Arc<UserLexicon>>) -> Self {
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.engine.user_lexicon = lexicon.clone();
        }
        self.user_lexicon = lexicon;
        self
    }

    /// The dynamic word-level user lexicon this session uses, if any.
    #[must_use]
    pub fn user_lexicon(&self) -> Option<&Arc<UserLexicon>> {
        self.user_lexicon.as_ref()
    }

    /// The session-local character cache (plan Phase 2 item 3, SPEC §7.7
    /// extension), when this session has one. The preferences page reads it
    /// to show what the current session keeps reusing; `None` for a
    /// non-pinyin session.
    #[must_use]
    pub fn cache_lm(&self) -> Option<&Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>> {
        self.cache_lm.as_ref()
    }

    /// The text this session committed last, at most two characters — the
    /// model history for ranking and the seed of the next learned chain.
    #[must_use]
    pub fn commit_context(&self) -> &str {
        &self.commit_context
    }

    /// Attach the typing statistics this session records into (SPEC §9). The
    /// engine hands the same shared handle to every session, so the daily
    /// counters and the per-scheme key histograms survive session churn.
    #[must_use]
    pub fn with_stats(mut self, stats: Arc<TypingStats>) -> Self {
        self.stats = Some(stats);
        self
    }

    /// Attach Switchless / BYOK settings to this session.
    #[must_use]
    pub fn with_switchless_settings(mut self, settings: Arc<SwitchlessSettings>) -> Self {
        self.switchless_settings = settings;
        self
    }

    /// Attach a shared English lexicon table for Switchless mixed-language
    /// token recognition on 形码 / 形码整句 / 全拼 sessions.
    #[must_use]
    pub fn with_switchless_english(
        mut self,
        english: Option<Arc<crate::shuangpin::PrefixTable>>,
    ) -> Self {
        self.switchless_english = english;
        self
    }

    /// Attach shared tone/script tables (`pinyinhint`, `s2t`, `t2s`) for the
    /// Switchless Action Hub (`拼音选字` / `简繁字体`).
    #[must_use]
    pub fn with_switchless_shared(
        mut self,
        shared: Option<Arc<crate::shuangpin::SharedTables>>,
    ) -> Self {
        if shared.is_some() {
            self.switchless_shared = shared;
        }
        self
    }

    /// Attach a shared `PinyinLexicon` for Switchless Action Hub syllable &
    /// candidate lookup across non-pinyin schemes.
    #[must_use]
    pub fn with_switchless_pinyin(mut self, pinyin: Option<Arc<PinyinLexicon>>) -> Self {
        if self.switchless_pinyin.is_none() {
            self.switchless_pinyin = pinyin;
        }
        self
    }

    /// Lazily attach shared tone/script tables after session creation.
    pub fn set_switchless_shared(&mut self, shared: Arc<crate::shuangpin::SharedTables>) {
        if self.switchless_shared.is_none() {
            self.switchless_shared = Some(shared);
        }
    }

    /// Lazily attach a shared `PinyinLexicon` after session creation.
    pub fn set_switchless_pinyin(&mut self, pinyin: Arc<PinyinLexicon>) {
        if self.switchless_pinyin.is_none() {
            self.switchless_pinyin = Some(pinyin);
        }
    }

    /// Update live Switchless settings on this session; toggling `enabled`
    /// cleanly resets any standing composition or Shadow Buffer.
    pub fn set_switchless_settings(&mut self, settings: Arc<SwitchlessSettings>) {
        let toggled = self.switchless_settings.enabled != settings.enabled;
        self.switchless_settings = settings;
        if toggled {
            self.clear();
            self.preedit_undo_stack.clear();
            self.switchless.clear_draft(false);
        } else if self.switchless_settings.enabled && !self.switchless.shadow_buffer.is_empty() {
            let evaluated = self.evaluate_switchless_buffer();
            self.switchless.last_preview = Some(evaluated);
        }
    }

    /// Current Switchless settings bound to this session.
    #[must_use]
    pub fn switchless_settings(&self) -> &SwitchlessSettings {
        &self.switchless_settings
    }

    /// The statistics this session records into, if any.
    #[must_use]
    pub fn stats(&self) -> Option<&Arc<TypingStats>> {
        self.stats.as_ref()
    }

    /// Close the current typing stretch: fold it into the statistics when it
    /// carries enough characters, and reset the meter. Called when a session
    /// ends or the scheme changes, so a long pause never merges two runs.
    pub fn end_run(&mut self) {
        if let Some(stats) = self.stats.clone() {
            stats.record_run(self.run);
        }
        self.run = RunMeter::new(Instant::now());
    }

    /// The configuration this session applies to keys and pages.
    #[must_use]
    pub fn config(&self) -> Config {
        self.config
    }

    /// Switch to another lexicon (a scheme change): rebuilds the table
    /// pipeline under the current config and drops the in-progress
    /// composition. Sessions built with [`Session::with_pipeline`] keep a
    /// custom chain they own; here the pipeline is the table chain again.
    pub fn set_dict(&mut self, dict: Arc<Dictionary>) {
        self.pipeline = Pipeline::table(Arc::clone(&dict));
        self.dict = Some(dict);
        self.preedit_undo_stack.clear();
        self.clear();
    }

    /// Apply a new configuration while live. Out-of-range values are
    /// clamped. The retrieval chain no longer depends on the page size, so
    /// only the page is re-cut for the new size (clamping the page cursor); a
    /// change made mid-composition takes effect on the next rendered response.
    pub fn set_config(&mut self, config: Config) {
        self.config = config.sanitized();
        if self.sp_composer.is_some() && !self.input_buffer.is_empty() {
            self.refresh_shuangpin();
        } else {
            self.apply_page();
        }
    }

    /// Update the session's tracked character before the caret from a host
    /// context probe (e.g. after switching input sources or moving the caret).
    /// Ignored while composing, in 反查, or staging pending punctuation so
    /// in-flight engine state is never overwritten.
    pub fn set_context_char(&mut self, ch: Option<char>) {
        let sp_idle = self
            .sp_composer
            .as_ref()
            .is_none_or(|sp| sp.confirmed.is_empty() && !sp.quick_symbol_pending);
        if self.input_buffer.is_empty()
            && !self.reversing
            && self.pending_punct.is_none()
            && sp_idle
        {
            self.last_char = ch;
        }
    }

    /// Feed one key (see the `KEY_*` constants and ASCII codes in
    /// `hime_core`) and return the full state the shell must render.
    ///
    /// While idle, letters and — in the 中文标点 mode of
    /// [`Config::ascii_punct`] — mapped punctuation keys are consumed; every
    /// other key returns `handled: false`. Once composing, every key returns
    /// `handled: true`: unmapped symbols, English-mode punctuation, and
    /// `Shift + letter` capitals commit the focused candidate (or raw code)
    /// followed by that literal character and end the composition, so no
    /// character can land ahead of uncommitted text; unrecognized keys
    /// (letters over the cap, digits without a candidate behind them, any
    /// other key code) are swallowed as no-ops so the host's Marked Text keeps
    /// running. The paging keys `-`/`=` are the one page-control exception:
    /// while a candidate is shown they turn the page and are always consumed,
    /// so the digits keep selecting inside whichever page is currently
    /// rendered.
    pub fn process_key(&mut self, key: u32) -> EngineResponse {
        self.process_key_with_modifiers(key, 0)
    }

    /// Feed one key together with modifier bitmask (`MOD_SHIFT`, `MOD_CTRL`,
    /// `MOD_ALT`, `MOD_SUPER`) and return the full state the shell must render.
    pub fn process_key_with_modifiers(&mut self, key: u32, modifiers: u32) -> EngineResponse {
        // A typed stretch ends on its own after a thinking pause: fold the
        // finished run and start a fresh one before this key joins it.
        let now = Instant::now();
        if self.run.idle_for(now) {
            self.end_run();
        }
        if self.switchless_settings.enabled {
            let response = self.process_switchless_key(key, modifiers);
            self.track_last_char(key, modifiers, &response);
            self.record_typing(key, modifiers, &response);
            return response;
        }
        if key == KEY_UNDO_DELETE && modifiers == 0 {
            return self.undo_preedit_delete();
        }
        if key == KEY_BACKSPACE && modifiers == 0 {
            if self.has_active_preedit() {
                self.push_preedit_undo();
            }
        } else {
            self.preedit_undo_stack.clear();
        }
        if self.sp_composer.is_some() {
            let response = self.process_shuangpin_key_entry(key, modifiers);
            self.track_last_char(key, modifiers, &response);
            self.record_typing(key, modifiers, &response);
            return response;
        }
        // The correction window lasts exactly one key: if this key is not the
        // released punctuation pressed again, the release no longer stands at
        // the caret (or something else happened to it), so drop it.
        let pending_punct = self.pending_punct.take();
        let response = if let Some(p) = pending_punct {
            let decision = Processor::decide(
                key,
                &self.input_buffer,
                self.candidates.len(),
                self.config,
                None,
                Some(p),
                self.reverse_state(),
            );
            match decision {
                Action::DiscardPendingPunct => self.response(true, None),
                Action::CorrectPunct(byte) => match punct::map(byte, &mut self.quotes) {
                    Some(text) => self.response(true, Some(text.to_owned())),
                    None => self.response(true, None),
                },
                other => {
                    // Flush the staged ASCII punctuation before handling the
                    // next key (recording `p` as the new left-of-caret char).
                    let mut p_str = char::from(p).to_string();
                    self.last_char = Some(char::from(p));
                    match other {
                        Action::StartReverse => {
                            self.reversing = true;
                            self.refresh_candidates();
                            self.response(true, Some(p_str))
                        }
                        Action::AppendCode(byte) => self.push_letter(byte, Some(p_str)),
                        Action::CommitPunct(byte) => match punct::map(byte, &mut self.quotes) {
                            Some(text) => {
                                p_str.push_str(text);
                                self.response(true, Some(p_str))
                            }
                            None => self.response(false, Some(p_str)),
                        },
                        Action::Pass => {
                            if let Some(byte) =
                                u8::try_from(key).ok().filter(|b| (32..=126).contains(b))
                            {
                                p_str.push(char::from(byte));
                                self.response(true, Some(p_str))
                            } else {
                                self.response(false, Some(p_str))
                            }
                        }
                        _ => self.response(false, Some(p_str)),
                    }
                }
            }
        } else {
            let decision = Processor::decide(
                key,
                &self.input_buffer,
                self.candidates.len(),
                self.config,
                self.last_char,
                None,
                self.reverse_state(),
            );
            match decision {
                Action::Pass => self.response(false, None),
                Action::Noop => self.response(true, None),
                Action::AppendCode(byte) => self.push_letter(byte, None),
                Action::OverflowCommit(byte) => {
                    // The full encoding's best candidate (or the letters
                    // themselves) is committed; the pressing letter starts the
                    // next encoding and stays visible in the preedit.
                    let candidate = self
                        .candidates
                        .first()
                        .map(|candidate| candidate.text.clone());
                    self.pending_choice = candidate.is_some().then_some(true);
                    let commit = candidate.or_else(|| Some(mem::take(&mut self.input_buffer)));
                    self.clear();
                    self.push_letter(byte, commit)
                }
                Action::DeleteCode => {
                    self.input_buffer.pop();
                    self.refresh_candidates();
                    if !self.reversing {
                        if let Some(composer) = self.sentence.as_mut() {
                            composer.auto_commit.evidence_invalidated();
                        }
                    }
                    self.response(true, None)
                }
                Action::Discard => {
                    self.clear();
                    self.response(true, None)
                }
                Action::CommitRaw => {
                    let commit = mem::take(&mut self.input_buffer);
                    self.clear();
                    self.response(true, Some(commit))
                }
                Action::StartReverse => {
                    self.reversing = true;
                    self.refresh_candidates();
                    self.response(true, None)
                }
                Action::CommitBacktick => {
                    self.clear();
                    self.response(true, Some(REVERSE_PREFIX.to_string()))
                }
                Action::CommitSpacedAscii(byte) => {
                    self.response(true, Some(char::from(byte).to_string()))
                }
                Action::CommitPunct(byte) => match punct::map(byte, &mut self.quotes) {
                    Some(text) => self.response(true, Some(text.to_owned())),
                    // Processor gates on the same table, so this only guards
                    // the two from ever disagreeing.
                    None => self.response(false, None),
                },
                Action::HoldPunct(byte) => {
                    // Stage the ASCII punctuation as inline Marked Text so a
                    // second press can replace it with 中文标点 reliably across
                    // hosts without TSMDocumentAccess (terminals, WeChat).
                    self.pending_punct = Some(byte);
                    self.response(true, None)
                }
                Action::CorrectPunct(byte) => match punct::map(byte, &mut self.quotes) {
                    Some(text) => self.response(true, Some(text.to_owned())),
                    None => self.response(true, None),
                },
                Action::DiscardPendingPunct => self.response(true, None),
                Action::CommitCandidatePunct(byte) => {
                    let Some(punctuation) = punct::map(byte, &mut self.quotes) else {
                        return self.response(true, None);
                    };
                    self.commit_focused_with_suffix(punctuation)
                }
                Action::CommitCandidateAscii(byte) => {
                    let mut buf = [0u8; 4];
                    let suffix = char::from(byte).encode_utf8(&mut buf);
                    self.commit_focused_with_suffix(suffix)
                }
                Action::Select(index) => self.commit_candidate(index),
                Action::SelectFocused => self.commit_candidate(self.focus),
                Action::FocusPrevious => {
                    if !self.candidates.is_empty() {
                        self.focus = self.focus.saturating_sub(1);
                    }
                    self.suspend_sentence_auto_commit();
                    self.response(true, None)
                }
                Action::FocusNext => {
                    if let Some(last) = self.candidates.len().checked_sub(1) {
                        self.focus = (self.focus + 1).min(last);
                    }
                    self.suspend_sentence_auto_commit();
                    self.response(true, None)
                }
                Action::PageUp => {
                    self.turn_page(PageDirection::Previous);
                    self.suspend_sentence_auto_commit();
                    self.response(true, None)
                }
                Action::PageDown => {
                    self.turn_page(PageDirection::Next);
                    self.suspend_sentence_auto_commit();
                    self.response(true, None)
                }
            }
        };
        self.track_last_char(key, modifiers, &response);
        self.record_typing(key, modifiers, &response);
        response
    }

    /// Record one key press and whatever text it put at the host's caret
    /// (SPEC §9): committed characters, a released printable key's character,
    /// and the candidate choice behind a commit. Key 0 is the shell's synthetic
    /// flush trigger for pending punctuation and records no key press.
    fn record_typing(&mut self, key: u32, modifiers: u32, response: &EngineResponse) {
        let Some(stats) = self.stats.clone() else {
            return;
        };
        let has_cmd_mod = (modifiers & (MOD_CTRL | MOD_ALT | MOD_SUPER)) != 0;
        if key != 0 && key != KEY_UNDO_DELETE && !has_cmd_mod {
            stats.press_key(key);
            self.run.press(Instant::now());
        }
        let committed = response
            .commit_text
            .as_deref()
            .map(|text| text.chars().filter(|ch| !ch.is_whitespace()).count())
            .unwrap_or(0) as u64;
        let released = if !response.handled && response.commit_text.is_none() && !has_cmd_mod {
            u8::try_from(key)
                .ok()
                .filter(|byte| (33..=126).contains(byte))
                .map_or(0, |_| 1)
        } else {
            0
        };
        let chars = if response.replace_text.is_some() {
            0
        } else {
            committed + released
        };
        if chars > 0 {
            stats.record_commit(chars, self.pending_choice.take());
            self.run.add_chars(chars);
        } else {
            self.pending_choice = None;
        }
    }

    /// Records the character now sitting immediately before the host's caret,
    /// read by [`Config::english_punct_after_alnum`] (SPEC §3.1) and
    /// [`Config::auto_space`]. Commits update from their last character (unless
    /// a non-printable control key passed through behind a flush); released
    /// printable ASCII keys update from that key; non-printable or modified
    /// shortcut passthrough keys clear the context because the caret moved or
    /// the host executed a command. Composition-only events leave it untouched.
    fn track_last_char(&mut self, key: u32, modifiers: u32, response: &EngineResponse) {
        if self.pending_punct.is_some() {
            return;
        }
        let has_cmd_mod = (modifiers & (MOD_CTRL | MOD_ALT | MOD_SUPER)) != 0;
        if let Some(text) = response.commit_text.as_deref() {
            if !response.handled && (has_cmd_mod || !matches!(u8::try_from(key), Ok(32..=126))) {
                self.last_char = None;
            } else {
                self.last_char = text.chars().next_back();
            }
            return;
        }
        if !response.handled {
            self.last_char = if has_cmd_mod {
                None
            } else {
                match u8::try_from(key) {
                    Ok(byte @ 32..=126) => Some(char::from(byte)),
                    _ => None,
                }
            };
        }
    }

    /// Append one letter, re-retrieve, then apply the auto-commit rule: with
    /// the setting on, once the encoding is at least `auto_commit_length`
    /// letters and exactly one candidate remains, that candidate is committed
    /// right away. `pending` carries an already-earned commit (from overflow)
    /// that joins this response in front of the auto-committed text.
    ///
    /// The rule triggers on appended letters only; Backspace or a config
    /// change that happens to leave one candidate does not commit.
    fn push_letter(&mut self, byte: u8, pending: Option<String>) -> EngineResponse {
        self.input_buffer.push(char::from(byte));
        // 形码整句 replaces the unique-candidate rule with the probabilistic
        // auto-commit; the word-code rule below only applies to table sessions.
        // Neither runs while 反查 is open: the query is pinyin, not a code the
        // scheme could decode, so nothing may go to the host on its own.
        //
        // The sentence path decodes once per key. With auto-commit on, that one
        // decode yields both the window and the early-commit evidence (the
        // reference did one per consumer: refresh + empty-code + early-commit).
        // With it off there is no evidence to read, so the ordinary refresh is
        // already the only decode.
        if self.sentence.is_some() && !self.reversing {
            return if self.config.auto_commit {
                self.sentence_auto_commit(pending)
            } else {
                self.refresh_candidates();
                self.sentence_auto_commit_without_evidence(pending)
            };
        }
        self.refresh_candidates();
        // 反查 never auto-commits: the user is looking up codes, and the
        // candidates are the pinyin words, not what they meant to type. 全拼
        // and 双拼 do not either: a pinyin encoding is usually a prefix of a
        // longer word, so a unique match is not a decision the engine may
        // make for the user (the reference implementation behaves the same
        // way).
        if !self.reversing
            && !matches!(
                self.config.code_type,
                CodeType::Quanpin | CodeType::Shuangpin
            )
            && self.config.auto_commit
            && self.input_buffer.len() >= self.config.auto_commit_length
            && self.candidates.len() == 1
        {
            // The only candidate is by definition the first one.
            self.pending_choice = Some(true);
            let text = self.candidates[0].text.clone();
            self.clear();
            let commit = match pending {
                Some(mut committed) => {
                    committed.push_str(&text);
                    committed
                }
                None => text,
            };
            return self.response(true, Some(commit));
        }
        self.response(true, pending)
    }

    /// 形码整句: after a letter extends the code, ask the auto-commit state
    /// machine whether a matured prefix or a now-uncoverable tail should go to
    /// the host now (SPEC §7.6). On a hit, the fragment is emitted and the
    /// still-unconsumed tail stays in the composition, so typing continues
    /// straight into the next character. `pending` carries an overflow commit,
    /// which sentence mode never produces, so it stays `None` in practice.
    fn sentence_auto_commit(&mut self, pending: Option<String>) -> EngineResponse {
        let context = self.commit_context.clone();
        // One decode supplies both halves the auto-commit state machine reads:
        // the visible window (so `refresh_candidates` need not decode again) and
        // the early-commit evidence. The reported candidates are identical to a
        // separate `Session::sentence` decode — same model, same delta table,
        // same ordering.
        let decode = self
            .sentence
            .as_ref()
            .expect("sentence session owns the engine")
            .engine
            .decode_with_evidence(&self.input_buffer, &context);
        let commit = {
            let composer = self
                .sentence
                .as_mut()
                .expect("sentence session owns the auto-commit state");
            composer.auto_commit.key_pressed(
                composer.engine.as_ref(),
                &decode,
                &self.input_buffer,
                true,
                &context,
            )
        };
        match commit {
            Some(outcome) => {
                // The code just shrank to the unconsumed tail, so the window must
                // be decoded again for the retained code (this is the one key
                // that legitimately needs two decodes).
                self.input_buffer = outcome.retained_raw;
                self.refresh_candidates();
                let text = match pending {
                    Some(mut committed) => {
                        committed.push_str(&outcome.text);
                        committed
                    }
                    None => outcome.text,
                };
                self.response(true, Some(text))
            }
            None => {
                // The evidence above is the reference decode's; the page the
                // user reads carries the session cache's recurrence bonus
                // (plan Phase 2 item 3), exactly as the auto-commit-off path
                // does through the pipeline.
                let mut window = decode.candidates;
                if let Some(cache) = self.cache_lm.as_deref() {
                    crate::sentence::engine::rerank_with_cache(cache, &mut window);
                }
                self.adopt_sentence_window(window);
                self.response(true, pending)
            }
        }
    }

    /// [`Self::sentence_auto_commit`] with auto-commit off: the window was
    /// already refreshed and no evidence is read, so the state machine only
    /// needs its per-key bookkeeping and accumulator reset.
    fn sentence_auto_commit_without_evidence(&mut self, pending: Option<String>) -> EngineResponse {
        if let Some(composer) = self.sentence.as_mut() {
            composer.auto_commit.key_pressed_without_evidence();
        }
        self.response(true, pending)
    }

    /// Show a window the sentence engine already decoded for the current
    /// encoding, instead of calling the pipeline again. The candidates are the
    /// pipeline's own answer (same model and delta table), so paging, focus and
    /// the diff annotation behave exactly as after [`Self::refresh_candidates`].
    fn adopt_sentence_window(&mut self, window: Vec<crate::sentence::SentenceCandidate>) {
        self.window = window
            .into_iter()
            .map(|sentence| Candidate {
                text: sentence.text,
                comment: String::new(),
                code: sentence.segmented,
                spans: Vec::new(),
            })
            .collect();
        self.page = 0;
        self.focus = 0;
        self.apply_page();
    }

    /// Commit the focused candidate (or the raw encoding when no candidate
    /// matches) followed by `suffix`, then end the composition. Shared by
    /// `CommitCandidatePunct` and `CommitCandidateAscii`.
    fn commit_focused_with_suffix(&mut self, suffix: &str) -> EngineResponse {
        let chosen_index = if self.candidates.get(self.focus).is_some() {
            Some(self.focus)
        } else if self.candidates.is_empty() {
            None
        } else {
            Some(0)
        };
        self.pending_choice = chosen_index.map(|index| index == 0);
        let chosen = self
            .candidates
            .get(self.focus)
            .or_else(|| self.candidates.first());
        let mut commit = chosen
            .map(|candidate| candidate.text.clone())
            .or_else(|| Some(mem::take(&mut self.input_buffer)))
            .unwrap_or_default();
        commit.push_str(suffix);
        self.clear();
        self.response(true, Some(commit))
    }

    /// Commit candidate `index` if the rendered page holds it; otherwise keep
    /// composing rather than commit the wrong text.
    fn commit_candidate(&mut self, index: usize) -> EngineResponse {
        match self.candidates.get(index) {
            Some(candidate) => {
                self.pending_choice = Some(index == 0);
                let commit = candidate.text.clone();
                self.clear();
                self.response(true, Some(commit))
            }
            None => self.response(true, None),
        }
    }

    /// What `` ` `` means right now (SPEC §8.3). Only a session with a reverse
    /// lookup has one at all, so a 全拼 session reports
    /// [`ReverseState::Unsupported`] and `` ` `` stays punctuation.
    fn reverse_state(&self) -> ReverseState {
        if self.reverse.is_none() {
            ReverseState::Unsupported
        } else if self.reversing {
            ReverseState::Open
        } else {
            ReverseState::Closed
        }
    }

    /// The chain 反查 retrieves from: pinyin words carrying the scheme codes.
    ///
    /// Built per keystroke from the shared lookup rather than swapped into
    /// `pipeline`, so leaving 反查 restores the scheme chain by simply
    /// clearing [`Self::reversing`] — there is nothing to put back.
    fn reverse_pipeline(&self) -> Pipeline {
        match &self.reverse {
            Some(lookup) => Pipeline::reverse(Arc::clone(lookup)),
            None => Pipeline::new(vec![], vec![]),
        }
    }

    /// Hold auto-commit for the rest of the composition (paging, focus
    /// movement): only meaningful for a sentence session.
    fn suspend_sentence_auto_commit(&mut self) {
        if let Some(composer) = self.sentence.as_mut() {
            composer.auto_commit.suspend();
        }
    }

    /// Re-retrieve the whole candidate window for the current encoding and
    /// show its first page: an encoding change always restarts at the top,
    /// with the first candidate focused.
    fn refresh_candidates(&mut self) {
        self.window = if self.input_buffer.is_empty() {
            Vec::new()
        } else if self.reversing {
            self.reverse_pipeline().retrieve(&self.input_buffer, "")
        } else {
            let context = self.commit_context.clone();
            self.pipeline.retrieve(&self.input_buffer, &context)
        };
        self.page = 0;
        self.focus = 0;
        self.apply_page();
    }

    /// Re-cut [`Self::candidates`] from [`Self::window`] for the current page,
    /// clamping the page cursor into the range the window can offer.
    fn apply_page(&mut self) {
        let size = self.config.page_size;
        let last_page = self.window.len().saturating_sub(1) / size;
        self.page = self.page.min(last_page);
        let start = self.page * size;
        let end = (start + size).min(self.window.len());
        self.candidates = self.window[start..end].to_vec();
        // A config change can resize the page under a standing focus; keep
        // the index inside the entries the shell renders.
        self.focus = if self.candidates.is_empty() {
            0
        } else {
            self.focus.min(self.candidates.len() - 1)
        };
        // Whole-sentence candidates share most of their text with the page's
        // top candidate; describe each one relative to it so the shell colors
        // substitutions, deletions and insertions without any logic of its own.
        // 反查 lists pinyin words, not competing decodings of one code: diff
        // colors there would only decorate unrelated words.
        if self.sentence.is_some() && !self.reversing {
            annotate_candidate_diffs(&mut self.candidates);
        }
    }

    /// Move the page cursor, clamped to the first and last page: turning past
    /// an end holds on it, so the paging keys never leave the list.
    fn turn_page(&mut self, direction: PageDirection) {
        match direction {
            PageDirection::Previous => self.page = self.page.saturating_sub(1),
            PageDirection::Next => self.page = self.page.saturating_add(1),
        }
        self.focus = 0;
        self.apply_page();
    }

    fn has_active_preedit(&self) -> bool {
        !self.input_buffer.is_empty()
            || self.reversing
            || self.pending_punct.is_some()
            || self
                .sp_composer
                .as_ref()
                .is_some_and(|sp| !sp.confirmed.is_empty() || sp.quick_symbol_pending)
    }

    fn push_preedit_undo(&mut self) {
        let (sp_confirmed, sp_cursor_pos, sp_quick_symbol_pending) = self
            .sp_composer
            .as_ref()
            .map_or((Vec::new(), 0, false), |sp| {
                (sp.confirmed.clone(), sp.cursor_pos, sp.quick_symbol_pending)
            });
        if self.preedit_undo_stack.len() >= MAX_PREEDIT_UNDO {
            self.preedit_undo_stack.remove(0);
        }
        self.preedit_undo_stack.push(PreeditSnapshot {
            input_buffer: self.input_buffer.clone(),
            reversing: self.reversing,
            pending_punct: self.pending_punct,
            sp_confirmed,
            sp_cursor_pos,
            sp_quick_symbol_pending,
        });
    }

    fn undo_preedit_delete(&mut self) -> EngineResponse {
        let Some(snap) = self.preedit_undo_stack.pop() else {
            return self.response(false, None);
        };
        self.input_buffer = snap.input_buffer;
        self.reversing = snap.reversing;
        self.pending_punct = snap.pending_punct;
        if let Some(frontier) = self.frontier.as_deref() {
            frontier.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        if let Some(composer) = self.sentence.as_mut() {
            composer.auto_commit.evidence_invalidated();
        }
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.confirmed = snap.sp_confirmed;
            sp.cursor_pos = snap.sp_cursor_pos.min(self.input_buffer.len());
            sp.quick_symbol_pending = snap.sp_quick_symbol_pending;
            if !self.input_buffer.is_empty() || !sp.confirmed.is_empty() {
                self.refresh_shuangpin();
            } else {
                self.window.clear();
                self.candidates.clear();
                self.page = 0;
                self.focus = 0;
            }
        } else if self.pending_punct.is_some() {
            self.window.clear();
            self.candidates.clear();
            self.page = 0;
            self.focus = 0;
        } else {
            self.refresh_candidates();
        }
        self.response(true, None)
    }

    fn clear(&mut self) {
        self.input_buffer.clear();
        if let Some(frontier) = self.frontier.as_deref() {
            frontier.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        self.pending_punct = None;
        self.reversing = false;
        self.window.clear();
        self.page = 0;
        self.candidates.clear();
        self.focus = 0;
        // A whole-code commit or abandon ends the composition: drop all
        // auto-commit state except the committed-fragment context.
        if let Some(composer) = self.sentence.as_mut() {
            composer.auto_commit.reset();
        }
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.clear_composition();
        }
    }

    /// Teach the learned model what the user just committed (SPEC §7.7) and
    /// move the session's context to the committed text's tail. The chain is
    /// seeded with the session's own earlier commits (BOS at the start of the
    /// session), so a new session never links to the previous one's end.
    fn learn(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(cache) = self.cache_lm.as_deref() {
            cache.lock().unwrap_or_else(|e| e.into_inner()).record(text);
        }
        // The handle exists exactly when the selected scheme declares
        // `user_ngram = true`; a scheme switch rebuilds the session.
        if let Some(model) = self.user_ngram.clone() {
            model.record(text, &self.commit_context);
            model.save_if_due();
        }
        // The context is the text left of the caret, kept at [`CONTEXT_CHARS`]:
        // the previous tail plus this commit's own characters. Both models read
        // only the last two characters, so this is exactly what they consume.
        // It advances whether or not the learned model is on: a scheme with
        // `user_ngram = false` still needs session-local left context for the
        // next sentence's ranking (plan Phase 2 item 3).
        self.commit_context.push_str(text);
        let chars: Vec<char> = self.commit_context.chars().collect();
        if chars.len() > CONTEXT_CHARS {
            self.commit_context = chars[chars.len() - CONTEXT_CHARS..].iter().collect();
        }
    }

    /// The encoding to display: the focused candidate's word-separated code
    /// split when it covers the raw encoding, otherwise the raw letters. The
    /// split covers the whole code for a whole-sentence or pinyin candidate,
    /// so the shown string is an automatic segmentation of exactly what was
    /// typed, and moving the focus re-segments it. 反查 keeps its marker in
    /// front, so the line reads `` `ni hao `` and it is obvious the window is
    /// a lookup.
    fn code_line(&self) -> String {
        let line = self.source_code_line();
        if self.reversing {
            format!("{REVERSE_PREFIX}{line}")
        } else {
            line
        }
    }

    /// The encoding as the composition should show it: the raw typed keys.
    /// A 双拼 session with [`Config::shuangpin_preedit_pinyin`] shows the
    /// full pinyin the keys decode to instead (best reading per key pair);
    /// a code that does not decode yet falls back to the raw keys.
    fn displayed_code(&self) -> String {
        if self.config.shuangpin_preedit_pinyin {
            if let Some(map) = &self.shuangpin {
                if let Some(pinyin) = map.display(&self.input_buffer) {
                    return pinyin;
                }
            }
        }
        self.input_buffer.clone()
    }

    fn source_code_line(&self) -> String {
        let displayed = self.displayed_code();
        let Some(focused) = self.candidates.get(self.focus) else {
            return displayed;
        };
        if focused.code.is_empty() {
            return displayed;
        }
        let compact: String = focused.code.split_ascii_whitespace().collect();
        if compact == displayed.split_ascii_whitespace().collect::<String>() {
            focused.code.clone()
        } else {
            displayed
        }
    }

    /// Pages the retrieved window spans; 0 while nothing was retrieved.
    fn page_count(&self) -> usize {
        if self.window.is_empty() {
            0
        } else {
            self.window.len().div_ceil(self.config.page_size)
        }
    }

    /// Bundle current session state into the response a shell renders as-is.
    /// Sending text is also the one moment the session learns: the learned
    /// model takes the committed text, and its tail becomes the session's
    /// context.
    fn response(&mut self, handled: bool, commit_text: Option<String>) -> EngineResponse {
        self.response_with_learn(handled, commit_text, None)
    }

    fn response_with_learn(
        &mut self,
        handled: bool,
        commit_text: Option<String>,
        learn_override: Option<String>,
    ) -> EngineResponse {
        let commit_text = commit_text.map(|text| {
            if self.config.auto_space {
                spacing::insert_spaces(self.last_char, &text)
            } else {
                text
            }
        });
        if let Some(learn_text) = learn_override.as_deref().or(commit_text.as_deref()) {
            self.learn(learn_text);
        }
        let (preedit, code_line, code_in_window) = if let Some(punct) = self.pending_punct {
            (char::from(punct).to_string(), String::new(), false)
        } else if let Some(sp) = self.sp_composer.as_ref() {
            let focused_abs = self.page * self.config.page_size + self.focus;
            let (pre, code) = sp.format_display(&self.input_buffer, focused_abs, self.config);
            (pre, code, self.config.show_code_in_window)
        } else {
            (
                self.displayed_code(),
                self.code_line(),
                self.config.show_code_in_window,
            )
        };
        EngineResponse {
            handled,
            commit_text,
            replace_text: None,
            preedit,
            code_line,
            code_in_window,
            candidates: self.candidates.clone(),
            focus: self.focus,
            page: if self.window.is_empty() {
                0
            } else {
                self.page + 1
            },
            page_count: self.page_count(),
            switchless: None,
        }
    }

    // -----------------------------------------------------------------------
    // Switchless mode (Route B: ASCII pass-through + live local preview +
    // Smart Local/BYOK in-place conversion, Polish, and one-tap Revert)
    // -----------------------------------------------------------------------

    fn process_switchless_key(&mut self, key: u32, modifiers: u32) -> EngineResponse {
        // Non-Shift chords (Cmd/Ctrl/Alt shortcuts) reset the Shadow Buffer and
        // always pass untouched to the host.
        if (modifiers & (MOD_CTRL | MOD_ALT | MOD_SUPER)) != 0 {
            self.switchless.clear_draft(true);
            return self.switchless_passthrough_response();
        }
        if key == 0 {
            return self.switchless_passthrough_response();
        }
        if key == KEY_BACKSPACE {
            self.switchless.pop_char();
            self.refresh_switchless_preview();
            return self.switchless_passthrough_response();
        }
        if matches!(
            key,
            KEY_ENTER
                | KEY_ESCAPE
                | KEY_TAB
                | KEY_ARROW_LEFT
                | KEY_ARROW_UP
                | KEY_ARROW_RIGHT
                | KEY_ARROW_DOWN
                | KEY_UNDO_DELETE
        ) {
            self.switchless.clear_draft(true);
            return self.switchless_passthrough_response();
        }
        if let Ok(mut byte) = u8::try_from(key) {
            if (32..=126).contains(&byte) {
                if (modifiers & MOD_SHIFT) != 0 && byte.is_ascii_lowercase() {
                    byte = byte.to_ascii_uppercase();
                }
                self.switchless.push_ascii(byte);
                self.refresh_switchless_preview();
                return self.switchless_passthrough_response();
            }
        }
        self.switchless.clear_draft(true);
        self.switchless_passthrough_response()
    }

    fn switchless_passthrough_response(&mut self) -> EngineResponse {
        let preview = self.switchless_preview();
        EngineResponse {
            handled: false,
            commit_text: None,
            replace_text: None,
            preedit: String::new(),
            code_line: String::new(),
            code_in_window: false,
            candidates: Vec::new(),
            focus: 0,
            page: 0,
            page_count: 0,
            switchless: Some(preview),
        }
    }

    fn refresh_switchless_preview(&mut self) {
        if self.switchless.shadow_buffer.is_empty() {
            self.switchless.last_preview = None;
        } else {
            let evaluated = self.evaluate_switchless_buffer();
            self.switchless.last_preview = Some(evaluated);
        }
    }

    fn evaluate_switchless_buffer(&mut self) -> EvaluatedDraft {
        let raw = self.switchless.shadow_buffer.clone();
        self.evaluate_switchless_text(&raw)
    }

    fn evaluate_switchless_text(&mut self, raw: &str) -> EvaluatedDraft {
        let code_type = self.config.code_type;
        let page_size = self.config.page_size;
        let can_revert = self.switchless.revert.is_some();
        let settings = Arc::clone(&self.switchless_settings);
        let context = self.commit_context.clone();
        let config = self.config;
        let ext_english = self.switchless_english.clone();
        let sp_shared = self
            .sp_composer
            .as_ref()
            .map(|sp| Arc::clone(&sp.engine.assets.shared));
        let english_ref: Option<&crate::shuangpin::PrefixTable> = ext_english
            .as_deref()
            .or_else(|| sp_shared.as_deref().map(|s| &s.english));

        let mut decode_token = |token: &str| -> TokenDecodeResult {
            self.decode_switchless_token(token, &context, config, page_size.max(5))
        };

        evaluate_preview(
            raw,
            code_type,
            page_size,
            can_revert,
            &settings,
            english_ref,
            &mut decode_token,
        )
    }

    fn decode_switchless_token(
        &mut self,
        token: &str,
        context: &str,
        config: Config,
        limit: usize,
    ) -> TokenDecodeResult {
        if token.is_empty() || token.len() > PINYIN_MAX_QUERY_LEN {
            return TokenDecodeResult::default();
        }
        // 1. 双拼 / 全拼 (Moran engine: hybrid / aux_filter / pure)
        if let Some(sp) = self.sp_composer.as_ref() {
            let mut sp_cands = match config.shuangpin_mode {
                crate::config::ShuangpinMode::Hybrid | crate::config::ShuangpinMode::Pure => {
                    sp.engine.translate(token, context, config, false, None, limit)
                }
                crate::config::ShuangpinMode::AuxFilter => crate::shuangpin::FushaiEngine::translate(
                    &sp.engine, token, context, config, None, limit,
                ),
            };
            // Keep only Chinese / scheme candidates (English is handled by the
            // mixed-segment classifier so routing stays consistent).
            sp_cands.retain(|c| {
                !matches!(c.source, CandSource::English | CandSource::EnglishNewWord)
            });
            let preedit_py =
                config.code_type == CodeType::Quanpin || config.shuangpin_preedit_pinyin;
            let full_coverage = sp_cands.first().is_some_and(|c| {
                !c.text.is_empty()
                    && !c.has_incomplete_tail
                    && c.consumed_bytes == token.len()
                    && (config.code_type != CodeType::Quanpin
                        || c.is_quick_code
                        || c.py_split.bytes().filter(|&b| b != b' ').eq(token.bytes()))
            });
            let candidates: Vec<Candidate> = sp_cands
                .into_iter()
                .take(limit)
                .map(|c| c.to_wire(preedit_py))
                .collect();
            let pinyin_hint = self.shuangpin.as_ref().and_then(|m| m.display(token));
            return TokenDecodeResult { candidates, full_coverage, pinyin_hint };
        }

        // 2. 形码整句 (`SentenceEngine`)
        if let Some(composer) = self.sentence.as_ref() {
            let mut decoded = composer.engine.decode(token, context);
            if let Some(cache) = self.cache_lm.as_deref() {
                crate::sentence::engine::rerank_with_cache(cache, &mut decoded);
            }
            let full_coverage = decoded.first().is_some_and(|c| {
                !c.text.is_empty()
                    && c.segmented.bytes().filter(|&b| b != b' ').eq(token.bytes())
            });
            let candidates: Vec<Candidate> = decoded
                .into_iter()
                .take(limit)
                .map(|s| Candidate {
                    text: s.text,
                    comment: String::new(),
                    code: s.segmented,
                    spans: Vec::new(),
                })
                .collect();
            return TokenDecodeResult { candidates, full_coverage, pinyin_hint: None };
        }

        // 3. 全拼 (`Quanpin`) or 形码词表 (`Xingma`)
        // Clear incremental pinyin frontier before querying a token out-of-band so
        // earlier tokens in a mixed sentence never corrupt the beam!
        if let Some(frontier) = self.frontier.as_deref() {
            frontier.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        let candidates = self.pipeline.retrieve(token, context);
        let full_coverage = match config.code_type {
            CodeType::Quanpin => candidates.first().is_some_and(|c| {
                !c.text.is_empty()
                    && c.comment.is_empty()
                    && (c.code.is_empty()
                        || c.code.bytes().filter(|&b| b != b' ').eq(token.bytes()))
            }),
            CodeType::Xingma => candidates.first().is_some_and(|c| {
                !c.text.is_empty() && token.len() <= config.max_code_len
            }),
            _ => false,
        };
        TokenDecodeResult {
            candidates: candidates.into_iter().take(limit).collect(),
            full_coverage,
            pinyin_hint: None,
        }
    }

    /// Return the current live Switchless preview snapshot for this session.
    #[must_use]
    pub fn switchless_preview(&mut self) -> SwitchlessPreview {
        if let Some(eval) = self.switchless.last_preview.as_ref() {
            let mut p = eval.preview.clone();
            p.can_revert = self.switchless.revert.is_some();
            p.active = self.switchless_settings.show_live_preview && !p.raw_draft.is_empty();
            return p;
        }
        SwitchlessPreview {
            active: false,
            raw_draft: String::new(),
            raw_utf16_len: 0,
            preview_text: String::new(),
            segments: Vec::new(),
            candidates: Vec::new(),
            route: RouteDecision::Passthrough,
            route_reason: String::new(),
            has_unmatched: false,
            can_revert: self.switchless.revert.is_some(),
            scheme_label: scheme_label(self.config.code_type).to_owned(),
        }
    }

    /// Reset the active Switchless Shadow Buffer (e.g. on cursor click or focus change).
    pub fn switchless_reset(&mut self, keep_revert: bool) {
        self.switchless.clear_draft(keep_revert);
    }

    /// Commit selectable local preview candidate `index` (0-based) in place.
    pub fn switchless_pick_candidate(&mut self, index: usize) -> Option<SwitchlessApplyOutcome> {
        let evaluated = self.switchless.last_preview.clone()?;
        let candidate = evaluated.preview.candidates.get(index)?;
        let raw = evaluated.preview.raw_draft;
        let raw_utf16_len = raw.encode_utf16().count();
        let commit_text = candidate.text.clone();
        self.learn(&commit_text);
        self.record_switchless_commit(&commit_text, Some(index == 0));
        self.switchless.record_voice_sample(&commit_text);
        self.switchless.record_revert(raw.clone(), commit_text.clone());
        self.switchless.clear_draft(true);
        Some(SwitchlessApplyOutcome {
            action: SwitchlessActionKind::Convert,
            replace_utf16_len: raw_utf16_len,
            expected_original: raw,
            commit_text,
            from_selection: false,
            can_revert: true,
            polish_options: Vec::new(),
            explanation: None,
            reply_options: Vec::new(),
        })
    }

    /// Inspect the active Switchless target (selection → Shadow Buffer → last
    /// converted text → trailing clause before caret) for Tab 1 (`转换`:
    /// `拼音选字` / `候选词` / `简繁字体` / `词库记忆`).
    #[must_use]
    pub fn switchless_inspect_text(
        &mut self,
        selected_text: Option<&str>,
        host_before: Option<&str>,
    ) -> SwitchlessInspectResult {
        let selection_parts = selected_text
            .map(split_boundary_whitespace)
            .filter(|(_, core, _)| !core.is_empty());

        let (expected_original, inspect_core, from_selection, extra_cands) =
            if let Some((_, core, _)) = selection_parts {
                let eval = self.evaluate_switchless_text(core);
                let cands: Vec<String> = eval
                    .preview
                    .candidates
                    .into_iter()
                    .map(|c| c.text)
                    .collect();
                (selected_text.unwrap_or(core).to_owned(), core.to_owned(), true, cands)
            } else if !self.switchless.shadow_buffer.is_empty() {
                let raw = self.switchless.shadow_buffer.clone();
                let eval = match self.switchless.last_preview.clone() {
                    Some(existing) if existing.preview.raw_draft == raw => existing,
                    _ => self.evaluate_switchless_text(&raw),
                };
                let cands: Vec<String> = eval
                    .preview
                    .candidates
                    .into_iter()
                    .map(|c| c.text)
                    .collect();
                let core = if !eval.preview.preview_text.is_empty() {
                    eval.preview.preview_text
                } else {
                    raw.clone()
                };
                (raw, core, false, cands)
            } else if let Some((committed, orig_raw)) = self
                .switchless
                .revert
                .as_ref()
                .map(|rev| (rev.committed_text.clone(), rev.original_raw.clone()))
            {
                let eval = self.evaluate_switchless_text(&orig_raw);
                let mut cands: Vec<String> = eval
                    .preview
                    .candidates
                    .into_iter()
                    .map(|c| c.text)
                    .collect();
                if !cands.contains(&committed) {
                    cands.insert(0, committed.clone());
                }
                (committed.clone(), committed, false, cands)
            } else if let Some(before) = host_before {
                let clause = extract_trailing_clause(before, 24);
                let eval = self.evaluate_switchless_text(&clause);
                let cands: Vec<String> = eval
                    .preview
                    .candidates
                    .into_iter()
                    .map(|c| c.text)
                    .collect();
                (clause.clone(), clause, false, cands)
            } else {
                (String::new(), String::new(), false, Vec::new())
            };

        let shared = self.switchless_shared.clone().or_else(|| {
            self.sp_composer
                .as_ref()
                .map(|sp| Arc::clone(&sp.engine.assets.shared))
        });
        let lex = self.switchless_pinyin.clone();

        // Dispatch character-picker slots strictly according to the active Hime
        // input scheme (全拼 / 双拼 / 形码 / 形码整句), falling back to pinyin
        // only when a character is missing from a shape table.
        let mut syllables = match self.config.code_type {
            CodeType::XingmaSentence => {
                if let Some(composer) = self.sentence.as_ref() {
                    build_sentence_inspect_slots(
                        &inspect_core,
                        &composer.engine,
                        &self.commit_context,
                    )
                } else {
                    Vec::new()
                }
            }
            CodeType::Xingma => {
                if let Some(dict) = self.dict.as_ref() {
                    build_xingma_inspect_slots(&inspect_core, dict)
                } else {
                    Vec::new()
                }
            }
            CodeType::Shuangpin => {
                if let Some(map) = self.shuangpin.as_ref() {
                    build_shuangpin_inspect_slots(
                        &inspect_core,
                        map,
                        self.config.shuangpin_flykeys,
                        self.config.shuangpin_fuzzy,
                        lex.as_deref(),
                        shared.as_deref(),
                    )
                } else {
                    build_inspect_syllables(&inspect_core, lex.as_deref(), shared.as_deref())
                }
            }
            CodeType::Quanpin => {
                build_inspect_syllables(&inspect_core, lex.as_deref(), shared.as_deref())
            }
        };
        if syllables.is_empty() && !inspect_core.is_empty() && inspect_core.chars().any(|c| c as u32 >= 0x3400) {
            syllables = build_inspect_syllables(&inspect_core, lex.as_deref(), shared.as_deref());
        }

        let mut combined_extra = extra_cands;
        match self.config.code_type {
            CodeType::Quanpin if !syllables.is_empty() => {
                let joined_py: String = syllables.iter().map(|s| s.pinyin.as_str()).collect();
                if !joined_py.is_empty() && joined_py.len() <= PINYIN_MAX_QUERY_LEN {
                    if let Some(frontier) = self.frontier.as_deref() {
                        frontier.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    }
                    for cand in self.pipeline.retrieve(&joined_py, &self.commit_context).into_iter().take(8) {
                        if !cand.text.is_empty() && !combined_extra.contains(&cand.text) {
                            combined_extra.push(cand.text);
                        }
                    }
                }
            }
            CodeType::Shuangpin if !syllables.is_empty() => {
                let joined_sp: String = syllables.iter().map(|s| s.pinyin.as_str()).collect();
                if !joined_sp.is_empty() && joined_sp.len() <= PINYIN_MAX_QUERY_LEN {
                    if let Some(sp) = self.sp_composer.as_ref() {
                        let cands = sp.engine.translate(
                            &joined_sp,
                            &self.commit_context,
                            self.config,
                            false,
                            None,
                            8,
                        );
                        for cand in cands {
                            if !cand.text.is_empty() && !combined_extra.contains(&cand.text) {
                                combined_extra.push(cand.text);
                            }
                        }
                    }
                }
            }
            CodeType::XingmaSentence if !syllables.is_empty() => {
                let joined_xm: String = syllables.iter().map(|s| s.pinyin.as_str()).collect();
                if !joined_xm.is_empty() && joined_xm.len() <= PINYIN_MAX_QUERY_LEN {
                    if let Some(composer) = self.sentence.as_ref() {
                        for cand in composer.engine.decode(&joined_xm, &self.commit_context).into_iter().take(8) {
                            if !cand.text.is_empty() && !combined_extra.contains(&cand.text) {
                                combined_extra.push(cand.text);
                            }
                        }
                    }
                }
            }
            CodeType::Xingma if syllables.len() == 1 => {
                if let Some(dict) = self.dict.as_ref() {
                    for cand in dict.lookup(&syllables[0].pinyin, 10) {
                        if !cand.text.is_empty() && !combined_extra.contains(&cand.text) {
                            combined_extra.push(cand.text);
                        }
                    }
                }
            }
            _ => {}
        }

        let candidates = if matches!(self.config.code_type, CodeType::Quanpin | CodeType::Shuangpin) {
            build_inspect_candidates(
                &inspect_core,
                &combined_extra,
                lex.as_deref(),
                shared.as_deref(),
                12,
            )
        } else {
            combined_extra.truncate(12);
            combined_extra
        };
        let simplified = shared
            .as_deref()
            .map(|s| s.script.to_simplified(&inspect_core))
            .unwrap_or_else(|| inspect_core.clone());
        let traditional = shared
            .as_deref()
            .map(|s| s.script.to_traditional(&inspect_core))
            .unwrap_or_else(|| inspect_core.clone());

        SwitchlessInspectResult {
            target_text: inspect_core,
            replace_utf16_len: expected_original.encode_utf16().count(),
            expected_original,
            from_selection,
            scheme_label: scheme_label(self.config.code_type).to_owned(),
            char_picker_title: char_picker_title(self.config.code_type).to_owned(),
            char_picker_hint: char_picker_empty_hint(self.config.code_type).to_owned(),
            can_revert: self.switchless.revert.is_some(),
            syllables,
            candidates,
            simplified,
            traditional,
            memory_entries: load_memory_entries(),
        }
    }

    /// Apply a locally chosen replacement from the Switchless Action Hub
    /// (`拼音选字` char swap, `候选词` pick, or `简繁字体` conversion).
    pub fn switchless_apply_local_replacement(
        &mut self,
        expected_original: &str,
        commit_text: &str,
        from_selection: bool,
    ) -> SwitchlessApplyOutcome {
        let (_, core, _) = split_boundary_whitespace(commit_text);
        if !core.is_empty() {
            self.learn(core);
            self.record_switchless_commit(core, Some(true));
            self.switchless.record_voice_sample(core);
        }
        if !expected_original.is_empty() {
            self.switchless
                .record_revert(expected_original.to_owned(), commit_text.to_owned());
        }
        self.switchless.clear_draft(true);
        SwitchlessApplyOutcome {
            action: SwitchlessActionKind::Convert,
            replace_utf16_len: expected_original.encode_utf16().count(),
            expected_original: expected_original.to_owned(),
            commit_text: commit_text.to_owned(),
            from_selection,
            can_revert: self.switchless.revert.is_some(),
            polish_options: Vec::new(),
            explanation: None,
            reply_options: Vec::new(),
        }
    }

    /// Add one phrase to Switchless lexicon memory and immediately teach it to
    /// Hime's local user n-gram model.
    pub fn switchless_memory_add(&mut self, phrase: &str) -> Vec<String> {
        let trimmed = phrase.trim();
        if !trimmed.is_empty() {
            self.learn(trimmed);
        }
        add_memory_entry(trimmed)
    }

    /// Remove one phrase from Switchless lexicon memory.
    #[must_use]
    pub fn switchless_memory_remove(&self, phrase: &str) -> Vec<String> {
        remove_memory_entry(phrase)
    }

    /// Prepare a BYOK translation request for Tab 2 (`润色` → `换语言`).
    pub fn switchless_prepare_translate(
        &mut self,
        target_lang: &str,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        let settings = Arc::clone(&self.switchless_settings);
        if !settings.has_byok_configured() {
            return Err("换语言功能需要先在「免切换」设置中配置 BYOK API 地址与模型".to_owned());
        }

        let selection_parts = selected_text
            .map(split_boundary_whitespace)
            .filter(|(_, core, _)| !core.is_empty());
        let (replace_raw, text_to_translate, leading_ws, trailing_ws, from_selection) =
            if let Some((lead, core, trail)) = selection_parts {
                (
                    selected_text.unwrap_or(core).to_owned(),
                    core.to_owned(),
                    lead.to_owned(),
                    trail.to_owned(),
                    true,
                )
            } else if !self.switchless.shadow_buffer.is_empty() {
                let raw = self.switchless.shadow_buffer.clone();
                let eval = self.evaluate_switchless_text(&raw);
                let src = if !eval.preview.preview_text.is_empty() {
                    eval.preview.preview_text
                } else {
                    raw.clone()
                };
                (raw, src, String::new(), String::new(), false)
            } else if let Some(rev) = self.switchless.revert.as_ref() {
                (
                    rev.committed_text.clone(),
                    rev.committed_text.clone(),
                    String::new(),
                    String::new(),
                    false,
                )
            } else if let Some(before) = host_before {
                let clause = extract_trailing_clause(before, 200);
                if clause.is_empty() {
                    return Ok(SwitchlessPrepareOutcome::Noop {
                        reason: "当前没有可翻译的文本".to_owned(),
                    });
                }
                (clause.clone(), clause, String::new(), String::new(), false)
            } else {
                return Ok(SwitchlessPrepareOutcome::Noop {
                    reason: "当前没有可翻译的文本".to_owned(),
                });
            };

        let replace_utf16_len = replace_raw.encode_utf16().count();
        let effective_ctx = context_before.map(|c| {
            if !from_selection {
                c.strip_suffix(replace_raw.as_str()).unwrap_or(c)
            } else {
                c
            }
        });
        let masked = mask_text(&text_to_translate, settings.privacy_masking);
        let masked_ctx = effective_ctx
            .and_then(|c| clamp_context(c, settings.context_chars))
            .map(|c| mask_text(&c, settings.privacy_masking).masked);

        let http = build_translate_request(
            &settings,
            &TranslateRequestInput {
                masked_text: &masked.masked,
                target_lang_id: target_lang,
                context_before: masked_ctx.as_deref(),
            },
        )?;

        let request_id = self.switchless.alloc_request_id();
        self.switchless.pending_byok = Some(PendingByokTask {
            request_id,
            action: SwitchlessActionKind::Translate,
            original_raw: replace_raw.clone(),
            original_utf16_len: replace_utf16_len,
            replacements: masked.replacements,
            from_selection,
            apply_auto_space: settings.auto_space,
            leading_ws,
            trailing_ws,
        });

        Ok(SwitchlessPrepareOutcome::Byok {
            request_id,
            action: SwitchlessActionKind::Translate,
            replace_utf16_len,
            expected_original: replace_raw,
            from_selection,
            http,
        })
    }

    /// Prepare a Convert action (Smart Auto-Routing or Forced AI).
    ///
    /// Resolves immediately in 0 ms when routed locally, or returns a
    /// `ByokHttpRequest` for the shell to execute asynchronously.
    pub fn switchless_prepare_convert(
        &mut self,
        force_ai: bool,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        self.switchless_prepare_convert_with_app(
            force_ai,
            selected_text,
            context_before,
            host_before,
            None,
            None,
        )
    }

    /// Prepare a Convert action with optional host application metadata
    /// (`app_name`, `bundle_id`) passed as read-only `<hime_context>`.
    pub fn switchless_prepare_convert_with_app(
        &mut self,
        force_ai: bool,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
        app_name: Option<&str>,
        bundle_id: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        let selection_parts = selected_text
            .map(split_boundary_whitespace)
            .filter(|(_, core, _)| !core.is_empty());
        let (target_raw, target_core, leading_ws, trailing_ws, from_selection, evaluated) =
            if let Some((lead, core, trail)) = selection_parts {
                if !force_ai && !core.bytes().any(|b| b.is_ascii_graphic()) {
                    return Ok(SwitchlessPrepareOutcome::Noop {
                        reason: "选中文本不含待转换编码".to_owned(),
                    });
                }
                let eval = self.evaluate_switchless_text(core);
                (
                    selected_text.unwrap_or(core).to_owned(),
                    core.to_owned(),
                    lead.to_owned(),
                    trail.to_owned(),
                    true,
                    eval,
                )
            } else if !self.switchless.shadow_buffer.is_empty() {
                let raw = self.switchless.shadow_buffer.clone();
                let eval = match self.switchless.last_preview.clone() {
                    Some(existing) if existing.preview.raw_draft == raw => existing,
                    _ => self.evaluate_switchless_text(&raw),
                };
                (raw.clone(), raw, String::new(), String::new(), false, eval)
            } else if let Some(before) = host_before {
                let clause = extract_trailing_clause(before, 160);
                if clause.is_empty() {
                    return Ok(SwitchlessPrepareOutcome::Noop {
                        reason: "当前没有可转换的草稿".to_owned(),
                    });
                }
                let eval = self.evaluate_switchless_text(&clause);
                (clause.clone(), clause, String::new(), String::new(), false, eval)
            } else {
                return Ok(SwitchlessPrepareOutcome::Noop {
                    reason: "当前没有可转换的草稿".to_owned(),
                });
            };

        let target_utf16_len = target_raw.encode_utf16().count();
        let settings = Arc::clone(&self.switchless_settings);
        let has_byok = settings.has_byok_configured();

        // Decide whether this call should run locally or via BYOK.
        // Selected encodings honor the same Local-first smart routing as live
        // drafts so pure 形码/双拼/全拼 selections resolve in 0 ms locally,
        // while mixed/typo/foreign selections route to BYOK.
        let want_byok = if force_ai {
            true
        } else {
            match evaluated.preview.route {
                RouteDecision::Local => false,
                RouteDecision::Byok => true,
                RouteDecision::Passthrough => {
                    // Explicit user tap on pure English/ambiguous text: if BYOK
                    // is configured (and not LocalOnly), let BYOK inspect;
                    // otherwise no-op cleanly without disturbing the user's text.
                    if !has_byok || settings.routing_mode == RoutingMode::LocalOnly {
                        return Ok(SwitchlessPrepareOutcome::Noop {
                            reason: "纯英文内容无需转换".to_owned(),
                        });
                    }
                    true
                }
            }
        };

        if !want_byok {
            let local_core = evaluated.preview.preview_text;
            if local_core.is_empty() || local_core == target_core {
                return Ok(SwitchlessPrepareOutcome::Noop {
                    reason: "文本无需更改".to_owned(),
                });
            }
            let commit_text = format!("{leading_ws}{local_core}{trailing_ws}");
            self.learn(&local_core);
            self.record_switchless_commit(&local_core, Some(true));
            self.switchless.record_voice_sample(&local_core);
            self.switchless
                .record_revert(target_raw.clone(), commit_text.clone());
            self.switchless.clear_draft(true);
            return Ok(SwitchlessPrepareOutcome::Local {
                replace_utf16_len: target_utf16_len,
                expected_original: target_raw,
                commit_text,
                from_selection,
                can_revert: true,
                notice: None,
            });
        }

        // BYOK requested — fall back gracefully to local preview if unconfigured.
        if !has_byok {
            let local_core = evaluated.preview.preview_text;
            if !local_core.is_empty() && local_core != target_core {
                let commit_text = format!("{leading_ws}{local_core}{trailing_ws}");
                self.learn(&local_core);
                self.record_switchless_commit(&local_core, Some(true));
                self.switchless.record_voice_sample(&local_core);
                self.switchless
                    .record_revert(target_raw.clone(), commit_text.clone());
                self.switchless.clear_draft(true);
                return Ok(SwitchlessPrepareOutcome::Local {
                    replace_utf16_len: target_utf16_len,
                    expected_original: target_raw,
                    commit_text,
                    from_selection,
                    can_revert: true,
                    notice: Some("未配置 BYOK API，已使用本地预览转换".to_owned()),
                });
            }
            return Err("请先在「免切换」设置中配置 BYOK API 地址与模型".to_owned());
        }

        // Mask sensitive/protected spans locally before building the HTTP body.
        // When converting a non-selected draft/clause right before the caret,
        // `context_before` read from the host ends with `target_raw` itself —
        // strip that trailing duplicate so `<hime_context>` only carries text
        // strictly preceding `<hime_target>`.
        let effective_ctx = context_before.map(|c| {
            if !from_selection {
                c.strip_suffix(target_raw.as_str()).unwrap_or(c)
            } else {
                c
            }
        });
        let masked_draft = mask_text(&target_core, settings.privacy_masking);
        let masked_ctx = effective_ctx
            .and_then(|c| clamp_context(c, settings.context_chars))
            .map(|c| mask_text(&c, settings.privacy_masking).masked);
        let masked_local_preview = (!evaluated.preview.preview_text.is_empty()
            && evaluated.preview.preview_text != target_core)
            .then(|| mask_text(&evaluated.preview.preview_text, settings.privacy_masking).masked);
        let masked_pinyin_hint = evaluated
            .pinyin_hint
            .as_deref()
            .map(|p| mask_text(p, settings.privacy_masking).masked);
        let masked_alts: Vec<String> = evaluated
            .local_alternatives
            .iter()
            .map(|a| mask_text(a, settings.privacy_masking).masked)
            .collect();

        let http = build_convert_request(
            &settings,
            &ConvertRequestInput {
                masked_draft: &masked_draft.masked,
                context_before: masked_ctx.as_deref(),
                scheme_label: &evaluated.preview.scheme_label,
                local_preview: masked_local_preview.as_deref(),
                pinyin_hint: masked_pinyin_hint.as_deref(),
                local_alternatives: &masked_alts,
                app_name,
                bundle_id,
            },
        )?;

        let request_id = self.switchless.alloc_request_id();
        self.switchless.pending_byok = Some(PendingByokTask {
            request_id,
            action: SwitchlessActionKind::Convert,
            original_raw: target_raw.clone(),
            original_utf16_len: target_utf16_len,
            replacements: masked_draft.replacements,
            from_selection,
            apply_auto_space: settings.auto_space,
            leading_ws,
            trailing_ws,
        });

        Ok(SwitchlessPrepareOutcome::Byok {
            request_id,
            action: SwitchlessActionKind::Convert,
            replace_utf16_len: target_utf16_len,
            expected_original: target_raw,
            from_selection,
            http,
        })
    }

    /// Prepare an in-place Polish request via BYOK.
    ///
    /// Target priority: selection → current Shadow Buffer → most recent
    /// converted text (revert record) → trailing sentence before caret.
    pub fn switchless_prepare_polish(
        &mut self,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        let settings = Arc::clone(&self.switchless_settings);
        if !settings.has_byok_configured() {
            return Err("润色功能需要先在「免切换」设置中配置 BYOK API 地址与模型".to_owned());
        }

        let selection_parts = selected_text
            .map(split_boundary_whitespace)
            .filter(|(_, core, _)| !core.is_empty());
        let (replace_raw, text_to_polish, leading_ws, trailing_ws, from_selection) =
            if let Some((lead, core, trail)) = selection_parts {
                (
                    selected_text.unwrap_or(core).to_owned(),
                    core.to_owned(),
                    lead.to_owned(),
                    trail.to_owned(),
                    true,
                )
            } else if !self.switchless.shadow_buffer.is_empty() {
                let raw = self.switchless.shadow_buffer.clone();
                let eval = self.evaluate_switchless_text(&raw);
                let polish_src = if !eval.preview.preview_text.is_empty() {
                    eval.preview.preview_text
                } else {
                    raw.clone()
                };
                (raw, polish_src, String::new(), String::new(), false)
            } else if let Some(rev) = self.switchless.revert.as_ref() {
                (
                    rev.committed_text.clone(),
                    rev.committed_text.clone(),
                    String::new(),
                    String::new(),
                    false,
                )
            } else if let Some(before) = host_before {
                let clause = extract_trailing_clause(before, 200);
                if clause.is_empty() {
                    return Ok(SwitchlessPrepareOutcome::Noop {
                        reason: "当前没有可润色的文本".to_owned(),
                    });
                }
                (clause.clone(), clause, String::new(), String::new(), false)
            } else {
                return Ok(SwitchlessPrepareOutcome::Noop {
                    reason: "当前没有可润色的文本".to_owned(),
                });
            };

        let replace_utf16_len = replace_raw.encode_utf16().count();
        let effective_ctx = context_before.map(|c| {
            if !from_selection {
                c.strip_suffix(replace_raw.as_str()).unwrap_or(c)
            } else {
                c
            }
        });
        let masked = mask_text(&text_to_polish, settings.privacy_masking);
        let masked_ctx = effective_ctx
            .and_then(|c| clamp_context(c, settings.context_chars))
            .map(|c| mask_text(&c, settings.privacy_masking).masked);

        let voice_samples: Vec<String> = self
            .switchless
            .recent_voice_samples
            .iter()
            .map(|s| mask_text(s, settings.privacy_masking).masked)
            .collect();

        let http = build_polish_request(
            &settings,
            &PolishRequestInput {
                masked_text: &masked.masked,
                context_before: masked_ctx.as_deref(),
                voice_samples: &voice_samples,
            },
        )?;

        let request_id = self.switchless.alloc_request_id();
        self.switchless.pending_byok = Some(PendingByokTask {
            request_id,
            action: SwitchlessActionKind::Polish,
            original_raw: replace_raw.clone(),
            original_utf16_len: replace_utf16_len,
            replacements: masked.replacements,
            from_selection,
            apply_auto_space: settings.auto_space,
            leading_ws,
            trailing_ws,
        });

        Ok(SwitchlessPrepareOutcome::Byok {
            request_id,
            action: SwitchlessActionKind::Polish,
            replace_utf16_len,
            expected_original: replace_raw,
            from_selection,
            http,
        })
    }

    /// Prepare a colleague-style Explain request via BYOK (display-only; never
    /// overwrites text in the host editor).
    ///
    /// Target priority: selection → current Shadow Buffer → most recent
    /// converted text (revert record) → trailing sentence before caret.
    pub fn switchless_prepare_explain(
        &mut self,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
        app_name: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        self.switchless_prepare_explain_with_options(
            selected_text,
            context_before,
            host_before,
            app_name,
            None,
            false,
            None,
        )
    }

    /// Prepare an Explain or Reply-suggestions request with explicit language
    /// (`"zh"` | `"en"`), `reply_mode`, and optional `explicit_text` (e.g. clipboard).
    #[allow(clippy::too_many_arguments)]
    pub fn switchless_prepare_explain_with_options(
        &mut self,
        selected_text: Option<&str>,
        context_before: Option<&str>,
        host_before: Option<&str>,
        app_name: Option<&str>,
        output_lang: Option<&str>,
        reply_mode: bool,
        explicit_text: Option<&str>,
    ) -> Result<SwitchlessPrepareOutcome, String> {
        let settings = Arc::clone(&self.switchless_settings);
        if !settings.has_byok_configured() {
            return Err("解释功能需要先在「免切换」设置中配置 BYOK API 地址与模型".to_owned());
        }

        let explicit = explicit_text.map(str::trim).filter(|s| !s.is_empty());
        let selected = selected_text.map(str::trim).filter(|s| !s.is_empty());
        let (target_text, from_selection) = if let Some(exp) = explicit {
            (exp.to_owned(), false)
        } else if let Some(sel) = selected {
            (sel.to_owned(), true)
        } else if !self.switchless.shadow_buffer.is_empty() {
            let raw = self.switchless.shadow_buffer.clone();
            let eval = self.evaluate_switchless_text(&raw);
            let src = if !eval.preview.preview_text.is_empty() {
                eval.preview.preview_text
            } else {
                raw
            };
            (src, false)
        } else if let Some(rev) = self.switchless.revert.as_ref() {
            (rev.committed_text.clone(), false)
        } else if let Some(before) = host_before {
            let clause = extract_trailing_clause(before, 240);
            if clause.is_empty() {
                return Ok(SwitchlessPrepareOutcome::Noop {
                    reason: if reply_mode {
                        "当前没有可生成回复的文本".to_owned()
                    } else {
                        "当前没有可解释的文本".to_owned()
                    },
                });
            }
            (clause, false)
        } else {
            return Ok(SwitchlessPrepareOutcome::Noop {
                reason: if reply_mode {
                    "当前没有可生成回复的文本".to_owned()
                } else {
                    "当前没有可解释的文本".to_owned()
                },
            });
        };

        let effective_ctx = context_before.map(|c| {
            if !from_selection {
                c.strip_suffix(target_text.as_str()).unwrap_or(c)
            } else {
                c
            }
        });
        let masked = mask_text(&target_text, settings.privacy_masking);
        let masked_ctx = effective_ctx
            .and_then(|c| clamp_context(c, settings.context_chars))
            .map(|c| mask_text(&c, settings.privacy_masking).masked);

        let http = build_explain_request(
            &settings,
            &ExplainRequestInput {
                masked_text: &masked.masked,
                context_before: masked_ctx.as_deref(),
                app_name,
                output_lang,
                reply_mode,
            },
        )?;

        let action = if reply_mode {
            SwitchlessActionKind::Reply
        } else {
            SwitchlessActionKind::Explain
        };
        let request_id = self.switchless.alloc_request_id();
        self.switchless.pending_byok = Some(PendingByokTask {
            request_id,
            action,
            original_raw: target_text.clone(),
            original_utf16_len: target_text.encode_utf16().count(),
            replacements: masked.replacements,
            from_selection,
            apply_auto_space: false,
            leading_ws: String::new(),
            trailing_ws: String::new(),
        });

        Ok(SwitchlessPrepareOutcome::Byok {
            request_id,
            action,
            replace_utf16_len: 0,
            expected_original: target_text,
            from_selection,
            http,
        })
    }

    /// Apply one chosen option (`0..4`) from the active 4-slot Polish picker.
    pub fn switchless_pick_polish_option(&mut self, index: usize) -> Option<SwitchlessApplyOutcome> {
        let pending = self.switchless.pending_polish.as_ref()?;
        let opt = pending.options.get(index)?.clone();
        let pending = self.switchless.pending_polish.take()?;

        self.learn(&opt.text);
        self.record_switchless_commit(&opt.text, None);
        self.switchless.record_voice_sample(&opt.text);
        self.switchless
            .record_revert(pending.original_raw.clone(), opt.text.clone());
        self.switchless.clear_draft(true);

        Some(SwitchlessApplyOutcome {
            action: SwitchlessActionKind::Polish,
            replace_utf16_len: pending.original_utf16_len,
            expected_original: pending.original_raw,
            commit_text: opt.text,
            from_selection: pending.from_selection,
            can_revert: true,
            polish_options: Vec::new(),
            explanation: None,
            reply_options: Vec::new(),
        })
    }

    /// Finish an in-flight BYOK request: sanitize response, restore masked
    /// secrets/protected spans, apply auto-space, record Revert snapshot (or
    /// stage 4-slot Polish choices / display-only Explain & Reply output).
    pub fn switchless_complete_remote(
        &mut self,
        request_id: u64,
        raw_response: &str,
    ) -> Result<SwitchlessApplyOutcome, String> {
        let Some(task) = self.switchless.pending_byok.as_ref() else {
            return Err("没有进行中的转换请求（可能已取消）".to_owned());
        };
        if task.request_id != request_id {
            return Err("转换请求已过期".to_owned());
        }
        let task = self.switchless.pending_byok.take().expect("checked above");

        match task.action {
            SwitchlessActionKind::Explain => {
                let raw_explanation = extract_explain_response(raw_response)?;
                let restored = unmask_text(&raw_explanation, &task.replacements);
                return Ok(SwitchlessApplyOutcome {
                    action: SwitchlessActionKind::Explain,
                    replace_utf16_len: 0,
                    expected_original: task.original_raw,
                    commit_text: String::new(),
                    from_selection: task.from_selection,
                    can_revert: self.switchless.revert.is_some(),
                    polish_options: Vec::new(),
                    explanation: Some(restored),
                    reply_options: Vec::new(),
                });
            }
            SwitchlessActionKind::Reply => {
                let raw_replies = extract_reply_options(raw_response)?;
                let restored: Vec<String> = raw_replies
                    .into_iter()
                    .map(|r| unmask_text(&r, &task.replacements))
                    .collect();
                return Ok(SwitchlessApplyOutcome {
                    action: SwitchlessActionKind::Reply,
                    replace_utf16_len: 0,
                    expected_original: task.original_raw,
                    commit_text: String::new(),
                    from_selection: task.from_selection,
                    can_revert: self.switchless.revert.is_some(),
                    polish_options: Vec::new(),
                    explanation: None,
                    reply_options: restored,
                });
            }
            SwitchlessActionKind::Polish => {
                let mut options = extract_polish_options(raw_response, &task.original_raw)?;
                for opt in &mut options {
                    let restored = unmask_text(&opt.text, &task.replacements);
                    let core_text = if task.apply_auto_space {
                        spacing::insert_spaces(None, &restored)
                    } else {
                        restored
                    };
                    opt.text = format!("{}{core_text}{}", task.leading_ws, task.trailing_ws);
                }
                if options.len() > 1 {
                    self.switchless.pending_polish = Some(PendingPolishSelection {
                        original_raw: task.original_raw.clone(),
                        original_utf16_len: task.original_utf16_len,
                        from_selection: task.from_selection,
                        options: options.clone(),
                    });
                    return Ok(SwitchlessApplyOutcome {
                        action: SwitchlessActionKind::Polish,
                        replace_utf16_len: task.original_utf16_len,
                        expected_original: task.original_raw,
                        commit_text: String::new(),
                        from_selection: task.from_selection,
                        can_revert: self.switchless.revert.is_some(),
                        polish_options: options,
                        explanation: None,
                        reply_options: Vec::new(),
                    });
                }
                // Single-option fallback when a small model omitted `<<<ALT>>>`.
                let final_text = options.remove(0).text;
                self.learn(&final_text);
                self.record_switchless_commit(&final_text, None);
                self.switchless.record_voice_sample(&final_text);
                self.switchless
                    .record_revert(task.original_raw.clone(), final_text.clone());
                self.switchless.clear_draft(true);
                return Ok(SwitchlessApplyOutcome {
                    action: SwitchlessActionKind::Polish,
                    replace_utf16_len: task.original_utf16_len,
                    expected_original: task.original_raw,
                    commit_text: final_text,
                    from_selection: task.from_selection,
                    can_revert: true,
                    polish_options: Vec::new(),
                    explanation: None,
                    reply_options: Vec::new(),
                });
            }
            SwitchlessActionKind::Translate => {
                let cleaned = extract_and_clean_response(raw_response, &task.original_raw)?;
                let restored = unmask_text(&cleaned, &task.replacements);
                let core_text = if task.apply_auto_space {
                    spacing::insert_spaces(None, &restored)
                } else {
                    restored
                };
                let final_text = format!("{}{core_text}{}", task.leading_ws, task.trailing_ws);
                return Ok(SwitchlessApplyOutcome {
                    action: SwitchlessActionKind::Translate,
                    replace_utf16_len: task.original_utf16_len,
                    expected_original: task.original_raw,
                    commit_text: final_text,
                    from_selection: task.from_selection,
                    can_revert: self.switchless.revert.is_some(),
                    polish_options: Vec::new(),
                    explanation: None,
                    reply_options: Vec::new(),
                });
            }
            SwitchlessActionKind::Convert => {}
        }

        let cleaned = extract_and_clean_response(raw_response, &task.original_raw)?;
        let restored = unmask_text(&cleaned, &task.replacements);
        let core_text = if task.apply_auto_space {
            spacing::insert_spaces(None, &restored)
        } else {
            restored
        };
        let final_text = format!("{}{core_text}{}", task.leading_ws, task.trailing_ws);
        self.learn(&core_text);
        self.record_switchless_commit(&core_text, None);
        self.switchless.record_voice_sample(&core_text);
        self.switchless
            .record_revert(task.original_raw.clone(), final_text.clone());
        self.switchless.clear_draft(true);

        Ok(SwitchlessApplyOutcome {
            action: SwitchlessActionKind::Convert,
            replace_utf16_len: task.original_utf16_len,
            expected_original: task.original_raw,
            commit_text: final_text,
            from_selection: task.from_selection,
            can_revert: true,
            polish_options: Vec::new(),
            explanation: None,
            reply_options: Vec::new(),
        })
    }

    /// Cancel an in-flight BYOK request without discarding the user's draft.
    pub fn switchless_cancel_remote(&mut self, request_id: Option<u64>) -> bool {
        match (&self.switchless.pending_byok, request_id) {
            (Some(task), Some(id)) if task.request_id == id => {
                self.switchless.pending_byok = None;
                true
            }
            (Some(_), None) => {
                self.switchless.pending_byok = None;
                true
            }
            _ => false,
        }
    }

    /// Pop the last conversion snapshot and return the exact revert instruction.
    pub fn switchless_revert(&mut self) -> Option<SwitchlessRevertOutcome> {
        let rec = self.switchless.revert.take()?;
        // Restore the original ASCII back into Shadow Buffer so the user can
        // immediately edit or re-convert it!
        self.switchless.shadow_buffer = rec.original_raw.clone();
        self.refresh_switchless_preview();
        Some(SwitchlessRevertOutcome {
            replace_utf16_len: rec.committed_utf16_len,
            expected_committed: rec.committed_text,
            restore_text: rec.original_raw,
            can_revert: false,
        })
    }

    fn record_switchless_commit(&mut self, text: &str, preferred: Option<bool>) {
        let Some(stats) = self.stats.clone() else {
            return;
        };
        let chars = text.chars().filter(|ch| !ch.is_whitespace()).count() as u64;
        if chars > 0 {
            stats.record_commit(chars, preferred);
            self.run.add_chars(chars);
        }
    }

    // -----------------------------------------------------------------------
    // Moran Shuangpin interactive key processor
    // -----------------------------------------------------------------------

    fn refresh_shuangpin(&mut self) {
        let context = self.commit_context.clone();
        let config = self.config;
        let preedit_py = config.code_type == CodeType::Quanpin || config.shuangpin_preedit_pinyin;
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.cursor_pos = sp.cursor_pos.min(self.input_buffer.len());
            sp.refresh(&self.input_buffer, &context, config);
            self.window = sp
                .sp_window
                .iter()
                .map(|c| c.to_wire(preedit_py))
                .collect();
        }
        self.page = 0;
        self.focus = 0;
        self.apply_page();
    }

    fn process_shuangpin_key_entry(&mut self, key: u32, modifiers: u32) -> EngineResponse {
        // Pending ASCII punctuation window (`english_punct_after_alnum`).
        let mut flushed_prefix: Option<String> = None;
        if let Some(p) = self.pending_punct.take() {
            if modifiers == 0 && key == KEY_BACKSPACE {
                return self.response(true, None);
            }
            if modifiers == 0
                && self.config.ascii_punct == 1
                && self.config.english_punct_after_alnum
                && u8::try_from(key).ok() == Some(p)
                && punct::is_correctable(p)
            {
                let text = punct::map(p, &mut self.quotes).map(str::to_owned);
                return self.response(true, text);
            }
            flushed_prefix = Some(char::from(p).to_string());
            self.last_char = Some(char::from(p));
        }

        self.process_shuangpin_key(key, modifiers, flushed_prefix)
    }

    fn prepend_commit(prefix: Option<String>, commit: Option<String>) -> Option<String> {
        match (prefix, commit) {
            (Some(mut p), Some(c)) => {
                p.push_str(&c);
                Some(p)
            }
            (Some(p), None) => Some(p),
            (None, c) => c,
        }
    }

    fn process_shuangpin_key(
        &mut self,
        key: u32,
        modifiers: u32,
        prefix: Option<String>,
    ) -> EngineResponse {
        let ctrl = (modifiers & MOD_CTRL) != 0;
        let shift = (modifiers & MOD_SHIFT) != 0;
        let alt_or_super = (modifiers & (MOD_ALT | MOD_SUPER)) != 0;

        // 1. Handle staged idle `;` quick-symbol 2nd key.
        let quick_pending = self
            .sp_composer
            .as_ref()
            .is_some_and(|sp| sp.quick_symbol_pending);
        if quick_pending {
            let last_committed = {
                let sp = self.sp_composer.as_mut().unwrap();
                sp.quick_symbol_pending = false;
                sp.last_committed.clone()
            };
            if key == KEY_ESCAPE || key == KEY_BACKSPACE {
                return self.response(true, prefix);
            }
            if key == KEY_SPACE || key == KEY_ENTER {
                let semi = if self.config.ascii_punct == 1 { "；" } else { ";" };
                return self.response(true, Self::prepend_commit(prefix, Some(semi.to_owned())));
            }
            if let Ok(b) = u8::try_from(key) {
                if (33..=126).contains(&b) {
                    let lower = b.to_ascii_lowercase();
                    if let Some(sym) = sp_special::lookup_quick_symbol(lower, &last_committed) {
                        if lower != b'd' {
                            if let Some(sp) = self.sp_composer.as_mut() {
                                sp.last_committed = sym.clone();
                            }
                        }
                        return self.response(true, Self::prepend_commit(prefix, Some(sym)));
                    }
                    let lead = if self.config.ascii_punct == 1 { "；" } else { ";" };
                    return self.response(
                        true,
                        Self::prepend_commit(prefix, Some(format!("{lead}{}", char::from(b)))),
                    );
                }
            }
            return self.response(true, prefix);
        }

        let is_composing = !self.input_buffer.is_empty()
            || self
                .sp_composer
                .as_ref()
                .is_some_and(|sp| !sp.confirmed.is_empty());

        if alt_or_super {
            return self.response(false, prefix);
        }

        // 2. Idle state (no composition in progress).
        if !is_composing {
            if key == KEY_BACKSPACE && !ctrl && !shift {
                self.handle_idle_backspace_undo();
            } else if key != 0 {
                self.last_lex_undo = None;
            }
            if ctrl {
                // Never hijack host Ctrl shortcuts when idle!
                return self.response(false, prefix);
            }
            if key == u32::from(b';')
                && self.config.shuangpin_quick_symbols
                && self.config.ascii_punct == 1
            {
                if let Some(sp) = self.sp_composer.as_mut() {
                    sp.quick_symbol_pending = true;
                }
                return self.response(true, prefix);
            }
            if key == u32::from(b'`') {
                self.input_buffer.push('`');
                if let Some(sp) = self.sp_composer.as_mut() {
                    sp.cursor_pos = 1;
                }
                self.refresh_shuangpin();
                return self.response(true, prefix);
            }
            if key == u32::from(b'/')
                && self.config.ascii_punct == 1
                && !(self.config.english_punct_after_alnum
                    && self.last_char.is_some_and(spacing::is_latin_or_digit))
            {
                self.input_buffer.push('/');
                if let Some(sp) = self.sp_composer.as_mut() {
                    sp.cursor_pos = 1;
                }
                self.refresh_shuangpin();
                return self.response(true, prefix);
            }
            if let Ok(b) = u8::try_from(key) {
                if b.is_ascii_lowercase() {
                    self.input_buffer.push(char::from(b));
                    if let Some(sp) = self.sp_composer.as_mut() {
                        sp.cursor_pos = 1;
                    }
                    self.refresh_shuangpin();
                    return self.response(true, prefix);
                }
                if b.is_ascii_uppercase()
                    && !self.last_char.is_some_and(|c| c.is_ascii_uppercase())
                    && (matches!(b, b'S' | b'U' | b'N') || self.config.shuangpin_english)
                {
                    self.input_buffer.push(char::from(b));
                    if let Some(sp) = self.sp_composer.as_mut() {
                        sp.cursor_pos = 1;
                    }
                    self.refresh_shuangpin();
                    return self.response(true, prefix);
                }
            }
            // Standard idle punctuation, english_punct_after_alnum, auto_space, and Pass.
            let decision = Processor::decide(
                key,
                "",
                0,
                self.config,
                self.last_char,
                None,
                ReverseState::Unsupported,
            );
            return match decision {
                Action::CommitPunct(byte) => match punct::map(byte, &mut self.quotes) {
                    Some(text) => {
                        self.response(true, Self::prepend_commit(prefix, Some(text.to_owned())))
                    }
                    None => self.response(false, prefix),
                },
                Action::HoldPunct(byte) => {
                    self.pending_punct = Some(byte);
                    self.response(true, prefix)
                }
                Action::CommitSpacedAscii(byte) => self.response(
                    true,
                    Self::prepend_commit(prefix, Some(char::from(byte).to_string())),
                ),
                Action::Pass => {
                    if let Some(mut p) = prefix {
                        if let Ok(byte) = u8::try_from(key) {
                            if (32..=126).contains(&byte) {
                                p.push(char::from(byte));
                                return self.response(true, Some(p));
                            }
                        }
                        self.response(false, Some(p))
                    } else {
                        self.response(false, None)
                    }
                }
                _ => self.response(false, prefix),
            };
        }

        // 3. Composing state — Ctrl shortcuts first.
        if ctrl {
            return self.handle_shuangpin_ctrl(key, shift, prefix);
        }

        // 4. Tab / Shift+Tab syllable cursor jump.
        if key == KEY_TAB {
            let focused_abs = self.page * self.config.page_size + self.focus;
            if let Some(sp) = self.sp_composer.as_mut() {
                sp.cursor_pos = sp.next_tab_cursor(&self.input_buffer, focused_abs, shift);
            }
            return self.response(true, prefix);
        }

        // 5. Escape / Backspace / Enter / Space / Arrows / Paging.
        match key {
            KEY_ESCAPE => {
                self.clear();
                return self.response(true, prefix);
            }
            KEY_BACKSPACE => {
                self.shuangpin_backspace();
                return self.response(true, prefix);
            }
            KEY_ENTER => {
                let confirmed = self
                    .sp_composer
                    .as_ref()
                    .map_or_else(String::new, ShuangpinComposer::confirmed_display);
                let mut raw = confirmed;
                raw.push_str(&self.input_buffer);
                if let Some(sp) = self.sp_composer.as_mut() {
                    if !raw.is_empty() {
                        sp.last_committed = raw.clone();
                    }
                }
                self.clear();
                return self.response(true, Self::prepend_commit(prefix, Some(raw)));
            }
            KEY_SPACE => {
                let confirmed_empty = self
                    .sp_composer
                    .as_ref()
                    .is_none_or(|sp| sp.confirmed.is_empty());
                if confirmed_empty && (self.input_buffer == "`" || self.input_buffer == "/") {
                    let lit = self.input_buffer.clone();
                    self.clear();
                    return self.response(true, Self::prepend_commit(prefix, Some(lit)));
                }
                if !self.candidates.is_empty() {
                    return self.commit_shuangpin_candidate(self.focus, prefix);
                }
                let confirmed = self
                    .sp_composer
                    .as_ref()
                    .map_or_else(String::new, ShuangpinComposer::confirmed_display);
                let mut raw = confirmed;
                raw.push_str(&self.input_buffer);
                self.clear();
                return self.response(true, Self::prepend_commit(prefix, Some(raw)));
            }
            KEY_ARROW_LEFT | KEY_ARROW_RIGHT | KEY_ARROW_UP | KEY_ARROW_DOWN => {
                let prev = (!self.config.vertical_candidates && key == KEY_ARROW_LEFT)
                    || (self.config.vertical_candidates && key == KEY_ARROW_UP);
                let next = (!self.config.vertical_candidates && key == KEY_ARROW_RIGHT)
                    || (self.config.vertical_candidates && key == KEY_ARROW_DOWN);
                if prev && !self.candidates.is_empty() {
                    self.focus = self.focus.saturating_sub(1);
                } else if next {
                    if let Some(last) = self.candidates.len().checked_sub(1) {
                        self.focus = (self.focus + 1).min(last);
                    }
                }
                return self.response(true, prefix);
            }
            KEY_PAGE_UP => {
                if !self.candidates.is_empty() {
                    self.turn_page(PageDirection::Previous);
                }
                return self.response(true, prefix);
            }
            KEY_PAGE_DOWN => {
                if !self.candidates.is_empty() {
                    self.turn_page(PageDirection::Next);
                }
                return self.response(true, prefix);
            }
            _ => {}
        }

        let Ok(byte) = u8::try_from(key) else {
            return self.response(true, prefix);
        };

        // 6. Special numeric / calendar / hex input capture (`S...`, `N...`, `U...`).
        if is_number_mode(&self.input_buffer)
            && (byte.is_ascii_digit() || (byte == b'.' && !self.input_buffer.contains('.')))
        {
            self.shuangpin_insert_byte(byte);
            return self.response(true, prefix);
        }
        if is_calendar_mode(&self.input_buffer)
            && byte.is_ascii_digit()
            && self.input_buffer.len() < 11
        {
            self.shuangpin_insert_byte(byte);
            return self.response(true, prefix);
        }
        if is_unicode_mode(&self.input_buffer)
            && byte.is_ascii_hexdigit()
            && self.input_buffer.len() < 7
        {
            self.shuangpin_insert_byte(byte);
            return self.response(true, prefix);
        }

        // 7. Optional Moran shorthands (`Shift+B/L/Y/V/Q`).
        if self.config.shuangpin_shorthands
            && shift
            && matches!(byte, b'B' | b'L' | b'Y' | b'V' | b'Q')
            && !self.input_buffer.bytes().any(|b| b.is_ascii_uppercase())
            && !self.input_buffer.starts_with('/')
            && !self.input_buffer.starts_with('`')
            && !self.candidates.is_empty()
        {
            let focused_abs = self.page * self.config.page_size + self.focus;
            let expanded = self.sp_composer.as_ref().and_then(|sp| {
                let cand = sp.sp_window.get(focused_abs)?;
                let disp = apply_shorthand(byte, &cand.text, self.config.shuangpin_traditional)?;
                let gen = apply_shorthand(byte, &cand.genuine, false)?;
                let mut full_disp = sp.confirmed_display();
                full_disp.push_str(&disp);
                let mut full_gen = sp.confirmed_genuine();
                full_gen.push_str(&gen);
                Some((full_disp, full_gen))
            });
            if let Some((disp, gen)) = expanded {
                if let Some(sp) = self.sp_composer.as_mut() {
                    sp.last_committed = disp.clone();
                }
                self.pending_choice = Some(self.focus == 0);
                self.clear();
                return self.response_with_learn(
                    true,
                    Self::prepend_commit(prefix, Some(disp)),
                    Some(gen),
                );
            }
        }

        // 8. Smart `;` secondary selection (skipping Emoji on page 1).
        if byte == b';'
            && (self.config.shuangpin_smart_semicolon || self.config.semicolon_quote_select)
            && !self.input_buffer.starts_with('/')
            && !self.input_buffer.starts_with('`')
            && !self.candidates.is_empty()
        {
            let pick = if self.config.shuangpin_smart_semicolon {
                self.sp_composer.as_ref().and_then(|sp| {
                    pick_smart_semicolon(
                        &sp.sp_window,
                        self.page,
                        self.config.page_size,
                        self.candidates.len(),
                    )
                })
            } else {
                Some(1.min(self.candidates.len() - 1))
            };
            if let Some(idx) = pick {
                return self.commit_shuangpin_candidate(idx, prefix);
            }
        }

        // 9. `'` (either 3rd-candidate select when `semicolon_quote_select`, or syllable delimiter).
        if byte == b'\'' {
            if self.config.semicolon_quote_select && !self.candidates.is_empty() {
                let idx = 2.min(self.candidates.len() - 1);
                return self.commit_shuangpin_candidate(idx, prefix);
            }
            if !self.input_buffer.starts_with('/')
                && !self.input_buffer.starts_with('`')
                && self.input_buffer.len() < PINYIN_MAX_QUERY_LEN
            {
                let cur = self
                    .sp_composer
                    .as_ref()
                    .map_or(self.input_buffer.len(), |sp| sp.cursor_pos);
                let prev_is_quote = cur > 0 && self.input_buffer.as_bytes().get(cur - 1) == Some(&b'\'');
                if cur > 0 && !prev_is_quote {
                    self.shuangpin_insert_byte(b'\'');
                }
                return self.response(true, prefix);
            }
        }

        // 10. `/` inside composition (`YYXX/`, `YYX/`, `codeA//codeB`, English space & `/add`).
        if byte == b'/' && self.input_buffer.len() < PINYIN_MAX_QUERY_LEN {
            self.shuangpin_insert_byte(b'/');
            return self.response(true, prefix);
        }

        // 11. `` ` `` inside composition (wildcard reverse lookup / Quanpin inline aux).
        let max_tick_buf = if self.config.code_type == CodeType::Quanpin {
            PINYIN_MAX_QUERY_LEN.saturating_sub(1)
        } else {
            4
        };
        if byte == b'`'
            && self.input_buffer.len() <= max_tick_buf
            && !self.input_buffer.contains('/')
            && !is_number_mode(&self.input_buffer)
            && !is_calendar_mode(&self.input_buffer)
            && !is_unicode_mode(&self.input_buffer)
        {
            self.shuangpin_insert_byte(b'`');
            return self.response(true, prefix);
        }

        // 12. Letters (`a-z`, or `A-Z` when English mixing is enabled).
        if byte.is_ascii_lowercase() {
            if self.input_buffer.len() < PINYIN_MAX_QUERY_LEN {
                self.shuangpin_insert_byte(byte);
            }
            return self.response(true, prefix);
        }
        if byte.is_ascii_uppercase() && self.config.shuangpin_english {
            let is_qp = self.config.code_type == CodeType::Quanpin;
            let is_forced_single =
                crate::shuangpin::composer::is_hybrid_slash_single(&self.input_buffer, is_qp);
            let already_english = self.input_buffer.bytes().any(|b| b.is_ascii_uppercase())
                || (self.input_buffer.contains('/') && !is_forced_single);
            let matches_mixed_english = !already_english
                && !self.input_buffer.contains('`')
                && !self.input_buffer.contains('\'')
                && self.sp_composer.as_ref().is_some_and(|sp| {
                    let pos = sp.cursor_pos.min(self.input_buffer.len());
                    let mut probe = self.input_buffer.clone();
                    probe.insert(pos, char::from(byte));
                    !sp_special::translate_english(
                        &probe,
                        &sp.engine.assets,
                        crate::shuangpin::SP_WINDOW_LIMIT,
                    )
                    .is_empty()
                });
            if already_english || matches_mixed_english {
                if self.input_buffer.len() < PINYIN_MAX_QUERY_LEN {
                    self.shuangpin_insert_byte(byte);
                }
                return self.response(true, prefix);
            }
        }

        // 13. Digit selection (`1`..=`9`).
        if (b'1'..=b'9').contains(&byte) {
            let idx = usize::from(byte - b'1');
            if idx < self.candidates.len().min(self.config.page_size) {
                return self.commit_shuangpin_candidate(idx, prefix);
            }
            return self.response(true, prefix);
        }

        // 14. Mapped Chinese punctuation while composing: commit focused + punctuation.
        if self.config.ascii_punct == 1 && punct::is_mapped(byte) {
            let Some(punctuation) = punct::map(byte, &mut self.quotes) else {
                return self.response(true, prefix);
            };
            return self.commit_shuangpin_focused_with_suffix(punctuation, prefix);
        }

        // 15. Unmapped printable symbol or uppercase letter (when English off):
        // top-commit focused candidate + literal ASCII so it never jumps ahead
        // of uncommitted text.
        if punct::is_symbol(byte) || byte.is_ascii_uppercase() {
            let mut buf = [0u8; 4];
            let suffix = char::from(byte).encode_utf8(&mut buf);
            return self.commit_shuangpin_focused_with_suffix(suffix, prefix);
        }

        self.response(true, prefix)
    }

    fn commit_shuangpin_focused_with_suffix(
        &mut self,
        suffix: &str,
        prefix: Option<String>,
    ) -> EngineResponse {
        let focused_abs = self.page * self.config.page_size + self.focus;
        let (mut disp, mut gen, is_first, segments_to_learn) = if let Some(sp) = self.sp_composer.as_ref() {
            let mut d = sp.confirmed_display();
            let mut g = sp.confirmed_genuine();
            let mut segs = sp.confirmed.clone();
            if let Some(cand) = sp.sp_window.get(focused_abs).or_else(|| sp.sp_window.first()) {
                d.push_str(&cand.text);
                g.push_str(&cand.genuine);
                segs.push(ConfirmedSegment {
                    text: cand.text.clone(),
                    genuine: cand.genuine.clone(),
                    raw_consumed: self.input_buffer.clone(),
                    tail_aux_stripped: String::new(),
                    last_token_had_aux: cand.last_token_had_aux,
                    aux_stolen: false,
                    stolen_aux_byte: None,
                    py_syllables: extract_canonical_syllables(&cand.py_split),
                    selected_rank: focused_abs + 1,
                    source: cand.source,
                    had_aux: cand.last_token_had_aux
                        || cand.strip_tail_aux > 0
                        || matches!(cand.source, CandSource::AuxMatched | CandSource::WordFilter),
                });
                (d, g, Some(self.focus == 0), segs)
            } else {
                d.push_str(&self.input_buffer);
                g.push_str(&self.input_buffer);
                (d, g, None, Vec::new())
            }
        } else {
            (self.input_buffer.clone(), self.input_buffer.clone(), None, Vec::new())
        };
        disp.push_str(suffix);
        gen.push_str(suffix);
        let remembered = if self.config.auto_space {
            spacing::insert_spaces(None, &disp)
        } else {
            disp.clone()
        };
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.last_committed = remembered;
        }
        self.pending_choice = is_first;
        // Punctuation/ASCII suffix commits also teach the user lexicon, without
        // arming Backspace undo (first Backspace deletes the suffix, not the word).
        self.record_user_lexicon_segments(&segments_to_learn, false);
        self.clear();
        self.response_with_learn(
            true,
            Self::prepend_commit(prefix, Some(disp)),
            Some(gen),
        )
    }

    fn handle_shuangpin_ctrl(
        &mut self,
        key: u32,
        shift: bool,
        prefix: Option<String>,
    ) -> EngineResponse {
        let lower = u8::try_from(key).map(|b| b.to_ascii_lowercase()).unwrap_or(0);
        let focused_abs = self.page * self.config.page_size + self.focus;

        match lower {
            b'l' => {
                // First try aux-steal if there is a confirmed segment with stealable/stolen aux.
                let stolen = self
                    .sp_composer
                    .as_mut()
                    .is_some_and(|sp| sp.try_steal_or_return_aux(&mut self.input_buffer));
                if stolen {
                    self.refresh_shuangpin();
                    return self.response(true, prefix);
                }
                // Otherwise rotate explicit `'` segmentation on active `input_buffer`.
                let is_qp = self.config.code_type == CodeType::Quanpin;
                let rotated = self.sp_composer.as_ref().and_then(|sp| {
                    rotate_segmentation(&self.input_buffer, sp.sp_window.get(focused_abs), is_qp)
                });
                if let Some(next_buf) = rotated {
                    self.input_buffer = next_buf;
                    if let Some(sp) = self.sp_composer.as_mut() {
                        sp.cursor_pos = self.input_buffer.len();
                    }
                    self.refresh_shuangpin();
                }
                self.response(true, prefix)
            }
            b'o' => {
                if let Some(sp) = self.sp_composer.as_mut() {
                    if sp.try_steal_or_return_aux(&mut self.input_buffer) {
                        self.refresh_shuangpin();
                    }
                }
                self.response(true, prefix)
            }
            b't' if self.config.shuangpin_pin_enable => {
                let clean: String = self.input_buffer.chars().filter(|&c| c != '\'').collect();
                if !clean.is_empty() {
                    let target = self
                        .sp_composer
                        .as_ref()
                        .and_then(|sp| sp.sp_window.get(focused_abs).map(|c| c.genuine.clone()));
                    if let (Some(sp), Some(text)) = (self.sp_composer.as_ref(), target) {
                        sp.engine.assets.pins.toggle_pin(&clean, &text);
                        self.refresh_shuangpin();
                    }
                }
                self.response(true, prefix)
            }
            b'-' if self.config.shuangpin_pin_enable => {
                let clean: String = self.input_buffer.chars().filter(|&c| c != '\'').collect();
                let new_idx = self.sp_composer.as_ref().and_then(|sp| {
                    let cand = sp.sp_window.get(focused_abs)?;
                    sp.engine.assets.pins.move_up(&clean, &cand.genuine)
                });
                if let Some(idx) = new_idx {
                    self.refresh_shuangpin();
                    self.focus_abs_index(idx);
                }
                self.response(true, prefix)
            }
            b'=' | b'+' if self.config.shuangpin_pin_enable => {
                let clean: String = self.input_buffer.chars().filter(|&c| c != '\'').collect();
                let new_idx = self.sp_composer.as_ref().and_then(|sp| {
                    let cand = sp.sp_window.get(focused_abs)?;
                    sp.engine.assets.pins.move_down(&clean, &cand.genuine)
                });
                if let Some(idx) = new_idx {
                    self.refresh_shuangpin();
                    self.focus_abs_index(idx);
                }
                self.response(true, prefix)
            }
            b'k' => {
                let deleted_en = self.sp_composer.as_ref().is_some_and(|sp| {
                    sp.sp_window.get(focused_abs).is_some_and(|c| {
                        matches!(c.source, CandSource::English | CandSource::EnglishNewWord)
                            && sp.engine.assets.english_user.delete(&c.text)
                    })
                });
                let deleted_zh = if deleted_en {
                    false
                } else {
                    self.delete_focused_user_lexicon_entry(focused_abs)
                };
                if deleted_en || deleted_zh {
                    self.refresh_shuangpin();
                }
                self.response(true, prefix)
            }
            b'i' => {
                self.config.shuangpin_chaifen = !self.config.shuangpin_chaifen;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b'.' => {
                self.config.shuangpin_pinyin_hint = !self.config.shuangpin_pinyin_hint;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b'u' => {
                self.config.shuangpin_unicode_hint = !self.config.shuangpin_unicode_hint;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b's' => {
                self.config.shuangpin_traditional = !self.config.shuangpin_traditional;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b'q' => {
                self.config.shuangpin_emoji = !self.config.shuangpin_emoji;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b'x' => {
                self.config.shuangpin_inflexible = !self.config.shuangpin_inflexible;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            b'g' if shift => {
                self.config.shuangpin_extended_charset = !self.config.shuangpin_extended_charset;
                self.refresh_shuangpin();
                self.response(true, prefix)
            }
            _ => self.response(true, prefix),
        }
    }

    fn focus_abs_index(&mut self, abs_idx: usize) {
        let size = self.config.page_size;
        self.page = abs_idx / size;
        self.focus = abs_idx % size;
        self.apply_page();
    }

    fn shuangpin_insert_byte(&mut self, byte: u8) {
        let pos = self
            .sp_composer
            .as_ref()
            .map_or(self.input_buffer.len(), |sp| sp.cursor_pos)
            .min(self.input_buffer.len());
        self.input_buffer.insert(pos, char::from(byte));
        if let Some(sp) = self.sp_composer.as_mut() {
            sp.cursor_pos = pos + 1;
        }
        self.refresh_shuangpin();
    }

    fn shuangpin_backspace(&mut self) {
        let pos = self
            .sp_composer
            .as_ref()
            .map_or(self.input_buffer.len(), |sp| sp.cursor_pos)
            .min(self.input_buffer.len());
        if pos > 0 {
            self.input_buffer.remove(pos - 1);
            if let Some(sp) = self.sp_composer.as_mut() {
                sp.cursor_pos = pos - 1;
            }
            self.refresh_shuangpin();
            return;
        }
        // Cursor is at 0: unconfirm the previous segment if any!
        let popped = self
            .sp_composer
            .as_mut()
            .and_then(|sp| sp.confirmed.pop());
        if let Some(seg) = popped {
            if seg.aux_stolen {
                if let Some(b) = seg.stolen_aux_byte {
                    if self.input_buffer.as_bytes().first().copied() == Some(b) {
                        self.input_buffer.remove(0);
                    }
                }
            }
            let restored_cursor = if self.input_buffer.is_empty() && seg.tail_aux_stripped.is_empty()
            {
                seg.raw_consumed.len()
            } else {
                seg.raw_consumed.len()
            };
            let mut next_buf = seg.raw_consumed;
            next_buf.push_str(&self.input_buffer);
            next_buf.push_str(&seg.tail_aux_stripped);
            self.input_buffer = next_buf;
            if let Some(sp) = self.sp_composer.as_mut() {
                sp.cursor_pos = if self.input_buffer.len() == restored_cursor {
                    self.input_buffer.len()
                } else {
                    restored_cursor
                };
            }
            self.refresh_shuangpin();
        }
    }

    fn commit_shuangpin_candidate(
        &mut self,
        page_index: usize,
        prefix: Option<String>,
    ) -> EngineResponse {
        let abs_idx = self.page * self.config.page_size + page_index;
        let Some(cand) = self
            .sp_composer
            .as_ref()
            .and_then(|sp| sp.sp_window.get(abs_idx).cloned())
        else {
            return self.response(true, prefix);
        };

        // Record English user words when selected.
        if matches!(cand.source, CandSource::English | CandSource::EnglishNewWord) {
            if let Some(sp) = self.sp_composer.as_ref() {
                sp.engine.assets.english_user.record(&cand.text);
            }
        }

        // Panacea `codeA//codeB` handling: consume from `codeB`, and when finished, pin under `codeA`.
        if self.config.shuangpin_pin_enable {
            if let Some((pin_code_s, query_s)) = sp_special::split_panacea(&self.input_buffer) {
                let pin_code = pin_code_s.to_owned();
                let query = query_s.to_owned();
                let consume = cand.consumed_bytes.min(query.len());
                let raw_consumed = query[..consume].to_owned();
                let rest = query[consume..].to_owned();
                if let Some(sp) = self.sp_composer.as_mut() {
                    sp.confirmed.push(ConfirmedSegment {
                        text: cand.text.clone(),
                        genuine: cand.genuine.clone(),
                        raw_consumed,
                        tail_aux_stripped: String::new(),
                        last_token_had_aux: cand.last_token_had_aux,
                        aux_stolen: false,
                        stolen_aux_byte: None,
                        py_syllables: extract_canonical_syllables(&cand.py_split),
                        selected_rank: abs_idx + 1,
                        source: cand.source,
                        had_aux: cand.last_token_had_aux
                            || cand.strip_tail_aux > 0
                            || matches!(cand.source, CandSource::AuxMatched | CandSource::WordFilter),
                    });
                }
                if !rest.is_empty() {
                    self.input_buffer = format!("{pin_code}//{rest}");
                    if let Some(sp) = self.sp_composer.as_mut() {
                        sp.cursor_pos = self.input_buffer.len();
                    }
                    self.refresh_shuangpin();
                    return self.response(true, prefix);
                }
                let (full_disp, full_gen) = {
                    let sp = self.sp_composer.as_mut().unwrap();
                    let d = sp.confirmed_display();
                    let g = sp.confirmed_genuine();
                    if !g.is_empty() {
                        sp.engine.assets.pins.toggle_pin(&pin_code, &g);
                    }
                    sp.last_committed = d.clone();
                    (d, g)
                };
                self.pending_choice = Some(page_index == 0);
                self.clear();
                return self.response_with_learn(
                    true,
                    Self::prepend_commit(prefix, Some(full_disp)),
                    Some(full_gen),
                );
            }
        }

        // Standard progressive selection (supports both Hybrid inline aux and Fushai tail aux strip).
        let mut buf = self.input_buffer.clone();
        let mut tail_aux_stripped = String::new();
        if cand.strip_tail_aux > 0 && cand.strip_tail_aux <= buf.len() {
            let cut = buf.len() - cand.strip_tail_aux;
            tail_aux_stripped = buf.split_off(cut);
        }
        let consume = cand.consumed_bytes.min(buf.len());
        let raw_consumed = buf[..consume].to_owned();
        let rest = buf[consume..].to_owned();

        if let Some(sp) = self.sp_composer.as_mut() {
            sp.confirmed.push(ConfirmedSegment {
                text: cand.text.clone(),
                genuine: cand.genuine.clone(),
                raw_consumed,
                tail_aux_stripped,
                last_token_had_aux: cand.last_token_had_aux,
                aux_stolen: false,
                stolen_aux_byte: None,
                py_syllables: extract_canonical_syllables(&cand.py_split),
                selected_rank: abs_idx + 1,
                source: cand.source,
                had_aux: cand.last_token_had_aux
                    || cand.strip_tail_aux > 0
                    || matches!(cand.source, CandSource::AuxMatched | CandSource::WordFilter),
            });
            sp.word_ijrq.reset();
            sp.aux_priority.reset();
        }

        if !rest.is_empty() {
            self.input_buffer = rest;
            if let Some(sp) = self.sp_composer.as_mut() {
                sp.cursor_pos = self.input_buffer.len();
            }
            self.refresh_shuangpin();
            return self.response(true, prefix);
        }

        let (full_disp, full_gen, segments) = {
            let sp = self.sp_composer.as_mut().unwrap();
            let d = sp.confirmed_display();
            let g = sp.confirmed_genuine();
            let segs = sp.confirmed.clone();
            sp.last_committed = d.clone();
            (d, g, segs)
        };
        self.pending_choice = Some(page_index == 0);
        self.record_user_lexicon_segments(&segments, true);
        self.clear();
        self.response_with_learn(
            true,
            Self::prepend_commit(prefix, Some(full_disp)),
            Some(full_gen),
        )
    }

    /// Record completed Quanpin/Shuangpin composition segments into the dynamic
    /// [`UserLexicon`]:
    /// - `segments.len() >= 2` (same-composition progressive assembly): creates
    ///   a high-confidence OOV phrase (`2..=6` Han chars) with aligned syllables.
    /// - `segments.len() == 1` (single-step selection): records direct Chinese
    ///   word selections (`1..=6` chars) or short sentence hits (`2..=4` chars),
    ///   never distorting `Fixed` quick codes or `Pinned` overrides.
    fn record_user_lexicon_segments(&mut self, segments: &[ConfirmedSegment], arm_undo: bool) {
        self.last_lex_undo = None;
        let Some(ulex) = self.user_lexicon.clone() else {
            return;
        };
        if segments.is_empty() {
            return;
        }

        let is_learnable_source = |src: CandSource| {
            matches!(
                src,
                CandSource::Smart
                    | CandSource::Sentence
                    | CandSource::AuxMatched
                    | CandSource::WordFilter
            )
        };

        let token = if segments.len() >= 2 {
            // High-confidence same-composition progressive assembly (e.g.
            // `lingbai` -> pick `灵` then `摆` -> learns `(ling bai, 灵摆)`).
            let all_chinese = segments.iter().all(|s| is_learnable_source(s.source));
            if all_chinese {
                let mut text = String::new();
                let mut syls: Vec<String> = Vec::new();
                for seg in segments {
                    text.push_str(&seg.genuine);
                    syls.extend(seg.py_syllables.iter().cloned());
                }
                let char_len = text.chars().count();
                let all_han = text.chars().all(is_han_scalar);
                if all_han && (2..=6).contains(&char_len) && syls.len() == char_len {
                    if let Some(key) = user_lexicon::pack_syllable_slice(&syls) {
                        ulex.record(key, &text, RecordIntent::AssembledOov)
                    } else {
                        ulex.advance_tick(1);
                        None
                    }
                } else {
                    ulex.advance_tick(1);
                    None
                }
            } else {
                ulex.advance_tick(1);
                None
            }
        } else {
            let seg = &segments[0];
            if !is_learnable_source(seg.source) {
                ulex.advance_tick(1);
                None
            } else {
                let char_len = seg.genuine.chars().count();
                let all_han = seg.genuine.chars().all(is_han_scalar);
                let max_len = if seg.source == CandSource::Sentence { 4 } else { 6 };
                let min_len = if seg.source == CandSource::Sentence { 2 } else { 1 };
                if all_han
                    && (min_len..=max_len).contains(&char_len)
                    && seg.py_syllables.len() == char_len
                {
                    if let Some(key) = user_lexicon::pack_syllable_slice(&seg.py_syllables) {
                        let intent = if seg.source == CandSource::Sentence {
                            RecordIntent::SentenceEdge
                        } else if seg.had_aux || seg.selected_rank >= 4 {
                            RecordIntent::ExplicitDeep
                        } else if seg.selected_rank >= 2 {
                            RecordIntent::ExplicitNear
                        } else {
                            RecordIntent::PassiveTop1
                        };
                        ulex.record(key, &seg.genuine, intent)
                    } else {
                        ulex.advance_tick(1);
                        None
                    }
                } else {
                    ulex.advance_tick(1);
                    None
                }
            }
        };

        if arm_undo {
            if let Some(tok) = token {
                self.last_lex_undo = Some((tok, 0));
            }
        }
        ulex.save_if_due();
    }

    /// Observe an idle Backspace keystroke: if it completes deleting the exact
    /// length of a just-committed word within [`UNDO_WINDOW_SECS`], roll back
    /// that commit's learning delta in [`UserLexicon`].
    fn handle_idle_backspace_undo(&mut self) {
        let should_rollback = match self.last_lex_undo.as_mut() {
            Some((token, seen)) => {
                if token.committed_at.elapsed() > Duration::from_secs(UNDO_WINDOW_SECS) {
                    self.last_lex_undo = None;
                    return;
                }
                *seen += 1;
                *seen >= token.char_len
            }
            None => return,
        };
        if should_rollback {
            if let Some((token, _)) = self.last_lex_undo.take() {
                if let Some(ulex) = self.user_lexicon.as_ref() {
                    if ulex.rollback(&token) {
                        ulex.save_if_due();
                    }
                }
            }
        }
    }

    /// `Ctrl+K` deletion for Chinese user lexicon entries: removes an OOV user
    /// phrase or resets a boosted built-in word back to its built-in prior.
    fn delete_focused_user_lexicon_entry(&self, focused_abs: usize) -> bool {
        let Some(ulex) = self.user_lexicon.as_ref() else {
            return false;
        };
        let Some(cand) = self
            .sp_composer
            .as_ref()
            .and_then(|sp| sp.sp_window.get(focused_abs))
        else {
            return false;
        };
        if cand.genuine.is_empty()
            || matches!(
                cand.source,
                CandSource::Pinned
                    | CandSource::Fixed
                    | CandSource::Special
                    | CandSource::Reverse
                    | CandSource::Emoji
                    | CandSource::English
                    | CandSource::EnglishNewWord
            )
        {
            return false;
        }
        let syls = extract_canonical_syllables(&cand.py_split);
        let key = if syls.len() == cand.genuine.chars().count() {
            user_lexicon::pack_syllable_slice(&syls)
        } else {
            None
        };
        if let Some(k) = key {
            if ulex.delete_word(Some(k), &cand.genuine) {
                return true;
            }
        }
        ulex.delete_word(None, &cand.genuine)
    }
}

/// Extract clean canonical pinyin syllables from a candidate's `py_split`
/// (stripping Moran `[aux]`, `` ` ``, `°`, and `/` markers).
fn extract_canonical_syllables(py_split: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in py_split.split_ascii_whitespace() {
        let head = part
            .split('[')
            .next()
            .unwrap_or("")
            .trim_end_matches(['`', '°', '/']);
        if head.is_empty() {
            continue;
        }
        let canon = crate::pinyin::syllables::canonical(head);
        if crate::pinyin::syllables::is_syllable_text(canon) {
            out.push(canon.to_owned());
        }
    }
    out
}

#[inline]
fn is_han_scalar(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
    )
}

fn is_number_mode(buf: &str) -> bool {
    buf.starts_with('S') && buf.as_bytes()[1..].iter().all(|b| b.is_ascii_digit() || *b == b'.')
}

fn is_calendar_mode(buf: &str) -> bool {
    buf.starts_with('N') && buf.as_bytes()[1..].iter().all(|b| b.is_ascii_digit())
}

fn is_unicode_mode(buf: &str) -> bool {
    buf.starts_with('U') && buf.as_bytes()[1..].iter().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::user_ngram::{UserNgramQuery, UserNgramScope};
    use crate::{
        KEY_ARROW_DOWN, KEY_ARROW_LEFT, KEY_ARROW_RIGHT, KEY_ARROW_UP, KEY_BACKSPACE, KEY_ENTER,
        KEY_ESCAPE, KEY_PAGE_DOWN, KEY_PAGE_UP, KEY_SPACE, MAX_CANDIDATES, MAX_CODE_LEN,
    };

    /// The shipped whole-sentence model, when this machine has it; the pinyin
    /// sentence tests skip without it, exactly like the 形码整句 ones.
    pub(crate) fn shipped_model() -> Option<Arc<crate::ngram::NgramModel>> {
        let path = crate::ngram::find_model_path()?;
        match crate::ngram::NgramModel::load(path) {
            Ok(model) => Some(Arc::new(model)),
            Err(e) => {
                eprintln!("session test: skipped ({e})");
                None
            }
        }
    }

    const SAMPLE: &str = "a\t工\t100\n\
                          a\t戈\t90\n\
                          aa\t式\t100\n\
                          ad\t匿\t100\n\
                          g\t王\t100\n\
                          gg\t五\t100\n";

    /// Same words reachable from longer encodings, which is what produced the
    /// candidate window that showed keys 2, 3 and 5 with 1 and 4 blank.
    const REPEATED_TEXT: &str = "a\t工\t100\n\
                                 a\t戈\t90\n\
                                 aa\t式\t100\n\
                                 aaa\t工\t100\n\
                                 aaaa\t工\t100\n\
                                 aaaa\t㠭\t80\n\
                                 ad\t匿\t100\n";

    const KEY_A: u32 = 97;
    const KEY_G: u32 = 103;
    const KEY_Q: u32 = 113;
    const KEY_1: u32 = 49;
    const KEY_2: u32 = 50;
    const KEY_3: u32 = 51;
    const KEY_9: u32 = 57;

    fn session() -> Session {
        Session::new(Arc::new(
            Dictionary::parse_str(SAMPLE).expect("sample parses"),
        ))
    }

    /// The flow required by SPEC: `a` -> `Backspace` -> `a` -> `Space`
    /// must commit "工" and leave the session idle.
    #[test]
    fn retype_after_backspace_then_space_commits_first_candidate() {
        let mut s = session();

        let r = s.process_key(KEY_A);
        assert!(r.handled);
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "a");
        assert_eq!(r.candidates[0], Candidate::new("工", ""));

        let r = s.process_key(KEY_BACKSPACE);
        assert!(r.handled);
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());

        let r = s.process_key(KEY_A);
        assert!(r.handled);
        assert_eq!(r.preedit, "a");
        assert_eq!(r.candidates[0].text, "工");

        let r = s.process_key(KEY_SPACE);
        assert!(r.handled);
        assert_eq!(r.commit_text.as_deref(), Some("工"));
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());

        // Idle again: space now belongs to the application.
        let r = s.process_key(KEY_SPACE);
        assert!(!r.handled);
        assert!(r.commit_text.is_none());
    }

    #[test]
    fn idle_passes_through_non_letters() {
        let mut s = session();
        for key in [
            KEY_SPACE,
            KEY_BACKSPACE,
            KEY_ENTER,
            KEY_ESCAPE,
            KEY_1,
            KEY_9,
            KEY_ARROW_LEFT,
            KEY_ARROW_RIGHT,
            KEY_ARROW_UP,
            KEY_ARROW_DOWN,
            b'-' as u32,
            b',' as u32,
            b'"' as u32,
        ] {
            let r = s.process_key(key);
            assert!(!r.handled, "idle key {key} must pass through");
            assert!(r.commit_text.is_none());
            assert_eq!(r.preedit, "");
            assert!(r.candidates.is_empty());
        }
    }

    #[test]
    fn idle_letter_opens_composition_with_prefix_comments() {
        let mut s = session();
        let r = s.process_key(KEY_A);
        assert!(r.handled);
        assert_eq!(
            r.candidates,
            vec![
                Candidate::new("工", ""),
                Candidate::new("戈", ""),
                Candidate::new("式", "~a"),
                Candidate::new("匿", "~d"),
            ]
        );
    }

    /// The candidate list the shell numbers 1..=N must contain each text once,
    /// so a key label always names one word.
    #[test]
    fn candidate_list_offers_each_text_once_and_fills_the_page() {
        let mut s = Session::new(Arc::new(
            Dictionary::parse_str(REPEATED_TEXT).expect("sample parses"),
        ));
        let r = s.process_key(KEY_A);
        let texts: Vec<&str> = r.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["工", "戈", "式", "匿", "㠭"]);
        assert_eq!(
            texts.iter().collect::<std::collections::HashSet<_>>().len(),
            texts.len(),
            "duplicate text in {texts:?}"
        );
    }

    #[test]
    fn letters_keep_narrowing_candidates() {
        let mut s = session();
        s.process_key(KEY_A);
        let r = s.process_key(b'd' as u32);
        assert!(r.handled);
        assert_eq!(r.preedit, "ad");
        assert_eq!(r.candidates, vec![Candidate::new("匿", "")]);
    }

    #[test]
    fn escape_clears_without_committing() {
        let mut s = session();
        s.process_key(KEY_G);
        let r = s.process_key(KEY_ESCAPE);
        assert!(r.handled);
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());
    }

    /// A horizontal candidate row moves its focus with Left/Right; the
    /// vertical pair stays inert, and Space commits whichever entry has the
    /// focus instead of always the first.
    #[test]
    fn horizontal_arrows_focus_and_space_commits_the_focused_candidate() {
        let mut s = session();
        let r = s.process_key(KEY_A);
        assert_eq!(r.focus, 0, "the first candidate starts focused");

        let r = s.process_key(KEY_ARROW_RIGHT);
        assert!(r.handled);
        assert_eq!(r.focus, 1);
        assert_eq!(r.preedit, "a", "moving focus leaves the encoding alone");

        let r = s.process_key(KEY_ARROW_LEFT);
        assert_eq!(r.focus, 0);
        let r = s.process_key(KEY_ARROW_LEFT);
        assert_eq!(r.focus, 0, "focus holds on the first candidate");

        let r = s.process_key(KEY_ARROW_RIGHT);
        assert_eq!(r.focus, 1);
        for key in [KEY_ARROW_UP, KEY_ARROW_DOWN] {
            let r = s.process_key(key);
            assert!(r.handled, "the orthogonal axis is swallowed");
            assert_eq!(r.focus, 1, "and does not move the focus");
        }

        let r = s.process_key(KEY_SPACE);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("戈"),
            "Space commits the focus"
        );
        assert_eq!(r.focus, 0, "a commit resets the focus");
    }

    /// A vertical candidate column swaps the axis: Up/Down move, Left/Right
    /// are swallowed. Moving past the last entry holds there.
    #[test]
    fn vertical_arrows_focus_and_clamp_to_the_page() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                vertical_candidates: true,
                ..Config::default()
            },
        );
        let r = s.process_key(KEY_A);
        assert_eq!(r.candidates.len(), 4);

        let r = s.process_key(KEY_ARROW_DOWN);
        assert_eq!(r.focus, 1);
        let r = s.process_key(KEY_ARROW_UP);
        assert_eq!(r.focus, 0);
        for key in [KEY_ARROW_LEFT, KEY_ARROW_RIGHT] {
            let r = s.process_key(key);
            assert!(r.handled);
            assert_eq!(
                r.focus, 0,
                "the horizontal pair is inert in a vertical column"
            );
        }
        for _ in 0..10 {
            s.process_key(KEY_ARROW_DOWN);
        }
        let r = s.process_key(KEY_SPACE);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("匿"),
            "focus stops on the last candidate"
        );
    }

    /// Any change to the rendered page starts the focus over: a new encoding,
    /// Backspace, and paging all focus the first entry of the new list.
    #[test]
    fn focus_resets_when_the_candidate_page_changes() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                page_size: 2,
                ..Config::default()
            },
        );
        s.process_key(KEY_A);
        assert_eq!(s.process_key(KEY_ARROW_RIGHT).focus, 1);

        let r = s.process_key(b'd' as u32); // "ad" narrows to 匿
        assert_eq!(r.focus, 0);
        assert_eq!(r.candidates[0].text, "匿");

        let r = s.process_key(KEY_BACKSPACE); // back to "a"
        assert_eq!(r.focus, 0);
        assert_eq!(r.candidates[0].text, "工");
        s.process_key(KEY_ARROW_RIGHT);
        let r = s.process_key(KEY_PAGE_DOWN);
        assert_eq!(r.page, 2);
        assert_eq!(r.focus, 0, "turning the page focuses its first candidate");
        assert_eq!(r.candidates[0].text, "式");
    }

    /// The 中文标点 commit shares Space's choice: a focused candidate takes
    /// the punctuation instead of the first entry.
    #[test]
    fn punctuation_follows_the_focused_candidate() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(KEY_A);
        s.process_key(KEY_ARROW_RIGHT);
        let r = s.process_key(b',' as u32);
        assert_eq!(r.commit_text.as_deref(), Some("戈，"));
        assert_eq!(r.preedit, "");
    }

    #[test]
    fn space_without_candidates_commits_raw_encoding() {
        let mut s = session();
        let r = s.process_key(KEY_Q); // 'q' has no entry in the sample
        assert!(r.handled);
        assert_eq!(r.preedit, "q");
        assert!(r.candidates.is_empty());

        let r = s.process_key(KEY_SPACE);
        assert!(r.handled);
        assert_eq!(r.commit_text.as_deref(), Some("q"));

        let r = s.process_key(KEY_SPACE);
        assert!(!r.handled);
    }

    #[test]
    fn digits_select_candidates_by_index() {
        for (digit, expected) in [(KEY_1, "工"), (KEY_2, "戈"), (KEY_3, "式")] {
            let mut s = session();
            s.process_key(KEY_A);
            let r = s.process_key(digit);
            assert!(r.handled, "digit {digit} must be handled");
            assert_eq!(r.commit_text.as_deref(), Some(expected));
            assert_eq!(r.preedit, "");
        }
    }

    #[test]
    fn digit_beyond_candidate_list_is_swallowed() {
        let mut s = session();
        s.process_key(KEY_A);
        s.process_key(b'd' as u32); // "ad" has exactly one candidate: 匿
        let r = s.process_key(KEY_2);
        assert!(r.handled, "a digit with no candidate must be swallowed");
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "ad");
        assert_eq!(r.candidates, vec![Candidate::new("匿", "")]);
        // '9' can never map to a candidate (list is capped at 5): swallowed too.
        let r = s.process_key(KEY_9);
        assert!(r.handled);
        assert_eq!(r.preedit, "ad");
        // The composition survives; space still commits the candidate.
        let r = s.process_key(KEY_SPACE);
        assert_eq!(r.commit_text.as_deref(), Some("匿"));
    }

    #[test]
    fn enter_commits_raw_letters_and_resets() {
        let mut s = session();
        s.process_key(KEY_G);
        s.process_key(KEY_G); // "gg" has candidates, yet Enter commits the letters
        let r = s.process_key(KEY_ENTER);
        assert!(r.handled);
        assert_eq!(r.commit_text.as_deref(), Some("gg"));
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());
    }

    /// `commit_next_code`: the N-th letter commits the first N-1 letters'
    /// candidate and stays in the preedit as the start of the next encoding.
    #[test]
    fn overflow_commits_the_candidate_and_keeps_the_pressing_letter() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                commit_next_code: 3,
                ..Config::default()
            },
        );
        s.process_key(KEY_G);
        let r = s.process_key(KEY_G); // "gg" = 五
        assert_eq!(r.candidates[0].text, "五");

        let r = s.process_key(KEY_A);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("五"),
            "the 3rd letter commits gg"
        );
        assert_eq!(
            r.preedit, "a",
            "the pressing letter starts the next encoding"
        );
        assert_eq!(r.candidates[0].text, "工");

        let r = s.process_key(KEY_SPACE);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("工"),
            "the new encoding types on"
        );
    }

    /// With no candidate behind the full encoding, overflow commits the
    /// letters as typed — the same fallback Space performs.
    #[test]
    fn overflow_without_candidates_commits_raw_letters() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                max_code_len: 4,
                commit_next_code: 5,
                ..Config::default()
            },
        );
        for key in [KEY_G, KEY_G, KEY_G, KEY_G] {
            s.process_key(key);
        }
        let r = s.process_key(KEY_A);
        assert_eq!(r.commit_text.as_deref(), Some("gggg"));
        assert_eq!(r.preedit, "a");
    }

    #[test]
    fn encoding_capped_at_max_code_len() {
        let mut s = session();
        for _ in 0..MAX_CODE_LEN {
            let r = s.process_key(KEY_G);
            assert!(r.handled);
        }
        assert_eq!(s.input_buffer, "gggg");
        let r = s.process_key(KEY_G);
        assert!(r.handled, "a letter over the cap must be swallowed");
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "gggg");
        assert_eq!(s.input_buffer.len(), MAX_CODE_LEN);
        // The full encoding still behaves normally.
        let r = s.process_key(KEY_ENTER);
        assert_eq!(r.commit_text.as_deref(), Some("gggg"));
    }

    #[test]
    fn undefined_keys_are_swallowed_while_composing() {
        let mut s = session();
        s.process_key(KEY_A);
        for key in [b'0' as u32, 0, 0x1000] {
            let r = s.process_key(key);
            assert!(r.handled, "key {key} must be swallowed while composing");
            assert!(r.commit_text.is_none());
            assert_eq!(r.preedit, "a");
            assert!(!r.candidates.is_empty());
        }
        // Printable punctuation in English mode top-commits the focused
        // candidate followed by the ASCII mark and ends the composition.
        let r = s.process_key(b',' as u32);
        assert!(r.handled, "English punctuation mid-composition must top-commit");
        assert_eq!(r.commit_text.as_deref(), Some("工,"));
        assert!(r.preedit.is_empty());
        // Session is now idle: Space passes through to the host.
        let r = s.process_key(KEY_SPACE);
        assert!(!r.handled);
    }

    #[test]
    fn response_json_is_a_stable_contract() {
        let mut s = session();
        s.process_key(KEY_A);
        let r = s.process_key(KEY_SPACE);
        let json = serde_json::to_string(&r).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        for field in [
            "handled",
            "commit_text",
            "replace_text",
            "preedit",
            "code_line",
            "code_in_window",
            "candidates",
            "focus",
            "page",
            "page_count",
        ] {
            assert!(v.get(field).is_some(), "missing field {field} in {json}");
        }
        assert_eq!(v["handled"], serde_json::json!(true));
        assert_eq!(v["commit_text"], serde_json::json!("工"));
        assert_eq!(v["replace_text"], serde_json::Value::Null);
        assert_eq!(v["preedit"], serde_json::json!(""));
        assert_eq!(v["code_line"], serde_json::json!(""));
        assert_eq!(v["code_in_window"], serde_json::json!(false));
        assert_eq!(v["candidates"], serde_json::json!([]));
        assert_eq!(v["focus"], serde_json::json!(0));
        assert_eq!(v["page"], serde_json::json!(0));
        assert_eq!(v["page_count"], serde_json::json!(0));

        let back: EngineResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(back, r);
    }

    /// A custom chain reaches the user without any change to the state
    /// machine, which is the point of the pipeline split.
    #[test]
    fn a_custom_pipeline_drives_the_same_state_machine() {
        struct OnlyStar;
        impl crate::translator::Translator for OnlyStar {
            fn translate(&self, input: &str, _limit: usize) -> Vec<Candidate> {
                if input == "x" {
                    vec![Candidate::new("星", "")]
                } else {
                    Vec::new()
                }
            }
        }
        let pipeline = Pipeline::new(vec![Box::new(OnlyStar)], vec![]);
        let mut s = Session::with_pipeline(pipeline);
        assert_eq!(s.process_key(b'x' as u32).candidates[0].text, "星");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("星"));
    }

    /// A candidate that carries a word-separated code split covering the raw
    /// encoding makes the response's display line that split; a table match
    /// without one shows the raw letters. The page cursor is reported
    /// one-based with the number of pages the window spans.
    #[test]
    fn code_line_is_segmented_and_pages_are_reported() {
        struct Segmented;
        impl crate::translator::Translator for Segmented {
            fn translate(&self, input: &str, _limit: usize) -> Vec<Candidate> {
                if input == "pms" {
                    vec![Candidate {
                        text: "嗨".into(),
                        comment: String::new(),
                        code: "p m s".into(),
                        spans: Vec::new(),
                    }]
                } else {
                    Vec::new()
                }
            }
        }
        let mut s = Session::with_pipeline(Pipeline::new(vec![Box::new(Segmented)], vec![]));
        for key in [b'p' as u32, b'm' as u32, b's' as u32] {
            s.process_key(key);
        }
        let r = s.process_key(b's' as u32); // "pmss": no candidate, raw line
        assert_eq!(r.code_line, "pmss");
        assert_eq!(r.page, 0);
        assert_eq!(r.page_count, 0);

        let r = {
            // A fresh session lands on the candidate again.
            let mut t = Session::with_pipeline(Pipeline::new(vec![Box::new(Segmented)], vec![]));
            for key in [b'p' as u32, b'm' as u32, b's' as u32] {
                t.process_key(key);
            }
            let r = t.process_key(KEY_PAGE_DOWN); // one page only: stays
            assert_eq!(r.code_line, "p m s", "the candidate supplies the split");
            r
        };
        assert_eq!(r.page, 1);
        assert_eq!(r.page_count, 1);

        // A table session has no code split and reports its raw encoding.
        let mut table = session();
        let r = table.process_key(KEY_A);
        assert_eq!(r.code_line, "a");
        assert_eq!(r.page, 1);
        assert_eq!(r.page_count, 1);
    }

    /// The display line belongs to the focused candidate: two decodings of the
    /// same encoding can segment it differently, and moving the focus must
    /// re-segment the preedit while the raw encoding stays untouched.
    #[test]
    fn code_line_follows_the_focused_candidate() {
        struct Split;
        impl crate::translator::Translator for Split {
            fn translate(&self, input: &str, _limit: usize) -> Vec<Candidate> {
                if input == "sbyiv" {
                    vec![
                        Candidate {
                            text: "谥工".into(),
                            comment: String::new(),
                            code: "sby iv".into(),
                            spans: Vec::new(),
                        },
                        Candidate {
                            text: "请杠".into(),
                            comment: String::new(),
                            code: "sb yiv".into(),
                            spans: Vec::new(),
                        },
                    ]
                } else {
                    Vec::new()
                }
            }
        }
        let mut s = Session::with_pipeline(Pipeline::new(vec![Box::new(Split)], vec![]));
        s.set_config(Config {
            max_code_len: 8,
            ..Config::default()
        });
        for key in b"sbyiv" {
            s.process_key(u32::from(*key));
        }
        let r = s.process_key(KEY_ARROW_RIGHT);
        assert_eq!(r.focus, 1);
        assert_eq!(r.preedit, "sbyiv", "the raw encoding is untouched");
        assert_eq!(r.code_line, "sb yiv", "the display line follows the focus");
        let r = s.process_key(KEY_ARROW_LEFT);
        assert_eq!(r.focus, 0);
        assert_eq!(r.code_line, "sby iv");
    }

    /// What the preferences window promises: a smaller page means fewer
    /// rendered candidates and fewer digit keys that reach one.
    #[test]
    fn config_shrinks_the_page_and_the_digit_keys() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                page_size: 2,
                max_code_len: 2,
                ..Config::default()
            },
        );
        let r = s.process_key(KEY_A);
        let texts: Vec<&str> = r.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["工", "戈"]);

        let r = s.process_key(KEY_3);
        assert!(r.handled, "3 is swallowed while the page only has 2 keys");
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "a");

        let r = s.process_key(KEY_2);
        assert_eq!(r.commit_text.as_deref(), Some("戈"));
    }

    /// A config pushed into a live session must reach the next response,
    /// including one typed mid-composition. Shrinking the page to 1 also
    /// proves the paging keys follow the new page size.
    #[test]
    fn set_config_takes_effect_mid_composition() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::new(dict);
        let r = s.process_key(KEY_A);
        assert_eq!(r.candidates.len(), 4);

        s.set_config(Config {
            page_size: 1,
            max_code_len: 1,
            ..Config::default()
        });
        let r = s.process_key(KEY_PAGE_DOWN); // re-renders one page, then turns it
        assert_eq!(r.candidates.len(), 1, "the new page size holds");
        assert_eq!(
            r.candidates[0].text, "戈",
            "= turns to the next 1-candidate page"
        );

        let r = s.process_key(KEY_PAGE_UP);
        assert_eq!(r.candidates[0].text, "工", "- turns back to the first page");

        let r = s.process_key(KEY_G);
        assert_eq!(r.preedit, "a", "the code cap of 1 swallows further letters");
        let r = s.process_key(KEY_1);
        assert_eq!(r.commit_text.as_deref(), Some("工"));
    }

    /// Paging walks the whole window: `-`/`=` move a page, the window resets
    /// to the first page when the encoding changes, and turning past an end
    /// holds there. The fixture is the shipped default scheme (琉璃v1), whose
    /// `d` encoding returns far more candidates than one page.
    #[test]
    fn paging_walks_pages_and_digits_select_within_the_page() {
        let dict = Arc::new(
            Dictionary::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/liuli_v1/liuli_table.txt"
            ))
            .expect("default scheme table must load"),
        );
        let mut s = Session::new(Arc::clone(&dict));

        let first = s.process_key(b'd' as u32);
        assert_eq!(
            first.candidates.len(),
            MAX_CANDIDATES,
            "the first page is full"
        );
        assert_eq!(
            first.candidates[0].text, "的",
            "琉璃v1 ranks 的 first behind d"
        );
        assert_eq!(first.page, 1, "the page cursor is reported one-based");
        assert!(first.page_count > 1, "the window spans more than one page");

        // Digits keep addressing the page the shell renders, never a later one.
        assert_eq!(
            s.process_key(KEY_2).commit_text.as_deref(),
            Some(first.candidates[1].text.as_str())
        );

        let second = {
            let mut t = Session::new(Arc::clone(&dict));
            t.process_key(b'd' as u32);
            t.process_key(KEY_PAGE_DOWN)
        };
        assert_eq!(
            second.candidates.len(),
            MAX_CANDIDATES,
            "the second page is full"
        );
        assert_eq!(second.page, 2, "the page cursor is reported one-based");
        assert_eq!(second.preedit, "d", "paging leaves the encoding untouched");
        assert_ne!(
            second.candidates[0].text, first.candidates[0].text,
            "page 2 shows different candidates"
        );

        // Paging past the first page then back returns to the first page.
        let back = {
            let mut t = Session::new(Arc::clone(&dict));
            t.process_key(b'd' as u32);
            t.process_key(KEY_PAGE_DOWN);
            t.process_key(KEY_PAGE_UP)
        };
        assert_eq!(
            back.candidates, first.candidates,
            "- returns to the first page"
        );

        // `-` on the first page holds (the key is consumed, nothing moves).
        let held_up = {
            let mut t = Session::new(Arc::clone(&dict));
            t.process_key(b'd' as u32);
            t.process_key(KEY_PAGE_UP)
        };
        assert!(held_up.handled);
        assert_eq!(held_up.candidates, first.candidates);
    }

    /// Paging resets to the first page when the encoding changes, so a
    /// deeper page never survives an edit.
    #[test]
    fn paging_resets_when_the_encoding_changes() {
        let dict = Arc::new(
            Dictionary::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/liuli_v1/liuli_table.txt"
            ))
            .expect("default scheme table must load"),
        );

        // The page "d" shows on entry, for the final comparison.
        let d_first_page = Session::new(Arc::clone(&dict))
            .process_key(b'd' as u32)
            .candidates;

        let mut s = Session::new(dict);
        s.process_key(b'd' as u32);
        let dd_first = s.process_key(b'd' as u32); // "dd", first page
        let dd_second = s.process_key(KEY_PAGE_DOWN);
        assert_eq!(dd_second.preedit, "dd");
        assert_ne!(
            dd_second.candidates, dd_first.candidates,
            "turning changes the page"
        );

        // Backspace re-retrieves and must land on the first page of "d", not
        // the page the deeper encoding was left on.
        let r = s.process_key(KEY_BACKSPACE); // back to "d"
        assert_eq!(r.preedit, "d");
        assert_eq!(r.candidates, d_first_page, "editing resets to page 1");
    }

    /// Without a candidate to page through, `-`/`=` are consumed silently: no
    /// commit, nothing reaching the host, composition left intact.
    #[test]
    fn paging_keys_do_nothing_without_candidates() {
        let mut s = session();
        s.process_key(KEY_Q); // "q" has no candidate in the sample
        for key in [KEY_PAGE_UP, KEY_PAGE_DOWN] {
            let r = s.process_key(key);
            assert!(r.handled, "no candidate: the key stays with the engine");
            assert_eq!(r.commit_text, None, "key {key} commits nothing");
            assert_eq!(r.preedit, "q", "the composition stands");
        }
    }

    /// Switching lexicons (a scheme change) replaces the candidates and
    /// drops the in-progress composition, never showing stale entries.
    #[test]
    fn set_dict_swaps_the_lexicon_and_clears_the_composition() {
        let mut s = Session::new(Arc::new(
            Dictionary::parse_str(SAMPLE).expect("sample parses"),
        ));
        s.process_key(KEY_A);
        s.set_dict(Arc::new(
            Dictionary::parse_str("a\t乙\t100\n").expect("sample parses"),
        ));
        // The composition was discarded, so idle keys pass through again.
        assert!(!s.process_key(KEY_SPACE).handled);
        let r = s.process_key(KEY_A);
        assert_eq!(r.candidates[0].text, "乙", "the new lexicon answers");
    }

    /// Clamping protects typing from a broken stored value: the session
    /// still runs with the nearest usable limits.
    #[test]
    fn out_of_range_config_is_clamped() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let s = Session::with_config(
            dict,
            Config {
                page_size: 0,
                max_code_len: 100,
                ..Config::default()
            },
        );
        assert_eq!(s.config().page_size, 1);
        assert_eq!(s.config().max_code_len, crate::MAX_CODE_LEN_LIMIT);
    }

    /// `auto_commit`: once the code is long enough and exactly one candidate
    /// remains, the engine commits without waiting for a selection key.
    #[test]
    fn auto_commits_a_unique_candidate_once_the_code_is_long_enough() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                auto_commit: true,
                auto_commit_length: 2,
                ..Config::default()
            },
        );
        let r = s.process_key(KEY_A); // four candidates: nothing to commit
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "a");

        let r = s.process_key(b'd' as u32); // "ad" narrows to exactly 匿
        assert_eq!(r.commit_text.as_deref(), Some("匿"));
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());
        // The session is idle again; keys belong to the application.
        assert!(!s.process_key(KEY_SPACE).handled);
    }

    /// Auto-commit needs both conditions: a long-enough code and a unique
    /// candidate. Either one missing keeps normal composition.
    #[test]
    fn auto_commit_waits_while_short_or_ambiguous() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));

        // Unique ("ad" = 匿) but shorter than the requested length.
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                auto_commit: true,
                auto_commit_length: 4,
                ..Config::default()
            },
        );
        s.process_key(KEY_A);
        let r = s.process_key(b'd' as u32);
        assert!(
            r.commit_text.is_none(),
            "unique but below auto_commit_length"
        );
        assert_eq!(r.preedit, "ad");
        assert_eq!(r.candidates[0].text, "匿");
        s.process_key(KEY_ESCAPE);

        // Long enough but ambiguous: 'a' already reaches length 1.
        let mut s = Session::with_config(
            dict,
            Config {
                auto_commit: true,
                auto_commit_length: 1,
                ..Config::default()
            },
        );
        let r = s.process_key(KEY_A);
        assert!(
            r.commit_text.is_none(),
            "several candidates keep the composition open"
        );
        assert_eq!(r.preedit, "a");
    }

    /// An overflow commit and the auto-commit it restarts share one response:
    /// the phrase for the full code, then the restart letter's own word.
    #[test]
    fn overflow_then_auto_commit_join_into_one_commit() {
        let dict = Arc::new(
            Dictionary::parse_str("g\t王\t100\ngg\t五\t100\nggg\t武\t100\na\t工\t100\n")
                .expect("sample parses"),
        );
        let mut s = Session::with_config(
            dict,
            Config {
                commit_next_code: 3,
                auto_commit: true,
                auto_commit_length: 1,
                ..Config::default()
            },
        );
        s.process_key(KEY_G); // 王, 五(~g)
        let r = s.process_key(KEY_G); // "gg" = 五, 武(~g): still ambiguous
        assert!(r.commit_text.is_none());

        let r = s.process_key(KEY_A);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("五工"),
            "overflow for gg plus auto-commit for a"
        );
        assert_eq!(r.preedit, "");
        assert!(!s.process_key(KEY_SPACE).handled);
    }

    /// 中文标点 mode: mapped keys commit their full-width text straight
    /// away, with no composition ever opening.
    #[test]
    fn chinese_mode_commits_full_width_punctuation_when_idle() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        let r = s.process_key(b',' as u32);
        assert!(r.handled, "the engine claims the key");
        assert_eq!(r.commit_text.as_deref(), Some("\u{FF0C}"));
        assert!(r.preedit.is_empty());
        assert!(r.candidates.is_empty());
        // A letter still opens a composition after a punctuation commit.
        assert!(s.process_key(KEY_A).handled);
        assert_eq!(s.process_key(KEY_A).preedit, "aa");
    }

    /// Mid-composition punctuation goes on screen with the first candidate;
    /// without any candidate it commits the raw letters (the Space fallback).
    #[test]
    fn chinese_mode_punctuation_commits_the_candidate_with_it() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(KEY_A); // 工/戈/式/匿
        let r = s.process_key(b',' as u32);
        assert_eq!(r.commit_text.as_deref(), Some("\u{5DE5}\u{FF0C}"));
        assert!(r.preedit.is_empty());
        assert!(!s.process_key(KEY_SPACE).handled, "the composition ended");

        s.process_key(KEY_Q); // "q" has no candidate in the sample
        let r = s.process_key(b'.' as u32);
        assert_eq!(r.commit_text.as_deref(), Some("q\u{3002}"));
    }

    /// Quote pairing is session state that crosses commits: the second quote
    /// typed after an unrelated commit is still the closing glyph.
    #[test]
    fn chinese_mode_quote_pairing_crosses_commits() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        assert_eq!(
            s.process_key(b'"' as u32).commit_text.as_deref(),
            Some("\u{201C}")
        );
        s.process_key(KEY_A);
        let r = s.process_key(KEY_1); // commits 工
        assert_eq!(r.commit_text.as_deref(), Some("\u{5DE5}"));
        assert_eq!(
            s.process_key(b'"' as u32).commit_text.as_deref(),
            Some("\u{201D}")
        );
        // Unmapped symbols still pass through in Chinese mode.
        assert!(!s.process_key(b'%' as u32).handled);
    }

    /// The `12:30` case: with `english_punct_after_alnum` on, the first
    /// correctable punctuation right after digits is staged as inline Marked
    /// Text; typing `3` flushes `:3` straight through, and the punctuation
    /// after `30` enters Marked Text again. A Chinese commit ends any
    /// English-punct window.
    #[test]
    fn digits_let_the_next_punctuation_pass_as_english() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                auto_space: false,
                ..Config::default()
            },
        );
        for key in [b'1' as u32, b'2' as u32] {
            assert!(!s.process_key(key).handled, "digit {key} passes through");
        }
        let first_colon = s.process_key(b':' as u32);
        assert!(
            first_colon.handled,
            "first punctuation after digits stages inline"
        );
        assert_eq!(first_colon.preedit, ":");
        assert_eq!(first_colon.code_line, "");
        assert!(!first_colon.code_in_window);
        assert!(first_colon.commit_text.is_none());

        // Typing another punctuation key flushes the staged ':' and emits the
        // second punctuation in Chinese.
        let second_semi = s.process_key(b';' as u32);
        assert!(second_semi.handled);
        assert_eq!(second_semi.commit_text.as_deref(), Some(":\u{FF1B}"));
        assert_eq!(second_semi.preedit, "");

        // Typing `12:30` cleanly flushes `:3` on `3` and passes `0`.
        for key in [b'1' as u32, b'2' as u32] {
            assert!(!s.process_key(key).handled);
        }
        assert_eq!(s.process_key(b':' as u32).preedit, ":");
        let r3 = s.process_key(b'3' as u32);
        assert!(r3.handled);
        assert_eq!(r3.commit_text.as_deref(), Some(":3"));
        assert_eq!(r3.preedit, "");
        assert!(!s.process_key(b'0' as u32).handled);

        // A second `:45` still triggers after `30`.
        assert_eq!(s.process_key(b':' as u32).preedit, ":");
        assert_eq!(
            s.process_key(b'4' as u32).commit_text.as_deref(),
            Some(":4")
        );
        assert!(!s.process_key(b'5' as u32).handled);

        // A Chinese commit closes the English-punct window.
        s.process_key(KEY_A);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some("\u{5DE5}")
        );
        assert_eq!(
            s.process_key(b',' as u32).commit_text.as_deref(),
            Some("\u{FF0C}")
        );
    }

    /// With the switch off (the default) digits still pass but the colon
    /// right after them commits 中文标点: behavior is unchanged.
    #[test]
    fn switch_off_keeps_digits_followed_by_chinese_punctuation() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        for key in [b'1' as u32, b'2' as u32] {
            assert!(!s.process_key(key).handled);
        }
        assert_eq!(
            s.process_key(b':' as u32).commit_text.as_deref(),
            Some("\u{FF1A}")
        );
    }

    /// Pressing the held key a second time converts the staged inline Marked
    /// Text to 中文标点 (`12` `:` `:` -> `12：`), leaving `replace_text` null
    /// so every macOS client replaces Marked Text atomically. Covers flush on
    /// Backspace, letters, capitals, Space, control keys, and `show_code_in_window`.
    #[test]
    fn second_press_corrects_the_released_punctuation() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let config = Config {
            ascii_punct: 1,
            english_punct_after_alnum: true,
            ..Config::default()
        };

        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        s.process_key(b'2' as u32);
        let r = s.process_key(b':' as u32);
        assert!(r.handled, "first colon stages as inline Marked Text");
        assert_eq!(r.preedit, ":");
        assert!(r.commit_text.is_none());
        let r = s.process_key(b':' as u32);
        assert!(r.handled, "the engine claims the correction");
        assert_eq!(r.commit_text.as_deref(), Some("\u{FF1A}"));
        assert!(
            r.replace_text.is_none(),
            "Marked Text replacement needs no replace_text"
        );
        assert!(r.preedit.is_empty());
        // The correction leaves 中文标点 behind, so the next key is ordinary.
        let r = s.process_key(b':' as u32);
        assert_eq!(r.commit_text.as_deref(), Some("\u{FF1A}"));
        assert!(r.replace_text.is_none());

        // Backspace drops the staged punctuation and keeps `after_alnum` armed.
        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        assert_eq!(s.process_key(b',' as u32).preedit, ",");
        let bs = s.process_key(KEY_BACKSPACE);
        assert!(bs.handled);
        assert!(bs.commit_text.is_none());
        assert_eq!(bs.preedit, "");
        assert_eq!(s.process_key(b',' as u32).preedit, ",");

        // Typing a letter flushes the staged punctuation and begins composing.
        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        assert_eq!(s.process_key(b',' as u32).preedit, ",");
        let letter = s.process_key(KEY_A);
        assert!(letter.handled);
        assert_eq!(letter.commit_text.as_deref(), Some(","));
        assert_eq!(letter.preedit, "a");
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some("\u{5DE5}")
        );

        // Typing a letter with 1-code auto-commit merges flushed punct + word.
        let single_dict = Arc::new(Dictionary::parse_str("x\t星\t100\n").unwrap());
        let mut s_auto = Session::with_config(
            single_dict,
            Config {
                auto_commit: true,
                auto_commit_length: 1,
                ..config
            },
        );
        s_auto.process_key(b'1' as u32);
        assert_eq!(s_auto.process_key(b',' as u32).preedit, ",");
        let auto = s_auto.process_key(b'x' as u32);
        assert_eq!(auto.commit_text.as_deref(), Some(",星"));
        assert_eq!(auto.preedit, "");

        // Space, Capital, Enter / Escape / Arrow / synthetic 0 flush cleanly.
        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        s.process_key(b':' as u32);
        let sp = s.process_key(KEY_SPACE);
        assert!(sp.handled);
        assert_eq!(sp.commit_text.as_deref(), Some(": "));
        assert_eq!(sp.preedit, "");

        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        s.process_key(b':' as u32);
        let cap = s.process_key(b'A' as u32);
        assert!(cap.handled);
        assert_eq!(cap.commit_text.as_deref(), Some(":A"));
        assert_eq!(
            s.process_key(b':' as u32).preedit,
            ":",
            "capital re-armed after_alnum"
        );

        for ctrl in [KEY_ENTER, KEY_ESCAPE, KEY_ARROW_LEFT, 0] {
            let mut s = Session::with_config(Arc::clone(&dict), config);
            s.process_key(b'1' as u32);
            assert_eq!(s.process_key(b':' as u32).preedit, ":");
            let r = s.process_key(ctrl);
            assert!(!r.handled, "control/flush key {ctrl} still passes through");
            assert_eq!(r.commit_text.as_deref(), Some(":"));
            assert_eq!(r.preedit, "");
        }

        // `show_code_in_window` keeps staged punctuation inline without opening
        // the candidate window, then resumes window mode for letters.
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                show_code_in_window: true,
                ..config
            },
        );
        s.process_key(b'1' as u32);
        let held = s.process_key(b':' as u32);
        assert_eq!(held.preedit, ":");
        assert_eq!(held.code_line, "");
        assert!(!held.code_in_window);
        let next = s.process_key(KEY_A);
        assert_eq!(next.commit_text.as_deref(), Some(":"));
        assert_eq!(next.preedit, "a");
        assert!(next.code_in_window);

        // Non-correctable mapped symbols (`/`, `` ` ``, `~`) pass straight through.
        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'1' as u32);
        let slash = s.process_key(b'/' as u32);
        assert!(!slash.handled);
        assert_eq!(slash.preedit, "");

        // With the switch off nothing is held, so a repeated mapped key
        // stays two ordinary 中文标点 commits.
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        assert_eq!(s.process_key(b',' as u32).replace_text, None);
        assert_eq!(
            s.process_key(b',' as u32).commit_text.as_deref(),
            Some("\u{FF0C}")
        );
        assert_eq!(s.process_key(b',' as u32).replace_text, None);
    }

    /// A held quote corrects to the glyph its own press would have
    /// produced, and the pairing advances exactly once.
    #[test]
    fn second_press_corrects_a_released_quote() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                auto_space: false,
                ..Config::default()
            },
        );
        s.process_key(b'H' as u32); // a capital released to the host arms the rule
        let r = s.process_key(b'\'' as u32);
        assert!(r.handled);
        assert_eq!(r.preedit, "'");
        let r = s.process_key(b'\'' as u32);
        assert_eq!(
            r.commit_text.as_deref(),
            Some("\u{2018}"),
            "an opening quote"
        );
        assert!(r.replace_text.is_none());
        // The pairing state advanced once: the next quote outside the window
        // is the closing glyph.
        assert_eq!(
            s.process_key(b'\'' as u32).commit_text.as_deref(),
            Some("\u{2019}")
        );
    }

    /// What arms and disarms the rule at the session level: committing raw
    /// letters arms it, a capital released to the host arms it, and a space
    /// disarms it. An abandoned composition never touches the caret, so the
    /// digits typed before it still arm the punctuation that follows.
    #[test]
    fn letter_commits_and_releases_drive_the_rule() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let config = Config {
            ascii_punct: 1,
            english_punct_after_alnum: true,
            ..Config::default()
        };

        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(b'q' as u32); // "q" has no candidate
        assert_eq!(s.process_key(KEY_ENTER).commit_text.as_deref(), Some("q"));
        assert_eq!(
            s.process_key(b',' as u32).preedit,
            ",",
            "after a raw-letter commit , stages as English"
        );

        let mut s = Session::with_config(Arc::clone(&dict), config);
        assert!(
            !s.process_key(b'H' as u32).handled,
            "the capital reaches the host"
        );
        assert_eq!(s.process_key(b',' as u32).preedit, ",", "and arms the rule");
        assert_eq!(
            s.process_key(b'K' as u32).commit_text.as_deref(),
            Some(",K")
        );
        assert!(
            !s.process_key(b' ' as u32).handled,
            "a space reaches the host"
        );
        assert_eq!(
            s.process_key(b',' as u32).commit_text.as_deref(),
            Some("\u{FF0C}"),
            "the space disarmed the rule"
        );

        let mut s = Session::with_config(dict, config);
        assert!(!s.process_key(b'1' as u32).handled);
        s.process_key(KEY_G); // a composition opens…
        let r = s.process_key(KEY_ESCAPE); // …and is abandoned without committing
        assert!(r.handled);
        assert_eq!(
            s.process_key(b',' as u32).preedit,
            ",",
            "the digit still arms the rule"
        );
    }

    /// 分号/引号二三选: `;` and `'` commit the 2nd and 3rd candidate of the
    /// rendered page.
    #[test]
    fn semicolon_and_quote_commit_alternates() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let config = Config {
            semicolon_quote_select: true,
            ..Config::default()
        };
        let mut s = Session::with_config(Arc::clone(&dict), config);
        s.process_key(KEY_A); // 工 戈 式 匿
        assert_eq!(
            s.process_key(b';' as u32).commit_text.as_deref(),
            Some("戈")
        );
        let mut s = Session::with_config(dict, config);
        s.process_key(KEY_A);
        assert_eq!(
            s.process_key(b'\'' as u32).commit_text.as_deref(),
            Some("式")
        );
    }

    /// A page shorter than the pick clamps to its last candidate: a unique
    /// candidate commits on `;` and `'` with no punctuation attached (even
    /// in 中文标点 mode), and a two-candidate page commits its 2nd on
    /// either key.
    #[test]
    fn selection_keys_clamp_to_short_pages() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                semicolon_quote_select: true,
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(KEY_A);
        s.process_key(b'd' as u32); // "ad" = 匿, unique
        assert_eq!(
            s.process_key(b';' as u32).commit_text.as_deref(),
            Some("匿"),
            "the unique candidate commits without ；"
        );
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                semicolon_quote_select: true,
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(KEY_A);
        s.process_key(b'd' as u32);
        assert_eq!(
            s.process_key(b'\'' as u32).commit_text.as_deref(),
            Some("匿")
        );

        let mut s = Session::with_config(
            dict,
            Config {
                semicolon_quote_select: true,
                page_size: 2,
                ..Config::default()
            },
        );
        s.process_key(KEY_A); // page 1: 工 戈
        assert_eq!(
            s.process_key(b'\'' as u32).commit_text.as_deref(),
            Some("戈"),
            "the quote clamps to the 2nd candidate of the 2-key page"
        );
    }

    /// The selection keys need a candidate: with none, `;` and `'` commit
    /// the raw encoding plus their punctuation as before, and with the
    /// switch off they never select.
    #[test]
    fn selection_keys_need_a_candidate() {
        let dict = Arc::new(Dictionary::parse_str(SAMPLE).expect("sample parses"));
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                semicolon_quote_select: true,
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(b'q' as u32); // "q" has no candidate
        assert_eq!(
            s.process_key(b';' as u32).commit_text.as_deref(),
            Some("q\u{FF1B}"),
            "without candidates ; is punctuation"
        );
        let mut t = Session::new(dict);
        t.process_key(KEY_A);
        let r = t.process_key(b';' as u32);
        assert!(r.handled, "off (English mode): ; top-commits candidate + ;");
        assert_eq!(r.commit_text.as_deref(), Some("工;"));
        assert!(r.preedit.is_empty());
    }

    /// `;` and `'` address the page the shell renders, exactly like the
    /// digits: after paging they commit within the new page.
    #[test]
    fn selection_keys_follow_the_page() {
        let dict = Arc::new(
            Dictionary::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/liuli_v1/liuli_table.txt"
            ))
            .expect("default scheme table must load"),
        );
        let mut s = Session::with_config(
            dict,
            Config {
                semicolon_quote_select: true,
                ..Config::default()
            },
        );
        s.process_key(b'd' as u32);
        let second = s.process_key(KEY_PAGE_DOWN);
        assert_eq!(
            second.candidates.len(),
            MAX_CANDIDATES,
            "the second page is full"
        );
        assert_eq!(
            s.process_key(b';' as u32).commit_text.as_deref(),
            Some(second.candidates[1].text.as_str()),
            "; picks the 2nd candidate of the current page"
        );
    }

    // --- 全拼 (SPEC §8.2) ---

    /// A commit teaches the user model: the text arrives with the session's
    /// own earlier commits as context, and the model reports it once saved.
    /// SPEC §9: every key press lands in the scheme's histogram, every
    /// committed character in the daily count, and only the selections that
    /// took the first candidate count as preferred.
    #[test]
    fn typing_statistics_follow_the_commits_and_selections() {
        let stats = Arc::new(TypingStats::in_memory());
        stats.set_scheme("sample");
        let mut s = session().with_stats(Arc::clone(&stats));
        // a (composition key), Right (focus 2), Space -> 戈.
        s.process_key(KEY_A);
        assert!(s.process_key(KEY_ARROW_RIGHT).commit_text.is_none());
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("戈"));
        // a then Space -> 工, the first candidate.
        s.process_key(KEY_A);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("工"));
        // A second-choice digit and a punctuation commit add no preferred.
        s.process_key(KEY_A);
        assert_eq!(s.process_key(KEY_2).commit_text.as_deref(), Some("戈"));

        let info = stats.info();
        assert_eq!(info.chars.total, 3, "one character per commit");
        assert_eq!(info.first_choice.selections, 3);
        assert_eq!(info.first_choice.preferred, 1, "only the Space on 工");
        let keys = &info.keyboard.keys;
        assert_eq!(keys["a"], 3);
        assert_eq!(
            keys["Space"], 2,
            "digit selection keys are not recorded here"
        );
        assert_eq!(keys["2"], 1);
        assert_eq!(keys["Right"], 1);
        assert_eq!(info.keyboard.scheme, "sample");

        // A released punctuation mark is a character but not a candidate.
        let mut idle = session().with_stats(Arc::clone(&stats));
        let punctuation = idle.process_key(u32::from(b','));
        assert!(!punctuation.handled);
        assert_eq!(stats.info().chars.total, 4);
        assert_eq!(stats.info().first_choice.selections, 3);
    }

    #[test]
    fn ending_a_run_folds_only_qualifying_stretches() {
        let stats = Arc::new(TypingStats::in_memory());
        let mut s = session().with_stats(Arc::clone(&stats));
        // A single character is below the threshold.
        s.process_key(KEY_A);
        s.process_key(KEY_SPACE);
        s.end_run();
        assert_eq!(stats.info().speed.runs, 0);

        // Sixteen characters over four commits qualify.
        for _ in 0..4 {
            for key in [KEY_A, KEY_A, KEY_A, KEY_A] {
                s.process_key(key);
            }
            s.process_key(KEY_SPACE);
        }
        s.end_run();
        let info = stats.info();
        assert_eq!(info.speed.runs, 1);
        assert_eq!(info.speed.chars, 16);
        assert!(info.speed.code_length > 0.0);
        // Ending again folds nothing: the meter was reset.
        s.end_run();
        assert_eq!(stats.info().speed.runs, 1);
    }

    #[test]
    fn commits_are_recorded_into_the_user_model() {
        let path =
            std::env::temp_dir().join(format!("hime-session-learn-{}.hng", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let model = Arc::new(UserNgram::empty(&path));
        let lexicon = Arc::new(PinyinLexicon::parse("你好\tnihao\t200\n你\tni\t100\n"));
        let config = Config {
            user_ngram: true,
            ..Config::default()
        };
        let mut s = Session::pinyin_sentence(
            lexicon,
            shipped_model().expect("model present"),
            Some(Arc::clone(&model)),
            config,
        );
        for byte in "nihao".bytes() {
            s.process_key(u32::from(byte));
        }
        let r = s.process_key(KEY_SPACE);
        assert_eq!(r.commit_text.as_deref(), Some("你好"));
        assert_eq!(
            s.commit_context(),
            "你好",
            "the session keeps the committed tail"
        );

        assert!(model.has_data(), "the commit reached the model");
        let info = model.query(&UserNgramQuery {
            scope: UserNgramScope::Bigram,
            query: "你好".into(),
            limit: 10,
            offset: 0,
        });
        assert_eq!(info.total, 1, "{:?}", info.entries);
        assert_eq!(info.entries[0].prev, "你");
        assert_eq!(info.entries[0].count, 1);

        // A second commit chains onto the first inside one session.
        let _ = s.process_key(KEY_ESCAPE);
        for _ in 0..2 {
            for byte in "ni".bytes() {
                s.process_key(u32::from(byte));
            }
            s.process_key(KEY_SPACE);
        }
        assert_eq!(s.commit_context(), "你你");
        let chained = model.query(&UserNgramQuery {
            scope: UserNgramScope::Trigram,
            query: "你好你".into(),
            limit: 10,
            offset: 0,
        });
        assert_eq!(chained.total, 1, "好 你 你: {:?}", chained.entries);
        let _ = std::fs::remove_file(&path);
    }

    /// A new session starts at BOS: the previous session's last characters are
    /// never the context of the next session's first ones.
    #[test]
    fn a_new_session_does_not_chain_onto_the_previous_one() {
        let path =
            std::env::temp_dir().join(format!("hime-session-fresh-{}.hng", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let model = Arc::new(UserNgram::empty(&path));
        let lexicon = Arc::new(PinyinLexicon::parse("你好\tnihao\t200\n你\tni\t100\n"));
        let config = Config {
            user_ngram: true,
            ..Config::default()
        };

        let mut first = Session::pinyin_sentence(
            Arc::clone(&lexicon),
            shipped_model().expect("model present"),
            Some(Arc::clone(&model)),
            config,
        );
        for byte in "nihao".bytes() {
            first.process_key(u32::from(byte));
        }
        first.process_key(KEY_SPACE);
        assert_eq!(first.commit_context(), "你好");

        let mut second = Session::pinyin_sentence(
            lexicon,
            shipped_model().expect("model present"),
            Some(Arc::clone(&model)),
            config,
        );
        assert_eq!(
            second.commit_context(),
            "",
            "a fresh session has no history"
        );
        for byte in "nihao".bytes() {
            second.process_key(u32::from(byte));
        }
        second.process_key(KEY_SPACE);

        let chained = model.query(&UserNgramQuery {
            scope: UserNgramScope::Trigram,
            query: "好你好".into(),
            limit: 10,
            offset: 0,
        });
        assert_eq!(
            chained.total, 0,
            "the sessions stay apart: {:?}",
            chained.entries
        );
        let fresh = model.query(&UserNgramQuery {
            scope: UserNgramScope::Bigram,
            query: "你好".into(),
            limit: 10,
            offset: 0,
        });
        assert_eq!(fresh.total, 1);
        assert_eq!(fresh.entries[0].total, 2, "two 你 → 好, both from BOS");
        let _ = std::fs::remove_file(&path);
    }

    fn pinyin_lexicon() -> Arc<crate::PinyinLexicon> {
        Arc::new(crate::PinyinLexicon::parse(
            "你好\tnihao\t200\n\
             你\tni\t100\n\
             开\tkai\t90\n\
             开发\tkaifa\t100\n\
             先\txian\t100\n",
        ))
    }

    fn pinyin_session() -> Session {
        Session::pinyin(pinyin_lexicon(), Config::default())
    }

    /// 全拼 accepts a whole run of pinyin letters, shows the syllable split
    /// and commits the focused candidate with Space.
    #[test]
    fn pinyin_types_a_long_code_and_commits_with_space() {
        let mut s = pinyin_session();
        let mut response = s.process_key(b'n' as u32);
        assert!(response.handled);
        assert_eq!(response.candidates[0].text, "你");
        for key in [b'i' as u32, b'h' as u32, b'a' as u32, b'o' as u32] {
            response = s.process_key(key);
            assert!(response.handled);
        }
        assert_eq!(response.preedit, "nihao");
        assert_eq!(
            response.code_line, "ni hao",
            "the split comes from the candidate"
        );
        assert_eq!(response.candidates[0].text, "你好");
        assert_eq!(response.candidates[0].code, "ni hao");
        assert!(response.candidates[0].comment.is_empty());

        let committed = s.process_key(KEY_SPACE);
        assert_eq!(committed.commit_text.as_deref(), Some("你好"));
        assert!(committed.candidates.is_empty());
    }

    /// The left context advances even when the scheme has no learned model
    /// (`user_ngram` off): it is session-local state, not the persistent model's
    /// (plan Phase 2 item 3). [`Session::pinyin`] builds no user model, so this
    /// is the model-off path.
    #[test]
    fn the_left_context_advances_without_a_learned_model() {
        let mut s = pinyin_session();
        assert!(
            s.user_ngram.is_none(),
            "Session::pinyin has no learned model"
        );
        for key in [
            b'n' as u32,
            b'i' as u32,
            b'h' as u32,
            b'a' as u32,
            b'o' as u32,
        ] {
            s.process_key(key);
        }
        let r = s.process_key(KEY_SPACE);
        assert_eq!(r.commit_text.as_deref(), Some("你好"));
        assert_eq!(
            s.commit_context(),
            "你好",
            "the context is the committed tail"
        );
        // The window is the two characters both models read.
        s.learn("再见");
        assert_eq!(s.commit_context(), "再见");
        s.learn("呀");
        assert_eq!(s.commit_context(), "见呀");
    }

    /// A pinyin encoding outgrows the 形码 word cap: `nihao` is five letters.
    #[test]
    fn pinyin_codes_grow_past_the_word_cap() {
        let mut s = pinyin_session();
        for key in [
            b'k' as u32,
            b'a' as u32,
            b'i' as u32,
            b'f' as u32,
            b'a' as u32,
        ] {
            let r = s.process_key(key);
            assert!(r.handled, "key {} was swallowed", key as u8 as char);
        }
        assert_eq!(s.input_buffer, "kaifa");
        let r = s.process_key(KEY_SPACE);
        assert_eq!(r.commit_text.as_deref(), Some("开发"));
    }

    /// 全拼 ignores the 顶码规则: the 5th letter extends the code instead of
    /// committing the first four.
    #[test]
    fn pinyin_never_overflow_commits() {
        let conf = Config {
            commit_next_code: 5,
            max_code_len: 4,
            ..Config::default()
        };
        let mut s = Session::pinyin(pinyin_lexicon(), conf);
        for key in [b'k' as u32, b'a' as u32, b'i' as u32, b'f' as u32] {
            assert!(
                s.process_key(key).commit_text.is_none(),
                "no commit at 4 letters"
            );
        }
        let r = s.process_key(b'a' as u32);
        assert!(r.commit_text.is_none(), "the 5th letter must not overflow");
        assert_eq!(r.preedit, "kaifa");
    }

    /// One 全拼 encoding is a whole sentence, so letters keep being accepted
    /// long past the longest code a table row carries, up to the query cap
    /// (SPEC §8.2).
    #[test]
    fn pinyin_codes_grow_past_one_table_row_to_the_query_cap() {
        let mut s = pinyin_session();
        for byte in "a".repeat(crate::pinyin::MAX_CODE_LEN).bytes() {
            assert!(
                s.process_key(u32::from(byte)).handled,
                "a code of one row is not the end"
            );
        }
        assert_eq!(s.input_buffer.len(), crate::pinyin::MAX_CODE_LEN);
        for byte in "a"
            .repeat(crate::pinyin::MAX_QUERY_LEN - crate::pinyin::MAX_CODE_LEN)
            .bytes()
        {
            let r = s.process_key(u32::from(byte));
            assert!(r.handled, "a letter past a table row extends the sentence");
        }
        assert_eq!(
            s.input_buffer.len(),
            crate::pinyin::MAX_QUERY_LEN,
            "the query cap is reached"
        );
        let r = s.process_key(b'b' as u32);
        assert!(r.handled, "a letter over the cap is swallowed");
        assert_eq!(
            s.input_buffer.len(),
            crate::pinyin::MAX_QUERY_LEN,
            "and does not extend it"
        );
    }

    /// The point of the raised cap: with the shipped table and model, an
    /// encoding longer than any table row decodes as one whole sentence
    /// (SPEC §8.2.3).
    #[test]
    fn pinyin_decodes_a_sentence_longer_than_any_table_row() {
        let Some(model) = shipped_model() else { return };
        let lexicon = Arc::new(
            crate::PinyinLexicon::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/pinyin/py.hdict"
            ))
            .expect("shipped pinyin table loads"),
        );
        let mut s = Session::pinyin_sentence(lexicon, model, None, Config::default());
        let code = "womenjintianxiawuyiqitantaolezhejianqingdeshenme";
        let mut response = s.process_key(KEY_ESCAPE);
        for byte in code.bytes() {
            response = s.process_key(u32::from(byte));
        }
        assert_eq!(
            response.preedit, code,
            "no letter of a 48-letter sentence is swallowed"
        );
        let focused = response
            .candidates
            .first()
            .expect("a whole-sentence candidate");
        assert_eq!(
            focused.code.replace(' ', ""),
            code,
            "the focused candidate covers every typed letter"
        );
        let committed = s.process_key(KEY_SPACE);
        assert_eq!(
            committed.commit_text.as_deref(),
            Some(focused.text.as_str())
        );
    }

    /// Digits, paging and punctuation follow the table rules in 全拼 too.
    #[test]
    fn pinyin_keeps_the_table_key_model() {
        let conf = Config {
            ascii_punct: 1,
            ..Config::default()
        };
        let mut s = Session::pinyin(pinyin_lexicon(), conf);
        s.process_key(b'n' as u32);
        s.process_key(b'i' as u32);
        let digits = s.process_key(KEY_2);
        assert_eq!(
            digits.commit_text.as_deref(),
            Some("你好"),
            "the 2nd `ni` candidate"
        );

        s.process_key(b'n' as u32);
        let punct = s.process_key(b',' as u32);
        assert_eq!(
            punct.commit_text.as_deref(),
            Some("你，"),
            "中文标点 joins the candidate"
        );
    }

    /// The shipped 小鹤双拼 map: a 双拼 session decodes with it exactly as
    /// the shipped scheme will.
    fn flypy_map() -> DoublePinyin {
        DoublePinyin::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/schemes/flypy/shuangpin.toml"
        ))
        .expect("shipped 小鹤 map loads")
    }

    fn shuangpin_session() -> Session {
        Session::shuangpin(flypy_map(), pinyin_lexicon(), Config::default())
    }

    /// 双拼 types two keys per syllable and reads the shared 全拼 table:
    /// `ni hc` (你好) retrieves, splits and commits exactly like full pinyin,
    /// while the composition shows the raw keys.
    #[test]
    fn shuangpin_decodes_pairs_into_the_shared_lexicon() {
        let mut s = shuangpin_session();
        let mut response = s.process_key(b'n' as u32);
        assert!(response.handled);
        assert_eq!(
            response.candidates[0].text, "你",
            "a trailing key reads as its initial"
        );
        for key in [b'i' as u32, b'h' as u32, b'c' as u32] {
            response = s.process_key(key);
            assert!(response.handled);
        }
        assert_eq!(response.preedit, "nihc", "raw 双拼 keys by default");
        assert_eq!(
            response.code_line, "ni hc",
            "segmented 双拼 syllable split in code line"
        );
        assert_eq!(response.candidates[0].text, "你好");

        let committed = s.process_key(KEY_SPACE);
        assert_eq!(committed.commit_text.as_deref(), Some("你好"));
    }

    /// With the display switch on, both the preedit and the code line show
    /// the converted full pinyin instead of the raw 双拼 keys (SPEC §8.5).
    #[test]
    fn shuangpin_can_show_converted_pinyin_instead_of_keys() {
        let conf = Config {
            shuangpin_preedit_pinyin: true,
            ..Config::default()
        };
        let mut s = Session::shuangpin(flypy_map(), pinyin_lexicon(), conf);
        let mut response = s.process_key(b'n' as u32);
        assert_eq!(response.preedit, "n", "the pending initial stays visible");
        response = s.process_key(b'i' as u32);
        assert_eq!(response.preedit, "ni");
        response = s.process_key(b'h' as u32);
        assert_eq!(
            response.preedit, "ni h",
            "a half-typed syllable shows its initial"
        );
        response = s.process_key(b'c' as u32);
        assert_eq!(response.preedit, "ni hao");
        assert_eq!(
            response.code_line, "ni hao",
            "the focused candidate's split matches"
        );
        assert_eq!(response.candidates[0].text, "你好");
    }

    /// 双拼 ignores the 顶码规则 like 全拼: letters keep growing the code.
    #[test]
    fn shuangpin_never_overflow_commits() {
        let conf = Config {
            commit_next_code: 5,
            max_code_len: 4,
            ..Config::default()
        };
        let mut s = Session::shuangpin(flypy_map(), pinyin_lexicon(), conf);
        for key in b"nihc" {
            assert!(
                s.process_key(u32::from(*key)).commit_text.is_none(),
                "no commit at 4 letters"
            );
        }
        let r = s.process_key(b'i' as u32);
        assert!(r.commit_text.is_none(), "the 5th letter must not overflow");
        assert_eq!(r.preedit, "nihci");
    }

    /// A 双拼 session with a model decodes a combination the table lacks,
    /// from the converted full pinyin (`hl vc` → huang zhao → 黄照).
    #[test]
    fn shuangpin_sentence_session_decodes_out_of_table_words() {
        let Some(model) = crate::ngram::find_model_path()
            .and_then(|path| crate::ngram::NgramModel::load(path).ok())
        else {
            return;
        };
        let lexicon = Arc::new(PinyinLexicon::parse("黄\thuang\t5843\n照\tzhao\t100\n"));
        let mut s = Session::shuangpin_sentence(
            flypy_map(),
            lexicon,
            Arc::new(model),
            None,
            Config::default(),
        );
        for key in b"hlvc" {
            s.process_key(u32::from(*key));
        }
        let r = s.process_key(KEY_SPACE);
        let committed = r.commit_text.expect("the sentence commits");
        assert!(committed.contains('黄'), "{committed}");
    }

    /// A 全拼 session with a model decodes a combination the table lacks and
    /// commits it with Space, which is the whole point of the sentence stage:
    /// the shipped table has no `huangzhao` row.
    #[test]
    fn pinyin_sentence_session_decodes_out_of_table_words() {
        let Some(model) = crate::ngram::find_model_path()
            .and_then(|path| crate::ngram::NgramModel::load(path).ok())
        else {
            return;
        };
        let lexicon = Arc::new(PinyinLexicon::parse("黄\thuang\t5843\n照\tzhao\t100\n"));
        let conf = Config {
            ascii_punct: 1,
            ..Config::default()
        };
        let mut s = Session::pinyin_sentence(lexicon, Arc::new(model), None, conf);
        for key in b"huangzhao" {
            s.process_key(u32::from(*key));
        }
        let r = s.process_key(KEY_SPACE);
        let committed = r.commit_text.expect("the sentence commits");
        assert!(committed.contains('黄'), "{committed}");
    }

    /// 全拼 shares Moran reverse lookup: pressing `` ` `` opens reverse lookup
    /// (`preedit == "`"`) and Space commits the literal `` ` ``.
    #[test]
    fn pinyin_backtick_opens_reverse_lookup_and_space_commits_literal() {
        let conf = Config {
            ascii_punct: 1,
            ..Config::default()
        };
        let mut s = Session::pinyin(pinyin_lexicon(), conf);
        let r = s.process_key(b'`' as u32);
        assert!(r.handled);
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "`");

        let committed = s.process_key(KEY_SPACE);
        assert_eq!(committed.commit_text.as_deref(), Some("`"));
        assert!(committed.preedit.is_empty());
    }

    // --- 反查 (SPEC §8.3) ---

    fn reverse_session() -> Session {
        let dict = Arc::new(
            Dictionary::parse_str("你\tfl\n你\tflll\n你好\tflol\n好\tolgu\n").expect("table"),
        );
        let lookup = Arc::new(crate::ReverseLookup::from_lexicon(
            Arc::new(crate::PinyinLexicon::parse(
                "你好\tnihao\t200\n你\tni\t100\n好\thao\t90\n",
            )),
            dict.clone(),
        ));
        Session::with_config(dict, Config::default()).with_reverse(lookup)
    }

    #[test]
    fn backtick_then_pinyin_lists_codes() {
        let mut s = reverse_session();
        let opened = s.process_key(b'`' as u32);
        assert!(opened.handled);
        assert!(opened.commit_text.is_none());
        assert_eq!(opened.preedit, "", "the marker lives in the session");
        assert!(opened.candidates.is_empty());

        let mut response = opened;
        for key in [b'n' as u32, b'i' as u32, b'h' as u32] {
            response = s.process_key(key);
        }
        assert_eq!(response.preedit, "nih");
        assert_eq!(
            response.code_line, "`nih",
            "an unfinished query shows the raw letters behind the 反查 marker"
        );
        assert_eq!(response.candidates[0].text, "你好");
        assert_eq!(
            response.candidates[0].comment, "flol",
            "the scheme's full code"
        );
        assert_eq!(response.candidates[0].code, "ni hao");

        let committed = s.process_key(KEY_SPACE);
        assert_eq!(committed.commit_text.as_deref(), Some("你好"));
        assert!(committed.candidates.is_empty());
    }

    #[test]
    fn backtick_then_space_commits_the_marker() {
        let mut s = reverse_session();
        s.process_key(b'`' as u32);
        let r = s.process_key(KEY_SPACE);
        assert!(r.handled);
        assert_eq!(r.commit_text.as_deref(), Some("`"));
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());

        // Idle again: a plain backtick still opens the lookup.
        assert!(s.process_key(b'`' as u32).handled);
    }

    #[test]
    fn escape_leaves_reverse_without_committing() {
        let mut s = reverse_session();
        s.process_key(b'`' as u32);
        s.process_key(b'n' as u32);
        let r = s.process_key(KEY_ESCAPE);
        assert!(r.handled);
        assert!(r.commit_text.is_none());
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty());

        // The next letter is an ordinary 形码 encoding again.
        let r = s.process_key(b'f' as u32);
        assert_eq!(r.preedit, "f");
        assert_eq!(r.candidates[0].text, "你");
    }

    #[test]
    fn backspace_narrows_the_reverse_query() {
        let mut s = reverse_session();
        s.process_key(b'`' as u32);
        for key in [b'n' as u32, b'i' as u32] {
            s.process_key(key);
        }
        let r = s.process_key(KEY_BACKSPACE);
        assert_eq!(r.preedit, "n");
        assert_eq!(
            r.candidates[0].text, "你",
            "one letter reads as one syllable"
        );
        assert!(r.candidates.iter().any(|c| c.text == "你好"));
        let r = s.process_key(KEY_BACKSPACE);
        assert_eq!(r.preedit, "");
        assert!(r.candidates.is_empty(), "an empty query lists nothing");
        assert!(s.reversing, "still open until Space, Esc or a commit");
    }

    #[test]
    fn digits_select_a_reverse_candidate() {
        let mut s = reverse_session();
        s.process_key(b'`' as u32);
        s.process_key(b'n' as u32);
        s.process_key(b'i' as u32);
        let r = s.process_key(KEY_2);
        assert_eq!(r.commit_text.as_deref(), Some("你好"), "2nd `ni` candidate");
        assert!(!s.reversing, "a commit closes the lookup");
    }

    /// 反查 does not auto-commit even when the setting is on: one match is
    /// still something the user must choose.
    #[test]
    fn reverse_never_auto_commits() {
        let dict = Arc::new(Dictionary::parse_str("你好\tflol\n").expect("table"));
        let lookup = Arc::new(crate::ReverseLookup::from_lexicon(
            Arc::new(crate::PinyinLexicon::parse("你好\tnihao\t200\n")),
            dict.clone(),
        ));
        let mut s = Session::with_config(
            dict,
            Config {
                auto_commit: true,
                auto_commit_length: 1,
                ..Config::default()
            },
        )
        .with_reverse(lookup);
        s.process_key(b'`' as u32);
        let r = s.process_key(b'n' as u32);
        assert!(r.commit_text.is_none(), "the lookup waits for Space");
        assert_eq!(r.candidates[0].text, "你好");
    }

    /// A 形码 session without a lookup keeps `` ` `` as punctuation; the
    /// reverse state is what gates it, not the scheme type alone.
    #[test]
    fn a_session_without_a_lookup_keeps_backtick_as_punctuation() {
        let dict = Arc::new(Dictionary::parse_str("a\t工\t100\n").expect("table"));
        let mut s = Session::with_config(
            dict,
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        let r = s.process_key(b'`' as u32);
        assert_eq!(r.commit_text.as_deref(), Some("`"));
    }

    // --- 智能排版自动空格 (`Config::auto_space`) ---

    #[test]
    fn auto_space_inserts_spaces_between_cjk_and_digits_or_english() {
        let dict = Arc::new(
            Dictionary::parse_str(
                "w\t我\t100\ny\t有\t100\ng\t个\t100\ns\t使用\t100\nk\t开发\t100\n",
            )
            .expect("sample parses"),
        );

        // "明天 12 点"
        let mut s = Session::new(Arc::clone(&dict));
        assert!(s.config().auto_space, "auto_space is on by default");
        s.process_key(b'w' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("我"));
        s.process_key(b'y' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("有"));
        let r1 = s.process_key(b'1' as u32);
        assert!(r1.handled);
        assert_eq!(r1.commit_text.as_deref(), Some(" 1"));
        assert!(!s.process_key(b'0' as u32).handled);
        assert!(!s.process_key(b'0' as u32).handled);
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some(" 个"));

        // "使用 Rust 开发" (Shift+R + ust + Enter + 开发)
        let mut s = Session::new(Arc::clone(&dict));
        s.process_key(b's' as u32);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some("使用")
        );
        let cap_r = s.process_key(b'R' as u32);
        assert!(cap_r.handled);
        assert_eq!(cap_r.commit_text.as_deref(), Some(" R"));
        for b in *b"ust" {
            assert!(s.process_key(u32::from(b)).handled);
        }
        assert_eq!(s.process_key(KEY_ENTER).commit_text.as_deref(), Some("ust"));
        s.process_key(b'k' as u32);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some(" 开发")
        );

        // "使用 rust 开发" (lowercase rust + Enter + 开发)
        let mut s = Session::new(dict);
        s.process_key(b's' as u32);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some("使用")
        );
        for b in *b"rust" {
            s.process_key(u32::from(b));
        }
        assert_eq!(
            s.process_key(KEY_ENTER).commit_text.as_deref(),
            Some(" rust")
        );
        s.process_key(b'k' as u32);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some(" 开发")
        );
    }

    #[test]
    fn auto_space_respects_context_probe_mixed_words_and_boundaries() {
        let dict = Arc::new(
            Dictionary::parse_str(
                "w\t我\t100\ny\t有\t100\ng\t个\t100\nk\t开发\t100\nm\t一年365天\t100\n",
            )
            .expect("sample parses"),
        );

        // `set_context_char` works when idle and is ignored while composing.
        let mut s = Session::new(Arc::clone(&dict));
        s.set_context_char(Some('t'));
        s.process_key(b'k' as u32);
        s.set_context_char(None); // ignored mid-composition
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some(" 开发")
        );

        // Mixed CJK + ASCII word inside a single candidate.
        let mut s = Session::new(Arc::clone(&dict));
        s.process_key(b'm' as u32);
        assert_eq!(
            s.process_key(KEY_SPACE).commit_text.as_deref(),
            Some("一年 365 天")
        );

        // Manual space prevents doubling.
        let mut s = Session::new(Arc::clone(&dict));
        s.process_key(b'w' as u32);
        s.process_key(KEY_SPACE); // "我"
        assert!(!s.process_key(KEY_SPACE).handled); // manual ' '
        assert!(
            !s.process_key(b'1' as u32).handled,
            "no double space after manual space"
        );
        assert!(!s.process_key(KEY_SPACE).handled); // manual ' '
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("个"));

        // Punctuation (Chinese and ASCII) never inserts a space.
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                ascii_punct: 1,
                ..Config::default()
            },
        );
        s.process_key(b'1' as u32);
        assert_eq!(
            s.process_key(b',' as u32).commit_text.as_deref(),
            Some("，")
        );
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("个"));
        assert_eq!(
            s.process_key(b',' as u32).commit_text.as_deref(),
            Some("，")
        );
        assert!(!s.process_key(b'1' as u32).handled);

        // Idle Enter / Backspace / ArrowLeft clear tracked context.
        for ctrl in [KEY_ENTER, KEY_BACKSPACE, KEY_ARROW_LEFT] {
            let mut s = Session::new(Arc::clone(&dict));
            s.process_key(b'w' as u32);
            s.process_key(KEY_SPACE); // "我"
            assert!(!s.process_key(ctrl).handled);
            assert!(
                !s.process_key(b'1' as u32).handled,
                "ctrl {ctrl} cleared context"
            );
        }

        // Interaction with `english_punct_after_alnum`.
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                ..Config::default()
            },
        );
        s.process_key(b'w' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("我"));
        assert_eq!(
            s.process_key(b'1' as u32).commit_text.as_deref(),
            Some(" 1")
        );
        assert_eq!(s.process_key(b':' as u32).preedit, ":");
        assert_eq!(
            s.process_key(b'3' as u32).commit_text.as_deref(),
            Some(":3")
        );
        assert!(!s.process_key(b'0' as u32).handled);
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some(" 个"));

        // `明天` `12` `:` `:` `点` -> `明天 12：点`
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                ..Config::default()
            },
        );
        s.process_key(b'w' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("我"));
        assert_eq!(
            s.process_key(b'1' as u32).commit_text.as_deref(),
            Some(" 1")
        );
        assert_eq!(s.process_key(b':' as u32).preedit, ":");
        assert_eq!(
            s.process_key(b':' as u32).commit_text.as_deref(),
            Some("：")
        );
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("个"));

        // `我` `1` `:` `BS` `个` -> `我 1 个`
        let mut s = Session::with_config(
            Arc::clone(&dict),
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                ..Config::default()
            },
        );
        s.process_key(b'w' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("我"));
        assert_eq!(
            s.process_key(b'1' as u32).commit_text.as_deref(),
            Some(" 1")
        );
        assert_eq!(s.process_key(b':' as u32).preedit, ":");
        assert!(s.process_key(KEY_BACKSPACE).handled);
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some(" 个"));

        // `auto_space: false` disables all spacing.
        let mut s = Session::with_config(
            dict,
            Config {
                auto_space: false,
                ..Config::default()
            },
        );
        s.process_key(b'w' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("我"));
        assert!(!s.process_key(b'1' as u32).handled);
        s.process_key(b'g' as u32);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("个"));
    }

    /// Auto-inserted spaces do not inflate character totals in typing stats.
    #[test]
    fn auto_space_does_not_inflate_typing_stats_char_count() {
        let dict = Arc::new(
            Dictionary::parse_str("w\t我\t100\ny\t有\t100\ng\t个\t100\n").expect("sample parses"),
        );
        let stats = Arc::new(TypingStats::in_memory());
        let mut s = Session::new(dict).with_stats(Arc::clone(&stats));
        s.process_key(b'w' as u32);
        s.process_key(KEY_SPACE); // 我 (1)
        s.process_key(b'y' as u32);
        s.process_key(KEY_SPACE); // 有 (2)
        s.process_key(b'1' as u32); // " 1" (3, space excluded)
        s.process_key(b'0' as u32); // 0 (4)
        s.process_key(b'0' as u32); // 0 (5)
        s.process_key(b'g' as u32);
        s.process_key(KEY_SPACE); // " 个" (6, space excluded)
        assert_eq!(stats.info().chars.total, 6);
    }

    // -----------------------------------------------------------------------
    // Moran Shuangpin interactive Session tests
    // -----------------------------------------------------------------------

    fn moran_zrm_session(cfg: Config) -> Session {
        use crate::shuangpin::{EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets};
        let zrm_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/zrmpy");
        let map = DoublePinyin::load(zrm_dir.join("shuangpin.toml")).expect("load zrmpy");
        let lex = Arc::new(PinyinLexicon::parse(
            "\
你\tni\t40000
好\thao\t45000
你好\tnihao\t30000
拟好\tnihao\t5000
有\tyou\t35000
利\tli\t20000
力\tli\t18000
有利\tyouli\t15000
有力\tyouli\t14000
看\tkan\t25000
龙\tlong\t20000
隆\tlong\t15000
林\tlin\t15000
没\tmei\t30000
法\tfa\t25000
没法\tmeifa\t18000
动\tdong\t20000
答\tda\t15000
大\tda\t30000
局\tju\t15000
辅\tfu\t8000
夫\tfu\t20000
辅助\tfuzhu\t22000
筛\tshai\t6000
模式\tmoshi\t25000
头\ttou\t15000
脑\tnao\t15000
风\tfeng\t15000
暴\tbao\t15000
头脑\ttounao\t12000
风暴\tfengbao\t12000
",
        ));
        let assets = ShuangpinAssets::load_for_scheme(
            Some(&zrm_dir),
            &SharedShuangpinTables::new(),
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        Session::shuangpin_with_assets(map, lex, assets, cfg)
    }

    fn type_ascii(s: &mut Session, keys: &str) -> EngineResponse {
        let mut r = None;
        for b in keys.bytes() {
            r = Some(s.process_key(u32::from(b)));
        }
        r.expect("non-empty keys")
    }

    #[test]
    fn moran_progressive_confirm_backspace_unconfirm_and_tab_cursor_jump() {
        let mut s = moran_zrm_session(Config::default());

        // Type `nihknihk`: pick prefix `你好` (2 chars = 4 bytes) -> confirmed holds `你好`,
        // remaining buffer is `nihk`!
        let r = type_ascii(&mut s, "nihknihk");
        let prefix_idx = r
            .candidates
            .iter()
            .position(|c| c.text == "你好")
            .expect("prefix 你好 available");
        let r = s.process_key(u32::from(b'1') + prefix_idx as u32);
        assert!(r.commit_text.is_none(), "progressive confirm stays composing");
        assert!(r.preedit.starts_with("你好"), "preedit={}", r.preedit);
        assert_eq!(r.candidates[0].text, "你好");

        // Tab jumps cursor inside remaining `nihk` (`ni|hk`), then Backspace deletes back
        // and unconfirms when cursor hits 0!
        let r = s.process_key_with_modifiers(KEY_TAB, 0);
        assert_eq!(r.preedit, "你好ni|hk");
        // Delete `i`, `n` -> cursor 0 -> one more Backspace unconfirms `你好` back to `nihk|hk`!
        s.process_key(KEY_BACKSPACE); // 你好n|hk
        s.process_key(KEY_BACKSPACE); // 你好|hk
        let r = s.process_key(KEY_BACKSPACE); // unconfirms 你好 -> nihk|hk!
        assert_eq!(r.preedit, "nihk|hk");

        // Complete commit after ESC + fresh `ybli` + Tab + insert aux `u` (`有`=`uo` ナ月)!
        s.process_key(KEY_ESCAPE);
        let r = type_ascii(&mut s, "ybli");
        assert_eq!(r.preedit, "ybli");
        let r = s.process_key_with_modifiers(KEY_TAB, 0);
        assert_eq!(r.preedit, "yb|li");
        let r = s.process_key(b'u' as u32);
        assert_eq!(r.preedit, "ybu|li");
        assert!(r.candidates.iter().any(|c| c.text == "有利"));
    }

    #[test]
    fn moran_ctrl_l_rotation_aux_steal_and_idle_ctrl_passthrough() {
        let mut s = moran_zrm_session(Config::default());

        // Idle Ctrl shortcuts MUST pass through (`handled: false`)!
        for k in [b'l', b'o', b't', b'i', b's', b'q', b'u', b'x', b'k'] {
            let r = s.process_key_with_modifiers(u32::from(k), MOD_CTRL);
            assert!(!r.handled, "idle Ctrl+{} must pass through", char::from(k));
        }

        // Ctrl+L segmentation rotation on 5-key `dazju`: `3-2` <-> `2-3`!
        type_ascii(&mut s, "dazju");
        let r1 = s.process_key_with_modifiers(b'l' as u32, MOD_CTRL);
        assert!(r1.handled);
        assert!(r1.preedit == "da'zju" || r1.preedit == "daz'ju", "preedit={}", r1.preedit);
        let r2 = s.process_key_with_modifiers(b'l' as u32, MOD_CTRL);
        assert_ne!(r2.preedit, r1.preedit);
        s.process_key(KEY_ESCAPE);

        // Ctrl+O / Ctrl+L aux steal & return:
        // Type `mzfadsl` (`mz`=`没`, `fa`=`法`, `d`=`法` aux `氵`? -> `法`=`dq` -> `mzfad` is `没法` + aux `d`,
        // leaving `sl`!). Select `没法` (consumed `mzfad`, `last_token_had_aux = true`), then Ctrl+O steals `d` -> `dsl` (`动`!)!
        let r = type_ascii(&mut s, "mzfadsl");
        let mf_idx = r
            .candidates
            .iter()
            .position(|c| c.text == "没法")
            .expect("没法 present");
        let r = s.process_key(u32::from(b'1') + mf_idx as u32);
        assert!(r.preedit.starts_with("没法"));
        let before = r.preedit.clone();
        let r_steal = s.process_key_with_modifiers(b'o' as u32, MOD_CTRL);
        assert_eq!(r_steal.preedit, "没法dsl", "before={before}");
        // Pressing Ctrl+O again returns the stolen aux byte!
        let r_ret = s.process_key_with_modifiers(b'o' as u32, MOD_CTRL);
        assert_eq!(r_ret.preedit, before);
    }

    #[test]
    fn moran_pins_panacea_live_toggles_and_traditional_learns_simplified() {
        let mut s = moran_zrm_session(Config::default());

        // Ctrl+T pins candidate #2 (`拟好`) on `nihk` to #1 with 📌!
        let r = type_ascii(&mut s, "nihk");
        assert_eq!(r.candidates[0].text, "你好");
        let nh2 = r.candidates.iter().position(|c| c.text == "拟好").expect("拟好");
        for _ in 0..nh2 {
            s.process_key(KEY_ARROW_RIGHT);
        }
        let r_pin = s.process_key_with_modifiers(b't' as u32, MOD_CTRL);
        assert_eq!(r_pin.candidates[0].text, "拟好");
        assert!(r_pin.candidates[0].comment.contains('📌'));
        // Ctrl+T again unpins it!
        let r_unpin = s.process_key_with_modifiers(b't' as u32, MOD_CTRL);
        assert_eq!(r_unpin.candidates[0].text, "你好");
        s.process_key(KEY_ESCAPE);

        // Panacea `tnfb//tbnkfgbk`: builds `头脑风暴` and pins it under `tnfb`!
        let r_pan = type_ascii(&mut s, "tnfb//tbnkfgbk");
        assert!(r_pan.code_line.contains("〔加词 | tnfb〕"), "code_line={}", r_pan.code_line);
        let r_commit = s.process_key(KEY_SPACE);
        assert_eq!(r_commit.commit_text.as_deref(), Some("头脑风暴"));
        // Typing `tnfb` now immediately surfaces pinned `头脑风暴 📌` at #1!
        let r_check = type_ascii(&mut s, "tnfb");
        assert_eq!(r_check.candidates[0].text, "头脑风暴");
        assert!(r_check.candidates[0].comment.contains('📌'));
        s.process_key(KEY_ESCAPE);

        // Live toggles while composing: Ctrl+I (chaifen), Ctrl+. (pinyin), Ctrl+U (unicode),
        // Ctrl+S (Traditional output while commit_context learns Simplified!).
        type_ascii(&mut s, "ls"); // 龙
        let r_i = s.process_key_with_modifiers(b'i' as u32, MOD_CTRL);
        assert!(s.config().shuangpin_chaifen);
        assert!(r_i.candidates[0].comment.contains('〔'));
        let r_dot = s.process_key_with_modifiers(b'.' as u32, MOD_CTRL);
        assert!(s.config().shuangpin_pinyin_hint);
        assert!(r_dot.candidates[0].comment.contains("lóng"));
        let r_u = s.process_key_with_modifiers(b'u' as u32, MOD_CTRL);
        assert!(s.config().shuangpin_unicode_hint);
        assert!(r_u.candidates[0].comment.contains("[U+"));
        let r_s = s.process_key_with_modifiers(b's' as u32, MOD_CTRL);
        assert!(s.config().shuangpin_traditional);
        assert_eq!(r_s.candidates[0].text, "龍");
        let r_out = s.process_key(KEY_SPACE);
        assert_eq!(r_out.commit_text.as_deref(), Some("龍"));
        assert!(
            s.commit_context().ends_with('龙') && !s.commit_context().contains('龍'),
            "LM context learns genuine Simplified, got {:?}",
            s.commit_context()
        );
    }

    #[test]
    fn moran_smart_semicolon_quick_symbols_shorthands_and_special_modes() {
        // 1. Smart `;` skips Emoji on page 1 (`ls` -> `龙`, `🐉` Emoji, ... -> `;` skips `🐉`!).
        let mut cfg = Config::default();
        cfg.ascii_punct = 1;
        cfg.shuangpin_emoji = true;
        cfg.shuangpin_smart_semicolon = true;
        let mut s = moran_zrm_session(cfg);
        let r = type_ascii(&mut s, "ls");
        assert!(r.candidates.len() >= 2);
        if r.candidates[1].text.chars().all(|c| !crate::spacing::is_cjk(c)) {
            let r_semi = s.process_key(b';' as u32);
            let committed = r_semi.commit_text.expect("smart ; commits");
            assert!(
                committed != r.candidates[1].text,
                "smart ; must skip Emoji candidate {}",
                r.candidates[1].text
            );
        } else {
            s.process_key(KEY_ESCAPE);
        }

        // 2. Idle `;` default OFF -> commits `；`.
        let r_idle = s.process_key(b';' as u32);
        assert_eq!(r_idle.commit_text.as_deref(), Some("；"));

        // 3. Idle `;` Quick Symbols ON -> `;w` = `？`, `;d` repeats last committed!
        cfg.shuangpin_quick_symbols = true;
        cfg.shuangpin_shorthands = true;
        s.set_config(cfg);
        let r = type_ascii(&mut s, "nihk");
        assert_eq!(r.candidates[0].text, "你好");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("你好"));
        let r_stage = s.process_key(b';' as u32);
        assert!(r_stage.handled && r_stage.commit_text.is_none() && r_stage.preedit == ";");
        assert_eq!(s.process_key(b'd' as u32).commit_text.as_deref(), Some("你好"));
        s.process_key(b';' as u32);
        assert_eq!(s.process_key(b'w' as u32).commit_text.as_deref(), Some("？"));

        // 4. Shorthands: `kj` (`看`) + Shift+B -> `看不看`!
        let r_k = type_ascii(&mut s, "kj");
        assert_eq!(r_k.candidates[0].text, "看");
        let r_sh = s.process_key_with_modifiers(b'B' as u32, MOD_SHIFT);
        assert_eq!(r_sh.commit_text.as_deref(), Some("看不看"));

        // 5. Reverse lookup, `/` symbols, Numbers `S123.45`, Unicode `U9b54`, English + Ctrl+K.
        assert!(s.process_key(b'`' as u32).commit_text.is_none());
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("`"));

        let r_rev = type_ascii(&mut s, "olfmumu");
        assert!(r_rev.candidates.iter().any(|c| c.text == "林"));
        s.process_key(KEY_ESCAPE);

        let r_num = type_ascii(&mut s, "S123.45");
        assert_eq!(r_num.candidates[0].text, "一百二十三点四五");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("一百二十三点四五"));

        let r_uni = type_ascii(&mut s, "U9b54");
        assert_eq!(r_uni.candidates[0].text, "魔");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("魔"));

        let r_sym = type_ascii(&mut s, "/orz");
        assert!(!r_sym.candidates.is_empty());
        s.process_key(KEY_ESCAPE);

        // English `/add` records user word (auto_space inserts leading space after CJK `魔`),
        // then Ctrl+K deletes it!
        let r_add = type_ascii(&mut s, "ZxyTest/add");
        assert_eq!(r_add.candidates[0].text, "ZxyTest");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some(" ZxyTest"));
        let r_find = type_ascii(&mut s, "ZxyT");
        assert_eq!(r_find.candidates[0].text, "ZxyTest");
        let r_del = s.process_key_with_modifiers(b'k' as u32, MOD_CTRL);
        assert!(r_del.handled);
        s.process_key(KEY_ESCAPE);
    }

    #[test]
    fn moran_fushai_mode_strips_tail_aux_and_restores_on_backspace() {
        let mut cfg = Config::default();
        cfg.shuangpin_mode = crate::config::ShuangpinMode::AuxFilter;
        cfg.shuangpin_sentence_priority = false;
        cfg.shuangpin_aux_priority = false;
        let mut s = moran_zrm_session(cfg);

        // `fuulmouii` -> `辅` is #1 (`consumed_bytes = 2`, `strip_tail_aux = 1`).
        let r = type_ascii(&mut s, "fuulmouii");
        assert_eq!(r.candidates[0].text, "辅");
        let r_sel = s.process_key(KEY_SPACE);
        assert!(r_sel.commit_text.is_none());
        assert_eq!(r_sel.preedit, "辅ulmoui", "tail aux `i` stripped and `fu` confirmed!");

        // Backspace past cursor 0 restores BOTH `fu` AND stripped tail aux `i`!
        let mut cur = r_sel;
        // Move to start via Escape? No, test Backspace when cursor_pos == 0 by jumping/deleting:
        // Directly confirm rest? Better: test `fu` + `i` on `fuulmoui` after Backspace unconfirm!
        // First backspace 6 bytes of `ulmoui` -> `辅`, then 1 more Backspace unconfirms `辅` -> `fu|i` -> wait:
        for _ in 0..6 {
            cur = s.process_key(KEY_BACKSPACE);
        }
        assert_eq!(cur.preedit, "辅");
        let r_un = s.process_key(KEY_BACKSPACE);
        assert_eq!(r_un.preedit, "fu|i", "restored consumed `fu` + stripped tail aux `i`!");
    }

    #[test]
    fn undo_delete_restores_table_codes_and_clears_after_typing() {
        let mut s = session();
        assert!(!s.process_key(KEY_UNDO_DELETE).handled);

        s.process_key(b'a' as u32);
        s.process_key(b'a' as u32);
        let r1 = s.process_key(KEY_BACKSPACE);
        assert_eq!(r1.preedit, "a");
        let r2 = s.process_key(KEY_BACKSPACE);
        assert_eq!(r2.preedit, "");
        // Extra backspace while empty does not drop the undo history.
        let r3 = s.process_key(KEY_BACKSPACE);
        assert!(!r3.handled);

        let u1 = s.process_key(KEY_UNDO_DELETE);
        assert!(u1.handled);
        assert_eq!(u1.preedit, "a");
        assert!(!u1.candidates.is_empty());

        let u2 = s.process_key(KEY_UNDO_DELETE);
        assert!(u2.handled);
        assert_eq!(u2.preedit, "aa");
        assert_eq!(u2.candidates[0].text, "式");

        // Stack now empty.
        assert!(!s.process_key(KEY_UNDO_DELETE).handled);

        // Typing a new key clears any remaining undo stack.
        s.process_key(KEY_BACKSPACE);
        s.process_key(b'd' as u32);
        assert!(!s.process_key(KEY_UNDO_DELETE).handled);
    }

    #[test]
    fn undo_delete_restores_shuangpin_codes_confirmed_segments_and_panacea() {
        let mut cfg = Config::default();
        cfg.shuangpin_quick_symbols = true;
        cfg.ascii_punct = 1;
        let mut s = moran_zrm_session(cfg);

        // 1. Delete & undo across confirmed segment boundary (`你好` + `hk`).
        type_ascii(&mut s, "nihkhk");
        let confirmed = s.process_key(b'1' as u32);
        if confirmed.commit_text.is_none() {
            let before = confirmed.preedit.clone();
            let step1 = s.process_key(KEY_BACKSPACE);
            let step2 = s.process_key(KEY_BACKSPACE);
            let step3 = s.process_key(KEY_BACKSPACE);
            assert_ne!(step3.preedit, before);
            let u1 = s.process_key(KEY_UNDO_DELETE);
            assert!(u1.handled);
            assert_eq!(u1.preedit, step2.preedit);
            let u2 = s.process_key(KEY_UNDO_DELETE);
            assert!(u2.handled);
            assert_eq!(u2.preedit, step1.preedit);
            let u3 = s.process_key(KEY_UNDO_DELETE);
            assert!(u3.handled);
            assert_eq!(u3.preedit, before);
        }
        s.process_key(KEY_ESCAPE);

        // 2. Delete & undo panacea `ab//ni`.
        let pan = type_ascii(&mut s, "ab//ni");
        assert!(pan.code_line.contains("〔加词 | ab〕"));
        assert_eq!(s.process_key(KEY_BACKSPACE).preedit, "ab//n");
        assert_eq!(s.process_key(KEY_BACKSPACE).preedit, "ab//");
        assert_eq!(s.process_key(KEY_BACKSPACE).preedit, "ab/");

        assert_eq!(s.process_key(KEY_UNDO_DELETE).preedit, "ab//");
        assert_eq!(s.process_key(KEY_UNDO_DELETE).preedit, "ab//n");
        let restored = s.process_key(KEY_UNDO_DELETE);
        assert_eq!(restored.preedit, "ab//ni");
        assert!(restored.code_line.contains("〔加词 | ab〕"));
        s.process_key(KEY_ESCAPE);

        // 3. Delete & undo quick symbol pending (`;`).
        let qs = s.process_key(b';' as u32);
        assert_eq!(qs.code_line, "; 〔快符〕");
        let bs = s.process_key(KEY_BACKSPACE);
        assert!(bs.preedit.is_empty());
        let restored_qs = s.process_key(KEY_UNDO_DELETE);
        assert!(restored_qs.handled);
        assert_eq!(restored_qs.code_line, "; 〔快符〕");
    }

    /// Regression for the reported Shift+P / Shift+R bug:
    /// typing a Chinese sentence ("你能给这个仓库提一个") then holding Shift+P
    /// and Shift+R followed by "ma" + Space must commit the focused candidate
    /// before 'P' (with smart spacing), then release 'R' while idle, then
    /// commit " 吗" -> "你能给这个仓库提一个 PR 吗", never leaking "PR" in
    /// front of an uncommitted preedit.
    #[test]
    fn shift_capitals_and_symbols_while_composing_top_commit_before_appending() {
        let lex = Arc::new(PinyinLexicon::parse(
            "\
提一个\ttiyige\t5000
题一个\ttiyige\t1000
吗\tma\t5000
",
        ));
        let cfg = Config {
            ascii_punct: 1,
            english_punct_after_alnum: true,
            semicolon_quote_select: true,
            show_code_in_window: true,
            vertical_candidates: true,
            auto_space: true,
            ..Config::default()
        };
        let mut s = Session::pinyin(Arc::clone(&lex), cfg);

        let composing = type_ascii(&mut s, "tiyige");
        assert_eq!(composing.candidates[0].text, "提一个");

        // Shift+P top-commits the focused candidate + spaced 'P' and clears composition.
        let r_p = s.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_p.handled, "Shift+P mid-composition must be consumed");
        assert_eq!(
            r_p.commit_text.as_deref(),
            Some("提一个 P"),
            "focused candidate must commit before P with auto-space"
        );
        assert!(r_p.preedit.is_empty(), "composition must end after top-commit");
        assert!(r_p.candidates.is_empty());

        // Shift+R now arrives while idle after 'P': passes straight to host as 'R'.
        let r_r = s.process_key_with_modifiers(b'R' as u32, MOD_SHIFT);
        assert!(!r_r.handled, "Shift+R while idle after P passes through to host");
        assert!(r_r.commit_text.is_none());

        // Typing "ma" + Space commits " 吗" (spaced after 'R').
        type_ascii(&mut s, "ma");
        let r_ma = s.process_key(KEY_SPACE);
        assert_eq!(r_ma.commit_text.as_deref(), Some(" 吗"));

        // Focusing candidate #2 then pressing Shift+P commits candidate #2 + ' P'.
        type_ascii(&mut s, "tiyige");
        s.process_key(KEY_ARROW_DOWN);
        let r_second = s.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_second.handled);
        assert_eq!(r_second.commit_text.as_deref(), Some("题一个 P"));

        // Unmapped symbol while composing top-commits focused candidate + literal symbol.
        type_ascii(&mut s, "ma");
        let r_at = s.process_key(b'@' as u32);
        assert!(r_at.handled);
        assert_eq!(r_at.commit_text.as_deref(), Some(" 吗@"));
        assert!(r_at.preedit.is_empty());

        // English punctuation mode while composing also top-commits focused candidate + symbol.
        let mut s_en = Session::pinyin(
            lex,
            Config {
                ascii_punct: 0,
                auto_space: true,
                ..Config::default()
            },
        );
        type_ascii(&mut s_en, "ma");
        let r_comma = s_en.process_key(b',' as u32);
        assert!(r_comma.handled);
        assert_eq!(r_comma.commit_text.as_deref(), Some("吗,"));
        assert!(r_comma.preedit.is_empty());

        // No-candidate composition + Shift+P falls back to raw code + 'P' (no extra space).
        type_ascii(&mut s_en, "xyz");
        let r_raw = s_en.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_raw.handled);
        assert_eq!(r_raw.commit_text.as_deref(), Some("xyzP"));
        assert!(r_raw.preedit.is_empty());

        // Shuangpin: unmapped symbol and (when English off) Shift+letter also top-commit.
        let mut sp_cfg = Config::default();
        sp_cfg.ascii_punct = 1;
        sp_cfg.shuangpin_english = false;
        sp_cfg.auto_space = true;
        let mut sp = moran_zrm_session(sp_cfg);
        type_ascii(&mut sp, "nihk");
        let r_sp_p = sp.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_sp_p.handled);
        assert_eq!(r_sp_p.commit_text.as_deref(), Some("你好 P"));
        assert!(r_sp_p.preedit.is_empty());

        type_ascii(&mut sp, "nihk");
        let r_sp_at = sp.process_key(b'@' as u32);
        assert!(r_sp_at.handled);
        assert_eq!(r_sp_at.commit_text.as_deref(), Some(" 你好@"));
        assert!(r_sp_at.preedit.is_empty());

        // Reverse lookup (`ni` -> 你): Shift+P and unmapped symbols also top-commit and close lookup.
        let rev_dict = Arc::new(Dictionary::parse_str("a\t工\t100\n").expect("table"));
        let rev_lex = Arc::new(PinyinLexicon::parse("你\tni\t100\n"));
        let lookup = Arc::new(ReverseLookup::from_lexicon(rev_lex, Arc::clone(&rev_dict)));
        let mut rev = Session::with_config(
            rev_dict,
            Config {
                ascii_punct: 1,
                english_punct_after_alnum: true,
                auto_space: true,
                ..Config::default()
            },
        )
        .with_reverse(lookup);
        type_ascii(&mut rev, "`ni");
        let r_rev_p = rev.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_rev_p.handled);
        assert_eq!(r_rev_p.commit_text.as_deref(), Some("你 P"));
        assert!(r_rev_p.preedit.is_empty());
        // After top-committing "你 P", `last_char` is `'P'`, so `:` stages as English punctuation.
        let r_colon = rev.process_key(b':' as u32);
        assert!(r_colon.handled);
        assert_eq!(r_colon.preedit, ":");
    }

    /// Exact end-to-end reproduction of the reported whole-sentence Quanpin bug
    /// with the shipped `py.hdict` lexicon and n-gram model (when present):
    /// `ninenggeizhegecangkutiyige` + Shift+P + Shift+R + `ma` + Space ->
    /// `你能给这个仓库提一个 PR 吗`.
    #[test]
    fn quanpin_sentence_shift_pr_ma_commits_in_order() {
        let Some(model) = shipped_model() else { return };
        let table = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/pinyin/py.hdict");
        let Ok(lex) = PinyinLexicon::load(&table) else { return };
        let cfg = Config {
            ascii_punct: 1,
            english_punct_after_alnum: true,
            semicolon_quote_select: true,
            show_code_in_window: true,
            vertical_candidates: true,
            auto_space: true,
            ..Config::default()
        };
        let mut s = Session::pinyin_sentence(Arc::new(lex), model, None, cfg);

        let composing = type_ascii(&mut s, "ninenggeizhegecangkutiyige");
        assert_eq!(composing.candidates[0].text, "你能给这个仓库提一个");

        let mut host_text = String::new();
        let r_p = s.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_p.handled);
        assert!(r_p.preedit.is_empty());
        host_text.push_str(r_p.commit_text.as_deref().unwrap_or(""));

        let r_r = s.process_key_with_modifiers(b'R' as u32, MOD_SHIFT);
        assert!(!r_r.handled);
        host_text.push('R');

        type_ascii(&mut s, "ma");
        let r_ma = s.process_key(KEY_SPACE);
        assert!(r_ma.handled);
        host_text.push_str(r_ma.commit_text.as_deref().unwrap_or(""));

        assert_eq!(host_text, "你能给这个仓库提一个 PR 吗");
    }

    fn moran_quanpin_session(cfg: Config) -> Session {
        use crate::shuangpin::{EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets};
        let pinyin_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/pinyin");
        let lex = Arc::new(PinyinLexicon::parse(
            "\
的\tde\t50000
你\tni\t40000
好\thao\t45000
你好\tnihao\t30000
拟好\tnihao\t5000
吗\tma\t35000
有\tyou\t35000
利\tli\t20000
力\tli\t18000
有利\tyouli\t15000
有力\tyouli\t14000
加\tjia\t12000
见\tjian\t28000
连\tlian\t12000
链\tlian\t11000
接\tjie\t15000
连接\tlianjie\t16000
链接\tlianjie\t14000
看\tkan\t25000
龙\tlong\t20000
隆\tlong\t15000
林\tlin\t15000
灵\tling\t14000
住\tzhu\t15000
租\tzu\t12000
在\tzai\t20000
爱\tai\t25000
先\txian\t30000
西\txi\t20000
安\tan\t20000
西安\txian\t22000
辅\tfu\t8000
夫\tfu\t20000
数\tshu\t18000
模\tmo\t15000
式\tshi\t18000
模式\tmoshi\t25000
吃\tchi\t20000
饭\tfan\t22000
吃饭\tchifan\t30000
头\ttou\t15000
脑\tnao\t15000
风\tfeng\t15000
暴\tbao\t15000
头脑\ttounao\t12000
风暴\tfengbao\t12000
开发\tkaifa\t20000
",
        ));
        let assets = ShuangpinAssets::load_for_scheme(
            Some(&pinyin_dir),
            &SharedShuangpinTables::new(),
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        Session::pinyin_with_assets(lex, assets, cfg)
    }

    #[test]
    fn moran_quanpin_inline_aux_progressive_tab_ctrl_l_o_and_undo() {
        let mut s = moran_quanpin_session(Config::default());

        // Idle Ctrl shortcuts MUST pass through (`handled: false`)!
        for k in [b'l', b'o', b't', b'i', b's', b'q', b'u', b'x', b'k'] {
            let r = s.process_key_with_modifiers(u32::from(k), MOD_CTRL);
            assert!(!r.handled, "idle Ctrl+{} must pass through", char::from(k));
        }

        // Inline backtick aux: `youli`h` -> `有利`, `youli`g` -> `有力`.
        assert_eq!(type_ascii(&mut s, "youli`h").candidates[0].text, "有利");
        s.process_key(KEY_ESCAPE);
        assert_eq!(type_ascii(&mut s, "youli`g").candidates[0].text, "有力");
        s.process_key(KEY_ESCAPE);

        // `ni`rehao`nzma` -> `你好吗` (code_line shows `ni[re] hao[nz] ma`).
        let r_sent = type_ascii(&mut s, "ni`rehao`nzma");
        assert_eq!(r_sent.candidates[0].text, "你好吗");
        assert_eq!(r_sent.code_line, "ni[re] hao[nz] ma");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("你好吗"));

        // Ctrl+L segmentation rotation on `xian`: `xian` <-> `xi'an` (`先` <-> `西安`).
        let r_x = type_ascii(&mut s, "xian");
        assert_eq!(r_x.candidates[0].text, "先");
        let r_rot = s.process_key_with_modifiers(b'l' as u32, MOD_CTRL);
        assert_eq!(r_rot.preedit, "xi'an");
        assert_eq!(r_rot.candidates[0].text, "西安");
        let r_rot2 = s.process_key_with_modifiers(b'l' as u32, MOD_CTRL);
        assert_eq!(r_rot2.preedit, "xian");
        s.process_key(KEY_ESCAPE);

        // Progressive confirm + Tab cursor jump + Backspace unconfirm + KEY_UNDO_DELETE.
        let r_prog = type_ascii(&mut s, "nihaonihao");
        let idx = r_prog
            .candidates
            .iter()
            .position(|c| c.text == "你好")
            .expect("prefix 你好");
        let r_step = s.process_key(u32::from(b'1') + idx as u32);
        assert_eq!(r_step.preedit, "你好nihao");
        let r_tab = s.process_key_with_modifiers(KEY_TAB, 0);
        assert_eq!(r_tab.preedit, "你好ni|hao");
        s.process_key(KEY_BACKSPACE); // 你好n|hao
        s.process_key(KEY_BACKSPACE); // 你好|hao
        let r_unconfirm = s.process_key(KEY_BACKSPACE);
        assert_eq!(r_unconfirm.preedit, "nihao|hao");
        let r_undo = s.process_key(KEY_UNDO_DELETE);
        assert_eq!(r_undo.preedit, "你好|hao");
        s.process_key(KEY_ESCAPE);

        // Ctrl+O aux steal & return (`hao`nzai` -> pick `好` -> Ctrl+O steals `z` -> `好zai`).
        let r_oz = type_ascii(&mut s, "hao`nzai");
        let hao_idx = r_oz.candidates.iter().position(|c| c.text == "好").expect("好");
        let r_conf = s.process_key(u32::from(b'1') + hao_idx as u32);
        assert_eq!(r_conf.preedit, "好ai");
        let r_steal = s.process_key_with_modifiers(b'o' as u32, MOD_CTRL);
        assert_eq!(r_steal.preedit, "好zai");
        assert_eq!(r_steal.candidates[0].text, "在");
        let r_ret = s.process_key_with_modifiers(b'o' as u32, MOD_CTRL);
        assert_eq!(r_ret.preedit, "好ai");
    }

    #[test]
    fn moran_quanpin_fixed_pins_panacea_toggles_tools_and_smart_capitals() {
        let mut cfg = Config::default();
        cfg.ascii_punct = 1;
        cfg.shuangpin_quick_symbols = true;
        cfg.shuangpin_shorthands = true;
        let mut s = moran_quanpin_session(cfg);

        // 1. Fixed quick codes + Ctrl+X inflexible toggle (`d` -> `的 ⚡️`, `wtgt` -> `维特根斯坦 ⚡️`).
        let r_d = type_ascii(&mut s, "d");
        assert_eq!(r_d.candidates[0].text, "的");
        assert!(r_d.candidates[0].comment.contains("⚡️"));
        s.process_key(KEY_ESCAPE);

        let r_wtgt = type_ascii(&mut s, "wtgt");
        assert_eq!(r_wtgt.candidates[0].text, "维特根斯坦");
        let r_inf = s.process_key_with_modifiers(b'x' as u32, MOD_CTRL);
        assert!(r_inf.handled && s.config().shuangpin_inflexible);
        s.process_key(KEY_ESCAPE);

        // 2. Ctrl+T pinning + `//` panacea.
        let r_pin_q = type_ascii(&mut s, "nihao");
        let nh2 = r_pin_q.candidates.iter().position(|c| c.text == "拟好").expect("拟好");
        for _ in 0..nh2 {
            s.process_key(KEY_ARROW_RIGHT);
        }
        let r_pinned = s.process_key_with_modifiers(b't' as u32, MOD_CTRL);
        assert_eq!(r_pinned.candidates[0].text, "拟好");
        assert!(r_pinned.candidates[0].comment.contains('📌'));
        let _ = s.process_key_with_modifiers(b't' as u32, MOD_CTRL);
        s.process_key(KEY_ESCAPE);

        let r_pan = type_ascii(&mut s, "tnfb//tounaofengbao");
        assert!(r_pan.code_line.contains("〔加词 | tnfb〕"), "{}", r_pan.code_line);
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("头脑风暴"));
        assert_eq!(type_ascii(&mut s, "tnfb").candidates[0].text, "头脑风暴");
        s.process_key(KEY_ESCAPE);

        // 3. Live toggles: Ctrl+I (chaifen), Ctrl+. (pinyin), Ctrl+U (unicode),
        //    Ctrl+S (Traditional while commit_context learns Simplified), Ctrl+Q (Emoji), Ctrl+Shift+G.
        type_ascii(&mut s, "long");
        let r_i = s.process_key_with_modifiers(b'i' as u32, MOD_CTRL);
        assert!(r_i.candidates[0].comment.contains('〔'));
        let r_dot = s.process_key_with_modifiers(b'.' as u32, MOD_CTRL);
        assert!(r_dot.candidates[0].comment.contains("lóng"));
        let r_u = s.process_key_with_modifiers(b'u' as u32, MOD_CTRL);
        assert!(r_u.candidates[0].comment.contains("[U+"));
        let r_q = s.process_key_with_modifiers(b'q' as u32, MOD_CTRL);
        assert!(s.config().shuangpin_emoji && r_q.candidates.len() >= 2);
        let r_g = s.process_key_with_modifiers(b'g' as u32, MOD_CTRL | MOD_SHIFT);
        assert!(r_g.handled && s.config().shuangpin_extended_charset);
        let r_s = s.process_key_with_modifiers(b's' as u32, MOD_CTRL);
        assert_eq!(r_s.candidates[0].text, "龍");
        assert_eq!(s.process_key(KEY_SPACE).commit_text.as_deref(), Some("龍"));
        assert!(s.commit_context().ends_with('龙') && !s.commit_context().contains('龍'));
        // Reset toggles for subsequent checks.
        let mut reset_cfg = s.config();
        reset_cfg.shuangpin_traditional = false;
        reset_cfg.shuangpin_emoji = false;
        s.set_config(reset_cfg);

        // 4. Quick symbols (`;w`, `;d`) + shorthands (`Shift+B`) + special tools (`orq`, `S123.45`, `U9b54`, `/orz`, `olfmumu`, `obhhsp`, `hao``z`, ``` ``nz ```).
        assert_eq!(s.process_key(b';' as u32).preedit, ";");
        assert_eq!(s.process_key(b'w' as u32).commit_text.as_deref(), Some("？"));
        type_ascii(&mut s, "kan");
        assert_eq!(
            s.process_key_with_modifiers(b'B' as u32, MOD_SHIFT).commit_text.as_deref(),
            Some("看不看")
        );
        assert_eq!(type_ascii(&mut s, "orq").candidates[0].text.len(), 10);
        s.process_key(KEY_ESCAPE);
        let r_num = type_ascii(&mut s, "S123.45");
        assert_eq!(r_num.candidates[0].text, "一百二十三点四五");
        s.process_key(KEY_ESCAPE);
        let r_uni = type_ascii(&mut s, "U9b54");
        assert_eq!(r_uni.candidates[0].text, "魔");
        s.process_key(KEY_ESCAPE);
        assert!(!type_ascii(&mut s, "/orz").candidates.is_empty());
        s.process_key(KEY_ESCAPE);
        let r_zrlf = type_ascii(&mut s, "`mumu");
        let lin = r_zrlf.candidates.iter().find(|c| c.text == "林").expect("林");
        assert!(lin.comment.contains("lin["), "comment={}", lin.comment);
        s.process_key(KEY_ESCAPE);
        assert!(!type_ascii(&mut s, "obhhsp").candidates.is_empty());
        s.process_key(KEY_ESCAPE);
        assert_eq!(type_ascii(&mut s, "hao``z").candidates[0].text, "好");
        s.process_key(KEY_ESCAPE);
        assert!(type_ascii(&mut s, "``nz").candidates.iter().any(|c| c.text == "好"));
        s.process_key(KEY_ESCAPE);

        // 5. English mixed input (`iPhone`, `macOS`, `/add`, `Ctrl+K`) + Shift+Uppercase top-commit (`PR`).
        assert!(type_ascii(&mut s, "iP").candidates.iter().any(|c| c.text == "iPad"));
        assert!(type_ascii(&mut s, "hone").candidates.iter().any(|c| c.text == "iPhone"));
        s.process_key(KEY_ESCAPE);
        assert_eq!(type_ascii(&mut s, "macO").candidates[0].text, "macOS");
        s.process_key(KEY_ESCAPE);

        let r_add = type_ascii(&mut s, "ZxyTest/add");
        assert_eq!(r_add.candidates[0].text, "ZxyTest");
        let _ = s.process_key(KEY_SPACE);
        assert_eq!(type_ascii(&mut s, "ZxyT").candidates[0].text, "ZxyTest");
        let _ = s.process_key_with_modifiers(b'k' as u32, MOD_CTRL);
        s.process_key(KEY_ESCAPE);
        // Idle Enter clears caret `last_char` before starting fresh Chinese input.
        s.process_key(KEY_ENTER);

        // Shift+P while composing Chinese (`nihao`) top-commits `你好 P`, then idle `Shift+R` passes through!
        type_ascii(&mut s, "nihao");
        let mut sh_cfg = s.config();
        sh_cfg.shuangpin_shorthands = false;
        s.set_config(sh_cfg);
        let r_top_p = s.process_key_with_modifiers(b'P' as u32, MOD_SHIFT);
        assert!(r_top_p.handled);
        assert_eq!(r_top_p.commit_text.as_deref(), Some("你好 P"));
        let r_idle_r = s.process_key_with_modifiers(b'R' as u32, MOD_SHIFT);
        assert!(!r_idle_r.handled, "idle Shift+R after uppercase P passes through");
    }

    #[test]
    fn moran_quanpin_fushai_mode_strips_tail_aux_and_restores_on_backspace() {
        let mut cfg = Config::default();
        cfg.shuangpin_mode = crate::config::ShuangpinMode::AuxFilter;
        cfg.shuangpin_sentence_priority = false;
        cfg.shuangpin_aux_priority = false;
        let mut s = moran_quanpin_session(cfg);

        let r = type_ascii(&mut s, "fushumoshi`i");
        assert_eq!(r.candidates[0].text, "辅");
        let r_sel = s.process_key(KEY_SPACE);
        assert!(r_sel.commit_text.is_none());
        assert_eq!(r_sel.preedit, "辅shumoshi");

        let mut cur = r_sel;
        for _ in 0..8 {
            cur = s.process_key(KEY_BACKSPACE);
        }
        assert_eq!(cur.preedit, "辅");
        let r_un = s.process_key(KEY_BACKSPACE);
        assert_eq!(r_un.preedit, "fu|`i");
    }

    #[test]
    fn moran_quanpin_code_line_stays_faithful_to_typed_input() {
        use crate::shuangpin::{EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets};
        let pinyin_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/pinyin");
        let lex = Arc::new(PinyinLexicon::parse(
            "\
没\tmei\t50000
高\tgao\t45000
你好\tnihao\t30000
开发\tkaifa\t20000
",
        ));
        let assets = ShuangpinAssets::load_for_scheme(
            Some(&pinyin_dir),
            &SharedShuangpinTables::new(),
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        let mut s = Session::pinyin_with_assets(lex, assets, Config::default());

        // Single-letter quick code `m` -> `没 ⚡️` must keep code_line == "m", not "mei".
        let r_m = type_ascii(&mut s, "m");
        assert_eq!(r_m.candidates[0].text, "没");
        assert_eq!(r_m.preedit, "m");
        assert_eq!(r_m.code_line, "m");
        s.process_key(KEY_ESCAPE);

        // Partial prefix `ga` -> `高` must keep code_line == "ga", not "gao".
        let r_ga = type_ascii(&mut s, "ga");
        assert_eq!(r_ga.candidates[0].text, "高");
        assert_eq!(r_ga.preedit, "ga");
        assert_eq!(r_ga.code_line, "ga");
        s.process_key(KEY_ESCAPE);

        // Jianpin `kf` -> `开发` must keep code_line == "kf", not "kai fa".
        let r_kf = type_ascii(&mut s, "kf");
        assert_eq!(r_kf.candidates[0].text, "开发");
        assert_eq!(r_kf.preedit, "kf");
        assert_eq!(r_kf.code_line, "kf");
        s.process_key(KEY_ESCAPE);

        // Complete syllables `nihao` -> `你好` formats as `ni hao`.
        let r_nh = type_ascii(&mut s, "nihao");
        assert_eq!(r_nh.candidates[0].text, "你好");
        assert_eq!(r_nh.preedit, "nihao");
        assert_eq!(r_nh.code_line, "ni hao");
        s.process_key(KEY_ESCAPE);

        // Panacea query `ab//m` keeps `〔加词 | ab〕 m`, not `〔加词 | ab〕 mei`.
        let r_pan = type_ascii(&mut s, "ab//m");
        assert_eq!(r_pan.preedit, "ab//m");
        assert_eq!(r_pan.code_line, "〔加词 | ab〕 m");
    }

    #[test]
    fn quanpin_sentence_incomplete_tail_and_english_mixing() {
        use crate::shuangpin::{EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets};
        let Some(model) = shipped_model() else { return };
        let pinyin_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/pinyin");
        let lex = Arc::new(PinyinLexicon::parse(
            "\
高\tgao\t50000
的\tde\t60000
矮\tai\t40000
胖\tpang\t40000
瘦\tshou\t40000
高的\tgaode\t30000
里\tli\t40000
奴\tnu\t20000
太\ttai\t30000
累\tlei\t30000
",
        ));
        let assets = ShuangpinAssets::load_for_scheme(
            Some(&pinyin_dir),
            &SharedShuangpinTables::new(),
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        let mut s = Session::pinyin_sentence_with_assets(
            lex,
            model,
            None,
            None,
            assets,
            Config::default(),
        );

        for (query, expected_en) in [("linux", "Linux"), ("detail", "detail"), ("iphone", "iPhone")] {
            let r = type_ascii(&mut s, query);
            assert_eq!(r.candidates[0].text, expected_en, "query={query}: {:?}", r.candidates);
            assert_eq!(r.preedit, query);
            assert_eq!(r.code_line, query);
            s.process_key(KEY_ESCAPE);
        }

        let r_sent = type_ascii(&mut s, "gaodeaidepangdeshoud");
        assert_eq!(r_sent.candidates[0].text, "高的矮的胖的瘦的", "{:?}", r_sent.candidates);
        assert_eq!(r_sent.preedit, "gaodeaidepangdeshoud");
        assert_eq!(r_sent.code_line, "gao de ai de pang de shou d");
    }

    /// Helper: page through `s` until a candidate matching `target` is visible,
    /// and select it with its digit key (returns the EngineResponse of selection).
    fn find_and_select(s: &mut Session, target: &str) -> EngineResponse {
        for _ in 0..20 {
            if let Some(idx) = s.candidates.iter().position(|c| c.text == target) {
                return s.process_key(u32::from(b'1') + idx as u32);
            }
            let prev_page = s.page;
            s.process_key(KEY_PAGE_DOWN);
            if s.page == prev_page {
                break;
            }
        }
        panic!(
            "candidate {target:?} not found in window {:?}",
            s.window.iter().map(|c| &c.text).collect::<Vec<_>>()
        );
    }

    /// End-to-end Hime-BMR user lexicon test against the real shipped `py.hdict`:
    /// 1. Progressive same-composition assembly (`lingbai` -> `灵` + `摆`) learns `灵摆`.
    /// 2. 1st commit does NOT jump above built-in incumbent `零百`, yet surfaces `灵摆`.
    /// 3. 2nd commit confirms `灵摆` to #1 across Quanpin AND Flypy Shuangpin (`lkbk`).
    /// 4. Learned `灵摆` is injected into whole-sentence lattice (`lingbaizhaohuan`).
    /// 5. Separate single-char commits (`ling`+`灵`, `bai`+`摆`) do NOT auto-glue.
    /// 6. Dense 26-way homophone (`shishi` -> `#10 时事`) does NOT jump to #1/#2 on 1st hit.
    /// 7. `PinStore` (`Ctrl+T`) and `FixedDict` (`⚡️`) always outrank `UserLexicon`.
    /// 8. `Ctrl+K` removes a user phrase immediately, and idle Backspace undo rolls back mistypes.
    #[test]
    fn user_lexicon_end_to_end_learning_ranking_pin_priority_undo_and_ctrl_k() {
        use crate::shuangpin::{EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets};

        let Some(model) = shipped_model() else { return };
        let pinyin_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/pinyin");
        let flypy_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/flypy");
        let py_table = pinyin_dir.join("py.hdict");
        if !py_table.is_file() {
            return;
        }
        let lexicon = Arc::new(PinyinLexicon::load(&py_table).expect("load shipped py.hdict"));
        let shared = SharedShuangpinTables::new();
        let pins = Arc::new(PinStore::in_memory());
        let assets_qp = ShuangpinAssets::load_for_scheme(
            Some(&pinyin_dir),
            &shared,
            Arc::clone(&pins),
            Arc::new(EnglishUserStore::in_memory()),
        );
        let ulex = Arc::new(UserLexicon::in_memory());
        let mut cfg = Config::default();
        cfg.page_size = 5;
        cfg.user_ngram = true;

        let mut s = Session::pinyin_sentence_with_assets(
            Arc::clone(&lexicon),
            Arc::clone(&model),
            None,
            None,
            assets_qp,
            cfg,
        )
        .with_user_lexicon(Some(Arc::clone(&ulex)));

        // --- 1. Before learning: `lingbai` has `零百` #1 and no `灵摆`.
        let r0 = type_ascii(&mut s, "lingbai");
        assert_eq!(r0.candidates[0].text, "零百");
        assert!(!s.window.iter().any(|c| c.text == "灵摆"));

        // Assemble `灵摆` within ONE composition: pick `灵`, then pick `摆`.
        let r_mid = find_and_select(&mut s, "灵");
        assert!(r_mid.commit_text.is_none(), "still composing `bai`");
        let r_done = find_and_select(&mut s, "摆");
        assert_eq!(r_done.commit_text.as_deref(), Some("灵摆"));
        assert_eq!(ulex.len(), 1, "assembled OOV phrase recorded");

        // --- 2. Short-window mistype undo: 2 idle Backspaces roll back `灵摆`!
        let bs1 = s.process_key(KEY_BACKSPACE);
        assert!(!bs1.handled, "idle Backspace passes through to host");
        assert_eq!(ulex.len(), 1, "1 backspace is not yet full 2-char deletion");
        let bs2 = s.process_key(KEY_BACKSPACE);
        assert!(!bs2.handled);
        assert!(ulex.is_empty(), "2 consecutive idle Backspaces rolled back 灵摆");

        // Re-assemble `灵摆` cleanly (no undo this time).
        type_ascii(&mut s, "lingbai");
        find_and_select(&mut s, "灵");
        assert_eq!(find_and_select(&mut s, "摆").commit_text.as_deref(), Some("灵摆"));

        // After 1st commit: `零百` remains #1 (no 1-hit hijack!), `灵摆` is now reachable!
        let r1 = type_ascii(&mut s, "lingbai");
        assert_eq!(r1.candidates[0].text, "零百", "1st hit must not hijack #1");
        assert!(
            r1.candidates.iter().any(|c| c.text == "灵摆"),
            "1st hit must surface 灵摆 on page 1: {:?}",
            r1.candidates
        );

        // --- 3. 2nd commit confirms `灵摆` to #1!
        assert_eq!(find_and_select(&mut s, "灵摆").commit_text.as_deref(), Some("灵摆"));
        let r2 = type_ascii(&mut s, "lingbai");
        assert_eq!(r2.candidates[0].text, "灵摆", "2nd hit promotes 灵摆 to #1: {:?}", r2.candidates);
        s.process_key(KEY_ESCAPE);

        // --- 4. Cross-scheme sharing: Flypy Shuangpin (`lkbd` = ling bai) immediately sees `灵摆` #1!
        let flypy_map = DoublePinyin::load(flypy_dir.join("shuangpin.toml")).expect("flypy");
        let assets_sp = ShuangpinAssets::load_for_scheme(
            Some(&flypy_dir),
            &shared,
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        let mut sp = Session::shuangpin_sentence_with_assets(
            flypy_map,
            Arc::clone(&lexicon),
            Arc::clone(&model),
            None,
            None,
            assets_sp,
            cfg,
        )
        .with_user_lexicon(Some(Arc::clone(&ulex)));
        let r_sp = type_ascii(&mut sp, "lkbd");
        assert_eq!(r_sp.candidates[0].text, "灵摆", "Flypy lkbd shares user lexicon: {:?}", r_sp.candidates);
        sp.process_key(KEY_ESCAPE);

        // --- 5. Whole-sentence lattice injection (`lingbaizhaohuan` -> `灵摆召唤`)!
        let r_sent = type_ascii(&mut s, "lingbaizhaohuan");
        assert!(
            r_sent.candidates.iter().any(|c| c.text == "灵摆召唤"),
            "confirmed user phrase must decode inside sentences: {:?}",
            r_sent.candidates
        );
        s.process_key(KEY_ESCAPE);

        // --- 6. PinStore (`Ctrl+T`) ALWAYS outranks UserLexicon!
        pins.pin_front("lingbai", "零百");
        let r_pin = type_ascii(&mut s, "lingbai");
        assert_eq!(r_pin.candidates[0].text, "零百", "manual pin must outrank user lexicon");
        assert_eq!(r_pin.candidates[1].text, "灵摆");
        // Unpin again so we can test `Ctrl+K` deletion on `灵摆`.
        pins.toggle_pin("lingbai", "零百");
        s.process_key(KEY_ESCAPE);

        // --- 7. `Ctrl+K` removes `灵摆` immediately and refreshes candidates!
        let r_before_del = type_ascii(&mut s, "lingbai");
        assert_eq!(r_before_del.candidates[0].text, "灵摆");
        let r_after_del = s.process_key_with_modifiers(u32::from(b'k'), MOD_CTRL);
        assert_eq!(r_after_del.candidates[0].text, "零百");
        assert!(
            !s.window.iter().any(|c| c.text == "灵摆"),
            "Ctrl+K must delete 灵摆 immediately"
        );
        s.process_key(KEY_ESCAPE);

        // --- 8. Separate single-char commits do NOT auto-glue into a 2-char phrase!
        type_ascii(&mut s, "ling");
        find_and_select(&mut s, "灵");
        type_ascii(&mut s, "bai");
        find_and_select(&mut s, "摆");
        let r_no_glue = type_ascii(&mut s, "lingbai");
        assert_eq!(r_no_glue.candidates[0].text, "零百");
        assert!(
            !s.window.iter().any(|c| c.text == "灵摆"),
            "separate single-char commits must not auto-glue"
        );
        s.process_key(KEY_ESCAPE);

        // --- 9. Dense 26-way homophone (`shishi` -> `#10 时事`): 1st hit must NOT jump to #1 or #2!
        let r_ss0 = type_ascii(&mut s, "shishi");
        assert_eq!(r_ss0.candidates[0].text, "事实");
        assert_eq!(find_and_select(&mut s, "时事").commit_text.as_deref(), Some("时事"));
        let r_ss1 = type_ascii(&mut s, "shishi");
        let pos1 = s.window.iter().position(|c| c.text == "时事").unwrap() + 1;
        assert!(
            (3..=6).contains(&pos1),
            "1st hit of #10 时事 should rise gently without taking #1 or #2 (got #{pos1}): {:?}",
            r_ss1.candidates
        );
        // Spaced 2nd and 3rd hits climb smoothly to #2 then #1 (non-burst episodes).
        s.process_key(KEY_ESCAPE);
        ulex.advance_tick(60);
        type_ascii(&mut s, "shishi");
        assert_eq!(find_and_select(&mut s, "时事").commit_text.as_deref(), Some("时事"));
        let r_ss2 = type_ascii(&mut s, "shishi");
        let pos2 = s.window.iter().position(|c| c.text == "时事").unwrap() + 1;
        assert!(pos2 <= 2, "2nd spaced hit should reach top 2 (got #{pos2}): {:?}", r_ss2.candidates);
        s.process_key(KEY_ESCAPE);
        ulex.advance_tick(60);
        type_ascii(&mut s, "shishi");
        assert_eq!(find_and_select(&mut s, "时事").commit_text.as_deref(), Some("时事"));
        // Check in a fresh session (BOS, no "时事时事" anti-repetition context penalty):
        // after 3 spaced uses, `#10 时事` has cleanly promoted to #1!
        let mut s_fresh = Session::pinyin_sentence_with_assets(
            Arc::clone(&lexicon),
            Arc::clone(&model),
            None,
            None,
            ShuangpinAssets::load_for_scheme(
                Some(&pinyin_dir),
                &shared,
                Arc::new(PinStore::in_memory()),
                Arc::new(EnglishUserStore::in_memory()),
            ),
            cfg,
        )
        .with_user_lexicon(Some(Arc::clone(&ulex)));
        let r_ss3 = type_ascii(&mut s_fresh, "shishi");
        assert_eq!(
            r_ss3.candidates[0].text, "时事",
            "3rd spaced hit of 时事 should promote to #1 at BOS: {:?}",
            r_ss3.candidates
        );
        s_fresh.process_key(KEY_ESCAPE);

        // --- 10. Built-in FixedDict (`⚡️`) ALWAYS outranks UserLexicon!
        // Even with 10 manual commits of a competing 简拼 phrase `输入风`,
        // `srf` keeps built-in quick code `输入法 ⚡️` strictly at #1.
        ulex.edit(&crate::user_lexicon::UserLexiconEdit {
            action: crate::user_lexicon::UserLexiconAction::Add,
            code: "shu ru feng".into(),
            text: "输入风".into(),
            count: 10,
        })
        .unwrap();
        let r_fixed = type_ascii(&mut s_fresh, "srf");
        assert_eq!(
            r_fixed.candidates[0].text, "输入法",
            "built-in FixedDict quick code must strictly outrank UserLexicon: {:?}",
            r_fixed.candidates
        );
        assert!(
            r_fixed.candidates.iter().any(|c| c.text == "输入风"),
            "简拼 user word still appears cleanly below fixed quick code: {:?}",
            r_fixed.candidates
        );
    }
}
