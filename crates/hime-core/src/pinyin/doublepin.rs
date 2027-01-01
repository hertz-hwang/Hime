//! 双拼 spelling maps: the `shuangpin.toml` beside a 双拼 scheme's
//! `metadata.toml`, and the code → full-pinyin conversion that lets a 双拼
//! scheme share the 全拼 lexicon (SPEC §8.5).
//!
//! A 双拼 scheme ships no table of its own: every keystroke pair names one
//! syllable, so converting a typed code to full pinyin and handing that to
//! [`PinyinLexicon`](super::lexicon::PinyinLexicon) reaches the same words,
//! 简拼 material and whole-sentence decodings the 全拼 scheme serves. The
//! conversion needs exactly the three declarations a 双拼 layout is made of,
//! which is what the config file holds:
//!
//! ```toml
//! [initials]   # key -> initial, for the keys an initial replaces
//! v = "zh"
//! [finals]     # key -> finals typed in the second half of a syllable
//! o = ["uo", "o"]
//! [syllables]  # two-key codes for zero-initial syllables
//! ai = "ai"
//! ```
//!
//! Decoding is positional: keys are read in pairs from the start, a complete
//! pair first composes `initial + final` and keeps the spellings that are
//! real syllables (a final key carries its whole list, so `o` after `l`
//! reaches both `lo` and `luo`); a pair no composition explains falls back to
//! `[syllables]`, which is where the zero-initial codes live. A trailing odd
//! key is an unfinished syllable: it converts to its initial and the lexicon
//! answers the prefix. A pair nothing explains ends the reading — the engine
//! then shows no candidates, exactly as a mistyped 全拼 string does.
//!
//! The composed string follows standard 全拼 orthography: `v` stands for `ü`,
//! and after `j q x y` it is spelled `u` (`j` + `v` → `ju`), matching the
//! spellings the table and [`super::syllables`] actually contain.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use super::syllables;
use super::translator::PinyinTranslator;
use crate::config::FuzzyPinyin;
use crate::translator::Translator;
use crate::types::Candidate;

/// Query strings one code may expand to at most. Ambiguous final keys
/// (`o` = `uo`/`o`) multiply the readings; the cap keeps a long code made
/// only of ambiguous pairs bounded while every real typing stays inside it.
const MAX_QUERY_COMBOS: usize = 8;

/// The pinyin initials a `[initials]` value may name. `y` and `w` count as
/// initials by pinyin spelling, as elsewhere in this crate.
const INITIALS: &[&str] = &[
    "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "zh", "ch", "sh", "r",
    "z", "c", "s", "y", "w",
];

/// A `[initials]`/`[finals]` value: one string or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct RawMap {
    #[serde(default)]
    initials: BTreeMap<String, String>,
    #[serde(default)]
    finals: BTreeMap<String, OneOrMany>,
    #[serde(default)]
    syllables: BTreeMap<String, String>,
    #[serde(default)]
    flykeys: BTreeMap<String, String>,
}

/// A parsed 双拼 spelling map: per-key initials, per-key final lists, the
/// zero-initial syllable codes, optional flykeys, and a precomputed reverse map
/// from full pinyin syllable back to canonical 2-key code (SPEC §8.5).
#[derive(Debug, Clone)]
pub struct DoublePinyin {
    /// Key byte (`b'a'..=b'z'`) → initial; `None` for keys that start no
    /// syllable (the vowel keys `a e o`).
    initials: [Option<&'static str>; 26],
    /// Key byte → finals typed in a code's second half, in config order.
    finals: Vec<Vec<String>>,
    /// Two-key code → zero-initial syllable.
    syllables: BTreeMap<[u8; 2], String>,
    /// Optional flykey aliases: typed 2-key code → canonical 2-key code
    /// (e.g. ZRM `qo` → `qx`, `xo` → `xq`, `wk` → `wz`).
    flykeys: BTreeMap<[u8; 2], [u8; 2]>,
    /// Reverse lookup: canonical full pinyin syllable → canonical 2-key code.
    reverse: BTreeMap<String, [u8; 2]>,
}

/// Index of a key byte into the per-key arrays.
fn slot(byte: u8) -> Option<usize> {
    byte.is_ascii_lowercase().then(|| usize::from(byte - b'a'))
}

impl DoublePinyin {
    /// Read one scheme folder's `shuangpin.toml`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let text = std::fs::read_to_string(path.as_ref())
            .map_err(|e| format!("{}: {e}", path.as_ref().display()))?;
        Self::parse(&text)
    }

    /// Parse the TOML spelling map, rejecting anything the converter could
    /// silently misread: a key that is not one letter, an initial outside the
    /// pinyin inventory, a missing initial declaration, a final no syllable
    /// ever contains, a syllable code that is not two keys or names no
    /// syllable.
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawMap = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut initials: [Option<&'static str>; 26] = [None; 26];
        for (key, value) in &raw.initials {
            let index = letter_key("[initials]", key)?;
            let initial = INITIALS
                .iter()
                .copied()
                .find(|ini| *ini == value)
                .ok_or_else(|| format!("[initials] {key}: {value:?} is not a pinyin initial"))?;
            initials[index] = Some(initial);
        }
        let mut finals: Vec<Vec<String>> = vec![Vec::new(); 26];
        for (key, value) in &raw.finals {
            let index = letter_key("[finals]", key)?;
            let list = match value {
                OneOrMany::One(one) => vec![one.clone()],
                OneOrMany::Many(many) => many.clone(),
            };
            for final_ in &list {
                if !is_final(final_) {
                    return Err(format!("[finals] {key}: {final_:?} is no part of any syllable"));
                }
            }
            finals[index] = list;
        }
        let mut syllables_map: BTreeMap<[u8; 2], String> = BTreeMap::new();
        for (code, target) in &raw.syllables {
            let bytes = code.as_bytes();
            if bytes.len() != 2 || bytes.iter().any(|b| !b.is_ascii_lowercase()) {
                return Err(format!("[syllables]: code {code:?} is not two letters"));
            }
            if syllables::syllable_id(target).is_none() {
                return Err(format!("[syllables] {code}: {target:?} is no syllable"));
            }
            syllables_map.insert([bytes[0], bytes[1]], target.clone());
        }
        let mut flykeys_map: BTreeMap<[u8; 2], [u8; 2]> = BTreeMap::new();
        for (alias, target) in &raw.flykeys {
            let ab = alias.as_bytes();
            let tb = target.as_bytes();
            if ab.len() != 2 || ab.iter().any(|b| !b.is_ascii_lowercase()) {
                return Err(format!("[flykeys]: alias {alias:?} is not two letters"));
            }
            if tb.len() != 2 || tb.iter().any(|b| !b.is_ascii_lowercase()) {
                return Err(format!("[flykeys] {alias}: target {target:?} is not two letters"));
            }
            flykeys_map.insert([ab[0], ab[1]], [tb[0], tb[1]]);
        }
        // The table is the layout's complete word: a 双拼 layout that cannot
        // type every initial is a transcription mistake, and naming the
        // missing initial is what a scheme author needs to fix it.
        for initial in INITIALS {
            if !initials.iter().flatten().any(|declared| declared == initial) {
                return Err(format!("[initials]: {initial} is not mapped to any key"));
            }
        }
        let mut map = Self {
            initials,
            finals,
            syllables: syllables_map,
            flykeys: flykeys_map,
            reverse: BTreeMap::new(),
        };
        map.build_reverse();
        Ok(map)
    }

    /// Precompute `syllable -> canonical 2-key code`, preferring standard `u`
    /// spelling over `v` for `j q x y` (`ju` -> `ju`, not `jv`).
    fn build_reverse(&mut self) {
        let mut rev: BTreeMap<String, [u8; 2]> = BTreeMap::new();
        for (&pair, syl) in &self.syllables {
            rev.entry(syl.clone()).or_insert(pair);
        }
        let mut buf = Vec::new();
        for first in b'a'..=b'z' {
            for second in b'a'..=b'z' {
                buf.clear();
                self.pair(first, second, &mut buf);
                for syl in &buf {
                    let is_jqxy_v =
                        matches!(syl.as_str(), "ju" | "qu" | "xu" | "yu") && second == b'v';
                    match rev.get(syl) {
                        None => {
                            rev.insert(syl.clone(), [first, second]);
                        }
                        Some(&existing) if !is_jqxy_v && existing[1] == b'v' => {
                            rev.insert(syl.clone(), [first, second]);
                        }
                        _ => {}
                    }
                }
            }
        }
        self.reverse = rev;
    }

    /// Public initial lookup for a single key byte (`v` → `Some("zh")`).
    #[must_use]
    pub fn initial_of(&self, byte: u8) -> Option<&'static str> {
        self.initial(byte)
    }

    /// Encode a canonical full-pinyin syllable back into this layout's 2-key
    /// Shuangpin code (`"hao"` → `Some(*b"hk")` in ZRM, `Some(*b"hc")` in Flypy).
    #[must_use]
    pub fn encode_syllable(&self, syllable: &str) -> Option<[u8; 2]> {
        self.reverse.get(syllable).copied()
    }

    /// Look up a flykey alias for a 2-key pair (e.g. ZRM `qo` → `qx`).
    #[must_use]
    pub fn flykey_target(&self, first: u8, second: u8) -> Option<[u8; 2]> {
        self.flykeys.get(&[first, second]).copied()
    }

    /// All valid full-pinyin syllables for a 2-key pair, optionally expanding
    /// flykeys and fuzzy pinyin pairs, in priority order without duplicates.
    #[must_use]
    pub fn pair_syllables(
        &self,
        first: u8,
        second: u8,
        flykeys: bool,
        fuzzy: FuzzyPinyin,
    ) -> Vec<String> {
        let mut base = Vec::new();
        self.pair(first, second, &mut base);
        if flykeys {
            if let Some([t1, t2]) = self.flykey_target(first, second) {
                let mut fly = Vec::new();
                self.pair(t1, t2, &mut fly);
                for syl in fly {
                    if !base.contains(&syl) {
                        base.push(syl);
                    }
                }
            }
        }
        if !fuzzy.any() || base.is_empty() {
            return base;
        }
        let mut expanded = base.clone();
        for syl in &base {
            for alt in expand_fuzzy_syllable(syl, fuzzy) {
                if !expanded.contains(&alt) {
                    expanded.push(alt);
                }
            }
        }
        expanded
    }

    /// Best full-pinyin reading for one 2-key pair (with optional flykeys).
    #[must_use]
    pub fn display_pair(&self, first: u8, second: u8, flykeys: bool) -> Option<String> {
        self.pair_syllables(first, second, flykeys, FuzzyPinyin::default())
            .into_iter()
            .next()
    }

    /// All valid full-pinyin syllables typeable with `first` as their lead key
    /// (covering both `[initials] + [finals]` and zero-initial `[syllables]`).
    #[must_use]
    pub fn syllables_starting_with(
        &self,
        first: u8,
        flykeys: bool,
        fuzzy: FuzzyPinyin,
    ) -> Vec<String> {
        if !first.is_ascii_lowercase() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for second in b'a'..=b'z' {
            for syl in self.pair_syllables(first, second, flykeys, fuzzy) {
                if !out.contains(&syl) {
                    out.push(syl);
                }
            }
        }
        out
    }

    /// The initials this map declares for a key, if it starts syllables.
    fn initial(&self, byte: u8) -> Option<&'static str> {
        slot(byte).and_then(|index| self.initials[index])
    }

    /// The finals a key can stand for, in config order.
    fn finals_of(&self, byte: u8) -> &[String] {
        slot(byte).map_or(&[], |index| &self.finals[index])
    }

    /// The syllables one key pair can read as, config order preserved. A key
    /// with no initial falls back to `[syllables]`; a key with one keeps any
    /// `[syllables]` reading too when the composition names no syllable
    /// (real layouts do not overlap, but the fallback costs nothing).
    fn pair(&self, first: u8, second: u8, out: &mut Vec<String>) {
        if let Some(initial) = self.initial(first) {
            for final_ in self.finals_of(second) {
                let spelling = compose(initial, final_);
                // `ue` and `ve` after a `j q x y` initial spell one syllable;
                // the reading stays singular.
                if syllables::syllable_id(&spelling).is_some() && !out.contains(&spelling) {
                    out.push(spelling);
                }
            }
        }
        if out.is_empty() {
            if let Some(syllable) = self.syllables.get(&[first, second]) {
                out.push(syllable.clone());
            }
        }
    }

    /// The per-position readings of `code`: one entry per key pair, plus the
    /// initial of a trailing odd key. `None` when the code is empty, holds a
    /// non-letter, or a pair reads as no syllable.
    #[must_use]
    pub fn readings(&self, code: &str) -> Option<Vec<Vec<String>>> {
        let bytes = code.as_bytes();
        if bytes.is_empty() || !bytes.iter().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let mut positions: Vec<Vec<String>> = Vec::with_capacity(bytes.len() / 2 + 1);
        let mut rest = bytes;
        while rest.len() >= 2 {
            let mut syllables_at = Vec::new();
            self.pair(rest[0], rest[1], &mut syllables_at);
            if syllables_at.is_empty() {
                return None;
            }
            positions.push(syllables_at);
            rest = &rest[2..];
        }
        if let Some(&tail) = rest.first() {
            let initial =
                self.initial(tail).map_or_else(|| String::from(tail as char), String::from);
            positions.push(vec![initial]);
        }
        Some(positions)
    }

    /// The full-pinyin query strings `code` converts to, best reading first.
    /// Ambiguous pairs (a final key holding `["uo", "o"]` after `l`) expand
    /// into separate queries, capped at [`MAX_QUERY_COMBOS`].
    #[must_use]
    pub fn queries(&self, code: &str) -> Vec<String> {
        let Some(positions) = self.readings(code) else { return Vec::new() };
        let mut combos: Vec<String> = vec![String::new()];
        for position in positions {
            let mut next = Vec::with_capacity(combos.len() * position.len());
            for prefix in &combos {
                for syllable in &position {
                    let mut query = prefix.clone();
                    query.push_str(syllable);
                    next.push(query);
                    if next.len() == MAX_QUERY_COMBOS {
                        break;
                    }
                }
                if next.len() == MAX_QUERY_COMBOS {
                    break;
                }
            }
            combos = next;
        }
        combos
    }

    /// The preedit display for `code`: each pair's best reading as one
    /// syllable, space-separated; `None` when the code does not decode and
    /// the caller should show the raw keys.
    #[must_use]
    pub fn display(&self, code: &str) -> Option<String> {
        let positions = self.readings(code)?;
        Some(
            positions
                .iter()
                .map(|position| position[0].as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// 双拼 candidate source: converts the typed code to full-pinyin queries and
/// hands each to a [`PinyinTranslator`], so a 双拼 scheme serves the whole
/// 全拼 chain — table words, 简拼, prefix words, whole-sentence decoding and
/// user-model re-ranking — from the shared lexicon (SPEC §8.5).
#[derive(Debug)]
pub struct DoublePinyinTranslator {
    map: DoublePinyin,
    inner: PinyinTranslator,
}

impl DoublePinyinTranslator {
    pub fn new(map: DoublePinyin, inner: PinyinTranslator) -> Self {
        Self { map, inner }
    }
}

impl Translator for DoublePinyinTranslator {
    fn translate(&self, input: &str, limit: usize) -> Vec<Candidate> {
        self.translate_with_context(input, "", limit)
    }

    fn translate_with_context(
        &self,
        input: &str,
        context: &str,
        limit: usize,
    ) -> Vec<Candidate> {
        let queries = self.map.queries(input);
        if queries.len() == 1 {
            return self.inner.translate_with_context(&queries[0], context, limit);
        }
        // An ambiguous code (a final key holding `uo`/`o`) reads as several
        // full-pinyin strings at once, so the round-robin merge lets each
        // reading's best word appear before any reading's second tier; text
        // repeats across readings belong to the chain's dedup filter.
        let mut lists: Vec<Vec<Candidate>> = queries
            .iter()
            .map(|query| self.inner.translate_with_context(query, context, limit))
            .collect();
        let mut taken: Vec<usize> = vec![0; lists.len()];
        let mut merged: Vec<Candidate> = Vec::new();
        loop {
            let mut took = false;
            for (list, at) in lists.iter_mut().zip(&mut taken) {
                if let Some(candidate) = list.get(*at) {
                    merged.push(candidate.clone());
                    *at += 1;
                    took = true;
                }
            }
            if !took {
                return merged;
            }
        }
    }
}

/// `j` + `ve` is spelled `jue`: after `j q x y` the `ü` written `v` takes the
/// table's `u` spelling. Everywhere else (`lv`, `lve`, `nv`, `nve`) the `v`
/// spelling is already what the table and [`syllables::ALL`] contain.
fn compose(initial: &str, final_: &str) -> String {
    if matches!(initial, "j" | "q" | "x" | "y") && final_.starts_with('v') {
        let mut out = String::with_capacity(initial.len() + final_.len());
        out.push_str(initial);
        out.push('u');
        out.push_str(&final_[1..]);
        out
    } else {
        format!("{initial}{final_}")
    }
}

/// A `[initials]`/`[finals]` table key must be exactly one ASCII letter.
fn letter_key(section: &str, key: &str) -> Result<usize, String> {
    let bytes = key.as_bytes();
    if bytes.len() != 1 || !bytes[0].is_ascii_lowercase() {
        return Err(format!("{section}: key {key:?} is not one letter a-z"));
    }
    Ok(slot(bytes[0]).expect("checked lowercase"))
}

/// Expand one canonical pinyin syllable according to enabled fuzzy pairs.
/// Returns only valid syllables present in [`syllables::ALL`].
pub fn expand_fuzzy_syllable(syllable: &str, fuzzy: FuzzyPinyin) -> Vec<String> {
    if !fuzzy.any() {
        return Vec::new();
    }
    let (ini, fin) = split_initial_final(syllable);
    let mut inis: Vec<&str> = vec![ini];
    let mut push_ini = |alt: &'static str| {
        if !inis.contains(&alt) {
            inis.push(alt);
        }
    };
    if fuzzy.z_zh {
        if ini == "z" { push_ini("zh"); } else if ini == "zh" { push_ini("z"); }
    }
    if fuzzy.c_ch {
        if ini == "c" { push_ini("ch"); } else if ini == "ch" { push_ini("c"); }
    }
    if fuzzy.s_sh {
        if ini == "s" { push_ini("sh"); } else if ini == "sh" { push_ini("s"); }
    }
    if fuzzy.n_l {
        if ini == "n" { push_ini("l"); } else if ini == "l" { push_ini("n"); }
    }
    if fuzzy.h_f {
        if ini == "h" { push_ini("f"); } else if ini == "f" { push_ini("h"); }
    }

    let mut fins: Vec<&str> = vec![fin];
    let mut push_fin = |alt: &'static str| {
        if !fins.contains(&alt) {
            fins.push(alt);
        }
    };
    if fuzzy.in_ing {
        if fin == "in" { push_fin("ing"); } else if fin == "ing" { push_fin("in"); }
    }
    if fuzzy.en_eng {
        if fin == "en" { push_fin("eng"); } else if fin == "eng" { push_fin("en"); }
    }
    if fuzzy.an_ang {
        if fin == "an" { push_fin("ang"); }
        else if fin == "ang" { push_fin("an"); }
        else if fin == "ian" { push_fin("iang"); }
        else if fin == "iang" { push_fin("ian"); }
        else if fin == "uan" { push_fin("uang"); }
        else if fin == "uang" { push_fin("uan"); }
    }

    let mut out = Vec::new();
    for &i in &inis {
        for &f in &fins {
            let cand = format!("{i}{f}");
            if cand != syllable
                && syllables::syllable_id(&cand).is_some()
                && !out.contains(&cand)
            {
                out.push(cand);
            }
        }
    }
    out
}

fn split_initial_final(syllable: &str) -> (&str, &str) {
    if let Some(rest) = syllable.strip_prefix("zh") {
        ("zh", rest)
    } else if let Some(rest) = syllable.strip_prefix("ch") {
        ("ch", rest)
    } else if let Some(rest) = syllable.strip_prefix("sh") {
        ("sh", rest)
    } else if let Some(first) = syllable.as_bytes().first() {
        if matches!(
            first,
            b'b' | b'p'
                | b'm'
                | b'f'
                | b'd'
                | b't'
                | b'n'
                | b'l'
                | b'g'
                | b'k'
                | b'h'
                | b'j'
                | b'q'
                | b'x'
                | b'r'
                | b'z'
                | b'c'
                | b's'
                | b'y'
                | b'w'
        ) {
            (&syllable[..1], &syllable[1..])
        } else {
            ("", syllable)
        }
    } else {
        ("", "")
    }
}

/// Whether `candidate` occurs as the syllable-final part of some syllable
/// (`ian`, `uang`, `v`, `ve`, …), which rejects typos the way the syllable
/// table does without a second hand-written list. The table is ASCII, so
/// byte slicing is safe.
fn is_final(candidate: &str) -> bool {
    !candidate.is_empty()
        && candidate.len() <= syllables::MAX_SYLLABLE_LEN
        && candidate.as_bytes().iter().all(|b| b.is_ascii_lowercase())
        && syllables::ALL
            .iter()
            .any(|syl| (1..syl.len()).any(|cut| &syl[cut..] == candidate))
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The complete `[initials]` section every test map needs: `parse`
    /// rejects a layout that cannot type some pinyin initial.
    const INITIALS_TABLE: &str = "\
[initials]
b = \"b\"
c = \"c\"
d = \"d\"
f = \"f\"
g = \"g\"
h = \"h\"
i = \"ch\"
j = \"j\"
k = \"k\"
l = \"l\"
m = \"m\"
n = \"n\"
p = \"p\"
q = \"q\"
r = \"r\"
s = \"s\"
t = \"t\"
u = \"sh\"
v = \"zh\"
w = \"w\"
x = \"x\"
y = \"y\"
z = \"z\"
";

    /// A full map from a `[finals]` and a `[syllables]` body.
    fn parse_with(finals: &str, syllables: &str) -> DoublePinyin {
        let mut text = String::from(INITIALS_TABLE);
        text.push_str("[finals]\n");
        text.push_str(finals);
        if !syllables.is_empty() {
            text.push_str("\n[syllables]\n");
            text.push_str(syllables);
        }
        DoublePinyin::parse(&text).expect("test map parses")
    }

    /// The map from the module note, small enough to decode by hand.
    fn mini() -> DoublePinyin {
        parse_with(
            "j = [\"an\"]\no = [\"uo\", \"o\"]\nt = [\"ue\", \"ve\"]\nv = [\"ui\", \"v\"]\nu = [\"u\"]\n",
            "aa = \"a\"\nai = \"ai\"\n",
        )
    }

    #[test]
    fn composes_initial_and_final() {
        let map = mini();
        assert_eq!(map.queries("vj"), vec!["zhan"]);
        assert_eq!(map.readings("vj").unwrap()[0], vec!["zhan"]);
    }

    /// A final key holding two finals yields one query per reading that is a
    /// real syllable, config order first: `lo` and `luo`, never `*lui`.
    #[test]
    fn ambiguous_final_keys_expand_to_every_valid_syllable() {
        let map = mini();
        assert_eq!(map.queries("lo"), vec!["luo", "lo"]);
        assert_eq!(map.queries("lv"), vec!["lv"]);
    }

    /// After `j q x y` the `v` spelling takes its `u` spelling — both the
    /// `ue` and `ve` finals spell one syllable — while `l` and `n` keep both
    /// spellings the table contains.
    #[test]
    fn u_spelling_follows_pinyin_orthography() {
        let map = mini();
        assert_eq!(map.queries("jv"), vec!["ju"]);
        assert_eq!(map.queries("jt"), vec!["jue"], "ue and ve spell one reading");
        assert_eq!(map.queries("nt"), vec!["nue", "nve"]);
    }

    #[test]
    fn zero_initial_pairs_read_the_syllables_table() {
        let map = mini();
        assert_eq!(map.queries("aa"), vec!["a"]);
        assert_eq!(map.queries("ai"), vec!["ai"]);
        assert!(map.queries("aj").is_empty(), "no composition and no table entry");
    }

    /// A trailing odd key is an unfinished syllable: its initial goes to the
    /// lexicon as a prefix, remapped through `[initials]` like any position.
    #[test]
    fn trailing_key_is_a_pending_initial() {
        let map = mini();
        assert_eq!(map.queries("v"), vec!["zh"]);
        assert_eq!(map.queries("vjv"), vec!["zhanzh"]);
    }

    #[test]
    fn undecodable_codes_offer_nothing() {
        let map = mini();
        assert!(map.queries("").is_empty());
        assert!(map.queries("ax").is_empty(), "no reading explains the pair");
        assert!(map.readings("v9").is_none(), "a non-letter is rejected");
    }

    #[test]
    fn display_shows_one_syllable_per_pair() {
        let map = mini();
        assert_eq!(map.display("vo"), Some("zhuo".into()));
        assert_eq!(map.display("vjv"), Some("zhan zh".into()));
        assert_eq!(map.display("ax"), None);
    }

    /// The query cap bounds a code built only of ambiguous pairs: `bo` reads
    /// `ban` or `ben`, so three pairs expand to all eight combinations and a
    /// fourth pair stops at the cap instead of doubling again.
    #[test]
    fn query_expansion_is_capped() {
        let map = parse_with("o = [\"an\", \"en\"]\n", "");
        assert_eq!(map.queries("bobobo").len(), 8);
        assert_eq!(map.queries("bobobobo").len(), MAX_QUERY_COMBOS);
    }

    #[test]
    fn rejects_broken_maps() {
        assert!(DoublePinyin::parse("[initials]\nab = \"zh\"\n").is_err(), "two-letter key");
        assert!(DoublePinyin::parse("[initials]\nv = \"jzh\"\n").is_err(), "not an initial");
        assert!(DoublePinyin::parse("[finals]\nw = [\"qn\"]\n").is_err(), "not a final");
        assert!(
            DoublePinyin::parse("[syllables]\naaa = \"a\"\n").is_err(),
            "code must be two letters"
        );
        assert!(
            DoublePinyin::parse("[syllables]\nqa = \"qaa\"\n").is_err(),
            "target must be a syllable"
        );
    }

    /// A final may be written as one string instead of a one-item list.
    #[test]
    fn accepts_a_final_written_as_one_string() {
        let map = parse_with("w = \"an\"\n", "");
        assert_eq!(map.queries("bw"), vec!["ban"]);
    }

    /// Every pinyin initial must be typeable; naming the missing one is the
    /// point of the completeness check.
    #[test]
    fn rejects_incomplete_initial_tables() {
        let error = DoublePinyin::parse(
            "[initials]\nv = \"zh\"\ni = \"ch\"\nu = \"sh\"\n[finals]\nj = [\"an\"]\n",
        )
        .expect_err("three initials are not a layout");
        assert!(error.contains("b is not mapped to any key"), "{error}");
    }

    /// A section-named error is what a scheme author sees in the log.
    #[test]
    fn error_names_the_offending_key() {
        let error = DoublePinyin::parse("[initials]\nv = \"jzh\"\n").unwrap_err();
        assert!(error.contains("[initials] v"), "{error}");
    }

    #[test]
    fn flykeys_fuzzy_and_reverse_encoding_work_on_shipped_zrm() {
        let map = DoublePinyin::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/schemes/zrmpy/shuangpin.toml"
        ))
        .expect("zrmpy loads");
        assert_eq!(map.encode_syllable("hao"), Some(*b"hk"));
        assert_eq!(map.encode_syllable("ju"), Some(*b"ju"));
        assert_eq!(map.encode_syllable("lv"), Some(*b"lv"));
        assert_eq!(map.encode_syllable("ang"), Some(*b"ah"));

        // Flykeys: qo -> qie (from qx), xo -> xiu (from xq), wk -> wei (from wz).
        assert!(map.pair_syllables(b'q', b'o', false, FuzzyPinyin::default()).is_empty());
        assert_eq!(
            map.pair_syllables(b'q', b'o', true, FuzzyPinyin::default()),
            vec!["qie"]
        );
        assert_eq!(
            map.pair_syllables(b'x', b'o', true, FuzzyPinyin::default()),
            vec!["xiu"]
        );
        assert_eq!(
            map.pair_syllables(b'w', b'k', true, FuzzyPinyin::default()),
            vec!["wei"]
        );

        // Fuzzy: z_zh expands za -> zha, in_ing expands ln -> lin/ling.
        let fuzzy = FuzzyPinyin { z_zh: true, in_ing: true, ..FuzzyPinyin::default() };
        assert_eq!(map.pair_syllables(b'z', b'a', false, fuzzy), vec!["za", "zha"]);
        assert_eq!(map.pair_syllables(b'l', b'n', false, fuzzy), vec!["lin", "ling"]);
    }

    #[test]
    fn syllables_starting_with_covers_initials_and_zero_initials() {
        let map = DoublePinyin::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/schemes/zrmpy/shuangpin.toml"
        ))
        .expect("zrmpy loads");

        let d_syls = map.syllables_starting_with(b'd', true, FuzzyPinyin::default());
        for expected in ["de", "dao", "dong"] {
            assert!(d_syls.iter().any(|s| s == expected), "missing {expected} in {d_syls:?}");
        }

        let u_syls = map.syllables_starting_with(b'u', true, FuzzyPinyin::default());
        for expected in ["shou", "shi", "shuang"] {
            assert!(u_syls.iter().any(|s| s == expected), "missing {expected} in {u_syls:?}");
        }

        let a_syls = map.syllables_starting_with(b'a', true, FuzzyPinyin::default());
        for expected in ["a", "ai", "an", "ang", "ao"] {
            assert!(a_syls.iter().any(|s| s == expected), "missing {expected} in {a_syls:?}");
        }

        let e_syls = map.syllables_starting_with(b'e', true, FuzzyPinyin::default());
        for expected in ["e", "ei", "en", "eng", "er"] {
            assert!(e_syls.iter().any(|s| s == expected), "missing {expected} in {e_syls:?}");
        }

        let o_syls = map.syllables_starting_with(b'o', true, FuzzyPinyin::default());
        for expected in ["o", "ou"] {
            assert!(o_syls.iter().any(|s| s == expected), "missing {expected} in {o_syls:?}");
        }
    }
}
