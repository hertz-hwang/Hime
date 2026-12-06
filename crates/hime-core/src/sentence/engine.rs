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

use super::decoder::{SentenceCandidate, SentenceDecoder};
use super::lexicon::SentenceLexicon;
use crate::ngram::NgramModel;
use crate::translator::Translator;
use crate::types::Candidate;
use crate::user_ngram::UserNgram;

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
}

impl SentenceEngine {
    /// Assemble from already-loaded parts.
    pub fn new(model: NgramModel, lexicon: SentenceLexicon) -> Self {
        Self { model, lexicon, user: None, delta4: None }
    }

    /// Attach the char 4-gram delta table (or drop it with `None`), used to
    /// re-rank generated sentence paths (SPEC §7.3 leaves table entries
    /// untouched).
    #[must_use]
    pub fn with_delta4(mut self, delta4: Option<Arc<crate::delta4::Delta4>>) -> Self {
        self.delta4 = delta4;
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
        Ok(Self { model, lexicon, user: None, delta4: None })
    }

    /// Whole-sentence candidates for `code`, best first. `context` is the text
    /// left of the cursor, used only as model history. Applies the reference default
    /// 单字重码组句 (`allow_duplicate_single` on).
    #[must_use]
    pub fn decode(&self, code: &str, context: &str) -> Vec<SentenceCandidate> {
        SentenceDecoder::decode_with_delta4(
            &self.model,
            &self.lexicon,
            self.user.as_deref(),
            self.delta4.as_deref(),
            code,
            context,
            true,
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
    for sentence in window.iter_mut() {
        sentence.score += cache.bonus(&sentence.text);
    }
    window.sort_by(|left, right| {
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

    /// The left context reaches the 形码整句 translator: it is model history,
    /// so the same encoding keeps its ranking and only the scored path can
    /// move.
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
        let engine = SentenceEngine::new(model, lexicon);
        let translator = SentenceTranslator::new(std::sync::Arc::new(engine));
        let bare = translator.translate_with_context("jintiantianqi", "", 5);
        let with_context =
            translator.translate_with_context("jintiantianqi", "昨天", 5);
        assert!(!bare.is_empty() && !with_context.is_empty());
        assert_eq!(bare[0].text, with_context[0].text, "the context is history, not a re-rank");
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
}
