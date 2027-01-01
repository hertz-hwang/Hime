//! Moran Aux-Filter Shuangpin mode (`ShuangpinMode::AuxFilter` / `moran_aux`).
//!
//! Mirrors `moran_aux_translator.lua`:
//! - Pure Shuangpin input decodes without inline aux ambiguity.
//! - Trailing 1 or 2 keys are dynamically tested as auxiliary codes against the
//!   head word/character of the preceding Shuangpin prefix (`AuxPosition::Any`,
//!   `First`, or `Last`).
//! - Selecting an aux-matched candidate strips its `strip_tail_aux` trailing
//!   keys from the end of the buffer and consumes its `consumed_bytes` from the
//!   start, allowing seamless word-by-word filtering inside a whole sentence
//!   (e.g. `fuulmouii` → select `辅` → leaves `ulmoui`).
//! - Supports `sentence_priority`, `char_priority` (4-key single char), and
//!   `aux_priority` (sinking an unchanged top candidate by 3 slots with `▾`).

use std::cmp::Ordering;
use std::collections::{HashSet, VecDeque};

use crate::config::{AuxPosition, Config};

use super::assets::AuxDb;
use super::candidate::{CandSource, SpCandidate};
use super::hybrid::HybridEngine;

/// Indicator appended to deferred top candidates under `shuangpin_aux_priority`.
pub const AUX_PRIORITY_INDICATOR: &str = "▾";
/// Default number of slots to sink an unchanged top candidate on 1-key aux.
const AUX_PRIORITY_DEFER: usize = 3;
/// Minimum character length for `sentence_priority` anchoring.
const SENTENCE_PRIORITY_LEN: usize = 4;
/// Number of full-length non-aux phrases allowed ahead of aux-matched words.
const WORD_OVER_CHAR_TOLERANCE: usize = 3;
/// Candidate fetch depth from the pure-SP decoder for aux filtering.
const FUSHAI_FETCH_LIMIT: usize = 240;

/// Session-scoped state for `shuangpin_aux_priority` (输入辅码首选下沉).
#[derive(Debug, Default, Clone)]
pub struct AuxPriorityState {
    pub prev_word: String,
    pub prev_aux: String,
}

impl AuxPriorityState {
    pub fn reset(&mut self) {
        self.prev_word.clear();
        self.prev_aux.clear();
    }
}

/// Stateless translator for `ShuangpinMode::AuxFilter`.
#[derive(Debug, Default, Clone, Copy)]
pub struct FushaiEngine;

impl FushaiEngine {
    pub fn translate(
        engine: &HybridEngine,
        raw_input: &str,
        context: &str,
        config: Config,
        aux_state: Option<&mut AuxPriorityState>,
        limit: usize,
    ) -> Vec<SpCandidate> {
        if raw_input.is_empty() || limit == 0 {
            return Vec::new();
        }
        if engine.is_quanpin() {
            return Self::translate_quanpin(engine, raw_input, context, config, aux_state, limit);
        }
        // Only apply trailing-aux splitting on clean ASCII lowercase input.
        if !raw_input.bytes().all(|b| b.is_ascii_lowercase()) {
            return engine.decode_smart(raw_input, context, config, limit, false);
        }

        let char_code_len = if config.shuangpin_char_priority { 4 } else { 3 };
        let len = raw_input.len();

        let prev_snap = aux_state.as_deref().cloned().unwrap_or_default();
        let mut yielder = AuxYielder::new(config.shuangpin_aux_priority, prev_snap, limit, 1);

        if len <= char_code_len {
            Self::translate_char(engine, raw_input, context, config, &mut yielder);
        } else if len % 2 == 1 {
            Self::translate_odd(engine, raw_input, context, config, &mut yielder);
        } else {
            Self::translate_even(engine, raw_input, context, config, &mut yielder);
        }

        let (results, next_state) = yielder.finish();
        if let Some(state) = aux_state {
            if config.shuangpin_aux_priority {
                *state = next_state;
            } else {
                state.reset();
            }
        }
        results
    }

    fn translate_char(
        engine: &HybridEngine,
        raw_input: &str,
        context: &str,
        config: Config,
        yielder: &mut AuxYielder,
    ) {
        if raw_input.len() <= 2 {
            let cands = engine.decode_smart(raw_input, context, config, FUSHAI_FETCH_LIMIT, false);
            yielder.push_all(cands);
            return;
        }
        let sp = &raw_input[..2];
        let aux = &raw_input[2..];
        let aux_cands = Self::translate_with_aux(engine, sp, aux, context, config);

        // If no single character matched `aux`, fall back to 2-char nonaux phrases
        // when `sentence_priority` is enabled (e.g. `mal` -> `ma'l` words).
        if config.shuangpin_sentence_priority
            && aux_cands.first().is_none_or(|c| c.strip_tail_aux == 0)
        {
            let nonaux = engine.decode_smart(raw_input, context, config, 64, false);
            for cand in nonaux {
                if cand.genuine.chars().count() == 2 {
                    yielder.push(cand);
                }
            }
        }
        yielder.push_all(aux_cands);
    }

    fn translate_odd(
        engine: &HybridEngine,
        raw_input: &str,
        context: &str,
        config: Config,
        yielder: &mut AuxYielder,
    ) {
        let len = raw_input.len();
        let sp = &raw_input[..len - 1];
        let aux = &raw_input[len - 1..];
        let mut aux_cands: VecDeque<SpCandidate> =
            Self::translate_with_aux(engine, sp, aux, context, config).into();

        let has_2char_aux_head = aux_cands
            .front()
            .is_some_and(|c| c.strip_tail_aux > 0 && c.genuine.chars().count() == 2);

        let want_sentence = config.shuangpin_sentence_priority
            && (len > 5 || (len == 5 && !has_2char_aux_head));

        if want_sentence {
            let nonaux = engine.decode_smart(raw_input, context, config, 16, false);
            if let Some(first) = nonaux
                .into_iter()
                .find(|c| c.genuine.chars().count() >= SENTENCE_PRIORITY_LEN)
            {
                yielder.push(first);
            } else if let Some(pos) = aux_cands.iter().position(|c| {
                c.strip_tail_aux == 0 && c.genuine.chars().count() >= SENTENCE_PRIORITY_LEN
            }) {
                if let Some(sent) = aux_cands.remove(pos) {
                    yielder.push(sent);
                }
            }
        }

        if yielder.emitted_count() > 0
            && aux_cands.front().is_some_and(|c| c.source == CandSource::Sentence)
        {
            aux_cands.pop_front();
        }

        for cand in aux_cands {
            yielder.push(cand);
        }
    }

    fn translate_even(
        engine: &HybridEngine,
        raw_input: &str,
        context: &str,
        config: Config,
        yielder: &mut AuxYielder,
    ) {
        let len = raw_input.len();
        let target_chars = len / 2;
        let sp = &raw_input[..len - 2];
        let aux = &raw_input[len - 2..];

        let mut nonaux: VecDeque<SpCandidate> =
            engine.decode_smart(raw_input, context, config, FUSHAI_FETCH_LIMIT, false).into();
        let mut aux_cands: VecDeque<SpCandidate> =
            Self::translate_with_aux(engine, sp, aux, context, config).into();

        // 1. Anchor full-length sentence at #1 when `sentence_priority` is enabled.
        if config.shuangpin_sentence_priority {
            if let Some(front) = nonaux.front() {
                let c_len = front.genuine.chars().count();
                if c_len >= SENTENCE_PRIORITY_LEN && c_len == target_chars {
                    if let Some(sent) = nonaux.pop_front() {
                        yielder.push(sent);
                    }
                    if aux_cands.front().is_some_and(|c| c.source == CandSource::Sentence) {
                        aux_cands.pop_front();
                    }
                }
            }
        }

        // 2. Compete up to `WORD_OVER_CHAR_TOLERANCE` full-length nonaux phrases
        //    against the top aux-matched candidate (adaptive per-char quality sort).
        let mut pool: Vec<SpCandidate> = Vec::with_capacity(WORD_OVER_CHAR_TOLERANCE + 1);
        while pool.len() < WORD_OVER_CHAR_TOLERANCE {
            let take = nonaux.front().is_some_and(|c| {
                c.source == CandSource::Smart && c.genuine.chars().count() == target_chars
            });
            if take {
                if let Some(c) = nonaux.pop_front() {
                    pool.push(c);
                }
            } else {
                break;
            }
        }
        if aux_cands.front().is_some_and(|c| c.strip_tail_aux > 0) {
            if let Some(c) = aux_cands.pop_front() {
                pool.push(c);
            }
        }
        pool.sort_by(|a, b| {
            let qa = a.quality / (a.genuine.chars().count().max(1) as f64);
            let qb = b.quality / (b.genuine.chars().count().max(1) as f64);
            qb.partial_cmp(&qa).unwrap_or(Ordering::Equal)
        });
        yielder.push_all(pool);

        // 3. Emit remaining aux-matched candidates.
        while aux_cands.front().is_some_and(|c| c.strip_tail_aux > 0) {
            if let Some(c) = aux_cands.pop_front() {
                yielder.push(c);
            }
        }

        // 4. Emit remaining non-aux candidates.
        for cand in nonaux {
            yielder.push(cand);
        }
    }

    fn translate_with_aux(
        engine: &HybridEngine,
        sp: &str,
        aux: &str,
        context: &str,
        config: Config,
    ) -> Vec<SpCandidate> {
        let base = engine.decode_smart(sp, context, config, FUSHAI_FETCH_LIMIT, false);
        if aux.is_empty() {
            return base;
        }
        let aux_db = &engine.assets.shared.aux;
        let aux_bytes = aux.as_bytes();
        let mut matched = Vec::new();
        let mut unmatched = Vec::new();
        for mut cand in base {
            if candidate_matches_aux(aux_db, &cand, aux_bytes, config.shuangpin_aux_position) {
                cand.comment = aux.to_owned();
                cand.strip_tail_aux = aux_bytes.len();
                cand.source = CandSource::AuxMatched;
                matched.push(cand);
            } else {
                unmatched.push(cand);
            }
        }
        matched.extend(unmatched);
        matched
    }

    fn translate_quanpin(
        engine: &HybridEngine,
        raw_input: &str,
        context: &str,
        config: Config,
        aux_state: Option<&mut AuxPriorityState>,
        limit: usize,
    ) -> Vec<SpCandidate> {
        if !raw_input
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'`')
        {
            return engine.decode_smart(raw_input, context, config, limit, false);
        }

        if !raw_input.contains('`') {
            let mut cands = engine.decode_smart(raw_input, context, config, limit.max(64), false);
            if let Some(state) = aux_state {
                if config.shuangpin_aux_priority {
                    if let Some(top) = cands.first() {
                        state.prev_word = top.genuine.clone();
                        state.prev_aux.clear();
                    } else {
                        state.reset();
                    }
                } else {
                    state.reset();
                }
            }
            cands.truncate(limit);
            return cands;
        }

        let Some((py_part, aux_part)) = raw_input.rsplit_once('`') else {
            return engine.decode_smart(raw_input, context, config, limit, false);
        };
        if py_part.is_empty()
            || py_part.contains('`')
            || aux_part.len() > 2
            || !aux_part.bytes().all(|b| b.is_ascii_lowercase())
        {
            return engine.decode_smart(raw_input, context, config, limit, false);
        }

        // Trailing bare `` ` `` (`fuzhumoshi\``): preserve `aux_state` untouched and
        // allow selecting from `py_part` while stripping the trailing `` ` ``.
        if aux_part.is_empty() {
            let mut cands = engine.decode_smart(py_part, context, config, limit.max(64), false);
            for cand in &mut cands {
                cand.strip_tail_aux = 1;
            }
            cands.truncate(limit);
            return cands;
        }

        let prev_snap = aux_state.as_deref().cloned().unwrap_or_default();
        let mut yielder = AuxYielder::new(config.shuangpin_aux_priority, prev_snap, limit, 2);

        let base = engine.decode_smart(py_part, context, config, FUSHAI_FETCH_LIMIT, false);
        let strip_len = 1 + aux_part.len();

        let sentence_anchor = if config.shuangpin_sentence_priority {
            base.first()
                .filter(|c| {
                    c.consumed_bytes == py_part.len()
                        && c.genuine.chars().count() >= SENTENCE_PRIORITY_LEN
                })
                .cloned()
                .map(|mut c| {
                    c.strip_tail_aux = strip_len;
                    c
                })
        } else {
            None
        };

        let aux_db = &engine.assets.shared.aux;
        let aux_bytes = aux_part.as_bytes();
        let mut matched = Vec::new();
        let mut unmatched = Vec::new();
        for mut cand in base {
            if candidate_matches_aux(aux_db, &cand, aux_bytes, config.shuangpin_aux_position) {
                cand.comment = aux_part.to_owned();
                cand.strip_tail_aux = strip_len;
                cand.source = CandSource::AuxMatched;
                matched.push(cand);
            } else {
                unmatched.push(cand);
            }
        }

        if config.shuangpin_char_priority && aux_part.len() == 2 {
            let mut singles = Vec::new();
            let mut multis = Vec::new();
            for cand in matched {
                if cand.genuine.chars().count() == 1 {
                    singles.push(cand);
                } else {
                    multis.push(cand);
                }
            }
            singles.extend(multis);
            matched = singles;
        }

        if let Some(anchor) = sentence_anchor {
            yielder.push(anchor);
        }
        yielder.push_all(matched);
        yielder.push_all(unmatched);

        let (results, next_state) = yielder.finish();
        if let Some(state) = aux_state {
            if config.shuangpin_aux_priority {
                *state = next_state;
            } else {
                state.reset();
            }
        }
        results
    }
}

/// Match a pure-SP candidate against a 1- or 2-letter auxiliary code according
/// to `moran_aux_translator.lua`'s `candidate_match`.
pub fn candidate_matches_aux(
    aux_db: &AuxDb,
    cand: &SpCandidate,
    aux: &[u8],
    position: AuxPosition,
) -> bool {
    if cand.source != CandSource::Smart || cand.genuine.is_empty() || aux.is_empty() {
        return false;
    }
    let mut chars = cand.genuine.chars();
    let Some(first) = chars.next() else { return false };
    let mut word_len = 1usize;
    let mut last = first;
    for ch in chars {
        last = ch;
        word_len += 1;
    }

    match position {
        AuxPosition::First => aux_db.matches_prefix(first, aux),
        AuxPosition::Last => aux_db.matches_prefix(last, aux),
        AuxPosition::Any => {
            if aux_db.matches_prefix(first, aux)
                || (word_len > 1 && aux_db.matches_prefix(last, aux))
            {
                return true;
            }
            if aux.len() == 2 && word_len > 1 {
                let a1 = aux[0];
                let a2 = aux[1];
                return (aux_db.matches_any_aux_char(first, a1)
                    && aux_db.matches_any_aux_char(last, a2))
                    || (aux_db.matches_any_aux_char(first, a2)
                        && aux_db.matches_any_aux_char(last, a1));
            }
            false
        }
    }
}

/// Yielder implementing deduplication and `shuangpin_aux_priority` deferral.
struct AuxYielder {
    enable_defer: bool,
    prev: AuxPriorityState,
    limit: usize,
    one_aux_strip: usize,
    out: Vec<SpCandidate>,
    seen: HashSet<String>,
    deferred: Option<(usize, SpCandidate)>,
    next_state: AuxPriorityState,
    recorded_top: bool,
}

impl AuxYielder {
    fn new(
        enable_defer: bool,
        prev: AuxPriorityState,
        limit: usize,
        one_aux_strip: usize,
    ) -> Self {
        Self {
            enable_defer,
            prev,
            limit,
            one_aux_strip,
            out: Vec::with_capacity(limit.min(64)),
            seen: HashSet::new(),
            deferred: None,
            next_state: AuxPriorityState::default(),
            recorded_top: false,
        }
    }

    fn emitted_count(&self) -> usize {
        self.out.len()
    }

    fn push_all(&mut self, cands: impl IntoIterator<Item = SpCandidate>) {
        for c in cands {
            self.push(c);
            if self.out.len() >= self.limit {
                break;
            }
        }
    }

    fn push(&mut self, mut cand: SpCandidate) {
        if self.out.len() >= self.limit {
            return;
        }
        if !self.seen.insert(cand.genuine.clone()) {
            return;
        }

        // Check `moran/aux_priority`: if top candidate (or any aux-matched
        // candidate) matches the previous top word with 1 newly added aux
        // letter, mark it with `▾` and sink it by `AUX_PRIORITY_DEFER` slots.
        if self.enable_defer
            && self.deferred.is_none()
            && (self.out.is_empty() || cand.strip_tail_aux > 0)
            && cand.strip_tail_aux == self.one_aux_strip
            && self.prev.prev_aux.is_empty()
            && !self.prev.prev_word.is_empty()
            && cand.genuine == self.prev.prev_word
        {
            cand.comment.push_str(AUX_PRIORITY_INDICATOR);
            self.deferred = Some((AUX_PRIORITY_DEFER, cand));
            return;
        }

        self.emit_now(cand);

        if let Some((remaining, _)) = self.deferred.as_mut() {
            if *remaining > 1 {
                *remaining -= 1;
            } else if let Some((_, def_cand)) = self.deferred.take() {
                if self.out.len() < self.limit {
                    self.emit_now(def_cand);
                }
            }
        }
    }

    fn emit_now(&mut self, cand: SpCandidate) {
        if !self.recorded_top {
            self.recorded_top = true;
            self.next_state.prev_word = cand.genuine.clone();
            self.next_state.prev_aux = if cand.strip_tail_aux > 0 {
                cand.comment
                    .trim_end_matches(AUX_PRIORITY_INDICATOR)
                    .to_owned()
            } else {
                String::new()
            };
        }
        self.out.push(cand);
    }

    fn finish(mut self) -> (Vec<SpCandidate>, AuxPriorityState) {
        if let Some((_, def_cand)) = self.deferred.take() {
            if self.out.len() < self.limit {
                self.emit_now(def_cand);
            }
        }
        (self.out, self.next_state)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use crate::config::{AuxPosition, CodeType, Config, ShuangpinMode};
    use crate::pinyin::{DoublePinyin, PinyinLexicon};

    use super::*;
    use crate::shuangpin::assets::{AuxDb, FixedDict, SharedTables, ShuangpinAssets};

    fn zrm_map() -> DoublePinyin {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../data/schemes/zrmpy/shuangpin.toml");
        DoublePinyin::load(&p).expect("load zrmpy")
    }

    fn fushai_engine() -> HybridEngine {
        let lex = PinyinLexicon::parse(
            "\
和\the\t50000
喝\the\t12000
何\the\t20000
核\the\t15000
好\thao\t45000
号\thao\t20000
浩\thao\t10000
辅\tfu\t8000
夫\tfu\t20000
副\tfu\t18000
服\tfu\t25000
助\tzhu\t18000
辅助\tfuzhu\t22000
筛\tshai\t6000
模\tmo\t15000
式\tshi\t18000
模式\tmoshi\t25000
吃\tchi\t20000
饭\tfan\t22000
吃饭\tchifan\t30000
迟缓\tchihuan\t10000
痴呆\tchidai\t5000
",
        );
        let aux = AuxDb::parse(
            "\
和\thk\t禾口
喝\tkh\t口曷
何\trk\t亻可
核\tmh\t木亥
好\tnz\t女子
号\tkq\t口丂
浩\tdg\t氵告
辅\tif\t车甫
夫\tar\t二人
副\tad\t一刂
服\tyy\t月𠬝
助\tql\t且力
筛\tzs\t竹师
吃\tkq\t口乞
饭\tuf\t饣反
",
        );
        let shared = Arc::new(SharedTables { aux, ..SharedTables::default() });
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(FixedDict::default()));
        HybridEngine::new(zrm_map(), Arc::new(lex), None, None, None, None, assets)
    }

    #[test]
    fn single_char_aux_filter_and_char_priority() {
        let eng = fushai_engine();
        let mut cfg = Config::default();
        cfg.shuangpin_mode = ShuangpinMode::AuxFilter;
        cfg.shuangpin_aux_priority = false;

        // 3-key `hek`: `喝` (`kh`) matches `k`, strips 1 tail aux, consumes 2 SP bytes.
        let c3 = FushaiEngine::translate(&eng, "hek", "", cfg, None, 20);
        assert_eq!(c3[0].text, "喝");
        assert_eq!(c3[0].consumed_bytes, 2);
        assert_eq!(c3[0].strip_tail_aux, 1);
        assert_eq!(c3[0].comment, "k");

        // 4-key `char_priority = true`: `hknz` -> `好` (`nz`), strips 2 tail aux.
        cfg.shuangpin_char_priority = true;
        let c4 = FushaiEngine::translate(&eng, "hknz", "", cfg, None, 20);
        assert_eq!(c4[0].text, "好");
        assert_eq!(c4[0].consumed_bytes, 2);
        assert_eq!(c4[0].strip_tail_aux, 2);
        assert_eq!(c4[0].comment, "nz");
    }

    #[test]
    fn sentence_head_odd_aux_and_cross_char_word_aux() {
        let eng = fushai_engine();
        let mut cfg = Config::default();
        cfg.shuangpin_mode = ShuangpinMode::AuxFilter;
        cfg.shuangpin_aux_priority = false;

        // `fuulmouii` (`fu ul mo ui` + `i` aux for `辅`):
        // With `sentence_priority = false`, `辅` jumps straight to #1!
        cfg.shuangpin_sentence_priority = false;
        let c_no_sp = FushaiEngine::translate(&eng, "fuulmouii", "", cfg, None, 20);
        assert_eq!(c_no_sp[0].text, "辅");
        assert_eq!(c_no_sp[0].consumed_bytes, 2);
        assert_eq!(c_no_sp[0].strip_tail_aux, 1);
        assert_eq!(c_no_sp[0].comment, "i");

        // With `sentence_priority = true`, the 4-char sentence stays #1 and `辅` is #2!
        cfg.shuangpin_sentence_priority = true;
        let c_sp = FushaiEngine::translate(&eng, "fuulmouii", "", cfg, None, 20);
        assert_eq!(c_sp[0].genuine.chars().count(), 4);
        assert_eq!(c_sp[1].text, "辅");
        assert_eq!(c_sp[1].strip_tail_aux, 1);

        // Even 2-char cross-character word aux (`iifjku` and reversed `iifjuk` -> `吃饭`).
        let c_ku = FushaiEngine::translate(&eng, "iifjku", "", cfg, None, 20);
        assert_eq!(c_ku[0].text, "吃饭");
        assert_eq!(c_ku[0].consumed_bytes, 4);
        assert_eq!(c_ku[0].strip_tail_aux, 2);
        let c_uk = FushaiEngine::translate(&eng, "iifjuk", "", cfg, None, 20);
        assert_eq!(c_uk[0].text, "吃饭");
        assert_eq!(c_uk[0].strip_tail_aux, 2);

        // `AuxPosition::First` vs `AuxPosition::Last`.
        cfg.shuangpin_aux_position = AuxPosition::First;
        assert!(FushaiEngine::translate(&eng, "iifjk", "", cfg, None, 20)[0].text == "吃饭");
        assert_ne!(FushaiEngine::translate(&eng, "iifju", "", cfg, None, 20)[0].strip_tail_aux, 1);
        cfg.shuangpin_aux_position = AuxPosition::Last;
        assert_eq!(FushaiEngine::translate(&eng, "iifju", "", cfg, None, 20)[0].text, "吃饭");
        assert_eq!(FushaiEngine::translate(&eng, "iifju", "", cfg, None, 20)[0].strip_tail_aux, 1);
    }

    #[test]
    fn aux_priority_sinks_unchanged_top_candidate_with_marker() {
        let eng = fushai_engine();
        let mut cfg = Config::default();
        cfg.shuangpin_mode = ShuangpinMode::AuxFilter;
        cfg.shuangpin_aux_priority = true;

        let mut state = AuxPriorityState::default();
        // Step 1: `he` -> `和` is #1 (`hk`).
        let c2 = FushaiEngine::translate(&eng, "he", "", cfg, Some(&mut state), 20);
        assert_eq!(c2[0].text, "和");
        assert_eq!(state.prev_word, "和");
        assert_eq!(state.prev_aux, "");

        // Step 2: `heh` -> `和` matches `h`, so `aux_priority` sinks `和` with `"h▾"`!
        let c3 = FushaiEngine::translate(&eng, "heh", "", cfg, Some(&mut state), 20);
        assert_ne!(c3[0].text, "和", "expected 和 to be deferred, got {:?}", c3.iter().map(|c| (&c.text, &c.comment)).collect::<Vec<_>>());
        let he = c3.iter().find(|c| c.text == "和").expect("和 still present");
        assert_eq!(he.comment, format!("h{AUX_PRIORITY_INDICATOR}"));
    }

    fn quanpin_fushai_engine() -> HybridEngine {
        let lex = PinyinLexicon::parse(
            "\
和\the\t50000
喝\the\t12000
何\the\t20000
核\the\t15000
好\thao\t45000
号\thao\t20000
浩\thao\t10000
辅\tfu\t8000
夫\tfu\t20000
副\tfu\t18000
服\tfu\t25000
数\tshu\t18000
模\tmo\t15000
式\tshi\t18000
模式\tmoshi\t25000
吃\tchi\t20000
饭\tfan\t22000
吃饭\tchifan\t30000
",
        );
        let aux = AuxDb::parse(
            "\
和\thk\t禾口
喝\tkh\t口曷
何\trk\t亻可
核\tmh\t木亥
好\tnz\t女子
号\tkq\t口丂
浩\tdg\t氵告
辅\tif\t车甫
夫\tar\t二人
副\tad\t一刂
服\tyy\t月𠬝
数\tmw\t米攵
吃\tkq\t口乞
饭\tuf\t饣反
",
        );
        let shared = Arc::new(SharedTables { aux, ..SharedTables::default() });
        let assets = ShuangpinAssets::from_parts(shared, Arc::new(FixedDict::default()));
        HybridEngine::new_quanpin(Arc::new(lex), None, None, None, None, assets)
    }

    #[test]
    fn quanpin_fushai_single_sentence_cross_char_and_aux_priority() {
        let eng = quanpin_fushai_engine();
        let mut cfg = Config::default();
        cfg.code_type = CodeType::Quanpin;
        cfg.shuangpin_mode = ShuangpinMode::AuxFilter;
        cfg.shuangpin_aux_priority = false;

        // 1. Single char `he`k` -> `喝` (`kh`), consumes 2 bytes (`he`), strips 2 bytes (`` `k ``).
        let c1 = FushaiEngine::translate(&eng, "he`k", "", cfg, None, 20);
        assert_eq!(c1[0].text, "喝");
        assert_eq!(c1[0].consumed_bytes, 2);
        assert_eq!(c1[0].strip_tail_aux, 2);
        assert_eq!(c1[0].comment, "k");

        // 2. 2-aux single char + `char_priority`: `hao`nz` -> `好`.
        cfg.shuangpin_char_priority = true;
        let c2 = FushaiEngine::translate(&eng, "hao`nz", "", cfg, None, 20);
        assert_eq!(c2[0].text, "好");
        assert_eq!(c2[0].consumed_bytes, 3);
        assert_eq!(c2[0].strip_tail_aux, 3);

        // 3. Sentence head odd aux: `fushumoshi`i` -> `辅` with sentence_priority=false,
        //    or 4-char sentence #1 and `辅` #2 with sentence_priority=true!
        cfg.shuangpin_sentence_priority = false;
        let c_no_sp = FushaiEngine::translate(&eng, "fushumoshi`i", "", cfg, None, 20);
        assert_eq!(c_no_sp[0].text, "辅");
        assert_eq!(c_no_sp[0].consumed_bytes, 2);
        assert_eq!(c_no_sp[0].strip_tail_aux, 2);

        cfg.shuangpin_sentence_priority = true;
        let c_sp = FushaiEngine::translate(&eng, "fushumoshi`i", "", cfg, None, 20);
        assert_eq!(c_sp[0].genuine.chars().count(), 4);
        assert_eq!(c_sp[0].strip_tail_aux, 2);
        assert_eq!(c_sp[1].text, "辅");

        // 4. Cross-character word aux (`chifan`ku` & `chifan`uk` -> `吃饭`).
        let c_ku = FushaiEngine::translate(&eng, "chifan`ku", "", cfg, None, 20);
        assert_eq!(c_ku[0].text, "吃饭");
        assert_eq!(c_ku[0].consumed_bytes, 6);
        assert_eq!(c_ku[0].strip_tail_aux, 3);
        let c_uk = FushaiEngine::translate(&eng, "chifan`uk", "", cfg, None, 20);
        assert_eq!(c_uk[0].text, "吃饭");
        assert_eq!(c_uk[0].strip_tail_aux, 3);

        // `AuxPosition::First` vs `AuxPosition::Last`.
        cfg.shuangpin_aux_position = AuxPosition::First;
        assert_eq!(FushaiEngine::translate(&eng, "chifan`k", "", cfg, None, 20)[0].text, "吃饭");
        assert_ne!(FushaiEngine::translate(&eng, "chifan`u", "", cfg, None, 20)[0].strip_tail_aux, 2);
        cfg.shuangpin_aux_position = AuxPosition::Last;
        assert_eq!(FushaiEngine::translate(&eng, "chifan`u", "", cfg, None, 20)[0].text, "吃饭");

        // 5. `aux_priority`: `he` -> `he`` -> `he`h` sinks `和` with `h▾`!
        cfg.shuangpin_aux_position = AuxPosition::Any;
        cfg.shuangpin_aux_priority = true;
        let mut state = AuxPriorityState::default();
        let s1 = FushaiEngine::translate(&eng, "he", "", cfg, Some(&mut state), 20);
        assert_eq!(s1[0].text, "和");
        let _ = FushaiEngine::translate(&eng, "he`", "", cfg, Some(&mut state), 20);
        assert_eq!(state.prev_word, "和");
        let s3 = FushaiEngine::translate(&eng, "he`h", "", cfg, Some(&mut state), 20);
        assert_ne!(s3[0].text, "和");
        let he = s3.iter().find(|c| c.text == "和").expect("和 still present");
        assert_eq!(he.comment, format!("h{AUX_PRIORITY_INDICATOR}"));
    }
}
