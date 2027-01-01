//! Dynamic word-level user lexicon and Hime-BMR (Bayesian Multi-Timescale
//! Adaptive Ranker).
//!
//! Unlike [`crate::user_ngram::UserNgram`] — which tracks character 1/2/3-gram
//! transitions and never creates new phrases or re-ranks multi-character table
//! rows — [`UserLexicon`] stores word-level `(canonical_syllable_key, text)`
//! entries shared across Quanpin, Flypy, and ZRM Shuangpin, and balances user
//! evidence against built-in `py.hdict` weights using a credibility-gated
//! dual-timescale Empirical-Bayes model:
//!
//! - **Dirichlet OOV floor** `W0(L)` eliminates the artificial cliff between
//!   unseen user phrases (`W = 0`) and obscure built-in entries (`零百`, `126`)
//!   while preserving strong barriers for high-frequency words (`问题`, `160k`).
//! - **Dual-timescale memory** (`fast_mass` working memory + `slow_mass`
//!   habitual memory) with hybrid logical-tick + wall-clock lazy decay prevents
//!   both rapid forgetting over idle days and permanent fossilization after a
//!   temporary topic burst.
//! - **Credibility-gated S-Log** `(E / (E + θ)) · α · ln(1 + min(E, C) / τ)`
//!   keeps first-hit movement conservative while accelerating smoothly on
//!   repeated confirmations and saturating logarithmically at high counts.
//! - **Implicit per-code competition** tracks decayed total selections per
//!   syllable key so choosing rivals naturally tempers older entries without
//!   explicit downvotes.
//! - **Probationary incumbent guard** guarantees a single unconfirmed commit
//!   never dethrones an authentic built-in top-1 candidate, while never
//!   surpassing `PinStore` (`📌`) or `FixedDict` (`⚡️`).
//! - **Short-window undo rollback** cancels a just-committed word's delta when
//!   the user immediately deletes it with `L` consecutive Backspaces.
//!
//! Persistence uses a compact zero-dependency binary container
//! (`<data-dir>/userDict/user_dict.hud`, magic `HMUD\x01\0\0\0`, CRC32-checked,
//! atomic temp-file + rename, 15s throttled saves).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::hdict::crc32;
use crate::ngram::{NgramModel, CP_BOS};
use crate::pinyin::lexicon::{self, PinyinMatch};
use crate::pinyin::syllables::{self, MAX_QUERY_SEGMENTATIONS, MAX_WORD_SYLLABLES};
use crate::user_ngram::UserNgram;

/// Container magic + v1 version tag (`HMUD`, version 1, reserved 0).
const MAGIC: [u8; 8] = *b"HMUD\x01\x00\x00\x00";
/// Fixed header size in bytes.
const HEADER_LEN: usize = 40;
/// Capacity cap on persisted user lexicon entries.
const MAX_ENTRIES: usize = 50_000;
/// Minimum spacing between throttled disk writes while typing.
const SAVE_INTERVAL: Duration = Duration::from_secs(15);

// ---- Hime-BMR calibrated parameters ----

/// Built-in weight log compression; matches `pinyin::decoder::BETA_LEX = 0.85`
/// so word-level ranking and whole-sentence lattice edges share one nat scale.
pub const GAMMA_BASE: f64 = 0.85;

/// Length-calibrated Dirichlet OOV pseudo-weight floor `W0(L)`, anchored to
/// `py.hdict`'s median weights (2-char p50=77, 3-char p50=5, 4-char p50=2).
#[must_use]
#[inline]
pub fn oov_floor(char_len: usize) -> f64 {
    match char_len {
        0 | 1 => 200.0,
        2 => 60.0,
        3 => 20.0,
        _ => 10.0,
    }
}

/// Fast working-memory half-lives (logical commits & wall-clock days).
const HALF_LIFE_FAST_TICKS: f64 = 200.0;
const HALF_LIFE_FAST_DAYS: f64 = 0.5;
/// Slow habitual-memory half-lives (logical commits & wall-clock days).
const HALF_LIFE_SLOW_TICKS: f64 = 15_000.0;
const HALF_LIFE_SLOW_DAYS: f64 = 90.0;

/// Fast working-memory S-Log expert parameters.
const ALPHA_FAST: f64 = 1.80;
const TAU_FAST: f64 = 1.25;
const THETA_FAST: f64 = 1.45;
const CAP_FAST: f64 = 10.0;

/// Slow habitual-memory S-Log expert parameters.
const ALPHA_SLOW: f64 = 1.25;
const TAU_SLOW: f64 = 1.60;
const THETA_SLOW: f64 = 1.80;
const CAP_SLOW: f64 = 25.0;

/// Per-code implicit competition (credibility-gated fast share contrast).
const BETA_SHARE: f64 = 0.75;
const PRIOR_N: f64 = 3.5;
const THETA_COMP: f64 = 1.5;
const COMP_MIN: f64 = -0.90;
const COMP_MAX: f64 = 1.00;

/// Probationary incumbent guard thresholds.
const PROBATION_MIN_COMMITS: u32 = 2;
const PROBATION_MIN_MASS: f64 = 1.85;
/// Minimum built-in weight for a word to count as an authentic incumbent.
pub const INCUMBENT_MIN_WEIGHT: i64 = 10;

/// Contextual PMI lift weight and bounds (relative to BOS).
pub const CTX_WEIGHT: f64 = 0.35;
const CTX_RAW_MIN: f64 = -3.5;
const CTX_RAW_MAX: f64 = 4.2;

/// Scale applied to user boost in whole-sentence lattice edges.
pub const LATTICE_BOOST_SCALE: f64 = 0.90;
/// Discount applied to probationary (`commits <= 1`) OOV edges in the sentence
/// lattice so a single unconfirmed phrase competes fairly against 2-single-char
/// sentences on LM + context + freshness rather than jumping to #1.
pub const PROBATION_LATTICE_PENALTY: f64 = -3.8;
/// Scale applied to user boost during 简拼 (abbreviated initial) lookups.
pub const ABBREV_BOOST_SCALE: f64 = 0.65;
/// Scale applied to single-character user boost at BOS (sentence start only).
pub const SINGLE_CHAR_BOS_SCALE: f64 = 0.35;
/// Minimum commits before a single-character entry gets BOS boost.
pub const SINGLE_CHAR_MIN_COMMITS: u32 = 3;

/// Burst detection window: same word repeated within 45s and <= 4 commits.
const BURST_WINDOW_SECS: u64 = 45;
const BURST_WINDOW_TICKS: u64 = 4;
/// Spaced repetition consolidation window (new episode).
const EPISODE_GAP_SECS: u64 = 1800;
const EPISODE_GAP_TICKS: u64 = 40;

/// Short-window mistype retraction timeout (seconds).
pub const UNDO_WINDOW_SECS: u64 = 3;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[inline]
fn is_han_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
}

/// Number of non-zero 9-bit syllable slots in a packed key.
#[must_use]
pub fn key_depth(key: u128) -> usize {
    let mut depth = 0;
    while depth < MAX_WORD_SYLLABLES && syllables::id_at(key, depth) != 0 {
        depth += 1;
    }
    depth
}

/// Unpack a canonical 9-bit packed syllable key into its syllable strings.
#[must_use]
pub fn unpack_syllables(key: u128) -> Vec<&'static str> {
    let mut out = Vec::new();
    for depth in 0..MAX_WORD_SYLLABLES {
        let id = syllables::id_at(key, depth);
        if id == 0 {
            break;
        }
        if let Some(syl) = syllables::syllable_of(id) {
            out.push(syl);
        }
    }
    out
}

/// Format a packed syllable key as space-separated canonical pinyin (`"ling bai"`).
#[must_use]
pub fn format_key(key: u128) -> String {
    unpack_syllables(key).join(" ")
}

/// Format a packed syllable key as concatenated canonical pinyin (`"lingbai"`).
#[must_use]
pub fn format_key_compact(key: u128) -> String {
    unpack_syllables(key).concat()
}

/// Parse a pinyin string (`"ling bai"`, `"ling'bai"`, or `"lingbai"`) into a
/// canonical packed syllable key. Returns `None` if it cannot be read as
/// `1..=MAX_WORD_SYLLABLES` valid syllables.
#[must_use]
pub fn parse_key(raw: &str) -> Option<u128> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    // Explicit space or apostrophe separated syllables.
    if trimmed.contains(' ') || trimmed.contains('\'') {
        let parts: Vec<&str> = trimmed
            .split([' ', '\''])
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() || parts.len() > MAX_WORD_SYLLABLES {
            return None;
        }
        let mut ids = Vec::with_capacity(parts.len());
        for part in parts {
            // Strip any trailing Moran aux markers if accidentally passed.
            let clean = part.split('[').next().unwrap_or(part);
            let id = syllables::syllable_id(clean)?;
            ids.push(id);
        }
        let key = syllables::pack_positions(&ids);
        return (key != 0).then_some(key);
    }
    // Concatenated lowercase pinyin: take the canonical fewest-syllable reading.
    if !trimmed.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let forms = syllables::syllabifications(&trimmed, 1);
    let form = forms.first()?;
    if form.is_empty() || form.len() > MAX_WORD_SYLLABLES {
        return None;
    }
    let refs: Vec<&str> = form.iter().map(String::as_str).collect();
    let key = syllables::pack_ids(&refs);
    (key != 0).then_some(key)
}

/// Parse a sequence of syllable strings (`["ling", "bai"]`) into a packed key,
/// returning `None` if any syllable is invalid or empty.
#[must_use]
pub fn pack_syllable_slice<S: AsRef<str>>(syls: &[S]) -> Option<u128> {
    if syls.is_empty() || syls.len() > MAX_WORD_SYLLABLES {
        return None;
    }
    let mut ids = Vec::with_capacity(syls.len());
    for s in syls {
        let clean = s
            .as_ref()
            .trim()
            .split('[')
            .next()
            .unwrap_or("")
            .trim_end_matches(['`', '°', '/']);
        let id = syllables::syllable_id(clean)?;
        ids.push(id);
    }
    let key = syllables::pack_positions(&ids);
    (key != 0).then_some(key)
}

/// Compute the contextual PMI lift of starting `text` after `(prev2, prev1)`
/// relative to sentence start (BOS), scaled by [`CTX_WEIGHT`].
///
/// Returns `0.0` at BOS (no left context) or when `text` has no Han lead char.
#[must_use]
pub fn contextual_lift(
    model: &NgramModel,
    user: Option<&UserNgram>,
    prev2: u32,
    prev1: u32,
    text: &str,
) -> f64 {
    if prev1 == CP_BOS && prev2 == CP_BOS {
        return 0.0;
    }
    let Some(first) = text.chars().next() else {
        return 0.0;
    };
    if !is_han_char(first) {
        return 0.0;
    }
    let cp = first as u32;
    let score_at = |p2: u32, p1: u32| -> f64 {
        let base = model.logp(p2, p1, cp);
        match user {
            Some(u) => u
                .blended_logp(base, p2, p1, cp, model.unigram(cp))
                .unwrap_or(base),
            None => base,
        }
    };
    let lp_ctx = score_at(prev2, prev1);
    let lp_bos = score_at(CP_BOS, CP_BOS);
    let delta = (lp_ctx - lp_bos).clamp(CTX_RAW_MIN, CTX_RAW_MAX);
    delta * CTX_WEIGHT
}

// ---- public types ----

/// How a user lexicon entry entered the dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserLexiconOrigin {
    /// Existing dictionary word selected by the user.
    #[default]
    Selected = 0,
    /// OOV phrase assembled via same-composition progressive confirmation.
    Assembled = 1,
    /// Explicitly added or edited by the user via management API.
    Manual = 2,
}

impl UserLexiconOrigin {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Assembled,
            2 => Self::Manual,
            _ => Self::Selected,
        }
    }
}

/// Strength of user intent behind a commit event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordIntent {
    /// Passive Space acceptance of the #1 candidate.
    PassiveTop1,
    /// Explicit selection of rank 2..=3 on page 1.
    ExplicitNear,
    /// Deep selection (rank >= 4 or page >= 2) or explicit aux disambiguation.
    ExplicitDeep,
    /// Same-composition progressive assembly of a multi-segment OOV phrase.
    AssembledOov,
    /// Word edge reinforced as part of a committed whole-sentence path.
    SentenceEdge,
}

impl RecordIntent {
    fn weight(self) -> f64 {
        match self {
            Self::AssembledOov | Self::ExplicitDeep => 1.15,
            Self::ExplicitNear => 1.00,
            Self::PassiveTop1 => 0.65,
            Self::SentenceEdge => 0.50,
        }
    }

    fn origin(self) -> UserLexiconOrigin {
        match self {
            Self::AssembledOov => UserLexiconOrigin::Assembled,
            _ => UserLexiconOrigin::Selected,
        }
    }
}

/// Snapshot returned by [`UserLexicon::record`] so [`crate::Session`] can roll
/// back a mistyped commit if the user immediately deletes it with Backspace.
#[derive(Debug, Clone)]
pub struct CommitUndoToken {
    pub key: u128,
    pub text: String,
    pub char_len: usize,
    pub delta_fast: f32,
    pub delta_slow: f32,
    pub created_new: bool,
    pub incremented_episode: bool,
    pub prev_last_tick: u64,
    pub prev_last_ts: u64,
    pub prev_burst: u8,
    pub committed_at: Instant,
}

/// Decayed Hime-BMR boost breakdown for one `(key, text)` candidate.
#[derive(Debug, Clone, Copy, Default)]
pub struct UserWordBoost {
    /// Combined user score delta in nats (`s_fast + s_slow + s_comp`).
    pub boost: f64,
    /// Fast working-memory term alone (`s_fast`).
    pub s_fast: f64,
    /// Slow habitual-memory term alone (`s_slow`).
    pub s_slow: f64,
    /// Per-code implicit competition term (`s_comp`).
    pub s_comp: f64,
    /// Decayed fast mass.
    pub fast_mass: f64,
    /// Decayed slow mass.
    pub slow_mass: f64,
    /// Lifetime confirmed commit count.
    pub commits: u32,
    /// Distinct spaced usage episodes.
    pub episodes: u16,
    /// Entry origin.
    pub origin: UserLexiconOrigin,
    /// True while unconfirmed (`origin != Manual && (commits <= 1 || fast + slow < 1.85)`).
    pub probationary: bool,
}

/// One user word returned by [`UserLexicon::words_under`] or prefix lookup.
#[derive(Debug, Clone)]
pub struct UserLexiconHit {
    pub key: u128,
    pub text: Arc<str>,
    pub boost: UserWordBoost,
}

/// One row rendered by the management query API.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UserLexiconEntryView {
    /// Space-separated canonical pinyin (`"ling bai"`).
    pub pinyin: String,
    /// Compact canonical pinyin (`"lingbai"`).
    pub code: String,
    /// Phrase text (`"灵摆"`).
    pub text: String,
    /// Lifetime confirmed commits.
    pub commits: u32,
    /// Distinct usage episodes.
    pub episodes: u16,
    /// Decayed fast working-memory mass.
    pub fast_mass: f64,
    /// Decayed slow habitual-memory mass.
    pub slow_mass: f64,
    /// Current Hime-BMR boost in nats.
    pub boost: f64,
    /// Whether still in probation.
    pub probationary: bool,
    /// Entry creation source.
    pub origin: UserLexiconOrigin,
    /// Unix timestamp (seconds) of last commit.
    pub last_ts: u64,
}

/// Query request against [`UserLexicon`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UserLexiconQuery {
    /// Optional substring filter matching either `text`, `pinyin`, or `code`.
    pub query: String,
    /// Maximum rows to return (default 100, capped at 1000).
    pub limit: usize,
    /// Rows to skip after sorting.
    pub offset: usize,
}

impl UserLexiconQuery {
    fn limit(&self) -> usize {
        if self.limit == 0 {
            100
        } else {
            self.limit.min(1000)
        }
    }
}

/// Response to [`UserLexiconQuery`].
#[derive(Debug, Clone, Serialize)]
pub struct UserLexiconQueryResult {
    pub total: usize,
    pub entries: Vec<UserLexiconEntryView>,
    pub info: UserLexiconInfo,
}

/// Management edit action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserLexiconAction {
    /// Add or boost an entry (`origin = Manual`).
    #[default]
    Add,
    /// Replace commit count & mass (`count == 0` deletes).
    Set,
    /// Delete one entry (or all entries matching `text` if `code` is empty).
    Delete,
    /// Wipe the whole dictionary and unblock writes.
    Clear,
}

/// Management edit request (JSON across FFI).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UserLexiconEdit {
    pub action: UserLexiconAction,
    /// Pinyin code (`"ling bai"` or `"lingbai"`); optional for `Delete`/`Clear`.
    pub code: String,
    /// Phrase text (1..=8 characters, must contain at least one Han character).
    pub text: String,
    /// Commit count for `Add` (0 means 2 so manual additions are immediately confirmed) / `Set`.
    pub count: u32,
}

/// Serializable status metadata of the user lexicon file.
#[derive(Debug, Clone, Serialize)]
pub struct UserLexiconInfo {
    pub format: String,
    pub path: String,
    pub exists: bool,
    pub file_bytes: u64,
    pub modified_secs: Option<i64>,
    pub entries: usize,
    pub codes: usize,
    pub global_tick: u64,
    pub built_unixtime: u64,
    pub error: Option<String>,
}

// ---- internal state ----

#[derive(Debug, Clone, Copy)]
struct EntryState {
    fast_mass: f32,
    slow_mass: f32,
    commits: u32,
    episodes: u16,
    burst_count: u8,
    origin: UserLexiconOrigin,
    last_tick: u64,
    last_ts: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct CodeExposure {
    fast_total: f32,
    slow_total: f32,
    last_tick: u64,
    last_ts: u64,
}

#[derive(Debug, Default)]
struct Inner {
    entries: HashMap<(u128, Arc<str>), EntryState>,
    by_key: BTreeMap<u128, Vec<Arc<str>>>,
    codes: HashMap<u128, CodeExposure>,
    global_tick: u64,
    built_unixtime: u64,
    write_blocked: bool,
    load_error: Option<String>,
    dirty: bool,
    last_save: Option<Instant>,
}

/// Shared, thread-safe dynamic word-level user lexicon.
pub struct UserLexicon {
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

impl fmt::Debug for UserLexicon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock();
        f.debug_struct("UserLexicon")
            .field("path", &self.path)
            .field("entries", &inner.entries.len())
            .field("codes", &inner.codes.len())
            .field("global_tick", &inner.global_tick)
            .field("load_error", &inner.load_error)
            .finish()
    }
}

impl UserLexicon {
    /// Empty in-memory lexicon (for unit tests; never touches disk).
    #[must_use]
    pub fn in_memory() -> Self {
        Self { path: None, inner: Mutex::new(Inner::default()) }
    }

    /// Empty lexicon bound to `path`.
    #[must_use]
    pub fn empty(path: impl Into<PathBuf>) -> Self {
        Self { path: Some(path.into()), inner: Mutex::new(Inner::default()) }
    }

    /// Load from `path`, or start empty when missing. A corrupt or foreign file
    /// leaves writes blocked with `load_error` recorded until an explicit clear.
    #[must_use]
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let lex = Self { path: Some(path.clone()), inner: Mutex::new(Inner::default()) };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return lex,
            Err(e) => {
                {
                    let mut inner = lex.lock();
                    inner.load_error = Some(format!("io error: {e}"));
                    inner.write_blocked = true;
                }
                return lex;
            }
        };
        match read_image(&bytes) {
            Ok(parsed) => {
                let mut inner = lex.lock();
                *inner = parsed;
            }
            Err(e) => {
                let mut inner = lex.lock();
                inner.load_error = Some(e);
                inner.write_blocked = true;
            }
        }
        lex
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lock().entries.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    /// Monotonic logical clock (O(1), zero filesystem syscalls). Used by
    /// incremental decoder frontiers to detect new commits.
    #[must_use]
    pub fn global_tick(&self) -> u64 {
        self.lock().global_tick
    }

    /// Whether neither entries nor per-code exposure records exist.
    #[must_use]
    pub fn has_activity(&self) -> bool {
        let inner = self.lock();
        !inner.entries.is_empty() || !inner.codes.is_empty()
    }

    #[must_use]
    pub fn write_blocked(&self) -> bool {
        self.lock().write_blocked
    }

    #[must_use]
    pub fn load_error(&self) -> Option<String> {
        self.lock().load_error.clone()
    }

    #[must_use]
    pub fn info(&self) -> UserLexiconInfo {
        let inner = self.lock();
        self.info_locked(&inner)
    }

    fn info_locked(&self, inner: &Inner) -> UserLexiconInfo {
        let (path_str, metadata) = match self.path.as_deref() {
            Some(p) => (p.display().to_string(), fs::metadata(p).ok()),
            None => (String::new(), None),
        };
        UserLexiconInfo {
            format: "HMUD v1".to_owned(),
            path: path_str,
            exists: metadata.is_some(),
            file_bytes: metadata.as_ref().map_or(0, fs::Metadata::len),
            modified_secs: metadata
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64),
            entries: inner.entries.len(),
            codes: inner.codes.len(),
            global_tick: inner.global_tick,
            built_unixtime: inner.built_unixtime,
            error: inner.load_error.clone(),
        }
    }

    // ---- online learning & undo ----

    /// Advance the global logical clock by `ticks` (e.g. when committing text
    /// that did not record a word entry, so fast memory naturally decays with
    /// ongoing typing activity).
    pub fn advance_tick(&self, ticks: u64) {
        if ticks == 0 {
            return;
        }
        let mut inner = self.lock();
        if !inner.write_blocked {
            inner.global_tick = inner.global_tick.saturating_add(ticks);
        }
    }

    /// Record a committed `(key, text)` pair with intent `intent` at the
    /// current wall-clock time. Returns a [`CommitUndoToken`] when recorded.
    pub fn record(
        &self,
        key: u128,
        text: &str,
        intent: RecordIntent,
    ) -> Option<CommitUndoToken> {
        self.record_at(key, text, intent, now_secs())
    }

    /// Deterministic variant of [`Self::record`] accepting an explicit Unix
    /// timestamp `ts_secs` (for unit tests and offline simulations).
    pub fn record_at(
        &self,
        key: u128,
        text: &str,
        intent: RecordIntent,
        ts_secs: u64,
    ) -> Option<CommitUndoToken> {
        let depth = key_depth(key);
        let char_len = text.chars().count();
        if key == 0
            || depth == 0
            || char_len == 0
            || char_len > MAX_WORD_SYLLABLES
            || char_len != depth
            || !text.chars().any(is_han_char)
        {
            return None;
        }
        let mut inner = self.lock();
        if inner.write_blocked {
            return None;
        }
        inner.global_tick = inner.global_tick.saturating_add(1);
        let tick = inner.global_tick;

        let text_arc: Arc<str> = Arc::from(text);
        let existing = inner.entries.get(&(key, Arc::clone(&text_arc))).copied();

        let (ef, es, prev_commits, prev_episodes, prev_burst, prev_origin, prev_tick, prev_ts, dt_prev, dtau_prev) =
            match existing {
                Some(e) => {
                    let dt = ts_secs.saturating_sub(e.last_ts);
                    let dtau = tick.saturating_sub(e.last_tick);
                    let (df, ds) = decay_factors(dtau, dt);
                    (
                        f64::from(e.fast_mass) * df,
                        f64::from(e.slow_mass) * ds,
                        e.commits,
                        e.episodes,
                        e.burst_count,
                        e.origin,
                        e.last_tick,
                        e.last_ts,
                        dt,
                        dtau,
                    )
                }
                None => (
                    0.0,
                    0.0,
                    0,
                    0,
                    0,
                    intent.origin(),
                    0,
                    0,
                    u64::MAX,
                    u64::MAX,
                ),
            };

        let eta_intent = intent.weight();
        let next_burst = if existing.is_some()
            && dt_prev < BURST_WINDOW_SECS
            && dtau_prev <= BURST_WINDOW_TICKS
        {
            prev_burst.saturating_add(1).min(20)
        } else {
            0
        };
        let eta_burst = match next_burst {
            0 => 1.0,
            1 => 0.85,
            b => 1.0 / (1.0 + 0.75 * f64::from(b)),
        };

        let is_new_episode = existing.is_none()
            || dt_prev >= EPISODE_GAP_SECS
            || dtau_prev >= EPISODE_GAP_TICKS;
        let (next_episodes, eta_space) = if is_new_episode {
            (
                prev_episodes.saturating_add(1),
                if existing.is_some() { 1.20 } else { 1.00 },
            )
        } else if next_burst >= 1 {
            (prev_episodes, 0.35)
        } else {
            (prev_episodes, 0.85)
        };

        let d_fast = (eta_intent * eta_burst) as f32;
        let d_slow = (eta_intent * eta_burst * eta_space) as f32;

        // Preserve `Manual` or `Assembled` origin on subsequent selections.
        let next_origin = match (prev_origin, intent.origin()) {
            (UserLexiconOrigin::Manual, _) => UserLexiconOrigin::Manual,
            (UserLexiconOrigin::Assembled, _) | (_, UserLexiconOrigin::Assembled) => {
                UserLexiconOrigin::Assembled
            }
            _ => UserLexiconOrigin::Selected,
        };

        let new_state = EntryState {
            fast_mass: (ef as f32) + d_fast,
            slow_mass: (es as f32) + d_slow,
            commits: prev_commits.saturating_add(1),
            episodes: next_episodes,
            burst_count: next_burst,
            origin: next_origin,
            last_tick: tick,
            last_ts: ts_secs,
        };
        inner
            .entries
            .insert((key, Arc::clone(&text_arc)), new_state);
        if existing.is_none() {
            let list = inner.by_key.entry(key).or_default();
            if !list.iter().any(|t| t.as_ref() == text) {
                list.push(Arc::clone(&text_arc));
            }
        }

        // Update per-code exposure total (drives implicit negative feedback).
        let (cf, cs) = match inner.codes.get(&key).copied() {
            Some(c) => {
                let (df, ds) = decay_factors(
                    tick.saturating_sub(c.last_tick),
                    ts_secs.saturating_sub(c.last_ts),
                );
                (f64::from(c.fast_total) * df, f64::from(c.slow_total) * ds)
            }
            None => (0.0, 0.0),
        };
        inner.codes.insert(
            key,
            CodeExposure {
                fast_total: (cf as f32) + d_fast,
                slow_total: (cs as f32) + d_slow,
                last_tick: tick,
                last_ts: ts_secs,
            },
        );

        inner.dirty = true;
        if inner.entries.len() > MAX_ENTRIES {
            enforce_capacity(&mut inner, ts_secs);
        }

        Some(CommitUndoToken {
            key,
            text: text.to_owned(),
            char_len,
            delta_fast: d_fast,
            delta_slow: d_slow,
            created_new: existing.is_none(),
            incremented_episode: is_new_episode,
            prev_last_tick: prev_tick,
            prev_last_ts: prev_ts,
            prev_burst,
            committed_at: Instant::now(),
        })
    }

    /// Roll back a just-recorded commit (called when the user immediately
    /// Backspace-deletes a mistyped word within [`UNDO_WINDOW_SECS`]).
    pub fn rollback(&self, token: &CommitUndoToken) -> bool {
        let mut inner = self.lock();
        if inner.write_blocked {
            return false;
        }
        let lookup_key = (token.key, Arc::<str>::from(token.text.as_str()));
        let Some(mut state) = inner.entries.get(&lookup_key).copied() else {
            return false;
        };

        state.fast_mass = (state.fast_mass - token.delta_fast).max(0.0);
        state.slow_mass = (state.slow_mass - token.delta_slow).max(0.0);
        state.commits = state.commits.saturating_sub(1);
        if token.incremented_episode {
            state.episodes = state.episodes.saturating_sub(1);
        }

        if token.created_new || state.commits == 0 {
            remove_entry_locked(&mut inner, token.key, &token.text);
        } else {
            if token.prev_last_tick > 0 {
                state.last_tick = token.prev_last_tick;
            }
            if token.prev_last_ts > 0 {
                state.last_ts = token.prev_last_ts;
            }
            state.burst_count = token.prev_burst;
            inner.entries.insert(lookup_key, state);
        }

        if let Some(code) = inner.codes.get_mut(&token.key) {
            code.fast_total = (code.fast_total - token.delta_fast).max(0.0);
            code.slow_total = (code.slow_total - token.delta_slow).max(0.0);
            if code.fast_total <= 1e-5 && code.slow_total <= 1e-5 {
                inner.codes.remove(&token.key);
            }
        }

        inner.dirty = true;
        true
    }

    // ---- scoring & retrieval ----

    /// Compute the Hime-BMR boost for `(key, text)` at the current timestamp.
    #[must_use]
    pub fn boost_of(&self, key: u128, text: &str) -> UserWordBoost {
        self.boost_of_at(key, text, now_secs())
    }

    /// Deterministic variant of [`Self::boost_of`] with explicit `ts_secs`.
    #[must_use]
    pub fn boost_of_at(&self, key: u128, text: &str, ts_secs: u64) -> UserWordBoost {
        let inner = self.lock();
        boost_locked(&inner, key, text, ts_secs)
    }

    /// Decayed per-code fast total exposure `cf` (used when scoring built-in
    /// words that have no user entry of their own under a code the user has
    /// typed, giving implicit negative feedback to unchosen rivals).
    #[must_use]
    pub fn code_fast_total(&self, key: u128) -> f64 {
        self.code_fast_total_at(key, now_secs())
    }

    #[must_use]
    pub fn code_fast_total_at(&self, key: u128, ts_secs: u64) -> f64 {
        let inner = self.lock();
        decayed_code_fast(&inner, key, ts_secs)
    }

    /// All user words stored under exact syllable key `key`, sorted by boost
    /// descending. Used for both direct word merging and lattice edge injection.
    #[must_use]
    pub fn words_under(&self, key: u128, limit: usize) -> Vec<UserLexiconHit> {
        self.words_under_at(key, limit, now_secs())
    }

    /// Deterministic variant of [`Self::words_under`] with explicit `ts_secs`.
    #[must_use]
    pub fn words_under_at(&self, key: u128, limit: usize, ts_secs: u64) -> Vec<UserLexiconHit> {
        if key == 0 || limit == 0 {
            return Vec::new();
        }
        let inner = self.lock();
        let Some(words) = inner.by_key.get(&key) else {
            return Vec::new();
        };
        let mut hits: Vec<UserLexiconHit> = words
            .iter()
            .map(|text| UserLexiconHit {
                key,
                text: Arc::clone(text),
                boost: boost_locked(&inner, key, text, ts_secs),
            })
            .collect();
        hits.sort_by(|a, b| {
            b.boost
                .boost
                .partial_cmp(&a.boost.boost)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        hits.truncate(limit);
        hits
    }

    /// Lookup user words matching syllable-id `patterns` (exact depth or prefix
    /// match for 简拼 / unfinished tail), using `BTreeMap::range` over the
    /// 9-bit packed syllable keys.
    #[must_use]
    pub fn lookup_patterns(
        &self,
        patterns: &[Vec<u32>],
        exact_depth: bool,
        limit: usize,
    ) -> Vec<UserLexiconHit> {
        self.lookup_patterns_at(patterns, exact_depth, limit, now_secs())
    }

    /// Deterministic variant of [`Self::lookup_patterns`] with explicit `ts_secs`.
    #[must_use]
    pub fn lookup_patterns_at(
        &self,
        patterns: &[Vec<u32>],
        exact_depth: bool,
        limit: usize,
        ts_secs: u64,
    ) -> Vec<UserLexiconHit> {
        if patterns.is_empty()
            || patterns.len() > MAX_WORD_SYLLABLES
            || limit == 0
            || patterns.iter().any(Vec::is_empty)
        {
            return Vec::new();
        }
        let inner = self.lock();
        if inner.by_key.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        let mut seen: HashSet<(u128, Arc<str>)> = HashSet::new();
        collect_pattern_hits(
            &inner,
            patterns,
            0,
            0,
            exact_depth,
            ts_secs,
            limit.saturating_mul(4).max(limit),
            &mut seen,
            &mut hits,
        );
        hits.sort_by(|a, b| {
            b.boost
                .boost
                .partial_cmp(&a.boost.boost)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.text.cmp(&b.text))
        });
        hits.truncate(limit);
        hits
    }

    /// Compute the full Hime-BMR score for a candidate under `key`, combining:
    /// - built-in prior `GAMMA_BASE * ln(builtin_weight + W0(L))`,
    /// - dual-timescale user evidence `boost_scale * (s_fast + s_slow + s_comp)`,
    /// - contextual lift `ctx_lift` (when left context is available).
    ///
    /// Also returns whether this candidate is probationary (cannot overtake an
    /// authentic built-in incumbent).
    #[must_use]
    pub fn score_candidate_at(
        &self,
        key: u128,
        text: &str,
        builtin_weight: i64,
        boost_scale: f64,
        ctx_lift: f64,
        ts_secs: u64,
    ) -> (f64, UserWordBoost) {
        let char_len = text.chars().count();
        let w = builtin_weight.max(0) as f64;
        let base = GAMMA_BASE * (w + oov_floor(char_len)).ln();
        let boost = self.boost_of_at(key, text, ts_secs);
        let score = base + boost_scale * boost.boost + ctx_lift;
        (score, boost)
    }

    /// Convenience wrapper over [`Self::score_candidate_at`] using current time.
    #[must_use]
    pub fn score_candidate(
        &self,
        key: u128,
        text: &str,
        builtin_weight: i64,
        boost_scale: f64,
        ctx_lift: f64,
    ) -> (f64, UserWordBoost) {
        self.score_candidate_at(key, text, builtin_weight, boost_scale, ctx_lift, now_secs())
    }

    /// Merge learned multi-character user words into built-in [`PinyinMatch`]
    /// results for `input` and re-rank the full-coverage exact-syllable
    /// multi-character group with Hime-BMR (freshness + frequency + per-code
    /// implicit competition + left-context PMI lift + Probationary Incumbent
    /// Guard).
    ///
    /// Returns `lex_hits` unchanged when this lexicon has no activity affecting
    /// the query, preserving bit-identical baseline order.
    #[must_use]
    pub fn merge_and_rank_matches(
        &self,
        mut lex_hits: Vec<PinyinMatch>,
        input: &str,
        model: Option<&NgramModel>,
        user_ngram: Option<&UserNgram>,
        context: (u32, u32),
        limit: usize,
    ) -> Vec<PinyinMatch> {
        if input.is_empty()
            || limit == 0
            || !input.bytes().all(|b| b.is_ascii_lowercase())
            || !self.has_activity()
        {
            return lex_hits;
        }

        let now = now_secs();
        let all_complete_input = syllables::min_query_syllables(input).is_some();
        let boost_scale = if all_complete_input {
            1.0
        } else {
            ABBREV_BOOST_SCALE
        };

        // 1. Collect matching multi-char user words across the query's syllable
        //    segmentations (full coverage first, plus head prefixes for long input).
        let mut existing_texts: HashSet<String> =
            lex_hits.iter().map(|h| h.text.clone()).collect();
        let mut extra_full: Vec<PinyinMatch> = Vec::new();
        let mut extra_prefix: Vec<PinyinMatch> = Vec::new();

        for form in syllables::segmentations(input, MAX_QUERY_SEGMENTATIONS) {
            let patterns: Vec<Vec<u32>> = form.iter().map(lexicon::pattern_ids).collect();
            if patterns.iter().any(Vec::is_empty) {
                continue;
            }
            let form_complete = form.iter().all(|p| p.complete);
            let form_letters: usize = form.iter().map(|p| p.text.len()).sum();

            // Full-query user word matches (2..=MAX_WORD_SYLLABLES).
            if (2..=MAX_WORD_SYLLABLES).contains(&form.len()) {
                for uhit in self.lookup_patterns_at(&patterns, true, 16, now) {
                    let syl_len = key_depth(uhit.key);
                    if syl_len < 2 || uhit.text.chars().count() != syl_len {
                        continue;
                    }
                    if !existing_texts.insert(uhit.text.to_string()) {
                        continue;
                    }
                    extra_full.push(PinyinMatch {
                        text: uhit.text.to_string(),
                        key: format_key(uhit.key),
                        code: format_key_compact(uhit.key),
                        exact: form_complete && form_letters == input.len(),
                        syllable_gap: syl_len.abs_diff(form.len()),
                        coverage: form_letters,
                        weight: 0,
                        rank: usize::MAX,
                        ordinal: 0,
                    });
                }
            }

            // Head-prefix user word matches for progressive confirmation in
            // longer queries (e.g. `lingbaizhaohuan` -> `灵摆`).
            if form.len() >= 3 {
                let max_prefix = form.len().min(MAX_WORD_SYLLABLES);
                for plen in (2..max_prefix).rev() {
                    let prefix_form = &form[..plen];
                    let prefix_patterns = &patterns[..plen];
                    let prefix_letters: usize = prefix_form.iter().map(|p| p.text.len()).sum();
                    for uhit in self.lookup_patterns_at(prefix_patterns, true, 8, now) {
                        let syl_len = key_depth(uhit.key);
                        if syl_len != plen || uhit.text.chars().count() != syl_len {
                            continue;
                        }
                        if !existing_texts.insert(uhit.text.to_string()) {
                            continue;
                        }
                        extra_prefix.push(PinyinMatch {
                            text: uhit.text.to_string(),
                            key: format_key(uhit.key),
                            code: format_key_compact(uhit.key),
                            exact: false,
                            syllable_gap: 0,
                            coverage: prefix_letters,
                            weight: 0,
                            rank: usize::MAX,
                            ordinal: 0,
                        });
                    }
                }
            }
        }

        // 2. Partition into: full-coverage exact-syllable multi-char group vs rest.
        let is_exact_multi = |m: &PinyinMatch| -> bool {
            m.coverage == input.len() && m.syllable_gap == 0 && m.text.chars().count() >= 2
        };

        let mut exact_multi: Vec<PinyinMatch> = Vec::new();
        let mut others: Vec<PinyinMatch> = Vec::new();
        for hit in lex_hits.drain(..) {
            if is_exact_multi(&hit) {
                exact_multi.push(hit);
            } else {
                others.push(hit);
            }
        }
        for hit in extra_full {
            if is_exact_multi(&hit) {
                exact_multi.push(hit);
            } else {
                others.push(hit);
            }
        }

        // 3. Re-rank `exact_multi` with Hime-BMR whenever any entry or its code
        //    has user activity.
        if exact_multi.len() >= 2 {
            let mut keys: Vec<u128> = Vec::with_capacity(exact_multi.len());
            let mut any_activity = false;
            {
                let inner = self.lock();
                for m in &exact_multi {
                    let k = parse_key(&m.key).unwrap_or(0);
                    keys.push(k);
                    if k != 0
                        && (inner.entries.contains_key(&(k, Arc::from(m.text.as_str())))
                            || inner.codes.contains_key(&k))
                    {
                        any_activity = true;
                    }
                }
            }

            if any_activity {
                let top_builtin_idx = exact_multi
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.weight >= INCUMBENT_MIN_WEIGHT)
                    .max_by(|(_, a), (_, b)| {
                        a.weight.cmp(&b.weight).then_with(|| b.rank.cmp(&a.rank))
                    })
                    .map(|(i, _)| i);

                let (prev2, prev1) = context;
                let mut scored: Vec<(usize, f64, bool)> = Vec::with_capacity(exact_multi.len());
                for (i, m) in exact_multi.iter().enumerate() {
                    let k = keys[i];
                    let ctx = model.map_or(0.0, |mdl| {
                        contextual_lift(mdl, user_ngram, prev2, prev1, &m.text)
                    });
                    let (sc, ub) = if k != 0 {
                        self.score_candidate_at(k, &m.text, m.weight, boost_scale, ctx, now)
                    } else {
                        let w = m.weight.max(0) as f64;
                        (
                            GAMMA_BASE * (w + oov_floor(m.text.chars().count())).ln() + ctx,
                            UserWordBoost::default(),
                        )
                    };
                    scored.push((i, sc, ub.probationary));
                }

                // Probationary Incumbent Guard: a single unconfirmed commit
                // never overtakes an authentic built-in top-1 incumbent.
                if let Some(inc_idx) = top_builtin_idx {
                    let inc_score = scored[inc_idx].1;
                    for row in &mut scored {
                        if row.0 != inc_idx && row.2 && row.1 >= inc_score {
                            row.1 = inc_score - 1e-3;
                        }
                    }
                }

                scored.sort_by(|a, b| {
                    b.1.partial_cmp(&a.1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| exact_multi[b.0].weight.cmp(&exact_multi[a.0].weight))
                        .then_with(|| exact_multi[a.0].rank.cmp(&exact_multi[b.0].rank))
                });
                let reordered: Vec<PinyinMatch> = scored
                    .into_iter()
                    .map(|(i, _, _)| exact_multi[i].clone())
                    .collect();
                exact_multi = reordered;
            }
        }

        // 4. Reassemble: exact multi-char words first (in Hime-BMR order), then
        //    existing other matches, then any extra head-prefix user words.
        let mut out = Vec::with_capacity(exact_multi.len() + others.len() + extra_prefix.len());
        out.extend(exact_multi);
        out.extend(others);
        out.extend(extra_prefix);
        out.truncate(limit);
        out
    }

    // ---- deletion & management ----

    /// Delete `(key, text)` if `key` is `Some`, or all entries matching `text`
    /// when `key` is `None` (used by `Ctrl+K`). Persists immediately when any
    /// entry was removed.
    pub fn delete_word(&self, key: Option<u128>, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        let removed = {
            let mut inner = self.lock();
            if inner.write_blocked {
                return false;
            }
            let changed = match key {
                Some(k) => remove_entry_locked(&mut inner, k, text),
                None => {
                    let keys: Vec<u128> = inner
                        .entries
                        .keys()
                        .filter(|(_, t)| t.as_ref() == text)
                        .map(|(k, _)| *k)
                        .collect();
                    let mut any = false;
                    for k in keys {
                        if remove_entry_locked(&mut inner, k, text) {
                            any = true;
                        }
                    }
                    any
                }
            };
            if changed {
                inner.dirty = true;
            }
            changed
        };
        if removed {
            let _ = self.save();
        }
        removed
    }

    /// Query entries for the preferences manager / FFI API, sorted by current
    /// Hime-BMR boost descending then commits descending.
    #[must_use]
    pub fn query(&self, request: &UserLexiconQuery) -> UserLexiconQueryResult {
        let now = now_secs();
        let inner = self.lock();
        let needle = request.query.trim().to_ascii_lowercase();
        let mut rows: Vec<UserLexiconEntryView> = Vec::new();
        for (&(key, ref text), &state) in &inner.entries {
            let pinyin = format_key(key);
            let code = format_key_compact(key);
            if !needle.is_empty()
                && !text.contains(request.query.trim())
                && !pinyin.contains(&needle)
                && !code.contains(&needle)
            {
                continue;
            }
            let b = boost_locked(&inner, key, text, now);
            rows.push(UserLexiconEntryView {
                pinyin,
                code,
                text: text.to_string(),
                commits: state.commits,
                episodes: state.episodes,
                fast_mass: b.fast_mass,
                slow_mass: b.slow_mass,
                boost: b.boost,
                probationary: b.probationary,
                origin: state.origin,
                last_ts: state.last_ts,
            });
        }
        rows.sort_by(|a, b| {
            b.boost
                .partial_cmp(&a.boost)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.commits.cmp(&a.commits))
                .then_with(|| a.text.cmp(&b.text))
        });
        let total = rows.len();
        let entries = rows
            .into_iter()
            .skip(request.offset)
            .take(request.limit())
            .collect();
        UserLexiconQueryResult {
            total,
            entries,
            info: self.info_locked(&inner),
        }
    }

    /// Apply one management edit and save immediately.
    pub fn edit(&self, edit: &UserLexiconEdit) -> Result<(), String> {
        let now = now_secs();
        let mut inner = self.lock();
        if edit.action == UserLexiconAction::Clear {
            *inner = Inner::default();
            inner.dirty = true;
            drop(inner);
            return self.save();
        }
        if inner.write_blocked {
            return Err(inner
                .load_error
                .clone()
                .unwrap_or_else(|| "user lexicon file is unreadable; clear it to start over".into()));
        }
        let text = edit.text.trim();
        if text.is_empty() {
            return Err("text is empty".into());
        }
        let char_len = text.chars().count();
        if char_len > MAX_WORD_SYLLABLES {
            return Err(format!("text exceeds {MAX_WORD_SYLLABLES} characters"));
        }
        if !text.chars().any(is_han_char) {
            return Err("text must contain at least one Han character".into());
        }

        match edit.action {
            UserLexiconAction::Delete => {
                if edit.code.trim().is_empty() {
                    let keys: Vec<u128> = inner
                        .entries
                        .keys()
                        .filter(|(_, t)| t.as_ref() == text)
                        .map(|(k, _)| *k)
                        .collect();
                    for k in keys {
                        remove_entry_locked(&mut inner, k, text);
                    }
                } else {
                    let key = parse_key(&edit.code)
                        .ok_or_else(|| format!("invalid pinyin code {:?}", edit.code))?;
                    remove_entry_locked(&mut inner, key, text);
                }
            }
            UserLexiconAction::Add => {
                let key = parse_key(&edit.code)
                    .ok_or_else(|| format!("invalid pinyin code {:?}", edit.code))?;
                if key_depth(key) != char_len {
                    return Err(format!(
                        "syllable count ({}) does not match character count ({char_len})",
                        key_depth(key)
                    ));
                }
                let bump = if edit.count == 0 { 2 } else { edit.count };
                inner.global_tick = inner.global_tick.saturating_add(1);
                let tick = inner.global_tick;
                let text_arc: Arc<str> = Arc::from(text);
                let prev = inner.entries.get(&(key, Arc::clone(&text_arc))).copied();
                let (ef, es, prev_commits, prev_eps) = match prev {
                    Some(e) => {
                        let (df, ds) = decay_factors(
                            tick.saturating_sub(e.last_tick),
                            now.saturating_sub(e.last_ts),
                        );
                        (
                            f64::from(e.fast_mass) * df,
                            f64::from(e.slow_mass) * ds,
                            e.commits,
                            e.episodes,
                        )
                    }
                    None => (0.0, 0.0, 0, 0),
                };
                let state = EntryState {
                    fast_mass: (ef as f32) + (bump as f32),
                    slow_mass: (es as f32) + (bump as f32),
                    commits: prev_commits.saturating_add(bump),
                    episodes: prev_eps.saturating_add(1),
                    burst_count: 0,
                    origin: UserLexiconOrigin::Manual,
                    last_tick: tick,
                    last_ts: now,
                };
                inner.entries.insert((key, Arc::clone(&text_arc)), state);
                let list = inner.by_key.entry(key).or_default();
                if !list.iter().any(|t| t.as_ref() == text) {
                    list.push(text_arc);
                }
            }
            UserLexiconAction::Set => {
                let key = parse_key(&edit.code)
                    .ok_or_else(|| format!("invalid pinyin code {:?}", edit.code))?;
                if edit.count == 0 {
                    remove_entry_locked(&mut inner, key, text);
                } else {
                    if key_depth(key) != char_len {
                        return Err(format!(
                            "syllable count ({}) does not match character count ({char_len})",
                            key_depth(key)
                        ));
                    }
                    inner.global_tick = inner.global_tick.saturating_add(1);
                    let tick = inner.global_tick;
                    let text_arc: Arc<str> = Arc::from(text);
                    let state = EntryState {
                        fast_mass: edit.count as f32,
                        slow_mass: edit.count as f32,
                        commits: edit.count,
                        episodes: edit.count.min(u32::from(u16::MAX)) as u16,
                        burst_count: 0,
                        origin: UserLexiconOrigin::Manual,
                        last_tick: tick,
                        last_ts: now,
                    };
                    inner.entries.insert((key, Arc::clone(&text_arc)), state);
                    let list = inner.by_key.entry(key).or_default();
                    if !list.iter().any(|t| t.as_ref() == text) {
                        list.push(text_arc);
                    }
                }
            }
            UserLexiconAction::Clear => unreachable!(),
        }
        inner.dirty = true;
        if inner.entries.len() > MAX_ENTRIES {
            enforce_capacity(&mut inner, now);
        }
        drop(inner);
        self.save()
    }

    // ---- persistence ----

    /// Atomically write the binary container to disk (no-op for in-memory stores).
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_deref() else {
            return Ok(());
        };
        let now = now_secs();
        let mut inner = self.lock();
        if inner.write_blocked {
            return Err(inner
                .load_error
                .clone()
                .unwrap_or_else(|| "user lexicon file is unreadable; clear it to start over".into()));
        }
        gc_stale_probation(&mut inner, now);
        inner.built_unixtime = now;
        let image = write_image(&inner);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("create {dir:?}: {e}"))?;
        }
        let tmp = path.with_extension(format!("hud.tmp.{}", std::process::id()));
        fs::write(&tmp, &image).map_err(|e| format!("write {tmp:?}: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("rename to {path:?}: {e}"))?;
        inner.dirty = false;
        inner.last_save = Some(Instant::now());
        Ok(())
    }

    /// Throttled save while typing (every 15s at most).
    pub fn save_if_due(&self) {
        if self.path.is_none() {
            return;
        }
        let due = {
            let inner = self.lock();
            inner.dirty
                && !inner.write_blocked
                && inner
                    .last_save
                    .is_none_or(|last| last.elapsed() >= SAVE_INTERVAL)
        };
        if due {
            if let Err(e) = self.save() {
                eprintln!("hime-core: user lexicon save failed: {e}");
            }
        }
    }

    /// Unconditional save when dirty (called on session destroy / scheme switch).
    pub fn flush(&self) {
        if self.path.is_none() {
            return;
        }
        let dirty = {
            let inner = self.lock();
            inner.dirty && !inner.write_blocked
        };
        if dirty {
            if let Err(e) = self.save() {
                eprintln!("hime-core: user lexicon flush failed: {e}");
            }
        }
    }
}

// ---- internal scoring & index helpers ----

#[inline]
fn decay_factors(dtick: u64, dsec: u64) -> (f64, f64) {
    let dday = (dsec as f64) / 86_400.0;
    let dt = dtick as f64;
    let ln2 = std::f64::consts::LN_2;
    let df = (-ln2 * (dt / HALF_LIFE_FAST_TICKS + dday / HALF_LIFE_FAST_DAYS)).exp();
    let ds = (-ln2 * (dt / HALF_LIFE_SLOW_TICKS + dday / HALF_LIFE_SLOW_DAYS)).exp();
    (df, ds)
}

#[inline]
fn decayed_code_fast(inner: &Inner, key: u128, ts_secs: u64) -> f64 {
    let Some(c) = inner.codes.get(&key) else {
        return 0.0;
    };
    let (df, _) = decay_factors(
        inner.global_tick.saturating_sub(c.last_tick),
        ts_secs.saturating_sub(c.last_ts),
    );
    f64::from(c.fast_total) * df
}

fn boost_locked(inner: &Inner, key: u128, text: &str, ts_secs: u64) -> UserWordBoost {
    let cf = decayed_code_fast(inner, key, ts_secs);
    let entry = inner.entries.get(&(key, Arc::from(text))).copied();

    let (ef, es, commits, episodes, origin) = match entry {
        Some(e) => {
            let (df, ds) = decay_factors(
                inner.global_tick.saturating_sub(e.last_tick),
                ts_secs.saturating_sub(e.last_ts),
            );
            (
                f64::from(e.fast_mass) * df,
                f64::from(e.slow_mass) * ds,
                e.commits,
                e.episodes,
                e.origin,
            )
        }
        None => (0.0, 0.0, 0, 0, UserLexiconOrigin::Selected),
    };

    let s_fast = if ef > 1e-9 {
        let gate = ef / (ef + THETA_FAST);
        gate * ALPHA_FAST * (1.0 + ef.min(CAP_FAST) / TAU_FAST).ln()
    } else {
        0.0
    };
    let s_slow = if es > 1e-9 {
        let gate = es / (es + THETA_SLOW);
        gate * ALPHA_SLOW * (1.0 + es.min(CAP_SLOW) / TAU_SLOW).ln()
    } else {
        0.0
    };
    let s_comp = if cf > 1e-6 {
        let share_fast = (ef + 0.5) / (cf + PRIOR_N);
        let neutral = 0.5 / PRIOR_N;
        let gate_c = cf / (cf + THETA_COMP);
        (gate_c * BETA_SHARE * (share_fast / neutral).ln()).clamp(COMP_MIN, COMP_MAX)
    } else {
        0.0
    };

    let probationary = origin != UserLexiconOrigin::Manual
        && (commits < PROBATION_MIN_COMMITS || (ef + es) < PROBATION_MIN_MASS);

    UserWordBoost {
        boost: s_fast + s_slow + s_comp,
        s_fast,
        s_slow,
        s_comp,
        fast_mass: ef,
        slow_mass: es,
        commits,
        episodes,
        origin,
        probationary,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_pattern_hits(
    inner: &Inner,
    patterns: &[Vec<u32>],
    depth: usize,
    prefix: u128,
    exact_depth: bool,
    ts_secs: u64,
    cap: usize,
    seen: &mut HashSet<(u128, Arc<str>)>,
    out: &mut Vec<UserLexiconHit>,
) {
    if out.len() >= cap {
        return;
    }
    if depth == patterns.len() {
        if exact_depth {
            if let Some(words) = inner.by_key.get(&prefix) {
                for text in words {
                    if seen.insert((prefix, Arc::clone(text))) {
                        out.push(UserLexiconHit {
                            key: prefix,
                            text: Arc::clone(text),
                            boost: boost_locked(inner, prefix, text, ts_secs),
                        });
                        if out.len() >= cap {
                            return;
                        }
                    }
                }
            }
        } else {
            let shift = syllables::shift_for(depth - 1);
            let low = prefix;
            let high = low.saturating_add(1u128 << shift);
            for (&k, words) in inner.by_key.range(low..high) {
                for text in words {
                    if seen.insert((k, Arc::clone(text))) {
                        out.push(UserLexiconHit {
                            key: k,
                            text: Arc::clone(text),
                            boost: boost_locked(inner, k, text, ts_secs),
                        });
                        if out.len() >= cap {
                            return;
                        }
                    }
                }
            }
        }
        return;
    }

    let shift = syllables::shift_for(depth);
    for &id in &patterns[depth] {
        if id == 0 {
            continue;
        }
        let low = prefix | (u128::from(id) << shift);
        let high = low.saturating_add(1u128 << shift);
        if inner.by_key.range(low..high).next().is_some() {
            collect_pattern_hits(
                inner,
                patterns,
                depth + 1,
                low,
                exact_depth,
                ts_secs,
                cap,
                seen,
                out,
            );
            if out.len() >= cap {
                return;
            }
        }
    }
}

fn remove_entry_locked(inner: &mut Inner, key: u128, text: &str) -> bool {
    let existed = inner.entries.remove(&(key, Arc::from(text))).is_some();
    if let Some(words) = inner.by_key.get_mut(&key) {
        words.retain(|t| t.as_ref() != text);
        if words.is_empty() {
            inner.by_key.remove(&key);
        }
    }
    existed
}

/// Drop stale one-off unconfirmed entries whose fast working memory has decayed
/// below 0.05 (auto-GC during save keeps the user dictionary spotless).
fn gc_stale_probation(inner: &mut Inner, now: u64) {
    let stale: Vec<(u128, Arc<str>)> = inner
        .entries
        .iter()
        .filter(|(_, e)| {
            if e.origin == UserLexiconOrigin::Manual || e.commits >= 2 {
                return false;
            }
            let (df, _) = decay_factors(
                inner.global_tick.saturating_sub(e.last_tick),
                now.saturating_sub(e.last_ts),
            );
            f64::from(e.fast_mass) * df < 0.05
        })
        .map(|((k, t), _)| (*k, Arc::clone(t)))
        .collect();
    for (k, t) in stale {
        remove_entry_locked(inner, k, &t);
    }

    // Prune negligible code exposure records with no active entries left.
    inner.codes.retain(|k, c| {
        if inner.by_key.contains_key(k) {
            return true;
        }
        let (df, ds) = decay_factors(
            inner.global_tick.saturating_sub(c.last_tick),
            now.saturating_sub(c.last_ts),
        );
        f64::from(c.fast_total) * df >= 0.01 || f64::from(c.slow_total) * ds >= 0.01
    });
}

/// Evict lowest retention-value entries when over [`MAX_ENTRIES`], preserving
/// `Manual` entries.
fn enforce_capacity(inner: &mut Inner, now: u64) {
    gc_stale_probation(inner, now);
    if inner.entries.len() <= MAX_ENTRIES {
        return;
    }
    let mut scored: Vec<(f64, u128, Arc<str>)> = inner
        .entries
        .iter()
        .filter(|(_, e)| e.origin != UserLexiconOrigin::Manual)
        .map(|((k, t), e)| {
            let (df, ds) = decay_factors(
                inner.global_tick.saturating_sub(e.last_tick),
                now.saturating_sub(e.last_ts),
            );
            let ef = f64::from(e.fast_mass) * df;
            let es = f64::from(e.slow_mass) * ds;
            let retention = es + 0.5 * ef + 0.2 * (1.0 + f64::from(e.episodes)).ln();
            (retention, *k, Arc::clone(t))
        })
        .collect();
    scored.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let drop_count = inner.entries.len().saturating_sub(MAX_ENTRIES);
    for (_, k, t) in scored.into_iter().take(drop_count) {
        remove_entry_locked(inner, k, &t);
    }
}

// ---- binary serialization (HMUD v1) ----

fn write_image(inner: &Inner) -> Vec<u8> {
    let mut payload = Vec::with_capacity(inner.entries.len() * 58 + inner.codes.len() * 40);

    // Sort deterministically for clean diffs / reproducible tests.
    let mut sorted_entries: Vec<(&(u128, Arc<str>), &EntryState)> = inner.entries.iter().collect();
    sorted_entries.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| a.0 .1.cmp(&b.0 .1)));

    for ((key, text), state) in &sorted_entries {
        let tb = text.as_bytes();
        let Ok(tlen) = u16::try_from(tb.len()) else {
            continue;
        };
        payload.extend_from_slice(&key.to_le_bytes());
        payload.extend_from_slice(&state.fast_mass.to_le_bytes());
        payload.extend_from_slice(&state.slow_mass.to_le_bytes());
        payload.extend_from_slice(&state.commits.to_le_bytes());
        payload.extend_from_slice(&state.episodes.to_le_bytes());
        payload.push(state.burst_count);
        payload.push(state.origin as u8);
        payload.extend_from_slice(&state.last_tick.to_le_bytes());
        payload.extend_from_slice(&state.last_ts.to_le_bytes());
        payload.extend_from_slice(&tlen.to_le_bytes());
        payload.extend_from_slice(tb);
    }

    let mut sorted_codes: Vec<(&u128, &CodeExposure)> = inner.codes.iter().collect();
    sorted_codes.sort_by_key(|(k, _)| **k);

    for (key, c) in &sorted_codes {
        payload.extend_from_slice(&key.to_le_bytes());
        payload.extend_from_slice(&c.fast_total.to_le_bytes());
        payload.extend_from_slice(&c.slow_total.to_le_bytes());
        payload.extend_from_slice(&c.last_tick.to_le_bytes());
        payload.extend_from_slice(&c.last_ts.to_le_bytes());
    }

    let payload_crc = crc32(&payload);
    let mut header = [0u8; HEADER_LEN];
    header[0..8].copy_from_slice(&MAGIC);
    header[8..16].copy_from_slice(&inner.global_tick.to_le_bytes());
    header[16..24].copy_from_slice(&inner.built_unixtime.to_le_bytes());
    header[24..28].copy_from_slice(&(sorted_entries.len() as u32).to_le_bytes());
    header[28..32].copy_from_slice(&(sorted_codes.len() as u32).to_le_bytes());
    header[32..36].copy_from_slice(&payload_crc.to_le_bytes());
    let header_crc = crc32(&header[0..36]);
    header[36..40].copy_from_slice(&header_crc.to_le_bytes());

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&payload);
    out
}

fn read_image(bytes: &[u8]) -> Result<Inner, String> {
    if bytes.len() < HEADER_LEN {
        return Err(format!(
            "user lexicon file is {} bytes, shorter than the {HEADER_LEN}-byte header",
            bytes.len()
        ));
    }
    if bytes[0..8] != MAGIC {
        return Err("invalid user lexicon magic (expected HMUD v1)".into());
    }
    let stored_header_crc = u32::from_le_bytes(bytes[36..40].try_into().unwrap());
    let computed_header_crc = crc32(&bytes[0..36]);
    if stored_header_crc != computed_header_crc {
        return Err(format!(
            "header CRC mismatch (stored {stored_header_crc:#010x}, computed {computed_header_crc:#010x})"
        ));
    }
    let global_tick = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    let built_unixtime = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let entry_count = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
    let code_count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let stored_payload_crc = u32::from_le_bytes(bytes[32..36].try_into().unwrap());

    let payload = &bytes[HEADER_LEN..];
    let computed_payload_crc = crc32(payload);
    if stored_payload_crc != computed_payload_crc {
        return Err(format!(
            "payload CRC mismatch (stored {stored_payload_crc:#010x}, computed {computed_payload_crc:#010x})"
        ));
    }

    let mut pos = 0usize;
    let take = |pos: &mut usize, n: usize| -> Result<&[u8], String> {
        let end = pos
            .checked_add(n)
            .ok_or_else(|| "offset overflow".to_owned())?;
        if end > payload.len() {
            return Err("truncated user lexicon payload".into());
        }
        let slice = &payload[*pos..end];
        *pos = end;
        Ok(slice)
    };

    let mut inner = Inner {
        entries: HashMap::with_capacity(entry_count),
        by_key: BTreeMap::new(),
        codes: HashMap::with_capacity(code_count),
        global_tick,
        built_unixtime,
        write_blocked: false,
        load_error: None,
        dirty: false,
        last_save: None,
    };

    for _ in 0..entry_count {
        let key = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
        let fast_mass = f32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let slow_mass = f32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let commits = u32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let episodes = u16::from_le_bytes(take(&mut pos, 2)?.try_into().unwrap());
        let burst_count = take(&mut pos, 1)?[0];
        let origin = UserLexiconOrigin::from_u8(take(&mut pos, 1)?[0]);
        let last_tick = u64::from_le_bytes(take(&mut pos, 8)?.try_into().unwrap());
        let last_ts = u64::from_le_bytes(take(&mut pos, 8)?.try_into().unwrap());
        let tlen = u16::from_le_bytes(take(&mut pos, 2)?.try_into().unwrap()) as usize;
        let text = std::str::from_utf8(take(&mut pos, tlen)?)
            .map_err(|_| "user lexicon entry text is not valid UTF-8".to_owned())?;
        let text_arc: Arc<str> = Arc::from(text);
        inner.entries.insert(
            (key, Arc::clone(&text_arc)),
            EntryState {
                fast_mass,
                slow_mass,
                commits,
                episodes,
                burst_count,
                origin,
                last_tick,
                last_ts,
            },
        );
        inner.by_key.entry(key).or_default().push(text_arc);
    }

    for _ in 0..code_count {
        let key = u128::from_le_bytes(take(&mut pos, 16)?.try_into().unwrap());
        let fast_total = f32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let slow_total = f32::from_le_bytes(take(&mut pos, 4)?.try_into().unwrap());
        let last_tick = u64::from_le_bytes(take(&mut pos, 8)?.try_into().unwrap());
        let last_ts = u64::from_le_bytes(take(&mut pos, 8)?.try_into().unwrap());
        inner.codes.insert(
            key,
            CodeExposure { fast_total, slow_total, last_tick, last_ts },
        );
    }

    if pos != payload.len() {
        return Err(format!(
            "trailing bytes in user lexicon payload ({} unread)",
            payload.len() - pos
        ));
    }
    Ok(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank_pair<'a>(
        lex: &UserLexicon,
        code: &str,
        builtin: &[(&'a str, i64)],
        ts: u64,
    ) -> Vec<&'a str> {
        let key = parse_key(code).unwrap();
        let top_builtin = builtin
            .iter()
            .filter(|(_, w)| *w >= INCUMBENT_MIN_WEIGHT)
            .max_by_key(|(_, w)| *w)
            .map(|(t, _)| *t);

        let mut scored: Vec<(&'a str, i64, f64, bool)> = builtin
            .iter()
            .map(|&(t, w)| {
                let (sc, b) = lex.score_candidate_at(key, t, w, 1.0, 0.0, ts);
                (t, w, sc, b.probationary)
            })
            .collect();

        if let Some(inc) = top_builtin {
            let inc_score = scored
                .iter()
                .find(|(t, _, _, _)| *t == inc)
                .map(|(_, _, s, _)| *s)
                .unwrap();
            for row in &mut scored {
                if row.0 != inc && row.3 && row.2 >= inc_score {
                    row.2 = inc_score - 1e-3;
                }
            }
        }
        scored.sort_by(|a, b| {
            b.2.partial_cmp(&a.2)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.1.cmp(&a.1))
        });
        scored.into_iter().map(|r| r.0).collect()
    }

    #[test]
    fn oov_vs_weak_builtin_never_jumps_on_first_hit_and_wins_on_second() {
        let lex = UserLexicon::in_memory();
        let key = parse_key("lingbai").unwrap();
        let words = [("零百", 126), ("灵摆", 0)];
        let t0 = 1_700_000_000;

        // 1st commit (OOV assembled): stays behind incumbent `零百`.
        lex.record_at(key, "灵摆", RecordIntent::AssembledOov, t0);
        assert_eq!(rank_pair(&lex, "lingbai", &words, t0 + 5), vec!["零百", "灵摆"]);

        // 2nd commit (even 5s later): confirmed -> overtakes `零百`.
        lex.record_at(key, "灵摆", RecordIntent::ExplicitNear, t0 + 5);
        assert_eq!(rank_pair(&lex, "lingbai", &words, t0 + 10), vec!["灵摆", "零百"]);
    }

    #[test]
    fn near_tie_flips_on_two_commits_and_reverses_cleanly() {
        let lex = UserLexicon::in_memory();
        let key = parse_key("lianjie").unwrap();
        let words = [("连接", 34_483), ("链接", 31_264)];
        let mut ts = 1_700_000_000;

        lex.record_at(key, "链接", RecordIntent::ExplicitNear, ts);
        assert_eq!(rank_pair(&lex, "lianjie", &words, ts)[0], "连接");

        ts += 1800;
        lex.advance_tick(20);
        lex.record_at(key, "链接", RecordIntent::ExplicitNear, ts);
        assert_eq!(rank_pair(&lex, "lianjie", &words, ts)[0], "链接");

        // Flip back with 2 commits of `连接`.
        ts += 1800;
        lex.advance_tick(20);
        lex.record_at(key, "连接", RecordIntent::ExplicitNear, ts);
        assert_eq!(rank_pair(&lex, "lianjie", &words, ts)[0], "链接");

        ts += 1800;
        lex.advance_tick(20);
        lex.record_at(key, "连接", RecordIntent::ExplicitNear, ts);
        assert_eq!(rank_pair(&lex, "lianjie", &words, ts)[0], "连接");
    }

    #[test]
    fn mega_wall_requires_sustained_confirmations_not_one_hit_nor_forever() {
        let lex = UserLexicon::in_memory();
        let key = parse_key("wenti").unwrap();
        let words = [("问题", 160_751), ("文体", 1_049)];
        let mut ts = 1_700_000_000;

        for step in 1..=5 {
            lex.record_at(key, "文体", RecordIntent::ExplicitNear, ts);
            assert_eq!(
                rank_pair(&lex, "wenti", &words, ts)[0],
                "问题",
                "step {step} should not yet overthrow mega-incumbent 问题"
            );
            ts += 3600;
            lex.advance_tick(50);
        }
        // Step 6: sustained preference finally overcomes the 153x corpus barrier.
        lex.record_at(key, "文体", RecordIntent::ExplicitNear, ts);
        assert_eq!(rank_pair(&lex, "wenti", &words, ts)[0], "文体");
    }

    #[test]
    fn burst_spam_cannot_hijack_strong_incumbent_or_persist_next_day() {
        let lex = UserLexicon::in_memory();
        let key = parse_key("nihao").unwrap();
        let words = [("你好", 5_328), ("拟好", 64)];
        let mut ts = 1_700_000_000;

        for _ in 0..4 {
            lex.record_at(key, "拟好", RecordIntent::ExplicitNear, ts);
            assert_eq!(rank_pair(&lex, "nihao", &words, ts)[0], "你好");
            ts += 5;
        }
        lex.advance_tick(400);
        assert_eq!(rank_pair(&lex, "nihao", &words, ts + 86_400)[0], "你好");
    }

    #[test]
    fn rollback_erases_newly_created_entry_and_restores_existing() {
        let lex = UserLexicon::in_memory();
        let key = parse_key("lingbai").unwrap();
        let ts = 1_700_000_000;

        let tok = lex
            .record_at(key, "灵摆", RecordIntent::AssembledOov, ts)
            .unwrap();
        assert_eq!(lex.len(), 1);
        assert!(lex.rollback(&tok));
        assert!(lex.is_empty(), "rolled-back brand-new OOV entry must vanish");
        assert_eq!(lex.code_fast_total_at(key, ts), 0.0);

        // Existing entry rolls back cleanly to previous count.
        lex.record_at(key, "灵摆", RecordIntent::AssembledOov, ts);
        let tok2 = lex
            .record_at(key, "灵摆", RecordIntent::ExplicitNear, ts + 60)
            .unwrap();
        assert_eq!(lex.boost_of_at(key, "灵摆", ts + 60).commits, 2);
        assert!(lex.rollback(&tok2));
        assert_eq!(lex.boost_of_at(key, "灵摆", ts + 60).commits, 1);
    }

    #[test]
    fn binary_persistence_round_trips_and_blocks_corrupt_files() {
        let path = std::env::temp_dir().join(format!(
            "hime-user-lexicon-test-{}.hud",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);

        let lex = UserLexicon::empty(&path);
        let k = parse_key("ling bai").unwrap();
        let now = now_secs();
        lex.record_at(k, "灵摆", RecordIntent::AssembledOov, now);
        lex.record_at(k, "灵摆", RecordIntent::ExplicitNear, now + 10);
        lex.save().expect("save succeeds");

        let reloaded = UserLexicon::load(&path);
        assert!(!reloaded.write_blocked());
        assert_eq!(reloaded.len(), 1);
        let b = reloaded.boost_of_at(k, "灵摆", now + 20);
        assert_eq!(b.commits, 2);
        assert_eq!(b.origin, UserLexiconOrigin::Assembled);
        assert!(!b.probationary);

        // Corrupt bytes block writes until explicit Clear.
        fs::write(&path, b"corrupt-junk").unwrap();
        let broken = UserLexicon::load(&path);
        assert!(broken.write_blocked());
        assert!(broken.load_error().is_some());
        assert!(broken.save().is_err());
        broken
            .edit(&UserLexiconEdit {
                action: UserLexiconAction::Clear,
                ..UserLexiconEdit::default()
            })
            .expect("clear unblocks");
        assert!(!broken.write_blocked());
        assert!(broken.is_empty());

        let _ = fs::remove_file(&path);
    }
}
