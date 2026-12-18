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
use crate::config::{Config, InjectPrioritize, ShuangpinMode};
use crate::delta4::Delta4;
use crate::ngram::{NgramModel, CP_EOS};
use crate::pinyin::decoder::context_tail;
use crate::pinyin::lexicon::PinyinLexicon;
use crate::pinyin::syllables;
use crate::pinyin::DoublePinyin;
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

/// Moran Hybrid + Pure Shuangpin decoding engine.
#[derive(Debug)]
pub struct HybridEngine {
    pub map: DoublePinyin,
    pub lexicon: Arc<PinyinLexicon>,
    pub model: Option<Arc<NgramModel>>,
    pub user: Option<Arc<UserNgram>>,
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
        Self { map, lexicon, model, user, delta4, word_lm: None, cache_lm, assets }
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

        let input_len = raw_input.len();
        let has_delim = raw_input.contains('\'');

        // 1. Collect Fixed Quick-Code candidates according to Moran's rules.
        let mut fixed_head: Vec<SpCandidate> = Vec::new();
        let mut injected_secondary: Vec<SpCandidate> = Vec::new();
        let fixed_hits = if !has_delim && raw_input.bytes().all(|b| b.is_ascii_lowercase()) {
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

        // 2. Optional Word-level Aux Filter (enable_word_filter) on 5 or 7 keys.
        let mut word_filter_hits: Vec<SpCandidate> = Vec::new();
        if config.shuangpin_word_filter
            && !has_delim
            && (input_len == 5 || input_len == 7)
            && raw_input.bytes().all(|b| b.is_ascii_lowercase())
        {
            word_filter_hits = self.word_filter_candidates(raw_input, context, config, limit);
        }

        // 3. Smart Hybrid decoding (sound + inline aux + sentences + prefix words).
        let mut smart = self.decode_smart(raw_input, context, config, limit.max(48), true);

        // 4. Single-char 出简让全 (IJRQ) on 4-key or 5-key (`YYXXo` / `YYXX/`).
        if config.shuangpin_ijrq
            && !has_delim
            && (input_len == 4
                || (input_len == 5 && (raw_input.ends_with('o') || raw_input.ends_with('/'))))
        {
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

        // 7. Word-level IJRQ (首选下沉 on 4->5 / 6->7 / 8->9).
        if config.shuangpin_ijrq_word {
            if let Some(state) = word_ijrq {
                apply_word_ijrq(&mut merged, raw_input, state);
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
        let full_paths =
            self.beam_search(&edges_from, n, compact.raw_len, (prev2, prev1), beam_limit);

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

        // If full lattice reached nothing (e.g. unfinished trailing odd key like `nih` in Pure
        // mode, or `jttm` + `t`), query prefix-of-last-syllable matches!
        if results.is_empty() && n >= 3 && compact.bytes[n - 1].is_ascii_lowercase() {
            let tail_cands = self.trailing_initial_candidates(&compact, (prev2, prev1), config, limit);
            for c in tail_cands {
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

        let syls = self
            .map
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
                let tail_is_syllable = !self
                    .map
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
        let last_token_had_aux = chain[k - 1].aux_len > 0 && !chain[k - 1].forced_single;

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
        let w = (weight.max(0) as f64) + 1.0;
        let total = self.lexicon.text_weight(text).max(w);
        let emit = (w / total).max(1.0 / EMIT_GUARD);
        let lex_prior = (w / 1e8).max(1e-12);
        let base = BETA_EMIT * emit.ln() + BETA_LEX * lex_prior.ln()
            - GAMMA_WORD
            - RANK_PENALTY * (ordinal.max(1) as f64).ln();
        if self.model.is_some() {
            base
        } else {
            // Without an n-gram model, rely cleanly on frequency + multi-char word preference.
            w.ln() + (k as f64 - 1.0) * 2.5 - 0.1 * (ordinal as f64)
        }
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

    fn edge_score_with_context(&self, edge: &LatticeEdge, mut prev2: u32, mut prev1: u32) -> f64 {
        let mut s = edge.prior;
        for &cp in &edge.scalars {
            s += self.char_logp(prev2, prev1, cp);
            prev2 = prev1;
            prev1 = cp;
        }
        s
    }

    fn beam_search(
        &self,
        edges_from: &[Vec<LatticeEdge>],
        n: usize,
        raw_len: usize,
        context: (u32, u32),
        limit: usize,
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
            // Cap per-(end) expansion from head edges so keeping 200 homophones for
            // direct paging / aux-filter never slows down sentence beam search.
            let mut per_end_count: std::collections::HashMap<usize, usize> =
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
                let cnt = per_end_count.entry(edge.end).or_insert(0);
                if *cnt >= 24 {
                    continue;
                }
                *cnt += 1;
                for (back_idx, pred) in preds.iter().enumerate() {
                    let mut p2 = pred.prev2;
                    let mut p1 = pred.prev1;
                    let mut sc = pred.score + edge.prior;
                    for &cp in &edge.scalars {
                        sc += self.char_logp(p2, p1, cp);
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

        if nodes[n].is_empty() {
            return Vec::new();
        }

        let delta4 = self.delta4.as_deref();
        let word_lm = self.word_lm.as_deref();
        let cache = self
            .cache_lm
            .as_deref()
            .filter(|_| cache_lm::enabled())
            .map(|c| c.lock().unwrap_or_else(|e| e.into_inner()));

        // Score finalists with EOS + Delta4 + CacheLm.
        let mut finalists: Vec<(f64, SpCandidate)> = Vec::with_capacity(nodes[n].len());
        for idx in 0..nodes[n].len() {
            let mut edges_rev: Vec<&LatticeEdge> = Vec::new();
            let mut cur_pos = n;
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
            let node = &nodes[n][idx];
            let mut total_score = node.score + self.char_logp(node.prev2, node.prev1, CP_EOS);
            if let Some(d4) = delta4 {
                total_score += d4.score(&text);
            }
            if let Some(wlm) = word_lm {
                total_score += wlm.score(&text);
            }
            if let Some(clm) = cache.as_deref() {
                total_score += clm.bonus(&text);
            }
            let source = if edges_rev.len() == 1 {
                CandSource::Smart
            } else {
                CandSource::Sentence
            };
            finalists.push((
                total_score,
                SpCandidate {
                    genuine: text.clone(),
                    text,
                    comment: String::new(),
                    sp_split: sp_parts.join(" "),
                    py_split: py_parts.join(" "),
                    consumed_bytes: raw_len,
                    strip_tail_aux: 0,
                    source,
                    token_lens,
                    quality: total_score,
                    last_token_had_aux: last_had_aux,
                    is_quick_code: false,
                },
            ));
        }

        finalists.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.1.genuine.cmp(&b.1.genuine))
        });
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, cand) in finalists {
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
        let mut scored: Vec<(f64, SpCandidate)> = direct
            .iter()
            .map(|edge| {
                let s = if edge.is_single_char && self.model.is_some() && !edge.abbrev_penalty {
                    self.char_logp(prev2, prev1, edge.scalars[0])
                        + if edge.forced_single { FORCED_SINGLE_BONUS } else { 0.0 }
                } else {
                    self.edge_score_with_context(edge, prev2, prev1)
                };
                let text = edge.text.to_string();
                (
                    s,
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
                    },
                )
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(Ordering::Equal)
                .then_with(|| a.1.genuine.cmp(&b.1.genuine))
        });
        scored.into_iter().map(|(_, c)| c).collect()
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
            .initial_of(byte)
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

    /// Handle unfinished trailing odd key like `nih` (`ni` + initial `h`).
    fn trailing_initial_candidates(
        &self,
        compact: &CompactedInput,
        _context: (u32, u32),
        config: Config,
        limit: usize,
    ) -> Vec<SpCandidate> {
        let n = compact.len();
        if n < 3 || (n % 2) != 1 {
            return Vec::new();
        }
        let mut prefix_syls: Vec<String> = Vec::new();
        let mut sp_parts: Vec<String> = Vec::new();
        let mut token_lens: Vec<usize> = Vec::new();
        let mut pos = 0;
        while pos + 2 <= n - 1 {
            let syls = self.map.pair_syllables(
                compact.bytes[pos],
                compact.bytes[pos + 1],
                config.shuangpin_flykeys,
                config.shuangpin_fuzzy,
            );
            let Some(first) = syls.into_iter().next() else { return Vec::new() };
            prefix_syls.push(first);
            sp_parts.push(format!(
                "{}{}",
                char::from(compact.bytes[pos]),
                char::from(compact.bytes[pos + 1])
            ));
            token_lens.push(compact.raw_span(pos, pos + 2));
            pos += 2;
        }
        let tail = compact.bytes[n - 1];
        let tail_ini = self
            .map
            .initial_of(tail)
            .map_or_else(|| char::from(tail).to_string(), str::to_owned);
        let mut full_query = prefix_syls.join("");
        full_query.push_str(&tail_ini);
        sp_parts.push(char::from(tail).to_string());
        token_lens.push(compact.raw_span(n - 1, n));
        let mut py_parts = prefix_syls;
        py_parts.push(tail_ini);

        let sp_split = sp_parts.join(" ");
        let py_split = py_parts.join(" ");

        self.lexicon
            .lookup(&full_query, limit)
            .into_iter()
            .map(|hit| SpCandidate {
                genuine: hit.text.clone(),
                text: hit.text,
                comment: String::new(),
                sp_split: sp_split.clone(),
                py_split: py_split.clone(),
                consumed_bytes: compact.raw_len,
                strip_tail_aux: 0,
                source: CandSource::Smart,
                token_lens: token_lens.clone(),
                quality: (hit.weight.max(0) as f64 + 1.0).ln(),
                last_token_had_aux: false,
                is_quick_code: false,
            })
            .collect()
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
            out.push(cand);
            if out.len() >= limit {
                return out;
            }
        }

        // Also scan lexicon directly up to 128 entries so rarer 2/3-char words
        // (beyond beam/edge cap) are still surfaced by word_filter.
        let mut syl_groups: Vec<Vec<String>> = Vec::with_capacity(target_chars);
        let bytes = base.as_bytes();
        for i in 0..target_chars {
            let syls = self.map.pair_syllables(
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
            .display(raw_input)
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

    use crate::config::{Config, FuzzyPinyin, InjectPrioritize, ShuangpinMode};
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
}
