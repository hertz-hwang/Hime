//! The engine facade for 形码整句 (whole-sentence shape codes).
//!
//! [`SentenceEngine`] owns the two loaded resources a sentence scheme needs —
//! the HFNGMF n-gram model (see [`crate::ngram`]) and the shape-code word graph
//! (see [`super::lexicon`]) — and answers an encoding with whole-sentence
//! candidates by running [`super::decoder`] over the two. It is built once at
//! scheme-load time and shared across sessions behind an `Arc`; decoding is
//! stateless, so one engine is safe to call from every thread (AGENTS.md §1).
//!
//! [`SentenceTranslator`] adapts the engine to the [`Translator`] role, so a
//! sentence scheme plugs the same candidate pipeline the rest of the engine
//! uses: [`Session`](crate::session::Session) lists, pages and commits the
//! sentences exactly like table words.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;

use super::decoder::{SentenceCandidate, SentenceDecoder};
use super::lexicon::SentenceLexicon;
use crate::ngram::NgramModel;
use crate::translator::Translator;
use crate::types::Candidate;
use crate::user_ngram::UserNgram;

/// One early-commit prefix as the calibration diagnostic sees it: the text,
/// its posterior `share` over the decode pool, and the boundary facts the
/// auto-commit state machine gates on (see [`SentenceEngine::evidence_for_calibration`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationPrefix {
    pub text: String,
    /// Probability mass of this prefix over the whole pool.
    pub share: f64,
    /// Every pool path agrees a word ends exactly here.
    pub boundary_closed: bool,
    pub text_char_count: usize,
    /// Raw (key) length the prefix covers.
    pub raw_length: usize,
}

/// Why a sentence engine could not be built from its two files.
#[derive(Debug)]
pub enum SentenceModelError {
    /// The `.hng` model could not be read or was not a valid HFNGMF v1 file.
    Model(crate::ngram::LoadError),
    /// The sentence table could not be read.
    Table(std::io::Error),
}

impl fmt::Display for SentenceModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "sentence model: {e}"),
            Self::Table(e) => write!(f, "sentence table: {e}"),
        }
    }
}

impl std::error::Error for SentenceModelError {}

impl From<crate::ngram::LoadError> for SentenceModelError {
    fn from(e: crate::ngram::LoadError) -> Self {
        Self::Model(e)
    }
}

impl From<std::io::Error> for SentenceModelError {
    fn from(e: std::io::Error) -> Self {
        Self::Table(e)
    }
}

/// The loaded whole-sentence model and word graph, shared behind an `Arc`.
#[derive(Debug)]
pub struct SentenceEngine {
    model: NgramModel,
    lexicon: SentenceLexicon,
    /// The learned per-user model, when the scheme declares
    /// `user_ngram = true`. Its counts only re-rank generated sentence paths;
    /// dictionary entries keep table order (SPEC §7.7).
    user: Option<Arc<UserNgram>>,
    /// The optional char 4-gram delta table, fused into generated sentence
    /// paths only (SPEC §7.3 keeps table entries un-reordered). Absent → the
    /// decoder's own order, bit-identical to the baseline.
    delta4: Option<Arc<crate::delta4::Delta4>>,
    /// The optional HFNGMF v2 word-level n-gram model (`.hwng`), fused into
    /// generated sentence paths only (SPEC §7.3 keeps table entries untouched).
    word_lm: Option<Arc<crate::word_lm::WordNgramModel>>,
}

impl SentenceEngine {
    /// Assemble from already-loaded parts.
    pub fn new(model: NgramModel, lexicon: SentenceLexicon) -> Self {
        Self { model, lexicon, user: None, delta4: None, word_lm: None }
    }

    /// Attach the char 4-gram delta table (or drop it with `None`), used to
    /// re-rank generated sentence paths (SPEC §7.3 leaves table entries
    /// untouched).
    #[must_use]
    pub fn with_delta4(mut self, delta4: Option<Arc<crate::delta4::Delta4>>) -> Self {
        self.delta4 = delta4;
        self
    }

    /// Attach the word-level n-gram model (or drop it with `None`), used to
    /// re-rank generated sentence paths (SPEC §7.3 leaves table entries
    /// untouched).
    #[must_use]
    pub fn with_word_lm(mut self, word_lm: Option<Arc<crate::word_lm::WordNgramModel>>) -> Self {
        self.word_lm = word_lm;
        self
    }

    /// Attach the learned user model (or drop it with `None`). Shared, so one
    /// loaded model serves every session.
    #[must_use]
    pub fn with_user_ngram(mut self, user: Option<Arc<UserNgram>>) -> Self {
        self.user = user;
        self
    }

    /// The attached user model, if any.
    #[must_use]
    pub fn user_ngram(&self) -> Option<&Arc<UserNgram>> {
        self.user.as_ref()
    }

    /// Load the `.hng` model and the sentence table (the same `候选\t编码`
    /// layout as a scheme table) from disk.
    pub fn load(
        model_path: impl AsRef<Path>,
        table_path: impl AsRef<Path>,
    ) -> Result<Self, SentenceModelError> {
        let model = NgramModel::load(model_path)?;
        let lexicon = SentenceLexicon::load(table_path)?;
        Ok(Self { model, lexicon, user: None, delta4: None, word_lm: None })
    }

    /// Whole-sentence candidates for `code`, best first. `context` is the text
    /// left of the cursor, used only as model history. Applies the reference default
    /// 单字重码组句 (`allow_duplicate_single` on).
    #[must_use]
    pub fn decode(&self, code: &str, context: &str) -> Vec<SentenceCandidate> {
        SentenceDecoder::decode_with_models_policy(
            &self.model,
            &self.lexicon,
            self.user.as_deref(),
            self.delta4.as_deref(),
            self.word_lm.as_deref(),
            code,
            context,
            true,
            false,
        )
    }

    /// Whole-sentence candidates for `code` plus the early-commit evidence the
    /// probabilistic auto-commit consumes (SPEC §7.6). The decode is identical
    /// to [`Self::decode`]; only the prefix-maturity evidence is extra.
    #[must_use]
    pub(crate) fn decode_with_evidence(
        &self,
        code: &str,
        context: &str,
    ) -> super::decoder::SentenceDecode {
        SentenceDecoder::decode_with_evidence(
            &self.model,
            &self.lexicon,
            self.user.as_deref(),
            self.delta4.as_deref(),
            self.word_lm.as_deref(),
            code,
            context,
            true,
        )
    }

    /// The word graph, for the auto-commit's "can the keys still be covered
    /// completely" check (SPEC §7.6).
    #[must_use]
    pub(crate) fn lexicon(&self) -> &SentenceLexicon {
        &self.lexicon
    }

    /// The early-commit evidence one decode of `code` yields, for calibration
    /// diagnostics (Gate G2's ECE): the same population the auto-commit state
    /// machine gates on, with each prefix's posterior `share` and closed
    /// boundary. Read-only; the decode itself is identical to [`Self::decode`].
    #[must_use]
    pub fn evidence_for_calibration(&self, code: &str, context: &str) -> Vec<CalibrationPrefix> {
        let decoded = self.decode_with_evidence(code, context);
        decoded
            .evidence
            .prefixes
            .into_iter()
            .map(|prefix| CalibrationPrefix {
                text: prefix.text,
                share: prefix.share,
                boundary_closed: prefix.boundary_closed,
                text_char_count: prefix.text_char_count,
                raw_length: prefix.raw_length,
            })
            .collect()
    }

    /// The complete code a text carries in the sentence table, for 反查
    /// (SPEC §8.3); `None` when the table has no such entry.
    #[must_use]
    pub fn code_for(&self, text: &str) -> Option<&str> {
        self.lexicon.code_for(text)
    }

    /// Whether the word graph is empty; an empty engine decodes to nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lexicon.is_empty()
    }

    /// Whether a char 4-gram delta table is fused into generated sentence
    /// paths (SPEC §7.3), the engine half of the preferences 模型 page's delta
    /// readout.
    #[must_use]
    pub fn has_delta4(&self) -> bool {
        self.delta4.is_some()
    }

    /// Whether a word-level n-gram model (`.hwng`) is fused into generated
    /// sentence paths (SPEC §7.3).
    #[must_use]
    pub fn has_word_lm(&self) -> bool {
        self.word_lm.is_some()
    }

    /// What the preferences page shows about the word graph (README of the
    /// decoded table): edges, generated word edges, whether the generated
    /// `<table>.words` sidecar was the source, and whether the graph carries
    /// the word-level association term (plan Phase 2 item 2).
    #[must_use]
    pub fn lexicon_status(&self) -> LexiconStatus {
        LexiconStatus {
            // A status exists only for a whole-sentence engine, so its graph is
            // by construction the candidate source.
            active: true,
            entries: self.lexicon.entry_count(),
            word_edges: self.lexicon.word_edge_count(),
            from_sidecar: self.lexicon.from_sidecar(),
            has_association: self.lexicon.has_association(),
            max_code_length: self.lexicon.max_code_length(),
            source: self
                .lexicon
                .source_path()
                .map(|path| path.to_string_lossy().into_owned()),
        }
    }
}

/// The whole-sentence word graph as the preferences page shows it (plan
/// Phase 2 item 2). Purely observational; built by
/// [`SentenceEngine::lexicon_status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LexiconStatus {
    /// True: a status exists only for a whole-sentence engine, whose graph is
    /// the candidate source. Kept in the payload so the preferences mirror can
    /// render the state without inferring it from the payload's presence.
    pub active: bool,
    /// Every edge loaded (single characters plus word edges).
    pub entries: usize,
    /// Multi-character edges (the generated word edges).
    pub word_edges: usize,
    /// The generated `<table>.words` sidecar was read instead of the table.
    pub from_sidecar: bool,
    /// At least one edge carries a word-level association (`PMI`) term.
    pub has_association: bool,
    /// Longest code in the table.
    pub max_code_length: usize,
    /// The file the graph was actually read from.
    pub source: Option<String>,
}

/// A [`Translator`] that reports whole-sentence candidates, the candidate source
/// a 形码整句 scheme installs in its [`Pipeline`](crate::pipeline::Pipeline).
///
/// The sentence text is what the user commits; the ␣-joined segmentation the
/// decoder computes is not shown (the engine consumes the whole encoding, so
/// there is no remaining-coding hint like a table match carries).
#[derive(Debug, Clone)]
pub struct SentenceTranslator {
    engine: Arc<SentenceEngine>,
    /// The session's character cache ([`crate::cache_lm`], plan Phase 2 item
    /// 3), shared with the session that owns it. The sentence-path analogue of
    /// the 全拼 translator's slot: a character the previous sentences in the
    /// same stream already used nudges a candidate's score. Absent (or empty)
    /// → the window is exactly the engine's order.
    cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
}

impl SentenceTranslator {
    pub fn new(engine: Arc<SentenceEngine>) -> Self {
        Self { engine, cache_lm: None }
    }

    /// Attach the session's character cache, or drop it with `None`.
    #[must_use]
    pub fn with_cache_lm(
        mut self,
        cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
    ) -> Self {
        self.cache_lm = cache_lm;
        self
    }
}

impl Translator for SentenceTranslator {
    fn translate(&self, input: &str, limit: usize) -> Vec<Candidate> {
        self.translate_with_context(input, "", limit)
    }

    fn translate_with_context(
        &self,
        input: &str,
        context: &str,
        limit: usize,
    ) -> Vec<Candidate> {
        let mut window = self.engine.decode(input, context);
        if let Some(cache) = self.cache_lm.as_deref() {
            rerank_with_cache(cache, &mut window);
        }
        window
            .into_iter()
            .take(limit)
            .map(|sentence| Candidate {
                text: sentence.text,
                comment: String::new(),
                code: sentence.segmented,
                spans: Vec::new(),
            })
            .collect()
    }
}

/// Fuse the session cache's recurrence bonus into a sentence window and re-sort
/// it (plan Phase 2 item 3). Both consumers call this — the pipeline's
/// translator, and the session's auto-commit path, which adopts the engine's
/// window directly — so the page always reflects the cache.
///
/// **Only generated paths re-rank.** A whole-input table entry (one edge, e.g.
/// `m` → 为 / 」 / 为什么) keeps table order, exactly as the decoder's own
/// `emit` guarantees (SPEC §7.3/§7.7): the decoder puts the table entries
/// first and the multi-entry generated paths after them, so the bonus is fused
/// into — and only re-sorts — that generated tail. Re-sorting the whole window
/// would lift a rank-3 table word over a rank-1 one purely because the cache
/// knows one of its characters.
///
/// The term is additive and zero for an empty cache, and the off switch
/// (`HIME_CACHE_LM=none`) makes [`CacheLm::bonus`] zero, so either way the
/// window stays exactly the engine's order (bit-identical baseline). The
/// *auto-commit evidence* is deliberately not touched: it is the state
/// machine's reference input, so commits stay the reference decisions while the
/// page the user reads is the cache-reranked one.
pub(crate) fn rerank_with_cache(
    cache: &std::sync::Mutex<crate::cache_lm::CacheLm>,
    window: &mut [SentenceCandidate],
) {
    if !crate::cache_lm::enabled() {
        return;
    }
    let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.is_empty() {
        return;
    }
    // The decoder emits a single-edge path (`edge_count == 1`) for a table
    // entry and a multi-entry path (`edge_count > 1`) for a generated
    // sentence, with every table entry ahead of every generated path. The
    // split is therefore a prefix; only the suffix competes.
    let split = window
        .iter()
        .position(|sentence| sentence.edge_count > 1)
        .unwrap_or(window.len());
    let generated = &mut window[split..];
    if generated.len() < 2 {
        // A lone generated path has nothing to trade places with; the table
        // prefix above must not move.
        return;
    }
    for sentence in generated.iter_mut() {
        sentence.score += cache.bonus(&sentence.text);
    }
    generated.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.text.cmp(&right.text))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence_table() -> std::path::PathBuf {
        std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/schemes/liuli_v1_sentence/liuli_table.txt"
        ))
    }

    /// Build the real engine, or `None` when the model/table are not present
    /// (the model is loaded by path and not committed).
    fn real_engine() -> Option<Arc<SentenceEngine>> {
        let model = crate::ngram::find_model_path()?;
        let table = sentence_table();
        match SentenceEngine::load(&model, &table) {
            Ok(engine) => Some(Arc::new(engine)),
            Err(e) => {
                eprintln!("engine test: skipped ({e})");
                None
            }
        }
    }

    /// A sentence is committed whole and carries no remaining-coding hint, so
    /// the candidate comment stays empty; the retrieval budget is honored.
    #[test]
    fn translator_reports_sentences_with_an_empty_comment() {
        let Some(engine) = real_engine() else { return };
        let translator = SentenceTranslator::new(engine);
        // `jin tian tian qi` is a valid multi-word sentence code in the table.
        let list = translator.translate("jintiantianqi", 5);
        assert!(!list.is_empty(), "a real sentence code must decode");
        assert!(list.iter().all(|c| c.comment.is_empty()), "sentences carry no ~comment");
        assert!(list.iter().all(|c| !c.text.is_empty()), "every candidate has text");
        assert!(list.len() <= 5, "the budget is honored");
        assert!(translator.translate("jintiantianqi", 0).is_empty(), "a zero budget is empty");
    }

    /// The calibration diagnostic reports the same evidence population the
    /// state machine gates on: the winning whole-sentence prefix carries a
    /// share in (0, 1] and a closed boundary, and nothing about it is a window
    /// candidate's private state.
    #[test]
    fn calibration_evidence_reports_the_gated_prefix_shares() {
        let Some(engine) = real_engine() else { return };
        let prefixes = engine.evidence_for_calibration("jintiantianqi", "");
        assert!(!prefixes.is_empty(), "a real code has early-commit evidence");
        for prefix in &prefixes {
            assert!(!prefix.text.is_empty(), "an empty prefix is never reported");
            assert!(
                prefix.share >= 0.0 && prefix.share <= 1.0 + 1e-9,
                "share is a probability: {}",
                prefix.share
            );
            assert!(prefix.raw_length <= "jintiantianqi".len());
            assert!(prefix.text_char_count > 0);
        }
        // The full sentence's prefix covers the whole code.
        let full = prefixes.iter().max_by_key(|p| p.raw_length).expect("non-empty");
        assert_eq!(full.raw_length, "jintiantianqi".len());
    }

    /// The left context reaches the 形码整句 translator: `translate_with_context`
    /// forwards it verbatim to `SentenceEngine::decode` as model history, and
    /// whole-input dictionary entries never lose their table rank under context.
    #[test]
    fn translator_passes_the_left_context_through() {
        let Some(model) = crate::ngram::find_model_path().and_then(|path| {
            crate::ngram::NgramModel::load(path).ok()
        }) else {
            return;
        };
        let table = sentence_table();
        if !table.is_file() {
            return;
        }
        let lexicon = SentenceLexicon::load(&table).expect("table loads");
        let engine = std::sync::Arc::new(SentenceEngine::new(model, lexicon));
        let translator = SentenceTranslator::new(std::sync::Arc::clone(&engine));

        let bare_tr: Vec<String> = translator
            .translate_with_context("jintiantianqi", "", 5)
            .into_iter()
            .map(|c| c.text)
            .collect();
        let bare_eng: Vec<String> = engine
            .decode("jintiantianqi", "")
            .into_iter()
            .take(5)
            .map(|c| c.text)
            .collect();
        assert!(!bare_tr.is_empty());
        assert_eq!(bare_tr, bare_eng);

        let ctx_tr: Vec<String> = translator
            .translate_with_context("jintiantianqi", "昨天", 5)
            .into_iter()
            .map(|c| c.text)
            .collect();
        let ctx_eng: Vec<String> = engine
            .decode("jintiantianqi", "昨天")
            .into_iter()
            .take(5)
            .map(|c| c.text)
            .collect();
        assert!(!ctx_tr.is_empty());
        assert_eq!(ctx_tr, ctx_eng, "translator must pass left context through to engine");

        // Whole-input table entries keep exact table order regardless of context.
        let dict_engine = std::sync::Arc::new(SentenceEngine::new(
            crate::ngram::NgramModel::load(crate::ngram::find_model_path().unwrap()).unwrap(),
            SentenceLexicon::parse("甲\tab\n乙\tab\n"),
        ));
        let dict_tr = SentenceTranslator::new(dict_engine);
        let bare_dict = dict_tr.translate_with_context("ab", "", 5);
        let ctx_dict = dict_tr.translate_with_context("ab", "昨天", 5);
        assert_eq!(bare_dict[0].text, "甲");
        assert_eq!(ctx_dict[0].text, "甲", "whole-input table entry rank must not move");
    }

    /// An encoding a sentence code cannot be (no letters / a stray character)
    /// decodes to nothing rather than a partial guess.
    #[test]
    fn translator_ignores_non_sentence_input() {
        let Some(engine) = real_engine() else { return };
        let translator = SentenceTranslator::new(engine);
        for code in ["", "123", "好abc", "a b!", "a,b"] {
            assert!(translator.translate(code, 8).is_empty(), "code {code:?} is not a sentence code");
        }
    }

    /// An empty cache is exactly the engine's order (off-switch
    /// bit-identical); a cache that has seen a character lifts the candidates
    /// carrying it without adding or dropping texts.
    #[test]
    fn the_session_cache_re_ranks_without_changing_the_set() {
        let Some(engine) = real_engine() else { return };
        let bare = SentenceTranslator::new(Arc::clone(&engine)).translate("jintiantianqi", 20);

        let cache = Arc::new(std::sync::Mutex::new(crate::cache_lm::CacheLm::new()));
        let cached = SentenceTranslator::new(Arc::clone(&engine))
            .with_cache_lm(Some(Arc::clone(&cache)));
        let empty = cached.translate("jintiantianqi", 20);
        let bare_texts: Vec<&str> = bare.iter().map(|c| c.text.as_str()).collect();
        let empty_texts: Vec<&str> = empty.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(bare_texts, empty_texts, "an empty cache is the baseline exactly");

        // Record the whole top candidate's text: every candidate shares some of
        // those characters, so the bonus is non-zero for the page and must only
        // reorder it.
        if let Some(top) = bare.first() {
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            guard.record(&top.text);
        }
        let reranked = cached.translate("jintiantianqi", 20);
        let reranked_texts: Vec<&str> = reranked.iter().map(|c| c.text.as_str()).collect();
        let mut before = bare_texts.clone();
        let mut after = reranked_texts.clone();
        before.sort_unstable();
        after.sort_unstable();
        assert_eq!(before, after, "the cache re-ranks, it never adds or drops texts");
    }

    /// A whole-input table entry keeps table order even when the cache knows one
    /// of its characters: `m` lists 为 / 」 / 为什么 as three edges in that file
    /// order, so the cache must never lift 为什么 (rank 3) over 为 (rank 1).
    /// SPEC §7.3/§7.7 「码表内条目不重排」 is the decoder's contract, and the
    /// cache stage may only re-sort the generated tail it appends after them.
    #[test]
    fn the_session_cache_never_re_orders_table_entries() {
        let Some(engine) = real_engine() else { return };
        let cache = Arc::new(std::sync::Mutex::new(crate::cache_lm::CacheLm::new()));
        // Seed the cache with text that appears only in the rank-3 entry, so a
        // whole-window re-sort would move it to the front.
        cache.lock().unwrap_or_else(|e| e.into_inner()).record("什么什么什么");
        let list =
            SentenceTranslator::new(Arc::clone(&engine))
                .with_cache_lm(Some(Arc::clone(&cache)))
                .translate("m", 8);
        let texts: Vec<&str> = list.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(&texts[..3], &["为", "」", "为什么"], "table order is preserved: {texts:?}");
    }
}
