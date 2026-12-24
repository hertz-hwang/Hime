//! The whole-sentence word graph (port of the reference `SentenceLexicon`).
//!
//! A shape-code table (`候选\t编码`, the same layout as a scheme table) is read
//! into `code → ranked edges`. Rank is the row's position under that code
//! (1-based, file order); like the 虎整句 runtime, rank comes from the table
//! alone, with no user-word overlay. The graph also records the set of distinct
//! code lengths, every proper prefix of every code (used to recognise an
//! incomplete tail), and an `optimal_single` flag marking a single-character
//! edge that uses that character's shortest code.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::config::MAX_CODE_LENGTH;

/// One word graph edge: a lexicon entry that consumes `code.len()` keys.
#[derive(Debug, Clone, PartialEq)]
pub struct SentenceEdge {
    /// The text the edge emits (one or more characters).
    pub text: String,
    /// This entry's rank under its code (1-based, file order).
    pub rank: u16,
    /// Whether this is a single character reached by its shortest code.
    pub optimal_single: bool,
    /// Word-level association from the table's optional frequency column (plan
    /// Phase 2 item 2): the pointwise mutual information of the word's
    /// characters, `ln P(w) − Σ ln P(char)`, so a genuinely collocated word
    /// scores above the product of its characters and a chance pairing scores
    /// below. The term is additive over a character chain, so the per-character
    /// mass cancels along a whole sentence and only the extra affinity of a
    /// word survives — the word-level signal the char 3-gram cannot see.
    /// **Zero for every single character** (its own MI is zero by definition),
    /// and zero for a table with no counts, which keeps a plain `候选\t编码`
    /// row — and any char-only table — bit-identical to the old score.
    pub association: f64,
}

/// Word graph for whole-sentence decoding: `code → ranked edges`.
#[derive(Debug, Default)]
pub struct SentenceLexicon {
    codes: HashMap<String, Vec<SentenceEdge>>,
    lengths: Vec<usize>,
    proper_prefixes: HashSet<String>,
    max_code_length: usize,
    entry_count: usize,
    /// `text → complete code`, for the 反查 window (SPEC §8.3): the longest
    /// code a text carries, the smaller string among equals.
    reverse: HashMap<String, String>,
    /// `text → every code listing it`, shortest first. Built once at parse
    /// time so the evaluation's shortest-path search reads an index instead of
    /// scanning the graph per candidate word.
    spellings: HashMap<String, Vec<String>>,
    /// The file the graph was read from, when it came from disk. `None` for
    /// [`SentenceLexicon::parse`]. The preferences page reports whether the
    /// generated `<table>.words` sidecar was the source.
    source: Option<PathBuf>,
    /// Whether [`Self::source`] is the generated sidecar (word edges present)
    /// rather than the authored table. A plain parse is `false`.
    from_sidecar: bool,
}

impl SentenceLexicon {
    /// Read a sentence codes table from disk.
    ///
    /// When a sibling `*.words` sidecar exists beside the table (the same
    /// generated-artifact convention as the 全拼 `.hidx`, and equally
    /// untracked), it is read **instead of** the table: the sidecar is the
    /// complete built graph — the author's rows plus the generated word edges
    /// and their counts (plan Phase 2 item 2). The authored table is kept
    /// unmodified as the record a human edits; with no sidecar the decode is
    /// the shipped baseline bit for bit.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let (source, from_sidecar) = match sidecar_path(path) {
            Some(sidecar) if sidecar.is_file() => (sidecar, true),
            _ => (path.to_path_buf(), false),
        };
        let text = fs::read_to_string(&source)?;
        let mut lexicon = Self::parse(&text);
        lexicon.source = Some(source);
        lexicon.from_sidecar = from_sidecar;
        Ok(lexicon)
    }

    /// Build the graph from table text already in memory.
    #[must_use]
    pub fn parse(content: &str) -> Self {
        let mut codes: HashMap<String, Vec<SentenceEdge>> = HashMap::new();
        let mut length_values: HashSet<usize> = HashSet::new();
        let mut entry_count = 0usize;
        // Shortest code seen per single-character text (the code string itself,
        // not just its length), for optimal_single. Ties keep the first seen.
        let mut optimal_single_code: HashMap<String, String> = HashMap::new();
        // Raw counts, kept beside `codes` until the table total is known.
        let mut counts: HashMap<(String, String), f64> = HashMap::new();

        for line in content.lines() {
            let line = line.trim_end();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // `候选\t编码[\t频次]` — the third column is optional; without it
            // every edge carries a zero word prior.
            let mut cols = line.split('\t');
            let (Some(text), Some(code)) = (cols.next(), cols.next()) else {
                continue;
            };
            let count: f64 = cols
                .next()
                .and_then(|n| n.trim().parse::<f64>().ok())
                .filter(|n| *n > 0.0)
                .unwrap_or(0.0);
            let text = text.trim();
            let code = code.trim();
            if text.is_empty() || !is_simple_code(code) {
                continue;
            }
            let len = code.chars().count();
            if !(1..=MAX_CODE_LENGTH).contains(&len) {
                continue;
            }

            let edges = codes.entry(code.to_string()).or_default();
            if edges.iter().any(|e| e.text == text) {
                continue; // same (code, text): keep the first rank only
            }
            let rank = edges.len() as u16 + 1;
            edges.push(SentenceEdge {
                text: text.to_string(),
                rank,
                optimal_single: false,
                association: 0.0,
            });
            counts.insert((code.to_string(), text.to_string()), count);
            length_values.insert(len);
            entry_count += 1;

            if text.chars().count() == 1 {
                match optimal_single_code.get_mut(text) {
                    // Replace only on a strictly shorter code; ties keep the first.
                    Some(existing) if len < existing.chars().count() => {
                        *existing = code.to_string();
                    }
                    Some(_) => {}
                    None => {
                        optimal_single_code.insert(text.to_string(), code.to_string());
                    }
                }
            }
        }

        let max_code_length = *length_values.iter().max().unwrap_or(&1);

        // Flag single-character edges that sit on the character's shortest code
        // (only multi-key codes can carry the whole-input single reward).
        for (code, edges) in codes.iter_mut() {
            if code.chars().count() < 2 {
                continue;
            }
            for edge in edges.iter_mut() {
                edge.optimal_single = edge.text.chars().count() == 1
                    && optimal_single_code.get(&edge.text).map(String::as_str) == Some(code.as_str());
            }
        }

        // The word-level term: pointwise mutual information over the item's
        // characters, `ln P(w) − Σ ln P(c)`. The additivity over a character
        // chain is what makes it a clean signal: the sum of the MI terms over a
        // sentence's edges cancels all the per-character mass, so only the
        // *extra* affinity of a word over its characters' product survives —
        // exactly the word-level signal the char 3-gram cannot see, with no
        // double-counting of the char frequency it already knows. A single
        // character has MI zero, so a char-only table is untouched. A table with
        // no frequency column has a zero total, so every term stays zero and the
        // decode is bit-identical to the column-less baseline.
        let total: f64 = counts.values().sum();
        let mut char_total: HashMap<char, f64> = HashMap::new();
        if total > 0.0 {
            // One character can be listed under several codes with the same
            // count; the character's mass is the count, not the sum over its
            // spellings, so keep the largest.
            for ((_, text), count) in counts.iter() {
                let mut chars = text.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    if *count > 0.0 {
                        let entry = char_total.entry(ch).or_insert(0.0);
                        *entry = entry.max(*count);
                    }
                }
            }
            for (code, edges) in codes.iter_mut() {
                for edge in edges.iter_mut() {
                    if edge.text.chars().count() < 2 {
                        continue;
                    }
                    let Some(&count) =
                        counts.get(&(code.clone(), edge.text.clone()))
                    else {
                        continue;
                    };
                    if count <= 0.0 {
                        continue;
                    }
                    let mut mi = (count / total).ln();
                    let mut covered = true;
                    for ch in edge.text.chars() {
                        let chars = char_total.get(&ch).copied().unwrap_or(0.0);
                        if chars <= 0.0 {
                            covered = false;
                            break;
                        }
                        mi -= (chars / total).ln();
                    }
                    // A character the table never counts leaves the term at zero
                    // rather than inventing a share out of nothing.
                    edge.association = if covered { mi } else { 0.0 };
                }
            }
        }

        // Proper prefixes of every code (a partial key the table could extend).
        let mut proper_prefixes: HashSet<String> = HashSet::new();
        for code in codes.keys() {
            let chars: Vec<char> = code.chars().collect();
            if chars.len() < 2 {
                continue;
            }
            let mut prefix = String::new();
            for ch in &chars[..chars.len() - 1] {
                prefix.push(*ch);
                proper_prefixes.insert(prefix.clone());
            }
        }

        let mut lengths: Vec<usize> = length_values.into_iter().collect();
        lengths.sort_unstable();

        // Reverse index for 反查: the same rule as a word table — the longest
        // code is the complete one, ties take the smaller string.
        let mut reverse: HashMap<String, String> = HashMap::new();
        // Every spelling of every text, for the evaluation's shortest path.
        let mut spellings: HashMap<String, Vec<String>> = HashMap::new();
        for (code, edges) in &codes {
            for edge in edges {
                spellings
                    .entry(edge.text.clone())
                    .or_default()
                    .push(code.clone());
                match reverse.get(&edge.text) {
                    Some(existing) if (code.len(), existing) > (existing.len(), code) => {
                        reverse.insert(edge.text.clone(), code.clone());
                    }
                    Some(_) => {}
                    None => {
                        reverse.insert(edge.text.clone(), code.clone());
                    }
                }
            }
        }
        for codes in spellings.values_mut() {
            codes.sort_by(|left, right| {
                (left.chars().count(), left.as_str()).cmp(&(right.chars().count(), right.as_str()))
            });
            codes.dedup();
        }

        SentenceLexicon {
            codes,
            lengths,
            proper_prefixes,
            max_code_length,
            entry_count,
            reverse,
            spellings,
            source: None,
            from_sidecar: false,
        }
    }

    /// The complete code a text carries in this table (SPEC §8.3), or `None`
    /// when the table has no such entry.
    #[must_use]
    pub fn code_for(&self, text: &str) -> Option<&str> {
        self.reverse.get(text).map(String::as_str)
    }

    /// Every code this graph lists `text` under, shortest first. A sentence
    /// table spells a character with its complete code and also lists the
    /// shorter prefixes it can be typed with (SPEC §7.2), so a caller that
    /// wants the fewest keys — the evaluation's shortest path — reads this.
    #[must_use]
    pub fn codes_for(&self, text: &str) -> &[String] {
        self.spellings.get(text).map_or(&[], Vec::as_slice)
    }

    /// The first candidate a code lists, i.e. the word that commits on a bare
    /// space. `None` when the code is absent.
    #[must_use]
    pub fn first_candidate(&self, code: &str) -> Option<&str> {
        self.codes
            .get(code)?
            .iter()
            .min_by_key(|edge| edge.rank)
            .map(|edge| edge.text.as_str())
    }

    /// Every code listing `text`, shortest first. The evaluation's encoder
    /// filters this list down to the codes where `text` comes first.
    #[must_use]
    pub fn spellings_for(&self, text: &str) -> &[String] {
        self.spellings.get(text).map_or(&[], Vec::as_slice)
    }

    /// Edges for an exact code, ranked ascending, or `None` if the code is absent.
    #[must_use]
    pub fn edges(&self, code: &str) -> Option<&[SentenceEdge]> {
        self.codes.get(code).map(Vec::as_slice)
    }

    /// Single-character texts matching `prefix` (exact matches first by rank,
    /// then longer codes starting with `prefix` by `(code.len(), rank)`).
    #[must_use]
    pub fn prefix_single_chars(&self, prefix: &str, limit: usize) -> Vec<String> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut exact: Vec<(u16, &str)> = Vec::new();
        let mut longer: Vec<(usize, u16, &str)> = Vec::new();
        for (code, edges) in &self.codes {
            if code == prefix {
                for edge in edges {
                    if edge.text.chars().count() == 1 {
                        exact.push((edge.rank, edge.text.as_str()));
                    }
                }
            } else if code.starts_with(prefix) {
                for edge in edges {
                    if edge.text.chars().count() == 1 {
                        longer.push((code.len(), edge.rank, edge.text.as_str()));
                    }
                }
            }
        }
        exact.sort_by_key(|&(rank, _)| rank);
        longer.sort_by_key(|&(len, rank, _)| (len, rank));

        let mut out = Vec::with_capacity(limit);
        let mut seen: HashSet<&str> = HashSet::new();
        for (_, text) in exact {
            if seen.insert(text) {
                out.push(text.to_owned());
                if out.len() >= limit {
                    return out;
                }
            }
        }
        for (_, _, text) in longer {
            if seen.insert(text) {
                out.push(text.to_owned());
                if out.len() >= limit {
                    return out;
                }
            }
        }
        out
    }

    /// Whether `code` is a proper prefix of some table code (could extend).
    #[must_use]
    pub fn is_proper_prefix(&self, code: &str) -> bool {
        self.proper_prefixes.contains(code)
    }

    /// The distinct code lengths present, ascending.
    #[must_use]
    pub fn lengths(&self) -> &[usize] {
        &self.lengths
    }

    /// The longest code length in the table.
    #[must_use]
    pub fn max_code_length(&self) -> usize {
        self.max_code_length
    }

    /// Every distinct text the graph lists, once each.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.spellings.keys().map(String::as_str)
    }

    /// Whether [`Self::source`] is the generated sidecar (word edges present)
    /// rather than the authored table. A plain parse is `false`.
    pub fn from_sidecar(&self) -> bool {
        self.from_sidecar
    }

    /// The file the graph was read from, when it came from disk.
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    /// How many entries are multi-character word edges (word edges carry a
    /// nonzero association only when the table has counts, so this counts by
    /// text length, the property `build-words` writes). For the preferences
    /// page's word-edge readout.
    #[must_use]
    pub fn word_edge_count(&self) -> usize {
        self.codes
            .values()
            .flat_map(|edges| edges.iter())
            .filter(|edge| edge.text.chars().count() >= 2)
            .count()
    }

    /// Whether any edge carries a word-level association term (a table with a
    /// frequency column or a built sidecar).
    #[must_use]
    pub fn has_association(&self) -> bool {
        self.codes
            .values()
            .flat_map(|edges| edges.iter())
            .any(|edge| edge.association != 0.0)
    }

    /// Number of edges loaded.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entry_count
    }

    /// Whether the graph has any edges.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }
}

/// A complete built table: the source rows (counts added where the table has
/// them) plus one edge per common multi-character word, coded as the word's
/// characters' own codes strung together. Written by `hime-cli build-words`
/// and read by [`SentenceLexicon::load`] in place of the authored table.
#[derive(Debug)]
pub struct WordEdges {
    /// The full table text, one row per line: text, code, and the optional
    /// count as a third tab-separated column.
    pub text: String,
    /// Rows written, for the build log.
    pub rows: usize,
}

impl WordEdges {
    /// Write the built table to a file.
    pub fn write(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        fs::write(path, &self.text)
    }
}

/// Extend a sentence table with word edges (plan Phase 2 item 2).
///
/// `words` maps each common multi-character word to its count; a word whose
/// every character the table can spell with a multi-key code becomes one edge
/// under the concatenation of those codes, so the user's key stream is
/// unchanged and the word edge competes with the character edges over the same
/// keys. `chars` supplies the single-character counts (the same corpus as the
/// words, or the PMI mixes two totals). A table's own third column is kept when
/// the maps do not override it.
///
/// # Errors
/// When the table file cannot be read.
pub fn write_word_edges(
    lexicon: &SentenceLexicon,
    table_path: impl AsRef<Path>,
    words: Option<HashMap<String, u64>>,
    chars: Option<HashMap<String, u64>>,
) -> std::io::Result<WordEdges> {
    let source = fs::read_to_string(table_path.as_ref())?;
    let chars = chars.unwrap_or_default();
    // The shortest multi-key code per character, which is what a user types.
    let mut spelling: HashMap<char, String> = HashMap::new();
    for text in lexicon.texts() {
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else { continue };
        let Some(code) = lexicon
            .codes_for(text)
            .iter()
            .filter(|code| code.chars().count() >= 2)
            .min_by_key(|code| (code.chars().count(), code.as_str()))
        else {
            continue;
        };
        match spelling.get(&ch) {
            Some(existing) if (existing.chars().count(), existing) <= (code.chars().count(), code) => {}
            _ => {
                spelling.insert(ch, code.clone());
            }
        }
    }
    // `text → code` for the table's own rows, so a word already listed is
    // written once.
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut lines: Vec<String> = Vec::new();
    // The parser's PMI input over the source rows: the total of every count and
    // the per-character mass (the largest count a character appears with, the
    // same rule `parse` uses).
    let mut source_total = 0.0f64;
    let mut char_total: HashMap<char, f64> = HashMap::new();
    for line in source.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut cols = line.split('\t');
        let (Some(text), Some(code)) = (cols.next(), cols.next()) else { continue };
        let text = text.trim();
        let code = code.trim();
        // A row the parser would ignore anyway (a selector code, a stray
        // glyph) is not written back.
        if text.is_empty() || !is_simple_code(code) {
            continue;
        }
        let count = cols
            .next()
            .and_then(|n| n.trim().parse::<u64>().ok())
            .or_else(|| {
                let mut chars_of_text = text.chars();
                let (Some(ch), None) = (chars_of_text.next(), chars_of_text.next()) else {
                    return None;
                };
                chars.get(&ch.to_string()).copied()
            });
        if !seen.insert((text.to_string(), code.to_string())) {
            continue;
        }
        if let Some(count) = count {
            source_total += count as f64;
            let mut chars_of_text = text.chars();
            if let (Some(ch), None) = (chars_of_text.next(), chars_of_text.next()) {
                let entry = char_total.entry(ch).or_insert(0.0);
                *entry = entry.max(count as f64);
            }
            lines.push(format!("{text}\t{code}\t{count}"));
        } else {
            lines.push(format!("{text}\t{code}"));
        }
    }
    // Sorted, so the built table is the same file every run (`HashMap` order
    // is not), and a code shared by two words ranks them by text.
    let mut word_rows: Vec<(String, String, u64)> = words
        .unwrap_or_default()
        .into_iter()
        .filter(|(word, _)| word.chars().count() >= 2)
        .filter_map(|(word, count)| {
            let mut code = String::new();
            for ch in word.chars() {
                code.push_str(spelling.get(&ch)?);
            }
            (2..=MAX_CODE_LENGTH)
                .contains(&code.chars().count())
                .then_some((code, word, count))
        })
        .filter(|(code, word, _)| seen.insert((word.clone(), code.clone())))
        .collect();
    // Keep only words the corpus backs as a *unit*: a non-positive character
    // PMI says the pair occurs no more often than its characters' independent
    // product, i.e. the count argues against this being a word. Such an edge
    // still adds search cost at every key, and dropping them measured
    // accuracy-neutral (full 5 万: 99.2658 → 99.2598 %, fixed 7 / broke 10,
    // χ² 0.53) while returning the per-key p99 to the 2 ms gate.
    //
    // The parser recomputes the PMI over the table it actually reads, so the
    // total shrinks with every row dropped: iterate to a fixed point or a
    // kept row could be negative in the file that ships.
    let word_total: f64 = word_rows.iter().map(|(_, _, count)| *count as f64).sum();
    if source_total + word_total > 0.0 && !char_total.is_empty() {
        let mut total = source_total + word_total;
        loop {
            let before = word_rows.len();
            let mut dropped = 0.0;
            word_rows.retain(|(_, word, count)| {
                let keep = character_pmi(*count as f64, word, total, &char_total)
                    .is_some_and(|mi| mi > 0.0);
                if !keep {
                    dropped += *count as f64;
                }
                keep
            });
            if word_rows.len() == before {
                break;
            }
            total -= dropped;
        }
    }
    word_rows.sort();
    for (code, word, count) in word_rows {
        lines.push(format!("{word}\t{code}\t{count}"));
    }
    let rows = lines.len();
    Ok(WordEdges { text: lines.join("\n") + "\n", rows })
}

/// The generated word-edge sidecar for a sentence table: the table's own path
/// with the extension replaced by `.words` (`liuli_table.txt` →
/// `liuli_table.words`).
fn sidecar_path(table: &Path) -> Option<std::path::PathBuf> {
    let mut path = table.to_path_buf();
    path.set_extension("words");
    Some(path)
}

/// A code of ASCII letters only (the sentence graph ignores digit/punct codes;
/// the decoder handles selection digits separately).
fn is_simple_code(code: &str) -> bool {
    !code.is_empty() && code.bytes().all(|b| b.is_ascii_alphabetic())
}

/// `ln P(word) − Σ ln P(character)`: the same term `parse` stores on a word
/// edge, computed before the built table is written so pruning and scoring
/// agree. `None` when a character has no mass, which parse also treats as zero.
fn character_pmi(
    count: f64,
    word: &str,
    total: f64,
    char_total: &HashMap<char, f64>,
) -> Option<f64> {
    let mut mi = (count / total).ln();
    for ch in word.chars() {
        let chars = char_total.get(&ch).copied().unwrap_or(0.0);
        if chars <= 0.0 {
            return None;
        }
        mi -= (chars / total).ln();
    }
    Some(mi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(edges: &[SentenceEdge]) -> Vec<&str> {
        edges.iter().map(|e| e.text.as_str()).collect()
    }

    /// Ranks follow file order; the same (code, text) listed twice is kept once.
    #[test]
    fn ranks_follow_file_order_and_drop_repeats() {
        let lex = SentenceLexicon::parse("的\td\n是\td\n的\td\n了\td\n");
        assert_eq!(texts(lex.edges("d").unwrap()), vec!["的", "是", "了"]);
        let ranks: Vec<u16> = lex.edges("d").unwrap().iter().map(|e| e.rank).collect();
        assert_eq!(ranks, vec![1, 2, 3]);
    }

    /// A single character reached by its shortest code is flagged optimal; a
    /// longer code for the same character is not. The single-key code never
    /// carries the flag (the reward is for whole multi-key inputs).
    #[test]
    fn optimal_single_marks_shortest_multi_key_code() {
        // 一 also has the 1-key code `f`; the 2-key `fd` is not its shortest, so
        // it is not optimal. 好 has codes hd (2) and hgd (3): hd is shortest.
        let lex = SentenceLexicon::parse("一\tf\n一\tfd\n好\thd\n好\thgd\n女\tv\n");
        let fd = lex.edges("fd").unwrap();
        assert!(!fd[0].optimal_single, "fd is longer than the shortest code f");
        assert!(lex.edges("hd").unwrap()[0].optimal_single);
        assert!(!lex.edges("hgd").unwrap()[0].optimal_single);
    }

    /// 反查 asks for the complete code: the longest a text carries, and the
    /// smaller string when two equally long codes exist.
    #[test]
    fn code_for_reports_the_longest_code() {
        let lex = SentenceLexicon::parse("你\tfl\n你\tflll\n好\tolgu\n好\tol\n");
        assert_eq!(lex.code_for("你"), Some("flll"));
        assert_eq!(lex.code_for("好"), Some("olgu"));
        assert_eq!(lex.code_for("无"), None);

        let tie = SentenceLexicon::parse("在\tbcd\n在\tacd\n");
        assert_eq!(tie.code_for("在"), Some("acd"));
    }

    /// Two equally-short multi-key codes for one character: only the first seen
    /// is optimal (matching the reference, which stores the shortest code string itself).
    #[test]
    fn optimal_single_ties_keep_the_first_code() {
        let lex = SentenceLexicon::parse("好\thd\n好\thx\n");
        assert!(lex.edges("hd").unwrap()[0].optimal_single);
        assert!(!lex.edges("hx").unwrap()[0].optimal_single);
    }

    /// The optional third column is a count and the term is the character PMI:
    /// a word scores `ln P(word) − Σ ln P(char)`, a single character is exactly
    /// zero, and a table without the column is exactly zero on every edge.
    #[test]
    fn a_frequency_column_becomes_a_character_pmi_and_a_char_stays_zero() {
        // Counts sum to 900: 好 300, 人 200, 坏 200, 好人 200.
        let weighted = SentenceLexicon::parse(
            "好\thd\t300\n人\trd\t200\n坏\thx\t200\n好人\thdrd\t200\n",
        );
        let word = weighted.edges("hdrd").unwrap()[0].association;
        let total = 900f64;
        let expected = (200f64 / total).ln() - (300f64 / total).ln() - (200f64 / total).ln();
        assert!((word - expected).abs() < 1e-12, "{word} vs {expected}");

        // A single character's own MI is zero by definition.
        for code in ["hd", "rd", "hx"] {
            assert_eq!(weighted.edges(code).unwrap()[0].association, 0.0);
        }

        let plain = SentenceLexicon::parse("好\thd\n人\trd\n好人\thdrd\n");
        assert!(plain
            .edges("hdrd")
            .unwrap()
            .iter()
            .all(|e| e.association == 0.0));
    }

    /// The whole input is one edge (整段单边) for a code that exists.
    #[test]
    fn lengths_and_proper_prefixes() {
        let lex = SentenceLexicon::parse("的\td\n时候\tdh\n时候长\tdhx\n");
        assert_eq!(lex.lengths(), &[1, 2, 3]);
        assert_eq!(lex.max_code_length(), 3);
        assert!(lex.is_proper_prefix("d"));
        assert!(lex.is_proper_prefix("dh"));
        assert!(!lex.is_proper_prefix("dhx"), "a full code is not its own prefix");
        assert_eq!(lex.entry_count(), 3);
    }

    #[test]
    fn comments_and_malformed_rows_are_skipped() {
        let lex = SentenceLexicon::parse(
            "#name=x\n#\n\n好的\tdx\nbadrow\ndigit123\td2\n",
        );
        // only `好的 dx` is a valid 2-column letters-only code row
        assert_eq!(lex.entry_count(), 1);
        assert!(lex.edges("dx").is_some());
    }

    /// `write_word_edges` adds one edge per word whose characters are all
    /// spellable, coded as their codes strung together, and carries the
    /// counts into the third column.
    #[test]
    fn word_edges_are_the_concatenation_of_the_character_codes() {
        let source = "你\tni\t100\n好\thao\t200\n你\tni\n";
        let dir = temp_dir("word-edges");
        let table = dir.join("t.txt");
        fs::write(&table, source).expect("table writes");
        let lexicon = SentenceLexicon::load(&table).expect("table loads");

        let mut words = HashMap::new();
        words.insert("你好".to_string(), 500u64);
        words.insert("你我".to_string(), 9u64); // 我 is not in the table
        let built = write_word_edges(&lexicon, &table, Some(words), None).expect("builds");
        let text = built.text;
        assert!(text.contains("你好\tnihao\t500"), "{text}");
        assert!(!text.contains("你我"), "an unspellable word is dropped");
        // The source's own rows survive, and the duplicate 你 row is written
        // once.
        assert_eq!(text.lines().filter(|line| line.starts_with("你\t")).count(), 1, "{text}");

        // Reading it back yields a word edge that scores association.
        let words_path = dir.join("built.txt");
        fs::write(&words_path, &text).expect("built table writes");
        let reread = SentenceLexicon::load(&words_path).expect("built table loads");
        let edge = reread
            .edges("nihao")
            .and_then(|edges| edges.iter().find(|edge| edge.text == "你好"))
            .expect("the word edge is present");
        assert_eq!(edge.rank, 1);
        assert_ne!(edge.association, 0.0, "the count becomes a PMI term");
        let _ = fs::remove_dir_all(dir);
    }

    /// A word whose count does not beat the independent product of its
    /// characters (non-positive character PMI) is not emitted: it would add
    /// search cost at every key while arguing the pair is not a unit.
    #[test]
    fn word_edges_keep_only_positive_character_pmi() {
        let source = "你\tni\t100\n好\thao\t200\n";
        let dir = temp_dir("word-pmi");
        let table = dir.join("t.txt");
        fs::write(&table, source).expect("table writes");
        let lexicon = SentenceLexicon::load(&table).expect("table loads");
        let mut chars = HashMap::new();
        chars.insert("你".to_string(), 100u64);
        chars.insert("好".to_string(), 200u64);

        let mut words = HashMap::new();
        words.insert("你好".to_string(), 500u64); // collocation: kept
        words.insert("好你".to_string(), 1u64); // no more than chance: dropped
        let built = write_word_edges(&lexicon, &table, Some(words), Some(chars)).expect("builds");
        let text = built.text;
        assert!(text.contains("你好\tnihao\t500"), "{text}");
        assert!(!text.contains("好你"), "non-positive PMI is pruned: {text}");
        // The parser totals only the rows it reads, so the prune iterates to a
        // fixed point: every word the file keeps scores positive when parsed.
        let reread = SentenceLexicon::parse(&text);
        for (code, edges) in &reread.codes {
            for edge in edges {
                if edge.text.chars().count() >= 2 {
                    assert!(edge.association > 0.0, "{code} {} {}", edge.association, edge.text);
                }
            }
        }
        let _ = fs::remove_dir_all(dir);
    }

    /// A `<table>.words` sidecar is read in place of the table; without it the
    /// file is the source. This is what lets a built graph ship beside the
    /// authored one without either changing the other.
    #[test]
    fn a_words_sidecar_replaces_the_table_and_its_absence_is_the_table() {
        let dir = temp_dir("sidecar");
        let table = dir.join("liuli_table.txt");
        fs::write(&table, "你\tni\t100\n好\thao\t200\n").expect("table writes");
        let plain = SentenceLexicon::load(&table).expect("table loads");
        assert_eq!(plain.edges("nihao"), None);

        fs::write(dir.join("liuli_table.words"), "你\tni\t100\n好\thao\t200\n你好\tnihao\t500\n")
            .expect("sidecar writes");
        let built = SentenceLexicon::load(&table).expect("sidecar loads");
        assert!(built.edges("nihao").is_some(), "the sidecar is the graph");
        assert!(built.from_sidecar(), "the loaded graph reports its source");
        assert!(!plain.from_sidecar(), "the authored table is not a sidecar");
        assert_eq!(built.word_edge_count(), 1, "only 你好 is a multi-character edge");
        assert!(built.has_association(), "the count column became a PMI term");
        let _ = fs::remove_dir_all(dir);
    }

    /// A scratch folder that does not collide with other tests or runs.
    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("hime-sentence-lex-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch folder created");
        dir
    }
}
