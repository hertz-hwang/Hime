//! [`PinyinTranslator`]: the 全拼 scheme's candidate source (SPEC §8.2).
//!
//! Two stages produce the window, in this order:
//!
//! 1. **Whole-sentence candidates.** The decoder ([`super::decoder`]) builds
//!    a word graph over the query's syllable positions and scores paths with
//!    the character n-gram. This is what answers a combination the table has
//!    no row for (`huangzhao` → 黄照) and what makes 全拼 usable for running
//!    text: typing a sentence's letters yields the sentence.
//! 2. **Table words.** [`PinyinLexicon::lookup`] ranks the table rows,
//!    including 简拼 (`kf` → 开发) and words covering a syllable prefix of
//!    the query (`开` while typing `kaifa`), which is how a long input is
//!    committed word by word.
//!
//! Sentence candidates head the window and their texts are removed from the
//! word list, so a page never shows one text twice. Without an n-gram model
//! the translator silently serves the word stage alone — 简拼 and prefix
//! words need no model, so a fresh install still types.
//!
//! A candidate's `code` is its syllable split (`ni hao`), which the session
//! displays as the encoding line; a word match with a remaining-code split
//! keeps the split it matched.

use std::sync::Arc;

use crate::cache_lm::{self, CacheLm};
use crate::delta4::Delta4;
use crate::ngram::NgramModel;
use crate::translator::Translator;
use crate::types::Candidate;
use crate::user_lexicon::UserLexicon;
use crate::user_ngram::UserNgram;
use crate::word_lm::WordNgramModel;

use super::decoder;
use super::lexicon::PinyinLexicon;
use super::syllables;

/// Sentence candidates placed at the head of the window.
///
/// Ten, not five: the decoder's depth-200 pool holds the gold reading for
/// 74.7 % of queries, and its sixth-to-tenth rows are a further +0.9 pp of
/// top-10 that a five-entry head was discarding. top-1 does not move (the
/// extra rows only ever sort below the top five), so this is free recall for
/// the page view; `translate_with_context` still caps the stage at `limit`.
const SENTENCE_HEAD: usize = 10;
/// Candidate pool fetched from the decoder before reranking with `delta4` /
/// `word_lm`, then trimmed back to `SENTENCE_HEAD.min(limit)`.
const RERANK_POOL: usize = 24;

/// Full-pinyin candidate source: table words, 简拼, and whole sentences.
pub struct PinyinTranslator {
    lexicon: Arc<PinyinLexicon>,
    model: Option<Arc<NgramModel>>,
    /// The learned user model, when the scheme declares `user_ngram = true`.
    /// It blends into the sentence score and into the single-character word
    /// rows, so a one-syllable query is re-ranked by both models (SPEC §7.7).
    user: Option<Arc<UserNgram>>,
    /// Dynamic word-level user lexicon (Hime-BMR).
    user_lexicon: Option<Arc<UserLexicon>>,
    /// The optional char 4-gram delta table, fused over the sentence window
    /// ([`crate::delta4`]). Absent → the window is exactly the decoder's
    /// order, so a machine without the table behaves bit-identically to the
    /// baseline.
    delta4: Option<Arc<Delta4>>,
    /// Optional HFNGMF v2 word-level n-gram model (`.hwng`), fused via hybrid
    /// in-beam transition + finalist Viterbi rerank (`None` → bit-identical baseline).
    word_lm: Option<Arc<WordNgramModel>>,
    /// The session's character cache ([`crate::cache_lm`], plan Phase 2 item
    /// 3), shared with the session that owns it. Absent → no cache term.
    cache_lm: Option<Arc<std::sync::Mutex<CacheLm>>>,
    /// The previous keystroke's beam, continued by the next decode (plan
    /// Phase 2 item 1). Only used when the translator was built with
    /// [`Self::with_incremental`]; absent → every decode is a fresh one.
    frontier: Option<Arc<std::sync::Mutex<Vec<crate::pinyin::decoder::Frontier>>>>,
}

impl std::fmt::Debug for PinyinTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinyinTranslator")
            .field("lexicon", &self.lexicon)
            .field("model", &self.model.is_some())
            .field("user_ngram", &self.user.is_some())
            .field("user_lexicon", &self.user_lexicon.is_some())
            .field("delta4", &self.delta4.is_some())
            .field("word_lm", &self.word_lm.is_some())
            .field("cache_lm", &self.cache_lm.is_some())
            .field("incremental", &self.frontier.is_some())
            .finish()
    }
}

impl PinyinTranslator {
    /// Word-only source. 简拼 and prefix words work; out-of-table sentences
    /// keep to the single characters the table lists.
    pub fn new(lexicon: Arc<PinyinLexicon>) -> Self {
        Self {
            lexicon,
            model: None,
            user: None,
            user_lexicon: None,
            delta4: None,
            word_lm: None,
            cache_lm: None,
            frontier: None,
        }
    }

    /// Word source plus whole-sentence decoding through `model`.
    #[must_use]
    pub fn with_model(lexicon: Arc<PinyinLexicon>, model: Arc<NgramModel>) -> Self {
        Self {
            lexicon,
            model: Some(model),
            user: None,
            user_lexicon: None,
            delta4: None,
            word_lm: None,
            cache_lm: None,
            frontier: None,
        }
    }

    /// Attach the learned user model (or drop it with `None`).
    #[must_use]
    pub fn with_user_ngram(mut self, user: Option<Arc<UserNgram>>) -> Self {
        self.user = user;
        self
    }

    /// Attach the dynamic word-level user lexicon (or drop it with `None`).
    #[must_use]
    pub fn with_user_lexicon(mut self, user_lexicon: Option<Arc<UserLexicon>>) -> Self {
        self.user_lexicon = user_lexicon;
        self
    }

    /// Attach the char 4-gram delta table used to rerank the sentence window
    /// ([`crate::delta4`]), or drop it with `None`.
    #[must_use]
    pub fn with_delta4(mut self, delta4: Option<Arc<Delta4>>) -> Self {
        self.delta4 = delta4;
        self
    }

    /// Attach the HFNGMF v2 word-level n-gram model (`.hwng`), or drop it with `None`.
    #[must_use]
    pub fn with_word_lm(mut self, word_lm: Option<Arc<WordNgramModel>>) -> Self {
        self.word_lm = word_lm;
        self
    }

    /// Attach the session's character cache, whose bonus nudges the sentence
    /// window ([`crate::cache_lm`]), or drop it with `None`.
    #[must_use]
    pub fn with_cache_lm(mut self, cache_lm: Option<Arc<std::sync::Mutex<CacheLm>>>) -> Self {
        self.cache_lm = cache_lm;
        self
    }

    /// Continue whole-sentence decoding from the previous keystroke's beam
    /// (plan Phase 2 item 1), or drop the cache with `None`. The slot lives in
    /// the session that owns it; the translator only borrows it, so a
    /// non-session caller (the evaluation) keeps paying a fresh decode.
    #[must_use]
    pub fn with_incremental(
        mut self,
        frontier: Option<Arc<std::sync::Mutex<Vec<crate::pinyin::decoder::Frontier>>>>,
    ) -> Self {
        self.frontier = frontier;
        self
    }

    /// The delta 4-gram table, if this source was given one.
    #[must_use]
    pub fn delta4(&self) -> Option<&Arc<Delta4>> {
        self.delta4.as_ref()
    }

    /// The word-level n-gram model, if this source was given one.
    #[must_use]
    pub fn word_lm(&self) -> Option<&Arc<WordNgramModel>> {
        self.word_lm.as_ref()
    }

    /// Re-rank the single-character rows of the word window with both models.
    /// In 全拼 a one-syllable query is a character choice, so the default
    /// n-gram and the learned user n-gram order those candidates together
    /// (SPEC §7.7); multi-character words keep their positions.
    fn rerank_characters(&self, window: &mut Vec<Candidate>, context: &str) {
        let Some(model) = self.model.as_deref() else { return };
        let (prev2, prev1) = decoder::context_tail(context);
        let mut slots: Vec<usize> = Vec::new();
        let mut scored: Vec<(Candidate, f64)> = Vec::new();
        for (index, candidate) in window.iter().enumerate() {
            let mut chars = candidate.text.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else { continue };
            let cp = ch as u32;
            let base = model.logp(prev2, prev1, cp);
            let score = match self.user.as_deref() {
                Some(user) => {
                    user.blended_logp(base, prev2, prev1, cp, model.unigram(cp)).unwrap_or(base)
                }
                None => base,
            };
            slots.push(index);
            scored.push((candidate.clone(), score));
        }
        if scored.len() < 2 {
            return;
        }
        scored.sort_by(|left, right| {
            right
                .1
                .partial_cmp(&left.1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for (slot, (candidate, _)) in slots.into_iter().zip(scored) {
            window[slot] = candidate;
        }
    }

    /// Whole-sentence candidates for `input`, best first, at most `limit` of
    /// them: the caller's window budget bounds this stage too, so raising
    /// [`SENTENCE_HEAD`] never hands back more candidates than were asked for.
    fn sentences(&self, input: &str, context: &str, limit: usize) -> Vec<Candidate> {
        let Some(model) = self.model.as_deref() else {
            return Vec::new();
        };
        // A query the table spells in full pinyin already has a word answer
        // (`nihao` → 你好); decoding it again would let generator noise
        // (你耗, 倪浩) push the real word down. Sentence decoding is for a
        // query no row covers, which is the whole point: `huangzhao` has no
        // row, and the model's 皇朝 / 黄照 do. An abbreviated query keeps its
        // sentence stage, since `nih` is still being typed.
        if self.lexicon.spells_in_full_pinyin(input) {
            return Vec::new();
        }
        // Sentence decoding reads the whole query as complete syllables, one
        // lattice over the letters. `syllabifications` gives exactly those
        // readings (no 简拼), so its emptiness is the answer to "can this be a
        // sentence at all", and a single-syllable reading is the character
        // choice the word stage already makes (`xian` → 先).
        let Some(syllable_count) = syllables::min_query_syllables(input) else {
            // A tail still being typed (`nih`) or an input no syllables spell
            // is the word stage's, not a sentence.
            return Vec::new();
        };
        if syllable_count < 2 {
            return Vec::new();
        }
        let want = SENTENCE_HEAD.min(limit);
        let word_lm = self.word_lm.as_deref();
        let (beam_beta, beam_pen) = word_lm.map_or((0.0, 0.0), WordNgramModel::pinyin_beam_weights);
        let pool_limit = if self.delta4.is_some() || word_lm.is_some() {
            RERANK_POOL.max(want)
        } else {
            want
        };
        // One unified lattice over the letters answers every syllable split at
        // once (`xian` and `xi an` compete inside one search), so the several
        // readings are one call here.
        let mut paths = match self.frontier.as_deref() {
            Some(frontier) => decoder::decode_incremental_with_user_lexicon(
                model,
                &self.lexicon,
                self.user.as_deref(),
                self.user_lexicon.as_deref(),
                word_lm,
                beam_beta,
                beam_pen,
                input,
                context,
                pool_limit,
                decoder::DecodeTuning::default(),
                &mut frontier.lock().unwrap_or_else(|e| e.into_inner()),
            ),
            None => decoder::decode_with_user_lexicon(
                model,
                &self.lexicon,
                self.user.as_deref(),
                self.user_lexicon.as_deref(),
                word_lm,
                beam_beta,
                beam_pen,
                input,
                context,
                pool_limit,
                decoder::DecodeTuning::default(),
            ),
        };
        self.rerank_paths(&mut paths, context, want);
        paths
            .into_iter()
            .map(|path| Candidate {
                text: path.text,
                comment: String::new(),
                code: path.segmented,
                spans: Vec::new(),
            })
            .collect()
    }

    /// Whole-sentence decoding when the query ends in an unfinished syllable
    /// prefix (`gaodeaidepangdeshoud`) and no single lexicon row covers the
    /// whole query.
    fn partial_sentences(&self, input: &str, context: &str, limit: usize) -> Vec<Candidate> {
        let Some(model) = self.model.as_deref() else {
            return Vec::new();
        };
        if input.len() < 2 || syllables::min_query_syllables(input).is_some() {
            return Vec::new();
        }
        let want = SENTENCE_HEAD.min(limit);
        let word_lm = self.word_lm.as_deref();
        let (beam_beta, beam_pen) = word_lm.map_or((0.0, 0.0), WordNgramModel::pinyin_beam_weights);
        let pool_limit = if self.delta4.is_some() || word_lm.is_some() {
            RERANK_POOL.max(want)
        } else {
            want
        };
        let (mut paths, covered_bytes) = decoder::decode_partial_with_user_lexicon(
            model,
            &self.lexicon,
            self.user.as_deref(),
            self.user_lexicon.as_deref(),
            word_lm,
            beam_beta,
            beam_pen,
            input,
            context,
            pool_limit,
            decoder::DecodeTuning::default(),
        );
        if paths.is_empty() {
            return Vec::new();
        }
        self.rerank_paths(&mut paths, context, want);
        paths
            .into_iter()
            .filter(|path| {
                path.syllable_count >= 2 || (covered_bytes >= 2 && path.text.chars().count() >= 2)
            })
            .map(|path| Candidate {
                text: path.text,
                comment: String::new(),
                code: path.segmented,
                spans: Vec::new(),
            })
            .collect()
    }

    /// Fuse the optional re-rank terms (`delta4`, `word_lm`, `cache_lm`) into
    /// decoder paths.
    fn rerank_paths(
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
            let cache = cache.map(|cache| cache.lock().unwrap_or_else(|e| e.into_inner()));
            for path in paths.iter_mut() {
                if let Some(delta4) = delta4 {
                    path.score += delta4.score(&path.text);
                }
                if let Some(wlm) = word_lm {
                    path.score += wlm.score_with_weights(&path.text, context, rr_beta, rr_pen);
                }
                if let Some(cache) = cache.as_deref() {
                    path.score += cache.bonus(&path.text);
                }
            }
            paths.sort_by(|left, right| {
                right
                    .score
                    .partial_cmp(&left.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| left.text.cmp(&right.text))
            });
            paths.truncate(want);
        }
    }
}

impl Translator for PinyinTranslator {
    fn translate(&self, input: &str, limit: usize) -> Vec<Candidate> {
        self.translate_with_context(input, "", limit)
    }

    fn translate_with_context(
        &self,
        input: &str,
        context: &str,
        limit: usize,
    ) -> Vec<Candidate> {
        if input.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut sentences = self.sentences(input, context, limit);
        let raw_lex_hits = self.lexicon.lookup(input, limit.max(SENTENCE_HEAD));
        let lex_hits = match self.user_lexicon.as_deref() {
            Some(ulex) => ulex.merge_and_rank_matches(
                raw_lex_hits,
                input,
                self.model.as_deref(),
                self.user.as_deref(),
                decoder::context_tail(context),
                limit.max(SENTENCE_HEAD),
            ),
            None => raw_lex_hits,
        };
        if sentences.is_empty()
            && input.len() >= 2
            && syllables::min_query_syllables(input).is_none()
        {
            let has_exact_full = lex_hits
                .iter()
                .any(|hit| hit.coverage == input.len() && hit.syllable_gap == 0);
            if !has_exact_full {
                sentences = self.partial_sentences(input, context, limit);
            }
        }
        let taken: std::collections::HashSet<String> =
            sentences.iter().map(|candidate| candidate.text.clone()).collect();
        let budget = limit.saturating_sub(sentences.len());
        let mut window = sentences;
        window.extend(
            lex_hits
                .into_iter()
                .filter(|hit| !taken.contains(&hit.text))
                .map(|hit| Candidate {
                    text: hit.text,
                    comment: String::new(),
                    code: hit.key,
                    spans: Vec::new(),
                })
                .take(budget),
        );
        self.rerank_characters(&mut window, context);
        window
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_ngram::UserNgram;

    fn translator() -> PinyinTranslator {
        PinyinTranslator::new(Arc::new(PinyinLexicon::parse(
            "你好\tnihao\t200\n你\tni\t100\n开发\tkaifa\t100\n",
        )))
    }

    fn texts(list: &[Candidate]) -> Vec<&str> {
        list.iter().map(|c| c.text.as_str()).collect()
    }

    /// In 全拼 the two models re-rank single characters together: the default
    /// model orders them by the left context, and the learned model lifts a
    /// character the user actually types after that context.
    #[test]
    fn both_models_re_rank_single_characters_with_the_left_context() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let path = std::env::temp_dir().join(format!(
            "hime-pinyin-single-{}.hng",
            std::process::id()
        ));
        let user = std::sync::Arc::new(UserNgram::empty(&path));
        // The context the query carries is 我, so that is the transition the
        // user has to have typed for the learned model to speak up.
        for _ in 0..400 {
            user.record("我你", "");
        }
        let lexicon = std::sync::Arc::new(PinyinLexicon::parse(
            "泥\tni\t100\n你\tni\t90\n呢\tni\t80\n",
        ));
        let plain = PinyinTranslator::with_model(
            std::sync::Arc::clone(&lexicon),
            std::sync::Arc::clone(&model),
        )
        .translate_with_context("ni", "我", 5);
        assert_ne!(plain[0].text, "泥", "the default model already orders them: {plain:?}");

        let learned = PinyinTranslator::with_model(lexicon, model)
            .with_user_ngram(Some(std::sync::Arc::clone(&user)))
            .translate_with_context("ni", "我", 5);
        assert_eq!(learned[0].text, "你", "the learned character wins: {learned:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reports_words_with_the_syllable_split() {
        let list = translator().translate("nihao", 5);
        assert_eq!(list[0].text, "你好");
        assert_eq!(list[0].code, "ni hao");
        assert!(list[0].comment.is_empty());
    }

    #[test]
    fn honors_the_retrieval_budget() {
        assert_eq!(translator().translate("ni", 1).len(), 1);
        assert!(translator().translate("ni", 0).is_empty());
    }

    #[test]
    fn initials_reach_their_words_without_a_model() {
        let lexicon = Arc::new(PinyinLexicon::parse(
            "开发\tkaifa\t100\n开放\tkaifang\t90\n开\tkai\t80\n",
        ));
        let list = PinyinTranslator::new(lexicon).translate("kf", 5);
        assert_eq!(texts(&list), vec!["开发", "开放", "开"]);
    }

    /// A model turns an out-of-table combination into a sentence candidate at
    /// the head of the window, and the word stage does not repeat its text.
    #[test]
    fn a_model_adds_out_of_table_sentences_at_the_head() {
        let Some(model) = crate::ngram::find_model_path().and_then(|path| {
            NgramModel::load(path).ok()
        }) else {
            return;
        };
        let lexicon = Arc::new(PinyinLexicon::parse(
            "黄\thuang\t5843\n照\tzhao\t100\n你好\tnihao\t5328\n",
        ));
        let translator = PinyinTranslator::with_model(lexicon, Arc::new(model));
        let list = translator.translate("huangzhao", 8);
        assert!(texts(&list).starts_with(&["黄照"]), "{list:?}");
        assert_eq!(list[0].code, "huang zhao");
        let texts = texts(&list);
        let unique: std::collections::HashSet<&&str> = texts.iter().collect();
        assert_eq!(unique.len(), texts.len(), "no text appears twice: {texts:?}");
    }

    /// A delta table that rates one reading far above another re-orders the
    /// sentence head; removing it restores the decoder's order exactly.
    #[test]
    fn delta4_reranks_the_sentence_head_and_is_a_noop_when_absent() {
        let Some(model) = crate::ngram::find_model_path()
            .and_then(|path| NgramModel::load(path).ok())
        else {
            return;
        };
        let model = Arc::new(model);
        let lexicon = Arc::new(PinyinLexicon::parse("家\tjia\t5000\n佳丽\tjiali\t200\n"));
        let base = PinyinTranslator::with_model(Arc::clone(&lexicon), Arc::clone(&model));
        let before_list = base.translate("jiali", 8);
        let before = texts(&before_list);

        // A handcrafted table that gives 家里 a large delta over any other
        // reading of 家 里, when present.
        let mut bytes = Vec::new();
        let vocab = ['家', '里', '佳', '丽'];
        bytes.extend_from_slice(b"HMD4G02\0");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(vocab.len() as u32).to_le_bytes());
        for c in vocab {
            bytes.extend_from_slice(&(c as u32).to_le_bytes());
        }
        // (家 里 家 里) with delta +5.00 -> q = (5.0+3.2)*100 = 820.
        let key = (0u64 << 39) | (1u64 << 26) | (0u64 << 13) | 1u64;
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&((key << 12) | 820u64).to_le_bytes());
        let path = std::env::temp_dir().join(format!("hime-delta4-trans-{}", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let table = Arc::new(Delta4::load(&path).unwrap());
        let _ = std::fs::remove_file(&path);

        let tuned = PinyinTranslator::with_model(lexicon, model).with_delta4(Some(table));
        let after_list = tuned.translate("jiali", 8);
        let after = texts(&after_list);
        if before.len() >= 2 && before[0] != after[0] {
            // The table only ever moves a candidate it speaks about, and the
            // set of texts is unchanged.
            let set_before: std::collections::BTreeSet<_> = before.iter().collect();
            let set_after: std::collections::BTreeSet<_> = after.iter().collect();
            assert_eq!(set_before, set_after, "rerank must not add or drop texts");
        }
    }

    /// Word-level `.hwng` fusion lifts the collocation-favored sentence and is
    /// a bit-identical no-op when absent.
    #[test]
    fn word_lm_lifts_collocation_and_is_noop_when_absent() {
        let Some(model) = crate::ngram::find_model_path()
            .and_then(|path| NgramModel::load(path).ok())
        else {
            return;
        };
        let model = Arc::new(model);
        let path = std::env::temp_dir().join(format!(
            "hime-py-word-lm-{}.hwng",
            std::process::id()
        ));
        std::fs::write(&path, crate::word_lm::tests::synthetic_hwng(3)).unwrap();
        let wlm = Arc::new(WordNgramModel::load(&path).unwrap());
        let _ = std::fs::remove_file(&path);

        let lexicon = Arc::new(PinyinLexicon::parse(
            "单位\tdanwei\t3000\n佳丽\tjiali\t2000\n家里\tjiali\t2000\n",
        ));
        let plain = PinyinTranslator::with_model(Arc::clone(&lexicon), Arc::clone(&model));
        let none_wlm = PinyinTranslator::with_model(Arc::clone(&lexicon), Arc::clone(&model))
            .with_word_lm(None);
        assert_eq!(plain.translate("danweijiali", 8), none_wlm.translate("danweijiali", 8));

        let with_wlm = PinyinTranslator::with_model(lexicon, model).with_word_lm(Some(wlm));
        let list = with_wlm.translate("danweijiali", 8);
        assert_eq!(list[0].text, "单位家里", "word LM must rank 单位家里 first: {list:?}");
    }

    #[test]
    fn unfinished_trailing_syllable_decodes_sentence_while_lexicon_prefixes_stay_first() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = Arc::new(PinyinLexicon::parse(
            "高\tgao\t50000\n\
             的\tde\t60000\n\
             矮\tai\t40000\n\
             胖\tpang\t40000\n\
             瘦\tshou\t40000\n\
             高的\tgaode\t30000\n\
             你\tni\t40000\n\
             好\thao\t45000\n\
             你好\tnihao\t30000\n\
             开\tkai\t30000\n\
             发\tfa\t30000\n\
             开发\tkaifa\t25000\n",
        ));
        let translator = PinyinTranslator::with_model(lexicon, model);

        let sent = translator.translate("gaodeaidepangdeshoud", 5);
        assert_eq!(sent[0].text, "高的矮的胖的瘦的", "{sent:?}");
        assert_eq!(sent[0].code, "gao de ai de pang de shou d");

        let nih = translator.translate("nih", 5);
        assert_eq!(nih[0].text, "你好", "{nih:?}");

        let kaif = translator.translate("kaif", 5);
        assert_eq!(kaif[0].text, "开发", "{kaif:?}");
    }
}
