//! Whole-sentence beam search (port of the reference `SentenceDecoder`).
//!
//! The key stream is a chain of shape-code words. A *word graph* (`lexicon`)
//! says which words start at each position; this decoder walks the stream left
//! to right, keeping at each position a *beam* of candidate prefixes scored by
//! the [`crate::ngram`] model, and returns the highest-scoring complete
//! sentences.
//!
//! Faithful to the reference deterministic core, which is what 形码整句 is:
//!
//! - same-text states merge their probability mass (`massScore`) by
//!   log-sum-exp, while the kept representative is chosen by max-rank, then
//!   score, then fewer edges;
//! - each position is de-duplicated and truncated to the beam width before it
//!   is expanded;
//! - a whole-input edge (the key stream is exactly one lexicon entry, however
//!   many characters it has: `f` → 一, 一定要) keeps lexicon order, and no
//!   learned model re-ranks it; the whole-input rule survives a missing user
//!   model, while multi-word segmentations compete by score as always;
//! - candidates are scored to the end with an EOS transition.
//!
//! Deferred, exactly as gated off in the reference when there is no user data (each is
//! an additive score term that reduces to these code paths when inactive): the
//! learning channels (session cache / user n-gram / correction), the
//! Aho-Corasick supplement, the per-session incremental lattice (latency only
//! — every call rebuilds from scratch here), pinyin, and the probabilistic
//! early-commit overlay. The score-`massScore` split is kept: `massScore`
//! drops only the whole-code single-character reward and drives the
//! (deferred) auto-commit confidence, so it stays a calibrated probability.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use super::config::*;
use super::lexicon::{SentenceEdge, SentenceLexicon};
use crate::ngram::{NgramModel, CP_BOS, CP_EOS};
use crate::user_ngram::UserNgram;

/// Weight of an edge's word-level association term (the character PMI of
/// [`SentenceEdge::association`], plan Phase 2 item 2). A table without a
/// frequency column has every `association == 0`, so this multiplies zero and the
/// decode is bit-identical (SPEC §7.3's un-reordered baseline).
///
/// 1.0: swept 0.5 / 0.75 / 1.0 / 1.25 / 1.5 / 2.0 on the full 50k set with the
/// row-matched `pairedmc` (99.21 / 99.25 / **99.27** / 99.25 / 99.23 / 99.20 %),
/// and 1.0 is the best point on the odd *and* the even half independently
/// (dev 99.284 % / test 99.260 %), so the choice is not fitted to the lines it
/// is reported on. Because the term is a pure log-probability, 1.0 is also the
/// only scale-free point: any other weight needs rescaling per corpus.
const WORD_ASSOCIATION_WEIGHT: f64 = 1.0;

/// One whole-sentence candidate. `segmented` is the ␣-joined code split of the
/// winning path (used for display and, later, learning); `confidence` is the
/// `massScore`-based score the early-commit overlay would consume.
#[derive(Debug, Clone, PartialEq)]
pub struct SentenceCandidate {
    /// The sentence text to commit.
    pub text: String,
    /// The code split behind `text`, e.g. `jin tian tian qi`.
    pub segmented: String,
    /// Final score including the EOS transition (drives candidate ordering).
    pub score: f64,
    /// Probability mass, score minus the whole-code single-character reward.
    pub confidence: f64,
    /// Highest edge rank on the path (1 = every word was the table's first).
    pub max_rank: u32,
    /// Number of word edges on the path.
    pub edge_count: u32,
}

/// A beam-search state: one sentence prefix covering the first `raw_length`
/// keys. States form a parent chain (`previous`); `mass` is the only field
/// that mutates after creation (it is merged during aggregation).
struct SentenceState {
    score: f64,
    mass: Cell<f64>,
    text: String,
    prev2: u32,
    prev1: u32,
    max_rank: u32,
    previous: Option<Rc<SentenceState>>,
    raw_length: usize,
    edge_count: u32,
}

/// A beam bucket: candidate states that end at one code position. States are
/// kept loose until the bucket grows, then frozen one-per-text; `truncated`
/// records that a de-dup dropped states (it invalidates early-commit).
#[derive(Default)]
struct Bucket {
    items: Vec<Rc<SentenceState>>,
    aggregated: bool,
    truncated: bool,
}

/// `log(exp(a) + exp(b))`, computed around the larger term to stay finite.
fn logsumexp(left: f64, right: f64) -> f64 {
    let maximum = left.max(right);
    if maximum == f64::NEG_INFINITY {
        return f64::NEG_INFINITY;
    }
    maximum + ((left - maximum).exp() + (right - maximum).exp()).ln()
}

/// Kept-representative rule for two same-text states: lower max-rank wins, then
/// higher score, then fewer edges (reference `duplicateBetter`).
fn duplicate_better(item: &SentenceState, previous: &SentenceState) -> bool {
    if item.max_rank != previous.max_rank {
        return item.max_rank < previous.max_rank;
    }
    if item.score != previous.score {
        return item.score > previous.score;
    }
    item.edge_count < previous.edge_count
}

/// Score-first ordering (segmented paths): score, then max-rank, then text.
/// (the reference's state-level rank-first comparator is unused even there; emit ranks
/// whole-input single edges via the completed candidate comparator instead.)
fn state_better_score_first(a: &Rc<SentenceState>, b: &Rc<SentenceState>) -> bool {
    if a.score == b.score {
        if a.max_rank != b.max_rank {
            return a.max_rank < b.max_rank;
        }
        return a.text < b.text;
    }
    a.score > b.score
}

/// `better` as an `Ordering` for `sort_by` (descending preference, stable on ties).
fn cmp_by<T>(better: &impl Fn(&T, &T) -> bool, a: &T, b: &T) -> Ordering {
    if better(a, b) {
        Ordering::Less
    } else if better(b, a) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn sort_by_better<T>(values: &mut [T], better: &impl Fn(&T, &T) -> bool) {
    values.sort_by(|a, b| cmp_by(better, a, b));
}

/// Keep the `limit` best of `values` (a min-heap keyed on `better`, so the root
/// is the worst item kept), returned best-first. Port of `selectExactTop`.
fn select_exact_top<T>(
    values: Vec<T>,
    limit: usize,
    better: &impl Fn(&T, &T) -> bool,
) -> Vec<T> {
    if limit == 0 {
        return Vec::new();
    }
    let mut heap: Vec<T> = Vec::with_capacity(limit.min(values.len()));
    for item in values {
        if heap.len() < limit {
            heap.push(item);
            let last = heap.len() - 1;
            heap_sift_up(&mut heap, last, better);
        } else if better(&item, &heap[0]) {
            heap[0] = item;
            heap_sift_down(&mut heap, 0, better);
        }
    }
    sort_by_better(&mut heap, better);
    heap
}

fn heap_sift_up<T>(heap: &mut [T], start: usize, better: &impl Fn(&T, &T) -> bool) {
    let mut index = start;
    while index > 0 {
        let parent = (index - 1) / 2;
        if better(&heap[parent], &heap[index]) {
            heap.swap(parent, index);
            index = parent;
        } else {
            break;
        }
    }
}

fn heap_sift_down<T>(heap: &mut [T], start: usize, better: &impl Fn(&T, &T) -> bool) {
    let mut index = start;
    loop {
        let left = index * 2 + 1;
        if left >= heap.len() {
            return;
        }
        let mut worse = left;
        let right = left + 1;
        if right < heap.len() && better(&heap[left], &heap[right]) {
            worse = right;
        }
        if better(&heap[index], &heap[worse]) {
            heap.swap(index, worse);
            index = worse;
        } else {
            return;
        }
    }
}

/// A complete sentence scored to the end (with EOS), before it becomes a
/// [`SentenceCandidate`]. It keeps the winning `path` and its `confidence`
/// because the early-commit evidence walks the path's raw boundaries and
/// weights every candidate by its probability mass; the public candidate drops
/// the path.
#[derive(Clone)]
struct Completed {
    score: f64,
    confidence: f64,
    text: String,
    max_rank: u32,
    edge_count: u32,
    segmented: String,
    /// Whether the path has more than one word (a real segmentation).
    segmented_path: bool,
    /// The state chain behind this candidate (its parent links carry the raw
    /// boundaries the early-commit evidence needs).
    path: Rc<SentenceState>,
}

/// Strip the decoder-internal `path` to hand a caller the public candidate.
fn candidate_of(completed: Completed) -> SentenceCandidate {
    SentenceCandidate {
        text: completed.text,
        segmented: completed.segmented,
        score: completed.score,
        confidence: completed.confidence,
        max_rank: completed.max_rank,
        edge_count: completed.edge_count,
    }
}

/// Prefix posterior evidence for one `(text, raw boundary)` over the decode
/// pool (port of `SentencePrefixEvidence`). `share` is this prefix's probability
/// mass over the whole pool; `boundary_share` is the mass that ends a word at
/// exactly this raw position, and `boundary_closed` marks that every pool path
/// agrees the sentence splits there (the reference's closed-boundary gate).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrefixEvidence {
    pub(crate) text: String,
    pub(crate) raw_length: usize,
    pub(crate) share: f64,
    pub(crate) boundary_share: f64,
    pub(crate) boundary_closed: bool,
    pub(crate) text_char_count: usize,
}

/// Early-commit evidence from one decode (port of `SentenceEarlyEvidence`).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct EarlyEvidence {
    pub(crate) prefixes: Vec<PrefixEvidence>,
    /// An incomplete code tail was merged into the evidence pool.
    pub(crate) merged_incomplete_tail: bool,
    /// The visible generations are collectively low-confidence (a neutral
    /// pause): evidence is held without counting against it.
    pub(crate) neutral_low_confidence: bool,
    /// A beam de-dup dropped pool states, so the posterior is suspect (normal
    /// rules void the evidence; the near-cap fallback still uses it).
    pub(crate) confidence_truncated: bool,
}

/// A visible candidate projected for the auto-commit layer: enough of the path
/// to decide commits without exposing `SentenceState`. `boundaries` lists each
/// non-root path node's `(raw_length, text)` ascending by `raw_length`;
/// `prev_raw_length` is the boundary one word before the end (the last-segment
/// start the empty-code commit keeps).
#[derive(Clone)]
pub(crate) struct CompletedView {
    pub(crate) text: String,
    pub(crate) confidence: f64,
    pub(crate) max_rank: u32,
    pub(crate) prev_raw_length: usize,
    pub(crate) boundaries: Vec<(usize, String)>,
}

/// Project a finished `Completed` onto the auto-commit's view of its path.
fn view_of(completed: &Completed) -> CompletedView {
    let prev_raw_length =
        completed.path.previous.as_ref().map_or(0, |parent| parent.raw_length);
    let mut boundaries = Vec::new();
    let mut node = Some(Rc::clone(&completed.path));
    while let Some(state) = node {
        if state.raw_length == 0 {
            break;
        }
        boundaries.push((state.raw_length, state.text.clone()));
        node = state.previous.clone();
    }
    boundaries.reverse();
    CompletedView {
        text: completed.text.clone(),
        confidence: completed.confidence,
        max_rank: completed.max_rank,
        prev_raw_length,
        boundaries,
    }
}

/// A decode plus its early-commit evidence (port of `SentenceDecodeResult`).
pub(crate) struct SentenceDecode {
    /// The visible window, best first, with the 4-gram delta already fused into
    /// the generated paths exactly as [`crate::sentence::SentenceEngine::decode`]
    /// fuses it. A key with auto-commit on needs both the window and the
    /// evidence, and one decode serves both.
    pub(crate) candidates: Vec<SentenceCandidate>,
    /// The same window projected for the auto-commit layer (path boundaries
    /// the public candidate does not carry).
    pub(crate) views: Vec<CompletedView>,
    pub(crate) evidence: EarlyEvidence,
}

fn completed_better_score_first(a: &Completed, b: &Completed) -> bool {
    if a.score == b.score {
        if a.max_rank != b.max_rank {
            return a.max_rank < b.max_rank;
        }
        return a.text < b.text;
    }
    a.score > b.score
}

fn completed_better_rank_first(a: &Completed, b: &Completed) -> bool {
    if a.max_rank != b.max_rank {
        return a.max_rank < b.max_rank;
    }
    if a.score == b.score {
        return a.text < b.text;
    }
    a.score > b.score
}

impl Bucket {
    fn append(&mut self, item: Rc<SentenceState>) {
        if self.aggregated {
            self.add_aggregated(&item);
            return;
        }
        self.items.push(item);
        if self.items.len() >= AGGREGATE_DURING_EXPANSION_THRESHOLD {
            self.aggregate();
        }
    }

    /// Merge an item into an already-aggregated bucket (one state per text).
    fn add_aggregated(&mut self, item: &Rc<SentenceState>) {
        let existing = self.items.iter().position(|s| s.text == item.text);
        if let Some(index) = existing {
            let combined = logsumexp(self.items[index].mass.get(), item.mass.get());
            if duplicate_better(item, &self.items[index]) {
                item.mass.set(combined);
                self.items[index] = Rc::clone(item);
            } else {
                self.items[index].mass.set(combined);
            }
        } else {
            self.items.push(Rc::clone(item));
        }
    }

    /// Collapse loose states to one per text: mass is combined by log-sum-exp,
    /// the representative is the best per [`duplicate_better`], in first-seen
    /// text order.
    fn aggregate(&mut self) {
        if self.aggregated {
            return;
        }
        let mut order: Vec<String> = Vec::new();
        let mut best: HashMap<&str, Rc<SentenceState>> = HashMap::new();
        let mut mass: HashMap<&str, f64> = HashMap::new();
        for item in &self.items {
            let text = item.text.as_str();
            if let Some(m) = mass.get_mut(text) {
                *m = logsumexp(*m, item.mass.get());
                if duplicate_better(item, best[text].as_ref()) {
                    best.insert(text, Rc::clone(item));
                }
            } else {
                mass.insert(text, item.mass.get());
                order.push(item.text.clone());
                best.insert(text, Rc::clone(item));
            }
        }
        let mut merged: Vec<Rc<SentenceState>> = Vec::with_capacity(order.len());
        for text in &order {
            let item = &best[text.as_str()];
            item.mass.set(mass[text.as_str()]);
            merged.push(Rc::clone(item));
        }
        self.items = merged;
        self.aggregated = true;
    }

    /// Aggregate-if-needed and truncate to `limit`, returning a new frozen
    /// bucket sorted best-first (port of `dedup`).
    fn dedup(&self, limit: usize, better: &impl Fn(&Rc<SentenceState>, &Rc<SentenceState>) -> bool) -> Bucket {
        let mut truncated = self.truncated;
        let mut result = self.items.clone();
        if result.len() > limit {
            truncated = true;
            result = select_exact_top(result, limit, better);
        }
        let mut output = Bucket { items: result, aggregated: false, truncated };
        if self.aggregated {
            output.aggregated = true;
        } else {
            output.aggregate();
        }
        sort_by_better(&mut output.items, better);
        output
    }
}

/// Parse the rank-selection marker after a code edge. `;`=2nd, `'`=3rd,
/// digits=that rank (`0`=10, digits may run, e.g. `12` = 12th). Consumes the
/// marker bytes, returning `(rank, end)`. `rank == 0` means none.
pub(crate) fn parse_selector(raw: &[u8], code_end: usize) -> (u32, usize) {
    if code_end >= raw.len() {
        return (0, code_end);
    }
    let mark = raw[code_end];
    if mark == b';' {
        return (2, code_end + 1);
    }
    if mark == b'\'' {
        return (3, code_end + 1);
    }
    if mark.is_ascii_digit() {
        let mut end = code_end;
        while end < raw.len() && raw[end].is_ascii_digit() {
            end += 1;
        }
        let token = &raw[code_end..end];
        if token == b"0" {
            return (10, end);
        }
        let rank = std::str::from_utf8(token).ok().and_then(|s| s.parse::<u32>().ok());
        return (rank.unwrap_or(0), end);
    }
    (0, code_end)
}

/// Which edges under a code may be used at this point (port of `eligibleEdges`).
/// An explicit rank takes that edge only; otherwise a whole-input edge may use
/// every rank, and a mid-stream edge uses rank 1 (plus single-character
/// homophones when duplicate-single is on).
pub(crate) fn eligible_edges(
    edges: &[SentenceEdge],
    selected_rank: u32,
    whole_input_edge: bool,
    allow_duplicate_single: bool,
) -> Vec<&SentenceEdge> {
    if selected_rank > 0 {
        return edges.iter().filter(|e| u32::from(e.rank) == selected_rank).collect();
    }
    if whole_input_edge {
        return edges.iter().collect();
    }
    if allow_duplicate_single {
        return edges.iter().filter(|e| e.rank == 1 || e.text.chars().count() == 1).collect();
    }
    edges.iter().filter(|e| e.rank == 1).collect()
}

/// A decode needs a model and a graph; this bundles the two borrows so the
/// recursive-free helpers do not thread them separately. `user` is the learned
/// per-user model, present only when the scheme enables it and it holds data.
struct Decoder<'a> {
    model: &'a NgramModel,
    lexicon: &'a SentenceLexicon,
    user: Option<&'a UserNgram>,
    /// Admit one-key code edges inside a multi-key stream. Off for the live
    /// session: a one-key code is a top-level prefix that the decoder would
    /// silently merge with the next word's keys, so the short-edge gate keeps
    /// it out. A 形码整句 scheme whose table is designed for 单键出字 (metadata
    /// declares `auto_commit = true` and `auto_commit_length = 1`) relies on
    /// the session committing the one-key character before the next key
    /// arrives; the evaluation decodes such a stream in one pass, so it turns
    /// this on to score the keys the typist actually pressed (SPEC §11.2).
    allow_one_key_edges: bool,
}

impl<'a> Decoder<'a> {
    /// The default model's log-probability for `target` after `(prev2, prev1)`,
    /// blended with the user model in probability space when there is one.
    /// `None` from the model means the context was never observed, so the
    /// default score stands unchanged.
    #[inline]
    fn scored_logp(&self, prev2: u32, prev1: u32, target: u32) -> f64 {
        let base = self.model.logp(prev2, prev1, target);
        match self.user {
            Some(user) => user
                .blended_logp(base, prev2, prev1, target, self.model.unigram(target))
                .unwrap_or(base),
            None => base,
        }
    }

    fn expand(
        &self,
        raw: &[u8],
        buckets: &mut [Option<Bucket>],
        from: usize,
        length: usize,
        allow_duplicate_single: bool,
    ) {
        for position in from..length {
            let current = match buckets[position].take() {
                Some(bucket) => bucket,
                None => continue,
            };
            let current = current.dedup(beam_limit_at(position), &state_better_score_first);
            let states = current.items.clone();
            buckets[position] = Some(current);
            if states.is_empty() {
                continue;
            }

            for code_length in self.lexicon.lengths() {
                let end = position + code_length;
                if end > length {
                    continue;
                }
                let (rank, consumed_end) = parse_selector(raw, end);
                if consumed_end > length {
                    continue;
                }
                // Short-edge gate: for any multi-key input, an edge must consume
                // at least two keys (the selector counts toward the span). A
                // one-key-code scheme (`allow_one_key_edges`) is the exception:
                // its typewriter commits the one-key character before the next
                // key, so the evaluation must read it as a standalone edge.
                if !self.allow_one_key_edges && length > 1 && consumed_end - position < 2 {
                    continue;
                }
                let Ok(code) = std::str::from_utf8(&raw[position..end]) else {
                    continue;
                };
                let Some(edges) = self.lexicon.edges(code) else {
                    continue;
                };
                let whole_input_edge = position == 0 && consumed_end == length;
                let selected =
                    eligible_edges(edges, rank, whole_input_edge, allow_duplicate_single);
                if selected.is_empty() {
                    continue;
                }

                for item in &states {
                    for edge in &selected {
                        let state = self.follow(item, edge, rank, whole_input_edge, consumed_end);
                        buckets[consumed_end]
                            .get_or_insert_with(Bucket::default)
                            .append(state);
                    }
                }
            }
        }
    }

    /// Extend `item` by one edge: walk its characters through the model, add the
    /// emitted-character reward and (when no rank was forced) the light rank
    /// penalty, apply the whole-code optimal-single reward, and carry the
    /// probability mass separately from the score.
    fn follow(
        &self,
        item: &Rc<SentenceState>,
        edge: &SentenceEdge,
        selected_rank: u32,
        whole_input_edge: bool,
        consumed_end: usize,
    ) -> Rc<SentenceState> {
        let mut score = item.score;
        let mut prev2 = item.prev2;
        let mut prev1 = item.prev1;
        let mut char_count = 0usize;
        let mut learned = 0.0;
        for ch in edge.text.chars() {
            let target = ch as u32;
            let base = self.model.logp(prev2, prev1, target);
            let scored = match self.user {
                Some(user) => user
                    .blended_logp(base, prev2, prev1, target, self.model.unigram(target))
                    .unwrap_or(base),
                None => base,
            };
            learned += scored - base;
            score += scored;
            score += EMITTED_CHARACTER_REWARD;
            prev2 = prev1;
            prev1 = target;
            char_count += 1;
        }
        if selected_rank == 0 {
            // A non-first rank is mildly discouraged, but only when the user did
            // not explicitly pick it.
            score -= RANK_PENALTY * f64::from(u32::from(edge.rank)).ln();
        }
        // Word-level association (plan Phase 2 item 2): the character PMI of
        // this edge's word, scaled by [`WORD_ASSOCIATION_WEIGHT`]. Zero for a
        // table without counts (and for every single character), so an
        // unweighted table's decode is exactly the old one.
        score += WORD_ASSOCIATION_WEIGHT * edge.association;
        // `mass` tracks probability: it keeps the rank penalty but drops the
        // whole-code single-character reward and the learned adjustment, so it
        // stays a calibrated score of the default model.
        let mut mass_delta = score - item.score - learned;
        if whole_input_edge && selected_rank == 0 && edge.optimal_single && char_count == 1 {
            score += WHOLE_INPUT_SINGLE_CHARACTER_REWARD;
            mass_delta = score - WHOLE_INPUT_SINGLE_CHARACTER_REWARD - item.score - learned;
        }
        // Hot path: one allocation of the exact size beats `format!`, whose
        // `fmt::write` was ~18 % of the sampled decode samples.
        let mut text = String::with_capacity(item.text.len() + edge.text.len());
        text.push_str(&item.text);
        text.push_str(&edge.text);
        Rc::new(SentenceState {
            score,
            mass: Cell::new(item.mass.get() + mass_delta),
            text,
            prev2,
            prev1,
            max_rank: item.max_rank.max(u32::from(edge.rank)),
            previous: Some(Rc::clone(item)),
            raw_length: consumed_end,
            edge_count: item.edge_count + 1,
        })
    }

    fn build_buckets(
        &self,
        raw: &[u8],
        allow_duplicate_single: bool,
        context: &str,
    ) -> Vec<Option<Bucket>> {
        let length = raw.len();
        // Left context only seeds the model history (the last ≤2 chars as
        // prev2/prev1); it is never scored or shown.
        let scalars: Vec<u32> = context.chars().map(|c| c as u32).collect();
        let mut prev2 = CP_BOS;
        let mut prev1 = CP_BOS;
        for &scalar in scalars.iter().rev().take(2).rev() {
            prev2 = prev1;
            prev1 = scalar;
        }

        let mut buckets: Vec<Option<Bucket>> = (0..=length).map(|_| None).collect();
        let mut root = Bucket::default();
        root.append(Rc::new(SentenceState {
            score: 0.0,
            mass: Cell::new(0.0),
            text: String::new(),
            prev2,
            prev1,
            max_rank: 1,
            previous: None,
            raw_length: 0,
            edge_count: 0,
        }));
        buckets[0] = Some(root);
        for slot in buckets.iter_mut().skip(1) {
            *slot = Some(Bucket::default());
        }
        self.expand(raw, &mut buckets, 0, length, allow_duplicate_single);
        buckets
    }

    /// Score the end bucket, choose lexicon-order vs score-order, and return
    /// the top candidates as [`Completed`] (path retained for the evidence
    /// layer) together with the length-bucket de-dup truncation flag — the
    /// caller maps to public candidates, or builds early-commit evidence.
    fn emit(
        &self,
        raw: &[u8],
        buckets: &mut [Option<Bucket>],
        length: usize,
        allow_duplicate_single: bool,
    ) -> (Vec<Completed>, bool) {
        let base = buckets[length].take().unwrap_or_default();
        let completed = base.dedup(beam_limit_at(length), &state_better_score_first);
        let pool_truncated = completed.truncated;

        let mut all: Vec<Completed> = Vec::with_capacity(completed.items.len());
        for state in &completed.items {
            let mut candidate = self.evaluate_state(state);
            candidate.segmented = segmented_from_path(state, raw);
            all.push(candidate);
        }

        // A dictionary entry is a whole-input edge: the key stream is one table
        // code, so the table owns the answer (`f` → 一 / “ / 一定要) and no
        // model re-ranks those entries among themselves. Only paths the user
        // built out of several entries compete by score, and they follow the
        // table entries — that is the score the two models may improve.
        let mut result = all;
        if allow_duplicate_single {
            let (mut dictionary, mut generated): (Vec<Completed>, Vec<Completed>) =
                result.into_iter().partition(|candidate| !candidate.segmented_path);
            sort_by_better(&mut dictionary, &completed_better_rank_first);
            sort_by_better(&mut generated, &completed_better_score_first);
            dictionary.extend(generated);
            dictionary.truncate(CANDIDATE_LIMIT);
            result = dictionary;
        } else if result.len() > CANDIDATE_LIMIT {
            result = select_exact_top(result, CANDIDATE_LIMIT, &completed_better_rank_first);
        } else {
            sort_by_better(&mut result, &completed_better_rank_first);
        }

        (result, pool_truncated)
    }

    /// [`Self::emit`] with the optional 4-gram delta and word-level LM fused
    /// into the generated segment. Dictionary entries never move (SPEC §7.3);
    /// only generated paths re-sort, so a machine without the optional tables
    /// behaves identically to [`Self::emit`].
    fn emit_reranked(
        &self,
        raw: &[u8],
        buckets: &mut [Option<Bucket>],
        length: usize,
        allow_duplicate_single: bool,
        delta4: Option<&crate::delta4::Delta4>,
        word_lm: Option<&crate::word_lm::WordNgramModel>,
        context: &str,
    ) -> (Vec<Completed>, bool) {
        // Without optional rerankers, keep the exact baseline path (early-commit
        // evidence depends on this `emit`, so do not disturb it).
        if delta4.is_none() && word_lm.is_none() {
            return self.emit(raw, buckets, length, allow_duplicate_single);
        }
        let base = buckets[length].take().unwrap_or_default();
        let completed = base.dedup(beam_limit_at(length), &state_better_score_first);
        let pool_truncated = completed.truncated;

        let mut all: Vec<Completed> = Vec::with_capacity(completed.items.len());
        for state in &completed.items {
            let mut candidate = self.evaluate_state(state);
            candidate.segmented = segmented_from_path(state, raw);
            all.push(candidate);
        }

        if allow_duplicate_single {
            let (mut dictionary, mut generated): (Vec<Completed>, Vec<Completed>) =
                all.into_iter().partition(|candidate| !candidate.segmented_path);
            sort_by_better(&mut dictionary, &completed_better_rank_first);
            // Fuse optional rerank signals into each generated path's score, then re-sort.
            for candidate in &mut generated {
                if let Some(d4) = delta4 {
                    candidate.score += d4.score(&candidate.text);
                }
                if let Some(wlm) = word_lm {
                    candidate.score += wlm.score_with_context(&candidate.text, context);
                }
            }
            sort_by_better(&mut generated, &completed_better_score_first);
            dictionary.extend(generated);
            dictionary.truncate(CANDIDATE_LIMIT);
            (dictionary, pool_truncated)
        } else {
            let mut result = all;
            if result.len() > CANDIDATE_LIMIT {
                result = select_exact_top(result, CANDIDATE_LIMIT, &completed_better_rank_first);
            } else {
                sort_by_better(&mut result, &completed_better_rank_first);
            }
            (result, pool_truncated)
        }
    }

    /// Turn one beam state into a sentence candidate scored to the end with an
    /// EOS transition (port of `evaluateState`). Used for both the end-bucket
    /// candidates and the incomplete-tail states merged into the evidence pool;
    /// `segmented` is filled only for the visible candidates. The EOS
    /// transition alone is what the user model may re-rank: `confidence`
    /// keeps the default model's value so auto-commit stays calibrated.
    fn evaluate_state(&self, state: &Rc<SentenceState>) -> Completed {
        let ending = self.model.logp(state.prev2, state.prev1, CP_EOS);
        let scored = self.scored_logp(state.prev2, state.prev1, CP_EOS);
        Completed {
            score: state.score + scored,
            confidence: state.mass.get() + ending,
            text: state.text.clone(),
            max_rank: state.max_rank.max(1),
            edge_count: state.edge_count,
            segmented: String::new(),
            segmented_path: state.previous.as_ref().is_some_and(|p| p.raw_length > 0),
            path: Rc::clone(state),
        }
    }

    /// Build the early-commit evidence over the visible candidates plus the
    /// intermediate states that sit on an incomplete code tail (port of
    /// `buildEarlyCommitEvidence`). `buckets` holds every position the expand
    /// pass reached; positions whose remaining keys are an incomplete code tail
    /// contribute their partial states so a sentence whose last word is still
    /// unfinished still yields prefix evidence.
    fn build_early_commit_evidence(
        &self,
        raw: &[u8],
        buckets: &mut [Option<Bucket>],
        visible: &[Completed],
        pool_truncated: bool,
    ) -> EarlyEvidence {
        let mut pool: Vec<Completed> =
            visible.iter().filter(|c| !c.text.is_empty()).cloned().collect();
        let mut merged_incomplete_tail = false;
        let mut truncated = pool_truncated;

        let maximum_tail_length = self
            .lexicon
            .max_code_length()
            .saturating_sub(1)
            .min(raw.len().saturating_sub(1));
        for tail_length in 1..=maximum_tail_length {
            let consumed = raw.len() - tail_length;
            if !self.incomplete_code_tail(&raw[consumed..]) {
                continue;
            }
            let Some(bucket) = buckets[consumed].as_ref() else { continue };
            let partial = bucket.dedup(beam_limit_at(consumed), &state_better_score_first);
            let partial_truncated = partial.truncated;
            let mut added = false;
            for state in &partial.items {
                if state.text.is_empty() {
                    continue;
                }
                pool.push(self.evaluate_state(state));
                added = true;
            }
            if added {
                merged_incomplete_tail = true;
                if partial_truncated {
                    truncated = true;
                }
            }
        }

        EarlyEvidence {
            prefixes: build_prefix_evidence(&pool),
            merged_incomplete_tail,
            neutral_low_confidence: has_low_confidence_completed_generation(visible),
            confidence_truncated: truncated,
        }
    }

    /// Whether the remaining keys form an incomplete code tail: a letter string
    /// that is a proper prefix of some code but not itself a full code, so a
    /// word could still be forming there (port of `incompleteCodeTail`).
    fn incomplete_code_tail(&self, tail: &[u8]) -> bool {
        if tail.is_empty() || !has_letter(tail) {
            return false;
        }
        let Ok(text) = std::str::from_utf8(tail) else {
            return false;
        };
        if !self.lexicon.is_proper_prefix(text) {
            return false;
        }
        text.chars().count() < 2 || self.lexicon.edges(text).is_none()
    }
}

/// Posterior share of every `(text, raw boundary)` over the pool (port of
/// `buildPrefixEvidence`). Weights are `exp(confidence − max)`; a candidate
/// contributes its weight to every boundary on its path, so `share` is the
/// prefix's total mass fraction and `boundary_share` the fraction of paths that
/// end a word at exactly that raw length.
fn build_prefix_evidence(pool: &[Completed]) -> Vec<PrefixEvidence> {
    if pool.is_empty() {
        return Vec::new();
    }
    let mut max_score = pool[0].confidence;
    for candidate in pool.iter().skip(1) {
        if candidate.confidence > max_score {
            max_score = candidate.confidence;
        }
    }
    let mut total = 0.0;
    let weights: Vec<f64> = pool
        .iter()
        .map(|candidate| {
            let weight = (candidate.confidence - max_score).exp();
            total += weight;
            weight
        })
        .collect();
    if total <= 0.0 {
        return Vec::new();
    }

    struct Entry {
        text: String,
        raw_length: usize,
        weight: f64,
        chars: usize,
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut index: HashMap<(usize, String), usize> = HashMap::new();
    let mut boundary_mass: HashMap<usize, f64> = HashMap::new();

    for (i, candidate) in pool.iter().enumerate() {
        let weight = weights[i];
        let mut node = Some(Rc::clone(&candidate.path));
        while let Some(state) = node {
            if !state.text.is_empty() {
                let key = (state.raw_length, state.text.clone());
                match index.get(&key) {
                    Some(&existing) => entries[existing].weight += weight,
                    None => {
                        index.insert(key, entries.len());
                        entries.push(Entry {
                            text: state.text.clone(),
                            raw_length: state.raw_length,
                            weight,
                            chars: state.text.chars().count(),
                        });
                    }
                }
                // The path's raw lengths strictly increase, so each boundary is
                // counted once per candidate.
                *boundary_mass.entry(state.raw_length).or_insert(0.0) += weight;
            }
            node = state.previous.clone();
        }
    }

    entries
        .into_iter()
        .map(|entry| {
            let boundary_share =
                boundary_mass.get(&entry.raw_length).copied().unwrap_or(0.0) / total;
            PrefixEvidence {
                text: entry.text,
                raw_length: entry.raw_length,
                share: entry.weight / total,
                boundary_share,
                boundary_closed: boundary_share >= EARLY_COMMIT_CLOSED_BOUNDARY_SHARE,
                text_char_count: entry.chars,
            }
        })
        .collect()
}

/// Whether the visible generations are collectively low-confidence, i.e. even
/// the best candidate carries less than [`EARLY_COMMIT_MINIMUM_SHARE`] of the
/// posterior mass — a neutral point where evidence should pause, not advance
/// (port of `hasLowConfidenceCompletedGeneration`).
fn has_low_confidence_completed_generation(candidates: &[Completed]) -> bool {
    let Some(first) = candidates.first() else {
        return false;
    };
    let mut max_score = first.confidence;
    for candidate in candidates.iter().skip(1) {
        if candidate.confidence > max_score {
            max_score = candidate.confidence;
        }
    }
    let total: f64 =
        candidates.iter().map(|candidate| (candidate.confidence - max_score).exp()).sum();
    total > 0.0 && 1.0 / total < EARLY_COMMIT_MINIMUM_SHARE
}

/// ␣-joined code split behind a path (port of `segmentedFromPath`).
fn segmented_from_path(path: &Rc<SentenceState>, raw: &[u8]) -> String {
    let mut ends: Vec<usize> = Vec::new();
    let mut node = Some(Rc::clone(path));
    while let Some(state) = node {
        if state.raw_length == 0 {
            break;
        }
        ends.push(state.raw_length);
        node = state.previous.clone();
    }
    let mut pieces: Vec<&str> = Vec::with_capacity(ends.len());
    let mut start = 0;
    for finish in ends.iter().rev() {
        pieces.push(std::str::from_utf8(&raw[start..*finish]).unwrap_or(""));
        start = *finish;
    }
    pieces.join(" ")
}

/// Keep only the bytes a sentence code may contain: ASCII letters (case kept),
/// `;`, `'`, and digits; spaces and tabs are dropped; any other character makes
/// the whole input non-sentence (`None`).
pub(crate) fn normalize(raw: &str) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = Vec::with_capacity(raw.len());
    for ch in raw.chars() {
        let value = ch as u32;
        if value == 0x20 || value == 0x09 {
            continue;
        }
        let allowed = (0x41..=0x5A).contains(&value) // A-Z
            || (0x61..=0x7A).contains(&value) // a-z
            || value == 0x3B
            || value == 0x27 // ; '
            || (0x30..=0x39).contains(&value); // 0-9
        if !allowed {
            return None;
        }
        bytes.push(value as u8);
    }
    Some(bytes)
}

/// Whether the stream holds at least one letter (a bare `123;` is not a code).
pub(crate) fn has_letter(raw: &[u8]) -> bool {
    raw.iter().any(|b| b.is_ascii_alphabetic())
}

/// Whether the stream carries a rank-selection marker (`;`, `'`, or a digit).
/// An explicit selection pins the word, so every rank is eligible for a fallback
/// commit; without one only the table's first choice qualifies (port of the
/// reference `Selector.hasSelectionSuffix` / `containsSelector`).
pub(crate) fn has_selection_suffix(raw: &[u8]) -> bool {
    raw.iter().any(|&b| b == b';' || b == b'\'' || b.is_ascii_digit())
}

/// Stateless handle over the beam search. It holds no data; the model and graph
/// are passed per call so a single value is safe to share across threads
/// (AGENTS.md §1).
#[derive(Debug, Default, Clone, Copy)]
pub struct SentenceDecoder;

impl SentenceDecoder {
    /// Decode `raw_code` into whole-sentence candidates, best first. `context`
    /// is text left of the cursor (used only as model history);
    /// `allow_duplicate_single` mirrors the reference "单字重码组句" (on by default).
    ///
    /// Returns empty for an empty / letter-less / over-long input or one holding
    /// a character a sentence code cannot contain.
    #[must_use]
    pub fn decode(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
    ) -> Vec<SentenceCandidate> {
        Self::decode_with_user(
            model,
            lexicon,
            None,
            raw_code,
            context,
            allow_duplicate_single,
        )
    }

    /// [`Self::decode`] with the per-user model blended into the score of the
    /// generated (multi-entry) sentence paths. Table entries keep table order.
    #[must_use]
    pub fn decode_with_user(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        user: Option<&UserNgram>,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
    ) -> Vec<SentenceCandidate> {
        let Some(raw) = normalize(raw_code) else {
            return Vec::new();
        };
        if raw.is_empty() || !has_letter(&raw) || raw.len() > MAX_RAW_LENGTH {
            return Vec::new();
        }
        let length = raw.len();
        let decoder = Decoder { model, lexicon, user, allow_one_key_edges: false };
        let mut buckets = decoder.build_buckets(&raw, allow_duplicate_single, context);
        let (completed, _pool_truncated) =
            decoder.emit(&raw, &mut buckets, length, allow_duplicate_single);
        completed.into_iter().map(candidate_of).collect()
    }

    /// [`Self::decode_with_user`] with an optional char 4-gram delta table.
    /// Only the *generated* (multi-entry) sentence paths are reordered, and
    /// only by the delta fused into their score; dictionary entries keep table
    /// order exactly (SPEC §7.3 「码表整条命中不重排」). A missing table or a
    /// sentence with no stored 4-gram adds zero, so this is the baseline order
    /// on any machine without the table.
    #[must_use]
    pub fn decode_with_delta4(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        user: Option<&UserNgram>,
        delta4: Option<&crate::delta4::Delta4>,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
    ) -> Vec<SentenceCandidate> {
        Self::decode_with_delta4_policy(
            model,
            lexicon,
            user,
            delta4,
            raw_code,
            context,
            allow_duplicate_single,
            false,
        )
    }

    /// [`Self::decode_with_delta4`] with the one-key-edge policy exposed.
    ///
    /// The live session always uses the strict policy (`false`): a one-key
    /// code is a top-level prefix, so consuming it inside a multi-key stream
    /// would let the decoder merge it with the next word's keys. A 形码整句
    /// scheme that declares `auto_commit = true` and `auto_commit_length = 1`
    /// instead commits the one-key character as soon as the next key arrives;
    /// the evaluation decodes the whole stream in one pass, so it admits the
    /// one-key edges to score the keys that scheme's typist really pressed
    /// (SPEC §11.2).
    #[must_use]
    pub fn decode_with_delta4_policy(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        user: Option<&UserNgram>,
        delta4: Option<&crate::delta4::Delta4>,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
        allow_one_key_edges: bool,
    ) -> Vec<SentenceCandidate> {
        Self::decode_with_models_policy(
            model,
            lexicon,
            user,
            delta4,
            None,
            raw_code,
            context,
            allow_duplicate_single,
            allow_one_key_edges,
        )
    }

    /// [`Self::decode_with_delta4_policy`] with an optional word-level n-gram
    /// model (`.hwng`) fused alongside `delta4` into generated sentence paths
    /// only (never reordering dictionary entries per SPEC §7.3).
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn decode_with_models_policy(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        user: Option<&UserNgram>,
        delta4: Option<&crate::delta4::Delta4>,
        word_lm: Option<&crate::word_lm::WordNgramModel>,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
        allow_one_key_edges: bool,
    ) -> Vec<SentenceCandidate> {
        let Some(raw) = normalize(raw_code) else {
            return Vec::new();
        };
        if raw.is_empty() || !has_letter(&raw) || raw.len() > MAX_RAW_LENGTH {
            return Vec::new();
        }
        let length = raw.len();
        let decoder = Decoder { model, lexicon, user, allow_one_key_edges };
        let mut buckets = decoder.build_buckets(&raw, allow_duplicate_single, context);
        let (completed, _pool_truncated) = decoder.emit_reranked(
            &raw,
            &mut buckets,
            length,
            allow_duplicate_single,
            delta4,
            word_lm,
            context,
        );
        completed.into_iter().map(candidate_of).collect()
    }

    /// Decode `raw_code` and also return the early-commit evidence the
    /// probabilistic auto-commit consumes (port of the reference `decode(...,
    /// includeEarlyCommit: true)`). The candidate list is identical to
    /// [`Self::decode_with_models_policy`]; only the evidence is extra.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decode_with_evidence(
        model: &NgramModel,
        lexicon: &SentenceLexicon,
        user: Option<&UserNgram>,
        delta4: Option<&crate::delta4::Delta4>,
        word_lm: Option<&crate::word_lm::WordNgramModel>,
        raw_code: &str,
        context: &str,
        allow_duplicate_single: bool,
    ) -> SentenceDecode {
        let unusable = || SentenceDecode {
            candidates: Vec::new(),
            views: Vec::new(),
            evidence: EarlyEvidence::default(),
        };
        let Some(raw) = normalize(raw_code) else {
            return unusable();
        };
        if raw.is_empty() || !has_letter(&raw) || raw.len() > MAX_RAW_LENGTH {
            return unusable();
        }
        let length = raw.len();
        let decoder = Decoder { model, lexicon, user, allow_one_key_edges: false };
        let mut buckets = decoder.build_buckets(&raw, allow_duplicate_single, context);
        let (completed, pool_truncated) = decoder.emit_reranked(
            &raw,
            &mut buckets,
            length,
            allow_duplicate_single,
            delta4,
            word_lm,
            context,
        );
        let evidence =
            decoder.build_early_commit_evidence(&raw, &mut buckets, &completed, pool_truncated);
        // One decode serves both consumers: the visible window and the
        // auto-commit layer's view of each candidate's path.
        let mut views = Vec::with_capacity(completed.len());
        for candidate in &completed {
            views.push(view_of(candidate));
        }
        let candidates = completed.into_iter().map(candidate_of).collect();
        SentenceDecode { candidates, views, evidence }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(text: &str, score: f64, max_rank: u32, edge_count: u32, raw_length: usize) -> Rc<SentenceState> {
        Rc::new(SentenceState {
            score,
            mass: Cell::new(score),
            text: text.into(),
            prev2: CP_BOS,
            prev1: CP_BOS,
            max_rank,
            previous: None,
            raw_length,
            edge_count,
        })
    }

    fn edge(text: &str, rank: u16) -> SentenceEdge {
        SentenceEdge { text: text.into(), rank, optimal_single: false, association: 0.0 }
    }

    /// Among generated (multi-entry) paths the user model re-ranks: a chain the
    /// user actually types beats one they do not, an empty model leaves the
    /// default order untouched, and a dictionary entry for the whole input
    /// still leads.
    #[test]
    fn the_user_model_re_ranks_generated_paths_only() {
        let Some(base) = crate::ngram::find_model_path().and_then(|path| {
            crate::ngram::NgramModel::load(path).ok()
        }) else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "hime-sentence-blend-{}.hng",
            std::process::id()
        ));
        let lexicon =
            SentenceLexicon::parse("甲乙\tab\n甲\tab\n乙\tab\n丙\tcd\n丁\tcd\n");
        let plain = SentenceDecoder::decode(&base, &lexicon, "abcd", "", true);
        assert!(plain.len() > 2, "{plain:?}");

        let user = crate::user_ngram::UserNgram::empty(&path);
        for _ in 0..400 {
            user.record("乙丁", "");
        }
        let learned =
            SentenceDecoder::decode_with_user(&base, &lexicon, Some(&user), "abcd", "", true);
        assert_eq!(learned[0].text, "乙丁", "{:?}", learned);

        // An empty model leaves the default ranking untouched.
        let empty = crate::user_ngram::UserNgram::empty(std::env::temp_dir().join("unused.hng"));
        let same =
            SentenceDecoder::decode_with_user(&base, &lexicon, Some(&empty), "abcd", "", true);
        let order = |list: &[SentenceCandidate]| -> Vec<String> {
            list.iter().map(|c| c.text.clone()).collect()
        };
        assert_eq!(order(&same), order(&plain), "no data, no change");

        // A dictionary entry covering the whole input leads the generated path
        // the user types most.
        let with_entry =
            SentenceLexicon::parse("甲乙\tab\n甲\tab\n乙\tab\n丙\tcd\n丁\tcd\n改\tabcd\n");
        let list =
            SentenceDecoder::decode_with_user(&base, &with_entry, Some(&user), "abcd", "", true);
        assert_eq!(list[0].text, "改", "the table entry keeps its place: {list:?}");
        let _ = std::fs::remove_file(&path);
    }

    /// A count column on a multi-character generated edge contributes its
    /// character PMI (`ln P(w) - Σ ln P(c)`); with no column (or all zeros) the
    /// decode is bit-identical.
    #[test]
    fn a_frequency_column_reorders_generated_paths_only() {
        let Some(base) = crate::ngram::find_model_path().and_then(|path| {
            crate::ngram::NgramModel::load(path).ok()
        }) else {
            return;
        };
        // Six keys `abcdef`: `甲`+`丙`+`戊` competes with the 2-char word edge
        // `甲丁` + `戊` (and `甲`+`丁`+`戊`). Single-char entries have PMI 0, so
        // only the multi-char `甲丁` edge carries a non-zero association term.
        let plain = SentenceLexicon::parse(
            "甲\tab\n乙\tab\n丙\tcd\n丁\tcd\n戊\tef\n甲丁\tabcd\n",
        );
        let before = SentenceDecoder::decode(&base, &plain, "abcdef", "", true);
        let order = |list: &[SentenceCandidate]| -> Vec<String> {
            list.iter().map(|c| c.text.clone()).collect()
        };

        // Give `甲丁` a strong positive character PMI (`ln P(甲丁) - ln P(甲) - ln P(丁) > 0`):
        // its score strictly rises and lifts `甲丁戊` above `甲丙戊`.
        let counted = SentenceLexicon::parse(
            "甲\tab\t10\n乙\tab\t10\n丙\tcd\t10\n丁\tcd\t10\n戊\tef\t10\n甲丁\tabcd\t10000\n",
        );
        let after = SentenceDecoder::decode(&base, &counted, "abcdef", "", true);
        let rank_of = |list: &[SentenceCandidate], text: &str| {
            list.iter().position(|c| c.text == text).map(|i| i + 1)
        };
        let before_rank = rank_of(&before, "甲丁戊").unwrap_or(usize::MAX);
        let after_rank = rank_of(&after, "甲丁戊").unwrap_or(usize::MAX);
        assert!(after_rank <= before_rank, "the counted table lifts 甲丁戊: {:?}", order(&after));
        assert!(
            after_rank < rank_of(&after, "甲丙戊").unwrap_or(usize::MAX),
            "positive PMI on 甲丁 must rank 甲丁戊 above 甲丙戊: {:?}",
            order(&after),
        );

        // Zero counts are the same as no column at all.
        let zero = SentenceLexicon::parse(
            "甲\tab\t0\n乙\tab\t0\n丙\tcd\t0\n丁\tcd\t0\n戊\tef\t0\n甲丁\tabcd\t0\n",
        );
        assert_eq!(order(&SentenceDecoder::decode(&base, &zero, "abcdef", "", true)), order(&before));
    }

    /// Word-level `.hwng` fusion may reorder multi-edge generated paths, but
    /// must NEVER reorder whole-input dictionary entries (SPEC §7.3).
    #[test]
    fn word_lm_reranks_generated_paths_without_moving_table_entries() {
        let Some(base) = crate::ngram::find_model_path().and_then(|path| {
            crate::ngram::NgramModel::load(path).ok()
        }) else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "hime-sent-word-lm-{}.hwng",
            std::process::id()
        ));
        std::fs::write(&path, crate::word_lm::tests::synthetic_hwng(3)).unwrap();
        let wlm = crate::word_lm::WordNgramModel::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        // 1. Whole-input table entries keep exact table order regardless of word LM.
        let dict_lex = SentenceLexicon::parse("佳丽\tab\n家里\tab\n");
        let list = SentenceDecoder::decode_with_models_policy(
            &base, &dict_lex, None, None, Some(&wlm), "ab", "", true, false,
        );
        assert_eq!(list[0].text, "佳丽", "whole-input table rank 1 must never move");
        assert_eq!(list[1].text, "家里", "whole-input table rank 2 must never move");

        // 2. Generated multi-edge paths (`dw` + `ja` + `li`) are scored with word LM;
        //    `None` stays bit-identical to baseline `decode`.
        let gen_lex =
            SentenceLexicon::parse("单位\tdw\n佳\tja\n家\tja\n丽\tli\n里\tli\n");
        let no_wlm = SentenceDecoder::decode_with_models_policy(
            &base, &gen_lex, None, None, None, "dwjali", "", true, false,
        );
        let baseline = SentenceDecoder::decode(&base, &gen_lex, "dwjali", "", true);
        assert_eq!(no_wlm, baseline, "absent word_lm must be bit-identical to baseline");
        let with_wlm = SentenceDecoder::decode_with_models_policy(
            &base, &gen_lex, None, None, Some(&wlm), "dwjali", "", true, false,
        );
        assert_eq!(with_wlm[0].text, "单位家里", "word LM keeps 单位家里 first: {with_wlm:?}");
    }

    /// A dictionary entry keeps table order whatever the models say: the whole
    /// input is one table code, so `f` → 一 / “ / 一定要 stays exactly as the
    /// table lists it — no model re-ranks one entry against another.
    #[test]
    fn dictionary_entries_keep_table_order_with_a_user_model() {
        let Some(base) = crate::ngram::find_model_path().and_then(|path| {
            crate::ngram::NgramModel::load(path).ok()
        }) else {
            return;
        };
        let path = std::env::temp_dir().join(format!(
            "hime-sentence-order-{}.hng",
            std::process::id()
        ));
        let user = crate::user_ngram::UserNgram::empty(&path);
        // Teach the model that 一定要 follows f far more often than 一 does.
        for _ in 0..50 {
            user.record("一定要", "");
        }
        let lexicon = SentenceLexicon::parse("一\tf\n“\tf\n一定要\tf\n");
        let list = SentenceDecoder::decode_with_user(
            &base,
            &lexicon,
            Some(&user),
            "f",
            "",
            true,
        );
        let texts: Vec<&str> = list.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["一", "“", "一定要"],
            "the table decides, the models stay out of it: {texts:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn logsumexp_matches_the_sum_of_exponentials() {
        let got = logsumexp(0.0, 0.0);
        assert!((got - 2f64.ln()).abs() < 1e-12);
        // Dominated by the larger term when they are far apart.
        let got = logsumexp(100.0, 0.0);
        assert!((got - 100.0).abs() < 1e-6);
    }

    #[test]
    fn selectors_parse_markers_and_digit_runs() {
        let raw = b"ab;12c'9";
        assert_eq!(parse_selector(raw, 2), (2, 3)); // ';' → rank 2
        assert_eq!(parse_selector(raw, 3), (12, 5)); // "12" → rank 12
        assert_eq!(parse_selector(raw, 5), (0, 5)); // 'c' is not a marker
        assert_eq!(parse_selector(raw, 6), (3, 7)); // '\'' → rank 3
        assert_eq!(parse_selector(raw, 7), (9, 8)); // '9' → rank 9
        // "0" means the 10th.
        assert_eq!(parse_selector(b"x0", 1), (10, 2));
    }

    #[test]
    fn normalize_keeps_letters_and_selectors_drops_blanks() {
        assert_eq!(normalize("Ab;c 12\t9").unwrap(), b"Ab;c129");
        // Any other character disqualifies the whole input.
        assert!(normalize("好abc").is_none());
        assert!(normalize("a,b").is_none());
    }

    #[test]
    fn eligible_edges_apply_rank_and_single_rules() {
        let edges = [edge("第一", 1), edge("弟", 2), edge("敌", 3)];
        // Explicit rank selects that edge only.
        assert_eq!(eligible_edges(&edges, 2, false, true).len(), 1);
        // Whole-input uses every rank.
        assert_eq!(eligible_edges(&edges, 0, true, false).len(), 3);
        // Mid-stream with duplicate-single off: rank 1 only.
        assert_eq!(eligible_edges(&edges, 0, false, false).len(), 1);
        // With it on: rank 1 plus single-character edges (弟/敌 are single).
        assert_eq!(eligible_edges(&edges, 0, false, true).len(), 3);
    }

    #[test]
    fn select_exact_top_keeps_best_first() {
        let values = vec![3.0, 1.0, 4.0, 1.0, 5.0, 9.0, 2.0, 6.0];
        let top = select_exact_top(values, 3, &|a, b| a > b);
        assert_eq!(top, vec![9.0, 6.0, 5.0]);
    }

    #[test]
    fn bucket_aggregates_same_text_and_merges_mass() {
        let mut bucket = Bucket::default();
        bucket.append(state("北京", 1.0, 1, 1, 2));
        bucket.append(state("北京", 0.5, 1, 2, 2)); // same text, lower score
        bucket.append(state("背景", 2.0, 1, 1, 2));
        bucket.aggregate();
        assert_eq!(bucket.items.len(), 2, "one state per distinct text");
        let beijing = bucket.items.iter().find(|s| s.text == "北京").unwrap();
        // Kept the higher-score representative.
        assert_eq!(beijing.edge_count, 1);
        // Mass merged by log-sum-exp: e^1 + e^0.5.
        let expected = logsumexp(1.0, 0.5);
        assert!((beijing.mass.get() - expected).abs() < 1e-9);
    }

    #[test]
    fn bucket_dedup_truncates_to_beam_and_marks_truncated() {
        let mut bucket = Bucket::default();
        for i in 0..5 {
            bucket.append(state(&format!("字{i}"), i as f64, 1, 1, 2));
        }
        let out = bucket.dedup(2, &state_better_score_first);
        assert!(out.truncated);
        assert_eq!(out.items.len(), 2);
        // Best-first: the two highest scores.
        assert_eq!(out.items[0].score, 4.0);
        assert_eq!(out.items[1].score, 3.0);
    }

    #[test]
    fn segmented_from_path_joins_code_spans() {
        // path: root ← ab(0..2) ← cd(2..4)
        let root = state("", 0.0, 1, 0, 0);
        let mid = SentenceState {
            text: "中".into(),
            raw_length: 2,
            previous: Some(Rc::clone(&root)),
            ..score_state(0.0)
        };
        let tail = SentenceState {
            text: "华".into(),
            raw_length: 4,
            previous: Some(Rc::new(mid)),
            ..score_state(0.0)
        };
        assert_eq!(segmented_from_path(&Rc::new(tail), b"abcd"), "ab cd");
    }

    fn score_state(score: f64) -> SentenceState {
        SentenceState {
            score,
            mass: Cell::new(score),
            text: String::new(),
            prev2: CP_BOS,
            prev1: CP_BOS,
            max_rank: 1,
            previous: None,
            raw_length: 0,
            edge_count: 0,
        }
    }

    #[test]
    fn state_comparator_orders_by_score_then_rank() {
        let low = state("a", 1.0, 1, 1, 1);
        let high = state("b", 5.0, 3, 1, 1);
        assert!(state_better_score_first(&high, &low));
        // Tied score falls back to the lower max-rank.
        let low_rank = state("a", 5.0, 1, 1, 1);
        assert!(state_better_score_first(&low_rank, &high));
    }

    #[test]
    fn completed_comparators_switch_between_score_and_rank() {
        let make = |score: f64, max_rank: u32, text: &str| Completed {
            score,
            confidence: score,
            text: text.into(),
            max_rank,
            edge_count: 1,
            segmented: String::new(),
            segmented_path: true,
            path: Rc::new(score_state(0.0)),
        };
        let first_choice = make(1.0, 1, "甲");
        let better_score_worse_rank = make(5.0, 3, "乙");
        // Score-first ranks the higher score ahead.
        assert!(completed_better_score_first(&better_score_worse_rank, &first_choice));
        // Rank-first keeps the lexicon's first choice ahead regardless of score.
        assert!(completed_better_rank_first(&first_choice, &better_score_worse_rank));
    }
}
