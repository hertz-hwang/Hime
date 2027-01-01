//! Moran Express / Hybrid Shuangpin decoder (`ShuangpinMode::Hybrid` and `Pure`).
//!
//! Decodes mixed sound+shape Shuangpin streams where every character may be
//! entered as `YY` (pure SP), `YYX` (+1 aux), `YYXX` (+2 aux, lower priority
//! than 2-char phrases when `XX` is also a valid syllable), `YYXXo` / `YYXX/`
//! (high-priority single char), or `YYX/` (3-key forced single char), plus
//! `ppXX` radical input, explicit `'` boundaries (from `Ctrl+L`), flykeys, and
//! fuzzy pinyin — all over one unified byte lattice scored by Hime's n-gram
//! model, user n-gram, delta 4-gram, and session cache LM.
//!
//! On top of the smart decoder, [`HybridEngine::translate`] integrates Moran's
//! fixed quick-code table (`⚡️`), 4-key dynamic/inflexible matrix + secondary
//! injection, reorder fusion (`moran_reorder_filter`), word-level aux filter
//! (`enable_word_filter`), single-char 出简让全 (IJRQ), and word-level IJRQ.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::cache_lm::{self, CacheLm};
use crate::config::{Config, FuzzyPinyin, InjectPrioritize, ShuangpinMode};
use crate::delta4::Delta4;
use crate::ngram::{NgramModel, CP_BOS, CP_EOS};
use crate::pinyin::decoder::{self, context_tail};
use crate::pinyin::lexicon::PinyinLexicon;
use crate::pinyin::syllables;
use crate::pinyin::{expand_fuzzy_syllable, DoublePinyin};
use crate::user_lexicon::{
    self, UserLexicon, GAMMA_BASE, INCUMBENT_MIN_WEIGHT, SINGLE_CHAR_BOS_SCALE,
    SINGLE_CHAR_MIN_COMMITS,
};
use crate::user_ngram::UserNgram;
use crate::word_lm::WordNgramModel;

use super::assets::ShuangpinAssets;
use super::candidate::{CandSource, SpCandidate};

/// Indicator shown for Moran fixed quick codes.
pub const QUICK_CODE_INDICATOR: &str = "⚡️";
/// Indicator shown for pinned candidates.
pub const PIN_INDICATOR: &str = "📌";

/// Maximum syllables combined into one dictionary word edge.
const MAX_CHAIN_TOKENS: usize = 6;
/// Maximum syllable reading combinations expanded per multi-token word chain.
const MAX_SYL_COMBOS: usize = 8;
/// Beam histories kept per `(prev2, prev1)` context at each byte position.
const DIVERSITY: usize = 16;
/// Total beam cap per byte position.
const BEAM_CAP: usize = 48;
/// Scoring weights aligned with `pinyin::decoder`.
const BETA_EMIT: f64 = 0.45;
const BETA_LEX: f64 = 0.35;
const GAMMA_WORD: f64 = 0.80;
const RANK_PENALTY: f64 = 0.03;
const EMIT_GUARD: f64 = 1000.0;
/// Penalty for unforced `YYXX` when `XX` is also a valid 2-key SP syllable,
/// ensuring 2-char words (`nihk` → 你好, `doxx` → 多谢) outrank single chars.
const ABBREV_YYXX_PENALTY: f64 = -7.5;
/// Bonus for explicit forced single-char codes (`YYXXo`, `YYXX/`, `YYX/`).
const FORCED_SINGLE_BONUS: f64 = 6.0;
/// Small bonus when an aux-constrained token matches, rewarding explicit user intent.
const AUX_MATCH_BONUS: f64 = 0.6;
/// Penalty on synthetic trailing-initial completions in Shuangpin Hybrid mode so
/// real inline-aux words (`yblih` → `有利`) win, while rare garbage aux
/// chars (`gkdeaidephdeubd` → `涭`) lose to fluent sentence completions.
const TRAILING_INITIAL_PENALTY: f64 = -3.5;
/// Scale converting Hime-BMR nats (`GAMMA_BASE = 0.85`) into HybridEngine's
/// `BETA_LEX = 0.35` lattice scale so Shuangpin and Quanpin share identical
/// crossover curves across built-in frequency barriers.
const HYBRID_USER_BOOST_SCALE: f64 = BETA_LEX / GAMMA_BASE;
/// Probationary OOV edge discount in Shuangpin lattice so a 1st-commit OOV
/// phrase competes genuinely on LM + context + freshness rather than jumping #1.
const HYBRID_PROBATION_OOV_PENALTY: f64 = -2.8;

/// Session-scoped state for word-level 出简让全 (`shuangpin_ijrq_word`).
#[derive(Debug, Default, Clone)]
pub struct WordIjrqState {
    pub last_input: String,
    pub last_top_text: String,
}

impl WordIjrqState {
    pub fn reset(&mut self) {
        self.last_input.clear();
        self.last_top_text.clear();
    }
}

/// One parsed character-level token inside the compacted (delimiter-stripped) input.
#[derive(Debug, Clone)]
struct Token {
    /// Start byte in compacted input.
    start: usize,
    /// End byte in compacted input.
    end: usize,
    /// Candidate full-pinyin syllables for the 2-key SP head.
    syllables: Vec<String>,
    /// Auxiliary constraint: 0, 1, or 2 lowercase letters.
    aux: [u8; 2],
    aux_len: usize,
    /// `true` for `YYXXo`, `YYXX/`, `YYX/` (explicit high-priority single char).
    forced_single: bool,
    /// `true` for `YYXX/` and `YYX/` (cannot participate in multi-char word edges).
    strict_single_only: bool,
    /// `true` for unforced `YYXX` when `XX` itself forms a valid SP syllable.
    abbrev_penalty: bool,
    /// `true` for `ppXX` radical/component input.
    radical_only: bool,
    /// Display string in Shuangpin form (e.g. `"jwlk°"` for `"jwlko"`).
    sp_display: String,
    /// Display string in full-pinyin form (e.g. `"jia"` or `"jia[lk]"`).
    py_display: String,
    /// Raw byte span in original input (including any consumed `'` delimiter before next token).
    raw_len: usize,
}

/// One edge on the byte lattice.
#[derive(Debug, Clone)]
struct LatticeEdge {
    end: usize,
    text: Arc<str>,
    scalars: Vec<u32>,
    sp_split: String,
    py_split: String,
    token_lens: Vec<usize>,
    last_token_had_aux: bool,
    prior: f64,
    is_single_char: bool,
    forced_single: bool,
    abbrev_penalty: bool,
    is_trailing_partial: bool,
    /// Built-in `py.hdict` weight (`0` for OOV user phrases).
    builtin_weight: i64,
    /// True when multi-char `UserLexicon` boost was applied to `prior`
    /// (prevents double-counting `UserNgram` on word-internal transitions).
    user_boosted: bool,
    /// True when this edge is a probationary user candidate (cannot overtake an
    /// authentic built-in incumbent on 1st unconfirmed hit).
    probationary_user: bool,
}

#[derive(Debug, Clone)]
struct BeamNode {
    prev2: u32,
    prev1: u32,
    score: f64,
    start: usize,
    back: usize,
    edge: Option<LatticeEdge>,
}

/// Compacted view of `raw_input` where explicit `'` delimiters are recorded as
/// mandatory token boundaries (`breaks[pos] = true`) without losing exact
/// byte offsets back into `raw_input`.
struct CompactedInput {
    bytes: Vec<u8>,
    /// `breaks[i]` is true when a `'` appeared right before compacted index `i`.
    breaks: Vec<bool>,
    /// `raw_end[i]` is the byte offset in `raw_input` corresponding to compacted prefix `0..i`
    /// (excluding a trailing `'` right at the boundary).
    raw_end: Vec<usize>,
    /// `raw_start[i]` is the byte offset in `raw_input` of compacted byte `i`.
    raw_start: Vec<usize>,
    raw_len: usize,
}

impl CompactedInput {
    fn from_raw(raw: &str) -> Self {
        let mut bytes = Vec::with_capacity(raw.len());
        let mut breaks = Vec::with_capacity(raw.len() + 1);
        let mut raw_start = Vec::with_capacity(raw.len());
        let mut raw_end = Vec::with_capacity(raw.len() + 1);
        raw_end.push(0);
        let mut pending_break = false;

        for (idx, &b) in raw.as_bytes().iter().enumerate() {
            if b == b'\'' {
                pending_break = true;
                continue;
            }
            bytes.push(b);
            breaks.push(pending_break);
            pending_break = false;
            raw_start.push(idx);
            raw_end.push(idx + 1);
        }
        breaks.push(pending_break);
        Self { bytes, breaks, raw_end, raw_start, raw_len: raw.len() }
    }

    fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Next forced break strictly after `start` (or `self.len()`).
    fn segment_limit(&self, start: usize) -> usize {
        for pos in (start + 1)..self.bytes.len() {
            if self.breaks[pos] {
                return pos;
            }
        }
        self.bytes.len()
    }

    /// Raw byte length consumed by compacted range `0..compacted_end`.
    /// If `compacted_end == self.len()`, consumes the entire `raw_input`
    /// (including any trailing `'`).
    fn raw_bytes_for_prefix(&self, compacted_end: usize) -> usize {
        if compacted_end == 0 {
            return 0;
        }
        if compacted_end >= self.bytes.len() {
            self.raw_len
        } else {
            // Also include an explicit `'` sitting immediately after this prefix.
            let mut end = self.raw_end[compacted_end];
            if compacted_end < self.raw_start.len() && self.breaks[compacted_end] {
                end = self.raw_start[compacted_end];
            }
            end
        }
    }

    /// Raw byte length of compacted token `[start..end)`.
    fn raw_span(&self, start: usize, end: usize) -> usize {
        self.raw_bytes_for_prefix(end).saturating_sub(self.raw_bytes_for_prefix(start))
    }
}

/// Moran Hybrid + Pure decoding engine (supports both 双拼 with `Some(map)`
/// and 全拼 with `None`).
#[derive(Debug)]
pub struct HybridEngine {
    pub map: Option<DoublePinyin>,
    pub lexicon: Arc<PinyinLexicon>,
    pub model: Option<Arc<NgramModel>>,
    pub user: Option<Arc<UserNgram>>,
    pub user_lexicon: Option<Arc<UserLexicon>>,
    pub delta4: Option<Arc<Delta4>>,
    pub word_lm: Option<Arc<WordNgramModel>>,
    pub cache_lm: Option<Arc<Mutex<CacheLm>>>,
    pub assets: ShuangpinAssets,
}

impl HybridEngine {
    #[must_use]
    pub fn new(
        map: DoublePinyin,
        lexicon: Arc<PinyinLexicon>,
        model: Option<Arc<NgramModel>>,
        user: Option<Arc<UserNgram>>,
        delta4: Option<Arc<Delta4>>,
        cache_lm: Option<Arc<Mutex<CacheLm>>>,
        assets: ShuangpinAssets,
    ) -> Self {
        Self {
            map: Some(map),
            lexicon,
            model,
            user,
            user_lexicon: None,
            delta4,
            word_lm: None,
            cache_lm,
            assets,
        }
    }

    /// Construct a Quanpin (`CodeType::Quanpin`, `map = None`) Moran engine
    /// sharing the same quick-code, inline `` ` `` aux, IJRQ, and LM stack.
    #[must_use]
    pub fn new_quanpin(
        lexicon: Arc<PinyinLexicon>,
        model: Option<Arc<NgramModel>>,
        user: Option<Arc<UserNgram>>,
        delta4: Option<Arc<Delta4>>,
        cache_lm: Option<Arc<Mutex<CacheLm>>>,
        assets: ShuangpinAssets,
    ) -> Self {
        Self {
            map: None,
            lexicon,
            model,
            user,
            user_lexicon: None,
            delta4,
            word_lm: None,
            cache_lm,
            assets,
        }
    }

    /// Attach a dynamic word-level [`UserLexicon`] (Hime-BMR).
    #[must_use]
    pub fn with_user_lexicon(mut self, user_lexicon: Option<Arc<UserLexicon>>) -> Self {
        self.user_lexicon = user_lexicon;
        self
    }

    /// Whether this engine runs in Quanpin (`CodeType::Quanpin`) mode.
    #[must_use]
    pub fn is_quanpin(&self) -> bool {
        self.map.is_none()
    }

    /// Attach an optional HFNGMF v2 word-level n-gram model (`.hwng`) for
    /// finalist reranking (`None` keeps the baseline order).
    #[must_use]
    pub fn with_word_lm(mut self, word_lm: Option<Arc<WordNgramModel>>) -> Self {
        self.word_lm = word_lm;
        self
    }

    /// Full Moran Hybrid translation (Fixed Quick Codes + Reorder Fusion +
    /// Word Filter + Smart Lattice + Single-char & Word-level IJRQ).
    ///
    /// When `config.shuangpin_mode == ShuangpinMode::Pure`, skips fixed quick
    /// codes, aux matching, and IJRQ, serving pure Shuangpin words + sentences.
    pub fn translate(
        &self,
        raw_input: &str,
        context: &str,
        config: Config,
        is_sentence_making: bool,
        word_ijrq: Option<&mut WordIjrqState>,
        limit: usize,
    ) -> Vec<SpCandidate> {
        if raw_input.is_empty() || limit == 0 {
            return Vec::new();
        }
        if config.shuangpin_mode == ShuangpinMode::Pure {
            return self.decode_smart(raw_input, context, config, limit, false);
        }

        let is_qp = self.is_quanpin();
        let input_len = raw_input.len();
        let has_delim = raw_input.contains('\'');
        let has_tick = raw_input.contains('`');

        // 1. Collect Fixed Quick-Code candidates according to Moran's rules.
        let mut fixed_head: Vec<SpCandidate> = Vec::new();
        let mut injected_secondary: Vec<SpCandidate> = Vec::new();
        let fixed_hits =
            if !has_delim && !has_tick && raw_input.bytes().all(|b| b.is_ascii_lowercase()) {
                self.assets.fixed.lookup(raw_input)
            } else {
                &[]
            };

        if !fixed_hits.is_empty() {
            if input_len == 4 {
                if config.shuangpin_inflexible {
                    for entry in fixed_hits {
                        let include = match (
                            config.shuangpin_inject_fixed_chars,
                            config.shuangpin_inject_fixed_words,
                        ) {
                            (true, true) => !is_sentence_making || entry.char_len <= 2,
                            (false, true) => {
                                entry.char_len > 1 && (!is_sentence_making || entry.char_len == 2)
                            }
                            (true, false) => entry.char_len == 1 || entry.char_len == 2,
                            (false, false) => entry.char_len == 2,
                        };
                        if include {
                            fixed_head.push(self.fixed_candidate(entry, raw_input));
                        }
                    }
                } else {
                    // Dynamic mode (动词): inject chars and/or >=3-char words after slot #1.
                    let mut chars_buf = Vec::new();
                    let mut words_buf = Vec::new();
                    for entry in fixed_hits {
                        let want_char = config.shuangpin_inject_fixed_chars && entry.char_len == 1;
                        let want_word = config.shuangpin_inject_fixed_words
                            && entry.char_len > 2
                            && !is_sentence_making;
                        if want_char || want_word {
                            let cand = self.fixed_candidate(entry, raw_input);
                            match config.shuangpin_inject_prioritize {
                                InjectPrioritize::Any => injected_secondary.push(cand),
                                InjectPrioritize::Char | InjectPrioritize::Word => {
                                    if entry.char_len == 1 {
                                        chars_buf.push(cand);
                                    } else {
                                        words_buf.push(cand);
                                    }
                                }
                            }
                        }
                    }
                    match config.shuangpin_inject_prioritize {
                        InjectPrioritize::Char => {
                            injected_secondary.extend(chars_buf);
                            injected_secondary.extend(words_buf);
                        }
                        InjectPrioritize::Word => {
                            injected_secondary.extend(words_buf);
                            injected_secondary.extend(chars_buf);
                        }
                        InjectPrioritize::Any => {}
                    }
                }
            } else if input_len < 4 {
                for entry in fixed_hits {
                    if !is_sentence_making || entry.char_len == 1 {
                        fixed_head.push(self.fixed_candidate(entry, raw_input));
                    }
                }
            } else if !is_sentence_making {
                for entry in fixed_hits {
                    fixed_head.push(self.fixed_candidate(entry, raw_input));
                }
            }
        }

        // 2. Optional Word-level Aux Filter (enable_word_filter).
        let mut word_filter_hits: Vec<SpCandidate> = Vec::new();
        if config.shuangpin_word_filter && !has_delim {
            if is_qp {
                if let Some((base, aux)) = raw_input.rsplit_once('`') {
                    if !base.is_empty()
                        && !base.contains('`')
                        && base.bytes().all(|b| b.is_ascii_lowercase())
                        && aux.len() == 1
                        && aux.as_bytes()[0].is_ascii_lowercase()
                    {
                        word_filter_hits = self.word_filter_candidates_quanpin(
                            base,
                            aux.as_bytes()[0],
                            raw_input,
                            context,
                            config,
                            limit,
                        );
                    }
                }
            } else if (input_len == 5 || input_len == 7)
                && raw_input.bytes().all(|b| b.is_ascii_lowercase())
            {
                word_filter_hits = self.word_filter_candidates(raw_input, context, config, limit);
            }
        }

        // 3. Smart Hybrid decoding (sound + inline aux + sentences + prefix words).
        let mut smart = self.decode_smart(raw_input, context, config, limit.max(48), true);

        // 4. Single-char 出简让全 (IJRQ).
        let trigger_single_ijrq = if is_qp {
            !has_delim && is_quanpin_full_aux_single(raw_input)
        } else {
            !has_delim
                && (input_len == 4
                    || (input_len == 5 && (raw_input.ends_with('o') || raw_input.ends_with('/'))))
        };
        if config.shuangpin_ijrq && trigger_single_ijrq {
            smart = self.apply_single_char_ijrq(
                smart,
                raw_input,
                config.page_size,
                !config.shuangpin_quick_code_hint,
            );
        }

        // 5. Reorder Fusion (moran_reorder_filter) + Secondary Injection.
        let mut merged = self.fuse_and_inject(
            fixed_head,
            word_filter_hits,
            smart,
            injected_secondary,
            limit,
        );

        // 6. Fallback: if smart & fixed_head yielded nothing (e.g., fixed-only 4-key word
        //    in dynamic mode like `wtgt` when `wt` is not a valid SP syllable), emit fixed_hits!
        if merged.is_empty() && !fixed_hits.is_empty() {
            for entry in fixed_hits {
                if !is_sentence_making || entry.char_len == 1 {
                    merged.push(self.fixed_candidate(entry, raw_input));
                }
            }
        }

        // 7. Word-level IJRQ (首选下沉 on 4->5 / 6->7 / 8->9, or Quanpin `base -> base`a`).
        if config.shuangpin_ijrq_word {
            if let Some(state) = word_ijrq {
                if is_qp {
                    apply_word_ijrq_quanpin(&mut merged, raw_input, state);
                } else {
                    apply_word_ijrq(&mut merged, raw_input, state);
                }
            }
        } else if let Some(state) = word_ijrq {
            state.reset();
        }

        merged.truncate(limit);
        merged
    }

    /// Pure/Hybrid smart decoding (without Moran fixed quick codes or IJRQ).
    /// Also used by [`super::fushai::FushaiEngine`] with `allow_aux = false`.
    pub fn decode_smart(
        &self,
        raw_input: &str,
        context: &str,
        config: Config,
        limit: usize,
        allow_aux: bool,
    ) -> Vec<SpCandidate> {
        if self.is_quanpin() {
            return self.decode_smart_quanpin(raw_input, context, config, limit, allow_aux);
        }
        let compact = CompactedInput::from_raw(raw_input);
        let n = compact.len();
        if n == 0 || limit == 0 {
            return Vec::new();
        }

        // Single trailing letter (len 1): query lexicon initials/prefixes.
        if n == 1 {
            return self.single_letter_candidates(compact.bytes[0], raw_input, context, limit);
        }

        // Tokenize all candidate character tokens at every byte offset.
        let tokens_at: Vec<Vec<Token>> = (0..n)
            .map(|start| self.tokens_from(&compact, start, config, allow_aux))
            .collect();

        // Check whether input ends with an unfinished trailing single letter
        // (only when the entire input is pure SP pairs + 1 trailing letter or
        // the lattice cannot reach `n` directly).
        let (prev2, prev1) = context_tail(context);

        // Build unified byte lattice over 0..=n.
        let mut edges_from: Vec<Vec<LatticeEdge>> = vec![Vec::new(); n];
        for start in 0..n {
            if tokens_at[start].is_empty() {
                continue;
            }
            self.collect_edges_from(start, &compact, &tokens_at, &mut edges_from[start]);
        }

        // Run Viterbi beam search across 0..=n (capped at 16 sentences so prefix
        // words and head single characters always remain reachable for
        // progressive selection and Moran Aux-Filter).
        let beam_limit = limit.min(16);
        let last_break = (0..n).rev().find(|&i| compact.breaks[i]).unwrap_or(0);
        let trailing_odd = n >= 3
            && !raw_input.ends_with('\'')
            && compact.bytes[n - 1].is_ascii_lowercase()
            && (n - last_break) % 2 == 1;

        let full_paths = if !allow_aux {
            if trailing_odd {
                self.add_shuangpin_trailing_initial_edges(
                    &compact,
                    &tokens_at,
                    &mut edges_from,
                    config,
                    0.0,
                );
            }
            self.beam_search(&edges_from, n, &compact, (prev2, prev1), beam_limit, true)
        } else {
            let mut paths =
                self.beam_search(&edges_from, n, &compact, (prev2, prev1), beam_limit, false);
            if paths.is_empty() {
                if n >= 3
                    && !raw_input.ends_with('\'')
                    && compact.bytes[n - 1].is_ascii_lowercase()
                {
                    self.add_shuangpin_trailing_initial_edges(
                        &compact,
                        &tokens_at,
                        &mut edges_from,
                        config,
                        0.0,
                    );
                }
                paths = self.beam_search(
                    &edges_from,
                    n,
                    &compact,
                    (prev2, prev1),
                    beam_limit,
                    true,
                );
            } else if trailing_odd
                && n >= 5
                && self.model.is_some()
                && paths[0].last_token_had_aux
            {
                self.add_shuangpin_trailing_initial_edges(
                    &compact,
                    &tokens_at,
                    &mut edges_from,
                    config,
                    TRAILING_INITIAL_PENALTY,
                );
                paths = self.beam_search(
                    &edges_from,
                    n,
                    &compact,
                    (prev2, prev1),
                    beam_limit,
                    true,
                );
            }
            paths
        };

        // Also check direct exact single-edge matches (for single-syllable char selection
        // or exact single-word queries so we get deep candidate lists for paging, e.g. `ni`
        // returning 30+ characters!).
        let mut results: Vec<SpCandidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        // Collect all full-span single-word edges (0..n) directly so paging through
        // homophones (`ni` -> 你/呢/尼/泥..., `nihk` -> 你好/拟好...) works deeply.
        let direct_full: Vec<&LatticeEdge> =
            edges_from[0].iter().filter(|e| e.end == n).collect();

        // Decide ordering between direct table edges and beam sentences:
        // - Single-syllable (1 char, len 2..=5) or exact forced single (`YYXXo`/`YYXX/`):
        //   direct full-span matches (re-ranked by LM for single chars) come FIRST!
        // - Exact multi-char table word matching a pure SP query (e.g. `nihk` → 你好)
        //   with no forced breaks: direct table words come FIRST (prevents homophone noise!).
        let has_direct_multi = direct_full.iter().any(|e| !e.is_single_char);
        let has_forced_single = direct_full.iter().any(|e| e.forced_single);

        if has_forced_single || (direct_full.iter().any(|e| e.is_single_char) && full_paths.iter().all(|p| p.genuine.chars().count() == 1)) {
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        } else if has_direct_multi && !allow_aux {
            // Pure SP exact table words first, then beam sentences.
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        } else {
            // In Hybrid mode, beam search already considers BOTH direct multi-char edges
            // AND single-char forced edges AND multi-word sentences in one unified score space!
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            // Append remaining direct full-span homophones so users can page through them.
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        }

        // Add prefix candidates (covering 0..prefix_end where prefix_end < n) for
        // progressive word-by-word selection (逐词选词)!
        // Prefer boundaries aligned with the winning beam sentence (`best_bounds`)
        // and reachable continuations so a clean word boundary (`nihk|nihk`) is
        // never clobbered by an accidental swallowed-aux edge (`nihkn|ihk`).
        let mut reachable = vec![false; n + 1];
        reachable[n] = true;
        for pos in (0..n).rev() {
            reachable[pos] = edges_from[pos].iter().any(|e| reachable[e.end]);
        }
        let mut best_bounds = vec![false; n + 1];
        if let Some(best) = results.first().filter(|c| c.consumed_bytes == compact.raw_len) {
            let mut acc = 0usize;
            for &tlen in &best.token_lens {
                acc += tlen;
                // Map raw cumulative offset back to compacted index if exact.
                if let Some(ci) = (1..n).find(|&i| compact.raw_bytes_for_prefix(i) == acc) {
                    best_bounds[ci] = true;
                }
            }
        }

        let mut prefix_edges: Vec<&LatticeEdge> =
            edges_from[0].iter().filter(|e| e.end < n).collect();
        prefix_edges.sort_by(|a, b| {
            best_bounds[b.end]
                .cmp(&best_bounds[a.end])
                .then_with(|| reachable[b.end].cmp(&reachable[a.end]))
                .then_with(|| b.end.cmp(&a.end))
                .then_with(|| b.prior.partial_cmp(&a.prior).unwrap_or(Ordering::Equal))
        });
        let prefix_budget = limit.saturating_sub(results.len()).max(16);
        let mut added_prefix = 0;
        for edge in prefix_edges {
            if added_prefix >= prefix_budget {
                break;
            }
            let text = edge.text.to_string();
            if !seen.insert(text.clone()) {
                continue;
            }
            let consumed = compact.raw_bytes_for_prefix(edge.end);
            let score = self.edge_score_with_context(edge, prev2, prev1);
            results.push(SpCandidate {
                genuine: text.clone(),
                text,
                comment: String::new(),
                sp_split: edge.sp_split.clone(),
                py_split: edge.py_split.clone(),
                consumed_bytes: consumed,
                strip_tail_aux: 0,
                source: CandSource::Smart,
                token_lens: edge.token_lens.clone(),
                quality: score,
                last_token_had_aux: edge.last_token_had_aux,
                is_quick_code: false,
                has_incomplete_tail: false,
            });
            added_prefix += 1;
        }

        results.truncate(limit);
        results
    }

    /// Generate all valid character-level tokens starting at `start` in `compact`.
    fn tokens_from(
        &self,
        compact: &CompactedInput,
        start: usize,
        config: Config,
        allow_aux: bool,
    ) -> Vec<Token> {
        let seg_end = compact.segment_limit(start);
        let rem = seg_end - start;
        let b = &compact.bytes;
        let mut out = Vec::new();
        if rem < 2 {
            return out;
        }
        let b0 = b[start];
        let b1 = b[start + 1];
        if !b0.is_ascii_lowercase() || !b1.is_ascii_lowercase() {
            return out;
        }

        // Special Moran radical input: `ppXX` (4 letters starting with `pp`).
        if allow_aux
            && b0 == b'p'
            && b1 == b'p'
            && rem >= 4
            && b[start + 2].is_ascii_lowercase()
            && b[start + 3].is_ascii_lowercase()
        {
            let a1 = b[start + 2];
            let a2 = b[start + 3];
            if !self.assets.shared.aux.chars_for_aux2([a1, a2]).is_empty() {
                let sp_disp = std::str::from_utf8(&b[start..start + 4])
                    .unwrap_or("")
                    .to_owned();
                out.push(Token {
                    start,
                    end: start + 4,
                    syllables: Vec::new(),
                    aux: [a1, a2],
                    aux_len: 2,
                    forced_single: true,
                    strict_single_only: true,
                    abbrev_penalty: false,
                    radical_only: true,
                    sp_display: sp_disp.clone(),
                    py_display: sp_disp,
                    raw_len: compact.raw_span(start, start + 4),
                });
            }
        }

        let Some(map) = self.map.as_ref() else {
            return Vec::new();
        };
        let syls = map
            .pair_syllables(b0, b1, config.shuangpin_flykeys, config.shuangpin_fuzzy);
        if syls.is_empty() {
            return out;
        }
        let sp2 = format!("{}{}", char::from(b0), char::from(b1));
        let py_head = syls[0].clone();

        // 1. Pure 2-key SP token (`YY`).
        out.push(Token {
            start,
            end: start + 2,
            syllables: syls.clone(),
            aux: [0, 0],
            aux_len: 0,
            forced_single: false,
            strict_single_only: false,
            abbrev_penalty: false,
            radical_only: false,
            sp_display: sp2.clone(),
            py_display: py_head.clone(),
            raw_len: compact.raw_span(start, start + 2),
        });

        if !allow_aux {
            return out;
        }

        // 2. 3-key `YYX` and 4-key `YYX/`.
        if rem >= 3 && b[start + 2].is_ascii_lowercase() {
            let a1 = b[start + 2];
            let sp3 = format!("{sp2}{}", char::from(a1));
            out.push(Token {
                start,
                end: start + 3,
                syllables: syls.clone(),
                aux: [a1, 0],
                aux_len: 1,
                forced_single: false,
                strict_single_only: false,
                abbrev_penalty: false,
                radical_only: false,
                sp_display: sp3.clone(),
                py_display: format!("{py_head}[{}]", char::from(a1)),
                raw_len: compact.raw_span(start, start + 3),
            });
            if rem >= 4 && b[start + 3] == b'/' {
                out.push(Token {
                    start,
                    end: start + 4,
                    syllables: syls.clone(),
                    aux: [a1, 0],
                    aux_len: 1,
                    forced_single: true,
                    strict_single_only: true,
                    abbrev_penalty: false,
                    radical_only: false,
                    sp_display: format!("{sp3}/"),
                    py_display: format!("{py_head}[{}]/", char::from(a1)),
                    raw_len: compact.raw_span(start, start + 4),
                });
            }

            // 3. 4-key `YYXX` and 5-key `YYXXo` / `YYXX/`.
            if rem >= 4 && b[start + 3].is_ascii_lowercase() {
                let a2 = b[start + 3];
                let sp4 = format!("{sp3}{}", char::from(a2));
                let py4 = format!("{py_head}[{}{}]", char::from(a1), char::from(a2));
                let tail_is_syllable = !map
                    .pair_syllables(a1, a2, config.shuangpin_flykeys, config.shuangpin_fuzzy)
                    .is_empty();
                out.push(Token {
                    start,
                    end: start + 4,
                    syllables: syls.clone(),
                    aux: [a1, a2],
                    aux_len: 2,
                    forced_single: false,
                    strict_single_only: false,
                    abbrev_penalty: tail_is_syllable,
                    radical_only: false,
                    sp_display: sp4.clone(),
                    py_display: py4.clone(),
                    raw_len: compact.raw_span(start, start + 4),
                });
                if rem >= 5 && (b[start + 4] == b'o' || b[start + 4] == b'/') {
                    let is_slash = b[start + 4] == b'/';
                    let sp5 = if is_slash {
                        format!("{sp4}/")
                    } else {
                        // Moran's preedit_format turns `([a-z]{4})o` into `$1°`.
                        format!("{sp4}°")
                    };
                    out.push(Token {
                        start,
                        end: start + 5,
                        syllables: syls,
                        aux: [a1, a2],
                        aux_len: 2,
                        forced_single: true,
                        strict_single_only: is_slash,
                        abbrev_penalty: false,
                        radical_only: false,
                        sp_display: sp5,
                        py_display: if is_slash { format!("{py4}/") } else { format!("{py4}°") },
                        raw_len: compact.raw_span(start, start + 5),
                    });
                }
            }
        }

        out
    }

    /// Expand single-char and multi-char dictionary edges leaving `start`.
    fn collect_edges_from(
        &self,
        start: usize,
        compact: &CompactedInput,
        tokens_at: &[Vec<Token>],
        out: &mut Vec<LatticeEdge>,
    ) {
        let mut chain: Vec<&Token> = Vec::with_capacity(MAX_CHAIN_TOKENS);
        self.expand_chain(start, compact, tokens_at, &mut chain, out);
    }

    fn expand_chain<'a>(
        &self,
        pos: usize,
        compact: &CompactedInput,
        tokens_at: &'a [Vec<Token>],
        chain: &mut Vec<&'a Token>,
        out: &mut Vec<LatticeEdge>,
    ) {
        if chain.len() >= MAX_CHAIN_TOKENS || pos >= compact.len() {
            return;
        }
        for tok in &tokens_at[pos] {
            if !chain.is_empty() && tok.strict_single_only {
                continue;
            }
            if !chain.is_empty() && tok.radical_only {
                continue;
            }
            chain.push(tok);
            self.emit_edges_for_chain(chain, out);
            if !tok.strict_single_only && !tok.radical_only && chain.len() < MAX_CHAIN_TOKENS {
                self.expand_chain(tok.end, compact, tokens_at, chain, out);
            }
            chain.pop();
        }
    }

    fn emit_edges_for_chain(&self, chain: &[&Token], out: &mut Vec<LatticeEdge>) {
        let k = chain.len();
        let end = chain[k - 1].end;
        let sp_split = chain
            .iter()
            .map(|t| t.sp_display.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let py_split = chain
            .iter()
            .map(|t| t.py_display.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let token_lens: Vec<usize> = chain.iter().map(|t| t.raw_len).collect();
        let last_token_had_aux = if self.is_quanpin() {
            chain[k - 1].aux_len == 2 && !chain[k - 1].forced_single
        } else {
            chain[k - 1].aux_len > 0 && !chain[k - 1].forced_single
        };

        // Special radical input `ppXX`: lookup directly from AuxDb.
        if k == 1 && chain[0].radical_only {
            let chars = self.assets.shared.aux.chars_for_aux2(chain[0].aux);
            for (idx, &ch) in chars.iter().take(24).enumerate() {
                let text: Arc<str> = Arc::from(ch.to_string());
                out.push(LatticeEdge {
                    end,
                    text,
                    scalars: vec![ch as u32],
                    sp_split: sp_split.clone(),
                    py_split: py_split.clone(),
                    token_lens: token_lens.clone(),
                    last_token_had_aux: false,
                    prior: FORCED_SINGLE_BONUS - 0.05 * (idx as f64),
                    is_single_char: true,
                    forced_single: true,
                    abbrev_penalty: false,
                    is_trailing_partial: false,
                    builtin_weight: 0,
                    user_boosted: false,
                    probationary_user: false,
                });
            }
            return;
        }

        // Expand syllable combinations across the chain (capped at MAX_SYL_COMBOS).
        let mut combos: Vec<Vec<&str>> = vec![Vec::with_capacity(k)];
        for tok in chain {
            let mut next = Vec::new();
            for prefix in &combos {
                for syl in &tok.syllables {
                    let mut row = prefix.clone();
                    row.push(syl.as_str());
                    next.push(row);
                    if next.len() >= MAX_SYL_COMBOS {
                        break;
                    }
                }
                if next.len() >= MAX_SYL_COMBOS {
                    break;
                }
            }
            combos = next;
        }

        let has_aux = chain.iter().any(|t| t.aux_len > 0);
        let any_forced = chain.iter().any(|t| t.forced_single);
        let any_abbrev = chain.iter().any(|t| t.abbrev_penalty);

        // Fetch deeper from lexicon when filtering by aux OR at start == 0 so
        // homophone paging & Moran Aux-Filter (fushai) see rare characters too!
        let at_head = chain[0].start == 0;
        let fetch_limit = if k == 1 {
            if has_aux {
                512
            } else if at_head {
                256
            } else {
                48
            }
        } else if has_aux {
            128
        } else if at_head && k <= 3 {
            64
        } else {
            24
        };
        let keep_limit = if k == 1 {
            if has_aux {
                32
            } else if at_head {
                200
            } else {
                20
            }
        } else if at_head && k <= 3 {
            48
        } else {
            16
        };

        let aux_db = &self.assets.shared.aux;
        let mut seen_text: HashSet<Arc<str>> = HashSet::new();
        let mut added = 0usize;

        for syl_combo in &combos {
            let key = syllables::pack_ids(syl_combo);
            if key == 0 {
                continue;
            }
            let ulex = (k >= 2)
                .then(|| self.user_lexicon.as_deref())
                .flatten()
                .filter(|u| u.has_activity());
            let user_hits = ulex.map(|u| u.words_under(key, 16)).unwrap_or_default();
            let has_user_activity = !user_hits.is_empty()
                || ulex.is_some_and(|u| u.code_fast_total(key) > 1e-6);
            let boost_scale = if self.model.is_some() {
                HYBRID_USER_BOOST_SCALE
            } else {
                1.0 / GAMMA_BASE
            };

            let hits = self.lexicon.words_under(key, fetch_limit);
            for (text, weight, ordinal) in hits {
                let chars: Vec<char> = text.chars().collect();
                if chars.len() != k {
                    continue;
                }
                // Check every token's auxiliary constraint!
                let mut ok = true;
                for (i, tok) in chain.iter().enumerate() {
                    if tok.aux_len > 0 && !aux_db.matches_prefix(chars[i], &tok.aux[..tok.aux_len])
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok || !seen_text.insert(Arc::clone(&text)) {
                    continue;
                }
                let mut prior = self.compute_edge_prior(&text, weight, ordinal, k);
                let mut user_boosted = false;
                let mut probationary_user = false;
                if has_user_activity {
                    if let Some(u) = ulex {
                        let ub = u.boost_of(key, &text);
                        prior += boost_scale * ub.boost;
                        user_boosted = ub.commits > 0;
                        probationary_user = ub.commits > 0 && ub.probationary;
                    }
                }
                if any_forced {
                    prior += FORCED_SINGLE_BONUS;
                }
                if any_abbrev {
                    prior += ABBREV_YYXX_PENALTY;
                }
                if has_aux && !any_abbrev {
                    prior += AUX_MATCH_BONUS * (chain.iter().filter(|t| t.aux_len > 0).count() as f64);
                }
                let scalars: Vec<u32> = chars.into_iter().map(|c| c as u32).collect();
                out.push(LatticeEdge {
                    end,
                    text,
                    scalars,
                    sp_split: sp_split.clone(),
                    py_split: py_split.clone(),
                    token_lens: token_lens.clone(),
                    last_token_had_aux,
                    prior,
                    is_single_char: k == 1,
                    forced_single: k == 1 && chain[0].forced_single,
                    abbrev_penalty: any_abbrev,
                    is_trailing_partial: false,
                    builtin_weight: weight,
                    user_boosted,
                    probationary_user,
                });
                added += 1;
                if added >= keep_limit {
                    break;
                }
            }

            // Inject OOV user words matching auxiliary constraints as first-class lattice edges.
            for uhit in user_hits {
                let chars: Vec<char> = uhit.text.chars().collect();
                if chars.len() != k {
                    continue;
                }
                let mut ok = true;
                for (i, tok) in chain.iter().enumerate() {
                    if tok.aux_len > 0 && !aux_db.matches_prefix(chars[i], &tok.aux[..tok.aux_len])
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok || !seen_text.insert(Arc::clone(&uhit.text)) {
                    continue;
                }
                let w0 = user_lexicon::oov_floor(k);
                let mut prior = if self.model.is_some() {
                    let lex_prior = (w0 / 1e8).max(1e-12);
                    BETA_LEX * lex_prior.ln() - GAMMA_WORD + boost_scale * uhit.boost.boost
                } else {
                    w0.ln() - 14.5 + boost_scale * uhit.boost.boost
                };
                if uhit.boost.probationary && self.model.is_some() {
                    prior += HYBRID_PROBATION_OOV_PENALTY;
                }
                if any_forced {
                    prior += FORCED_SINGLE_BONUS;
                }
                if any_abbrev {
                    prior += ABBREV_YYXX_PENALTY;
                }
                if has_aux && !any_abbrev {
                    prior += AUX_MATCH_BONUS * (chain.iter().filter(|t| t.aux_len > 0).count() as f64);
                }
                let scalars: Vec<u32> = chars.into_iter().map(|c| c as u32).collect();
                out.push(LatticeEdge {
                    end,
                    text: uhit.text,
                    scalars,
                    sp_split: sp_split.clone(),
                    py_split: py_split.clone(),
                    token_lens: token_lens.clone(),
                    last_token_had_aux,
                    prior,
                    is_single_char: false,
                    forced_single: false,
                    abbrev_penalty: any_abbrev,
                    is_trailing_partial: false,
                    builtin_weight: 0,
                    user_boosted: true,
                    probationary_user: uhit.boost.probationary,
                });
                added += 1;
                if added >= keep_limit {
                    break;
                }
            }
            if added >= keep_limit {
                break;
            }
        }
    }

    fn compute_edge_prior(&self, text: &str, weight: i64, ordinal: usize, k: usize) -> f64 {
        let w_raw = weight.max(0) as f64;
        let w_floor = if k >= 2 && self.user_lexicon.as_deref().is_some_and(UserLexicon::has_activity) {
            w_raw + user_lexicon::oov_floor(k)
        } else {
            w_raw + 1.0
        };
        let total = self.lexicon.text_weight(text).max(w_raw + 1.0);
        let emit = ((w_raw + 1.0) / total).max(1.0 / EMIT_GUARD);
        let lex_prior = (w_floor / 1e8).max(1e-12);
        let base = BETA_EMIT * emit.ln() + BETA_LEX * lex_prior.ln()
            - GAMMA_WORD
            - RANK_PENALTY * (ordinal.max(1) as f64).ln();
        if self.model.is_some() {
            base
        } else {
            // Without an n-gram model, center log-weight at -14.5 so real
            // multi-char words outrank 2-single-char splits while 2-char splits
            // still outrank unforced `YYXX` (-7.5) and yield to `YYXXo` (+6.0).
            w_floor.ln() - 14.5 - 0.1 * (ordinal as f64)
        }
    }

    #[inline]
    fn base_char_logp(&self, prev2: u32, prev1: u32, target: u32) -> f64 {
        self.model
            .as_deref()
            .map_or(0.0, |model| model.logp(prev2, prev1, target))
    }

    #[inline]
    fn char_logp(&self, prev2: u32, prev1: u32, target: u32) -> f64 {
        let Some(model) = self.model.as_deref() else {
            return 0.0;
        };
        let base = model.logp(prev2, prev1, target);
        match self.user.as_deref() {
            Some(user) => user
                .blended_logp(base, prev2, prev1, target, model.unigram(target))
                .unwrap_or(base),
            None => base,
        }
    }

    /// Optional conservative BOS-only user lexicon nudge for single characters
    /// (requires `>= 3` commits and empty left context; context-dependent chars
    /// remain governed by `NgramModel + UserNgram`).
    fn single_char_bos_boost(&self, py_syllable: &str, ch: char, prev2: u32, prev1: u32) -> f64 {
        if prev1 != CP_BOS || prev2 != CP_BOS {
            return 0.0;
        }
        let Some(ulex) = self.user_lexicon.as_deref() else {
            return 0.0;
        };
        if !ulex.has_activity() {
            return 0.0;
        }
        let Some(key) = user_lexicon::parse_key(py_syllable) else {
            return 0.0;
        };
        let mut buf = [0u8; 4];
        let text = ch.encode_utf8(&mut buf);
        let ub = ulex.boost_of(key, text);
        if ub.commits >= SINGLE_CHAR_MIN_COMMITS {
            SINGLE_CHAR_BOS_SCALE * ub.boost
        } else {
            0.0
        }
    }

    fn edge_score_with_context(&self, edge: &LatticeEdge, mut prev2: u32, mut prev1: u32) -> f64 {
        let mut s = edge.prior;
        for (idx, &cp) in edge.scalars.iter().enumerate() {
            s += if edge.user_boosted && idx > 0 {
                self.base_char_logp(prev2, prev1, cp)
            } else {
                self.char_logp(prev2, prev1, cp)
            };
            prev2 = prev1;
            prev1 = cp;
        }
        s
    }

    fn beam_search(
        &self,
        edges_from: &[Vec<LatticeEdge>],
        n: usize,
        compact: &CompactedInput,
        context: (u32, u32),
        limit: usize,
        allow_prefix_fallback: bool,
    ) -> Vec<SpCandidate> {
        let (prev2, prev1) = context;
        let mut nodes: Vec<Vec<BeamNode>> = vec![Vec::new(); n + 1];
        nodes[0].push(BeamNode { prev2, prev1, score: 0.0, start: 0, back: 0, edge: None });

        for start in 0..n {
            if nodes[start].is_empty() {
                continue;
            }
            prune_beam(&mut nodes[start]);
            if edges_from[start].is_empty() {
                continue;
            }
            let preds = nodes[start].clone();
            // Cap per-(end, is_trailing_partial) expansion from head edges so
            // keeping 200 homophones never slows beam search or starves trailing edges.
            let mut per_end_count: std::collections::HashMap<(usize, bool), usize> =
                std::collections::HashMap::new();
            let mut sorted_idx: Vec<usize> = (0..edges_from[start].len()).collect();
            if edges_from[start].len() > 32 {
                sorted_idx.sort_by(|&a, &b| {
                    edges_from[start][b]
                        .prior
                        .partial_cmp(&edges_from[start][a].prior)
                        .unwrap_or(Ordering::Equal)
                });
            }
            for &ei in &sorted_idx {
                let edge = &edges_from[start][ei];
                let cap = if edge.is_trailing_partial { 32 } else { 24 };
                let cnt = per_end_count.entry((edge.end, edge.is_trailing_partial)).or_insert(0);
                if *cnt >= cap {
                    continue;
                }
                *cnt += 1;
                for (back_idx, pred) in preds.iter().enumerate() {
                    let mut p2 = pred.prev2;
                    let mut p1 = pred.prev1;
                    let mut sc = pred.score + edge.prior;
                    for (idx, &cp) in edge.scalars.iter().enumerate() {
                        sc += if edge.user_boosted && idx > 0 {
                            self.base_char_logp(p2, p1, cp)
                        } else {
                            self.char_logp(p2, p1, cp)
                        };
                        p2 = p1;
                        p1 = cp;
                    }
                    nodes[edge.end].push(BeamNode {
                        prev2: p2,
                        prev1: p1,
                        score: sc,
                        start,
                        back: back_idx,
                        edge: Some(edge.clone()),
                    });
                }
            }
        }

        let end_pos = if !nodes[n].is_empty() {
            n
        } else if allow_prefix_fallback {
            let Some(pos) = (1..n).rev().find(|&p| !nodes[p].is_empty()) else {
                return Vec::new();
            };
            pos
        } else {
            return Vec::new();
        };
        let consumed_bytes = compact.raw_bytes_for_prefix(end_pos);

        let delta4 = self.delta4.as_deref();
        let word_lm = self.word_lm.as_deref();
        let cache = self
            .cache_lm
            .as_deref()
            .filter(|_| cache_lm::enabled())
            .map(|c| c.lock().unwrap_or_else(|e| e.into_inner()));

        // Score finalists with EOS + Delta4 + CacheLm.
        let mut finalists: Vec<(f64, i64, bool, SpCandidate)> =
            Vec::with_capacity(nodes[end_pos].len());
        for idx in 0..nodes[end_pos].len() {
            let mut edges_rev: Vec<&LatticeEdge> = Vec::new();
            let mut cur_pos = end_pos;
            let mut cur_idx = idx;
            while cur_pos > 0 {
                let node = &nodes[cur_pos][cur_idx];
                if let Some(edge) = node.edge.as_ref() {
                    edges_rev.push(edge);
                }
                cur_pos = node.start;
                cur_idx = node.back;
            }
            edges_rev.reverse();
            if edges_rev.is_empty() {
                continue;
            }
            let mut text = String::new();
            let mut sp_parts = Vec::with_capacity(edges_rev.len());
            let mut py_parts = Vec::with_capacity(edges_rev.len());
            let mut token_lens = Vec::new();
            let mut last_had_aux = false;
            for edge in &edges_rev {
                text.push_str(&edge.text);
                sp_parts.push(edge.sp_split.as_str());
                py_parts.push(edge.py_split.as_str());
                token_lens.extend_from_slice(&edge.token_lens);
                last_had_aux = edge.last_token_had_aux;
            }
            let has_incomplete_tail = edges_rev.last().is_some_and(|e| e.is_trailing_partial);
            let node = &nodes[end_pos][idx];
            let mut total_score = node.score + self.char_logp(node.prev2, node.prev1, CP_EOS);
            let is_single_user_boosted = edges_rev.len() == 1 && edges_rev[0].user_boosted;
            let is_single_probationary = edges_rev.len() == 1 && edges_rev[0].probationary_user;
            let is_single_builtin_incumbent = edges_rev.len() == 1
                && !edges_rev[0].is_single_char
                && edges_rev[0].builtin_weight >= INCUMBENT_MIN_WEIGHT;
            if let Some(d4) = delta4 {
                total_score += d4.score(&text);
            }
            if let Some(wlm) = word_lm {
                // Skip `.hwng` subword penalty for confirmed OOV user phrases.
                let confirmed_oov = edges_rev.len() == 1
                    && edges_rev[0].user_boosted
                    && edges_rev[0].builtin_weight == 0
                    && !edges_rev[0].probationary_user;
                if !confirmed_oov {
                    total_score += wlm.score(&text);
                }
            }
            if let Some(clm) = cache.as_deref() {
                // Avoid double-counting session working memory on words already
                // carrying UserLexicon fast-memory boosts.
                if !is_single_user_boosted {
                    total_score += clm.bonus(&text);
                }
            }
            let source = if edges_rev.len() == 1 {
                CandSource::Smart
            } else {
                CandSource::Sentence
            };
            finalists.push((
                total_score,
                if is_single_builtin_incumbent {
                    edges_rev[0].builtin_weight
                } else {
                    0
                },
                is_single_probationary,
                SpCandidate {
                    genuine: text.clone(),
                    text,
                    comment: String::new(),
                    sp_split: sp_parts.join(" "),
                    py_split: py_parts.join(" "),
                    consumed_bytes,
                    strip_tail_aux: 0,
                    source,
                    token_lens,
                    quality: total_score,
                    last_token_had_aux: last_had_aux,
                    is_quick_code: false,
                    has_incomplete_tail,
                },
            ));
        }

        // Probationary Incumbent Guard in beam search: a 1st-commit user word
        // must never overtake an authentic built-in direct word incumbent.
        if let Some((inc_idx, inc_score)) = finalists
            .iter()
            .enumerate()
            .filter(|(_, (_, bw, _, _))| *bw >= INCUMBENT_MIN_WEIGHT)
            .max_by_key(|(_, (_, bw, _, _))| *bw)
            .map(|(i, (sc, _, _, _))| (i, *sc))
        {
            for (idx, (sc, _, prob, cand)) in finalists.iter_mut().enumerate() {
                if idx != inc_idx && *prob && *sc >= inc_score {
                    *sc = inc_score - 1e-3;
                    cand.quality = *sc;
                }
            }
        }

        finalists.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.3.genuine.cmp(&b.3.genuine))
        });
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, _, _, cand) in finalists {
            if seen.insert(cand.genuine.clone()) {
                out.push(cand);
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    fn rank_direct_edges(
        &self,
        direct: &[&LatticeEdge],
        compact: &CompactedInput,
        context: (u32, u32),
    ) -> Vec<SpCandidate> {
        let (prev2, prev1) = context;
        let top_builtin_idx = direct
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.is_single_char && e.builtin_weight >= INCUMBENT_MIN_WEIGHT)
            .max_by_key(|(_, e)| e.builtin_weight)
            .map(|(i, _)| i);

        let mut scored: Vec<(usize, f64, bool, SpCandidate)> = direct
            .iter()
            .enumerate()
            .map(|(idx, edge)| {
                let s = if edge.is_single_char && self.model.is_some() && !edge.abbrev_penalty {
                    let ch = edge.text.chars().next().unwrap_or('\0');
                    self.char_logp(prev2, prev1, edge.scalars[0])
                        + self.single_char_bos_boost(&edge.py_split, ch, prev2, prev1)
                        + if edge.forced_single { FORCED_SINGLE_BONUS } else { 0.0 }
                } else {
                    self.edge_score_with_context(edge, prev2, prev1)
                };
                let text = edge.text.to_string();
                (
                    idx,
                    s,
                    edge.probationary_user,
                    SpCandidate {
                        genuine: text.clone(),
                        text,
                        comment: String::new(),
                        sp_split: edge.sp_split.clone(),
                        py_split: edge.py_split.clone(),
                        consumed_bytes: compact.raw_len,
                        strip_tail_aux: 0,
                        source: CandSource::Smart,
                        token_lens: edge.token_lens.clone(),
                        quality: s,
                        last_token_had_aux: edge.last_token_had_aux,
                        is_quick_code: false,
                        has_incomplete_tail: edge.is_trailing_partial,
                    },
                )
            })
            .collect();

        if let Some(inc_idx) = top_builtin_idx {
            let inc_score = scored[inc_idx].1;
            for (idx, sc, prob, cand) in &mut scored {
                if *idx != inc_idx && *prob && *sc >= inc_score {
                    *sc = inc_score - 1e-3;
                    cand.quality = *sc;
                }
            }
        }

        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.3.genuine.cmp(&b.3.genuine))
        });
        scored.into_iter().map(|(_, _, _, c)| c).collect()
    }

    /// Candidates for a single typed letter (initial prefix).
    fn single_letter_candidates(
        &self,
        byte: u8,
        raw_input: &str,
        context: &str,
        limit: usize,
    ) -> Vec<SpCandidate> {
        let query = self
            .map
            .as_ref()
            .and_then(|m| m.initial_of(byte))
            .map_or_else(|| char::from(byte).to_string(), str::to_owned);
        let hits = self.lexicon.lookup(&query, limit);
        let (prev2, prev1) = context_tail(context);
        let mut out: Vec<SpCandidate> = hits
            .into_iter()
            .map(|hit| {
                let q = if hit.text.chars().count() == 1 {
                    let cp = hit.text.chars().next().unwrap() as u32;
                    if self.model.is_some() {
                        self.char_logp(prev2, prev1, cp)
                    } else {
                        (hit.weight.max(0) as f64 + 1.0).ln()
                    }
                } else {
                    (hit.weight.max(0) as f64 + 1.0).ln()
                };
                SpCandidate {
                    genuine: hit.text.clone(),
                    text: hit.text,
                    comment: String::new(),
                    sp_split: raw_input.to_owned(),
                    py_split: query.clone(),
                    consumed_bytes: raw_input.len(),
                    strip_tail_aux: 0,
                    source: CandSource::Smart,
                    token_lens: vec![1],
                    quality: q,
                    last_token_had_aux: false,
                    is_quick_code: false,
                    has_incomplete_tail: false,
                }
            })
            .collect();
        // Re-rank single characters using LM while keeping multi-char entries in place.
        if self.model.is_some() {
            let mut single_slots = Vec::new();
            let mut singles = Vec::new();
            for (idx, c) in out.iter().enumerate() {
                if c.genuine.chars().count() == 1 {
                    single_slots.push(idx);
                    singles.push(c.clone());
                }
            }
            if singles.len() >= 2 {
                singles.sort_by(|a, b| {
                    b.quality.partial_cmp(&a.quality).unwrap_or(Ordering::Equal)
                });
                for (slot, cand) in single_slots.into_iter().zip(singles) {
                    out[slot] = cand;
                }
            }
        }
        out
    }

    /// Populate 1-char and 2..=3-char lattice edges ending at an unfinished
    /// trailing Shuangpin initial (`gkdeaidephdeubd` → `高的矮的胖的瘦的`).
    fn add_shuangpin_trailing_initial_edges(
        &self,
        compact: &CompactedInput,
        tokens_at: &[Vec<Token>],
        edges_from: &mut [Vec<LatticeEdge>],
        config: Config,
        penalty: f64,
    ) {
        let Some(map) = self.map.as_ref() else {
            return;
        };
        let n = compact.len();
        if n < 3 {
            return;
        }
        let tail_start = n - 1;
        let tail_byte = compact.bytes[tail_start];
        let tail_syls =
            map.syllables_starting_with(tail_byte, config.shuangpin_flykeys, config.shuangpin_fuzzy);
        let mut tail_ids: Vec<u32> = tail_syls
            .iter()
            .filter_map(|s| syllables::syllable_id(s))
            .collect();
        tail_ids.sort_unstable();
        tail_ids.dedup();
        if tail_ids.is_empty() {
            return;
        }
        let sp_tail = char::from(tail_byte).to_string();
        let py_tail = map
            .initial_of(tail_byte)
            .map_or_else(|| sp_tail.clone(), str::to_owned);
        let tail_raw_len = compact.raw_span(tail_start, n);
        let filter_charset =
            !config.shuangpin_extended_charset && !self.assets.shared.charset.is_empty();
        self.emit_trailing_prefix_edges_at(
            tokens_at,
            tail_start,
            n,
            &tail_ids,
            &sp_tail,
            &py_tail,
            tail_raw_len,
            penalty,
            filter_charset,
            edges_from,
        );
    }

    /// Populate 1-char and 2..=3-char lattice edges ending at an unfinished
    /// trailing Quanpin syllable prefix (used by Quanpin lattice and model-less fallback).
    fn add_quanpin_trailing_prefix_edges(
        &self,
        compact: &CompactedInput,
        tokens_at: &[Vec<Token>],
        edges_from: &mut [Vec<LatticeEdge>],
        config: Config,
    ) {
        let n = compact.len();
        if n < 2 {
            return;
        }
        let last_break = (0..n).rev().find(|&i| compact.breaks[i]).unwrap_or(0);
        let max_tail = syllables::MAX_SYLLABLE_LEN.min(n - last_break + 1);
        for tail_len in 1..max_tail {
            let tail_start = n - tail_len;
            if tail_start < last_break {
                continue;
            }
            if !compact.bytes[tail_start..n]
                .iter()
                .all(|b| b.is_ascii_lowercase())
            {
                continue;
            }
            if syllables::is_syllable(&compact.bytes, tail_start, tail_len)
                || !syllables::is_prefix(&compact.bytes, tail_start, tail_len)
            {
                continue;
            }
            let tail_str = std::str::from_utf8(&compact.bytes[tail_start..n]).unwrap_or("");
            let mut tail_ids: Vec<u32> = Vec::new();
            for prefix in fuzzy_tail_prefixes(tail_str, config.shuangpin_fuzzy) {
                tail_ids.extend_from_slice(crate::pinyin::lexicon::syllable_ids_with_prefix(&prefix));
            }
            tail_ids.sort_unstable();
            tail_ids.dedup();
            if tail_ids.is_empty() {
                continue;
            }
            let tail_raw_len = compact.raw_span(tail_start, n);
            self.emit_trailing_prefix_edges_at(
                tokens_at,
                tail_start,
                n,
                &tail_ids,
                tail_str,
                tail_str,
                tail_raw_len,
                0.0,
                false,
                edges_from,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_trailing_prefix_edges_at(
        &self,
        tokens_at: &[Vec<Token>],
        tail_start: usize,
        tail_end: usize,
        tail_ids: &[u32],
        sp_tail: &str,
        py_tail: &str,
        tail_raw_len: usize,
        penalty: f64,
        filter_charset: bool,
        edges_from: &mut [Vec<LatticeEdge>],
    ) {
        let charset = &self.assets.shared.charset;
        let single_hits = self.lexicon.words_with_tail_ids(&[], tail_ids, 8, 48);
        for (text, weight, ordinal) in single_hits {
            let mut chs = text.chars();
            let (Some(ch), None) = (chs.next(), chs.next()) else {
                continue;
            };
            if filter_charset && !charset.is_common(ch) {
                continue;
            }
            let prior = self.compute_edge_prior(&text, weight, ordinal, 1) + penalty;
            edges_from[tail_start].push(LatticeEdge {
                end: tail_end,
                text,
                scalars: vec![ch as u32],
                sp_split: sp_tail.to_owned(),
                py_split: py_tail.to_owned(),
                token_lens: vec![tail_raw_len],
                last_token_had_aux: false,
                prior,
                is_single_char: true,
                forced_single: false,
                abbrev_penalty: false,
                is_trailing_partial: true,
                builtin_weight: weight,
                user_boosted: false,
                probationary_user: false,
            });
        }

        // Emit 2-char and 3-char word edges from 1- and 2-token chains ending at `tail_start`.
        let min_s2 = tail_start.saturating_sub(10);
        for s2 in min_s2..tail_start {
            for tok2 in &tokens_at[s2] {
                if tok2.end != tail_start || tok2.strict_single_only || tok2.radical_only {
                    continue;
                }
                self.emit_trailing_word_chain(
                    &[tok2],
                    tail_end,
                    tail_ids,
                    sp_tail,
                    py_tail,
                    tail_raw_len,
                    penalty,
                    edges_from,
                );
                let min_s1 = s2.saturating_sub(10);
                for s1 in min_s1..s2 {
                    for tok1 in &tokens_at[s1] {
                        if tok1.end != s2 || tok1.strict_single_only || tok1.radical_only {
                            continue;
                        }
                        self.emit_trailing_word_chain(
                            &[tok1, tok2],
                            tail_end,
                            tail_ids,
                            sp_tail,
                            py_tail,
                            tail_raw_len,
                            penalty,
                            edges_from,
                        );
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_trailing_word_chain(
        &self,
        chain: &[&Token],
        tail_end: usize,
        tail_ids: &[u32],
        sp_tail: &str,
        py_tail: &str,
        tail_raw_len: usize,
        penalty: f64,
        edges_from: &mut [Vec<LatticeEdge>],
    ) {
        let k = chain.len() + 1;
        let start = chain[0].start;
        let mut combos: Vec<Vec<&str>> = vec![Vec::with_capacity(chain.len())];
        for tok in chain {
            let mut next = Vec::new();
            for prefix in &combos {
                for syl in &tok.syllables {
                    let mut row = prefix.clone();
                    row.push(syl.as_str());
                    next.push(row);
                    if next.len() >= MAX_SYL_COMBOS {
                        break;
                    }
                }
                if next.len() >= MAX_SYL_COMBOS {
                    break;
                }
            }
            combos = next;
        }

        let sp_prefix = chain
            .iter()
            .map(|t| t.sp_display.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let py_prefix = chain
            .iter()
            .map(|t| t.py_display.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let sp_split = format!("{sp_prefix} {sp_tail}");
        let py_split = format!("{py_prefix} {py_tail}");
        let mut token_lens: Vec<usize> = chain.iter().map(|t| t.raw_len).collect();
        token_lens.push(tail_raw_len);

        let has_aux = chain.iter().any(|t| t.aux_len > 0);
        let any_abbrev = chain.iter().any(|t| t.abbrev_penalty);
        let aux_count = chain.iter().filter(|t| t.aux_len > 0).count() as f64;
        let aux_db = &self.assets.shared.aux;
        let mut seen_text: HashSet<Arc<str>> = HashSet::new();

        for combo in &combos {
            let mut prefix_ids = Vec::with_capacity(combo.len());
            let mut valid = true;
            for &syl in combo {
                if let Some(id) = syllables::syllable_id(syl) {
                    prefix_ids.push(id);
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                continue;
            }
            let hits = self.lexicon.words_with_tail_ids(&prefix_ids, tail_ids, 4, 16);
            for (text, weight, ordinal) in hits {
                let chars: Vec<char> = text.chars().collect();
                if chars.len() != k {
                    continue;
                }
                let mut ok = true;
                for (i, tok) in chain.iter().enumerate() {
                    if tok.aux_len > 0 && !aux_db.matches_prefix(chars[i], &tok.aux[..tok.aux_len])
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok || !seen_text.insert(Arc::clone(&text)) {
                    continue;
                }
                let mut prior = self.compute_edge_prior(&text, weight, ordinal, k) + penalty;
                if any_abbrev {
                    prior += ABBREV_YYXX_PENALTY;
                }
                if has_aux && !any_abbrev {
                    prior += AUX_MATCH_BONUS * aux_count;
                }
                let scalars: Vec<u32> = chars.into_iter().map(|c| c as u32).collect();
                edges_from[start].push(LatticeEdge {
                    end: tail_end,
                    text,
                    scalars,
                    sp_split: sp_split.clone(),
                    py_split: py_split.clone(),
                    token_lens: token_lens.clone(),
                    last_token_had_aux: false,
                    prior,
                    is_single_char: false,
                    forced_single: false,
                    abbrev_penalty: any_abbrev,
                    is_trailing_partial: true,
                    builtin_weight: weight,
                    user_boosted: false,
                    probationary_user: false,
                });
            }
        }
    }

    /// Moran Hybrid word-level aux filter (`enable_word_filter`): on 5-key or 7-key
    /// input, treat `input[..len-1]` as 2-char or 3-char pure SP word and filter by
    /// matching `input[len-1]` against ANY character's first aux letter.
    fn word_filter_candidates(
        &self,
        raw_input: &str,
        context: &str,
        config: Config,
        limit: usize,
    ) -> Vec<SpCandidate> {
        let len = raw_input.len();
        let target_chars = (len - 1) / 2;
        let base = &raw_input[..len - 1];
        let aux1 = raw_input.as_bytes()[len - 1];
        let base_cands = self.decode_smart(base, context, config, 96, false);
        let aux_db = &self.assets.shared.aux;
        let mut out = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for mut cand in base_cands {
            if cand.consumed_bytes != base.len() {
                continue;
            }
            let chs: Vec<char> = cand.genuine.chars().collect();
            if chs.len() != target_chars {
                continue;
            }
            if !chs.iter().any(|&ch| aux_db.matches_aux1(ch, aux1)) {
                continue;
            }
            if !seen.insert(cand.genuine.clone()) {
                continue;
            }
            let hint: String = chs
                .iter()
                .filter_map(|&ch| aux_db.primary_aux(ch).map(|a| char::from(a[0])))
                .collect();
            cand.consumed_bytes = len;
            cand.sp_split = raw_input.to_owned();
            cand.source = CandSource::WordFilter;
            cand.comment = hint;
            cand.has_incomplete_tail = false;
            out.push(cand);
            if out.len() >= limit {
                return out;
            }
        }

        // Also scan lexicon directly up to 128 entries so rarer 2/3-char words
        // (beyond beam/edge cap) are still surfaced by word_filter.
        let Some(map) = self.map.as_ref() else {
            return out;
        };
        let mut syl_groups: Vec<Vec<String>> = Vec::with_capacity(target_chars);
        let bytes = base.as_bytes();
        for i in 0..target_chars {
            let syls = map.pair_syllables(
                bytes[i * 2],
                bytes[i * 2 + 1],
                config.shuangpin_flykeys,
                config.shuangpin_fuzzy,
            );
            if syls.is_empty() {
                return out;
            }
            syl_groups.push(syls);
        }
        let mut combos: Vec<Vec<&str>> = vec![Vec::with_capacity(target_chars)];
        for group in &syl_groups {
            let mut next = Vec::new();
            for prefix in &combos {
                for s in group {
                    let mut row = prefix.clone();
                    row.push(s.as_str());
                    next.push(row);
                    if next.len() >= MAX_SYL_COMBOS {
                        break;
                    }
                }
                if next.len() >= MAX_SYL_COMBOS {
                    break;
                }
            }
            combos = next;
        }
        let py_split = syl_groups
            .iter()
            .filter_map(|g| g.first().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        for combo in &combos {
            let key = syllables::pack_ids(combo);
            if key == 0 {
                continue;
            }
            for (text, weight, _) in self.lexicon.words_under(key, 128) {
                let chs: Vec<char> = text.chars().collect();
                if chs.len() != target_chars {
                    continue;
                }
                if !chs.iter().any(|&ch| aux_db.matches_aux1(ch, aux1)) {
                    continue;
                }
                let text_s = text.to_string();
                if !seen.insert(text_s.clone()) {
                    continue;
                }
                let hint: String = chs
                    .iter()
                    .filter_map(|&ch| aux_db.primary_aux(ch).map(|a| char::from(a[0])))
                    .collect();
                out.push(SpCandidate {
                    genuine: text_s.clone(),
                    text: text_s,
                    comment: hint,
                    sp_split: raw_input.to_owned(),
                    py_split: py_split.clone(),
                    consumed_bytes: len,
                    strip_tail_aux: 0,
                    source: CandSource::WordFilter,
                    token_lens: vec![len],
                    quality: (weight.max(0) as f64 + 1.0).ln(),
                    last_token_had_aux: true,
                    is_quick_code: false,
                    has_incomplete_tail: false,
                });
                if out.len() >= limit {
                    return out;
                }
            }
        }
        out
    }

    /// Moran single-character 出简让全 (IJRQ): defer full-code single chars that
    /// already have a shorter quick code (`len < 4`) prefixing `raw_input`.
    /// Deferral reorders strictly within the leading single-character block so a
    /// forced single-char code (`jwlko`) never gets buried behind multi-char words.
    fn apply_single_char_ijrq(
        &self,
        smart: Vec<SpCandidate>,
        raw_input: &str,
        defer_slots: usize,
        show_hint: bool,
    ) -> Vec<SpCandidate> {
        let mut immediate_singles = Vec::new();
        let mut deferred_singles = Vec::new();
        let mut rest = Vec::new();
        let mut in_single_block = true;

        for mut cand in smart {
            let char_len = cand.genuine.chars().count();
            if in_single_block && char_len > 1 {
                in_single_block = false;
            }
            if !in_single_block {
                rest.push(cand);
                continue;
            }
            let mut should_defer = false;
            if char_len == 1 {
                for code in self.assets.fixed.codes_for(&cand.genuine) {
                    if code.len() < 4 && raw_input.starts_with(code.as_str()) {
                        should_defer = true;
                        if show_hint && cand.comment.is_empty() {
                            cand.comment = code.clone();
                        }
                        break;
                    }
                }
            }
            if should_defer {
                deferred_singles.push(cand);
            } else {
                immediate_singles.push(cand);
            }
        }
        if deferred_singles.is_empty() {
            immediate_singles.extend(rest);
            return immediate_singles;
        }
        let split_at = defer_slots.min(immediate_singles.len());
        let tail_singles = immediate_singles.split_off(split_at);
        immediate_singles.extend(deferred_singles);
        immediate_singles.extend(tail_singles);
        immediate_singles.extend(rest);
        immediate_singles
    }

    /// Moran Reorder Fusion + 4-key secondary injection.
    fn fuse_and_inject(
        &self,
        fixed_head: Vec<SpCandidate>,
        word_filter: Vec<SpCandidate>,
        smart: Vec<SpCandidate>,
        injected_secondary: Vec<SpCandidate>,
        limit: usize,
    ) -> Vec<SpCandidate> {
        let mut out: Vec<SpCandidate> = Vec::with_capacity(limit);
        let mut seen: HashSet<String> = HashSet::new();

        // Build lookup from smart candidates so fixed entries that also exist in
        // smart inherit the smart candidate's split/metadata (Reorder Fusion).
        let smart_by_text: std::collections::HashMap<&str, &SpCandidate> = smart
            .iter()
            .filter(|c| c.consumed_bytes > 0)
            .map(|c| (c.genuine.as_str(), c))
            .collect();

        let push_with_inject = |cand: SpCandidate,
                                    out: &mut Vec<SpCandidate>,
                                    seen: &mut HashSet<String>,
                                    injected: &mut Option<Vec<SpCandidate>>| {
            if !seen.insert(cand.genuine.clone()) {
                return;
            }
            out.push(cand);
            if out.len() == 1 {
                if let Some(sec) = injected.take() {
                    for s in sec {
                        if seen.insert(s.genuine.clone()) {
                            out.push(s);
                        }
                    }
                }
            }
        };

        let mut pending_inject = if fixed_head.is_empty() && !injected_secondary.is_empty() {
            Some(injected_secondary)
        } else {
            None
        };

        for mut fcand in fixed_head {
            if let Some(scand) = smart_by_text.get(fcand.genuine.as_str()) {
                if scand.consumed_bytes == fcand.consumed_bytes {
                    fcand.sp_split = scand.sp_split.clone();
                    fcand.py_split = scand.py_split.clone();
                    fcand.token_lens = scand.token_lens.clone();
                }
            }
            push_with_inject(fcand, &mut out, &mut seen, &mut pending_inject);
        }

        for wf in word_filter {
            push_with_inject(wf, &mut out, &mut seen, &mut pending_inject);
        }

        for scand in smart {
            push_with_inject(scand, &mut out, &mut seen, &mut pending_inject);
        }

        // If nothing emitted before, still flush any remaining injected entries.
        if let Some(sec) = pending_inject.take() {
            for s in sec {
                if seen.insert(s.genuine.clone()) {
                    out.push(s);
                }
            }
        }

        out
    }

    fn fixed_candidate(&self, entry: &super::assets::FixedEntry, raw_input: &str) -> SpCandidate {
        let py_split = self
            .map
            .as_ref()
            .and_then(|m| m.display(raw_input))
            .unwrap_or_else(|| raw_input.to_owned());
        SpCandidate {
            genuine: entry.text.clone(),
            text: entry.text.clone(),
            comment: QUICK_CODE_INDICATOR.to_owned(),
            sp_split: raw_input.to_owned(),
            py_split,
            consumed_bytes: raw_input.len(),
            strip_tail_aux: 0,
            source: CandSource::Fixed,
            token_lens: vec![raw_input.len()],
            quality: 100.0,
            last_token_had_aux: false,
            is_quick_code: true,
            has_incomplete_tail: false,
        }
    }

    // -----------------------------------------------------------------------
    // Quanpin (全拼) Moran decoding: fast pure path + unified `` ` `` lattice
    // -----------------------------------------------------------------------

    fn decode_smart_quanpin(
        &self,
        raw_input: &str,
        context: &str,
        config: Config,
        limit: usize,
        allow_aux: bool,
    ) -> Vec<SpCandidate> {
        if raw_input.is_empty() || limit == 0 {
            return Vec::new();
        }
        // Fast pure-Quanpin path: zero lattice overhead when there is no
        // backtick aux, no `'` delimiter, and no fuzzy pinyin enabled.
        if !raw_input.contains('`')
            && !raw_input.contains('\'')
            && !config.shuangpin_fuzzy.any()
            && raw_input.bytes().all(|b| b.is_ascii_lowercase())
        {
            return self.decode_pure_quanpin_fast(raw_input, context, limit);
        }

        let compact = CompactedInput::from_raw(raw_input);
        let n = compact.len();
        if n == 0 {
            return Vec::new();
        }
        if n == 1 && !raw_input.contains('`') {
            return self.single_letter_candidates(compact.bytes[0], raw_input, context, limit);
        }

        let tokens_at: Vec<Vec<Token>> = (0..n)
            .map(|start| self.tokens_from_quanpin(&compact, start, config, allow_aux))
            .collect();
        let (prev2, prev1) = context_tail(context);

        let mut edges_from: Vec<Vec<LatticeEdge>> = vec![Vec::new(); n];
        for start in 0..n {
            if tokens_at[start].is_empty() {
                continue;
            }
            self.collect_edges_from(start, &compact, &tokens_at, &mut edges_from[start]);
        }

        let beam_limit = limit.min(16);
        let mut full_paths =
            self.beam_search(&edges_from, n, &compact, (prev2, prev1), beam_limit, false);
        if full_paths.is_empty() && n >= 2 {
            self.add_quanpin_trailing_prefix_edges(&compact, &tokens_at, &mut edges_from, config);
            full_paths =
                self.beam_search(&edges_from, n, &compact, (prev2, prev1), beam_limit, true);
        }

        let mut results: Vec<SpCandidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        let direct_full: Vec<&LatticeEdge> =
            edges_from[0].iter().filter(|e| e.end == n).collect();
        let has_direct_multi = direct_full.iter().any(|e| !e.is_single_char);
        let has_forced_single = direct_full.iter().any(|e| e.forced_single);
        let is_single_syl_aux = allow_aux
            && !raw_input.contains('\'')
            && raw_input
                .split_once('`')
                .is_some_and(|(syl, aux)| !aux.contains('`') && syllables::is_syllable_text(syl));

        if has_forced_single
            || (direct_full.iter().any(|e| e.is_single_char)
                && (is_single_syl_aux || full_paths.iter().all(|p| p.genuine.chars().count() == 1)))
        {
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        } else if has_direct_multi && !allow_aux {
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        } else {
            for c in full_paths {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
            let mut ranked = self.rank_direct_edges(&direct_full, &compact, (prev2, prev1));
            for c in ranked.drain(..) {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                }
            }
        }

        // Prefix edges covering 0..prefix_end (< n) for progressive confirmation.
        let mut reachable = vec![false; n + 1];
        reachable[n] = true;
        for pos in (0..n).rev() {
            reachable[pos] = edges_from[pos].iter().any(|e| reachable[e.end]);
        }
        let mut best_bounds = vec![false; n + 1];
        if let Some(best) = results.first().filter(|c| c.consumed_bytes == compact.raw_len) {
            let mut acc = 0usize;
            for &tlen in &best.token_lens {
                acc += tlen;
                if let Some(ci) = (1..n).find(|&i| compact.raw_bytes_for_prefix(i) == acc) {
                    best_bounds[ci] = true;
                }
            }
        }

        let mut prefix_edges: Vec<&LatticeEdge> =
            edges_from[0].iter().filter(|e| e.end < n).collect();
        prefix_edges.sort_by(|a, b| {
            best_bounds[b.end]
                .cmp(&best_bounds[a.end])
                .then_with(|| reachable[b.end].cmp(&reachable[a.end]))
                .then_with(|| b.end.cmp(&a.end))
                .then_with(|| b.prior.partial_cmp(&a.prior).unwrap_or(Ordering::Equal))
        });
        let prefix_budget = limit.saturating_sub(results.len()).max(16);
        let mut added_prefix = 0;
        for edge in prefix_edges {
            if added_prefix >= prefix_budget {
                break;
            }
            let text = edge.text.to_string();
            if !seen.insert(text.clone()) {
                continue;
            }
            let consumed = compact.raw_bytes_for_prefix(edge.end);
            let score = self.edge_score_with_context(edge, prev2, prev1);
            results.push(SpCandidate {
                genuine: text.clone(),
                text,
                comment: String::new(),
                sp_split: edge.sp_split.clone(),
                py_split: edge.py_split.clone(),
                consumed_bytes: consumed,
                strip_tail_aux: 0,
                source: CandSource::Smart,
                token_lens: edge.token_lens.clone(),
                quality: score,
                last_token_had_aux: edge.last_token_had_aux,
                is_quick_code: false,
                has_incomplete_tail: false,
            });
            added_prefix += 1;
        }

        // Pure-letter fuzzy / partial / 简拼 fallback (e.g. `zh`, `zho`, `kf`, `nih`).
        if !raw_input.contains('`')
            && !raw_input.contains('\'')
            && raw_input.bytes().all(|b| b.is_ascii_lowercase())
            && results.len() < limit
        {
            let mut extra = self.lookup_quanpin_lexicon_cands(
                raw_input,
                (prev2, prev1),
                limit,
            );
            self.rerank_quanpin_singles(&mut extra, (prev2, prev1));
            for c in extra {
                if seen.insert(c.genuine.clone()) {
                    results.push(c);
                    if results.len() >= limit {
                        break;
                    }
                }
            }
        }

        results.truncate(limit);
        results
    }

    fn rerank_pinyin_paths(
        &self,
        paths: &mut Vec<decoder::PinyinCandidate>,
        context: &str,
        want: usize,
    ) {
        let word_lm = self.word_lm.as_deref();
        let (rr_beta, rr_pen) = word_lm.map_or((0.0, 0.0), WordNgramModel::pinyin_rerank_weights);
        let cache = self.cache_lm.as_deref().filter(|_| cache_lm::enabled());
        if self.delta4.is_some() || word_lm.is_some() || cache.is_some() {
            let delta4 = self.delta4.as_deref();
            let cache_guard = cache.map(|c| c.lock().unwrap_or_else(|e| e.into_inner()));
            for path in paths.iter_mut() {
                if let Some(d4) = delta4 {
                    path.score += d4.score(&path.text);
                }
                if let Some(wlm) = word_lm {
                    path.score += wlm.score_with_weights(&path.text, context, rr_beta, rr_pen);
                }
                if let Some(clm) = cache_guard.as_deref() {
                    path.score += clm.bonus(&path.text);
                }
            }
            paths.sort_by(|left, right| {
                right
                    .score
                    .partial_cmp(&left.score)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| left.text.cmp(&right.text))
            });
            paths.truncate(want);
        }
    }

    fn decode_pure_quanpin_fast(
        &self,
        raw_input: &str,
        context: &str,
        limit: usize,
    ) -> Vec<SpCandidate> {
        const SENTENCE_HEAD: usize = 10;
        const RERANK_POOL: usize = 24;

        let (prev2, prev1) = context_tail(context);
        let mut results: Vec<SpCandidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        // Lookup table words upfront and merge with Hime-BMR dynamic user lexicon.
        let raw_lex_hits = self.lexicon.lookup(raw_input, limit.max(96));
        let lex_hits = match self.user_lexicon.as_deref() {
            Some(ulex) => ulex.merge_and_rank_matches(
                raw_lex_hits,
                raw_input,
                self.model.as_deref(),
                self.user.as_deref(),
                (prev2, prev1),
                limit.max(96),
            ),
            None => raw_lex_hits,
        };
        let has_exact_full_lex = lex_hits
            .iter()
            .any(|h| h.coverage == raw_input.len() && h.syllable_gap == 0);
        let mut lex_cands =
            self.map_quanpin_lexicon_hits(lex_hits, raw_input.len(), (prev2, prev1));
        self.rerank_quanpin_singles(&mut lex_cands, (prev2, prev1));

        let min_syls = syllables::min_query_syllables(raw_input);

        // 1. Whole-sentence decoding (matching `PinyinTranslator::sentences`), plus
        //    unfinished-trailing-syllable decoding when no exact lexicon word exists.
        if let Some(model) = self.model.as_deref() {
            let word_lm = self.word_lm.as_deref();
            let want = SENTENCE_HEAD.min(limit);
            let (beam_beta, beam_pen) =
                word_lm.map_or((0.0, 0.0), WordNgramModel::pinyin_beam_weights);
            let pool_limit = if self.delta4.is_some() || word_lm.is_some() {
                RERANK_POOL.max(want)
            } else {
                want
            };

            if !self.lexicon.spells_in_full_pinyin(raw_input) {
                if let Some(syl_count) = min_syls {
                    if syl_count >= 2 {
                        let mut paths = decoder::decode_with_user_lexicon(
                            model,
                            &self.lexicon,
                            self.user.as_deref(),
                            self.user_lexicon.as_deref(),
                            word_lm,
                            beam_beta,
                            beam_pen,
                            raw_input,
                            context,
                            pool_limit,
                            decoder::DecodeTuning::default(),
                        );
                        self.rerank_pinyin_paths(&mut paths, context, want);
                        for path in paths {
                            if seen.insert(path.text.clone()) {
                                let token_lens =
                                    token_lens_from_split(&path.segmented, raw_input.len());
                                let source = if path.word_count <= 1 {
                                    CandSource::Smart
                                } else {
                                    CandSource::Sentence
                                };
                                results.push(SpCandidate {
                                    genuine: path.text.clone(),
                                    text: path.text,
                                    comment: String::new(),
                                    sp_split: path.segmented.clone(),
                                    py_split: path.segmented,
                                    consumed_bytes: raw_input.len(),
                                    strip_tail_aux: 0,
                                    source,
                                    token_lens,
                                    quality: path.score,
                                    last_token_had_aux: false,
                                    is_quick_code: false,
                                    has_incomplete_tail: false,
                                });
                            }
                        }
                    }
                } else if raw_input.len() >= 2 && !has_exact_full_lex {
                    let (mut paths, covered_bytes) = decoder::decode_partial_with_user_lexicon(
                        model,
                        &self.lexicon,
                        self.user.as_deref(),
                        self.user_lexicon.as_deref(),
                        word_lm,
                        beam_beta,
                        beam_pen,
                        raw_input,
                        context,
                        pool_limit,
                        decoder::DecodeTuning::default(),
                    );
                    self.rerank_pinyin_paths(&mut paths, context, want);
                    for path in paths {
                        if !(path.syllable_count >= 2
                            || (covered_bytes >= 2 && path.text.chars().count() >= 2))
                        {
                            continue;
                        }
                        if seen.insert(path.text.clone()) {
                            let token_lens =
                                token_lens_from_split(&path.segmented, covered_bytes);
                            let source = if path.word_count <= 1 {
                                CandSource::Smart
                            } else {
                                CandSource::Sentence
                            };
                            results.push(SpCandidate {
                                genuine: path.text.clone(),
                                text: path.text,
                                comment: String::new(),
                                sp_split: path.segmented.clone(),
                                py_split: path.segmented,
                                consumed_bytes: covered_bytes,
                                strip_tail_aux: 0,
                                source,
                                token_lens,
                                quality: path.score,
                                last_token_had_aux: false,
                                is_quick_code: false,
                                has_incomplete_tail: covered_bytes == raw_input.len(),
                            });
                        }
                    }
                }
            }
        }

        // Determine canonical full-syllable segmentation for deep head prefixes.
        let head_syls: Vec<String> = results
            .first()
            .filter(|c| c.consumed_bytes == raw_input.len())
            .and_then(|c| {
                let parts: Vec<String> = c
                    .py_split
                    .split(' ')
                    .filter(|s| !s.is_empty())
                    .take_while(|s| syllables::is_syllable_text(s))
                    .map(|s| syllables::canonical(s).to_owned())
                    .collect();
                (parts.len() >= 2).then_some(parts)
            })
            .or_else(|| {
                syllables::segmentations(raw_input, 1).into_iter().find_map(|form| {
                    (form.len() >= 2 && form.iter().all(|p| p.complete)).then(|| {
                        form.into_iter().map(|p| p.canonical).collect::<Vec<_>>()
                    })
                })
            })
            .unwrap_or_default();

        let mut full_hits = Vec::new();
        let mut partial_hits = Vec::new();
        for c in lex_cands {
            if c.consumed_bytes == raw_input.len() {
                full_hits.push(c);
            } else {
                partial_hits.push(c);
            }
        }

        // Model-less whole-sentence fallback (e.g., unit-test sessions without
        // an `.hng` model) when no single table word covers the full query.
        if self.model.is_none()
            && results.is_empty()
            && full_hits.is_empty()
            && !self.lexicon.spells_in_full_pinyin(raw_input)
            && (head_syls.len() >= 2 || (min_syls.is_none() && raw_input.len() >= 2))
        {
            let compact = CompactedInput::from_raw(raw_input);
            let n = compact.len();
            if n > 0 {
                let qp_cfg = Config {
                    code_type: crate::config::CodeType::Quanpin,
                    ..Config::default()
                };
                let tokens_at: Vec<Vec<Token>> = (0..n)
                    .map(|start| self.tokens_from_quanpin(&compact, start, qp_cfg, false))
                    .collect();
                let mut edges_from: Vec<Vec<LatticeEdge>> = vec![Vec::new(); n];
                for start in 0..n {
                    if !tokens_at[start].is_empty() {
                        self.collect_edges_from(
                            start,
                            &compact,
                            &tokens_at,
                            &mut edges_from[start],
                        );
                    }
                }
                if min_syls.is_none() {
                    self.add_quanpin_trailing_prefix_edges(
                        &compact,
                        &tokens_at,
                        &mut edges_from,
                        qp_cfg,
                    );
                }
                let paths = self.beam_search(
                    &edges_from,
                    n,
                    &compact,
                    (prev2, prev1),
                    SENTENCE_HEAD.min(limit),
                    true,
                );
                for c in paths {
                    if min_syls.is_none() && c.genuine.chars().count() < 2 {
                        continue;
                    }
                    if seen.insert(c.genuine.clone()) {
                        results.push(c);
                    }
                }
            }
        }

        // Keep room for deep head prefixes when decoding multi-syllable queries at
        // normal window/fushai budgets.
        let full_cap = if limit >= 64 && head_syls.len() >= 2 {
            limit.saturating_sub(24)
        } else {
            limit
        };
        for c in full_hits {
            if results.len() >= full_cap {
                break;
            }
            if seen.insert(c.genuine.clone()) {
                results.push(c);
            }
        }

        // 3. Deep head prefixes (1..=3 syllables) so long sentences allow
        //    progressive word-by-word selection & Moran Aux-Filter head chars.
        if head_syls.len() >= 2 && results.len() < limit {
            let max_k = 3.min(head_syls.len() - 1);
            for k in (1..=max_k).rev() {
                let slice: Vec<&str> = head_syls[..k].iter().map(String::as_str).collect();
                let key = syllables::pack_ids(&slice);
                if key == 0 {
                    continue;
                }
                let py_split = slice.join(" ");
                let lens: Vec<usize> = slice.iter().map(|s| s.len()).collect();
                let consumed: usize = lens.iter().sum();
                if consumed == 0 || consumed >= raw_input.len() {
                    continue;
                }
                let fetch = if k == 1 { 256 } else { 48 };
                let mut group = Vec::new();
                for (text, weight, _) in self.lexicon.words_under(key, fetch) {
                    if text.chars().count() != k {
                        continue;
                    }
                    let text_s = text.to_string();
                    let q = if k == 1 && self.model.is_some() {
                        let cp = text_s.chars().next().unwrap_or('\0') as u32;
                        self.char_logp(prev2, prev1, cp)
                    } else {
                        (weight.max(0) as f64 + 1.0).ln()
                    };
                    group.push(SpCandidate {
                        genuine: text_s.clone(),
                        text: text_s,
                        comment: String::new(),
                        sp_split: py_split.clone(),
                        py_split: py_split.clone(),
                        consumed_bytes: consumed,
                        strip_tail_aux: 0,
                        source: CandSource::Smart,
                        token_lens: lens.clone(),
                        quality: q,
                        last_token_had_aux: false,
                        is_quick_code: false,
                        has_incomplete_tail: false,
                    });
                }
                if k == 1 && self.model.is_some() && group.len() >= 2 {
                    group.sort_by(|a, b| {
                        b.quality
                            .partial_cmp(&a.quality)
                            .unwrap_or(Ordering::Equal)
                            .then_with(|| a.genuine.cmp(&b.genuine))
                    });
                }
                for c in group {
                    if seen.insert(c.genuine.clone()) {
                        results.push(c);
                        if results.len() >= limit {
                            results.truncate(limit);
                            return results;
                        }
                    }
                }
            }
        }

        // 4. Remaining near-tail partial lexicon hits (e.g. `kaif` -> `开`).
        for c in partial_hits {
            if results.len() >= limit {
                break;
            }
            if seen.insert(c.genuine.clone()) {
                results.push(c);
            }
        }

        results.truncate(limit);
        results
    }

    fn lookup_quanpin_lexicon_cands(
        &self,
        raw_input: &str,
        context: (u32, u32),
        limit: usize,
    ) -> Vec<SpCandidate> {
        let raw_hits = self.lexicon.lookup(raw_input, limit);
        let hits = match self.user_lexicon.as_deref() {
            Some(ulex) => ulex.merge_and_rank_matches(
                raw_hits,
                raw_input,
                self.model.as_deref(),
                self.user.as_deref(),
                context,
                limit,
            ),
            None => raw_hits,
        };
        self.map_quanpin_lexicon_hits(hits, raw_input.len(), context)
    }

    fn map_quanpin_lexicon_hits(
        &self,
        hits: Vec<crate::pinyin::PinyinMatch>,
        raw_len: usize,
        context: (u32, u32),
    ) -> Vec<SpCandidate> {
        let (prev2, prev1) = context;
        hits.into_iter()
            .map(|hit| {
                let consumed = hit.coverage.min(raw_len);
                let token_lens = token_lens_from_split(&hit.key, consumed);
                let mut chs = hit.text.chars();
                let q = match (chs.next(), chs.next()) {
                    (Some(ch), None) if self.model.is_some() => {
                        self.char_logp(prev2, prev1, ch as u32)
                            + self.single_char_bos_boost(&hit.key, ch, prev2, prev1)
                    }
                    _ => (hit.weight.max(0) as f64 + 1.0).ln(),
                };
                SpCandidate {
                    genuine: hit.text.clone(),
                    text: hit.text,
                    comment: String::new(),
                    sp_split: hit.key.clone(),
                    py_split: hit.key,
                    consumed_bytes: consumed,
                    strip_tail_aux: 0,
                    source: CandSource::Smart,
                    token_lens,
                    quality: q,
                    last_token_had_aux: false,
                    is_quick_code: false,
                    has_incomplete_tail: false,
                }
            })
            .collect()
    }

    fn rerank_quanpin_singles(&self, cands: &mut [SpCandidate], _context: (u32, u32)) {
        if self.model.is_none() {
            return;
        }
        let mut slots = Vec::new();
        let mut singles = Vec::new();
        for (idx, c) in cands.iter().enumerate() {
            if c.genuine.chars().count() == 1 {
                slots.push(idx);
                singles.push(c.clone());
            }
        }
        if singles.len() < 2 {
            return;
        }
        singles.sort_by(|a, b| {
            b.quality
                .partial_cmp(&a.quality)
                .unwrap_or(Ordering::Equal)
        });
        for (slot, cand) in slots.into_iter().zip(singles) {
            cands[slot] = cand;
        }
    }

    fn tokens_from_quanpin(
        &self,
        compact: &CompactedInput,
        start: usize,
        config: Config,
        allow_aux: bool,
    ) -> Vec<Token> {
        let seg_end = compact.segment_limit(start);
        let b = &compact.bytes;
        let mut out = Vec::new();
        for syl_len in syllables::syllable_lengths(b, start) {
            let syl_end = start + syl_len;
            if syl_end > seg_end {
                continue;
            }
            let raw_syl = std::str::from_utf8(&b[start..syl_end]).unwrap_or("");
            let canon = syllables::canonical(raw_syl);
            let mut syls = vec![canon.to_owned()];
            if config.shuangpin_fuzzy.any() {
                for alt in expand_fuzzy_syllable(canon, config.shuangpin_fuzzy) {
                    if !syls.contains(&alt) {
                        syls.push(alt);
                    }
                }
            }

            // 1. Pure syllable token.
            out.push(Token {
                start,
                end: syl_end,
                syllables: syls.clone(),
                aux: [0, 0],
                aux_len: 0,
                forced_single: false,
                strict_single_only: false,
                abbrev_penalty: false,
                radical_only: false,
                sp_display: raw_syl.to_owned(),
                py_display: raw_syl.to_owned(),
                raw_len: compact.raw_span(start, syl_end),
            });

            if !allow_aux || syl_end >= seg_end || b[syl_end] != b'`' {
                continue;
            }

            let after_tick = syl_end + 1;
            if after_tick == seg_end {
                // Dangling backtick at segment/input boundary: keep syllable candidates visible.
                let disp = format!("{raw_syl}`");
                out.push(Token {
                    start,
                    end: after_tick,
                    syllables: syls,
                    aux: [0, 0],
                    aux_len: 0,
                    forced_single: false,
                    strict_single_only: false,
                    abbrev_penalty: false,
                    radical_only: false,
                    sp_display: disp.clone(),
                    py_display: disp,
                    raw_len: compact.raw_span(start, after_tick),
                });
                continue;
            }

            if b[after_tick].is_ascii_lowercase() {
                let a1 = b[after_tick];
                let py3 = format!("{raw_syl}[{}]", char::from(a1));
                out.push(Token {
                    start,
                    end: after_tick + 1,
                    syllables: syls.clone(),
                    aux: [a1, 0],
                    aux_len: 1,
                    forced_single: false,
                    strict_single_only: false,
                    abbrev_penalty: false,
                    radical_only: false,
                    sp_display: py3.clone(),
                    py_display: py3.clone(),
                    raw_len: compact.raw_span(start, after_tick + 1),
                });

                if after_tick + 1 < seg_end && b[after_tick + 1] == b'/' {
                    let py3_slash = format!("{py3}/");
                    out.push(Token {
                        start,
                        end: after_tick + 2,
                        syllables: syls.clone(),
                        aux: [a1, 0],
                        aux_len: 1,
                        forced_single: true,
                        strict_single_only: true,
                        abbrev_penalty: false,
                        radical_only: false,
                        sp_display: py3_slash.clone(),
                        py_display: py3_slash,
                        raw_len: compact.raw_span(start, after_tick + 2),
                    });
                }

                if after_tick + 1 < seg_end && b[after_tick + 1].is_ascii_lowercase() {
                    let a2 = b[after_tick + 1];
                    let py4 = format!("{raw_syl}[{}{}]", char::from(a1), char::from(a2));
                    out.push(Token {
                        start,
                        end: after_tick + 2,
                        syllables: syls.clone(),
                        aux: [a1, a2],
                        aux_len: 2,
                        forced_single: false,
                        strict_single_only: false,
                        abbrev_penalty: false,
                        radical_only: false,
                        sp_display: py4.clone(),
                        py_display: py4.clone(),
                        raw_len: compact.raw_span(start, after_tick + 2),
                    });

                    if after_tick + 2 < seg_end
                        && (b[after_tick + 2] == b'/' || b[after_tick + 2] == b'o')
                    {
                        let is_slash = b[after_tick + 2] == b'/';
                        let disp5 = if is_slash {
                            format!("{py4}/")
                        } else {
                            format!("{py4}°")
                        };
                        out.push(Token {
                            start,
                            end: after_tick + 3,
                            syllables: syls,
                            aux: [a1, a2],
                            aux_len: 2,
                            forced_single: true,
                            strict_single_only: is_slash,
                            abbrev_penalty: false,
                            radical_only: false,
                            sp_display: disp5.clone(),
                            py_display: disp5,
                            raw_len: compact.raw_span(start, after_tick + 3),
                        });
                    }
                }
            }
        }
        out
    }

    fn word_filter_candidates_quanpin(
        &self,
        base: &str,
        aux1: u8,
        raw_input: &str,
        context: &str,
        config: Config,
        limit: usize,
    ) -> Vec<SpCandidate> {
        let Some(min_syls) = syllables::min_query_syllables(base) else {
            return Vec::new();
        };
        if !(2..=3).contains(&min_syls) {
            return Vec::new();
        }
        let aux_db = &self.assets.shared.aux;
        let mut out = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        let base_cands = self.decode_smart_quanpin(base, context, config, 96, false);
        for mut cand in base_cands {
            if cand.consumed_bytes != base.len() {
                continue;
            }
            let chs: Vec<char> = cand.genuine.chars().collect();
            if !(2..=3).contains(&chs.len()) {
                continue;
            }
            if !chs.iter().any(|&ch| aux_db.matches_aux1(ch, aux1)) {
                continue;
            }
            if !seen.insert(cand.genuine.clone()) {
                continue;
            }
            let hint: String = chs
                .iter()
                .filter_map(|&ch| aux_db.primary_aux(ch).map(|a| char::from(a[0])))
                .collect();
            cand.consumed_bytes = raw_input.len();
            cand.sp_split = raw_input.to_owned();
            cand.py_split = format!("{}[{}]", cand.py_split, char::from(aux1));
            cand.token_lens = vec![raw_input.len()];
            cand.source = CandSource::WordFilter;
            cand.comment = hint;
            cand.has_incomplete_tail = false;
            out.push(cand);
            if out.len() >= limit {
                return out;
            }
        }

        for hit in self.lexicon.lookup(base, 128) {
            if hit.coverage != base.len() {
                continue;
            }
            let chs: Vec<char> = hit.text.chars().collect();
            if !(2..=3).contains(&chs.len()) {
                continue;
            }
            if !chs.iter().any(|&ch| aux_db.matches_aux1(ch, aux1)) {
                continue;
            }
            if !seen.insert(hit.text.clone()) {
                continue;
            }
            let hint: String = chs
                .iter()
                .filter_map(|&ch| aux_db.primary_aux(ch).map(|a| char::from(a[0])))
                .collect();
            out.push(SpCandidate {
                genuine: hit.text.clone(),
                text: hit.text,
                comment: hint,
                sp_split: raw_input.to_owned(),
                py_split: format!("{}[{}]", hit.key, char::from(aux1)),
                consumed_bytes: raw_input.len(),
                strip_tail_aux: 0,
                source: CandSource::WordFilter,
                token_lens: vec![raw_input.len()],
                quality: (hit.weight.max(0) as f64 + 1.0).ln(),
                last_token_had_aux: true,
                is_quick_code: false,
                has_incomplete_tail: false,
            });
            if out.len() >= limit {
                return out;
            }
        }
        out
    }
}

fn fuzzy_tail_prefixes(tail: &str, fuzzy: FuzzyPinyin) -> Vec<String> {
    let mut out = vec![tail.to_owned()];
    if !fuzzy.any() {
        return out;
    }
    let swap_pair = |s: &str, a: &str, b: &str| -> Option<String> {
        if let Some(rest) = s.strip_prefix(a) {
            Some(format!("{b}{rest}"))
        } else {
            s.strip_prefix(b).map(|rest| format!("{a}{rest}"))
        }
    };
    if fuzzy.z_zh {
        if let Some(alt) = swap_pair(tail, "zh", "z") {
            out.push(alt);
        }
    }
    if fuzzy.c_ch {
        if let Some(alt) = swap_pair(tail, "ch", "c") {
            out.push(alt);
        }
    }
    if fuzzy.s_sh {
        if let Some(alt) = swap_pair(tail, "sh", "s") {
            out.push(alt);
        }
    }
    if fuzzy.n_l {
        if let Some(alt) = swap_pair(tail, "n", "l") {
            out.push(alt);
        }
    }
    if fuzzy.h_f {
        if let Some(alt) = swap_pair(tail, "h", "f") {
            out.push(alt);
        }
    }
    out.sort();
    out.dedup();
    out
}

fn token_lens_from_split(split: &str, expected_total: usize) -> Vec<usize> {
    if expected_total == 0 {
        return Vec::new();
    }
    let parts: Vec<usize> = split
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(str::len)
        .collect();
    let sum: usize = parts.iter().sum();
    if !parts.is_empty() && sum == expected_total {
        parts
    } else {
        vec![expected_total]
    }
}

fn is_quanpin_full_aux_single(raw: &str) -> bool {
    let Some((syl, tail)) = raw.split_once('`') else {
        return false;
    };
    if !syllables::is_syllable_text(syl) {
        return false;
    }
    let b = tail.as_bytes();
    matches!(b.len(), 2 | 3)
        && b[0].is_ascii_lowercase()
        && b[1].is_ascii_lowercase()
        && (b.len() == 2 || b[2] == b'o' || b[2] == b'/')
}

/// Quanpin word-level 出简让全:
/// Remember `(input, top_multi_word)` for pure Quanpin input, preserve state across
/// trailing `` ` ``, and sink an unchanged top word down by 1 slot when appending `` `a1 ``.
pub fn apply_word_ijrq_quanpin(
    candidates: &mut Vec<SpCandidate>,
    raw_input: &str,
    state: &mut WordIjrqState,
) {
    if raw_input.ends_with('`') {
        return;
    }
    if !raw_input.contains('`') {
        if let Some(first) = candidates.first() {
            if first.genuine.chars().count() > 1 {
                state.last_input = raw_input.to_owned();
                state.last_top_text = first.genuine.clone();
            } else {
                state.reset();
            }
        }
        return;
    }
    if let Some((base, aux)) = raw_input.rsplit_once('`') {
        if !base.contains('`')
            && aux.len() == 1
            && aux.as_bytes()[0].is_ascii_lowercase()
            && base == state.last_input
            && !state.last_top_text.is_empty()
        {
            let prev_len = state.last_top_text.chars().count();
            if prev_len > 1
                && candidates
                    .first()
                    .is_some_and(|c| c.genuine == state.last_top_text)
            {
                if let Some(next) = candidates.get(1) {
                    if next.genuine.chars().count() == prev_len {
                        candidates.swap(0, 1);
                    }
                }
            }
        }
    }
}

/// Moran word-level 出简让全 (`moran_ijrq_filter.lua`):
/// On 4/6/8 keys, remember `(input, top_word)`. On 5/7/9 keys extending that
/// input, if the top multi-char word is unchanged, sink it down by 1 slot
/// inside candidates of the same word length.
pub fn apply_word_ijrq(
    candidates: &mut Vec<SpCandidate>,
    raw_input: &str,
    state: &mut WordIjrqState,
) {
    let len = raw_input.len();
    if matches!(len, 4 | 6 | 8) {
        if let Some(first) = candidates.first() {
            state.last_input = raw_input.to_owned();
            state.last_top_text = first.genuine.clone();
        }
        return;
    }
    if matches!(len, 5 | 7 | 9) && !state.last_top_text.is_empty() {
        let prev_len = state.last_top_text.chars().count();
        if prev_len > 1
            && raw_input.len() == state.last_input.len() + 1
            && raw_input.starts_with(&state.last_input)
            && candidates
                .first()
                .is_some_and(|c| c.genuine == state.last_top_text)
        {
            if let Some(next) = candidates.get(1) {
                if next.genuine.chars().count() == prev_len {
                    candidates.swap(0, 1);
                }
            }
        }
    }
}

/// Keep at most `DIVERSITY` paths per `(prev2, prev1)` and `BEAM_CAP` total.
fn prune_beam(nodes: &mut Vec<BeamNode>) {
    if nodes.len() <= DIVERSITY {
        return;
    }
    nodes.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal));
    let mut kept: Vec<BeamNode> = Vec::with_capacity(nodes.len().min(BEAM_CAP));
    let mut counts: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
    for node in nodes.drain(..) {
        let count = counts.entry((node.prev2, node.prev1)).or_insert(0);
        if *count < DIVERSITY {
            *count += 1;
            kept.push(node);
            if kept.len() >= BEAM_CAP {
                break;
            }
        }
    }
    *nodes = kept;
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::config::{CodeType, Config, FuzzyPinyin, InjectPrioritize, ShuangpinMode};
    use crate::pinyin::{DoublePinyin, PinyinLexicon};

    use super::*;
    use crate::shuangpin::assets::{AuxDb, FixedDict, SharedTables};

    fn zrm_map() -> DoublePinyin {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/zrmpy/shuangpin.toml");
        DoublePinyin::load(&p).expect("load zrmpy")
    }

    fn mini_engine() -> HybridEngine {
        let lex = PinyinLexicon::parse(
            "\
的\tde\t50000
你\tni\t40000
好\thao\t45000
你好\tnihao\t30000
拟好\tnihao\t500
有\tyou\t35000
利\tli\t20000
力\tli\t18000
有利\tyouli\t15000
有力\tyouli\t14000
加\tjia\t12000
家\tjia\t25000
了\tle\t40000
家了\tjiale\t5000
连\tlian\t12000
链\tlian\t11000
接\tjie\t15000
连接\tlianjie\t16000
链接\tlianjie\t14000
联系\tlianxi\t15000
大\tda\t30000
发\tfa\t20000
局\tju\t15000
答\tda\t12000
复\tfu\t15000
大发\tdafa\t10000
答复\tdafu\t10000
切\tqie\t10000
且\tqie\t12000
住\tzhu\t15000
租\tzu\t12000
",
        );
        let aux = AuxDb::parse(
            "\
的\tbq\t白勺
你\trx\t亻尔
好\tnz\t女子
有\tay\t𠂇月
利\thd\t禾刂
力\tgp\t力撇
加\tlk\t力口
家\tbu\t宀豕
连\tzc\t辶车
链\tjl\t钅连
接\tuq\t扌妾
大\tar\t一人
答\tzh\t竹合
发\tvy\t乛又
复\trw\t𠂉攵
切\tqd\t七刀
且\tqa\t且一
",
        );
        let fixed = FixedDict::parse(
            "\
的\td
好\thk
加\tjwl
你好世界\tnihk
我们一起\twtgt
大发\tdafa
",
        );
        let shared = Arc::new(SharedTables { aux, ..SharedTables::default() });
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(fixed));
        HybridEngine::new(zrm_map(), Arc::new(lex), None, None, None, None, assets)
    }

    #[test]
    fn pure_sp_decodes_word_and_skips_aux_and_fixed() {
        let eng = mini_engine();
        let mut cfg = Config::default();
        cfg.shuangpin_mode = ShuangpinMode::Pure;

        let cands = eng.translate("nihk", "", cfg, false, None, 20);
        assert_eq!(cands[0].text, "你好");
        assert_eq!(cands[0].consumed_bytes, 4);
        assert!(cands.iter().any(|c| c.text == "你" && c.consumed_bytes == 2));
        // Pure mode does NOT inject 4-key fixed word `你好世界`.
        assert!(!cands.iter().any(|c| c.text == "你好世界"));
    }

    #[test]
    fn hybrid_inline_aux_disambiguates_words_and_forced_single_chars() {
        let eng = mini_engine();
        let cfg = Config::default();

        // Inline 1-aux at end of word: `yblih` -> 有利, `yblig` -> 有力.
        let c_li = eng.translate("yblih", "", cfg, false, None, 10);
        assert_eq!(c_li[0].text, "有利", "got {:?}", c_li.iter().map(|c| &c.text).collect::<Vec<_>>());
        let c_power = eng.translate("yblig", "", cfg, false, None, 10);
        assert_eq!(c_power[0].text, "有力", "got {:?}", c_power.iter().map(|c| &c.text).collect::<Vec<_>>());

        // Forced single char `YYXXo` and `YYXX/` beat 2-char words (`家了` on `jwle` etc.).
        let mut cfg_no_ijrq = cfg;
        cfg_no_ijrq.shuangpin_ijrq = false;
        let c_o = eng.translate("jwlko", "", cfg_no_ijrq, false, None, 10);
        assert_eq!(c_o[0].text, "加");
        assert_eq!(c_o[0].sp_split, "jwlk°");
        let c_slash = eng.translate("jwlk/", "", cfg_no_ijrq, false, None, 10);
        assert_eq!(c_slash[0].text, "加");
        assert_eq!(c_slash[0].sp_split, "jwlk/");

        // `ppXX` radical input.
        let c_pp = eng.translate("ppnz", "", cfg, false, None, 10);
        assert_eq!(c_pp[0].text, "好");
    }

    #[test]
    fn fixed_quick_codes_dynamic_injection_and_inflexible_mode() {
        let eng = mini_engine();
        let cfg = Config::default();

        // 1-key quick code `d` -> `的 ⚡️`.
        let c1 = eng.translate("d", "", cfg, false, None, 10);
        assert_eq!(c1[0].text, "的");
        assert!(c1[0].is_quick_code);
        assert_eq!(c1[0].comment, QUICK_CODE_INDICATOR);

        // Dynamic mode (default): smart #1 (`你好`) stays #1, 4-char fixed `你好世界` injected at #2!
        let c_dyn = eng.translate("nihk", "", cfg, false, None, 10);
        assert_eq!(c_dyn[0].text, "你好");
        assert_eq!(c_dyn[1].text, "你好世界");
        assert!(c_dyn[1].is_quick_code);

        // Sentence-making suppresses long-word injection on 4 keys.
        let c_sent = eng.translate("nihk", "", cfg, true, None, 10);
        assert_eq!(c_sent[0].text, "你好");
        assert!(!c_sent.iter().any(|c| c.text == "你好世界"));

        // Dynamic fallback: fixed-only 4-key word `wtgt` (no valid SP syllable) still appears.
        let c_wtgt = eng.translate("wtgt", "", cfg, false, None, 10);
        assert_eq!(c_wtgt[0].text, "我们一起");

        // Inflexible mode: fixed 4-key word jumps directly to #1.
        let mut cfg_inf = cfg;
        cfg_inf.shuangpin_inflexible = true;
        cfg_inf.shuangpin_inject_prioritize = InjectPrioritize::Word;
        let c_inf = eng.translate("nihk", "", cfg_inf, false, None, 10);
        assert_eq!(c_inf[0].text, "你好世界");
    }

    #[test]
    fn single_char_and_word_level_ijrq_defer_redundant_candidates() {
        let eng = mini_engine();
        let mut cfg = Config::default();
        cfg.shuangpin_ijrq = true;
        cfg.shuangpin_quick_code_hint = false;

        // `加` has 3-key quick code `jwl`; typing `jwlko` annotates `jwl` (and defers when peers exist).
        let c_o = eng.translate("jwlko", "", cfg, false, None, 10);
        let jia = c_o.iter().find(|c| c.text == "加").expect("加 present");
        assert_eq!(jia.comment, "jwl");

        // Word-level IJRQ: 4 keys `lmjx` -> top is `连接`; 5 keys `lmjxu` (both `连接` & `链接`
        // match `u` on `接`) -> `连接` sinks from #1 to #2!
        cfg.shuangpin_ijrq_word = true;
        cfg.shuangpin_word_filter = true;
        let mut state = WordIjrqState::default();
        let c4 = eng.translate("lmjx", "", cfg, false, Some(&mut state), 10);
        assert_eq!(c4[0].text, "连接");
        assert_eq!(state.last_top_text, "连接");

        let c5 = eng.translate("lmjxu", "", cfg, false, Some(&mut state), 10);
        assert_eq!(c5[0].text, "链接", "expected 连接 to sink to #2, got {:?}", c5.iter().map(|c| &c.text).collect::<Vec<_>>());
        assert_eq!(c5[1].text, "连接");
    }

    #[test]
    fn word_filter_flykeys_fuzzy_and_delimiter_spans() {
        let eng = mini_engine();
        let mut cfg = Config::default();

        // Word filter: `lmjxj` -> 链接 (`链`=`jl`), `lmjxz` -> 连接 (`连`=`zc`).
        cfg.shuangpin_word_filter = true;
        let c_j = eng.translate("lmjxj", "", cfg, false, None, 10);
        assert_eq!(c_j[0].text, "链接");
        assert_eq!(c_j[0].source, CandSource::WordFilter);
        let c_z = eng.translate("lmjxz", "", cfg, false, None, 10);
        assert_eq!(c_z[0].text, "连接");

        // Flykeys: ZRM `qo` -> `qx` (`qie`) + `d` (`切`=`qd`? wait `切`=`qd`, `q` is first aux).
        cfg.shuangpin_flykeys = true;
        let c_fly = eng.translate("qoq", "", cfg, false, None, 10);
        assert!(c_fly.iter().any(|c| c.text == "切"), "got {:?}", c_fly.iter().map(|c| &c.text).collect::<Vec<_>>());

        // Fuzzy pinyin: `zu` matches `住` (`zhu`) when `z_zh = true`.
        cfg.shuangpin_fuzzy = FuzzyPinyin { z_zh: true, ..FuzzyPinyin::default() };
        let c_fz = eng.translate("zu", "", cfg, false, None, 10);
        assert!(c_fz.iter().any(|c| c.text == "住"));

        // Explicit `'` delimiter preserves raw consumed_bytes & token_lens sum!
        // `daz'ju`: `答` (`zh`) + `局` (`ju`) -> token_lens = [4, 2], sum = 6.
        let c_sep = eng.translate("daz'ju", "", cfg, false, None, 10);
        assert_eq!(c_sep[0].text, "答局");
        assert_eq!(c_sep[0].consumed_bytes, "daz'ju".len());
        assert_eq!(c_sep[0].token_lens, vec![4, 2]);
        assert_eq!(c_sep[0].token_lens.iter().sum::<usize>(), c_sep[0].consumed_bytes);

        // Trailing initial fallback across `'` also keeps token_lens sum == consumed_bytes.
        let c_trail = eng.translate("da'fa'j", "", cfg, false, None, 10);
        if let Some(top) = c_trail.first() {
            assert_eq!(top.token_lens.iter().sum::<usize>(), top.consumed_bytes);
        }
    }

    fn quanpin_mini_engine() -> HybridEngine {
        let lex = PinyinLexicon::parse(
            "\
的\tde\t50000
你\tni\t40000
好\thao\t45000
你好\tnihao\t30000
拟好\tnihao\t500
吗\tma\t35000
有\tyou\t35000
利\tli\t20000
力\tli\t18000
有利\tyouli\t15000
有力\tyouli\t14000
加\tjia\t12000
见\tjian\t28000
建\tjian\t26000
件\tjian\t25000
连\tlian\t12000
链\tlian\t11000
接\tjie\t15000
连接\tlianjie\t16000
链接\tlianjie\t14000
亮\tliang\t20000
量\tliang\t19000
西\txi\t20000
安\tan\t20000
西安\txian\t22000
先\txian\t30000
住\tzhu\t15000
租\tzu\t12000
灵\tling\t14000
林\tlin\t15000
输入法\tshurufa\t10000
开发\tkaifa\t20000
开\tkai\t18000
",
        );
        let aux = AuxDb::parse(
            "\
的\tbq\t白勺
你\trx\t亻尔
好\tnz\t女子
有\tay\t𠂇月
利\thd\t禾刂
力\tgp\t力撇
加\tlk\t力口
见\tje\t见儿
连\tzc\t辶车
链\tjl\t钅连
接\tuq\t扌妾
亮\twh\t亠几
",
        );
        let fixed = FixedDict::parse(
            "\
的\td
维特根斯坦\twtgt
输入法\tsrf
",
        );
        let shared = Arc::new(SharedTables { aux, ..SharedTables::default() });
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(fixed));
        HybridEngine::new_quanpin(Arc::new(lex), None, None, None, None, assets)
    }

    #[test]
    fn quanpin_hybrid_backtick_aux_ijrq_fixed_fuzzy_and_delimiter() {
        let eng = quanpin_mini_engine();
        let mut cfg = Config::default();
        cfg.code_type = CodeType::Quanpin;

        // 1. Pure Quanpin + 简拼 + delimiter.
        let c_pure = eng.translate("nihao", "", cfg, false, None, 10);
        assert_eq!(c_pure[0].text, "你好");
        assert_eq!(c_pure[0].py_split, "ni hao");
        let c_jp = eng.translate("kf", "", cfg, false, None, 10);
        assert_eq!(c_jp[0].text, "开发");
        let c_xian = eng.translate("xian", "", cfg, false, None, 10);
        assert_eq!(c_xian[0].text, "先");
        let c_sep = eng.translate("xi'an", "", cfg, false, None, 10);
        assert_eq!(c_sep[0].text, "西安");

        // 2. Backtick inline aux (`hao`n`, `hao`nz`, `ni`rhao`n`, `ni`rxhao`nzma`, `youli`h`/`g`).
        let mut cfg_no_ijrq = cfg;
        cfg_no_ijrq.shuangpin_ijrq = false;
        assert_eq!(eng.translate("hao`n", "", cfg_no_ijrq, false, None, 10)[0].text, "好");
        assert_eq!(eng.translate("hao`nz", "", cfg_no_ijrq, false, None, 10)[0].text, "好");
        assert_eq!(eng.translate("hao`nz/", "", cfg_no_ijrq, false, None, 10)[0].text, "好");
        assert_eq!(eng.translate("hao`nzo", "", cfg_no_ijrq, false, None, 10)[0].text, "好");
        assert_eq!(eng.translate("ni`rhao`n", "", cfg_no_ijrq, false, None, 10)[0].text, "你好");
        let c_sent = eng.translate("ni`rxhao`nzma", "", cfg_no_ijrq, false, None, 10);
        assert_eq!(c_sent[0].text, "你好吗");
        assert_eq!(eng.translate("youli`h", "", cfg_no_ijrq, false, None, 10)[0].text, "有利");
        assert_eq!(eng.translate("youli`g", "", cfg_no_ijrq, false, None, 10)[0].text, "有力");

        // Non-conflicting syllable+aux vs pure syllable (`jia`l` vs `jia`, `lian`z` vs `lian`).
        assert_eq!(eng.translate("jia`l", "", cfg_no_ijrq, false, None, 10)[0].text, "加");
        assert_eq!(eng.translate("lian`z", "", cfg_no_ijrq, false, None, 10)[0].text, "连");
        assert_eq!(eng.translate("lian`j", "", cfg_no_ijrq, false, None, 10)[0].text, "链");
        assert_eq!(eng.translate("liang", "", cfg_no_ijrq, false, None, 10)[0].text, "亮");

        // 3. Fixed quick codes: 1-key `d` -> `的 ⚡️`, 3-key `srf` -> `输入法 ⚡️`,
        //    4-key dynamic injection & inflexible `wtgt` -> `维特根斯坦 ⚡️`.
        let c_d = eng.translate("d", "", cfg, false, None, 10);
        assert_eq!(c_d[0].text, "的");
        assert!(c_d[0].is_quick_code);
        let c_srf = eng.translate("srf", "", cfg, false, None, 10);
        assert_eq!(c_srf[0].text, "输入法");
        assert!(c_srf[0].is_quick_code);
        let c_wtgt = eng.translate("wtgt", "", cfg, false, None, 10);
        assert_eq!(c_wtgt[0].text, "维特根斯坦");

        // 4. Single-char IJRQ on `de`bq` (`的` has shorter quick code `d`).
        let mut cfg_ijrq = cfg;
        cfg_ijrq.shuangpin_ijrq = true;
        cfg_ijrq.shuangpin_quick_code_hint = false;
        let c_de = eng.translate("de`bq", "", cfg_ijrq, false, None, 10);
        assert_eq!(c_de[0].text, "的");
        assert_eq!(c_de[0].comment, "d");

        // 5. Word-level aux filter + word-level IJRQ (`lianjie` -> `lianjie`` -> `lianjie`u`).
        let mut cfg_wf = cfg;
        cfg_wf.shuangpin_word_filter = true;
        cfg_wf.shuangpin_ijrq_word = true;
        let mut wstate = WordIjrqState::default();
        let c_lj = eng.translate("lianjie", "", cfg_wf, false, Some(&mut wstate), 10);
        assert_eq!(c_lj[0].text, "连接");
        let _ = eng.translate("lianjie`", "", cfg_wf, false, Some(&mut wstate), 10);
        let c_lju = eng.translate("lianjie`u", "", cfg_wf, false, Some(&mut wstate), 10);
        assert_eq!(c_lju[0].text, "链接");
        assert_eq!(c_lju[1].text, "连接");
        assert_eq!(
            eng.translate("lianjie`j", "", cfg_wf, false, None, 10)[0].text,
            "链接"
        );

        // 6. Fuzzy pinyin (`z_zh`, `in_ing`).
        let mut cfg_fz = cfg;
        cfg_fz.shuangpin_fuzzy = FuzzyPinyin {
            z_zh: true,
            in_ing: true,
            ..FuzzyPinyin::default()
        };
        assert!(eng.translate("zu", "", cfg_fz, false, None, 10).iter().any(|c| c.text == "住"));
        assert!(eng.translate("lin", "", cfg_fz, false, None, 10).iter().any(|c| c.text == "灵"));
    }

    #[test]
    fn quanpin_incomplete_trailing_syllable_and_typo_recovery() {
        let lex = Arc::new(PinyinLexicon::parse(
            "\
高\tgao\t50000
的\tde\t60000
矮\tai\t40000
胖\tpang\t40000
瘦\tshou\t40000
高的\tgaode\t30000
住\tzhu\t35000
租\tzu\t12000
",
        ));
        let shared = Arc::new(SharedTables::default());
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(FixedDict::default()));
        let model = crate::session::tests::shipped_model();
        let eng = HybridEngine::new_quanpin(lex, model, None, None, None, assets);

        for mode in [ShuangpinMode::Pure, ShuangpinMode::Hybrid, ShuangpinMode::AuxFilter] {
            let mut cfg = Config::default();
            cfg.code_type = CodeType::Quanpin;
            cfg.shuangpin_mode = mode;

            let run = |input: &str| {
                if mode == ShuangpinMode::AuxFilter {
                    crate::shuangpin::FushaiEngine::translate(&eng, input, "", cfg, None, 16)
                } else {
                    eng.translate(input, "", cfg, false, None, 16)
                }
            };

            let c_d = run("gaodeaidepangdeshoud");
            assert_eq!(c_d[0].text, "高的矮的胖的瘦的", "mode={mode:?}: {c_d:?}");
            assert_eq!(c_d[0].consumed_bytes, 20);
            assert_eq!(c_d[0].py_split, "gao de ai de pang de shou d");

            let c_sho = run("gaodeaidepangdesho");
            assert_eq!(c_sho[0].text, "高的矮的胖的瘦", "mode={mode:?}: {c_sho:?}");
            assert_eq!(c_sho[0].consumed_bytes, 18);
            assert_eq!(c_sho[0].py_split, "gao de ai de pang de sho");

            let c_typo = run("gaodeaidepangdeshouu");
            assert_eq!(c_typo[0].text, "高的矮的胖的瘦", "mode={mode:?}: {c_typo:?}");
            assert_eq!(c_typo[0].consumed_bytes, 19);
        }

        // Fuzzy pinyin + explicit `'` delimiter in Quanpin lattice.
        let mut cfg_fz = Config::default();
        cfg_fz.code_type = CodeType::Quanpin;
        cfg_fz.shuangpin_fuzzy = FuzzyPinyin { z_zh: true, ..FuzzyPinyin::default() };
        let c_fz = eng.translate("gaodeaidepangdeshoud", "", cfg_fz, false, None, 16);
        assert_eq!(c_fz[0].text, "高的矮的胖的瘦的", "{c_fz:?}");
        assert_eq!(c_fz[0].consumed_bytes, 20);

        let c_fzz = eng.translate("gaodeaidepangdez", "", cfg_fz, false, None, 16);
        assert_eq!(c_fzz[0].consumed_bytes, "gaodeaidepangdez".len());
        assert!(c_fzz[0].text.starts_with("高的矮的胖的"), "{c_fzz:?}");

        let c_sep = eng.translate("gao'de'ai'de'pang'de'shou'd", "", Config::default(), false, None, 16);
        assert_eq!(c_sep[0].text, "高的矮的胖的瘦的", "{c_sep:?}");
        assert_eq!(c_sep[0].consumed_bytes, "gao'de'ai'de'pang'de'shou'd".len());
        assert_eq!(c_sep[0].token_lens.iter().sum::<usize>(), c_sep[0].consumed_bytes);
    }

    #[test]
    fn shuangpin_incomplete_trailing_initial_and_typo_recovery() {
        let lex = Arc::new(PinyinLexicon::parse(
            "\
高\tgao\t50000
的\tde\t60000
矮\tai\t40000
胖\tpang\t40000
瘦\tshou\t40000
高的\tgaode\t30000
啊\ta\t45000
爱\tai\t40000
有\tyou\t35000
利\tli\t20000
力\tli\t18000
有利\tyouli\t15000
有力\tyouli\t14000
",
        ));
        let aux = AuxDb::parse(
            "\
的\tbq\t白勺
有\tay\t𠂇月
利\thd\t禾刂
力\tgp\t力撇
",
        );
        let shared = Arc::new(SharedTables { aux, ..SharedTables::default() });
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(FixedDict::default()));
        let model = crate::session::tests::shipped_model();
        let eng = HybridEngine::new(zrm_map(), lex, model, None, None, None, assets);

        for mode in [ShuangpinMode::Pure, ShuangpinMode::Hybrid, ShuangpinMode::AuxFilter] {
            let mut cfg = Config::default();
            cfg.shuangpin_mode = mode;

            let run = |input: &str| {
                if mode == ShuangpinMode::AuxFilter {
                    crate::shuangpin::FushaiEngine::translate(&eng, input, "", cfg, None, 16)
                } else {
                    eng.translate(input, "", cfg, false, None, 16)
                }
            };

            let c_full = run("gkdeaidephdeubd");
            assert_eq!(c_full[0].text, "高的矮的胖的瘦的", "mode={mode:?}: {c_full:?}");
            assert_eq!(c_full[0].consumed_bytes, 15);

            let c_p = run("gkdeaidep");
            assert_eq!(c_p[0].text, "高的矮的胖", "mode={mode:?}: {c_p:?}");
            assert_eq!(c_p[0].consumed_bytes, 9);

            let c_aid = run("gkdeaid");
            assert_eq!(c_aid[0].consumed_bytes, 7, "mode={mode:?}: {c_aid:?}");
            assert_eq!(c_aid[0].text.chars().count(), 4, "mode={mode:?}: {c_aid:?}");
            if mode != ShuangpinMode::AuxFilter {
                assert!(
                    c_aid.iter().any(|c| c.text == "高的矮的"),
                    "mode={mode:?}: {c_aid:?}"
                );
            }

            if mode != ShuangpinMode::AuxFilter {
                let c_a = run("gkdea");
                assert_eq!(c_a[0].consumed_bytes, 5, "mode={mode:?}: {c_a:?}");
                assert_ne!(c_a[0].text, "高的", "zero-initial `a` must not fall back to `高的`");
            }

            let c_typo = run("gkdeaidephdeubax");
            assert_eq!(c_typo[0].text, "高的矮的胖的瘦", "mode={mode:?}: {c_typo:?}");
            assert_eq!(c_typo[0].consumed_bytes, 14);
            assert_eq!(c_typo[0].token_lens.iter().sum::<usize>(), 14);
        }

        // Inline-aux 2-char words must still rank #1 in Hybrid mode.
        let cfg = Config::default();
        assert_eq!(eng.translate("yblih", "", cfg, false, None, 10)[0].text, "有利");
        assert_eq!(eng.translate("yblig", "", cfg, false, None, 10)[0].text, "有力");
    }
}
