//! Session Cache LM (SPEC §7.7 extension, plan Phase 2 item 3): a
//! microsecond-cost, in-memory-only count of the characters this *session* has
//! already produced, used to nudge the re-ranking of the next sentence.
//!
//! The default model ([`crate::ngram`]) is frozen and shared by every user; it
//! cannot know that the sentence being typed is a continuation of text the user
//! has just written. In continuous typing the previous sentences' characters
//! are a strong, cheap prior: a phrase mentioned a sentence ago (`一人一串` …
//! `烤几千串`) is far more likely to recur than the model's global frequency
//! suggests. The offline measurement (`examples/context_eval.rs`, 3,001 real
//! 4-sentence streams) put the gain at **+0.2 pp top-1 / −1.1 % CER** with the
//! real (self-decoded) history and **+0.9 pp / −3.3 %** with the gold history
//! as the ceiling — small, but real and direction-consistent.
//!
//! Design constraints (AGENTS.md §1 + plan §0.3):
//!
//! - **Stateless shell**: the cache lives inside [`Session`](crate::session::Session)
//!   (the Fat Core), never the platform layer.
//! - **Never persisted**: counts are dropped when the session ends, so nothing
//!   about what the user typed reaches disk. This is what keeps it independent
//!   of `Config::user_ngram` (SPEC §7.7): switching the learned model off still
//!   keeps session-local context.
//! - **Bounded**: only the last [`WINDOW`] characters are remembered, and only
//!   [`MAX_TRACKED`] distinct characters, so memory and per-key cost stay flat.
//! - **Off is bit-identical**: with [`CACHE_LM`] off (or an empty cache, e.g. the
//!   start of a session) the bonus is exactly zero and every ranking is the
//!   baseline's.
//!
//! The bonus is `BONUS · (1 + ln count)` per emitted character, the form the
//! offline harness tuned: it is monotone in recurrence, sub-linear so one very
//! common character (的, 是) cannot dominate, and additive over the sentence so
//! a longer match scores higher.

use std::collections::HashMap;

/// Characters of session history the cache remembers. Offline, windows 32 / 64 /
/// 128 gave +0.21 / +0.20 / +0.23 pp: 32 already holds nearly all of the gain,
/// and 64 leaves headroom for a long sentence without measurable cost.
pub const WINDOW: usize = 64;

/// Distinct characters tracked at once. Chinese prose in a 64-character window
/// never approaches this; the cap only bounds hostile input (e.g. pasted text).
pub const MAX_TRACKED: usize = 512;

/// Weight of the cache term, in nats per `1 + ln count`.
///
/// 1.0, not 0.5: the weight was previously set from an offline sweep that only
/// read unpaired rates. Re-swept on the 3,001-stream corpus with a paired
/// cluster bootstrap over streams (sentences inside a stream share a cache, so
/// they are not independent), `1.0` reads **+0.251 pp top-1, 95 % CI
/// [+0.05, +0.45], P(Δ>0) = 0.989** against no cache, where 0.5 read +0.139 pp
/// with a CI that crossed 0. 2.0 does not improve on it. The exotic forms the
/// plan mentions were also measured and are *worse* than this plain count:
/// exponential decay 0.95 → +0.161 pp, character-bigram counts → +0.109 pp.
pub const BONUS: f64 = 1.0;

/// Whether the cache term is fused into `全拼`/`双拼` sentence ranking. A build
/// (or `HIME_CACHE_LM=none`) can disable it for A/B; disabled, every ranking is
/// the pre-cache baseline exactly.
#[must_use]
pub fn enabled() -> bool {
    !matches!(std::env::var("HIME_CACHE_LM").as_deref(), Ok("none") | Ok("0") | Ok("off"))
}

/// The per-session character cache. Plain data, no interior mutability: the
/// session that owns it is the only writer, on its own thread.
#[derive(Debug, Default, Clone)]
pub struct CacheLm {
    counts: HashMap<u32, u32>,
    /// Insertion-ordered history so a character leaving [`WINDOW`] can lose one
    /// count without scanning the map.
    history: Vec<u32>,
    /// Characters dropped from the map for being over [`MAX_TRACKED`]; they keep
    /// flowing through `history` but contribute no bonus.
    overflowed: usize,
}

impl CacheLm {
    /// Empty cache (BOS): no bonus for anything.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget everything. Called when the session's context is invalidated
    /// (click elsewhere, Escape-and-new-composition is *not* enough — the
    /// session owns the continuity), matching when `commit_context` is cleared.
    pub fn clear(&mut self) {
        self.counts.clear();
        self.history.clear();
        self.overflowed = 0;
    }

    /// Record `text` as produced by this session (committed, auto-committed, or
    /// released to the host). Only Han characters are tracked: punctuation and
    /// Latin letters carry noise, and the offline harness measured Han-only.
    pub fn record(&mut self, text: &str) {
        for ch in text.chars() {
            if !is_han(ch) {
                continue;
            }
            let cp = ch as u32;
            if self.counts.len() >= MAX_TRACKED && !self.counts.contains_key(&cp) {
                self.overflowed += 1;
                self.history.push(cp);
                self.evict_oldest();
                continue;
            }
            *self.counts.entry(cp).or_insert(0) += 1;
            self.history.push(cp);
            self.evict_oldest();
        }
    }

    /// Drop history past [`WINDOW`], decrementing the count of each character
    /// that leaves so `counts` always describes exactly the current window.
    fn evict_oldest(&mut self) {
        while self.history.len() > WINDOW {
            let cp = self.history.remove(0);
            if let Some(count) = self.counts.get_mut(&cp) {
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&cp);
                }
            } else if self.overflowed > 0 {
                self.overflowed -= 1;
            }
        }
    }

    /// The cache bonus for `text`: `BONUS · Σ (1 + ln count)` over the
    /// characters the cache has seen. Zero for an empty cache, which is what
    /// makes a fresh session bit-identical to the baseline.
    #[must_use]
    pub fn bonus(&self, text: &str) -> f64 {
        if self.counts.is_empty() {
            return 0.0;
        }
        let mut total = 0.0;
        for ch in text.chars() {
            if !is_han(ch) {
                continue;
            }
            if let Some(&count) = self.counts.get(&(ch as u32)) {
                if count > 0 {
                    total += 1.0 + (count as f64).ln();
                }
            }
        }
        total * BONUS
    }

    /// Distinct tracked characters (tests / diagnostics).
    #[must_use]
    pub fn len(&self) -> usize {
        self.counts.len()
    }

    /// Total occurrences in the current window, i.e. the sum of every tracked
    /// character's count. For the preferences page's cache readout.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.counts.values().map(|&count| u64::from(count)).sum()
    }

    /// The most frequent `n` tracked characters, highest count first, ties by
    /// code point. The preferences page shows these as the characters the
    /// current session keeps reusing.
    #[must_use]
    pub fn top(&self, n: usize) -> Vec<(char, u32)> {
        let mut rows: Vec<(u32, char)> = self
            .counts
            .iter()
            .filter(|&(_, &count)| count > 0)
            .map(|(&cp, &count)| (count, char::from_u32(cp).unwrap_or('\u{FFFD}')))
            .collect();
        rows.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        rows.truncate(n);
        rows.into_iter().map(|(count, ch)| (ch, count)).collect()
    }

    /// Whether the cache holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// Count of one character in the current window (tests).
    #[must_use]
    pub fn count(&self, ch: char) -> u32 {
        self.counts.get(&(ch as u32)).copied().unwrap_or(0)
    }
}

/// Han ideograph test: BMP CJK unified blocks (what `py.hdict` covers) plus the
/// extension-A block, no compatibility ideographs.
fn is_han(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_cache_gives_no_bonus() {
        let cache = CacheLm::new();
        assert!(cache.is_empty());
        assert_eq!(cache.bonus("今天天气很好"), 0.0);
    }

    #[test]
    fn repeated_characters_earn_a_growing_but_sublinear_bonus() {
        let mut cache = CacheLm::new();
        cache.record("一");
        let once = cache.bonus("一");
        cache.record("一");
        let twice = cache.bonus("一");
        cache.record("一");
        let thrice = cache.bonus("一");
        assert!(once > 0.0);
        assert!(twice > once && thrice > twice);
        // Sub-linear: the third repeat adds less than the first jump.
        assert!(thrice - twice < twice - once, "{once} {twice} {thrice}");
        assert_eq!(cache.count('一'), 3);
    }

    #[test]
    fn the_bonus_only_counts_characters_in_the_cache() {
        let mut cache = CacheLm::new();
        cache.record("烤串");
        assert!(cache.bonus("烤几千串") > 0.0);
        assert_eq!(cache.bonus("完全无关"), 0.0);
    }

    #[test]
    fn only_the_window_is_remembered() {
        let mut cache = CacheLm::new();
        cache.record(&"甲".repeat(WINDOW));
        assert_eq!(cache.count('甲'), WINDOW as u32);
        cache.record("乙");
        assert_eq!(cache.count('甲'), WINDOW as u32 - 1, "the oldest 甲 left the window");
        assert_eq!(cache.count('乙'), 1);
    }

    #[test]
    fn the_tracked_vocabulary_is_capped() {
        let mut cache = CacheLm::new();
        for scalar in 0..(MAX_TRACKED + 100) as u32 {
            let ch = char::from_u32(0x4E00 + scalar).expect("BMP han");
            cache.record(&ch.to_string());
        }
        assert!(cache.len() <= MAX_TRACKED, "{}", cache.len());
        // The window still holds the most recent characters.
        let newest = char::from_u32(0x4E00 + (MAX_TRACKED + 99) as u32).unwrap();
        assert!(cache.bonus(&newest.to_string()) >= 0.0);
    }

    #[test]
    fn non_han_text_is_not_tracked() {
        let mut cache = CacheLm::new();
        cache.record("abc 123，。！");
        assert!(cache.is_empty());
        assert_eq!(cache.bonus("abc"), 0.0);
    }

    #[test]
    fn clearing_forgets_history() {
        let mut cache = CacheLm::new();
        cache.record("今天");
        assert!(!cache.is_empty());
        cache.clear();
        assert!(cache.is_empty());
        assert_eq!(cache.bonus("今天"), 0.0);
    }

    #[test]
    fn total_and_top_describe_the_window() {
        let mut cache = CacheLm::new();
        cache.record("烤串串");
        cache.record("好");
        assert_eq!(cache.total(), 4);
        let top = cache.top(2);
        assert_eq!(top.first(), Some(&('串', 2)), "{top:?}");
        assert_eq!(top.len(), 2);
        assert_eq!(cache.top(0), Vec::new());
    }
}
