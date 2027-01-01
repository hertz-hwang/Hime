//! Whole-sentence pinyin decoding over a unified byte lattice.
//!
//! The typed letters are the lattice's coordinate system: every byte position
//! `0..input.len()` is a node, and every table word whose syllables spell a
//! contiguous run of letters is an edge from the run's first byte to its last.
//! Because the edges are laid over the *letters* rather than over one syllable
//! split, a single search covers every segmentation at once — `xian` competes
//! with `xi an`, `ji'ao` with `jiao`, `fan'gan` with `fang'an` — instead of
//! decoding each segmentation separately and merging the answers.
//!
//! Scoring is the noise-channel form SPEC §8.2 asks for:
//!
//! ```text
//! score(W) = Σ_words [ logP_LM(chars | left context)
//!                    + α · log P_emit(pinyin | text)   (zero for un-typed words)
//!                    + β · log P_lex(text)             (table frequency prior)
//!                    + γ · 1 ]                          (per-word penalty)
//!            + logP_LM(EOS | last two characters)
//! ```
//!
//! `P_emit` is the emission prior over the text's readings: a text the table
//! spells chiefly `bu` must not win a `fou` slot, which is what lets `不(fou)`
//! and `份(bin)` stop crowding out the words a user meant. `P_lex` is what
//! makes `单位家里` outrank `单位佳丽`. The character trigram alone cannot see
//! a word boundary, so a two-character word and its homophone letters tie on
//! the LM and only the lexical and emission terms separate them.
//!
//! The keep-`K` search is exact per position but bounded, so it never pays the
//! exponential cost of enumerating every reading: at each byte position the
//! best `K` partial paths are kept — already merged by their last two
//! characters, so two paths with the same LM history (but different earlier
//! text) collapse to the better one, exactly as Viterbi merges them — and the
//! window takes the best distinct whole sentences reached at the last byte.

use std::cmp::Ordering;
use std::collections::HashSet;

use crate::ngram::{NgramModel, CP_BOS, CP_EOS};
use crate::user_lexicon::{
    self, UserLexicon, LATTICE_BOOST_SCALE, PROBATION_LATTICE_PENALTY,
};
use crate::user_ngram::UserNgram;
use crate::word_lm::{self, WordNgramModel};

use super::lexicon::PinyinLexicon;
use super::syllables::{self, MAX_WORD_SYLLABLES};

/// Partial paths kept at each byte position. Large enough that a sentence's
/// correct prefix survives a locally-better rival for the several characters
/// it takes the rival to wash out; the merge by last-two-character history
/// means widening this only costs distinct histories, not duplicate states.
const BEAM_WIDTH: usize = 16;

/// Paths kept per `(prev2, prev1)` history before the wider cut. Two full
/// paths can share their last two characters and still differ for the whole
/// sentence before them (`一下车` / `以下车` both end `下车`), and merging them
/// is what the plan calls Viterbi collapse. Keeping a few per history lets the
/// window hold both and leaves the choice to the score instead of to which
/// one happened to be reached first.
///
/// Twenty-four, not eight: the pool's `oracle@pool` sat at ~80 % by eight, so
/// an earlier reading concluded eight was the point it stopped growing. The
/// full 50k corpus shows the *window* keeps climbing past eight — 8 → 24
/// together with no width cut lifts oracle@20 78.8 → 83.5 %, top-1 +0.28 pp,
/// top-5 +1.2 pp (paired χ² 214 on oracle@5), while the per-key p99 stays
/// under the 2 ms gate: the extra histories only enlarge the tail the window
/// already asks for, and the deeper second-best prefixes are what its later
/// pages are made of.
const DIVERSITY: usize = 24;

/// Words kept per span before the emission/lexical prior trims them.
const SPAN_FETCH: usize = 64;
/// Words kept per span after the prior ranks them: the beam can already choose
/// among a span's homophones, so the long tail is never worth its scoring cost.
///
/// Measured on the full 50k set (top1 / top5 / wall): 8 → 58.13 / 73.13 / 27.7 s,
/// **16 → 58.36 / 73.54 / 33.7 s**, 24 → 58.35 / 73.56 / 37.5 s,
/// 32 (old) → 58.26 / 73.49 / 40.9 s. Sixteen is the Pareto point: the widest
/// top1/top5 *and* the fastest of the accurate settings — past it the extra
/// rows are span-tail noise that only costs scoring time.
const SPAN_CANDIDATES: usize = 16;

/// Multiphone guard: a text's weight in any one reading below `1 / EMIT_GUARD`
/// of its total weight is a rare reading and carries a fixed penalty rather
/// than its true emission log, so an ancient `fou` for 不 costs a little and an
/// every-bit-as-real `bu` stays free.
const EMIT_GUARD: f64 = 1000.0;

// `P_emit = (weight(text, py) + ε) / (Σ weight(text, ·) + K ε)`, and the rare
// floor sits at `EMIT_GUARD`'s reciprocal of the total rather than below it.

/// One whole-sentence candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct PinyinCandidate {
    /// The sentence text to commit.
    pub text: String,
    /// The syllable split behind `text`, e.g. `huang zhao`.
    pub segmented: String,
    /// Final score including the EOS transition; drives candidate order.
    pub score: f64,
    /// Number of word edges on the path.
    pub word_count: usize,
    /// Number of syllable positions the path covers.
    pub syllable_count: usize,
}

/// One path prefix covering the first `position` letters. Paths form a parent
/// chain through `start` / `back` indices, so the text is materialized only
/// for the finalists.
#[derive(Debug, Clone)]
struct Node {
    /// Second-to-last character, the model history's older half.
    prev2: u32,
    /// Last character.
    prev1: u32,
    /// Second-to-last word ID for optional in-beam word LM scoring.
    prev_w2: u32,
    /// Last word ID for optional in-beam word LM scoring.
    prev_w1: u32,
    score: f64,
    /// Byte position this edge started at.
    start: usize,
    /// Index of the predecessor inside `nodes[start]`.
    back: usize,
    /// The word this edge emits; `None` for the root.
    word: Option<Word>,
}

/// One word on a path.
///
/// Both strings are shared with the lattice edge (`Arc<str>`), so hanging a
/// path off an edge is two refcount bumps, not two allocations. A decode
/// pushes a node per surviving predecessor per edge, so the per-push copy was
/// the hot path's dominant `malloc`/`memmove` cost.
#[derive(Debug, Clone)]
struct Word {
    text: std::sync::Arc<str>,
    /// Syllable split of this word (`ni hao`).
    split: std::sync::Arc<str>,
}

/// Compact inline storage for a lattice edge's word-LM IDs (`MAX_WORD_SYLLABLES`
/// bounds every edge to ≤ 6 syllables, so 6 slots fit every edge with zero heap
/// allocation).
#[derive(Debug, Clone, Copy, Default)]
struct WordIds {
    ids: [u32; 6],
    len: u8,
}

impl WordIds {
    #[inline]
    fn as_slice(&self) -> &[u32] {
        &self.ids[..self.len as usize]
    }
}

/// One table word on one lattice edge.
#[derive(Debug, Clone)]
struct SpanWord {
    text: std::sync::Arc<str>,
    /// Syllable split of this word (`ni hao`).
    split: std::sync::Arc<str>,
    scalars: Vec<u32>,
    /// Word-LM vocabulary ID(s) for this edge (empty when no word LM is active).
    word_ids: WordIds,
    /// Emission + lexical prior + rank term, already summed.
    prior: f64,
    /// Score of this word's third character onward (plus context-free word tail):
    /// independent of context.
    tail: f64,
    /// True when this multi-char edge already received word-level `UserLexicon`
    /// boosting (prevents double-counting `UserNgram` on word-internal transitions).
    user_boosted: bool,
    /// True when this edge is a confirmed OOV user phrase (protects it from
    /// `.hwng` word-LM `ID_UNK` penalties).
    confirmed_user_oov: bool,
}

/// Whole-sentence candidates for the typed letters `input`, best first.
///
/// `context` is the committed text left of the cursor, used only as model
/// history. This is the single entry point both the translator and the
/// evaluation call; it owns the segmentation decision the older syllable-split
/// API left to its caller.
#[must_use]
pub fn decode(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    input: &str,
    context: &str,
    limit: usize,
) -> Vec<PinyinCandidate> {
    decode_with_user(model, lexicon, None, input, context, limit)
}

/// [`decode`] with the per-user model blended into every character score,
/// single characters included: in 全拼 a one-syllable query is a character
/// choice, so both models re-rank those candidates together (SPEC §7.7).
#[must_use]
pub fn decode_with_user(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    input: &str,
    context: &str,
    limit: usize,
) -> Vec<PinyinCandidate> {
    decode_tuned(model, lexicon, user, input, context, limit, DecodeTuning::default())
}

/// [`decode_with_user`] at an explicit fusion point. The lattice is built and
/// searched with `tuning`, so a dev-split sweep sees the candidates that
/// point actually ranks — not a rescore of another point's beam.
#[must_use]
pub fn decode_tuned(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
) -> Vec<PinyinCandidate> {
    decode_with_word_lm(model, lexicon, user, None, 0.0, 0.0, input, context, limit, tuning)
}

/// [`decode_tuned`] with an optional word-level n-gram model (`.hwng`) fused
/// directly into the beam search transitions (`word_beta * ln P_word + word_penalty`).
/// When `word_lm` is `None` or `word_beta == 0.0`, behavior is bit-identical to
/// [`decode_tuned`].
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_with_word_lm(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
) -> Vec<PinyinCandidate> {
    decode_with_user_lexicon(
        model,
        lexicon,
        user,
        None,
        word_lm,
        word_beta,
        word_penalty,
        input,
        context,
        limit,
        tuning,
    )
}

/// [`decode_with_word_lm`] with an optional dynamic word-level [`UserLexicon`]
/// injected as first-class lattice edges and Hime-BMR edge-prior boosts.
/// When `user_lexicon` is `None`, behavior is bit-identical to [`decode_with_word_lm`].
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_with_user_lexicon(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    user_lexicon: Option<&UserLexicon>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
) -> Vec<PinyinCandidate> {
    let bytes = input.as_bytes();
    let length = bytes.len();
    if length == 0
        || limit == 0
        || length > syllables::MAX_QUERY_LEN
        || !bytes.iter().all(|b| b.is_ascii_lowercase())
    {
        return Vec::new();
    }

    let active_word_lm = word_lm.filter(|_| word_beta != 0.0 || word_penalty != 0.0);
    let scorer = Scorer {
        model,
        user,
        user_lexicon,
        word_lm: active_word_lm,
        word_beta,
        word_penalty,
        tuning,
    };
    let lattice = Lattice::new(&scorer, lexicon, input);
    let (prev2, prev1) = context_tail(context);
    let word_ctx = match active_word_lm {
        Some(wlm) => {
            let (w2, w1) = wlm.context_word_tail(context);
            (w2.unwrap_or(word_lm::ID_BOS), w1.unwrap_or(word_lm::ID_BOS))
        }
        None => (word_lm::ID_BOS, word_lm::ID_BOS),
    };
    decode_over(&scorer, &lattice, input, (prev2, prev1), word_ctx, limit, None)
}

/// Like [`decode_with_word_lm`], but also admits unfinished trailing syllable
/// prefixes (e.g. `gaodeaidepangdeshoud` → `高的矮的胖的瘦的`) and falls
/// back to the longest reachable prefix when a trailing typo leaves the end
/// unreachable. Returns `(candidates, covered_bytes)`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_partial_with_word_lm(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
) -> (Vec<PinyinCandidate>, usize) {
    decode_partial_with_user_lexicon(
        model,
        lexicon,
        user,
        None,
        word_lm,
        word_beta,
        word_penalty,
        input,
        context,
        limit,
        tuning,
    )
}

/// [`decode_partial_with_word_lm`] with optional dynamic [`UserLexicon`] fusion.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_partial_with_user_lexicon(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    user_lexicon: Option<&UserLexicon>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
) -> (Vec<PinyinCandidate>, usize) {
    let bytes = input.as_bytes();
    let length = bytes.len();
    if length == 0
        || limit == 0
        || length > syllables::MAX_QUERY_LEN
        || !bytes.iter().all(|b| b.is_ascii_lowercase())
    {
        return (Vec::new(), 0);
    }

    let active_word_lm = word_lm.filter(|_| word_beta != 0.0 || word_penalty != 0.0);
    let scorer = Scorer {
        model,
        user,
        user_lexicon,
        word_lm: active_word_lm,
        word_beta,
        word_penalty,
        tuning,
    };
    let mut lattice = Lattice::new(&scorer, lexicon, input);
    lattice.add_trailing_prefix_edges(&scorer, lexicon, input);
    let (prev2, prev1) = context_tail(context);
    let (prev_w2, prev_w1) = match active_word_lm {
        Some(wlm) => {
            let (w2, w1) = wlm.context_word_tail(context);
            (w2.unwrap_or(word_lm::ID_BOS), w1.unwrap_or(word_lm::ID_BOS))
        }
        None => (word_lm::ID_BOS, word_lm::ID_BOS),
    };

    let mut nodes: Vec<Vec<Node>> = vec![Vec::new(); length + 1];
    nodes[0].push(Node {
        prev2,
        prev1,
        prev_w2,
        prev_w1,
        score: 0.0,
        start: 0,
        back: 0,
        word: None,
    });
    for start in 0..length {
        prune(&mut nodes[start]);
        if nodes[start].is_empty() {
            continue;
        }
        let Some(edges) = lattice.spans_from(start) else {
            if let Some(fallback) = lattice.fallback(start) {
                merge_edges(&mut nodes, start, std::slice::from_ref(fallback), &scorer);
            }
            continue;
        };
        merge_edges(&mut nodes, start, edges, &scorer);
    }

    let end_pos = if !nodes[length].is_empty() {
        length
    } else {
        let Some(pos) = (1..length).rev().find(|&p| !nodes[p].is_empty()) else {
            return (Vec::new(), 0);
        };
        pos
    };
    let paths = extract_paths(&mut nodes, end_pos, &scorer, limit);
    let covered = if paths.is_empty() { 0 } else { end_pos };
    (paths, covered)
}

/// [`decode_tuned`] continuing from the beam `frontier` holds for the previous
/// keystroke, when it extends that input (plan Phase 2 item 1). The result is
/// exactly the fresh decode's — see [`Frontier`] — but positions before the old
/// end are not re-expanded, which is what keeps a long composition's per-key
/// cost flat instead of linear in its length.
///
/// The caller owns `frontier` (one per session, so the cache lives inside the
/// Fat Core and respects the thin shell); a first key or a gap in the stream
/// passes an empty slot and pays the full decode.
///
/// 双拼 hands the same slot several full-pinyin readings in a row (an
/// ambiguous code), so the slot holds a small set of beams rather than one:
/// each reading continues its own, or starts fresh when none extends it.
#[must_use]
pub fn decode_incremental(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
    frontiers: &mut Vec<Frontier>,
) -> Vec<PinyinCandidate> {
    decode_incremental_with_word_lm(
        model, lexicon, user, None, 0.0, 0.0, input, context, limit, tuning, frontiers,
    )
}

/// [`decode_incremental`] with optional in-beam word-level n-gram fusion.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_incremental_with_word_lm(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
    frontiers: &mut Vec<Frontier>,
) -> Vec<PinyinCandidate> {
    decode_incremental_with_user_lexicon(
        model,
        lexicon,
        user,
        None,
        word_lm,
        word_beta,
        word_penalty,
        input,
        context,
        limit,
        tuning,
        frontiers,
    )
}

/// [`decode_incremental_with_word_lm`] with optional dynamic [`UserLexicon`] fusion.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decode_incremental_with_user_lexicon(
    model: &NgramModel,
    lexicon: &PinyinLexicon,
    user: Option<&UserNgram>,
    user_lexicon: Option<&UserLexicon>,
    word_lm: Option<&WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    input: &str,
    context: &str,
    limit: usize,
    tuning: DecodeTuning,
    frontiers: &mut Vec<Frontier>,
) -> Vec<PinyinCandidate> {
    let bytes = input.as_bytes();
    let length = bytes.len();
    if length == 0
        || limit == 0
        || length > syllables::MAX_QUERY_LEN
        || !bytes.iter().all(|b| b.is_ascii_lowercase())
    {
        frontiers.clear();
        return Vec::new();
    }

    let active_word_lm = word_lm.filter(|_| word_beta != 0.0 || word_penalty != 0.0);
    let scorer = Scorer {
        model,
        user,
        user_lexicon,
        word_lm: active_word_lm,
        word_beta,
        word_penalty,
        tuning,
    };
    let lattice = Lattice::new(&scorer, lexicon, input);
    let (prev2, prev1) = context_tail(context);
    let word_ctx = match active_word_lm {
        Some(wlm) => {
            let (w2, w1) = wlm.context_word_tail(context);
            (w2.unwrap_or(word_lm::ID_BOS), w1.unwrap_or(word_lm::ID_BOS))
        }
        None => (word_lm::ID_BOS, word_lm::ID_BOS),
    };
    decode_over(&scorer, &lattice, input, (prev2, prev1), word_ctx, limit, Some(frontiers))
}

/// Beams kept per session slot. 双拼 expands at most a handful of readings for
/// one code (`MAX_QUERY_COMBOS`), and the next keystroke continues one of them;
/// keeping the recent few lets an ambiguous stream alternate without paying a
/// fresh decode on every switch.
const MAX_FRONTIERS: usize = 8;

/// A beam DP that was already run for a prefix, kept so the next keystroke can
/// continue from it instead of recomputing every earlier position (plan Phase 2
/// item 1, the incremental lattice).
///
/// Two facts make the reuse exact rather than an approximation:
///
/// - Expanding byte `start` reads only `nodes[start]` and the lattice's edges
///   *leaving* `start`, and the beam's pruning at a position sees only that
///   position's own nodes.
/// - An edge's validity depends only on the letters it spans, so the letter
///   appended at position `old_len` can only have *created* edges that end past
///   `old_len`, and only edges starting within [`Lattice::reach`] bytes of it.
///
/// So the continuation reuses every frontier *arriving at* an old byte, and
/// only re-merges the edges that now end past the old input (from the last
/// `reach` starts, whose own frontiers are unchanged). Every edge is still
/// merged exactly once, so the answer is bit-identical to a fresh decode.
#[derive(Debug)]
pub struct Frontier {
    /// The input the frontiers were built for.
    input: String,
    /// Left character context the DP started from (BOS for a composition's first key).
    context: (u32, u32),
    /// Left word context the DP started from (ID_BOS when no word LM or at sentence start).
    word_ctx: (u32, u32),
    /// Signature of active word LM (`(file_bytes, vocab, beta_bits, penalty_bits)`),
    /// ensuring beams built with different word models/weights are never mixed.
    word_lm_sig: Option<(u64, usize, u64, u64)>,
    /// Global tick of the active [`UserLexicon`] (0 when absent) so new user
    /// commits invalidate cached frontiers.
    user_lex_tick: u64,
    /// Scoring point; a different tuning must not reuse these scores.
    tuning: DecodeTuning,
    /// `nodes[0..=input.len()]`: the frontier *arriving at* each old byte.
    /// Every entry but the final one is pruned to the beam; the final one is
    /// the unpruned end frontier (a continuation prunes it like the fresh
    /// decode's loop would).
    nodes: Vec<Vec<Node>>,
}

impl Frontier {
    /// Whether this beam can be continued into `input`: same left context and
    /// scoring point, and `input` strictly extends it.
    fn continues(
        &self,
        input: &str,
        context: (u32, u32),
        word_ctx: (u32, u32),
        word_lm_sig: Option<(u64, usize, u64, u64)>,
        user_lex_tick: u64,
        tuning: DecodeTuning,
    ) -> bool {
        self.context == context
            && self.word_ctx == word_ctx
            && self.word_lm_sig == word_lm_sig
            && self.user_lex_tick == user_lex_tick
            && self.tuning == tuning
            && input.len() > self.input.len()
            && input.starts_with(&self.input)
    }
}

/// Score the lattice and return the best distinct whole sentences. Split out
/// from [`decode_with_user`] so the lattice and the left context are each
/// computed once: the beam below is the only pass that depends on both.
fn decode_over(
    scorer: &Scorer<'_>,
    lattice: &Lattice,
    input: &str,
    context: (u32, u32),
    word_ctx: (u32, u32),
    limit: usize,
    mut frontiers: Option<&mut Vec<Frontier>>,
) -> Vec<PinyinCandidate> {
    let length = input.len();
    let (prev2, prev1) = context;
    let (prev_w2, prev_w1) = word_ctx;
    let word_lm_sig = scorer.word_lm.map(|wlm| {
        (
            wlm.file_bytes(),
            wlm.vocab(),
            scorer.word_beta.to_bits(),
            scorer.word_penalty.to_bits(),
        )
    });
    let user_lex_tick = scorer
        .user_lexicon
        .map_or(0, UserLexicon::global_tick);
    // The stored frontiers arrive at bytes `0..=old_len`; the last one is the
    // old output frontier, still raw. The loop below prunes it exactly as a
    // fresh decode would, then expands it into the new byte, so the
    // continuation is bit-identical.
    let reuse = frontiers
        .as_deref()
        .and_then(|slot| {
            slot.iter().find(|f| {
                f.continues(input, context, word_ctx, word_lm_sig, user_lex_tick, scorer.tuning)
            })
        })
        .map_or(0, |stored| stored.input.len());
    let mut nodes: Vec<Vec<Node>> = Vec::with_capacity(length + 1);
    if reuse > 0 {
        let stored = frontiers
            .as_mut()
            .and_then(|slot| {
                slot.iter().position(|f| {
                    f.continues(
                        input,
                        context,
                        word_ctx,
                        word_lm_sig,
                        user_lex_tick,
                        scorer.tuning,
                    )
                })
            })
            .map(|index| frontiers.as_mut().expect("reuse checked").swap_remove(index))
            .expect("reuse checked");
        nodes.extend(stored.nodes);
        nodes.resize(length + 1, Vec::new());
        // Re-merge the edges the new letters made possible: every edge leaving
        // a start in the last `reach` bytes that now ends past `old_len`.
        for start in reuse.saturating_sub(lattice.reach)..reuse {
            let Some(edges) = lattice.spans_from(start) else { continue };
            let new_ends: Vec<&OwnedEdge> =
                edges.iter().filter(|edge| edge.end > reuse).collect();
            if !new_ends.is_empty() {
                merge_edge_refs(&mut nodes, start, &new_ends, scorer);
            }
        }
    } else {
        nodes.resize(length + 1, Vec::new());
        nodes[0].push(Node {
            prev2,
            prev1,
            prev_w2,
            prev_w1,
            score: 0.0,
            start: 0,
            back: 0,
            word: None,
        });
    }

    for start in reuse..length {
        prune(&mut nodes[start]);
        if nodes[start].is_empty() {
            continue;
        }
        let Some(edges) = lattice.spans_from(start) else {
            // Nothing in the table reads this position, but the *letters* can
            // still be one syllable. Let the model spell it with the most
            // frequent character the table has for that syllable, so a word
            // the table is missing (`留学前`) does not take the whole sentence
            // down with it. This is the LM's least-bad guess, ranked far below
            // any real edge.
            if let Some(fallback) = lattice.fallback(start) {
                merge_edges(&mut nodes, start, std::slice::from_ref(fallback), scorer);
            }
            continue;
        };
        merge_edges(&mut nodes, start, edges, scorer);
    }

    // Keep the beam for the next keystroke before the output cut: the final
    // frontier must be stored raw, exactly as the fresh decode's loop would
    // have handed it on.
    if let Some(stored) = frontiers {
        // Keep only beams a future key could plausibly continue: this one, and
        // whatever the caller is still cycling through. A long composition
        // drops the abandoned readings after this bound.
        stored.push(Frontier {
            input: input.to_owned(),
            context,
            word_ctx,
            word_lm_sig,
            user_lex_tick,
            tuning: scorer.tuning,
            nodes: nodes.clone(),
        });
        if stored.len() > MAX_FRONTIERS {
            stored.remove(0);
        }
    }

    extract_paths(&mut nodes, length, scorer, limit)
}

/// Materialize and rank the best distinct paths ending at `end_pos`.
fn extract_paths(
    nodes: &mut [Vec<Node>],
    end_pos: usize,
    scorer: &Scorer<'_>,
    limit: usize,
) -> Vec<PinyinCandidate> {
    // The final position is the *output* set, so it is not cut to the search
    // beam: the beam exists to keep the per-position frontier cheap, and
    // throwing away reachable sentences here is what used to cap the window at
    // `BEAM_WIDTH` distinct texts no matter how large a candidate limit the
    // caller asked for.
    keep_best(&mut nodes[end_pos], OUTPUT_DEPTH.max(limit));
    let mut paths: Vec<PinyinCandidate> = Vec::with_capacity(nodes[end_pos].len());
    for index in 0..nodes[end_pos].len() {
        let node = &nodes[end_pos][index];
        let words = backtrack(nodes, end_pos, index);
        let text: String = words.iter().map(|word| &*word.text).collect();
        if text.is_empty() {
            continue;
        }
        paths.push(PinyinCandidate {
            text,
            segmented: words.iter().map(|word| &*word.split).collect::<Vec<_>>().join(" "),
            score: node.score
                + scorer.logp(node.prev2, node.prev1, CP_EOS)
                + scorer.word_eos(node.prev_w2, node.prev_w1),
            word_count: words.len(),
            syllable_count: words.iter().map(|word| word.split.split(' ').count()).sum(),
        });
    }
    // Already near-sorted by the beam, so a partial sort plus one dedup pass is
    // cheaper than a full sort of every finalist.
    paths.sort_by(|left, right| {
        right.score.partial_cmp(&left.score).unwrap_or(Ordering::Equal).then_with(|| {
            right.word_count.cmp(&left.word_count)
        })
    });
    let mut seen: HashSet<String> = HashSet::new();
    paths.retain(|path| seen.insert(path.text.clone()));
    paths.truncate(limit);

    paths
}

/// The two models a pinyin path is scored with: the default whole-sentence
/// n-gram and (when the scheme enables it) the learned user n-gram. Every
/// character score goes through [`Self::logp`], single characters included,
/// so both models re-rank a one-syllable query the same way (SPEC §7.7).
struct Scorer<'a> {
    model: &'a NgramModel,
    user: Option<&'a UserNgram>,
    user_lexicon: Option<&'a UserLexicon>,
    word_lm: Option<&'a WordNgramModel>,
    word_beta: f64,
    word_penalty: f64,
    /// Fusion weights for the context-free edge score.
    tuning: DecodeTuning,
}

impl Scorer<'_> {
    /// Base model character log-probability without `UserNgram` (used inside
    /// multi-char words already boosted by `UserLexicon` to prevent double counting).
    #[inline]
    fn base_logp(&self, prev2: u32, prev1: u32, target: u32) -> f64 {
        self.model.logp(prev2, prev1, target)
    }

    /// The default model's log-probability for `target` after `(prev2, prev1)`,
    /// blended with the user model in probability space. An unseen context
    /// keeps the default score exactly.
    #[inline]
    fn logp(&self, prev2: u32, prev1: u32, target: u32) -> f64 {
        let base = self.model.logp(prev2, prev1, target);
        match self.user {
            Some(user) => user
                .blended_logp(base, prev2, prev1, target, self.model.unigram(target))
                .unwrap_or(base),
            None => base,
        }
    }

    #[inline]
    fn word_eos(&self, prev_w2: u32, prev_w1: u32) -> f64 {
        match self.word_lm {
            Some(wlm) if self.word_beta != 0.0 => {
                self.word_beta * wlm.logp_ids(Some(prev_w2), Some(prev_w1), word_lm::ID_EOS)
            }
            _ => 0.0,
        }
    }

    /// Resolve a lexicon edge's word-LM IDs and its context-free tail score
    /// (3rd+ sub-word transitions plus per-word calibration).
    #[inline]
    fn edge_word_ids_and_tail(&self, text: &str, confirmed_user_oov: bool) -> (WordIds, f64) {
        let Some(wlm) = self.word_lm else {
            return (WordIds::default(), 0.0);
        };
        let mut out = WordIds::default();
        if let Some(id) = wlm.word_id(text) {
            out.ids[0] = id;
            out.len = 1;
        } else if confirmed_user_oov {
            // Confirmed OOV user phrases stay one neutral word unit instead of
            // being split into penalized single-char subwords by `.hwng`.
            out.ids[0] = word_lm::ID_UNK;
            out.len = 1;
            return (out, self.word_penalty);
        } else if text.chars().count() > 1 {
            let seg = wlm.segment_ids(text);
            let n = seg.len().min(6);
            out.ids[..n].copy_from_slice(&seg[..n]);
            out.len = n as u8;
        } else {
            out.ids[0] = word_lm::ID_UNK;
            out.len = 1;
        }
        let ids = out.as_slice();
        let mut extra = self.word_penalty * (ids.len() as f64);
        if ids.len() >= 3 && self.word_beta != 0.0 {
            for win in ids.windows(3) {
                extra += self.word_beta * wlm.logp_ids(Some(win[0]), Some(win[1]), win[2]);
            }
        }
        (out, extra)
    }

    /// Context-dependent word-LM head score for the first 1..=2 word IDs of an edge.
    #[inline]
    fn word_head(
        &self,
        prev_w2: u32,
        prev_w1: u32,
        word_ids: &[u32],
        confirmed_user_oov: bool,
    ) -> f64 {
        let Some(wlm) = self.word_lm else {
            return 0.0;
        };
        if self.word_beta == 0.0 {
            return 0.0;
        }
        let Some(&first) = word_ids.first() else {
            return 0.0;
        };
        if confirmed_user_oov && first == word_lm::ID_UNK {
            // Floor the `.hwng` OOV penalty for confirmed user phrases so the
            // word LM never crushes learned user vocabulary inside sentences.
            const USER_OOV_WORD_FLOOR: f64 = -7.0;
            let raw = wlm.logp_ids(Some(prev_w2), Some(prev_w1), first);
            return self.word_beta * raw.max(USER_OOV_WORD_FLOOR);
        }
        let mut total = wlm.logp_ids(Some(prev_w2), Some(prev_w1), first);
        if let Some(&second) = word_ids.get(1) {
            total += wlm.logp_ids(Some(prev_w1), Some(first), second);
        }
        self.word_beta * total
    }
}

// =====================================================================
// The lattice: edges over letter positions.
// =====================================================================

/// An [`Edge`] with room to live in the cache across the whole decode.
struct OwnedEdge {
    end: usize,
    word: SpanWord,
}

/// Every word the table can lay over the letters, keyed by the letter range.
///
/// Building this eagerly for the whole query is the unified substitute for the
/// old "enumerate up to eight syllable segmentations, decode each": the edges
/// are found by asking, at each byte position, which complete syllables or
/// 简拼 initials the letters admit ([`syllables::syllable_lengths`] and
/// [`syllables::initial_lengths`]), then looking up the packed syllable key
/// the run spells. A syllable split is then a *path* through these edges,
/// chosen by the decoder, not a query the caller had to guess.
struct Lattice {
    /// `spans[start]` holds every edge leaving byte `start`, best prior first.
    spans: Vec<Vec<OwnedEdge>>,
    /// `fallbacks[start]` is a single-character edge the model can still use
    /// when `spans[start]` is empty (see [`FALLBACK_EDGES`]).
    fallbacks: Vec<Option<OwnedEdge>>,
    /// Longest edge, in bytes. An appended letter can only have created edges
    /// that start within this many bytes of the old end (plan Phase 2 item 1).
    reach: usize,
}

impl Lattice {
    fn new(scorer: &Scorer<'_>, lexicon: &PinyinLexicon, input: &str) -> Self {
        let bytes = input.as_bytes();
        let length = bytes.len();
        let mut spans: Vec<Vec<OwnedEdge>> = (0..length).map(|_| Vec::new()).collect();
        let mut fallbacks: Vec<Option<OwnedEdge>> = (0..length).map(|_| None).collect();

        for start in 0..length {
            // Every syllable sequence beginning at `start`, up to
            // `MAX_WORD_SYLLABLES` syllables and the query's end. A sequence is
            // one legal reading of those letters (`xian`, `xi an`), and each
            // sequence is one candidate edge: asking the table for its packed
            // key is what turns "the table has a word here" into an edge.
            let mut sequences: Vec<SylSeq> = Vec::new();
            walk_sequences(bytes, start, &mut Vec::new(), &mut Vec::new(), &mut sequences);
            // Two sequences can spell the same packed syllable ids (`lve` and
            // `lue` both canonicalise to `lve`). They yield the same words
            // under the same key, so the second contributes only duplicate
            // edges: skip it by key (a handful of entries) rather than hashing
            // every produced text.
            let mut seen_keys: Vec<u128> = Vec::new();
            for seq in sequences {
                let key = syllables::pack_positions(&seq.ids);
                if key == 0 || seen_keys.contains(&key) {
                    continue;
                }
                seen_keys.push(key);
                let fetched = lexicon.words_under(key, SPAN_FETCH);
                let user_hits = if seq.ids.len() >= 2 {
                    scorer
                        .user_lexicon
                        .map(|ulex| ulex.words_under(key, 16))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if fetched.is_empty() && user_hits.is_empty() {
                    continue;
                }
                let split: std::sync::Arc<str> = split_of(&bytes[start..seq.end], &seq.lens).into();
                let mut scored: Vec<SpanWord> = Vec::with_capacity(fetched.len() + user_hits.len());
                let mut seen_texts: HashSet<std::sync::Arc<str>> = HashSet::new();
                let has_user_activity = seq.ids.len() >= 2
                    && (!user_hits.is_empty()
                        || scorer
                            .user_lexicon
                            .is_some_and(|ulex| ulex.code_fast_total(key) > 1e-6));

                for (text, weight, ordinal) in fetched.into_iter().take(SPAN_CANDIDATES) {
                    let scalars: Vec<u32> = text.chars().map(|c| c as u32).collect();
                    let mut prior = emission_prior(lexicon, &text, weight, ordinal, scorer.tuning);
                    let mut user_boosted = false;
                    if has_user_activity {
                        if let Some(ulex) = scorer.user_lexicon {
                            let ub = ulex.boost_of(key, &text);
                            prior += LATTICE_BOOST_SCALE * ub.boost;
                            user_boosted = ub.commits > 0;
                        }
                    }
                    let (word_ids, word_tail) = scorer.edge_word_ids_and_tail(&text, false);
                    let tail = if user_boosted {
                        tail_score_base(scorer, &scalars)
                    } else {
                        tail_score(scorer, &scalars)
                    };
                    seen_texts.insert(std::sync::Arc::clone(&text));
                    scored.push(SpanWord {
                        tail: tail + word_tail,
                        scalars,
                        word_ids,
                        text,
                        split: std::sync::Arc::clone(&split),
                        prior,
                        user_boosted,
                        confirmed_user_oov: false,
                    });
                }

                // Inject OOV user phrases as first-class multi-char lattice edges.
                for uhit in user_hits {
                    if !seen_texts.insert(std::sync::Arc::clone(&uhit.text)) {
                        continue;
                    }
                    let scalars: Vec<u32> = uhit.text.chars().map(|c| c as u32).collect();
                    if scalars.len() != seq.ids.len() {
                        continue;
                    }
                    let oov_lex = user_lexicon::oov_floor(scalars.len()).ln() - SENTENCE_MASS_LN;
                    let mut prior = scorer.tuning.beta_lex * oov_lex
                        + scorer.tuning.gamma_word
                        + LATTICE_BOOST_SCALE * uhit.boost.boost;
                    let confirmed_oov = !uhit.boost.probationary;
                    if !confirmed_oov {
                        prior += PROBATION_LATTICE_PENALTY;
                    }
                    let (word_ids, word_tail) =
                        scorer.edge_word_ids_and_tail(&uhit.text, confirmed_oov);
                    scored.push(SpanWord {
                        tail: tail_score_base(scorer, &scalars) + word_tail,
                        scalars,
                        word_ids,
                        text: uhit.text,
                        split: std::sync::Arc::clone(&split),
                        prior,
                        user_boosted: true,
                        confirmed_user_oov: confirmed_oov,
                    });
                }

                scored.sort_by(|left, right| {
                    right.prior.partial_cmp(&left.prior).unwrap_or(Ordering::Equal)
                });
                for word in scored {
                    spans[start].push(OwnedEdge { end: seq.end, word });
                }
            }
            spans[start].sort_by(|left, right| {
                right.word.prior.partial_cmp(&left.word.prior).unwrap_or(Ordering::Equal)
            });
            spans[start].truncate(MAX_EDGES_PER_START);
            if spans[start].is_empty() {
                fallbacks[start] = fallback_edge(scorer, lexicon, bytes, start);
            }
        }
        let mut reach = 0usize;
        for (start, edges) in spans.iter().enumerate() {
            for edge in edges {
                reach = reach.max(edge.end - start);
            }
        }
        for (start, edge) in fallbacks.iter().enumerate() {
            if let Some(edge) = edge {
                reach = reach.max(edge.end - start);
            }
        }
        Self { spans, fallbacks, reach }
    }

    /// The single most frequent character the letters at `start` spell as one
    /// syllable, if the table lists one.
    fn fallback(&self, start: usize) -> Option<&OwnedEdge> {
        self.fallbacks.get(start).and_then(Option::as_ref)
    }

    fn spans_from(&self, start: usize) -> Option<&[OwnedEdge]> {
        let edges = self.spans.get(start)?;
        (!edges.is_empty()).then_some(edges.as_slice())
    }

    /// Populate single- and multi-syllable edges ending in an unfinished
    /// trailing syllable prefix at the end of `input`.
    fn add_trailing_prefix_edges(
        &mut self,
        scorer: &Scorer<'_>,
        lexicon: &PinyinLexicon,
        input: &str,
    ) {
        let bytes = input.as_bytes();
        let length = bytes.len();
        for tail_len in 1..syllables::MAX_SYLLABLE_LEN.min(length) {
            let tail_start = length - tail_len;
            if syllables::is_syllable(bytes, tail_start, tail_len)
                || !syllables::is_prefix(bytes, tail_start, tail_len)
            {
                continue;
            }
            let tail_str = &input[tail_start..length];
            let tail_ids = super::lexicon::syllable_ids_with_prefix(tail_str);
            if tail_ids.is_empty() {
                continue;
            }

            let tail_split: std::sync::Arc<str> = tail_str.into();
            let single_hits = lexicon.words_with_tail_ids(&[], tail_ids, 8, 64);
            let mut tail_edges: Vec<OwnedEdge> = single_hits
                .into_iter()
                .map(|(text, weight, ordinal)| {
                    let scalars: Vec<u32> = text.chars().map(|c| c as u32).collect();
                    let prior = emission_prior(lexicon, &text, weight, ordinal, scorer.tuning);
                    let (word_ids, word_tail) = scorer.edge_word_ids_and_tail(&text, false);
                    OwnedEdge {
                        end: length,
                        word: SpanWord {
                            tail: tail_score(scorer, &scalars) + word_tail,
                            scalars,
                            word_ids,
                            text,
                            split: std::sync::Arc::clone(&tail_split),
                            prior,
                            user_boosted: false,
                            confirmed_user_oov: false,
                        },
                    }
                })
                .collect();
            tail_edges.sort_by(|a, b| b.word.prior.total_cmp(&a.word.prior));
            tail_edges.truncate(32);
            self.spans[tail_start].extend(tail_edges);

            let min_start = tail_start.saturating_sub(3 * syllables::MAX_SYLLABLE_LEN);
            for start in min_start..tail_start {
                let mut sequences: Vec<SylSeq> = Vec::new();
                walk_sequences_to(
                    bytes,
                    start,
                    tail_start,
                    3,
                    &mut Vec::new(),
                    &mut Vec::new(),
                    &mut sequences,
                );
                let mut seen_keys: Vec<u128> = Vec::new();
                let mut multi_edges: Vec<OwnedEdge> = Vec::new();
                for seq in sequences {
                    let key = syllables::pack_positions(&seq.ids);
                    if key == 0 || seen_keys.contains(&key) {
                        continue;
                    }
                    seen_keys.push(key);
                    let hits = lexicon.words_with_tail_ids(&seq.ids, tail_ids, 4, 16);
                    if hits.is_empty() {
                        continue;
                    }
                    let prefix_split = split_of(&bytes[start..tail_start], &seq.lens);
                    let split: std::sync::Arc<str> = format!("{prefix_split} {tail_str}").into();
                    for (text, weight, ordinal) in hits {
                        let scalars: Vec<u32> = text.chars().map(|c| c as u32).collect();
                        let prior = emission_prior(lexicon, &text, weight, ordinal, scorer.tuning);
                        let (word_ids, word_tail) = scorer.edge_word_ids_and_tail(&text, false);
                        multi_edges.push(OwnedEdge {
                            end: length,
                            word: SpanWord {
                                tail: tail_score(scorer, &scalars) + word_tail,
                                scalars,
                                word_ids,
                                text,
                                split: std::sync::Arc::clone(&split),
                                prior,
                                user_boosted: false,
                                confirmed_user_oov: false,
                            },
                        });
                    }
                }
                multi_edges.sort_by(|a, b| b.word.prior.total_cmp(&a.word.prior));
                multi_edges.truncate(16);
                self.spans[start].extend(multi_edges);
            }
        }
    }
}

/// The best single-character edge for the syllable starting at `start`:
/// the first table word under that syllable's key, by table frequency. `None`
/// when the letters spell no complete syllable.
fn fallback_edge(scorer: &Scorer<'_>, lexicon: &PinyinLexicon, bytes: &[u8], start: usize) -> Option<OwnedEdge> {
    let mut lengths = syllables::syllable_lengths(bytes, start);
    lengths.sort_unstable_by(|a, b| b.cmp(a));
    let mut best: Option<OwnedEdge> = None;
    for length in lengths {
        let end = start + length;
        let text = std::str::from_utf8(&bytes[start..end]).ok()?;
        let id = syllables::syllable_id(syllables::canonical(text))?;
        let key = syllables::pack_positions(&[id]);
        let Some((word, weight, ordinal)) = lexicon.words_under(key, FALLBACK_EDGES).into_iter().next() else {
            continue;
        };
        let scalars: Vec<u32> = word.chars().map(|c| c as u32).collect();
        let prior = emission_prior(lexicon, &word, weight, ordinal, scorer.tuning);
        let (word_ids, word_tail) = scorer.edge_word_ids_and_tail(&word, false);
        let edge = OwnedEdge {
            end,
            word: SpanWord {
                tail: tail_score(scorer, &scalars) + word_tail,
                scalars,
                word_ids,
                text: word,
                split: syllables::canonical(text).to_owned().into(),
                prior,
                user_boosted: false,
                confirmed_user_oov: false,
            },
        };
        if best.as_ref().is_none_or(|b| edge.word.prior > b.word.prior || (edge.word.prior == b.word.prior && edge.end > b.end)) {
            best = Some(edge);
        }
        // A longer syllable reading is preferred when its prior ties; keep
        // looking through every valid length before settling.
    }
    best
}

/// One syllable reading of the letters from a start byte: the ids, the byte
/// lengths of each syllable, and the byte position it ends at.
struct SylSeq {
    ids: Vec<u32>,
    /// Length in bytes of each syllable, in order.
    lens: Vec<usize>,
    end: usize,
}

/// Enumerate every syllable sequence over `bytes[start..]` of at most
/// `MAX_WORD_SYLLABLES` syllables. Every complete-syllable reading is kept —
/// `xian` and `xi an` are both real syllable sequences the table has words
/// under, and only the model can decide which fits.
fn walk_sequences(bytes: &[u8], start: usize, ids: &mut Vec<u32>, lens: &mut Vec<usize>, out: &mut Vec<SylSeq>) {
    if !ids.is_empty() {
        out.push(SylSeq { ids: ids.clone(), lens: lens.clone(), end: start });
    }
    if ids.len() >= MAX_WORD_SYLLABLES {
        return;
    }
    let mut lengths = syllables::syllable_lengths(bytes, start);
    lengths.sort_unstable_by(|a, b| b.cmp(a));
    for length in lengths {
        let text = std::str::from_utf8(&bytes[start..start + length]).expect("ascii");
        let Some(id) = syllables::syllable_id(syllables::canonical(text)) else { continue };
        ids.push(id);
        lens.push(length);
        walk_sequences(bytes, start + length, ids, lens, out);
        ids.pop();
        lens.pop();
    }
}

/// Enumerate every complete-syllable sequence over `bytes[start..target]` of
/// `1..=max_syls` syllables ending strictly at `target`.
fn walk_sequences_to(
    bytes: &[u8],
    start: usize,
    target: usize,
    max_syls: usize,
    ids: &mut Vec<u32>,
    lens: &mut Vec<usize>,
    out: &mut Vec<SylSeq>,
) {
    if start == target {
        if !ids.is_empty() {
            out.push(SylSeq { ids: ids.clone(), lens: lens.clone(), end: target });
        }
        return;
    }
    if ids.len() >= max_syls || start > target {
        return;
    }
    let mut lengths = syllables::syllable_lengths(bytes, start);
    lengths.sort_unstable_by(|a, b| b.cmp(a));
    for length in lengths {
        if start + length > target {
            continue;
        }
        let text = std::str::from_utf8(&bytes[start..start + length]).expect("ascii");
        let Some(id) = syllables::syllable_id(syllables::canonical(text)) else { continue };
        ids.push(id);
        lens.push(length);
        walk_sequences_to(bytes, start + length, target, max_syls, ids, lens, out);
        ids.pop();
        lens.pop();
    }
}

/// The display split of one syllable run (`ni hao`), built from the query's
/// own bytes so no per-word string allocation happens on the hot path.
fn split_of(bytes: &[u8], lens: &[usize]) -> String {
    let mut out = String::with_capacity(bytes.len() + lens.len());
    let mut at = 0;
    for &len in lens {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(std::str::from_utf8(&bytes[at..at + len]).expect("ascii"));
        at += len;
    }
    out
}

/// One fallback edge per empty position: the most frequent character the table
/// lists for the single syllable the letters spell there. The sentence decoder
/// uses it when no *word* covers a position, which the table is missing for a
/// few hundred very common multi-character words but never for a single
/// character.
const FALLBACK_EDGES: usize = 1;

/// Most edges kept leaving one byte position, across every end. A dense
/// syllable like `yi` has dozens of single-character homophones; keeping the
/// top few by prior leaves the model room to choose without paying for the
/// tail that can never outrank the beam.
const MAX_EDGES_PER_START: usize = 96;

/// A light penalty for a non-first table rank, as in 形码整句.
const RANK_PENALTY: f64 = 0.03;

/// The 重码 penalty for the `ordinal`-th row inside its syllable key, written
/// `RANK_PENALTY · ln(ordinal)` as SPEC §8.2.3 defines it (the first row is
/// free). The log beats a linear step because a dense syllable's tail is long:
/// `yi` has hundreds of readings, and a linear penalty would push every one of
/// them behind an unrelated word that merely sits higher in its own short key.
fn rank_penalty(ordinal: usize, scale: f64) -> f64 {
    (ordinal.max(1) as f64).ln() * scale
}

/// The weight of the emission term in the final score (see [`emission_prior`]).
const BETA_TABLE: f64 = 1.5;
/// The weight of the lexical (table frequency) term in the final score.
const BETA_LEX: f64 = 0.85;

/// The per-word penalty: a word boundary is cheap but not free, so two
/// readings that tie on the LM do not fragment into single characters.
const GAMMA_WORD: f64 = 0.0;

/// The three fusion weights of the noise-channel score plus the 重码 term.
///
/// The LM term carries weight `1`, so only the ratios to it are meaningful;
/// [`DecodeTuning::default`] is the shipped point and is what every production
/// path uses. The struct exists so a dev-split sweep (plan Phase 1 item 1) can
/// move the point without editing constants, and so a sweep measures the real
/// lattice rather than a post-hoc rescore that misses the beam it shaped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecodeTuning {
    /// Weight of `log P(pinyin | text)`.
    pub beta_table: f64,
    /// Weight of `log P_lex(text)`.
    pub beta_lex: f64,
    /// Per-word penalty.
    pub gamma_word: f64,
    /// Scale of `ln(ordinal)` for a non-first table row.
    pub rank_penalty: f64,
}

impl Default for DecodeTuning {
    fn default() -> Self {
        Self {
            beta_table: BETA_TABLE,
            beta_lex: BETA_LEX,
            gamma_word: GAMMA_WORD,
            rank_penalty: RANK_PENALTY,
        }
    }
}

/// Frequency of a text that is its own whole sentence. It is subtracted for
/// the word the table treats as a unit, so a one-word sentence and a
/// two-word sentence are scored on the same scale and the decision turns on
/// the LM; without it the per-row `text_weight` makes every split look better
/// than the word the user typed. Offline `Σ` over every positive row.
const SENTENCE_MASS_LN: f64 = 19.307_829;

/// `β_emit · log P(pinyin | text) + β_lex · log P_lex(text)`, the context-free
/// part of an edge's score.
///
/// `P(pinyin | text)` is the reading's share of the text's total table weight,
/// so a text the table spells chiefly `bu` pays little for a `bu` edge and
/// much for its `fou` reading — the noise channel SPEC §8.2 names.
/// `P_lex(text) = weight(text) / Σ weight(all)` is the table's frequency
/// prior for the word itself. With both terms present the score of a word edge
/// is comparable with the score of the characters it could split into, which is
/// what stops `单位佳丽` from beating `单位家里`.
fn emission_prior(
    lexicon: &PinyinLexicon,
    text: &str,
    weight: i64,
    ordinal: usize,
    tuning: DecodeTuning,
) -> f64 {
    let total = lexicon.text_weight(text);
    let reading = weight.max(0) as f64;
    // A reading the table rates at nothing — an ancient or rare polyphone — is
    // held to a floor of one `EMIT_GUARD`th of the text's weight rather than
    // its literal zero, so it is damped without being erased.
    let reading_weight = reading.max(total / EMIT_GUARD).max(1e-6);
    let emit = (reading_weight / total.max(1e-6)).ln();
    // P_lex, normalized against the table's total positive mass rather than
    // itself, so a longer word does not get a free per-character bonus.
    let lex = total.max(1.0).ln() - SENTENCE_MASS_LN;
    tuning.beta_table * emit
        + tuning.beta_lex * lex
        + tuning.gamma_word
        - rank_penalty(ordinal, tuning.rank_penalty)
}

/// Predecessors each edge hangs off. One is plain Viterbi and throws the
/// second-best prefix away; widening this is what stopped the pool from
/// collapsing to ten paths (top-5 68.6 % → 73.3 % at the same wall clock).
///
/// Twelve, from six: together with `DIVERSITY` 8 → 16 this is the cheapest way
/// to grow the whole-sentence window's recall (top-5 +2.4 pp, top-10 +3.3 pp
/// on 50k, `DIVERSITY`'s note has the paired test) — the second-best prefix of
/// an earlier half is what the deeper window pages are made of. Past twelve
/// the pool's oracle stops moving (oracle@20 80.10 % at 10, 12, 16 and 24
/// alike), so the tail is spent.
const PREDECESSORS: usize = 12;

/// Hang every edge leaving `start` off its best predecessor.
fn merge_edges(
    nodes: &mut [Vec<Node>],
    start: usize,
    edges: &[OwnedEdge],
    scorer: &Scorer<'_>,
) {
    let refs: Vec<&OwnedEdge> = edges.iter().collect();
    merge_edge_refs(nodes, start, &refs, scorer);
}

/// [`merge_edges`] over borrowed edges, for the incremental continuation that
/// filters the lattice to the ends past the retained prefix.
fn merge_edge_refs(
    nodes: &mut [Vec<Node>],
    start: usize,
    edges: &[&OwnedEdge],
    scorer: &Scorer<'_>,
) {
    let keep = PREDECESSORS.max(1);
    // `prune` keeps up to `DIVERSITY` paths per `(prev2, prev1)` history, so most
    // of `nodes[start]` is groups that share a history. The transition depends
    // only on `(prev2, prev1, edge)`, so the two LM lookups inside it are the
    // same for a whole group: compute each distinct history once per edge
    // instead of once per predecessor. The history set is tiny (≤ `BEAM_WIDTH`),
    // so a linear scan beats a map and its hashing.
    let mut trans_cache: Vec<(u32, u32, f64)> = Vec::new();
    let mut word_cache: Vec<(u32, u32, f64)> = Vec::new();
    let has_word_lm = scorer.word_lm.is_some();
    for edge in edges {
        // Each edge hangs off its `keep` best predecessors. One predecessor is
        // plain Viterbi; more than one keeps the second-best prefix alive, so a
        // sentence whose earlier half scores slightly worse still reaches the
        // final window (the plan's Backward A* K-best).
        trans_cache.clear();
        if has_word_lm {
            word_cache.clear();
        }
        let mut best: Vec<(f64, usize)> = Vec::with_capacity(keep);
        for (index, previous) in nodes[start].iter().enumerate() {
            let cached = trans_cache
                .iter()
                .find(|probe| probe.0 == previous.prev2 && probe.1 == previous.prev1)
                .map(|probe| probe.2);
            let char_head = match cached {
                Some(value) => value,
                None => {
                    let value = transition(scorer, previous.prev2, previous.prev1, edge);
                    trans_cache.push((previous.prev2, previous.prev1, value));
                    value
                }
            };
            let word_head = if has_word_lm {
                match word_cache
                    .iter()
                    .find(|probe| probe.0 == previous.prev_w2 && probe.1 == previous.prev_w1)
                    .map(|probe| probe.2)
                {
                    Some(value) => value,
                    None => {
                        let value = scorer.word_head(
                            previous.prev_w2,
                            previous.prev_w1,
                            edge.word.word_ids.as_slice(),
                            edge.word.confirmed_user_oov,
                        );
                        word_cache.push((previous.prev_w2, previous.prev_w1, value));
                        value
                    }
                }
            } else {
                0.0
            };
            let total = previous.score + char_head + word_head;
            if best.len() < keep {
                best.push((total, index));
                if best.len() == keep {
                    best.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
                }
            } else if total > best[keep - 1].0 {
                best[keep - 1] = (total, index);
                let mut at = keep - 1;
                while at > 0 && best[at].0 > best[at - 1].0 {
                    best.swap(at, at - 1);
                    at -= 1;
                }
            }
        }
        for &(total, index) in &best {
            if total == f64::NEG_INFINITY {
                continue;
            }
            let prev_node = &nodes[start][index];
            let (prev2, prev1) = tail_context(&edge.word.scalars, prev_node.prev1);
            let (prev_w2, prev_w1) = if has_word_lm {
                tail_context(edge.word.word_ids.as_slice(), prev_node.prev_w1)
            } else {
                (word_lm::ID_BOS, word_lm::ID_BOS)
            };
            nodes[edge.end].push(Node {
                prev2,
                prev1,
                prev_w2,
                prev_w1,
                score: total + edge.word.prior,
                start,
                back: index,
                word: Some(Word {
                    text: std::sync::Arc::clone(&edge.word.text),
                    split: std::sync::Arc::clone(&edge.word.split),
                }),
            });
        }
    }
}

// =====================================================================
// Viterbi beam and backtracking.
// =====================================================================

/// Most states the final position keeps before the window's own `limit` cuts
/// it. Larger than [`BEAM_WIDTH`] because a whole sentence may legitimately
/// end on many histories and the caller asked for more than one answer.
const OUTPUT_DEPTH: usize = 64;

/// Merge paths with the same last two characters, then cut to `width`.
///
/// The frontier holds at most `BEAM_WIDTH` (or `OUTPUT_DEPTH` at the last
/// position) nodes, so grouping by history is a linear scan over a handful of
/// groups — no `HashMap`, no SipHash on the per-keystroke hot path — and the
/// group order is deterministic (first-seen), not hash order.
fn keep_best(nodes: &mut Vec<Node>, width: usize) {
    let diversity = DIVERSITY.max(1);
    let kept: Vec<Node> = nodes.drain(..).collect();
    let mut groups: Vec<(u32, u32, Vec<usize>)> = Vec::new();
    for (index, node) in kept.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|group| group.0 == node.prev2 && group.1 == node.prev1)
        {
            Some(group) => group.2.push(index),
            None => groups.push((node.prev2, node.prev1, vec![index])),
        }
    }
    let mut merged: Vec<Node> = Vec::with_capacity(kept.len());
    for (_, _, mut members) in groups {
        if diversity == 1 {
            // Plain Viterbi: keep the single best prefix for this history.
            members.sort_by(|&a, &b| kept[b].score.total_cmp(&kept[a].score));
            let best = members[0];
            merged.push(kept[best].clone());
            continue;
        }
        members.sort_by(|&a, &b| kept[b].score.total_cmp(&kept[a].score));
        members.truncate(diversity);
        // A `Node` clone shares its word strings (`Arc`) and copies plain
        // scalars, so cloning the chosen rows is far cheaper than tracking
        // index remaps through removals.
        for member in members {
            merged.push(kept[member].clone());
        }
    }
    merged.sort_by(|left, right| right.score.total_cmp(&left.score));
    merged.truncate(width);
    *nodes = merged;
}

/// Merge paths with the same last two characters, then cut to the frontier
/// width.
///
/// The width is not [`BEAM_WIDTH`] alone: plan Phase 1 item 3's "forward
/// Viterbi + exact K-best" shows up here as a *much* wider cut than one screen
/// of history, bounded instead by [`FRONTIER_WIDTH`]. The per-history diversity
/// is what keeps the frontier from exploding; the width bound only stops a
/// pathological query from paying for a frontier nothing downstream reads.
/// Measured on the full 50k: the gold reaches the window for 83.5 % of queries
/// (oracle@20 78.8 → 83.5), top-1 58.39 → 58.67, top-5 +1.2 pp, top-10
/// +1.6 pp, CER 5.12 → 5.04 %, eval 6.7 → 12.2 s (G1 asks ≤ 25 s).
fn prune(nodes: &mut Vec<Node>) {
    keep_best(nodes, FRONTIER_WIDTH);
}

/// Paths one frontier keeps after the merge: sixteen histories of eight deep
/// is the measured Pareto point — wider buys ~0.02 pp top-1 for nearly double
/// the eval wall clock (31.5 s at [`BEAM_WIDTH`] × [`DIVERSITY`] = 384).
const FRONTIER_WIDTH: usize = 64;

/// Walk the parent chain back to the root.
fn backtrack(nodes: &[Vec<Node>], position: usize, index: usize) -> Vec<Word> {
    let mut words = Vec::new();
    let mut position = position;
    let mut index = index;
    while position > 0 {
        let node = &nodes[position][index];
        if let Some(word) = &node.word {
            words.push(word.clone());
        }
        position = node.start;
        index = node.back;
    }
    words.reverse();
    words
}

/// Score of a word's third character onward: only the first two characters
/// consume the path context.
fn tail_score(scorer: &Scorer<'_>, scalars: &[u32]) -> f64 {
    scalars
        .windows(3)
        .map(|window| scorer.logp(window[0], window[1], window[2]))
        .sum()
}

/// Same as [`tail_score`] using only the base model (for multi-char edges that
/// already received `UserLexicon` boosting, avoiding double-counting `UserNgram`).
fn tail_score_base(scorer: &Scorer<'_>, scalars: &[u32]) -> f64 {
    scalars
        .windows(3)
        .map(|window| scorer.base_logp(window[0], window[1], window[2]))
        .sum()
}

/// Score of appending `edge` after `(prev2, prev1)`: its first two characters
/// consume the path context, the rest is context-free.
fn transition(scorer: &Scorer<'_>, prev2: u32, prev1: u32, edge: &OwnedEdge) -> f64 {
    head_score_with(
        scorer,
        prev2,
        prev1,
        &edge.word.scalars,
        edge.word.user_boosted,
    ) + edge.word.tail
}

fn head_score_with(
    scorer: &Scorer<'_>,
    prev2: u32,
    prev1: u32,
    scalars: &[u32],
    user_boosted: bool,
) -> f64 {
    let Some(&first) = scalars.first() else { return 0.0 };
    // Always keep cross-word transition `(prev2, prev1) -> first` blended with
    // `UserNgram`; for a word already boosted by `UserLexicon`, score its
    // internal `first -> second` transition on the base model alone.
    let mut total = scorer.logp(prev2, prev1, first);
    if let Some(&second) = scalars.get(1) {
        total += if user_boosted {
            scorer.base_logp(prev1, first, second)
        } else {
            scorer.logp(prev1, first, second)
        };
    }
    total
}

/// The last two characters a path ends with after appending `scalars`. A
/// one-character word shifts the old last character back: `(A, B)` → `(B, C)`.
fn tail_context(scalars: &[u32], fallback: u32) -> (u32, u32) {
    match scalars.len() {
        0 => (fallback, fallback),
        1 => (fallback, scalars[0]),
        _ => (scalars[scalars.len() - 2], scalars[scalars.len() - 1]),
    }
}

/// The `(prev2, prev1)` history a left context seeds the model with.
pub(crate) fn context_tail(context: &str) -> (u32, u32) {
    let scalars: Vec<u32> = context.chars().map(|c| c as u32).collect();
    let mut prev2 = CP_BOS;
    let mut prev1 = CP_BOS;
    for &scalar in scalars.iter().rev().take(2).rev() {
        prev2 = prev1;
        prev1 = scalar;
    }
    (prev2, prev1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The history seeds from the committed text's last two characters; an
    /// empty context starts the sentence at BOS.
    #[test]
    fn the_context_tail_is_the_last_two_characters() {
        assert_eq!(context_tail(""), (CP_BOS, CP_BOS));
        assert_eq!(context_tail("我"), (CP_BOS, '我' as u32));
        let (prev2, prev1) = context_tail("今天");
        assert_eq!((prev2, prev1), ('今' as u32, '天' as u32));
        // Only the tail matters, however long the context is.
        assert_eq!(context_tail("很久以前今天"), ('今' as u32, '天' as u32));
    }

    fn node(prev2: u32, prev1: u32, score: f64, start: usize, back: usize) -> Node {
        Node {
            prev2,
            prev1,
            prev_w2: word_lm::ID_BOS,
            prev_w1: word_lm::ID_BOS,
            score,
            start,
            back,
            word: None,
        }
    }

    /// `keep_best` groups by history, keeps the top `DIVERSITY` per group, then
    /// cuts to `width`. The nodes it returns must still be valid children: the
    /// `start` / `back` indices point at a *different* (already-pruned) frontier,
    /// so they ride along untouched, and the selection must be exactly the
    /// best-by-score, never a hash-order accident.
    #[test]
    fn keep_best_keeps_the_best_per_history_with_its_indices() {
        let mut nodes = vec![
            node('a' as u32, 'b' as u32, 1.0, 7, 3),
            node('a' as u32, 'b' as u32, 9.0, 7, 5),
            node('a' as u32, 'b' as u32, 5.0, 7, 1),
            node('c' as u32, 'd' as u32, 2.0, 7, 0),
        ];
        // DIVERSITY >= 3 here, so every node survives its group; the width cut
        // keeps the top three by score, in descending order.
        keep_best(&mut nodes, 3);
        let kept: Vec<f64> = nodes.iter().map(|node| node.score).collect();
        assert_eq!(kept, vec![9.0, 5.0, 2.0]);
        assert_eq!((nodes[0].start, nodes[0].back), (7, 5), "indices ride along");
        assert_eq!((nodes[1].start, nodes[1].back), (7, 1));
    }

    /// The frontier `prune` hands on is not cut to one screen of history: a
    /// path whose earlier half scores slightly worse than a rival ending in the
    /// same two characters must survive, or the deeper window pages (and the
    /// reranker reading them) cannot see it. Plan Phase 1 item 3.
    #[test]
    fn prune_keeps_a_deep_sibling_of_each_history() {
        let mut nodes: Vec<Node> = (0..BEAM_WIDTH).map(|rank| {
            // Same history, decreasing score: all but the last are bleaker
            // siblings of the winner.
            node('a' as u32, 'b' as u32, 100.0 - rank as f64, 7, rank)
        }).collect();
        prune(&mut nodes);
        assert_eq!(nodes.len(), BEAM_WIDTH, "every deeper sibling survives");
        assert_eq!(
            nodes.iter().filter(|n| n.prev2 == 'a' as u32).count(),
            BEAM_WIDTH,
            "they are the same history, so all survive the diversity merge"
        );
    }

    /// Nothing decodable: empty, non-letters, a half-typed tail, or a query
    /// The lattice spans the *letters*, so a query the table has no single row
    /// for still decodes into the chain of table words that spells it.
    #[test]
    fn a_query_without_a_row_decodes_into_its_characters() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse("黄\thuang\t5843\n照\tzhao\t100\n");
        let list = decode(&model, &lexicon, "huangzhao", "", 5);
        assert_eq!(list[0].text, "黄照", "{list:?}");
        assert_eq!(list[0].segmented, "huang zhao");
        assert_eq!(list[0].syllable_count, 2);
        assert_eq!(list[0].word_count, 2);
        // The one-row sentence, when the table has it, is also a lattice path.
        let lexicon = PinyinLexicon::parse("黄照\thuangzhao\t100\n黄\thuang\t10\n照\tzhao\t10\n");
        let list = decode(&model, &lexicon, "huangzhao", "", 5);
        assert_eq!(list[0].text, "黄照", "{list:?}");
    }

    /// Nothing decodable: empty, non-letters, a half-typed tail, or a query
    /// beyond the cap answer with no candidates rather than a partial one.
    #[test]
    fn undecodable_queries_answer_nothing() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse("你\tni\t100\n好\thao\t100\n");
        for input in ["", "ni好", "n", "ni!"] {
            assert!(decode(&model, &lexicon, input, "", 5).is_empty(), "{input}");
        }
        assert!(decode(&model, &lexicon, "ni", "", 0).is_empty());
        let overlong = "n".repeat(syllables::MAX_QUERY_LEN + 1);
        assert!(decode(&model, &lexicon, &overlong, "", 5).is_empty());
    }

    /// A single-syllable query is still a path (one character), scored with
    /// the same emission prior the word stage uses; the translator drops it,
    /// but the decoder itself must not special-case it.
    #[test]
    fn a_single_syllable_decodes_to_its_character_readings() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse("泥\tni\t100\n你\tni\t90\n呢\tni\t80\n");
        let list = decode(&model, &lexicon, "ni", "", 3);
        assert_eq!(list.len(), 3, "{list:?}");
        assert!(list.iter().all(|candidate| candidate.text.chars().count() == 1));
    }

    #[test]
    fn decode_partial_with_word_lm_completes_unfinished_tail_and_recovers_from_typo() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse(
            "高\tgao\t50000\n\
             的\tde\t60000\n\
             矮\tai\t40000\n\
             胖\tpang\t40000\n\
             瘦\tshou\t40000\n\
             高的\tgaode\t30000\n\
             得\tde\t20000\n\
             地\tde\t20000\n\
             手\tshou\t35000\n\
             到\tdao\t30000\n",
        );

        let (c_d, cov_d) = decode_partial_with_word_lm(
            &model,
            &lexicon,
            None,
            None,
            0.0,
            0.0,
            "gaodeaidepangdeshoud",
            "",
            5,
            DecodeTuning::default(),
        );
        assert_eq!(cov_d, 20);
        assert_eq!(c_d[0].text, "高的矮的胖的瘦的", "{c_d:?}");
        assert_eq!(c_d[0].segmented, "gao de ai de pang de shou d");

        let (c_sho, cov_sho) = decode_partial_with_word_lm(
            &model,
            &lexicon,
            None,
            None,
            0.0,
            0.0,
            "gaodeaidepangdesho",
            "",
            5,
            DecodeTuning::default(),
        );
        assert_eq!(cov_sho, 18);
        assert!(c_sho[0].text.starts_with("高的矮的胖的"), "{c_sho:?}");
        assert_eq!(c_sho[0].segmented, "gao de ai de pang de sho");
        assert!(c_sho.iter().any(|c| c.text == "高的矮的胖的瘦"), "{c_sho:?}");

        let (c_typo, cov_typo) = decode_partial_with_word_lm(
            &model,
            &lexicon,
            None,
            None,
            0.0,
            0.0,
            "gaodeaidepangdeshouu",
            "",
            5,
            DecodeTuning::default(),
        );
        assert_eq!(cov_typo, 19);
        assert!(c_typo[0].text.starts_with("高的矮的胖的"), "{c_typo:?}");
        assert_eq!(c_typo[0].segmented, "gao de ai de pang de shou");
        assert!(c_typo.iter().any(|c| c.text == "高的矮的胖的瘦"), "{c_typo:?}");
    }
}

#[cfg(test)]
mod incremental_tests {
    use super::*;
    use crate::pinyin::lexicon::PinyinLexicon;

    /// Extending a decode must reproduce the fresh decode exactly: same texts,
    /// same order, same scores. This is the contract that makes Phase 2 item 1
    /// a latency change only — a single divergent prefix would silently shift
    /// what typing shows.
    #[test]
    fn an_extended_decode_is_the_fresh_decode() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse(
            "在\tzai\t9000\n光\tguang\t8000\n线\txian\t7000\n调\ttiao\t6000\n整\tzheng\t5000\n\
             键\tjian\t4000\n盘\tpan\t3000\n亮\tliang\t2000\n度\tdu\t1500\n\
             在光线\tzaiguangxian\t500\n调整\tzheng\t900\n",
        );
        for query in ["zaiguangxianjiao", "tiaozhengjianpanliangdu", "zaiguangxian"] {
            let bytes = query.as_bytes();
            let mut frontier = Vec::new();
            for len in 1..=bytes.len() {
                let prefix = std::str::from_utf8(&bytes[..len]).unwrap();
                let incremental = decode_incremental(
                    &model,
                    &lexicon,
                    None,
                    prefix,
                    "",
                    10,
                    DecodeTuning::default(),
                    &mut frontier,
                );
                let fresh = decode(&model, &lexicon, prefix, "", 10);
                assert_eq!(incremental, fresh, "prefix {prefix:?}");
            }
        }
    }

    /// A decode that does not extend the cached prefix (a deletion, a jump)
    /// must fall back to the fresh answer rather than reuse stale frontiers.
    #[test]
    fn a_gap_in_the_stream_starts_over() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let lexicon = PinyinLexicon::parse("你\tni\t9000\n好\thao\t8000\n");
        let mut frontier = Vec::new();
        let _ = decode_incremental(
            &model, &lexicon, None, "nihao", "", 5, DecodeTuning::default(), &mut frontier,
        );
        let after_edit = decode_incremental(
            &model, &lexicon, None, "hao", "", 5, DecodeTuning::default(), &mut frontier,
        );
        assert_eq!(after_edit, decode(&model, &lexicon, "hao", "", 5));
    }

    /// Incremental decoding with in-beam word LM fusion must remain bit-identical
    /// to a fresh decode at every prefix.
    #[test]
    fn incremental_decode_with_word_lm_matches_fresh_decode() {
        let Some(model) = crate::session::tests::shipped_model() else { return };
        let path = std::env::temp_dir().join(format!(
            "hime-inc-word-lm-{}.hwng",
            std::process::id()
        ));
        std::fs::write(&path, crate::word_lm::tests::synthetic_hwng(3)).unwrap();
        let wlm = crate::word_lm::WordNgramModel::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        let lexicon = PinyinLexicon::parse(
            "今天\tjintian\t5000\n天气\ttianqi\t4000\n很好\thenhao\t3000\n\
             今\tjin\t1000\n天\ttian\t2000\n气\tqi\t1000\n很\then\t1500\n好\thao\t2000\n\
             单位\tdanwei\t3000\n家里\tjiali\t2000\n佳丽\tjiali\t1800\n",
        );
        let (beta, pen) = wlm.pinyin_beam_weights();
        for query in ["jintiantianqihenhao", "danweijiali"] {
            let bytes = query.as_bytes();
            let mut frontier = Vec::new();
            for len in 1..=bytes.len() {
                let prefix = std::str::from_utf8(&bytes[..len]).unwrap();
                let inc = decode_incremental_with_word_lm(
                    &model,
                    &lexicon,
                    None,
                    Some(&wlm),
                    beta,
                    pen,
                    prefix,
                    "",
                    10,
                    DecodeTuning::default(),
                    &mut frontier,
                );
                let fresh = decode_with_word_lm(
                    &model,
                    &lexicon,
                    None,
                    Some(&wlm),
                    beta,
                    pen,
                    prefix,
                    "",
                    10,
                    DecodeTuning::default(),
                );
                assert_eq!(inc, fresh, "word-LM incremental mismatch at prefix {prefix:?}");
            }
        }
    }
}
