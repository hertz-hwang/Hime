//! Key-pair speed equivalents (键对速度当量) and the running average over a
//! stream of typed keys.
//!
//! `data/equivalence.txt` measures from real typing the cost of an ordered key
//! pair, in units of a standard keystroke. The text is embedded, so neither the
//! practice panel nor the whole-sentence evaluation (SPEC §11) needs a data
//! file at runtime.
//!
//! Both callers price a *stream* of consecutive keys and average the pairs the
//! table covers ([`EquivChain`]): practice feeds the keys a run forwarded, the
//! evaluation feeds the keys a scheme encodes a sentence to. A pair whose keys
//! are both covered but which the table does not list is skipped and the chain
//! continues, so the next pair is priced again.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Key-pair speed equivalents (键对速度当量) measured from real typing,
/// `data/equivalence.txt`: one line per ordered key pair, cost in units of a
/// standard keystroke.
const EQUIVALENCE_TEXT: &str = include_str!("../../../data/equivalence.txt");

/// The parsed pair table plus the keys it covers. `crate::practice::canonical_key`
/// folds shifted symbols onto their base key before a key name reaches
/// [`EquivChain`], so rows for shifted variants (the table lists `_` next to
/// `-`) stay unreachable by design.
pub(crate) struct EquivalenceTable {
    pairs: BTreeMap<(char, char), f64>,
    keys: BTreeSet<char>,
}

impl EquivalenceTable {
    fn parse(text: &str) -> Self {
        let mut pairs = BTreeMap::new();
        let mut keys = BTreeSet::new();
        for line in text.lines() {
            let Some((pair, value)) = line.split_once('\t') else {
                continue;
            };
            let mut chars = pair.chars();
            let (Some(first), Some(second), None) = (chars.next(), chars.next(), chars.next())
            else {
                continue;
            };
            let Ok(cost) = value.trim().parse::<f64>() else {
                continue;
            };
            keys.insert(first);
            keys.insert(second);
            pairs.insert((first, second), cost);
        }
        Self { pairs, keys }
    }

    /// The speed equivalent of one canonical key pair, when the table covers
    /// both keys.
    pub(crate) fn pair(&self, previous: char, next: char) -> Option<f64> {
        self.pairs.get(&(previous, next)).copied()
    }

    /// Whether `key` is a key the table prices pairs for.
    fn covers(&self, key: char) -> bool {
        self.keys.contains(&key)
    }
}

/// Parsed once; every later request reads the same table.
pub(crate) fn table() -> &'static EquivalenceTable {
    static TABLE: OnceLock<EquivalenceTable> = OnceLock::new();
    TABLE.get_or_init(|| EquivalenceTable::parse(EQUIVALENCE_TEXT))
}

/// The running average of a key stream's pair equivalents.
#[derive(Debug, Clone, Default)]
pub(crate) struct EquivChain {
    /// Sum of the speed equivalents of the priced pairs.
    sum: f64,
    /// Pairs the sum covers.
    pairs: u64,
    /// Last key the table covers; any other key ends the stretch.
    previous: Option<char>,
}

impl EquivChain {
    /// Extend the chain with one key as the shell names it. A multi-character
    /// name (Backspace, Space) or any key outside the table ends the stretch.
    pub(crate) fn extend_key(&mut self, key: &str) {
        let mut chars = key.chars();
        let current = match (chars.next(), chars.next()) {
            (Some(ch), None) if table().covers(ch) => Some(ch),
            _ => None,
        };
        self.push(current);
    }

    /// Extend the chain with every character of a string — a sentence's
    /// encoding, which is one continuous stretch of keys.
    pub(crate) fn extend_chars(&mut self, text: &str) {
        for ch in text.chars() {
            self.push(table().covers(ch).then_some(ch));
        }
    }

    /// End the current stretch and keep the totals: two sentences are two
    /// streams, so the pair spanning them is never priced.
    pub(crate) fn break_chain(&mut self) {
        self.previous = None;
    }

    /// Drop the totals as well as the chain; a new stream of keys starts here.
    pub(crate) fn clear(&mut self) {
        self.sum = 0.0;
        self.pairs = 0;
        self.previous = None;
    }

    /// 键均速度当量: the mean of the priced pairs, `None` before a second
    /// covered key.
    pub(crate) fn mean(&self) -> Option<f64> {
        (self.pairs > 0).then(|| self.sum / self.pairs as f64)
    }

    fn push(&mut self, current: Option<char>) {
        if let (Some(previous), Some(ch)) = (self.previous, current) {
            if let Some(cost) = table().pair(previous, ch) {
                self.sum += cost;
                self.pairs += 1;
            }
        }
        self.previous = current;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_table_prices_known_pairs() {
        let pairs = table();
        assert_eq!(pairs.pair('a', 'b'), Some(1.8));
        assert_eq!(pairs.pair('a', 'a'), Some(1.3));
        assert_eq!(pairs.pair('1', 'a'), Some(2.2));
        assert_eq!(pairs.pair('`', 'a'), None, "backtick is outside the table");
    }

    #[test]
    fn the_average_covers_every_priced_pair() {
        let mut chain = EquivChain::default();
        chain.extend_chars("ab");
        assert_eq!(chain.mean(), Some(1.8));
        chain.extend_chars("c");
        let expected = (1.8 + table().pair('b', 'c').unwrap()) / 2.0;
        assert_eq!(chain.mean(), Some(expected));
    }

    #[test]
    fn a_key_outside_the_table_ends_the_stretch() {
        let mut chain = EquivChain::default();
        chain.extend_key("a");
        chain.extend_key("Space");
        chain.extend_key("b");
        assert_eq!(chain.mean(), None, "the pair across a space is not priced");
        chain.extend_key("c");
        assert_eq!(chain.mean(), table().pair('b', 'c'));
    }

    #[test]
    fn a_broken_chain_prices_no_pair_across_the_gap() {
        let mut chain = EquivChain::default();
        chain.extend_chars("ab");
        chain.break_chain();
        chain.extend_chars("ba");
        // Both stretches price one pair, so the average is their mean.
        let expected = (1.8 + table().pair('b', 'a').unwrap()) / 2.0;
        assert_eq!(chain.mean(), Some(expected));
    }

    #[test]
    fn clear_drops_the_totals() {
        let mut chain = EquivChain::default();
        chain.extend_chars("ab");
        assert!(chain.mean().is_some());
        chain.clear();
        assert_eq!(chain.mean(), None);
    }
}
