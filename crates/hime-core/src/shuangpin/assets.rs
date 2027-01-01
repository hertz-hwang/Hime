//! Shuangpin (Moran-style) data tables, user overrides, and persistent stores.
//!
//! All bundled tables ship as `.hdict` containers under `data/shuangpin/` (and
//! `fixed.hdict` beside each scheme's `shuangpin.toml`). Users may override any
//! table by dropping a plain-text `.txt` or `.hdict` file of the same stem into
//! `<data-dir>/shuangpin/` (see [`crate::paths::shuangpin_dir`]).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::hdict;

/// Maximum pinned candidates per input code (matching Moran's 8-slot pin limit).
pub const MAX_PINS_PER_CODE: usize = 8;

/// One auxiliary-code + radical-decomposition record for a single character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuxEntry {
    /// Two lowercase ASCII letters (e.g. `*b"nz"` for `好`).
    pub aux: [u8; 2],
    /// Human-readable decomposition (e.g. `"女子"`).
    pub chai: String,
}

/// Natural-code (自然码) auxiliary code & radical decomposition database.
#[derive(Debug, Default)]
pub struct AuxDb {
    by_char: HashMap<char, Vec<AuxEntry>>,
    /// Reverse index: 2-letter aux code → characters having that aux code.
    by_aux2: HashMap<[u8; 2], Vec<char>>,
    /// Reverse index: 1st aux letter (`0..26`) → characters starting with it.
    by_aux1: [Vec<char>; 26],
}

impl AuxDb {
    pub fn parse(text: &str) -> Self {
        let mut by_char: HashMap<char, Vec<AuxEntry>> = HashMap::new();
        let mut by_aux2: HashMap<[u8; 2], Vec<char>> = HashMap::new();
        let mut by_aux1: [Vec<char>; 26] = std::array::from_fn(|_| Vec::new());
        let mut seen_aux1: [HashSet<char>; 26] = std::array::from_fn(|_| HashSet::new());

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(ch_s), Some(aux_s)) = (cols.next(), cols.next()) else {
                continue;
            };
            let chai = cols.next().unwrap_or("").to_owned();
            let mut chars = ch_s.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                continue;
            };
            let bytes = aux_s.as_bytes();
            if bytes.len() != 2 || !bytes[0].is_ascii_lowercase() || !bytes[1].is_ascii_lowercase()
            {
                continue;
            }
            let aux = [bytes[0], bytes[1]];
            let list = by_char.entry(ch).or_default();
            if list.iter().any(|e| e.aux == aux) {
                continue;
            }
            list.push(AuxEntry { aux, chai });

            let a2 = by_aux2.entry(aux).or_default();
            if !a2.contains(&ch) {
                a2.push(ch);
            }
            let idx = usize::from(aux[0] - b'a');
            if seen_aux1[idx].insert(ch) {
                by_aux1[idx].push(ch);
            }
        }
        Self { by_char, by_aux2, by_aux1 }
    }

    pub fn is_empty(&self) -> bool {
        self.by_char.is_empty()
    }

    /// All auxiliary entries for `ch`.
    #[must_use]
    pub fn entries(&self, ch: char) -> &[AuxEntry] {
        self.by_char.get(&ch).map_or(&[], Vec::as_slice)
    }

    /// First (primary) 2-letter auxiliary code for `ch`.
    #[must_use]
    pub fn primary_aux(&self, ch: char) -> Option<[u8; 2]> {
        self.entries(ch).first().map(|e| e.aux)
    }

    /// Whether any auxiliary code of `ch` starts with `a1`.
    #[must_use]
    pub fn matches_aux1(&self, ch: char, a1: u8) -> bool {
        self.entries(ch).iter().any(|e| e.aux[0] == a1)
    }

    /// Whether any auxiliary code of `ch` equals `[a1, a2]`.
    #[must_use]
    pub fn matches_aux2(&self, ch: char, a1: u8, a2: u8) -> bool {
        self.entries(ch).iter().any(|e| e.aux == [a1, a2])
    }

    /// Whether `ch` matches a 1- or 2-letter auxiliary prefix.
    #[must_use]
    pub fn matches_prefix(&self, ch: char, aux: &[u8]) -> bool {
        match aux {
            [] => true,
            [a1] => self.matches_aux1(ch, *a1),
            [a1, a2] => self.matches_aux2(ch, *a1, *a2),
            _ => false,
        }
    }

    /// Whether any auxiliary code of `ch` contains `a` (as 1st or 2nd letter).
    /// Used by Moran Aux-Filter (`moran_aux`) cross-character 2-letter word aux matching.
    #[must_use]
    pub fn matches_any_aux_char(&self, ch: char, a: u8) -> bool {
        self.entries(ch).iter().any(|e| e.aux[0] == a || e.aux[1] == a)
    }

    /// Characters matching an exact 2-letter aux code (for `ppXX` & wildcard reverse).
    #[must_use]
    pub fn chars_for_aux2(&self, aux: [u8; 2]) -> &[char] {
        self.by_aux2.get(&aux).map_or(&[], Vec::as_slice)
    }

    /// Characters whose first aux letter is `a1`.
    #[must_use]
    pub fn chars_for_aux1(&self, a1: u8) -> &[char] {
        if a1.is_ascii_lowercase() {
            &self.by_aux1[usize::from(a1 - b'a')]
        } else {
            &[]
        }
    }

    /// Characters whose second aux letter is `a2` (used by `` ``?x `` wildcard).
    #[must_use]
    pub fn chars_for_aux_second(&self, a2: u8, limit: usize) -> Vec<char> {
        if !a2.is_ascii_lowercase() || limit == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for a1 in b'a'..=b'z' {
            if let Some(chars) = self.by_aux2.get(&[a1, a2]) {
                for &ch in chars {
                    if seen.insert(ch) {
                        out.push(ch);
                        if out.len() >= limit {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }

    /// Concise auxiliary code hint for a single char (e.g. `"nz"` or `"lk kl"`).
    #[must_use]
    pub fn aux_hint(&self, ch: char) -> Option<String> {
        let list = self.entries(ch);
        if list.is_empty() {
            return None;
        }
        let parts: Vec<String> = list
            .iter()
            .map(|e| format!("{}{}", char::from(e.aux[0]), char::from(e.aux[1])))
            .collect();
        Some(parts.join(" "))
    }

    /// Radical decomposition hint for `Ctrl+I` (e.g. `"〔女子 nz〕"`).
    #[must_use]
    pub fn chaifen_hint(&self, ch: char) -> Option<String> {
        let list = self.entries(ch);
        if list.is_empty() {
            return None;
        }
        let parts: Vec<String> = list
            .iter()
            .take(3)
            .map(|e| {
                let code = format!("{}{}", char::from(e.aux[0]), char::from(e.aux[1]));
                if e.chai.is_empty() {
                    code
                } else {
                    format!("{} {code}", e.chai)
                }
            })
            .collect();
        Some(format!("〔{}〕", parts.join("｜")))
    }

    /// Format `sp[aux]` annotation for reverse lookup results.
    #[must_use]
    pub fn format_sp_aux(&self, sp: [u8; 2], ch: char) -> String {
        let sp_s = format!("{}{}", char::from(sp[0]), char::from(sp[1]));
        match self.primary_aux(ch) {
            Some([a1, a2]) => format!("{sp_s}[{}{}]", char::from(a1), char::from(a2)),
            None => sp_s,
        }
    }
}

/// One entry in a scheme's Moran fixed quick-code table (`fixed.hdict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedEntry {
    pub text: String,
    pub char_len: usize,
}

/// Fixed quick-code table (1–4+ key codes, preserving file priority order).
#[derive(Debug, Default)]
pub struct FixedDict {
    by_code: HashMap<String, Vec<FixedEntry>>,
    by_text: HashMap<String, Vec<String>>,
}

impl FixedDict {
    pub fn parse(text: &str) -> Self {
        let mut by_code: HashMap<String, Vec<FixedEntry>> = HashMap::new();
        let mut by_text: HashMap<String, Vec<String>> = HashMap::new();

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(word), Some(code)) = (cols.next(), cols.next()) else {
                continue;
            };
            let word = word.trim();
            let code = code.trim();
            if word.is_empty() || code.is_empty() || !code.is_ascii() {
                continue;
            }
            let code = code.to_ascii_lowercase();
            let entries = by_code.entry(code.clone()).or_default();
            if !entries.iter().any(|e| e.text == word) {
                entries.push(FixedEntry {
                    text: word.to_owned(),
                    char_len: word.chars().count(),
                });
            }
            let codes = by_text.entry(word.to_owned()).or_default();
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
        // Keep reverse codes ordered shortest-first so IJRQ / hints prefer the
        // briefest quick code.
        for codes in by_text.values_mut() {
            codes.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        }
        Self { by_code, by_text }
    }

    pub fn is_empty(&self) -> bool {
        self.by_code.is_empty()
    }

    #[must_use]
    pub fn lookup(&self, code: &str) -> &[FixedEntry] {
        self.by_code.get(code).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn codes_for(&self, text: &str) -> &[String] {
        self.by_text.get(text).map_or(&[], Vec::as_slice)
    }
}

/// Sorted prefix-searchable table (`code -> value`) used by ZRLF (两分),
/// Stroke (笔画), and English word completion.
#[derive(Debug, Default)]
pub struct PrefixTable {
    /// Sorted by `(code, original_index)` for O(log N) prefix scans.
    rows: Vec<(String, String)>,
}

impl PrefixTable {
    /// Parse `value\tcode` rows (ZRLF / Stroke layout).
    pub fn parse_value_code(text: &str) -> Self {
        let mut rows = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((val, code)) = line.split_once('\t') else { continue };
            let val = val.trim();
            let code = code.trim();
            if !val.is_empty() && !code.is_empty() {
                rows.push((code.to_ascii_lowercase(), val.to_owned()));
            }
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Self { rows }
    }

    /// Parse `code\tvalue` rows (English dictionary layout, already sorted by code).
    pub fn parse_code_value(text: &str) -> Self {
        let mut rows = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((code, val)) = line.split_once('\t') else { continue };
            let code = code.trim();
            let val = val.trim();
            if !code.is_empty() && !val.is_empty() {
                rows.push((code.to_ascii_lowercase(), val.to_owned()));
            }
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Self { rows }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether `code` (lowercase ASCII) appears as an exact key in this table.
    #[must_use]
    pub fn contains_exact(&self, code: &str) -> bool {
        if code.is_empty() || self.rows.is_empty() {
            return false;
        }
        let idx = self.rows.partition_point(|(k, _)| k.as_str() < code);
        self.rows.get(idx).is_some_and(|(k, _)| k == code)
    }

    /// Exact matches first, followed by prefix matches, up to `limit` unique values.
    #[must_use]
    pub fn lookup_prefix(&self, prefix: &str, limit: usize) -> Vec<(&str, &str)> {
        if prefix.is_empty() || limit == 0 || self.rows.is_empty() {
            return Vec::new();
        }
        let start = self.rows.partition_point(|(code, _)| code.as_str() < prefix);
        let mut exact = Vec::new();
        let mut completions = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();

        for (code, val) in &self.rows[start..] {
            if !code.starts_with(prefix) {
                break;
            }
            if !seen.insert(val.as_str()) {
                continue;
            }
            if code == prefix {
                exact.push((val.as_str(), code.as_str()));
            } else if completions.len() < limit {
                completions.push((val.as_str(), code.as_str()));
            }
            if exact.len() >= limit {
                break;
            }
        }
        exact.extend(completions);
        exact.truncate(limit);
        exact
    }
}

/// Common vs extended CJK charset membership (`charset.hdict`).
#[derive(Debug, Default)]
pub struct CharsetDb {
    chars: HashMap<char, u8>,
}

impl CharsetDb {
    pub fn parse(text: &str) -> Self {
        let mut chars = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((ch_s, flag_s)) = line.split_once('\t') else { continue };
            if let (Some(ch), Some(&flag)) = (ch_s.chars().next(), flag_s.as_bytes().first()) {
                chars.insert(ch, flag);
            }
        }
        Self { chars }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// Whether `ch` belongs to the general (通用) charset. When the table is
    /// empty (missing), every character is allowed.
    #[must_use]
    pub fn is_common(&self, ch: char) -> bool {
        self.chars.is_empty() || self.chars.contains_key(&ch)
    }
}

/// Tone-marked pinyin readings per character (`Ctrl+.`).
#[derive(Debug, Default)]
pub struct PinyinHintDb {
    by_char: HashMap<char, String>,
}

impl PinyinHintDb {
    pub fn parse(text: &str) -> Self {
        let mut by_char = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((ch_s, hint)) = line.split_once('\t') else { continue };
            if let Some(ch) = ch_s.chars().next() {
                by_char.insert(ch, hint.trim().to_owned());
            }
        }
        Self { by_char }
    }

    #[must_use]
    pub fn hint(&self, ch: char) -> Option<&str> {
        self.by_char.get(&ch).map(String::as_str)
    }
}

/// Simplified ↔ Traditional converter (longest-match phrase table + char map).
#[derive(Debug, Default)]
pub struct ScriptConverter {
    s2t_phrases: HashMap<String, String>,
    s2t_chars: HashMap<char, char>,
    t2s_phrases: HashMap<String, String>,
    t2s_chars: HashMap<char, char>,
}

impl ScriptConverter {
    pub fn parse(s2t_text: &str, t2s_text: &str) -> Self {
        let (s2t_phrases, s2t_chars) = parse_script_map(s2t_text);
        let (t2s_phrases, t2s_chars) = parse_script_map(t2s_text);
        Self { s2t_phrases, s2t_chars, t2s_phrases, t2s_chars }
    }

    #[must_use]
    pub fn to_traditional(&self, text: &str) -> String {
        convert_script(text, &self.s2t_phrases, &self.s2t_chars)
    }

    #[must_use]
    pub fn to_simplified(&self, text: &str) -> String {
        convert_script(text, &self.t2s_phrases, &self.t2s_chars)
    }
}

fn parse_script_map(text: &str) -> (HashMap<String, String>, HashMap<char, char>) {
    let mut phrases = HashMap::new();
    let mut chars = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((src, dst)) = line.split_once('\t') else { continue };
        let src = src.trim();
        let dst = dst.trim();
        if src.is_empty() || dst.is_empty() {
            continue;
        }
        let src_len = src.chars().count();
        if src_len == 1 && dst.chars().count() == 1 {
            if let (Some(sc), Some(dc)) = (src.chars().next(), dst.chars().next()) {
                chars.insert(sc, dc);
            }
        } else if src_len > 1 {
            phrases.insert(src.to_owned(), dst.to_owned());
        }
    }
    (phrases, chars)
}

fn convert_script(
    text: &str,
    phrases: &HashMap<String, String>,
    chars: &HashMap<char, char>,
) -> String {
    if phrases.is_empty() && chars.is_empty() {
        return text.to_owned();
    }
    let chs: Vec<char> = text.chars().collect();
    let n = chs.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < n {
        let mut matched = false;
        let max_len = (n - i).min(8);
        if max_len >= 2 && !phrases.is_empty() {
            for len in (2..=max_len).rev() {
                let seg: String = chs[i..i + len].iter().collect();
                if let Some(repl) = phrases.get(&seg) {
                    out.push_str(repl);
                    i += len;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            let c = chs[i];
            out.push(chars.get(&c).copied().unwrap_or(c));
            i += 1;
        }
    }
    out
}

/// Emoji mapping (`word -> [emoji...]`).
#[derive(Debug, Default)]
pub struct EmojiDb {
    by_word: HashMap<String, Vec<String>>,
}

impl EmojiDb {
    pub fn parse(text: &str) -> Self {
        let mut by_word = HashMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((word, rest)) = line.split_once('\t') else { continue };
            let emojis: Vec<String> = rest.split_whitespace().map(str::to_owned).collect();
            if !word.is_empty() && !emojis.is_empty() {
                by_word.insert(word.to_owned(), emojis);
            }
        }
        Self { by_word }
    }

    #[must_use]
    pub fn emojis_for(&self, word: &str) -> &[String] {
        self.by_word.get(word).map_or(&[], Vec::as_slice)
    }
}

/// `/code` symbols and kaomoji database (`symbols.hdict`).
#[derive(Debug, Default)]
pub struct SymbolDb {
    by_code: HashMap<String, Vec<String>>,
    codes: Vec<String>,
}

impl SymbolDb {
    pub fn parse(text: &str) -> Self {
        let mut by_code = HashMap::new();
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split('\t');
            let Some(code) = parts.next() else { continue };
            let code = code.trim();
            if code.is_empty() {
                continue;
            }
            let items: Vec<String> = parts
                .filter(|s| !s.is_empty())
                .map(|s| if s == "\\t" { "\t".to_owned() } else { s.to_owned() })
                .collect();
            if !items.is_empty() {
                by_code.insert(code.to_owned(), items);
            }
        }
        let mut codes: Vec<String> = by_code.keys().cloned().collect();
        codes.sort();
        Self { by_code, codes }
    }

    #[must_use]
    pub fn exact(&self, code: &str) -> &[String] {
        self.by_code.get(code).map_or(&[], Vec::as_slice)
    }

    /// Matching `/code` keys starting with `prefix` (for partial `/x` discovery).
    #[must_use]
    pub fn matching_codes(&self, prefix: &str, limit: usize) -> Vec<(&str, &str)> {
        let start = self.codes.partition_point(|c| c.as_str() < prefix);
        let mut out = Vec::new();
        for code in &self.codes[start..] {
            if !code.starts_with(prefix) {
                break;
            }
            if let Some(first) = self.by_code.get(code).and_then(|v| v.first()) {
                out.push((code.as_str(), first.as_str()));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Persistent user stores: PinStore & EnglishUserStore
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Serialize, Deserialize)]
struct PinStoreFile {
    version: u32,
    pins: HashMap<String, Vec<String>>,
}

/// Persistent `Ctrl+T` pinned candidates and `//` panacea custom words.
#[derive(Debug)]
pub struct PinStore {
    path: Option<PathBuf>,
    pins: Mutex<HashMap<String, Vec<String>>>,
}

impl PinStore {
    /// Load from disk (missing file starts empty).
    #[must_use]
    pub fn load(path: Option<PathBuf>) -> Self {
        let pins = path
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<PinStoreFile>(&s).ok())
            .map(|f| f.pins)
            .unwrap_or_default();
        Self { path, pins: Mutex::new(pins) }
    }

    /// In-memory store for tests.
    #[must_use]
    pub fn in_memory() -> Self {
        Self { path: None, pins: Mutex::new(HashMap::new()) }
    }

    #[must_use]
    pub fn get(&self, code: &str) -> Vec<String> {
        let guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(code).cloned().unwrap_or_default()
    }

    /// Toggle pin for `(code, text)`: if already pinned, unpin it; otherwise
    /// pin it at position 0 (evicting the oldest slot if over [`MAX_PINS_PER_CODE`]).
    /// Returns `true` if now pinned, `false` if unpinned.
    pub fn toggle_pin(&self, code: &str, text: &str) -> bool {
        if code.is_empty() || text.is_empty() {
            return false;
        }
        let now_pinned = {
            let mut guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
            let list = guard.entry(code.to_owned()).or_default();
            if let Some(pos) = list.iter().position(|t| t == text) {
                list.remove(pos);
                if list.is_empty() {
                    guard.remove(code);
                }
                false
            } else {
                list.insert(0, text.to_owned());
                if list.len() > MAX_PINS_PER_CODE {
                    list.truncate(MAX_PINS_PER_CODE);
                }
                true
            }
        };
        self.save();
        now_pinned
    }

    /// Ensure `(code, text)` is pinned at position 0 (used by `codeA//codeB`).
    pub fn pin_front(&self, code: &str, text: &str) {
        if code.is_empty() || text.is_empty() {
            return;
        }
        {
            let mut guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
            let list = guard.entry(code.to_owned()).or_default();
            if let Some(pos) = list.iter().position(|t| t == text) {
                list.remove(pos);
            }
            list.insert(0, text.to_owned());
            if list.len() > MAX_PINS_PER_CODE {
                list.truncate(MAX_PINS_PER_CODE);
            }
        }
        self.save();
    }

    /// Move a pinned candidate up by 1 slot (`Ctrl+-`). Returns new 0-based index.
    pub fn move_up(&self, code: &str, text: &str) -> Option<usize> {
        let idx = {
            let mut guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
            let list = guard.get_mut(code)?;
            let pos = list.iter().position(|t| t == text)?;
            if pos == 0 {
                return Some(0);
            }
            list.swap(pos - 1, pos);
            pos - 1
        };
        self.save();
        Some(idx)
    }

    /// Move a pinned candidate down by 1 slot (`Ctrl+=`). Returns new 0-based index.
    pub fn move_down(&self, code: &str, text: &str) -> Option<usize> {
        let idx = {
            let mut guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
            let list = guard.get_mut(code)?;
            let pos = list.iter().position(|t| t == text)?;
            if pos + 1 >= list.len() {
                return Some(pos);
            }
            list.swap(pos, pos + 1);
            pos + 1
        };
        self.save();
        Some(idx)
    }

    fn save(&self) {
        let Some(path) = self.path.as_deref() else { return };
        let snapshot = {
            let guard = self.pins.lock().unwrap_or_else(|e| e.into_inner());
            PinStoreFile { version: 1, pins: guard.clone() }
        };
        write_json_atomic(path, &snapshot);
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct EnglishUserFile {
    version: u32,
    words: Vec<EnglishUserEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EnglishUserEntry {
    word: String,
    count: u64,
}

/// Persistent user English vocabulary (created via `/add` or empty-code commits,
/// deleted via `Ctrl+K`).
#[derive(Debug)]
pub struct EnglishUserStore {
    path: Option<PathBuf>,
    entries: Mutex<Vec<EnglishUserEntry>>,
}

impl EnglishUserStore {
    #[must_use]
    pub fn load(path: Option<PathBuf>) -> Self {
        let entries = path
            .as_deref()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<EnglishUserFile>(&s).ok())
            .map(|f| f.words)
            .unwrap_or_default();
        Self { path, entries: Mutex::new(entries) }
    }

    #[must_use]
    pub fn in_memory() -> Self {
        Self { path: None, entries: Mutex::new(Vec::new()) }
    }

    /// Record/bump an English word in user vocabulary.
    pub fn record(&self, word: &str) {
        let word = word.trim();
        if word.is_empty() {
            return;
        }
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.iter_mut().find(|e| e.word == word) {
                entry.count = entry.count.saturating_add(1);
            } else {
                guard.push(EnglishUserEntry { word: word.to_owned(), count: 1 });
            }
            guard.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
        }
        self.save();
    }

    /// Delete a user English word (`Ctrl+K`). Returns `true` if removed.
    pub fn delete(&self, word: &str) -> bool {
        let removed = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            let before = guard.len();
            guard.retain(|e| e.word != word);
            guard.len() != before
        };
        if removed {
            self.save();
        }
        removed
    }

    /// Search user English words matching `query` (case-insensitive prefix, spaces ignored).
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<String> {
        if query.is_empty() || limit == 0 {
            return Vec::new();
        }
        let q_lower = query.to_ascii_lowercase().replace(' ', "");
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for entry in guard.iter() {
            let key = entry.word.to_ascii_lowercase().replace(' ', "");
            if key.starts_with(&q_lower) {
                out.push(entry.word.clone());
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }

    fn save(&self) {
        let Some(path) = self.path.as_deref() else { return };
        let snapshot = {
            let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            EnglishUserFile { version: 1, words: guard.clone() }
        };
        write_json_atomic(path, &snapshot);
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(bytes) = serde_json::to_vec_pretty(value) else { return };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if fs::write(&tmp, &bytes).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

// ---------------------------------------------------------------------------
// Bundled asset discovery & shared cache
// ---------------------------------------------------------------------------

/// Shared read-only tables across all Shuangpin schemes (loaded once per process).
#[derive(Debug, Default)]
pub struct SharedTables {
    pub aux: AuxDb,
    pub zrlf: PrefixTable,
    pub stroke: PrefixTable,
    pub charset: CharsetDb,
    pub pinyin_hint: PinyinHintDb,
    pub script: ScriptConverter,
    pub emoji: EmojiDb,
    pub english: PrefixTable,
    pub symbols: SymbolDb,
}

impl SharedTables {
    pub fn load(bundled_dir: Option<&Path>, user_dir: Option<&Path>) -> Self {
        let started = Instant::now();
        let read = |stem: &str| -> String {
            load_asset_text(stem, user_dir, bundled_dir).unwrap_or_default()
        };
        let tables = Self {
            aux: AuxDb::parse(&read("aux_zrm")),
            zrlf: PrefixTable::parse_value_code(&read("zrlf")),
            stroke: PrefixTable::parse_value_code(&read("stroke")),
            charset: CharsetDb::parse(&read("charset")),
            pinyin_hint: PinyinHintDb::parse(&read("pinyinhint")),
            script: ScriptConverter::parse(&read("s2t"), &read("t2s")),
            emoji: EmojiDb::parse(&read("emoji")),
            english: PrefixTable::parse_code_value(&read("english")),
            symbols: SymbolDb::parse(&read("symbols")),
        };
        eprintln!(
            "hime-core: shuangpin shared assets ready in {} ms (aux={}, zrlf={}, stroke={})",
            started.elapsed().as_millis(),
            tables.aux.by_char.len(),
            tables.zrlf.rows.len(),
            tables.stroke.rows.len(),
        );
        tables
    }
}

/// Complete asset bundle handed to a Shuangpin session/translator.
#[derive(Debug, Clone)]
pub struct ShuangpinAssets {
    pub shared: Arc<SharedTables>,
    pub fixed: Arc<FixedDict>,
    pub pins: Arc<PinStore>,
    pub english_user: Arc<EnglishUserStore>,
}

impl ShuangpinAssets {
    /// Empty in-memory assets (useful for minimal unit tests).
    #[must_use]
    pub fn empty() -> Self {
        Self {
            shared: Arc::new(SharedTables::default()),
            fixed: Arc::new(FixedDict::default()),
            pins: Arc::new(PinStore::in_memory()),
            english_user: Arc::new(EnglishUserStore::in_memory()),
        }
    }

    /// Build from explicit in-memory components (for targeted unit tests).
    #[must_use]
    pub fn from_parts(shared: Arc<SharedTables>, fixed: Arc<FixedDict>) -> Self {
        Self {
            shared,
            fixed,
            pins: Arc::new(PinStore::in_memory()),
            english_user: Arc::new(EnglishUserStore::in_memory()),
        }
    }

    /// Load assets for a Shuangpin scheme folder, discovering the shared
    /// `shuangpin/` folder beside `schemes/` and respecting user overrides in
    /// `<data-dir>/shuangpin/`.
    #[must_use]
    pub fn load_for_scheme(
        scheme_dir: Option<&Path>,
        shared_cache: &SharedShuangpinTables,
        pins: Arc<PinStore>,
        english_user: Arc<EnglishUserStore>,
    ) -> Self {
        let user_dir = crate::paths::shuangpin_dir();
        let bundled_dir = find_bundled_shuangpin_dir(scheme_dir);
        let shared = shared_cache.get_or_load(bundled_dir.as_deref(), user_dir.as_deref());
        let fixed = Arc::new(load_fixed_for_scheme(scheme_dir, user_dir.as_deref()));
        Self { shared, fixed, pins, english_user }
    }
}

/// Process-wide lazy cache for [`SharedTables`].
#[derive(Debug, Default)]
pub struct SharedShuangpinTables {
    loaded: OnceLock<Arc<SharedTables>>,
}

impl SharedShuangpinTables {
    #[must_use]
    pub fn new() -> Self {
        Self { loaded: OnceLock::new() }
    }

    pub fn get_or_load(
        &self,
        bundled_dir: Option<&Path>,
        user_dir: Option<&Path>,
    ) -> Arc<SharedTables> {
        Arc::clone(
            self.loaded
                .get_or_init(|| Arc::new(SharedTables::load(bundled_dir, user_dir))),
        )
    }
}

/// Load only the shared English word table (`english.hdict` / user override)
/// without parsing the remaining Shuangpin tables. Used by Switchless mode on
/// 形码 / 形码整句 / 全拼 sessions.
#[must_use]
pub fn load_english_table(scheme_dir: Option<&Path>) -> PrefixTable {
    let user_dir = crate::paths::shuangpin_dir();
    let bundled_dir = find_bundled_shuangpin_dir(scheme_dir);
    let text = load_asset_text("english", user_dir.as_deref(), bundled_dir.as_deref())
        .unwrap_or_default();
    PrefixTable::parse_code_value(&text)
}

/// Locate the bundled `shuangpin/` directory relative to a scheme folder, CWD,
/// or Cargo manifest root.
#[must_use]
pub fn find_bundled_shuangpin_dir(scheme_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = scheme_dir {
        if let Some(root) = dir.parent().and_then(Path::parent) {
            let candidate = root.join("shuangpin");
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    if let Some(bundled) = crate::paths::bundled_dir_override() {
        let candidate = bundled.join("shuangpin");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    let rel = PathBuf::from("data/shuangpin");
    if rel.is_dir() {
        return Some(rel);
    }
    let manifest = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/shuangpin"));
    if manifest.is_dir() {
        return Some(manifest);
    }
    None
}

fn load_asset_text(
    stem: &str,
    user_dir: Option<&Path>,
    bundled_dir: Option<&Path>,
) -> Option<String> {
    let candidates = [
        user_dir.map(|d| d.join(format!("{stem}.txt"))),
        user_dir.map(|d| d.join(format!("{stem}.hdict"))),
        bundled_dir.map(|d| d.join(format!("{stem}.txt"))),
        bundled_dir.map(|d| d.join(format!("{stem}.hdict"))),
    ];
    for path in candidates.into_iter().flatten() {
        if path.is_file() {
            match hdict::load_table_text(&path) {
                Ok(text) => return Some(text),
                Err(e) => {
                    eprintln!("hime-core: failed to load shuangpin asset {path:?}: {e}");
                }
            }
        }
    }
    None
}

fn load_fixed_for_scheme(scheme_dir: Option<&Path>, user_dir: Option<&Path>) -> FixedDict {
    let scheme_name = scheme_dir
        .and_then(Path::file_name)
        .and_then(|s| s.to_str());
    let candidates = [
        user_dir.and_then(|d| scheme_name.map(|n| d.join(format!("{n}_fixed.txt")))),
        user_dir.and_then(|d| scheme_name.map(|n| d.join(format!("{n}_fixed.hdict")))),
        scheme_dir.map(|d| d.join("fixed.txt")),
        scheme_dir.map(|d| d.join("fixed.hdict")),
    ];
    for path in candidates.into_iter().flatten() {
        if path.is_file() {
            match hdict::load_table_text(&path) {
                Ok(text) => return FixedDict::parse(&text),
                Err(e) => {
                    eprintln!("hime-core: failed to load fixed table {path:?}: {e}");
                }
            }
        }
    }
    FixedDict::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_shipped_moran_assets_and_spot_checks_entries() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/shuangpin"));
        let tables = SharedTables::load(Some(&dir), None);
        assert!(tables.aux.matches_aux2('好', b'n', b'z'));
        assert!(tables.aux.matches_aux1('利', b'h'));
        assert!(tables.aux.matches_aux1('力', b'g'));
        assert_eq!(tables.aux.chaifen_hint('好').as_deref(), Some("〔女子 nz〕"));
        assert!(!tables.zrlf.lookup_prefix("uvuv", 5).is_empty());
        assert!(!tables.stroke.lookup_prefix("hsp", 5).is_empty());
        assert!(tables.charset.is_common('好'));
        assert!(tables.pinyin_hint.hint('好').is_some());
        assert_eq!(tables.script.to_traditional("发展"), "發展");
        assert_eq!(tables.script.to_traditional("头发"), "頭髮");
        assert_eq!(tables.script.to_simplified("發展"), "发展");
        assert!(tables.emoji.emojis_for("好").iter().any(|e| e == "👌"));
        assert!(tables.english.lookup_prefix("iph", 5).iter().any(|(w, _)| *w == "iPhone"));
        assert!(tables.symbols.exact("/xl").contains(&"α".to_owned()));
        assert!(tables.symbols.exact("/orz").contains(&"_(:з」∠)_".to_owned()));

        let zrm_fixed = load_fixed_for_scheme(
            Some(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/zrmpy"
            ))),
            None,
        );
        assert_eq!(zrm_fixed.lookup("d")[0].text, "的");
        assert_eq!(zrm_fixed.lookup("hk")[0].text, "好");
        assert_eq!(zrm_fixed.lookup("wtgt")[0].text, "维特根斯坦");
        assert!(zrm_fixed.codes_for("好").contains(&"hk".to_owned()));

        let flypy_fixed = load_fixed_for_scheme(
            Some(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/flypy"
            ))),
            None,
        );
        assert_eq!(flypy_fixed.lookup("hc")[0].text, "好");
        assert_eq!(flypy_fixed.lookup("wtgt")[0].text, "维特根斯坦");

        let pinyin_fixed = load_fixed_for_scheme(
            Some(&PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../data/schemes/pinyin"
            ))),
            None,
        );
        assert_eq!(pinyin_fixed.lookup("d")[0].text, "的");
        assert_eq!(pinyin_fixed.lookup("wtgt")[0].text, "维特根斯坦");
        assert_eq!(pinyin_fixed.lookup("srf")[0].text, "输入法");
        assert_eq!(pinyin_fixed.lookup("kzh")[0].text, "客制化");
        assert_eq!(pinyin_fixed.lookup("zsrs")[0].text, "这是人性的扭曲还是道德的沦丧");
        for reserved in ["zh", "ch", "sh", "hao", "xian", "shi", "ni", "ma"] {
            assert!(
                pinyin_fixed.lookup(reserved).is_empty(),
                "Quanpin syllable/prefix {reserved:?} must not be shadowed by fixed.hdict"
            );
        }
    }

    #[test]
    fn pin_store_toggles_reorders_and_caps_at_eight() {
        let store = PinStore::in_memory();
        assert!(store.toggle_pin("lmjx", "连接"));
        assert_eq!(store.get("lmjx"), vec!["连接"]);
        assert!(store.toggle_pin("lmjx", "链接"));
        assert_eq!(store.get("lmjx"), vec!["链接", "连接"]);
        assert_eq!(store.move_down("lmjx", "链接"), Some(1));
        assert_eq!(store.get("lmjx"), vec!["连接", "链接"]);
        assert_eq!(store.move_up("lmjx", "链接"), Some(0));
        assert_eq!(store.get("lmjx"), vec!["链接", "连接"]);
        // Toggle off removes it.
        assert!(!store.toggle_pin("lmjx", "链接"));
        assert_eq!(store.get("lmjx"), vec!["连接"]);
        // Evict oldest past MAX_PINS_PER_CODE.
        for i in 0..10 {
            store.pin_front("code", &format!("w{i}"));
        }
        assert_eq!(store.get("code").len(), MAX_PINS_PER_CODE);
        assert_eq!(store.get("code")[0], "w9");
    }

    #[test]
    fn english_user_store_records_searches_and_deletes() {
        let store = EnglishUserStore::in_memory();
        store.record("DeepSeek");
        store.record("DeepMind");
        store.record("DeepSeek");
        assert_eq!(store.search("deep", 5), vec!["DeepSeek", "DeepMind"]);
        assert!(store.delete("DeepSeek"));
        assert_eq!(store.search("deep", 5), vec!["DeepMind"]);
    }
}
