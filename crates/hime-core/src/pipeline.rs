//! The retrieval pipeline: translators, then filters (SPEC §4).
//!
//! [`Pipeline`] is the whole "encoding in, page of candidates out" step. It
//! keeps no typing state — [`Session`](crate::session::Session) owns the
//! encoding and asks the pipeline for candidates whenever it changes.

use std::sync::Arc;

use crate::dictionary::Dictionary;
use crate::filter::{DedupFilter, Filter};
use crate::translator::{TableTranslator, Translator};
use crate::types::Candidate;
use crate::FETCH_CANDIDATES;

/// The configured translator and filter chain.
pub struct Pipeline {
    translators: Vec<Box<dyn Translator>>,
    filters: Vec<Box<dyn Filter>>,
}


/// The stages are trait objects without their own `Debug`, so a session can
/// still be inspected by showing how it is wired.
impl std::fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline")
            .field("translators", &self.translators.len())
            .field("filters", &self.filters.len())
            .finish()
    }
}

impl Pipeline {
    /// Builds a chain from parts.
    ///
    /// Translators are asked in order and their reports are concatenated in
    /// that order, so a later `PinyinTranslator` sits beside the table source
    /// and a filter can interleave the two. The chain returns the whole
    /// retrieved window; cutting it into pages and paging through them is the
    /// caller's job ([`Session`](crate::session::Session)), so a chain can add
    /// or reorder candidates without any page-boundary awareness.
    pub fn new(translators: Vec<Box<dyn Translator>>, filters: Vec<Box<dyn Filter>>) -> Self {
        Self { translators, filters }
    }

    /// The default chain: one 形码 table source, then de-duplicate. Each translator
    /// is asked for [`FETCH_CANDIDATES`] entries, so the window spans more than
    /// one page and [`Session`](crate::session::Session) can page through it.
    pub fn table(dict: Arc<Dictionary>) -> Self {
        Self::new(vec![Box::new(TableTranslator::new(dict))], vec![Box::new(DedupFilter)])
    }

    /// The 形码整句 chain: one whole-sentence source and no filters. The decoder
    /// already returns one candidate per distinct text in final rank, so there
    /// is nothing to de-duplicate or re-order; the sentences simply replace the
    /// table words in the same pipeline slot.
    pub fn sentence(engine: Arc<crate::sentence::SentenceEngine>) -> Self {
        Self::new(vec![Box::new(crate::sentence::SentenceTranslator::new(engine))], vec![])
    }

    /// [`Self::sentence`] with the session's character cache attached (plan
    /// Phase 2 item 3, SPEC §7.7). The cache is per-session state — the session
    /// owns it and records commits into it — so the pipeline only borrows it.
    /// `None` keeps the engine's own order exactly.
    pub fn sentence_with_cache(
        engine: Arc<crate::sentence::SentenceEngine>,
        cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
    ) -> Self {
        Self::new(
            vec![Box::new(
                crate::sentence::SentenceTranslator::new(engine).with_cache_lm(cache_lm),
            )],
            vec![],
        )
    }

    /// The 全拼 chain: one pinyin word source, then de-duplicate. The lexicon
    /// already offers each text once per query, so the filter is a guard
    /// rather than a workhorse — but it is the same stage as every other
    /// chain, which keeps page cutting identical.
    pub fn pinyin(lexicon: Arc<crate::pinyin::PinyinLexicon>) -> Self {
        Self::new(
            vec![Box::new(crate::pinyin::PinyinTranslator::new(lexicon))],
            vec![Box::new(DedupFilter)],
        )
    }

    /// The 全拼 chain with whole-sentence decoding: the same translator, given
    /// the n-gram model, so a combination the table lacks still reaches the
    /// window (`huangzhao` → 皇朝 / 黄照). The translator places sentence
    /// candidates at the head and drops their texts from the word list, so the
    /// de-dup stage has nothing to do for them. `user` is the learned model
    /// the scheme enables (SPEC §7.7).
    pub fn pinyin_sentence(
        lexicon: Arc<crate::pinyin::PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<crate::user_ngram::UserNgram>>,
    ) -> Self {
        Self::pinyin_sentence_with_cache(lexicon, model, user, None, None)
    }

    /// [`Self::pinyin_sentence`] with the session's character cache attached
    /// ([`crate::cache_lm`], plan Phase 2 item 3). The cache is per-session
    /// state — the session owns it and records commits into it — so the
    /// pipeline only borrows it.
    pub fn pinyin_sentence_with_cache(
        lexicon: Arc<crate::pinyin::PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<crate::user_ngram::UserNgram>>,
        cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
        frontier: Option<Arc<std::sync::Mutex<Vec<crate::pinyin::decoder::Frontier>>>>,
    ) -> Self {
        Self::new(
            vec![Box::new(
                crate::pinyin::PinyinTranslator::with_model(lexicon, model)
                    .with_user_ngram(user)
                    .with_delta4(crate::delta4::shared())
                    .with_word_lm(crate::word_lm::shared())
                    .with_cache_lm(cache_lm)
                    .with_incremental(frontier),
            )],
            vec![Box::new(DedupFilter)],
        )
    }

    /// The 双拼 chain: the spelling map converts each typed code pair to full
    /// pinyin and the 全拼 source answers from the shared table, so words,
    /// 简拼 and prefix words reach a 双拼 scheme unchanged; the de-dup stage
    /// collapses text that several readings of an ambiguous code share
    /// (SPEC §8.5).
    pub fn shuangpin(
        map: crate::pinyin::DoublePinyin,
        lexicon: Arc<crate::pinyin::PinyinLexicon>,
    ) -> Self {
        Self::new(
            vec![Box::new(crate::pinyin::DoublePinyinTranslator::new(
                map,
                crate::pinyin::PinyinTranslator::new(lexicon),
            ))],
            vec![Box::new(DedupFilter)],
        )
    }

    /// The 双拼 chain with whole-sentence decoding: every converted reading
    /// gets the sentence stage of [`Self::pinyin_sentence`], so an
    /// out-of-table combination decodes from a 双拼 code as it does from
    /// full pinyin (SPEC §8.5).
    pub fn shuangpin_sentence(
        map: crate::pinyin::DoublePinyin,
        lexicon: Arc<crate::pinyin::PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<crate::user_ngram::UserNgram>>,
    ) -> Self {
        Self::shuangpin_sentence_with_cache(map, lexicon, model, user, None, None)
    }

    /// [`Self::shuangpin_sentence`] with the session's character cache attached
    /// (SPEC §8.5 reads the same 全拼 sentence stage, so the cache term is the
    /// same one).
    pub fn shuangpin_sentence_with_cache(
        map: crate::pinyin::DoublePinyin,
        lexicon: Arc<crate::pinyin::PinyinLexicon>,
        model: Arc<crate::ngram::NgramModel>,
        user: Option<Arc<crate::user_ngram::UserNgram>>,
        cache_lm: Option<Arc<std::sync::Mutex<crate::cache_lm::CacheLm>>>,
        frontier: Option<Arc<std::sync::Mutex<Vec<crate::pinyin::decoder::Frontier>>>>,
    ) -> Self {
        Self::new(
            vec![Box::new(crate::pinyin::DoublePinyinTranslator::new(
                map,
                crate::pinyin::PinyinTranslator::with_model(lexicon, model)
                    .with_user_ngram(user)
                    .with_delta4(crate::delta4::shared())
                    .with_word_lm(crate::word_lm::shared())
                    .with_cache_lm(cache_lm)
                    .with_incremental(frontier),
            ))],
            vec![Box::new(DedupFilter)],
        )
    }

    /// The 反查 chain: pinyin candidates that already carry the active
    /// scheme's code in `comment`, so there is nothing left to filter.
    pub fn reverse(lookup: Arc<crate::reverse::ReverseLookup>) -> Self {
        Self::new(vec![Box::new(ReverseTranslator { lookup })], vec![])
    }

    /// The full candidate window for `code`, best first: every match the
    /// translators report after the filters run, wider than one page. `context`
    /// is the text left of the cursor, handed to sources that score with a
    /// language model.
    pub fn retrieve(&self, code: &str, context: &str) -> Vec<Candidate> {
        let merged: Vec<Candidate> = self
            .translators
            .iter()
            .flat_map(|translator| translator.translate_with_context(code, context, FETCH_CANDIDATES))
            .collect();
        self.filters
            .iter()
            .fold(merged, |candidates, filter| filter.filter(candidates))
    }
}

/// The 反查 source: pinyin words plus the active scheme's codes.
#[derive(Debug)]
struct ReverseTranslator {
    lookup: Arc<crate::reverse::ReverseLookup>,
}

impl Translator for ReverseTranslator {
    fn translate(&self, input: &str, limit: usize) -> Vec<Candidate> {
        self.lookup.lookup(input, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::Filter;
    use crate::translator::Translator;
    use crate::{FETCH_CANDIDATES, MAX_CANDIDATES};

    fn dict(rows: &str) -> Arc<Dictionary> {
        Arc::new(Dictionary::parse_str(rows).expect("rows parse"))
    }

    fn texts(list: &[Candidate]) -> Vec<&str> {
        list.iter().map(|c| c.text.as_str()).collect()
    }

    /// Mirrors a future source that invents candidates instead of reading them
    /// from a table.
    struct FixedTranslator { texts: Vec<&'static str> }

    impl Translator for FixedTranslator {
        fn translate(&self, _input: &str, limit: usize) -> Vec<Candidate> {
            self.texts
                .iter()
                .take(limit)
                .map(|text| Candidate::new(*text, ""))
                .collect()
        }
    }

    struct PrependFilter;

    impl Filter for PrependFilter {
        fn filter(&self, mut candidates: Vec<Candidate>) -> Vec<Candidate> {
            candidates.insert(0, Candidate::new("★", ""));
            candidates
        }
    }

    /// The shipped sample maps `工` to `a`, `aaa` and `aaaa`, so the raw window
    /// holds it three times. The window must be free of repeats yet still span
    /// more than one page, so `Session` can page through it.
    #[test]
    fn table_chain_returns_the_whole_window_without_repeats() {
        let pipeline = Pipeline::table(dict(concat!(
            "a\t工\t100\n",
            "a\t戈\t90\n",
            "aa\t式\t100\n",
            "aaa\t工\t100\n",
            "aaaa\t工\t100\n",
            "aaaa\t㠭\t80\n",
            "ad\t匿\t100\n",
        )));
        let window = pipeline.retrieve("a", "");
        assert_eq!(texts(&window), vec!["工", "戈", "式", "匿", "㠭"]);
        assert!(window.len() <= FETCH_CANDIDATES);
    }

    /// The chain no longer cuts to a page: it hands back every match, wider
    /// than the default page, and the caller does the page slicing.
    #[test]
    fn retrieve_spans_more_than_one_page() {
        let rows: String = (0..12)
            .map(|i| format!("a\t字{i}\t{}\n", 100 - i))
            .collect();
        let window = Pipeline::table(dict(&rows)).retrieve("a", "");
        assert_eq!(window.len(), 12, "every distinct match survives to the caller");
        assert!(window.len() > MAX_CANDIDATES, "wider than one page");
    }

    #[test]
    fn filters_see_the_sources_merged_in_registration_order() {
        let pipeline = Pipeline::new(
            vec![
                Box::new(FixedTranslator { texts: vec!["甲", "乙"] }),
                Box::new(FixedTranslator { texts: vec!["丙"] }),
            ],
            vec![Box::new(PrependFilter), Box::new(DedupFilter)],
        );
        assert_eq!(texts(&pipeline.retrieve("x", "")), vec!["★", "甲", "乙", "丙"]);
    }

    #[test]
    fn empty_encoding_retrieves_nothing() {
        assert!(Pipeline::table(dict("a\t工\t100\n")).retrieve("", "").is_empty());
    }
}
