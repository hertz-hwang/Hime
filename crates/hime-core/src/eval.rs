//! Whole-sentence accuracy evaluation (SPEC §11).
//!
//! Scores a scheme's whole-sentence decoding against a fixed corpus, so a new
//! n-gram model or a new sentence table can be compared on one number instead
//! of impressions. The evaluation is deliberately narrow:
//!
//! - **No learned data.** The per-user model is never loaded, so results from
//!   two machines are comparable and a model change is not flattered by the
//!   typer's own history. A scheme's `user_ngram` switch is ignored here.
//! - **Deterministic.** Every sentence is decoded at the same fixed candidate
//!   limit; the ranking is the decoder's, with no sampling. Two runs over the
//!   same files produce the same numbers.
//! - **Scheme-owned encoding.** The corpus stores text plus its syllables; the
//!   keys are derived from each scheme's own table (see [`Evaluator::keys_for`]).
//!   A sentence table is scored by the *shortest* code path its own entries
//!   allow, which is what a typist would press, so two tables are compared on
//!   equal footing.
//!
//! The corpus format is one JSON object per line:
//!
//! ```text
//! {"text":"在光线较弱时调整键盘亮度","pinyin":["zai","guang","xian","jiao","ruo","shi","tiao","zheng","jian","pan","liang","du"]}
//! ```
//!
//! `text` is the sentence as it should commit; `pinyin` is one syllable per
//! character, already resolved for polyphones (`调整` → `tiao zheng`, not
//! `diao zheng`). Both are fixed data: the evaluation never guesses a reading,
//! because a wrong reading would make a correct model look wrong.

use std::borrow::Cow;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::equiv::EquivChain;
use crate::ngram::NgramModel;
use crate::pinyin::syllables;
use crate::pinyin::{PinyinLexicon, PinyinTranslator};
use crate::sentence::decoder::SentenceDecoder;
use crate::translator::Translator;
use crate::sentence::lexicon::SentenceLexicon;
use crate::{CodeType, SchemeInfo, SchemeMetadata};

/// How many whole-sentence candidates the evaluation asks the decoder for.
///
/// Larger than the candidate window (`FETCH_CANDIDATES`) so the numbers are
/// measured against the decoder's own ranking rather than the window's.
pub const EVAL_CANDIDATES: usize = 10;

/// Longest sentence accepted from a corpus line, in characters.
pub const MAX_SENTENCE_CHARS: usize = 200;

/// Longest single word the encoder considers, in characters.
pub const MAX_WORD_CHARS: usize = 8;

/// Shortest word code the encoder will use, in keys.
///
/// The reference evaluation takes 简码 of at least this length
/// (`jianmaCodes(_, 2)`). A one-key code is a top-level prefix that the
/// decoder expands into multi-character words (`f` → 一 / 一定要), so pressing
/// it inside a longer stream does not stand for the character alone and would
/// silently merge with the next word's keys — the stream then decodes to a
/// different sentence.
///
/// The exception is a scheme whose metadata declares 单键出字
/// (`auto_commit = true`, `auto_commit_length = 1`): it commits the one-key
/// character before the next key arrives, so the evaluation encodes those
/// characters with one key (see `one_key_codes`).
pub const MIN_WORD_CODE: usize = 2;

/// Corpus lines whose reason is quoted back in the report.
const MAX_UNENCODABLE_EXAMPLES: usize = 20;

/// One corpus line: the sentence and one syllable per character.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct CorpusEntry {
    /// The text that should commit.
    pub text: String,
    /// One syllable per character, polyphones already resolved.
    pub pinyin: Vec<String>,
}

impl CorpusEntry {
    /// Whether the reading lines up with the text: one syllable per character,
    /// every syllable in the engine's table, at most
    /// [`MAX_SENTENCE_CHARS`] characters.
    #[must_use]
    pub fn is_well_formed(&self) -> bool {
        let chars = self.text.chars().count();
        chars > 0
            && chars <= MAX_SENTENCE_CHARS
            && chars == self.pinyin.len()
            && self.pinyin.iter().all(|syllable| syllables::is_syllable_text(syllable))
    }

    /// The typed keys a 全拼 session would receive: the syllables run together
    /// with no separators.
    #[must_use]
    pub fn full_pinyin_keys(&self) -> String {
        self.pinyin.concat()
    }
}

/// Why a corpus could not be read.
#[derive(Debug)]
pub enum CorpusError {
    Io(std::io::Error),
    /// A line is not a JSON object, or a field has the wrong type.
    Line { line: usize, message: String },
    /// A line parsed but its reading does not line up with its text.
    Malformed { line: usize, message: String },
}

impl fmt::Display for CorpusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "corpus io error: {e}"),
            Self::Line { line, message } => write!(f, "corpus line {line}: {message}"),
            Self::Malformed { line, message } => write!(f, "corpus line {line}: {message}"),
        }
    }
}

impl std::error::Error for CorpusError {}

impl From<std::io::Error> for CorpusError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Read a corpus file: one JSON object per line, blank and `#` lines skipped.
///
/// A malformed line is an error rather than a silent drop: an evaluation whose
/// denominator quietly shrank would report a better number than the scheme
/// earned.
pub fn load_corpus(path: impl AsRef<Path>) -> Result<Vec<CorpusEntry>, CorpusError> {
    let text = std::fs::read_to_string(path)?;
    parse_corpus(&text)
}

/// Parse corpus text (see [`load_corpus`]).
pub fn parse_corpus(text: &str) -> Result<Vec<CorpusEntry>, CorpusError> {
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry: CorpusEntry = serde_json::from_str(line).map_err(|e| CorpusError::Line {
            line: index + 1,
            message: e.to_string(),
        })?;
        if !entry.is_well_formed() {
            return Err(CorpusError::Malformed {
                line: index + 1,
                message: format!(
                    "text has {} characters but {} syllables (need one per character, all in the syllable table, at most {MAX_SENTENCE_CHARS} characters)",
                    entry.text.chars().count(),
                    entry.pinyin.len()
                ),
            });
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// What one decoding attempt produced for one corpus line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentenceResult {
    /// Index of the line in the corpus.
    pub index: usize,
    /// The text that should have come first.
    pub expected: String,
    /// The keys the session actually received, after scheme adaptation.
    pub keys: String,
    /// Every candidate, best first, up to [`EVAL_CANDIDATES`].
    pub candidates: Vec<String>,
    /// 1-based position of `expected` in `candidates`; 0 when absent.
    pub rank: usize,
}

impl SentenceResult {
    /// Whether the scheme put the expected sentence first.
    #[must_use]
    pub fn is_top1(&self) -> bool {
        self.rank == 1
    }

    /// Whether the expected sentence is among the first `n` candidates.
    #[must_use]
    pub fn in_top(&self, n: usize) -> bool {
        self.rank > 0 && self.rank <= n
    }
}

/// The accuracy of one scheme over one corpus.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EvalReport {
    /// Scheme folder name, for the panel.
    pub scheme: String,
    /// `metadata.toml` display name.
    pub name: String,
    /// The scheme's `type`, which decides how keys are derived.
    pub code_type: CodeType,
    /// Sentences attempted.
    pub total: usize,
    /// Corpus lines the scheme cannot spell at all. These count as failures and
    /// are reported separately, because a table that cannot encode a sentence
    /// says something different from one that ranks it second.
    pub unencodable: usize,
    /// Expected sentence ranked first.
    pub top1: usize,
    /// Expected sentence in the first five.
    pub top5: usize,
    /// Expected sentence anywhere in [`EVAL_CANDIDATES`].
    pub top_any: usize,
    /// Whole-sentence **CER** (字错率): the summed character-level edit distance
    /// from each line's top-1 candidate to the gold text, over the summed gold
    /// length. Unlike top-1 it credits a decode that is right but for one
    /// homophone, which is the Gate G2 alternative criterion (Phase 0 lists CER).
    pub cer: f64,
    /// Mean keys per character over the encodable sentences.
    pub mean_keys_per_char: f64,
    /// 键均当量: mean 键对速度当量 of the key pairs inside the encodable
    /// sentences (see [`mean_equiv_per_key`]); `None` when nothing was typed.
    pub mean_equiv_per_key: Option<f64>,
    /// Per-line detail, in corpus order.
    pub results: Vec<SentenceResult>,
    /// Up to [`MAX_UNENCODABLE_EXAMPLES`] unspellable lines, `text: reason`.
    pub unencodable_examples: Vec<String>,
}

impl EvalReport {
    /// `top1 / total` as a percentage; 0 for an empty corpus.
    #[must_use]
    pub fn top1_percent(&self) -> f64 {
        percent(self.top1, self.total)
    }

    /// `top5 / total` as a percentage.
    #[must_use]
    pub fn top5_percent(&self) -> f64 {
        percent(self.top5, self.total)
    }

    /// `top_any / total` as a percentage.
    #[must_use]
    pub fn top_any_percent(&self) -> f64 {
        percent(self.top_any, self.total)
    }

    /// Whole-sentence CER as a percentage (see [`Self::cer`]).
    #[must_use]
    pub fn cer_percent(&self) -> f64 {
        self.cer * 100.0
    }

    /// The lines this scheme got wrong, absent ones before low-ranked ones.
    #[must_use]
    pub fn misses(&self) -> Vec<&SentenceResult> {
        let mut misses: Vec<&SentenceResult> =
            self.results.iter().filter(|result| !result.is_top1()).collect();
        misses.sort_by_key(|result| (result.rank != 0, result.rank));
        misses
    }

    /// How many lines the scheme encoded but did not put first: the rows
    /// [`misses_tsv`] writes. Unencodable lines are absent from it, so they are
    /// absent here too.
    #[must_use]
    pub fn miss_count(&self) -> usize {
        self.results.len() - self.top1
    }

    /// The 错句 of this run as a TSV document (see [`misses_tsv`]).
    #[must_use]
    pub fn misses_tsv(&self) -> String {
        misses_tsv(&self.results)
    }
}

/// Header row of the 错句 TSV (see [`misses_tsv`]).
pub const MISS_TSV_HEADER: &str = "原句\t编码串\t实际首选\t正确候选实际排位";

/// 错句导出：every encoded sentence whose first candidate is not the gold text,
/// as a TSV document with [`MISS_TSV_HEADER`] as its first row.
///
/// Four columns per row, in corpus order:
///
/// 1. 原句 — the text that should have committed;
/// 2. 编码串 — the keys the scheme actually received;
/// 3. 实际首选 — the candidate that did come first (empty when the decoder
///    produced none);
/// 4. 正确候选实际排位 — the 1-based position of the gold text among the
///    [`EVAL_CANDIDATES`] candidates; `0` means it is not in the list at all.
///
/// Lines the scheme could not encode have no keys and no first candidate, so
/// they get no row; [`EvalReport::unencodable`] is the count of those.
///
/// Corpus order keeps the file comparable line by line with the corpus itself;
/// a reader who wants the worst failures first sorts on the last column. The
/// document starts with a UTF-8 BOM because its destination is a spreadsheet,
/// which reads Han text correctly only when the encoding is declared.
#[must_use]
pub fn misses_tsv(results: &[SentenceResult]) -> String {
    let mut text = String::from("\u{feff}");
    text.push_str(MISS_TSV_HEADER);
    text.push('\n');
    for result in results.iter().filter(|result| !result.is_top1()) {
        let first = result.candidates.first().map_or("", String::as_str);
        text.push_str(&tsv_field(&result.expected));
        text.push('\t');
        text.push_str(&tsv_field(&result.keys));
        text.push('\t');
        text.push_str(&tsv_field(first));
        text.push('\t');
        text.push_str(&result.rank.to_string());
        text.push('\n');
    }
    text
}

/// One TSV field: a table or line break inside a stored candidate would shift
/// or split the row, so it becomes a space.
fn tsv_field(value: &str) -> Cow<'_, str> {
    if value.contains(['\t', '\n', '\r']) {
        Cow::Owned(value.replace(['\t', '\n', '\r'], " "))
    } else {
        Cow::Borrowed(value)
    }
}

fn percent(part: usize, total: usize) -> f64 {
    if total == 0 {
        return 0.0;
    }
    part as f64 / total as f64 * 100.0
}

/// Character-level edit distance (insert/delete/substitute, each cost 1) between
/// `a` and `b`. Two-row dynamic programming over code points; the eval's CER
/// denominator is gold length, so the score is a true 字错率.
fn char_edit_distance(a: &str, b: &str) -> usize {
    let left: Vec<char> = a.chars().collect();
    let right: Vec<char> = b.chars().collect();
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }
    let mut prev: Vec<usize> = (0..=right.len()).collect();
    let mut cur: Vec<usize> = vec![0; right.len() + 1];
    for (i, &ca) in left.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in right.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[right.len()]
}

/// 键均当量: the mean 键对速度当量 of the key pairs inside the encoded
/// sentences (the table `data/equivalence.txt`, SPEC §11.3).
///
/// Each sentence is one continuous stretch of keys — the typist does not lift
/// between the words a code was built from — and the chain restarts at the next
/// sentence, so no pair spans two of them. The average is over every priced pair
/// of the run rather than over per-sentence averages, because a pair counts as
/// often as it is pressed.
///
/// This is effort, not length: two tables with the same 键/字 can still need
/// different stretches of the hand, which is the comparison [`EvalReport`]
/// cannot make from key counts alone.
fn mean_equiv_per_key(results: &[SentenceResult]) -> Option<f64> {
    let mut chain = EquivChain::default();
    for result in results {
        chain.break_chain();
        chain.extend_chars(&result.keys);
    }
    chain.mean()
}

/// Why the evaluation could not run at all.
#[derive(Debug)]
pub enum EvalError {
    /// The scheme folder could not be loaded.
    Scheme(String),
    /// The scheme decodes words, so there is no whole-sentence stage to score.
    NotSentence,
    /// A scheme or model file failed to load.
    Load(String),
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scheme(message) => write!(f, "{message}"),
            Self::NotSentence => {
                write!(f, "the scheme decodes words, it has no whole-sentence stage")
            }
            Self::Load(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for EvalError {}

/// One scheme prepared for scoring: the decoder and how a corpus line becomes
/// the keys that scheme expects.
enum Source {
    /// 全拼: the shared table plus the sentence stage, wired exactly as a
    /// session wires them.
    Pinyin { translator: PinyinTranslator },
    /// 形码整句: the shortest table path for the sentence, decoded whole.
    Sentence {
        lexicon: Arc<SentenceLexicon>,
        model: Arc<NgramModel>,
        delta4: Option<Arc<crate::delta4::Delta4>>,
        word_lm: Option<Arc<crate::word_lm::WordNgramModel>>,
        /// The scheme declares 单键出字: `auto_commit` on and
        /// `auto_commit_length = 1` (see [`one_key_codes`]). Encode with the
        /// table's one-key codes and let the decoder read them mid-stream.
        one_key_codes: bool,
    },
}

/// Resolve the 4-gram delta table for an evaluation against `model_path`:
/// honors `HIME_DELTA4` (`none`/`0`/`off` disables; a file path overrides),
/// otherwise checks `sentence-delta4.h4d` right beside `model_path` so an
/// evaluation is independent of `HIME_CONFIG_HOME`, falling back to
/// [`crate::delta4::shared`].
fn resolve_eval_delta4(model_path: &Path) -> Option<Arc<crate::delta4::Delta4>> {
    if !crate::delta4::enabled() {
        return None;
    }
    if let Some(path) = std::env::var_os("HIME_DELTA4") {
        return crate::delta4::Delta4::load(path).ok().map(Arc::new);
    }
    if let Some(sibling) = model_path.parent().map(|d| d.join(crate::paths::DELTA4_FILE_NAME)) {
        if sibling.is_file() {
            if let Ok(table) = crate::delta4::Delta4::load(&sibling) {
                return Some(Arc::new(table));
            }
        }
    }
    crate::delta4::shared()
}

/// Resolve the optional HFNGMF v2 word-level model (`.hwng`) for an evaluation
/// against `model_path`, mirroring [`resolve_eval_delta4`].
fn resolve_eval_word_lm(model_path: &Path) -> Option<Arc<crate::word_lm::WordNgramModel>> {
    if !crate::word_lm::enabled() {
        return None;
    }
    if let Some(path) = std::env::var_os("HIME_WORD_LM") {
        return crate::word_lm::WordNgramModel::load(path).ok().map(Arc::new);
    }
    if let Some(sibling) = model_path.parent().map(|d| d.join(crate::paths::WORD_LM_FILE_NAME)) {
        if sibling.is_file() {
            if let Ok(wlm) = crate::word_lm::WordNgramModel::load(&sibling) {
                return Some(Arc::new(wlm));
            }
        }
    }
    crate::word_lm::shared()
}

/// Whether a scheme's table is meant for 单键出字: its `metadata.toml` sets
/// `auto_commit = true` and `auto_commit_length = 1`. In such a scheme a
/// one-key code commits its character as soon as the next key arrives, so a
/// typist really does spell the sentence with one key per one-key character.
/// Every other 形码整句 scheme keeps [`MIN_WORD_CODE`]: a one-key code there is
/// only a top-level prefix and cannot stand for the character inside a longer
/// stream (SPEC §11.2).
fn one_key_codes(metadata: &SchemeMetadata) -> bool {
    metadata.code_type == CodeType::XingmaSentence
        && metadata.auto_commit
        && metadata.auto_commit_length == 1
}

/// Shortest word code the encoder may use for a scheme.
fn min_word_code(one_key_codes: bool) -> usize {
    if one_key_codes {
        1
    } else {
        MIN_WORD_CODE
    }
}

/// A loaded scheme, ready to be scored against a corpus.
pub struct Evaluator {
    info: SchemeInfo,
    source: Source,
}

impl fmt::Debug for Evaluator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Evaluator")
            .field("scheme", &self.info.dir)
            .field("code_type", &self.info.metadata.code_type)
            .finish_non_exhaustive()
    }
}

/// Corpus size below which the run stays on one thread: spawning workers for a
/// handful of sentences costs more than it saves.
const PARALLEL_THRESHOLD: usize = 64;

/// Most worker threads a run spawns. The work is CPU-bound and per-sentence
/// independent, so this is only bounded to keep a 16-core machine from
/// oversubscribing.
const MAX_WORKERS: usize = 16;

impl Evaluator {
    /// Prepare one scheme folder.
    ///
    /// `pinyin_table` is the shared 全拼 lexicon a 全拼 scheme reads (the
    /// user's `data/schemes/pinyin/py.hdict`); a 形码整句 scheme reads its own
    /// table instead. `model_path` is the `.hng` file to score with.
    ///
    /// The learned user model is never attached — that is the point of the
    /// evaluation (see the module note).
    pub fn load(
        info: &SchemeInfo,
        pinyin_table: impl AsRef<Path>,
        model_path: impl AsRef<Path>,
    ) -> Result<Self, EvalError> {
        let model_path = model_path.as_ref();
        let model = Arc::new(
            NgramModel::load(model_path)
                .map_err(|e| EvalError::Load(format!("n-gram model: {e}")))?,
        );
        let delta4 = resolve_eval_delta4(model_path);
        let word_lm = resolve_eval_word_lm(model_path);
        let source = match info.metadata.code_type {
            CodeType::Quanpin => {
                let lexicon = Arc::new(
                    PinyinLexicon::parse_file(pinyin_table)
                        .map_err(|e| EvalError::Load(format!("全拼 table: {e}")))?,
                );
                // `with_model` and no `.with_user_ngram`: the evaluation never
                // attaches learned data (module note). Optional `.h4d` and
                // `.hwng` models are resolved beside `model_path` (or via
                // `HIME_DELTA4` / `HIME_WORD_LM` / `shared()`).
                Source::Pinyin {
                    translator: PinyinTranslator::with_model(lexicon, model)
                        .with_delta4(delta4)
                        .with_word_lm(word_lm),
                }
            }
            CodeType::XingmaSentence => {
                let table = info
                    .table
                    .as_deref()
                    .ok_or_else(|| EvalError::Load("the scheme ships no table".into()))?;
                let lexicon = Arc::new(SentenceLexicon::load(table).map_err(|e| {
                    EvalError::Load(format!("sentence table {table}: {e}"))
                })?);
                Source::Sentence {
                    lexicon,
                    model,
                    delta4,
                    word_lm,
                    one_key_codes: one_key_codes(&info.metadata),
                }
            }
            // 双拼 has no sentence stage of its own: its keys resolve to 全拼,
            // which the 全拼 scheme already scores. A word-table 形码 scheme
            // has no whole-sentence decoding at all.
            CodeType::Shuangpin | CodeType::Xingma => return Err(EvalError::NotSentence),
        };
        Ok(Self { info: info.clone(), source })
    }

    /// The scheme this evaluator scores.
    #[must_use]
    pub fn info(&self) -> &SchemeInfo {
        &self.info
    }

    /// Score a 形码整句 table directly, with no scheme folder around it.
    ///
    /// The CLI path for "try this table against that model": a table author can
    /// drop a candidate `.txt` anywhere and score it without assembling a
    /// `metadata.toml`. `name` only labels the report.
    pub fn from_sentence_table(
        table: impl AsRef<Path>,
        model: impl AsRef<Path>,
        name: &str,
    ) -> Result<Self, EvalError> {
        let table = table.as_ref();
        let model_path = model.as_ref();
        let model = Arc::new(
            NgramModel::load(model_path)
                .map_err(|e| EvalError::Load(format!("n-gram model: {e}")))?,
        );
        let delta4 = resolve_eval_delta4(model_path);
        let word_lm = resolve_eval_word_lm(model_path);
        let lexicon = Arc::new(
            SentenceLexicon::load(table)
                .map_err(|e| EvalError::Load(format!("sentence table {}: {e}", table.display())))?,
        );
        let info = SchemeInfo {
            dir: name.to_string(),
            path: table.display().to_string(),
            table: Some(table.display().to_string()),
            spelling: None,
            metadata: crate::SchemeMetadata {
                name: name.to_string(),
                code_type: CodeType::XingmaSentence,
                ..crate::SchemeMetadata::default()
            },
        };
        Ok(Self {
            info,
            source: Source::Sentence { lexicon, model, delta4, word_lm, one_key_codes: false },
        })
    }

    /// The keys one corpus line becomes under this scheme, or the reason the
    /// scheme cannot spell it. An unspellable line is a property of the table
    /// and is reported, never silently skipped.
    #[must_use]
    pub fn keys_for(&self, entry: &CorpusEntry) -> Result<String, String> {
        match &self.source {
            Source::Pinyin { .. } => Ok(entry.full_pinyin_keys()),
            Source::Sentence { lexicon, one_key_codes, .. } => {
                sentence_keys(&entry.text, lexicon, min_word_code(*one_key_codes))
            }
        }
    }

    /// Score one corpus line: the keys, the candidates, and where the expected
    /// sentence landed. `Err` carries why the scheme cannot spell it.
    pub fn evaluate_one(&self, entry: &CorpusEntry) -> Result<SentenceResult, String> {
        let keys = self.keys_for(entry)?;
        let candidates = match &self.source {
            Source::Pinyin { translator } => decode_pinyin(translator, &keys),
            Source::Sentence { lexicon, model, delta4, word_lm, one_key_codes } => {
                decode_sentence(
                    model,
                    lexicon,
                    delta4.as_deref(),
                    word_lm.as_deref(),
                    &keys,
                    *one_key_codes,
                )
            }
        };
        let rank = candidates
            .iter()
            .position(|candidate| candidate == &entry.text)
            .map_or(0, |slot| slot + 1);
        Ok(SentenceResult {
            index: 0,
            expected: entry.text.clone(),
            keys,
            candidates,
            rank,
        })
    }

    /// Score the whole corpus.
    ///
    /// Work is split across threads once the corpus is large enough to pay for
    /// it; results come back in corpus order either way, so the report is
    /// identical to a single-threaded run. `progress` runs after each chunk
    /// (done, total) so a shell can draw a bar.
    pub fn run(&self, corpus: &[CorpusEntry], progress: &mut dyn FnMut(usize, usize)) -> EvalReport {
        let scored: Vec<(usize, Result<SentenceResult, String>)> = if corpus.len() < PARALLEL_THRESHOLD {
            corpus
                .iter()
                .enumerate()
                .map(|(index, entry)| (index, self.evaluate_one(entry)))
                .collect()
        } else {
            self.run_parallel(corpus, progress)
        };

        let mut results = Vec::with_capacity(corpus.len());
        let mut unencodable = 0usize;
        let mut examples = Vec::new();
        let mut top1 = 0usize;
        let mut top5 = 0usize;
        let mut top_any = 0usize;
        let mut key_total = 0usize;
        let mut char_total = 0usize;
        let mut edit_total = 0usize;
        let mut gold_total = 0usize;

        for (index, outcome) in scored {
            match outcome {
                Ok(mut result) => {
                    result.index = index;
                    if result.rank == 1 {
                        top1 += 1;
                    }
                    if result.in_top(5) {
                        top5 += 1;
                    }
                    if result.rank > 0 {
                        top_any += 1;
                    }
                    key_total += result.keys.chars().count();
                    char_total += corpus[index].text.chars().count();
                    // CER is over the top-1 candidate, present or not; an empty
                    // answer costs one insertion per gold character.
                    let top1_text = result.candidates.first().map(String::as_str).unwrap_or("");
                    edit_total += char_edit_distance(top1_text, &corpus[index].text);
                    gold_total += corpus[index].text.chars().count();
                    results.push(result);
                }
                Err(reason) => {
                    unencodable += 1;
                    let gold_chars = corpus[index].text.chars().count();
                    gold_total += gold_chars;
                    edit_total += gold_chars;
                    if examples.len() < MAX_UNENCODABLE_EXAMPLES {
                        examples.push(format!("{}: {reason}", corpus[index].text));
                    }
                }
            }
        }
        if corpus.len() < PARALLEL_THRESHOLD {
            progress(corpus.len(), corpus.len());
        }

        EvalReport {
            scheme: self.info.dir.clone(),
            name: self.info.metadata.name.clone(),
            code_type: self.info.metadata.code_type,
            total: corpus.len(),
            unencodable,
            top1,
            top5,
            top_any,
            cer: if gold_total == 0 {
                0.0
            } else {
                edit_total as f64 / gold_total as f64
            },
            mean_keys_per_char: if char_total == 0 {
                0.0
            } else {
                key_total as f64 / char_total as f64
            },
            mean_equiv_per_key: mean_equiv_per_key(&results),
            results,
            unencodable_examples: examples,
        }
    }

    /// Split the corpus across worker threads. Each worker owns a contiguous
    /// range and returns `(index, outcome)` pairs, so the caller can put the
    /// results back in corpus order without a lock.
    fn run_parallel(
        &self,
        corpus: &[CorpusEntry],
        progress: &mut dyn FnMut(usize, usize),
    ) -> Vec<(usize, Result<SentenceResult, String>)> {
        let workers = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_WORKERS)
            .min(corpus.len());
        let chunk = corpus.len().div_ceil(workers);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let total = corpus.len();

        std::thread::scope(|scope| {
            let handles: Vec<_> = corpus
                .chunks(chunk)
                .enumerate()
                .map(|(chunk_index, slice)| {
                    let done = &done;
                    let base = chunk_index * chunk;
                    scope.spawn(move || {
                        let mut out = Vec::with_capacity(slice.len());
                        for (offset, entry) in slice.iter().enumerate() {
                            out.push((base + offset, self.evaluate_one(entry)));
                        }
                        let finished =
                            done.fetch_add(slice.len(), std::sync::atomic::Ordering::Relaxed)
                                + slice.len();
                        (finished, out)
                    })
                })
                .collect();

            let mut merged = Vec::with_capacity(total);
            for handle in handles {
                let (finished, out) = handle.join().expect("evaluation worker panicked");
                progress(finished.min(total), total);
                merged.extend(out);
            }
            merged.sort_unstable_by_key(|(index, _)| *index);
            merged
        })
    }
}

/// Whole-sentence candidates for a 全拼 query, built exactly as a session
/// builds them.
///
/// This calls the real [`PinyinTranslator`], not the sentence decoder alone:
/// the translator puts whole-sentence candidates first and fills the window
/// with table words, 简拼 and prefix words behind them (SPEC §8.2). Scoring
/// the decoder alone would report a different number from what a typist sees,
/// which is the one thing this evaluation must not do.
fn decode_pinyin(translator: &PinyinTranslator, keys: &str) -> Vec<String> {
    translator
        .translate(keys, EVAL_CANDIDATES)
        .into_iter()
        .map(|candidate| candidate.text)
        .collect()
}

/// Whole-sentence candidates for a 形码整句 code, best first.
///
/// `one_key_codes` admits the table's one-key codes inside the stream (see
/// [`one_key_codes`]); the live session commits such a character before the
/// next key arrives, so the evaluation reads the whole stream at once instead.
fn decode_sentence(
    model: &NgramModel,
    lexicon: &SentenceLexicon,
    delta4: Option<&crate::delta4::Delta4>,
    word_lm: Option<&crate::word_lm::WordNgramModel>,
    code: &str,
    one_key_codes: bool,
) -> Vec<String> {
    // `allow_duplicate_single` on: the reference default the session uses
    // (SPEC §7.3), so the ranking matches what a typist would see.
    SentenceDecoder::decode_with_models_policy(
        model,
        lexicon,
        None,
        delta4,
        word_lm,
        code,
        "",
        true,
        one_key_codes,
    )
    .into_iter()
    .map(|candidate| candidate.text)
    .take(EVAL_CANDIDATES)
    .collect()
}

/// The keys a 形码 typist would press for `text`: longest-match word encoding
/// over the table's first-candidate 简码.
///
/// This is the reference `SentenceEval.encode` rule, and the same one
/// `tests/sentence_decode.rs` uses:
///
/// 1. Map each word to its **shortest usable code** of at least `min_code`
///    keys ([`MIN_WORD_CODE`], or `1` for a 单键出字 scheme). A multi-character
///    word needs a code whose first candidate is that word — a lower-ranked
///    phrase would need a selection key. A single character takes any rank:
///    the decoder's 单字重码组句 (`allow_duplicate_single`) admits it without a
///    selection.
/// 2. Walk the sentence left to right and take the longest word the map has,
///    which is how a typist segments a sentence when typing abbreviated codes.
///
/// A shortest-path search (fewest keys overall) looks appealing but is wrong
/// here: 形码整句 简码 are per-word abbreviations, so a phrase code the table
/// happens to list does not stand for that phrase inside a longer code string.
/// The decoder reads the stream word by word; feeding it a phrase code merges
/// keys the model expects to be split. The result is a different sentence,
/// which would blame the scheme for the evaluator's mistake.
fn sentence_keys(
    text: &str,
    lexicon: &SentenceLexicon,
    min_code: usize,
) -> Result<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut keys = String::new();
    let mut position = 0usize;
    while position < chars.len() {
        let mut hit: Option<(String, usize)> = None;
        let limit = MAX_WORD_CHARS.min(chars.len() - position);
        for word_length in (1..=limit).rev() {
            let word: String = chars[position..position + word_length].iter().collect();
            if let Some(code) = usable_code(lexicon, &word, min_code) {
                hit = Some((code, word_length));
                break;
            }
        }
        let Some((code, word_length)) = hit else {
            return Err(format!(
                "the table has no usable code for {:?} in {text:?}",
                chars[position]
            ));
        };
        keys.push_str(&code);
        position += word_length;
    }
    Ok(keys)
}

/// The shortest code that can spell `word` while the decoder will accept it,
/// of at least `min_code` keys.
///
/// For a multi-character word that means its first candidate: a lower-ranked
/// phrase needs a selection key. A single character is different — the
/// decoder's 单字重码组句 (`allow_duplicate_single`) admits every rank on the
/// generated path, so a rank-2 single code is typed without any selection.
fn usable_code(lexicon: &SentenceLexicon, word: &str, min_code: usize) -> Option<String> {
    let single = word.chars().count() == 1;
    lexicon
        .spellings_for(word)
        .iter()
        .find(|code| {
            code.chars().count() >= min_code
                && lexicon.edges(code).is_some_and(|edges| {
                    edges
                        .iter()
                        .any(|edge| edge.text == word && (single || edge.rank == 1))
                })
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cer_counts_substitutions_insertions_and_deletions() {
        // Identical strings cost nothing.
        assert_eq!(char_edit_distance("你好", "你好"), 0);
        // One substitution (的 -> 得).
        assert_eq!(char_edit_distance("得到", "得的"), 1);
        // Pure insertion / deletion are symmetric on the shorter side.
        assert_eq!(char_edit_distance("abc", "abxc"), 1);
        assert_eq!(char_edit_distance("abxc", "abc"), 1);
        // Empty sides cost the other's length.
        assert_eq!(char_edit_distance("", "你好"), 2);
        assert_eq!(char_edit_distance("你好", ""), 2);
    }

    fn keys(keys: &str) -> SentenceResult {
        SentenceResult {
            index: 0,
            expected: String::new(),
            keys: keys.to_string(),
            candidates: Vec::new(),
            rank: 0,
        }
    }

    /// One scored line: the gold text, the keys, the candidates, and the
    /// position the gold text took (`0` when it took none).
    fn row(expected: &str, keys: &str, candidates: &[&str], rank: usize) -> SentenceResult {
        SentenceResult {
            index: 0,
            expected: expected.to_string(),
            keys: keys.to_string(),
            candidates: candidates.iter().map(|text| (*text).to_string()).collect(),
            rank,
        }
    }

    #[test]
    fn miss_rows_export_the_four_columns_in_corpus_order() {
        let rows = [
            row("你好", "nihao", &["你好", "拟好"], 1),
            row("光线", "guangxian", &["光明", "光线"], 2),
            row("某某", "moumou", &["某种"], 0),
        ];
        let text = misses_tsv(&rows);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], format!("\u{feff}{MISS_TSV_HEADER}"));
        // A line whose first candidate is correct is not a 错句; the two
        // failures keep the order the corpus had.
        assert_eq!(
            &lines[1..],
            &["光线\tguangxian\t光明\t2", "某某\tmoumou\t某种\t0"]
        );
    }

    #[test]
    fn a_run_without_a_single_miss_still_carries_the_header() {
        let rows = [row("你好", "nihao", &["你好"], 1)];
        assert_eq!(misses_tsv(&rows), format!("\u{feff}{MISS_TSV_HEADER}\n"));
    }

    #[test]
    fn a_decoder_that_offered_nothing_leaves_the_first_candidate_empty() {
        let rows = [row("你好", "nihao", &[], 0)];
        let line = misses_tsv(&rows).lines().nth(1).expect("one row").to_owned();
        assert_eq!(line, "你好\tnihao\t\t0");
    }

    #[test]
    fn separators_inside_a_field_cannot_split_a_row() {
        let rows = [row("甲\t乙", "ab", &["一\n二"], 2)];
        let line = misses_tsv(&rows).lines().nth(1).expect("one row").to_owned();
        assert_eq!(line, "甲 乙\tab\t一 二\t2");
    }

    #[test]
    fn a_sentence_prices_no_pair_with_the_next_one() {
        let results = vec![keys("ab"), keys("ba")];
        let table = crate::equiv::table();
        // Concatenating the two encodings would add a third pair, (b, b), that
        // no typist ever pressed.
        let expected = (table.pair('a', 'b').unwrap() + table.pair('b', 'a').unwrap()) / 2.0;
        assert_eq!(mean_equiv_per_key(&results), Some(expected));
    }

    #[test]
    fn pairs_are_pooled_over_the_run() {
        let single = mean_equiv_per_key(&[keys("ab")]);
        let twice = mean_equiv_per_key(&[keys("ab"), keys("ab")]);
        assert_eq!(single, twice, "repeating a pair cannot move its own mean");

        let mixed = mean_equiv_per_key(&[keys("ab"), keys("cd")]);
        let table = crate::equiv::table();
        let expected = (table.pair('a', 'b').unwrap() + table.pair('c', 'd').unwrap()) / 2.0;
        assert_eq!(mixed, Some(expected));
    }

    #[test]
    fn a_run_without_a_single_pair_has_no_average() {
        assert_eq!(mean_equiv_per_key(&[]), None);
        assert_eq!(mean_equiv_per_key(&[keys("a"), keys("b")]), None);
    }

    #[test]
    fn one_key_codes_need_auto_commit_at_length_one() {
        let sentence = SchemeMetadata {
            code_type: CodeType::XingmaSentence,
            ..SchemeMetadata::default()
        };
        let one_key = SchemeMetadata {
            auto_commit: true,
            auto_commit_length: 1,
            ..sentence.clone()
        };
        assert!(one_key_codes(&one_key));
        assert_eq!(min_word_code(one_key_codes(&one_key)), 1);

        // Every condition matters: the sentence type, the switch, and length 1.
        assert!(!one_key_codes(&sentence));
        assert!(!one_key_codes(&SchemeMetadata {
            auto_commit: true,
            auto_commit_length: 2,
            ..sentence.clone()
        }));
        assert!(!one_key_codes(&SchemeMetadata {
            auto_commit: false,
            auto_commit_length: 1,
            ..sentence.clone()
        }));
        assert!(!one_key_codes(&SchemeMetadata {
            code_type: CodeType::Xingma,
            ..one_key.clone()
        }));
        assert_eq!(min_word_code(false), MIN_WORD_CODE);
    }

    #[test]
    fn sentence_keys_honour_the_minimum_code_length() {
        let lexicon = SentenceLexicon::parse("的\te\n的\tde\n是\tu\n是\tsu\n");
        assert_eq!(sentence_keys("的是", &lexicon, 2).unwrap(), "desu");
        assert_eq!(sentence_keys("的是", &lexicon, 1).unwrap(), "eu");
    }
}
