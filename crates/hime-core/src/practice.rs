//! Follow-typing practice (跟打): article preparation, the ideal code path,
//! per-run metrics and the persisted score records.
//!
//! A practice session owns the target paragraph, the text typed so far, the
//! clock and every counter a run reports. The shell forwards key presses and
//! the editor's text after each change, then renders the returned snapshot;
//! it keeps no typing state of its own.
//!
//! **Runs.** A run starts on the first forwarded key, pauses on request (the
//! shell pauses when the editor loses focus) and ends when the typed text
//! equals the target exactly. Only an exact match stops the clock — a wrong
//! character keeps the run going, which is what makes the error markings
//! worth looking at.
//!
//! **Ideal codes.** When a shape-code table is configured, the target is
//! segmented with a shortest-path search over the table's words: each word
//! costs its code length plus one key when the word is not the first
//! candidate for that code. When the scheme also declares `max_code` (形码,
//! `type = 2`) the first candidate pays one more key whenever its code is
//! shorter than `max_code`, since that code cannot commit on its own — the
//! hint then draws that key as a trailing `_`. A code that already fills
//! `max_code` needs no such key, even when it has other candidates.
//! ASCII text and punctuation cost one key each. The resulting length is the
//! 理想码长 the panel shows, and the same path supplies the word hints.
//!
//! **What is persisted.** One JSON image at `<data-dir>/statistics/
//! practice.json` (`crate::paths::practice_path`): the finished-run records,
//! per-day correct / wrong character counts, and the last few articles with
//! their current paragraph so 继续发文 can pick them up again.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::dictionary::Dictionary;
use crate::equiv::EquivChain;
use crate::punct;
use crate::typing::{self, Finger};

/// Version of the practice JSON image; a file carrying another version is set
/// aside and a fresh one starts.
pub const IMAGE_VERSION: u32 = 1;

/// Longest word the ideal-code path considers, in characters.
pub const MAX_WORD_CHARS: usize = 8;

/// Characters a paragraph aims for before it is split again at punctuation.
pub const PARAGRAPH_TARGET_CHARS: usize = 300;

/// Paragraphs one loaded article keeps; longer text is truncated.
pub const MAX_PARAGRAPHS: usize = 120;

/// Articles 继续发文 remembers.
pub const MAX_PROGRESS_ARTICLES: usize = 8;

/// Finished runs the records table keeps.
pub const MAX_RECORDS: usize = 500;

/// Characters typed into one paragraph before further input is ignored.
pub const MAX_INPUT_CHARS: usize = 4000;

/// Hints listed beside the upcoming words.
pub const HINT_WORDS: usize = 5;

/// Assumed cost of a coded character the table does not know. It must stay
/// above every real code length, or the shortest-path search would prefer
/// "unknown" over typing the character.
const UNKNOWN_CODE_COST: u64 = 8;

/// Pool size the region drills cut from the current article.
pub const DRILL_POOL_CHARS: usize = 500;

/// Characters per paragraph of a region drill.
pub const DRILL_PARAGRAPH_CHARS: usize = 10;

/// Characters per paragraph of a generated alphabet / digit drill.
pub const DRILL_ALPHABET_CHARS: usize = 50;

/// Paragraphs of a generated drill.
pub const DRILL_PARAGRAPHS: usize = 10;

/// Default characters per paragraph for uploaded books.
pub const DEFAULT_BOOK_PARAGRAPH_SIZE: usize = 300;

/// Maximum paragraphs kept for a single book or fixed-width split.
pub const MAX_BOOK_PARAGRAPHS: usize = 20_000;

const SINGLE_FRONT_500: &str = include_str!("../../../data/practice/single_front_500.txt");
const SINGLE_MIDDLE_500: &str = include_str!("../../../data/practice/single_middle_500.txt");
const SINGLE_END_500: &str = include_str!("../../../data/practice/single_end_500.txt");
const ARTICLES_JSONL: &str = include_str!("../../../data/practice/articles.jsonl");

#[derive(Debug, Clone, Deserialize)]
struct BuiltinArticle {
    title: String,
    content: String,
}

fn builtin_articles() -> &'static [BuiltinArticle] {
    static CACHE: OnceLock<Vec<BuiltinArticle>> = OnceLock::new();
    CACHE.get_or_init(|| {
        ARTICLES_JSONL
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str::<BuiltinArticle>(line).ok())
            .collect()
    })
}

// ---- options ----

/// How a loaded text is normalized before it becomes a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LoadOptions {
    /// Drop every space (including the ideographic space) from the text.
    pub replace_spaces: bool,
    /// Replace ASCII punctuation with its Chinese counterpart.
    pub replace_symbols: bool,
    /// Shuffle the characters of every paragraph.
    pub shuffle: bool,
    /// Shuffle the entire character stream before splitting into paragraphs.
    pub shuffle_all: bool,
    /// Fixed character count per paragraph when > 0; 0 keeps blank-line + punctuation splitting.
    pub paragraph_size: usize,
    /// Paragraph to start on (clamped).
    pub index: usize,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            replace_spaces: true,
            replace_symbols: true,
            shuffle: false,
            shuffle_all: false,
            paragraph_size: 0,
            index: 0,
        }
    }
}

/// Action taken when a run fails criteria or needs another pass to reach `target_count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CriteriaAction {
    #[default]
    Random,
    Retry,
    Noop,
}

/// Optional target thresholds checked when a paragraph completes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Criteria {
    pub enabled: bool,
    pub speed: f64,
    pub keystroke: f64,
    pub accuracy: f64,
    pub target_count: u32,
    pub action: CriteriaAction,
}

impl Default for Criteria {
    fn default() -> Self {
        Self {
            enabled: false,
            speed: 40.0,
            keystroke: 4.0,
            accuracy: 100.0,
            target_count: 1,
            action: CriteriaAction::Random,
        }
    }
}

impl Criteria {
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.speed = if self.speed.is_finite() {
            round2(self.speed.clamp(0.0, 500.0))
        } else {
            40.0
        };
        self.keystroke = if self.keystroke.is_finite() {
            round2(self.keystroke.clamp(0.0, 30.0))
        } else {
            4.0
        };
        self.accuracy = if self.accuracy.is_finite() {
            round2(self.accuracy.clamp(0.0, 100.0))
        } else {
            100.0
        };
        self.target_count = self.target_count.clamp(1, 50);
        self
    }
}

/// One loaded text: a title plus its paragraphs, already normalized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Article {
    pub title: String,
    pub paragraphs: Vec<String>,
    /// Whether text was dropped because the article was longer than
    /// [`MAX_PARAGRAPHS`] paragraphs.
    pub truncated: bool,
    /// The 段 label quoted by a marker line the loaded text ended with
    /// (see [`marker_paragraph_label`]).
    pub marker_paragraph: Option<String>,
}

/// Normalize a text into an article. The first short line becomes the title
/// when no title is supplied; blank lines split paragraphs; a paragraph
/// longer than [`PARAGRAPH_TARGET_CHARS`] is split again at punctuation.
///
/// A text that ends with a marker line (see [`marker_paragraph_label`])
/// follows the layout a 发文 tool posts: title line, body, marker. The
/// marker never belongs to the typing text, it vouches that the line above
/// the body is the title even when no blank line separates them, and the
/// posted 段 keep their own boundaries: only blank lines split them, the
/// length-based re-split never applies.
#[must_use]
pub fn prepare(title: Option<&str>, text: &str, options: LoadOptions) -> Article {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = normalized.lines().map(str::trim).collect();

    let mut marker_paragraph = None;
    let last_line = lines
        .iter()
        .rposition(|line| !line.is_empty())
        .filter(|&last| lines[..last].iter().any(|line| !line.is_empty()));
    if let Some(last) = last_line {
        if let Some(label) = marker_paragraph_label(lines[last]) {
            marker_paragraph = Some(label);
            lines.remove(last);
        }
    }

    let mut resolved_title = title.unwrap_or("").trim().to_string();
    if marker_paragraph.is_some() {
        // The marker vouches for the posted layout, so the line above the
        // body is header text either way: it names the article unless a
        // title was supplied alongside.
        let first = lines.iter().position(|line| !line.is_empty());
        let body_below =
            first.is_some_and(|first| lines[first + 1..].iter().any(|line| !line.is_empty()));
        if let (Some(first), true) = (first, body_below) {
            let posted = lines.remove(first).to_string();
            if resolved_title.is_empty() {
                resolved_title = posted;
            }
        }
    } else if resolved_title.is_empty() {
        // Only a line followed by a blank line is taken as a title; a
        // pasted paragraph whose first line happens to be short stays text.
        let keeps_title = lines.len() >= 3
            && lines[1].is_empty()
            && lines[0].chars().count() >= 2
            && lines[0].chars().count() <= 30
            && !lines[0].ends_with(['。', '！', '？', '；', '，', '：']);
        if keeps_title {
            resolved_title = lines.remove(0).to_string();
        }
    }

    // Blank lines are explicit paragraph breaks; other lines resume the
    // current block, so hard-wrapped text is one paragraph and no newline
    // ever has to be typed.
    let mut blocks: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in lines {
        if line.is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push_str(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    let mut paragraphs: Vec<String> = Vec::new();
    let max_paragraphs = if marker_paragraph.is_none() && options.paragraph_size > 0 {
        MAX_BOOK_PARAGRAPHS
    } else {
        MAX_PARAGRAPHS
    };
    if marker_paragraph.is_some() {
        for block in blocks {
            let block = normalize_block(&block, options);
            if !block.is_empty() {
                // A posted 段 is the unit the 发文 tool sent: it stays whole
                // however long it is.
                paragraphs.push(block);
            }
        }
    } else if options.paragraph_size > 0 {
        let joined = join_normalized_blocks(&blocks, options);
        let mut chars: Vec<char> = joined.chars().collect();
        if options.shuffle_all {
            let mut rng = Rng::new();
            shuffle_chars(&mut chars, &mut rng);
        }
        let step = options.paragraph_size.clamp(1, 10_000);
        for chunk in chars.chunks(step) {
            if !chunk.is_empty() {
                paragraphs.push(chunk.iter().collect());
            }
        }
    } else if options.shuffle_all {
        let joined = join_normalized_blocks(&blocks, options);
        if !joined.is_empty() {
            let mut chars: Vec<char> = joined.chars().collect();
            let mut rng = Rng::new();
            shuffle_chars(&mut chars, &mut rng);
            let shuffled: String = chars.into_iter().collect();
            split_paragraph(&shuffled, &mut paragraphs);
        }
    } else {
        for block in blocks {
            let block = normalize_block(&block, options);
            if block.is_empty() {
                continue;
            }
            // Unmarked pastes get long blocks split.
            split_paragraph(&block, &mut paragraphs);
        }
    }
    paragraphs.retain(|paragraph| !paragraph.is_empty());
    if options.shuffle && !options.shuffle_all {
        let mut rng = Rng::new();
        for paragraph in &mut paragraphs {
            let mut chars: Vec<char> = paragraph.chars().collect();
            shuffle_chars(&mut chars, &mut rng);
            *paragraph = chars.into_iter().collect();
        }
    }
    let truncated = paragraphs.len() > max_paragraphs;
    paragraphs.truncate(max_paragraphs);
    if resolved_title.is_empty() {
        resolved_title = if paragraphs.is_empty() {
            "未命名".to_string()
        } else {
            "自由练习".to_string()
        };
    }
    Article {
        title: resolved_title,
        paragraphs,
        truncated,
        marker_paragraph,
    }
}

/// The 段 label quoted by a marker line such as
/// `-----第999段-共224字-r0cq-小极赛文管理系统` or `-----第hb段-共478字`: the
/// line opens with hyphens and spells 第x段 right after them, where the
/// label is ASCII digits or letters. Any other line is body text and gives
/// None.
fn marker_paragraph_label(line: &str) -> Option<String> {
    let dashes = line
        .find(|ch| ch != '-' && ch != '－')
        .unwrap_or(line.len());
    if dashes == 0 {
        return None;
    }
    let after = line[dashes..].trim_start().strip_prefix('第')?;
    let end = after.find('段')?;
    let label = &after[..end];
    (!label.is_empty() && label.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then(|| label.to_string())
}

/// Apply the whitespace and punctuation options to one paragraph block.
///
/// A space survives only when it separates Latin text: a space with a Latin
/// letter or digit on either side is part of the writing, while one sitting
/// between ideographs or punctuation is the stray space a copied page
/// leaves behind. Punctuation is mapped to its full-width form in a block
/// that contains ideographs; a wholly Latin block keeps ASCII marks.
fn normalize_block(block: &str, options: LoadOptions) -> String {
    let has_ideograph = block.chars().any(is_coded_char);
    let mut text = String::with_capacity(block.len());
    let mut quotes = punct::QuotePair::default();
    let mut chars = block.chars().peekable();
    while let Some(ch) = chars.next() {
        let space = ch == ' ' || ch == '\t' || ch == '\u{3000}';
        if options.replace_spaces && space {
            let latin_left = text
                .chars()
                .last()
                .is_some_and(|ch| ch.is_ascii_alphanumeric());
            let latin_right = chars.peek().is_some_and(|ch| ch.is_ascii_alphanumeric());
            if !latin_left && !latin_right {
                continue;
            }
        }
        if options.replace_symbols && has_ideograph && ch.is_ascii() {
            if let Some(mapped) = punct::map(ch as u8, &mut quotes) {
                text.push_str(mapped);
                // A space after CJK punctuation is layout padding, not text.
                if chars.peek() == Some(&' ') {
                    chars.next();
                }
                continue;
            }
        }
        text.push(ch);
    }
    text.trim().to_string()
}

fn join_normalized_blocks(blocks: &[String], options: LoadOptions) -> String {
    let mut joined = String::new();
    for block in blocks {
        let normalized = normalize_block(block, options);
        if normalized.is_empty() {
            continue;
        }
        if !joined.is_empty()
            && joined
                .chars()
                .last()
                .is_some_and(|ch| ch.is_ascii_alphanumeric())
            && normalized
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphanumeric())
        {
            joined.push(' ');
        }
        joined.push_str(&normalized);
    }
    joined
}

/// Split one normalized block at punctuation near [`PARAGRAPH_TARGET_CHARS`].
fn split_paragraph(block: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = block.chars().collect();
    let mut start = 0;
    while chars.len() - start > PARAGRAPH_TARGET_CHARS {
        let limit = start + PARAGRAPH_TARGET_CHARS;
        // Look back for the last sentence break in the second half; a
        // paragraph that has none is cut at the limit.
        let floor = start + PARAGRAPH_TARGET_CHARS / 2;
        let cut = (floor..limit)
            .rev()
            .find(|&index| matches!(chars[index], '。' | '！' | '？' | '；' | '…' | '，' | '、'))
            .map_or(limit, |index| index + 1);
        out.push(chars[start..cut].iter().collect());
        start = cut;
    }
    if start < chars.len() {
        out.push(chars[start..].iter().collect());
    }
}

// ---- ideal codes ----

/// One word of the ideal-code path, in character offsets of the paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    /// The shortest table code, the one the article draws under the word and
    /// the one the ideal length is measured with. Empty for text typed
    /// directly (ASCII, punctuation the table does not list) and for
    /// characters the table does not know.
    pub code: String,
    /// 1-based candidate position of this shortest code, 0 when the code
    /// does not list the word. The shell shows it when it is above 1.
    pub select: u32,
    /// Every code the table lists for this word, shortest first. The hint
    /// panel shows them all, since a scheme may offer several ways to type
    /// the same word; an empty list means no table code.
    pub codes: Vec<CodeOption>,
    /// The code as the shell draws it: `code` plus the `_` of a space key
    /// the first candidate still needs after the code (see
    /// [`needs_space_key`]).
    pub display: String,
}

/// One way the table spells a word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeOption {
    pub code: String,
    /// 1-based candidate position in this code's list, 0 when absent.
    pub select: u32,
    /// The code as the hint panel draws it: `code` plus a `_` when a space
    /// key still confirms the first candidate (see [`needs_space_key`]).
    pub display: String,
}

/// The shortest code path over a paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ideal {
    /// Keys the whole paragraph needs, selection keys included.
    pub keys: u64,
    pub segments: Vec<Segment>,
}

/// Whether a character is written with a dictionary code (CJK ideographs,
/// including the extension and compatibility blocks). Everything else is
/// typed directly or with a punctuation key.
fn is_coded_char(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
}

/// One character typed directly: cost 1, no code.
fn direct_cost(ch: char) -> Option<u64> {
    if ch.is_ascii_graphic() || ch == ' ' {
        return Some(1);
    }
    if ch.is_ascii() {
        return Some(1);
    }
    // Punctuation and symbols outside the coded ranges take one keystroke.
    (!is_coded_char(ch)).then_some(1)
}

/// The candidate's 1-based position in `code`'s list, 0 when the table does
/// not list it there. The key cost is one when the position is 2..=9, two
/// when the candidate sits beyond the digit page.
/// Load a shape table for hint use. Rows whose code carries characters
/// outside `a-z0-9` (some sentence tables mark special entries that way) are
/// skipped: such a code is not typeable, so it makes no useful hint.
fn load_shape_table(path: &str) -> Result<Dictionary, String> {
    let content = crate::hdict::load_table_text(path).map_err(|e| e.to_string())?;
    let filtered: String = content
        .lines()
        .filter(|line| {
            let mut cols = line.split('\t');
            let text = cols.next().unwrap_or("");
            let code = cols.next().unwrap_or("");
            !text.trim().is_empty()
                && !code.trim().is_empty()
                && code
                    .trim()
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        })
        .flat_map(|line| [line, "\n"])
        .collect();
    Dictionary::parse_str(&filtered).map_err(|e| e.to_string())
}

fn selection_rank(dict: &Dictionary, word: &str, code: &str) -> u32 {
    dict.rank_of(code, word).map_or(0, |index| index as u32 + 1)
}

/// Whether the first candidate of `code` still needs a space key to commit.
/// A 形码 scheme (`max_code > 0`) types a word of less than `max_code` keys
/// by closing it with space: any further letter extends the code towards a
/// longer word, so the pending candidate must be committed first. A code
/// that fills `max_code` needs nothing — the next word's first key
/// displaces the candidate, unique or not. Candidates past the first are
/// picked with their selection key, which commits them as well.
fn needs_space_key(code: &str, rank: u32, max_code: usize) -> bool {
    max_code > 0 && rank == 1 && code.chars().count() < max_code
}

/// The code as the shell should draw it: the table code, plus the `_`
/// standing for that space key when one is needed.
fn display_code(code: &str, rank: u32, max_code: usize) -> String {
    if needs_space_key(code, rank, max_code) {
        format!("{code}_")
    } else {
        code.to_string()
    }
}

/// Segment `text` along the shortest code path through `dict`.
///
/// Every character the table can encode is considered, punctuation and
/// symbols included: a scheme may list a whole punctuation run
/// (`……`, `——`, `：“`) under one short code, and then the shortcut is both
/// cheaper and the natural hint. A punctuation character the table does not
/// list falls back to one key of direct typing, exactly as before.
///
/// When a word is spelled several ways (`你` sits on `fl`, `fll` and
/// `flll`), the shortest spelling sets the cost and is what `Segment::code`
/// carries; all spellings travel along for the hint panel.
///
/// `max_code` is the scheme's declared code length, 0 when it declares
/// none. For a 形码 scheme it makes the ideal path and the drawn codes pay
/// a space key after every incomplete code (see [`needs_space_key`]); the
/// padded spelling travels as `display`.
#[must_use]
pub fn ideal_codes(text: &str, dict: &Dictionary, max_code: usize) -> Ideal {
    let chars: Vec<char> = text.chars().collect();
    let length = chars.len();
    let mut cost = vec![u64::MAX; length + 1];
    let mut choice = vec![0usize; length + 1];
    let mut chosen = vec![None::<SegmentPlan>; length + 1];
    cost[length] = 0;

    for start in (0..length).rev() {
        // Direct typing is the baseline: one key, no table word. A coded
        // character has no direct key path — typing it means a code, and an
        // unknown one is priced above every real code. The rest of the
        // paragraph still has to be typed after it.
        let direct = direct_cost(chars[start]);
        let mut best = direct.unwrap_or(UNKNOWN_CODE_COST) + cost[start + 1];
        let mut best_length = 1usize;
        let mut best_word: Option<SegmentPlan> = None;

        // A word may mix ideographs and punctuation (`：“`, `……`), so the
        // search runs over every start, not only ideographs.
        for word_length in 1..=MAX_WORD_CHARS.min(length - start) {
            let word: String = chars[start..start + word_length].iter().collect();
            // A run of plain ASCII is typed directly, one key each; the table
            // never needs to spell it.
            if word.chars().all(|ch| ch.is_ascii()) {
                continue;
            }
            let codes = dict.codes_for(&word);
            let Some(shortest) = codes.first() else {
                continue;
            };
            let rank = selection_rank(dict, &word, shortest);
            let select_keys: u32 = match rank {
                0 => 2,
                1 => 0,
                _ => 1,
            } + u32::from(needs_space_key(shortest, rank, max_code));
            let keys = shortest.chars().count() as u64 + u64::from(select_keys);
            let total = keys.saturating_add(cost[start + word_length]);
            // More characters under the same cost are a better hint: the
            // word reads as one unit instead of character by character. On a
            // tie the table spelling wins, so a punctuation mark the table
            // lists (`！` on `a`) shows its code instead of the plain key.
            let better = total < best
                || (total == best && (word_length > best_length || best_word.is_none()));
            if better {
                best = total;
                best_length = word_length;
                best_word = Some(SegmentPlan {
                    display: display_code(shortest, rank, max_code),
                    code: shortest.clone(),
                    select: rank,
                    codes: codes
                        .iter()
                        .map(|code| {
                            let option_rank = selection_rank(dict, &word, code);
                            CodeOption {
                                display: display_code(code, option_rank, max_code),
                                code: code.clone(),
                                select: option_rank,
                            }
                        })
                        .collect(),
                });
            }
        }
        // A punctuation mark the table does not list is still typed with a
        // definite key, and the article shows it: `。` is the `.` key, `“` the
        // `"` key. Characters with no single key stay blank.
        if best_word.is_none() {
            if let Some(key) = punct::key_for(&chars[start].to_string()) {
                best_word = Some(SegmentPlan {
                    display: key.to_string(),
                    code: key.to_string(),
                    select: 0,
                    codes: vec![CodeOption {
                        display: key.to_string(),
                        code: key.to_string(),
                        select: 0,
                    }],
                });
            }
        }
        cost[start] = best;
        choice[start] = start + best_length;
        chosen[start] = best_word;
    }

    let mut segments = Vec::new();
    let mut start = 0usize;
    while start < length {
        let end = choice[start].max(start + 1).min(length);
        let plan = chosen[start].clone().unwrap_or_default();
        segments.push(Segment {
            start,
            end,
            code: plan.code,
            select: plan.select,
            codes: plan.codes,
            display: plan.display,
        });
        start = end;
    }
    Ideal {
        keys: cost[0],
        segments,
    }
}

/// What the shortest-path search keeps for one chosen word.
#[derive(Debug, Clone, Default)]
struct SegmentPlan {
    code: String,
    select: u32,
    codes: Vec<CodeOption>,
    display: String,
}

// ---- status ----

/// Lifecycle of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// No target loaded.
    Empty,
    /// Target ready; the first key starts the clock.
    Ready,
    Running,
    Paused,
    Finished,
}

impl Status {
    /// JSON label is the variant name; this is the stable string comparison
    /// used by the shell.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Finished => "finished",
        }
    }
}

// ---- snapshot types ----

/// A stretch of target characters with one display state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarkRun {
    pub start: usize,
    pub end: usize,
    /// `correct`, `wrong`, `current` or `pending`.
    pub kind: &'static str,
}

/// One upcoming word and its codes, for the hint panel.
///
/// `code` / `select` are the shortest spelling — the same one the article
/// draws. `codes` lists every spelling the table offers, so a scheme with a
/// long and a short form of the same word shows both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub text: String,
    pub code: String,
    pub select: u32,
    pub codes: Vec<CodeOption>,
    /// `code` as it should be drawn, space padding included.
    pub display: String,
}

/// The live numbers the big readout shows.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Metrics {
    pub typed: usize,
    /// Wrong characters standing in the input right now.
    pub errors: usize,
    /// Characters per minute, with characters ever mistyped deducted once.
    pub speed: f64,
    /// Keys per second.
    pub keystroke: f64,
    /// Keys per typed character.
    pub code_length: f64,
    /// Ideal keys per target character; absent without a code table.
    pub ideal_length: Option<f64>,
    /// Percentage of the forwarded keys that were not corrections.
    pub accuracy: f64,
    /// Share of target characters typed as multi-character words.
    pub phrase_rate: f64,
    /// 键均速度当量: mean speed equivalent of the run's consecutive key
    /// pairs, unitless; `None` before a second covered key was typed.
    pub equiv_per_key: Option<f64>,
    pub used_ms: u64,
}

/// Counters of the current run.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct SessionInfo {
    pub keys: u64,
    pub backspaces: u64,
    pub enters: u64,
    pub replaces: u64,
    pub phrases: u64,
    pub phrase_chars: u64,
    pub selective: u64,
    pub pauses: u32,
    pub pause_ms: u64,
    pub left: u64,
    pub right: u64,
    /// `100 - |left - right| / (left + right) * 100`; 0 without keys.
    pub balance: f64,
    /// The run's own key histogram, canonical key name → presses.
    pub keys_by_key: BTreeMap<String, u64>,
}

/// Today's practice totals (stored days plus the live run).
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Today {
    pub correct: u64,
    pub wrong: u64,
    /// Characters typed today (stored days plus the live run).
    pub chars: u64,
    /// Characters typed over every stored day.
    pub total_chars: u64,
    /// Days that hold at least one character.
    pub days: u64,
    /// Consecutive practice days ending today.
    pub streak: u64,
    pub backspaces: u64,
    pub enters: u64,
    pub replaces: u64,
    pub phrases: u64,
    pub selective: u64,
    pub left: u64,
    pub right: u64,
    /// Left/right key balance, 0 when no key was pressed.
    pub balance: f64,
    /// Canonical key name → presses today, for the keyboard heat map.
    pub keys: BTreeMap<String, u64>,
}

/// One finished run, as the records table lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub id: u64,
    pub identity: usize,
    pub title: String,
    pub chars: usize,
    pub typed: usize,
    /// Target positions that held a wrong character at some point.
    pub errors: usize,
    pub speed: f64,
    pub keystroke: f64,
    pub code_length: f64,
    pub ideal_length: f64,
    pub accuracy: f64,
    pub phrase_chars: u64,
    pub phrase_rate: f64,
    pub selective: u64,
    pub replaces: u64,
    pub backspaces: u64,
    pub enters: u64,
    pub balance: f64,
    pub left: u64,
    pub right: u64,
    pub keys: u64,
    pub used_ms: u64,
    pub pauses: u32,
    #[serde(default)]
    pub pause_ms: u64,
    #[serde(default)]
    pub equiv_per_key: Option<f64>,
    #[serde(default)]
    pub label: Option<String>,
    pub retry: u32,
    pub finished_secs: i64,
}

/// Everything the app renders after one request.
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub status: &'static str,
    /// Incremented whenever the target or the typed text was reset.
    pub generation: u64,
    pub title: String,
    /// 1-based paragraph number, as the article footer shows it.
    pub identity: usize,
    /// The 段 label quoted by the loaded text's marker line, reported only
    /// while the article is that one 段; the footer shows it as 第x段.
    pub marker_paragraph: Option<String>,
    pub index: usize,
    pub count: usize,
    /// Target characters in the current paragraph.
    pub chars: usize,
    /// Target positions that ever held a wrong character in this run.
    pub wrong_total: usize,
    pub text: String,
    pub input: String,
    pub marks: Vec<MarkRun>,
    pub segments: Vec<Segment>,
    pub hints: Vec<Hint>,
    /// Character offset the article view scrolls to.
    pub focus: usize,
    pub ideal_keys: u64,
    pub ideal_length: Option<f64>,
    /// Whether the paragraph has characters a table can encode at all.
    pub has_coded: bool,
    pub metrics: Metrics,
    pub session: SessionInfo,
    pub today: Today,
    pub truncated: bool,
    pub retry: u32,
    pub criteria: Criteria,
    pub achieved_count: u32,
    pub message: Option<String>,
}

impl Snapshot {
    /// The empty snapshot the app shows before any text is loaded.
    #[must_use]
    pub fn empty(today: Today) -> Self {
        Self {
            status: Status::Empty.id(),
            generation: 0,
            title: String::new(),
            identity: 0,
            marker_paragraph: None,
            index: 0,
            count: 0,
            chars: 0,
            wrong_total: 0,
            text: String::new(),
            input: String::new(),
            marks: Vec::new(),
            segments: Vec::new(),
            hints: Vec::new(),
            focus: 0,
            ideal_keys: 0,
            ideal_length: None,
            has_coded: false,
            metrics: Metrics::default(),
            session: SessionInfo::default(),
            today,
            truncated: false,
            retry: 0,
            criteria: Criteria::default(),
            achieved_count: 0,
            message: None,
        }
    }
}

/// One page of finished-run records, newest first.
#[derive(Debug, Clone, Serialize)]
pub struct RecordPage {
    pub total: usize,
    pub records: Vec<Record>,
}

/// One article 继续发文 can bring back.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProgressItem {
    pub id: u64,
    pub title: String,
    pub index: usize,
    pub count: usize,
    pub done: usize,
    pub updated: i64,
    pub preview: String,
}

/// One book stored under `<config_dir>/articles`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BookItem {
    pub file_name: String,
    pub title: String,
    pub path: String,
    pub total_chars: usize,
    pub paragraph_size: usize,
    pub paragraph_count: usize,
    pub current_paragraph: usize,
    pub current_chars: usize,
    pub updated: i64,
}

/// The JSON answer every practice request carries.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<Snapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_record: Option<Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<RecordPage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Vec<ProgressItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub books: Option<Vec<BookItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub articles_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries: Option<usize>,
    /// Title answer, used by `builtin_text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Plain text answer, used by 分享文章 and `builtin_text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Response {
    #[must_use]
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            ..Self::default()
        }
    }
}

// ---- helpers ----

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn round3(value: f64) -> f64 {
    (value * 1_000.0).round() / 1_000.0
}

/// Canonical key name for the histogram and the finger map: printable ASCII
/// folds to its physical key (shifted symbols to the base key, letters to
/// lowercase), the control keys keep their fixed names.
#[must_use]
pub fn canonical_key(name: &str) -> Option<String> {
    match name {
        "Space" | "space" => return Some("Space".to_string()),
        "Backspace" | "backspace" => return Some("Backspace".to_string()),
        "Enter" | "Return" | "enter" => return Some("Enter".to_string()),
        "Escape" | "esc" => return Some("Escape".to_string()),
        "Tab" | "tab" => return Some("Tab".to_string()),
        "Left" | "Right" | "Up" | "Down" => return Some(name.to_string()),
        _ => {}
    }
    let mut chars = name.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    typing::key_name(ch as u32)
}

/// SplitMix64; the practice generators only need a fast, well-mixed stream.
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as u64);
        Self(nanos ^ u64::from(std::process::id()))
    }

    #[must_use]
    pub fn with_seed(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next() % bound as u64) as usize
    }
}

impl Default for Rng {
    fn default() -> Self {
        Self::new()
    }
}

/// Shuffle the characters but keep every space where it was, so Latin words
/// stay separated and the line still reads as words.
fn shuffle_keeping_spaces(chars: &mut [char], rng: &mut Rng) {
    let positions: Vec<usize> = (0..chars.len())
        .filter(|index| !chars[*index].is_whitespace())
        .collect();
    let mut letters: Vec<char> = positions.iter().map(|index| chars[*index]).collect();
    shuffle_chars(&mut letters, rng);
    for (position, letter) in positions.into_iter().zip(letters) {
        chars[position] = letter;
    }
}

fn shuffle_chars(chars: &mut [char], rng: &mut Rng) {
    for index in (1..chars.len()).rev() {
        let other = rng.below(index + 1);
        chars.swap(index, other);
    }
}

/// Candidate texts for the alphabet / digit drills.
const LOWERCASE: &str = "abcdefghijklmnopqrstuvwxyz";

fn generated_drill(kind: &str, rng: &mut Rng) -> Option<(String, Vec<String>)> {
    let (title, alphabet) = match kind {
        "letters" => ("字母 50 字", LOWERCASE.to_string()),
        "letters_mixed" => (
            "字母大小写 50 字",
            format!("{LOWERCASE}{}", LOWERCASE.to_ascii_uppercase()),
        ),
        "digits" => ("数字 50 字", "0123456789".to_string()),
        "alnum" => ("字母数字混 50 字", format!("{LOWERCASE}{}", "0123456789")),
        _ => return None,
    };
    let chars: Vec<char> = alphabet.chars().collect();
    let mut paragraphs = Vec::with_capacity(DRILL_PARAGRAPHS);
    for _ in 0..DRILL_PARAGRAPHS {
        let mut text = String::with_capacity(DRILL_ALPHABET_CHARS);
        for _ in 0..DRILL_ALPHABET_CHARS {
            text.push(chars[rng.below(chars.len())]);
        }
        paragraphs.push(text);
    }
    Some((title.to_string(), paragraphs))
}

fn builtin_pool(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "front" => Some(("常用单字前500 10字乱序", SINGLE_FRONT_500)),
        "middle" => Some(("常用单字中500 10字乱序", SINGLE_MIDDLE_500)),
        "end" => Some(("常用单字后500 10字乱序", SINGLE_END_500)),
        _ => None,
    }
}

fn builtin_drill(kind: &str, options: LoadOptions, rng: &mut Rng) -> Option<(String, Vec<String>)> {
    let (title, raw) = builtin_pool(kind)?;
    let mut chars: Vec<char> = raw.chars().filter(|ch| !ch.is_whitespace()).collect();
    if chars.is_empty() {
        return None;
    }
    shuffle_chars(&mut chars, rng);
    let step = if options.paragraph_size > 0 {
        options.paragraph_size.clamp(1, 10_000)
    } else {
        DRILL_PARAGRAPH_CHARS
    };
    let paragraphs = chars
        .chunks(step)
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| chunk.iter().collect())
        .collect();
    Some((title.to_string(), paragraphs))
}

fn pick_random_article(
    current_title: Option<&str>,
    rng: &mut Rng,
) -> Option<&'static BuiltinArticle> {
    let list = builtin_articles();
    if list.is_empty() {
        return None;
    }
    if list.len() == 1 {
        return Some(&list[0]);
    }
    let mut idx = rng.below(list.len());
    if current_title == Some(list[idx].title.as_str()) {
        idx = (idx + 1) % list.len();
    }
    Some(&list[idx])
}

fn normalize_book_chars(text: &str, options: LoadOptions) -> Vec<char> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<String> = normalized
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    join_normalized_blocks(&lines, options).chars().collect()
}

fn build_book_paragraphs(chars: &[char], paragraph_size: usize, shuffle_all: bool) -> Vec<String> {
    let mut buf = chars.to_vec();
    if shuffle_all {
        let mut rng = Rng::new();
        shuffle_chars(&mut buf, &mut rng);
    }
    let step = paragraph_size.clamp(1, 10_000);
    buf.chunks(step)
        .filter(|chunk| !chunk.is_empty())
        .take(MAX_BOOK_PARAGRAPHS)
        .map(|chunk| chunk.iter().collect())
        .collect()
}

fn sanitize_book_filename(title: &str) -> String {
    let stem = title.trim();
    let stem = stem
        .strip_suffix(".txt")
        .or_else(|| stem.strip_suffix(".TXT"))
        .unwrap_or(stem);
    let mut clean: String = stem
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                || ch.is_control()
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    clean = clean.trim_matches(|ch: char| ch == '.' || ch.is_whitespace()).to_string();
    if clean.is_empty() {
        clean = "未命名书籍".to_string();
    }
    clean
}

fn is_valid_book_filename(file_name: &str) -> bool {
    !file_name.is_empty()
        && !file_name.contains('/')
        && !file_name.contains('\\')
        && !file_name.contains("..")
        && file_name.ends_with(".txt")
}

// ---- session ----

/// One typing run over the current paragraph. The struct owns every piece of
/// state a run needs; the shell only forwards keys and the editor's text and
/// renders the returned [`Snapshot`].
pub struct PracticeSession {
    article: Option<Article>,
    /// Current paragraph, zero-based.
    index: usize,
    /// Paragraphs that already reached an exact match.
    done: Vec<bool>,
    /// Bumped on every reset so the shell knows when to clear the editor.
    generation: u64,
    status: Status,
    input: Vec<char>,
    /// Target positions that once held a wrong character.
    ever_wrong: Vec<bool>,
    metrics: SessionInfo,
    start: Option<Instant>,
    elapsed: Duration,
    pause_start: Option<Instant>,
    retry: u32,
    achieved_count: u32,
    message: Option<String>,
    ideal: Option<Ideal>,
    /// Whether the ideal path was computed for the current paragraph.
    ideal_valid: bool,
    /// Whether the paragraph holds any character the table can encode.
    has_coded: bool,
    /// A deletion is waiting for the retype that makes it a 回改.
    pending_replace: bool,
    /// 键均速度当量 over the run's consecutive keys (SPEC_MACOS §6).
    equiv: EquivChain,
    /// The run is closed and its counters are folded into the day already.
    settled: bool,
    /// Drills are disposable: they never enter 继续发文.
    ephemeral: bool,
    /// Backed by a book file under `<config_dir>/articles`.
    book_file: Option<String>,
    /// Paragraph size when backed by a book file.
    book_paragraph_size: usize,
}

impl Default for PracticeSession {
    fn default() -> Self {
        Self::new()
    }
}

impl PracticeSession {
    #[must_use]
    pub fn new() -> Self {
        Self {
            article: None,
            index: 0,
            done: Vec::new(),
            generation: 0,
            status: Status::Empty,
            input: Vec::new(),
            ever_wrong: Vec::new(),
            metrics: SessionInfo::default(),
            start: None,
            elapsed: Duration::ZERO,
            pause_start: None,
            retry: 0,
            achieved_count: 0,
            message: None,
            ideal: None,
            ideal_valid: false,
            has_coded: false,
            pending_replace: false,
            equiv: EquivChain::default(),
            settled: false,
            ephemeral: false,
            book_file: None,
            book_paragraph_size: 0,
        }
    }

    fn target_text(&self) -> &str {
        self.article
            .as_ref()
            .and_then(|article| article.paragraphs.get(self.index))
            .map_or("", String::as_str)
    }

    fn target_chars(&self) -> Vec<char> {
        self.target_text().chars().collect()
    }

    /// Replace the article and start at `index` (clamped).
    pub fn load(&mut self, article: Article, index: usize) {
        self.index = index.min(article.paragraphs.len().saturating_sub(1));
        self.done = vec![false; article.paragraphs.len()];
        self.article = Some(article);
        self.ephemeral = false;
        self.book_file = None;
        self.book_paragraph_size = 0;
        self.achieved_count = 0;
        self.reset_run();
        self.generation += 1;
    }

    /// Load a book backed by `<articles_dir>/<file_name>`.
    pub fn load_book(
        &mut self,
        file_name: String,
        paragraph_size: usize,
        article: Article,
        index: usize,
    ) {
        self.load(article, index);
        self.book_file = Some(file_name);
        self.book_paragraph_size = paragraph_size;
    }

    /// Restore a stored article at its saved paragraph, keeping 完成 marks.
    pub fn restore(&mut self, progress: ArticleProgress, paragraphs: Vec<String>) {
        let article = Article {
            title: progress.title,
            paragraphs,
            truncated: false,
            marker_paragraph: None,
        };
        self.index = progress
            .index
            .min(article.paragraphs.len().saturating_sub(1));
        self.done = if progress.done.len() == article.paragraphs.len() {
            progress.done
        } else {
            vec![false; article.paragraphs.len()]
        };
        self.article = Some(article);
        self.ephemeral = false;
        self.book_file = progress.book_file;
        self.book_paragraph_size = progress.paragraph_size;
        self.achieved_count = 0;
        self.reset_run();
        self.generation += 1;
    }

    /// Load ready-made paragraphs (drills) without normalization. Drills are
    /// disposable and stay out of 继续发文.
    pub fn load_paragraphs(&mut self, title: String, paragraphs: Vec<String>) {
        let article = Article {
            title,
            paragraphs,
            truncated: false,
            marker_paragraph: None,
        };
        self.load(article, 0);
        self.ephemeral = true;
    }

    /// Reset the run counters and clock, keeping the article, 完成 marks and
    /// current paragraph pass count.
    fn reset_run(&mut self) {
        self.status = if self
            .article
            .as_ref()
            .is_some_and(|a| !a.paragraphs.is_empty())
        {
            Status::Ready
        } else {
            Status::Empty
        };
        self.input.clear();
        let chars = self.target_chars().len();
        self.ever_wrong = vec![false; chars];
        self.metrics = SessionInfo::default();
        self.start = None;
        self.elapsed = Duration::ZERO;
        self.pause_start = None;
        self.retry = 0;
        self.message = None;
        self.ideal = None;
        self.ideal_valid = false;
        self.pending_replace = false;
        self.equiv.clear();
        self.settled = false;
    }

    /// Drop the current run and start the same paragraph again.
    pub fn retry(&mut self) {
        let retry = self.retry;
        self.reset_run();
        self.retry = retry.saturating_add(1);
        self.generation += 1;
    }

    /// Move one paragraph on, or off the end. Returns whether it moved.
    pub fn next(&mut self) -> bool {
        if !self.has_article() {
            return false;
        }
        let Some(article) = self.article.as_ref() else {
            return false;
        };
        if self.index + 1 >= article.paragraphs.len() {
            self.message = Some("已是最后一段".to_string());
            return false;
        }
        self.index += 1;
        self.achieved_count = 0;
        self.reset_run();
        self.generation += 1;
        true
    }

    /// Move one paragraph back. Returns whether it moved.
    pub fn previous(&mut self) -> bool {
        if !self.has_article() {
            return false;
        }
        if self.index == 0 {
            self.message = Some("已是第一段".to_string());
            return false;
        }
        self.index -= 1;
        self.achieved_count = 0;
        self.reset_run();
        self.generation += 1;
        true
    }

    /// Jump to one paragraph (clamped). Returns whether the index changed.
    pub fn goto(&mut self, index: usize) -> bool {
        let Some(article) = self.article.as_ref() else {
            return false;
        };
        let index = index.min(article.paragraphs.len().saturating_sub(1));
        if index == self.index {
            return false;
        }
        self.index = index;
        self.achieved_count = 0;
        self.reset_run();
        self.generation += 1;
        true
    }

    /// Shuffle the current paragraph's characters and restart it.
    pub fn shuffle(&mut self) {
        self.shuffle_current_paragraph();
        self.reset_run();
        self.generation += 1;
    }

    fn shuffle_current_paragraph(&mut self) {
        let Some(article) = self.article.as_mut() else {
            return;
        };
        let Some(paragraph) = article.paragraphs.get_mut(self.index) else {
            return;
        };
        let mut chars: Vec<char> = paragraph.chars().collect();
        let mut rng = Rng::new();
        shuffle_keeping_spaces(&mut chars, &mut rng);
        *paragraph = chars.into_iter().collect();
    }

    /// Whether a text is loaded at all.
    #[must_use]
    pub fn has_article(&self) -> bool {
        self.article
            .as_ref()
            .is_some_and(|article| !article.paragraphs.is_empty())
    }

    /// The current article, for progress saving.
    #[must_use]
    pub fn article(&self) -> Option<&Article> {
        self.article.as_ref()
    }

    #[must_use]
    pub fn index(&self) -> usize {
        self.index
    }

    #[must_use]
    pub fn done(&self) -> &[bool] {
        &self.done
    }

    /// Drills stay out of 继续发文.
    #[must_use]
    pub fn is_ephemeral(&self) -> bool {
        self.ephemeral
    }

    /// Recompute the ideal path after a dictionary was configured.
    pub fn invalidate_ideal(&mut self) {
        self.ideal_valid = false;
        self.ideal = None;
    }

    pub fn refresh_ideal(&mut self, dict: Option<&Dictionary>, max_code: usize) {
        if self.ideal_valid {
            return;
        }
        self.ideal_valid = true;
        let text = self.target_text().to_string();
        let coded = text.chars().any(is_coded_char);
        self.has_coded = coded;
        self.ideal = dict.and_then(|dict| {
            (!text.is_empty() && coded).then(|| ideal_codes(&text, dict, max_code))
        });
    }

    /// Forward one key press. `composing` reports whether the input method
    /// was composing when the key was delivered, which is what makes a digit
    /// a candidate selection rather than literal text.
    pub fn press_key(&mut self, name: &str, composing: bool) {
        if self.status == Status::Empty || self.status == Status::Finished {
            return;
        }
        let Some(key) = canonical_key(name) else {
            return;
        };
        let now = Instant::now();
        self.metrics.keys += 1;
        *self.metrics.keys_by_key.entry(key.clone()).or_insert(0) += 1;
        self.equiv.extend_key(&key);
        if key == "Backspace" {
            if !composing {
                self.metrics.backspaces += 1;
            }
        } else if key == "Enter" && !composing {
            self.metrics.enters += 1;
        }
        if let Some(finger) = Finger::of(&key) {
            match finger.hand() {
                "left" => self.metrics.left += 1,
                "right" => self.metrics.right += 1,
                _ => {}
            }
        }
        if composing && key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && key != "0" {
            self.metrics.selective += 1;
        }
        if self.status == Status::Ready {
            self.status = Status::Running;
            self.start = Some(now);
        } else if self.status == Status::Paused {
            // The shell resumes on focus; a key arriving first still counts
            // as activity, so the run continues instead of swallowing it.
            self.resume();
        }
        self.metrics.balance = balance_of(self.metrics.left, self.metrics.right);
    }

    /// Pause the clock; elapsed time keeps only the active stretches.
    pub fn pause(&mut self) {
        if self.status != Status::Running {
            return;
        }
        if let Some(start) = self.start.take() {
            self.elapsed += start.elapsed();
        }
        self.pause_start = Some(Instant::now());
        self.status = Status::Paused;
        self.metrics.pauses += 1;
    }

    /// Resume a paused run.
    pub fn resume(&mut self) {
        if self.status != Status::Paused {
            return;
        }
        if let Some(pause_start) = self.pause_start.take() {
            self.metrics.pause_ms += pause_start.elapsed().as_millis() as u64;
        }
        self.status = if self.input.is_empty() {
            Status::Ready
        } else {
            Status::Running
        };
        self.start = (self.status == Status::Running).then(Instant::now);
    }

    /// The active time so far, pauses excluded.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        let live = self.start.map_or(Duration::ZERO, |start| start.elapsed());
        self.elapsed + live
    }

    /// Replace the typed text with the editor's content. The shell calls this
    /// after every change, including undo and IME commits.
    pub fn sync_text(
        &mut self,
        text: &str,
        store: &PracticeStore,
        criteria: Criteria,
    ) -> Option<Record> {
        if self.status == Status::Empty || self.status == Status::Finished {
            return None;
        }
        let mut new: Vec<char> = text.chars().collect();
        new.truncate(MAX_INPUT_CHARS);
        if new == self.input {
            return None;
        }
        let target = self.target_chars();
        let old = std::mem::replace(&mut self.input, new);

        let mut prefix = 0;
        while prefix < old.len() && prefix < self.input.len() && old[prefix] == self.input[prefix] {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old.len() - prefix
            && suffix < self.input.len() - prefix
            && old[old.len() - 1 - suffix] == self.input[self.input.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let removed = &old[prefix..old.len() - suffix];
        let inserted = &self.input[prefix..self.input.len() - suffix];

        if !inserted.is_empty() {
            let typed = inserted.iter().filter(|ch| !ch.is_whitespace()).count();
            if typed > 1 {
                self.metrics.phrases += 1;
                self.metrics.phrase_chars += typed as u64;
            }
        }
        // 回改 is a correction: a deletion only counts once something is
        // typed over it. A plain backspace stays a 退格.
        if !removed.is_empty() {
            self.pending_replace = true;
        }
        if !inserted.is_empty() && self.pending_replace {
            self.metrics.replaces += 1;
            self.pending_replace = false;
        }

        for (position, ch) in self.input.iter().enumerate() {
            if position < target.len() && *ch != target[position] {
                if let Some(flag) = self.ever_wrong.get_mut(position) {
                    *flag = true;
                }
            }
        }

        if self.status == Status::Ready {
            self.status = Status::Running;
            self.start = Some(Instant::now());
        } else if self.status == Status::Paused {
            self.resume();
        }

        if self.is_complete() {
            let record = self.settle(store);
            if let Some(ref record) = record {
                if criteria.enabled {
                    self.apply_criteria(criteria, record, store);
                }
            }
            return record;
        }
        None
    }

    fn apply_criteria(&mut self, criteria: Criteria, record: &Record, store: &PracticeStore) {
        let passed = record.speed >= criteria.speed
            && record.keystroke >= criteria.keystroke
            && record.accuracy >= criteria.accuracy;
        if passed {
            self.achieved_count = self.achieved_count.saturating_add(1);
            if self.achieved_count >= criteria.target_count {
                self.achieved_count = 0;
                let total = self.article.as_ref().map_or(0, |a| a.paragraphs.len());
                if self.index + 1 < total {
                    self.index += 1;
                    self.reset_run();
                    self.generation += 1;
                    self.save_article_state(store);
                    self.message = Some("本段达标，已进入下一段".to_string());
                } else {
                    self.message = Some("恭喜！全部段落已达标完成".to_string());
                }
            } else {
                let prefix = format!("本段达标 {}/{} 次", self.achieved_count, criteria.target_count);
                match criteria.action {
                    CriteriaAction::Random => {
                        self.shuffle_current_paragraph();
                        self.reset_run();
                        self.generation += 1;
                        self.message = Some(format!("{prefix}，已乱序继续"));
                    }
                    CriteriaAction::Retry => {
                        self.reset_run();
                        self.generation += 1;
                        self.message = Some(format!("{prefix}，请继续跟打"));
                    }
                    CriteriaAction::Noop => {
                        self.message = Some(prefix);
                    }
                }
            }
            return;
        }

        let mut misses = Vec::new();
        if record.speed < criteria.speed {
            misses.push("速度");
        }
        if record.keystroke < criteria.keystroke {
            misses.push("击键");
        }
        if record.accuracy < criteria.accuracy {
            misses.push("键准");
        }
        let reasons = misses.join("、");
        let retry = self.retry;
        match criteria.action {
            CriteriaAction::Random => {
                self.shuffle_current_paragraph();
                self.reset_run();
                self.retry = retry.saturating_add(1);
                self.generation += 1;
                self.message = Some(format!("未达标（{reasons}），已乱序重打"));
            }
            CriteriaAction::Retry => {
                self.reset_run();
                self.retry = retry.saturating_add(1);
                self.generation += 1;
                self.message = Some(format!("未达标（{reasons}），已重打"));
            }
            CriteriaAction::Noop => {
                self.message = Some(format!("未达标（{reasons}）"));
            }
        }
    }

    fn save_article_state(&self, store: &PracticeStore) {
        if self.ephemeral {
            return;
        }
        if let Some(article) = self.article.as_ref() {
            if !article.paragraphs.is_empty() {
                store.save_progress(
                    article,
                    self.index,
                    &self.done,
                    self.book_file.as_deref(),
                    self.book_paragraph_size,
                );
            }
        }
        if let Some(file_name) = self.book_file.as_deref() {
            store.update_book_progress(file_name, self.index);
        }
        let _ = store.save();
    }

    fn is_complete(&self) -> bool {
        let target = self.target_chars();
        !target.is_empty() && self.input.len() == target.len() && self.input == target
    }

    /// Correct positions never mistyped, and positions ever mistyped.
    #[must_use]
    pub fn live_counts(&self) -> (u64, u64) {
        let target = self.target_chars();
        let wrong = self.ever_wrong.iter().filter(|flag| **flag).count() as u64;
        let correct = self
            .input
            .iter()
            .enumerate()
            .filter(|(index, ch)| {
                target.get(*index) == Some(ch)
                    && !self.ever_wrong.get(*index).copied().unwrap_or(false)
            })
            .count() as u64;
        (correct, wrong)
    }

    /// Close the run: stop the clock, store the record and the day counters.
    fn settle(&mut self, store: &PracticeStore) -> Option<Record> {
        if self.status == Status::Finished || self.settled || !self.has_article() {
            return None;
        }
        self.settled = true;
        if let Some(start) = self.start.take() {
            self.elapsed += start.elapsed();
        }
        if let Some(pause_start) = self.pause_start.take() {
            self.metrics.pause_ms += pause_start.elapsed().as_millis() as u64;
        }
        self.status = Status::Finished;
        if let Some(flag) = self.done.get_mut(self.index) {
            *flag = true;
        }
        let (correct, wrong) = self.live_counts();
        let record = self.build_record(store.next_serial(), wrong);
        store.push_record(record.clone());
        store.fold_session(&typing::today().key(), &self.metrics, correct, wrong);
        if !self.ephemeral {
            if let Some(article) = self.article.as_ref() {
                store.save_progress(
                    article,
                    self.index,
                    &self.done,
                    self.book_file.as_deref(),
                    self.book_paragraph_size,
                );
            }
            if let Some(file_name) = self.book_file.as_deref() {
                store.update_book_progress(file_name, self.index);
            }
        }
        if let Err(e) = store.save() {
            self.message = Some(format!("成绩保存失败：{e}"));
        }
        Some(record)
    }

    fn build_record(&self, id: u64, errors: u64) -> Record {
        let chars = self.target_chars().len();
        let metrics = self.metrics_view();
        let label = self
            .article
            .as_ref()
            .filter(|a| a.paragraphs.len() == 1)
            .and_then(|a| a.marker_paragraph.clone());
        Record {
            id,
            identity: self.index + 1,
            title: self
                .article
                .as_ref()
                .map_or_else(String::new, |a| a.title.clone()),
            chars,
            typed: self.input.len(),
            errors: errors as usize,
            speed: metrics.speed,
            keystroke: metrics.keystroke,
            code_length: metrics.code_length,
            ideal_length: metrics.ideal_length.unwrap_or(0.0),
            accuracy: metrics.accuracy,
            phrase_chars: self.metrics.phrase_chars,
            phrase_rate: metrics.phrase_rate,
            selective: self.metrics.selective,
            replaces: self.metrics.replaces,
            backspaces: self.metrics.backspaces,
            enters: self.metrics.enters,
            balance: self.metrics.balance,
            left: self.metrics.left,
            right: self.metrics.right,
            keys: self.metrics.keys,
            used_ms: self.elapsed().as_millis() as u64,
            pauses: self.metrics.pauses,
            pause_ms: self.metrics.pause_ms,
            equiv_per_key: metrics.equiv_per_key,
            label,
            retry: self.retry,
            finished_secs: now_secs(),
        }
    }

    /// The live numbers of the run.
    #[must_use]
    pub fn metrics_view(&self) -> Metrics {
        let chars = self.target_chars().len();
        let typed = self.input.len();
        let (_, wrong) = self.live_counts();
        let millis = self.elapsed().as_millis() as u64;
        let minutes = millis as f64 / 60_000.0;
        let seconds = millis as f64 / 1_000.0;
        let clean = (typed as u64).saturating_sub(wrong);
        let speed = if minutes > 0.0 {
            (clean as f64 / minutes).min(999.99)
        } else {
            0.0
        };
        let keystroke = if seconds > 0.0 {
            (self.metrics.keys as f64 / seconds).min(99.99)
        } else {
            0.0
        };
        let code_length = if typed > 0 {
            self.metrics.keys as f64 / typed as f64
        } else {
            0.0
        };
        let ideal_length = self
            .ideal
            .as_ref()
            .filter(|_| chars > 0)
            .map(|ideal| ideal.keys as f64 / chars as f64);
        let accuracy = if self.metrics.keys > 0 {
            self.metrics.keys.saturating_sub(self.metrics.backspaces) as f64
                / self.metrics.keys as f64
                * 100.0
        } else {
            0.0
        };
        let phrase_rate = if typed > 0 {
            self.metrics.phrase_chars as f64 / typed as f64 * 100.0
        } else {
            0.0
        };
        let equiv_per_key = self.equiv.mean().map(round3);
        Metrics {
            typed,
            errors: wrong as usize,
            speed: round2(speed),
            keystroke: round2(keystroke),
            code_length: round2(code_length),
            ideal_length: ideal_length.map(round2),
            accuracy: round2(accuracy),
            phrase_rate: round2(phrase_rate),
            equiv_per_key,
            used_ms: millis,
        }
    }

    /// Display runs of the target: typed-correct, typed-wrong, the character
    /// under the caret, and the rest.
    fn marks(&self, target: &[char]) -> Vec<MarkRun> {
        let mut runs: Vec<MarkRun> = Vec::new();
        let focus = self.input.len();
        for (index, _) in target.iter().enumerate() {
            let kind = if index < self.input.len() {
                if self.input[index] == target[index] {
                    "correct"
                } else {
                    "wrong"
                }
            } else if index == focus && self.status != Status::Finished {
                "current"
            } else {
                "pending"
            };
            match runs.last_mut() {
                Some(run) if run.kind == kind => run.end = index + 1,
                _ => runs.push(MarkRun {
                    start: index,
                    end: index + 1,
                    kind,
                }),
            }
        }
        runs
    }

    /// The next few words and their codes, starting at the caret.
    fn hints(&self, target: &[char]) -> Vec<Hint> {
        let Some(ideal) = self.ideal.as_ref() else {
            return Vec::new();
        };
        let focus = self.input.len().min(target.len());
        ideal
            .segments
            .iter()
            // Only real table spellings fill the hint list: a punctuation
            // mark typed with its plain key (`.`, `,`) is already visible in
            // the article and would push the words out of the panel.
            .filter(|segment| {
                segment.end > focus && segment.code.chars().all(|ch| ch.is_ascii_alphanumeric())
            })
            .take(HINT_WORDS)
            .map(|segment| Hint {
                text: target[segment.start..segment.end].iter().collect(),
                code: segment.code.clone(),
                select: segment.select,
                codes: segment.codes.clone(),
                display: segment.display.clone(),
            })
            .collect()
    }

    /// Everything the app renders after one request.
    #[must_use]
    pub fn snapshot(&self, store: &PracticeStore) -> Snapshot {
        let target = self.target_chars();
        let article = self.article.as_ref();
        let (correct, wrong) = self.live_counts();
        let metrics = self.metrics_view();
        // A settled run already lives in the day's counters; passing its
        // totals again would double count today.
        let day_info = if self.settled {
            SessionInfo::default()
        } else {
            self.metrics.clone()
        };
        let day_live = if self.settled {
            (0, 0)
        } else {
            (correct, wrong)
        };
        let ideal_keys = self.ideal.as_ref().map_or(0, |ideal| ideal.keys);
        let mut session = self.metrics.clone();
        if self.status == Status::Paused {
            session.pause_ms += self
                .pause_start
                .map_or(0, |ps| ps.elapsed().as_millis() as u64);
        }
        Snapshot {
            status: self.status.id(),
            generation: self.generation,
            title: article.map_or_else(String::new, |a| a.title.clone()),
            identity: if article.is_some() { self.index + 1 } else { 0 },
            marker_paragraph: article
                .filter(|a| a.paragraphs.len() == 1)
                .and_then(|a| a.marker_paragraph.clone()),
            index: self.index,
            count: article.map_or(0, |a| a.paragraphs.len()),
            chars: target.len(),
            wrong_total: wrong as usize,
            text: self.target_text().to_string(),
            input: self.input.iter().collect(),
            marks: self.marks(&target),
            segments: self
                .ideal
                .as_ref()
                .map_or_else(Vec::new, |ideal| ideal.segments.clone()),
            hints: self.hints(&target),
            focus: self.input.len().min(target.len()),
            ideal_keys,
            ideal_length: metrics.ideal_length,
            has_coded: self.has_coded,
            metrics,
            session,
            today: store.today(&day_info, day_live.0, day_live.1),
            truncated: article.is_some_and(|a| a.truncated),
            retry: self.retry,
            criteria: store.criteria(),
            achieved_count: self.achieved_count,
            message: self.message.clone(),
        }
    }
}

/// The article the app opens with: a short guide that doubles as practice
/// text.
#[must_use]
pub fn welcome_article() -> Article {
    let paragraphs = vec![
        "欢迎使用嗨跟打器。照着上面的文字把它打一遍：第一次按键开始计时，打错的字会标成红色，改对以后仍然计入错字。".to_string(),
        "左侧记录今天的对错、总字与各项改正次数，下方表格保存每一段完成的成绩。右侧列出接下来几个词的编码，键均速度当量按本段连续击键实时刷新。".to_string(),
        "按 F3 重打本段，Ctrl+U 与 Ctrl+P 换段，Ctrl+L 打乱本段字序。Esc 暂停计时，回车继续。".to_string(),
        "要用自己的稿子，点右上角状态菜单里的导入项，或者直接把文字粘贴进输入框上方。段落会按空行切开，过长的段落自动在标点处再分。".to_string(),
        "准备好了就开始吧。速度不是全部，稳定和准头更值得留意。".to_string(),
    ];
    Article {
        title: "开始跟打".to_string(),
        paragraphs,
        truncated: false,
        marker_paragraph: None,
    }
}

// ---- host ----

/// One request from the shell. Every variant answers with a [`Response`].
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    /// Install the shape table and the scheme kind; called once at startup.
    Configure {
        #[serde(default)]
        table: Option<String>,
        #[serde(default)]
        kind: Option<u8>,
        /// The scheme's declared code length (`max_code`); a 形码 scheme's
        /// shorter codes are then space-padded in cost and display.
        #[serde(default)]
        max_code: Option<usize>,
    },
    /// Render the current state.
    State,
    /// Load a text as a new article.
    Load {
        #[serde(default)]
        title: Option<String>,
        text: String,
        #[serde(default)]
        options: LoadOptions,
    },
    /// Load the built-in guide.
    Welcome,
    /// One forwarded key.
    Key {
        name: String,
        #[serde(default)]
        composing: bool,
    },
    /// The editor's text after a change.
    Text {
        text: String,
    },
    Pause,
    Resume,
    Retry,
    Next,
    Previous,
    Goto {
        index: usize,
    },
    Shuffle,
    /// A built-in drill or random article.
    Drill {
        kind: String,
        #[serde(default)]
        options: LoadOptions,
    },
    /// Return raw built-in text/title for previewing before loading.
    BuiltinText {
        kind: String,
    },
    /// Update and persist practice criteria.
    SetCriteria {
        criteria: Criteria,
    },
    /// List books stored in `<config_dir>/articles`.
    Books,
    /// Save a UTF-8 text book into `<config_dir>/articles`.
    UploadBook {
        title: String,
        text: String,
        #[serde(default)]
        paragraph_size: Option<usize>,
    },
    /// Update book paragraph size or starting paragraph.
    UpdateBook {
        file_name: String,
        #[serde(default)]
        paragraph_size: Option<usize>,
        #[serde(default)]
        start_paragraph: Option<usize>,
    },
    /// Delete a book file and its saved metadata.
    DeleteBook {
        file_name: String,
    },
    /// Start practicing a stored book.
    StartBook {
        file_name: String,
        #[serde(default)]
        paragraph_size: Option<usize>,
        #[serde(default)]
        start_paragraph: Option<usize>,
        #[serde(default)]
        shuffle_all: bool,
        #[serde(default)]
        options: LoadOptions,
    },
    Records {
        #[serde(default)]
        offset: usize,
        #[serde(default = "default_page_size")]
        limit: usize,
    },
    DeleteRecord {
        id: u64,
    },
    Progress,
    ResumeProgress {
        id: u64,
    },
    /// The loaded article as plain text, for copying.
    Share,
    Save,
    Close,
}

fn default_page_size() -> usize {
    10
}

struct HostState {
    session: PracticeSession,
    store: PracticeStore,
    dict: Option<Arc<Dictionary>>,
    /// The table file behind `dict`, reported for diagnostics.
    table: Option<String>,
    /// Scheme code type: hints are only meaningful for shape tables.
    kind: u8,
    /// The scheme's declared code length (`max_code`); only 形码 schemes
    /// (kind 2) use it, and only when it is above zero.
    max_code: usize,
}

impl HostState {
    /// Bring the ideal path and the day counters up to date after a request
    /// that changed the target or the input.
    fn settle(&mut self) {
        let dict = self.dict.as_deref();
        let max_code = if self.kind == 2 { self.max_code } else { 0 };
        self.session.refresh_ideal(dict, max_code);
    }

    fn snapshot(&mut self) -> Snapshot {
        self.settle();
        self.session.snapshot(&self.store)
    }

    fn answer(&mut self) -> Response {
        Response {
            ok: true,
            state: Some(self.snapshot()),
            ..Response::default()
        }
    }

    /// Persist the article and its position.
    fn remember_article(&mut self) {
        self.session.save_article_state(&self.store);
    }
}

/// The practice API behind one JSON entry point: the shell hands every
/// request here and renders the answer.
pub struct PracticeHost {
    inner: Mutex<HostState>,
}

impl std::fmt::Debug for PracticeHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PracticeHost").finish_non_exhaustive()
    }
}

impl PracticeHost {
    #[must_use]
    pub fn new(store: PracticeStore) -> Self {
        Self {
            inner: Mutex::new(HostState {
                session: PracticeSession::new(),
                store,
                dict: None,
                table: None,
                kind: 2,
                max_code: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HostState> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Flush the practice image (records, day counters, article progress).
    pub fn save(&self) -> Result<(), String> {
        self.lock().store.save()
    }

    /// Handle one JSON request and return the JSON answer. Malformed input
    /// answers `{"ok":false,"error":…}` rather than panicking.
    #[must_use]
    pub fn handle(&self, json: &str) -> String {
        let request = match serde_json::from_str::<Request>(json) {
            Ok(request) => request,
            Err(e) => return serialize(&Response::failure(format!("请求无效：{e}"))),
        };
        let response = self.dispatch(request);
        serialize(&response)
    }

    fn dispatch(&self, request: Request) -> Response {
        let mut state = self.lock();
        match request {
            Request::Configure {
                table,
                kind,
                max_code,
            } => {
                if let Some(kind) = kind {
                    state.kind = kind;
                }
                if let Some(max_code) = max_code {
                    state.max_code = max_code;
                }
                if state.kind <= 1 {
                    // 全拼 / 双拼: no shape table, so no codes to hint.
                    state.dict = None;
                    state.table = None;
                } else if let Some(path) = table {
                    match load_shape_table(&path) {
                        Ok(dict) => {
                            state.dict = Some(Arc::new(dict));
                            state.table = Some(path);
                        }
                        Err(e) => return Response::failure(format!("码表读取失败：{e}")),
                    }
                }
                state.session.invalidate_ideal();
                let entries = state.dict.as_ref().map(|dict| dict.entry_count());
                let table = state.table.clone();
                let mut response = state.answer();
                response.entries = entries;
                response.table = table;
                response
            }
            Request::State => state.answer(),
            Request::Load {
                title,
                text,
                options,
            } => {
                if text.trim().is_empty() {
                    return Response::failure("文本是空的");
                }
                let article = prepare(title.as_deref(), &text, options);
                if article.paragraphs.is_empty() {
                    return Response::failure("文本里没有可练习的字符");
                }
                state.session.load(article, options.index);
                state.remember_article();
                state.session.invalidate_ideal();
                state.answer()
            }
            Request::Welcome => {
                state.session.load(welcome_article(), 0);
                state.answer()
            }
            Request::Key { name, composing } => {
                state.session.press_key(&name, composing);
                state.answer()
            }
            Request::Text { text } => {
                let criteria = state.store.criteria();
                let finished_record = {
                    let HostState { session, store, .. } = &mut *state;
                    session.sync_text(&text, store, criteria)
                };
                let mut response = state.answer();
                response.finished_record = finished_record;
                response
            }
            Request::Pause => {
                state.session.pause();
                state.answer()
            }
            Request::Resume => {
                state.session.resume();
                state.answer()
            }
            Request::Retry => {
                state.session.retry();
                state.answer()
            }
            Request::Next => {
                state.session.next();
                state.remember_article();
                state.answer()
            }
            Request::Previous => {
                state.session.previous();
                state.remember_article();
                state.answer()
            }
            Request::Goto { index } => {
                state.session.goto(index);
                state.remember_article();
                state.answer()
            }
            Request::Shuffle => {
                state.session.shuffle();
                state.remember_article();
                state.answer()
            }
            Request::Drill { kind, options } => {
                let mut rng = Rng::new();
                if kind == "random_article" {
                    let current_title = state.session.article().map(|a| a.title.as_str());
                    let Some(picked) = pick_random_article(current_title, &mut rng) else {
                        return Response::failure("内置文章库为空");
                    };
                    let article = prepare(Some(&picked.title), &picked.content, options);
                    if article.paragraphs.is_empty() {
                        return Response::failure("这篇文章没有可练习的字符");
                    }
                    state.session.load(article, options.index);
                    state.remember_article();
                    state.session.invalidate_ideal();
                    return state.answer();
                }
                let drill = generated_drill(&kind, &mut rng)
                    .or_else(|| builtin_drill(&kind, options, &mut rng));
                let Some((title, paragraphs)) = drill else {
                    return Response::failure("未知的练习类型");
                };
                state.session.load_paragraphs(title, paragraphs);
                if options.index > 0 {
                    state.session.goto(options.index);
                }
                state.session.invalidate_ideal();
                state.answer()
            }
            Request::BuiltinText { kind } => {
                let mut rng = Rng::new();
                if kind == "random_article" {
                    let current_title = state.session.article().map(|a| a.title.as_str());
                    let Some(picked) = pick_random_article(current_title, &mut rng) else {
                        return Response::failure("内置文章库为空");
                    };
                    return Response {
                        ok: true,
                        title: Some(picked.title.clone()),
                        text: Some(picked.content.clone()),
                        ..Response::default()
                    };
                }
                let Some((title, raw)) = builtin_pool(&kind) else {
                    return Response::failure("未知的内置练习类型");
                };
                Response {
                    ok: true,
                    title: Some(title.to_string()),
                    text: Some(raw.trim().to_string()),
                    ..Response::default()
                }
            }
            Request::SetCriteria { criteria } => {
                state.store.set_criteria(criteria);
                if let Err(e) = state.store.save() {
                    return Response::failure(format!("保存指标设置失败：{e}"));
                }
                state.answer()
            }
            Request::Books => match state.store.list_books() {
                Ok(books) => Response {
                    ok: true,
                    books: Some(books),
                    articles_dir: state.store.articles_dir_string(),
                    ..Response::default()
                },
                Err(e) => Response::failure(e),
            },
            Request::UploadBook {
                title,
                text,
                paragraph_size,
            } => {
                if let Err(e) = state.store.upload_book(&title, &text, paragraph_size) {
                    return Response::failure(e);
                }
                match state.store.list_books() {
                    Ok(books) => Response {
                        ok: true,
                        books: Some(books),
                        articles_dir: state.store.articles_dir_string(),
                        ..Response::default()
                    },
                    Err(e) => Response::failure(e),
                }
            }
            Request::UpdateBook {
                file_name,
                paragraph_size,
                start_paragraph,
            } => {
                if let Err(e) = state
                    .store
                    .update_book(&file_name, paragraph_size, start_paragraph)
                {
                    return Response::failure(e);
                }
                match state.store.list_books() {
                    Ok(books) => Response {
                        ok: true,
                        books: Some(books),
                        articles_dir: state.store.articles_dir_string(),
                        ..Response::default()
                    },
                    Err(e) => Response::failure(e),
                }
            }
            Request::DeleteBook { file_name } => match state.store.delete_book(&file_name) {
                Ok(books) => Response {
                    ok: true,
                    books: Some(books),
                    articles_dir: state.store.articles_dir_string(),
                    ..Response::default()
                },
                Err(e) => Response::failure(e),
            },
            Request::StartBook {
                file_name,
                paragraph_size,
                start_paragraph,
                shuffle_all,
                options,
            } => {
                match state.store.read_book_for_start(
                    &file_name,
                    paragraph_size,
                    start_paragraph,
                    shuffle_all,
                    options,
                ) {
                    Ok((psize, start_idx, article)) => {
                        state
                            .session
                            .load_book(file_name, psize, article, start_idx);
                        state.remember_article();
                        state.session.invalidate_ideal();
                        state.answer()
                    }
                    Err(e) => Response::failure(e),
                }
            }
            Request::Records { offset, limit } => {
                let page = state.store.record_page(offset, limit.clamp(1, 100));
                Response {
                    ok: true,
                    records: Some(page),
                    ..Response::default()
                }
            }
            Request::DeleteRecord { id } => {
                if state.store.delete_record(id) {
                    let _ = state.store.save();
                }
                let page = state.store.record_page(0, 10);
                Response {
                    ok: true,
                    records: Some(page),
                    ..Response::default()
                }
            }
            Request::Progress => {
                let list = state.store.progress_list();
                Response {
                    ok: true,
                    progress: Some(list),
                    ..Response::default()
                }
            }
            Request::ResumeProgress { id } => {
                let Some(progress) = state.store.take_progress(id) else {
                    return Response::failure("这条进度已经不在了");
                };
                if let Some(ref file_name) = progress.book_file {
                    let psize = if progress.paragraph_size > 0 {
                        progress.paragraph_size
                    } else {
                        DEFAULT_BOOK_PARAGRAPH_SIZE
                    };
                    match state.store.read_book_for_start(
                        file_name,
                        Some(psize),
                        Some(progress.index),
                        false,
                        LoadOptions::default(),
                    ) {
                        Ok((_, _, article)) => {
                            let paragraphs = article.paragraphs;
                            state.session.restore(progress, paragraphs);
                            state.session.invalidate_ideal();
                            state.answer()
                        }
                        Err(e) => Response::failure(e),
                    }
                } else {
                    let paragraphs = progress.paragraphs.clone();
                    state.session.restore(progress, paragraphs);
                    state.session.invalidate_ideal();
                    state.answer()
                }
            }
            Request::Share => {
                let Some(article) = state.session.article() else {
                    return Response::failure("还没有载入文本");
                };
                let text = format!("{}\n\n{}", article.title, article.paragraphs.join("\n\n"));
                Response {
                    ok: true,
                    text: Some(text),
                    ..Response::default()
                }
            }
            Request::Save => {
                if let Err(e) = state.store.save() {
                    return Response::failure(format!("保存失败：{e}"));
                }
                state.answer()
            }
            Request::Close => {
                state.remember_article();
                let _ = state.store.save();
                state.answer()
            }
        }
    }
}

fn serialize(response: &Response) -> String {
    serde_json::to_string(response).unwrap_or_else(|e| {
        let message = e.to_string().replace('"', "'");
        format!("{{\"ok\":false,\"error\":\"序列化失败：{message}\"}}")
    })
}

// ---- store ----

/// Correct / wrong character totals of one local day, plus the correction
/// counters and the key histogram the practice panel shows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DayStat {
    pub correct: u64,
    pub wrong: u64,
    pub chars: u64,
    pub backspaces: u64,
    pub enters: u64,
    pub replaces: u64,
    pub phrases: u64,
    pub selective: u64,
    pub left: u64,
    pub right: u64,
    /// Canonical key name → presses today.
    pub keys: BTreeMap<String, u64>,
}

/// Metadata of a book stored in `<config_dir>/articles`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BookMeta {
    pub file_name: String,
    pub title: String,
    pub total_chars: usize,
    pub file_bytes: u64,
    pub paragraph_size: usize,
    pub current_paragraph: usize,
    pub updated: i64,
}

impl Default for BookMeta {
    fn default() -> Self {
        Self {
            file_name: String::new(),
            title: String::new(),
            total_chars: 0,
            file_bytes: 0,
            paragraph_size: DEFAULT_BOOK_PARAGRAPH_SIZE,
            current_paragraph: 0,
            updated: 0,
        }
    }
}

/// The persisted article 继续发文 remembers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ArticleProgress {
    pub id: u64,
    pub title: String,
    pub paragraphs: Vec<String>,
    pub index: usize,
    pub done: Vec<bool>,
    pub updated: i64,
    pub book_file: Option<String>,
    pub paragraph_size: usize,
    pub total_paragraphs: usize,
    pub preview: String,
}

impl Default for ArticleProgress {
    fn default() -> Self {
        Self {
            id: 0,
            title: String::new(),
            paragraphs: Vec::new(),
            index: 0,
            done: Vec::new(),
            updated: 0,
            book_file: None,
            paragraph_size: 0,
            total_paragraphs: 0,
            preview: String::new(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct StoreImage {
    version: u32,
    records: Vec<Record>,
    daily: BTreeMap<String, DayStat>,
    progress: Vec<ArticleProgress>,
    books: Vec<BookMeta>,
    criteria: Criteria,
    next_id: u64,
}

impl Default for StoreImage {
    fn default() -> Self {
        Self {
            version: IMAGE_VERSION,
            records: Vec::new(),
            daily: BTreeMap::new(),
            progress: Vec::new(),
            books: Vec::new(),
            criteria: Criteria::default(),
            next_id: 1,
        }
    }
}

/// The score records and article progress behind one JSON file. Writes
/// happen when a run ends or a record changes, never per keystroke.
pub struct PracticeStore {
    path: Option<PathBuf>,
    articles_dir: Option<PathBuf>,
    inner: Mutex<StoreImage>,
}

impl std::fmt::Debug for PracticeStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("PracticeStore")
            .field("path", &self.path)
            .field("articles_dir", &self.articles_dir)
            .field("records", &inner.records.len())
            .field("days", &inner.daily.len())
            .field("progress", &inner.progress.len())
            .field("books", &inner.books.len())
            .finish()
    }
}

impl PracticeStore {
    #[must_use]
    pub fn load(path: Option<PathBuf>) -> Self {
        let articles_dir = if path.is_some() && path == crate::paths::practice_path() {
            crate::paths::articles_dir()
        } else {
            None
        };
        Self::load_with_articles(path, articles_dir)
    }

    #[must_use]
    pub fn load_with_articles(path: Option<PathBuf>, articles_dir: Option<PathBuf>) -> Self {
        let store = Self {
            path,
            articles_dir,
            inner: Mutex::new(StoreImage::default()),
        };
        store.read_from_disk();
        store
    }

    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            path: None,
            articles_dir: None,
            inner: Mutex::new(StoreImage::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, StoreImage> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read_from_disk(&self) {
        let Some(path) = self.path.as_ref() else {
            return;
        };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                eprintln!("hime-core: practice store read failed: {e}");
                return;
            }
        };
        match serde_json::from_slice::<StoreImage>(&bytes) {
            Ok(image) if image.version == IMAGE_VERSION => {
                *self.lock() = image;
            }
            Ok(image) => {
                let aside = path.with_extension(format!("json.v{}", image.version));
                let _ = fs::rename(path, &aside);
                eprintln!(
                    "hime-core: practice store version {} set aside",
                    image.version
                );
            }
            Err(e) => {
                let aside = path.with_extension(format!("json.bad-{}", now_secs()));
                let _ = fs::rename(path, &aside);
                eprintln!("hime-core: practice store unreadable ({e}), set aside");
            }
        }
    }

    /// Hand out the next record / progress serial.
    #[must_use]
    pub fn next_serial(&self) -> u64 {
        let mut inner = self.lock();
        let serial = inner.next_id;
        inner.next_id += 1;
        serial
    }

    /// Save the image now; a missing path is a no-op.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        let inner = self.lock();
        let mut bytes = serde_json::to_vec_pretty(&*inner)
            .map_err(|e| format!("serialize practice store: {e}"))?;
        bytes.push(b'\n');
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("create {dir:?}: {e}"))?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, &bytes).map_err(|e| format!("write {temporary:?}: {e}"))?;
        fs::rename(&temporary, path).map_err(|e| format!("rename to {path:?}: {e}"))?;
        Ok(())
    }

    /// Add finished-run counters to one day.
    pub fn fold_day(&self, date: &str, correct: u64, wrong: u64) {
        if correct == 0 && wrong == 0 {
            return;
        }
        let mut inner = self.lock();
        let day = inner.daily.entry(date.to_string()).or_default();
        day.correct += correct;
        day.wrong += wrong;
        day.chars += correct + wrong;
    }

    /// Add one finished run's counters to one day.
    pub fn fold_session(&self, date: &str, session: &SessionInfo, correct: u64, wrong: u64) {
        if correct == 0 && wrong == 0 && session.keys == 0 {
            return;
        }
        let mut inner = self.lock();
        let day = inner.daily.entry(date.to_string()).or_default();
        day.correct += correct;
        day.wrong += wrong;
        day.chars += correct + wrong;
        day.backspaces += session.backspaces;
        day.enters += session.enters;
        day.replaces += session.replaces;
        day.phrases += session.phrases;
        day.selective += session.selective;
        day.left += session.left;
        day.right += session.right;
        for (key, count) in &session.keys_by_key {
            *day.keys.entry(key.clone()).or_insert(0) += count;
        }
    }

    pub fn push_record(&self, record: Record) {
        let mut inner = self.lock();
        inner.records.insert(0, record);
        inner.records.truncate(MAX_RECORDS);
    }

    pub fn delete_record(&self, id: u64) -> bool {
        let mut inner = self.lock();
        let before = inner.records.len();
        inner.records.retain(|record| record.id != id);
        before != inner.records.len()
    }

    #[must_use]
    pub fn record_page(&self, offset: usize, limit: usize) -> RecordPage {
        let inner = self.lock();
        let total = inner.records.len();
        let records = inner
            .records
            .iter()
            .skip(offset)
            .take(limit.max(1))
            .cloned()
            .collect();
        RecordPage { total, records }
    }

    #[must_use]
    pub fn criteria(&self) -> Criteria {
        self.lock().criteria.sanitized()
    }

    pub fn set_criteria(&self, criteria: Criteria) -> Criteria {
        let clean = criteria.sanitized();
        self.lock().criteria = clean;
        clean
    }

    #[must_use]
    pub fn articles_dir_string(&self) -> Option<String> {
        self.articles_dir
            .as_ref()
            .map(|dir| dir.display().to_string())
    }

    fn require_articles_dir(&self) -> Result<PathBuf, String> {
        let dir = self
            .articles_dir
            .clone()
            .ok_or_else(|| "无法解析书籍存储目录".to_string())?;
        fs::create_dir_all(&dir).map_err(|e| format!("创建书籍目录失败：{e}"))?;
        Ok(dir)
    }

    fn book_to_item(dir: &Path, meta: &BookMeta) -> BookItem {
        let paragraph_size = meta.paragraph_size.clamp(1, 10_000);
        let paragraph_count = if meta.total_chars == 0 {
            0
        } else {
            meta.total_chars.div_ceil(paragraph_size)
        };
        let current_paragraph = meta
            .current_paragraph
            .min(paragraph_count.saturating_sub(1));
        let current_chars = current_paragraph
            .saturating_mul(paragraph_size)
            .min(meta.total_chars);
        BookItem {
            file_name: meta.file_name.clone(),
            title: meta.title.clone(),
            path: dir.join(&meta.file_name).display().to_string(),
            total_chars: meta.total_chars,
            paragraph_size,
            paragraph_count,
            current_paragraph,
            current_chars,
            updated: meta.updated,
        }
    }

    fn sync_books_locked(&self, inner: &mut StoreImage) -> Result<PathBuf, String> {
        let dir = self.require_articles_dir()?;
        let entries = fs::read_dir(&dir).map_err(|e| format!("读取书籍目录失败：{e}"))?;
        let mut on_disk: BTreeMap<String, (PathBuf, u64)> = BTreeMap::new();
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".txt") {
                continue;
            }
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            on_disk.insert(name.to_string(), (path, bytes));
        }

        let mut existing: BTreeMap<String, BookMeta> = inner
            .books
            .drain(..)
            .map(|meta| (meta.file_name.clone(), meta))
            .collect();

        let mut synced = Vec::with_capacity(on_disk.len());
        for (file_name, (path, file_bytes)) in on_disk {
            let mut meta = existing.remove(&file_name).unwrap_or_else(|| {
                let title = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&file_name)
                    .to_string();
                BookMeta {
                    file_name: file_name.clone(),
                    title,
                    total_chars: 0,
                    file_bytes: 0,
                    paragraph_size: DEFAULT_BOOK_PARAGRAPH_SIZE,
                    current_paragraph: 0,
                    updated: now_secs(),
                }
            });
            meta.paragraph_size = meta.paragraph_size.clamp(1, 10_000);
            if meta.total_chars == 0 || meta.file_bytes != file_bytes {
                if let Ok(raw) = fs::read_to_string(&path) {
                    meta.total_chars = normalize_book_chars(&raw, LoadOptions::default()).len();
                    meta.file_bytes = file_bytes;
                }
            }
            let count = if meta.total_chars == 0 {
                0
            } else {
                meta.total_chars.div_ceil(meta.paragraph_size)
            };
            meta.current_paragraph = meta.current_paragraph.min(count.saturating_sub(1));
            synced.push(meta);
        }
        synced.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.title.cmp(&b.title)));
        inner.books = synced;
        Ok(dir)
    }

    pub fn list_books(&self) -> Result<Vec<BookItem>, String> {
        let dir = {
            let mut inner = self.lock();
            self.sync_books_locked(&mut inner)?
        };
        let _ = self.save();
        let inner = self.lock();
        Ok(inner
            .books
            .iter()
            .map(|meta| Self::book_to_item(&dir, meta))
            .collect())
    }

    pub fn upload_book(
        &self,
        title: &str,
        text: &str,
        paragraph_size: Option<usize>,
    ) -> Result<BookItem, String> {
        let chars = normalize_book_chars(text, LoadOptions::default());
        if chars.is_empty() {
            return Err("书籍内容为空，无法导入".to_string());
        }
        let dir = self.require_articles_dir()?;
        let display_title = {
            let trimmed = title.trim();
            if trimmed.is_empty() {
                "未命名书籍".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let stem = sanitize_book_filename(&display_title);
        let mut candidate = format!("{stem}.txt");
        let mut suffix = 2usize;
        while dir.join(&candidate).exists() {
            candidate = format!("{stem}-{suffix}.txt");
            suffix += 1;
        }
        let path = dir.join(&candidate);
        fs::write(&path, text.as_bytes()).map_err(|e| format!("写入书籍失败：{e}"))?;
        let file_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let psize = paragraph_size
            .unwrap_or(DEFAULT_BOOK_PARAGRAPH_SIZE)
            .clamp(1, 10_000);
        let meta = BookMeta {
            file_name: candidate.clone(),
            title: display_title,
            total_chars: chars.len(),
            file_bytes,
            paragraph_size: psize,
            current_paragraph: 0,
            updated: now_secs(),
        };
        let item = Self::book_to_item(&dir, &meta);
        {
            let mut inner = self.lock();
            inner.books.retain(|b| b.file_name != candidate);
            inner.books.insert(0, meta);
        }
        self.save()?;
        Ok(item)
    }

    pub fn update_book(
        &self,
        file_name: &str,
        paragraph_size: Option<usize>,
        start_paragraph: Option<usize>,
    ) -> Result<BookItem, String> {
        if !is_valid_book_filename(file_name) {
            return Err("无效的书籍文件名".to_string());
        }
        let item = {
            let mut inner = self.lock();
            let dir = self.sync_books_locked(&mut inner)?;
            let Some(meta) = inner.books.iter_mut().find(|b| b.file_name == file_name) else {
                return Err("找不到这本书".to_string());
            };
            if let Some(size) = paragraph_size {
                meta.paragraph_size = size.clamp(1, 10_000);
            }
            let count = if meta.total_chars == 0 {
                0
            } else {
                meta.total_chars.div_ceil(meta.paragraph_size)
            };
            if let Some(start) = start_paragraph {
                meta.current_paragraph = start.min(count.saturating_sub(1));
            } else {
                meta.current_paragraph = meta.current_paragraph.min(count.saturating_sub(1));
            }
            meta.updated = now_secs();
            Self::book_to_item(&dir, meta)
        };
        self.save()?;
        Ok(item)
    }

    pub fn delete_book(&self, file_name: &str) -> Result<Vec<BookItem>, String> {
        if !is_valid_book_filename(file_name) {
            return Err("无效的书籍文件名".to_string());
        }
        let dir = self.require_articles_dir()?;
        let path = dir.join(file_name);
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("删除书籍文件失败：{e}"))?;
        }
        {
            let mut inner = self.lock();
            inner.books.retain(|b| b.file_name != file_name);
            inner
                .progress
                .retain(|entry| entry.book_file.as_deref() != Some(file_name));
        }
        self.save()?;
        self.list_books()
    }

    pub fn read_book_for_start(
        &self,
        file_name: &str,
        paragraph_size: Option<usize>,
        start_paragraph: Option<usize>,
        shuffle_all: bool,
        options: LoadOptions,
    ) -> Result<(usize, usize, Article), String> {
        if !is_valid_book_filename(file_name) {
            return Err("无效的书籍文件名".to_string());
        }
        let (dir, title, default_psize, default_start) = {
            let mut inner = self.lock();
            let dir = self.sync_books_locked(&mut inner)?;
            let Some(meta) = inner.books.iter().find(|b| b.file_name == file_name) else {
                return Err("找不到这本书".to_string());
            };
            (
                dir,
                meta.title.clone(),
                meta.paragraph_size,
                meta.current_paragraph,
            )
        };
        let path = dir.join(file_name);
        let raw = fs::read_to_string(&path).map_err(|e| format!("读取书籍失败：{e}"))?;
        let chars = normalize_book_chars(&raw, options);
        if chars.is_empty() {
            return Err("书籍里没有可练习的字符".to_string());
        }
        let psize = paragraph_size.unwrap_or(default_psize).clamp(1, 10_000);
        let paragraphs = build_book_paragraphs(&chars, psize, shuffle_all);
        if paragraphs.is_empty() {
            return Err("书籍里没有可练习的字符".to_string());
        }
        let start_idx = start_paragraph
            .unwrap_or(default_start)
            .min(paragraphs.len().saturating_sub(1));
        {
            let mut inner = self.lock();
            if let Some(meta) = inner.books.iter_mut().find(|b| b.file_name == file_name) {
                meta.paragraph_size = psize;
                meta.current_paragraph = start_idx;
                meta.total_chars = chars.len();
                meta.updated = now_secs();
            }
        }
        let _ = self.save();
        Ok((
            psize,
            start_idx,
            Article {
                title,
                paragraphs,
                truncated: false,
                marker_paragraph: None,
            },
        ))
    }

    pub fn update_book_progress(&self, file_name: &str, current_paragraph: usize) {
        let mut inner = self.lock();
        if let Some(meta) = inner.books.iter_mut().find(|b| b.file_name == file_name) {
            let count = if meta.total_chars == 0 {
                0
            } else {
                meta.total_chars.div_ceil(meta.paragraph_size.max(1))
            };
            meta.current_paragraph = current_paragraph.min(count.saturating_sub(1));
            meta.updated = now_secs();
        }
    }

    /// Remember the article and its current paragraph; an article with the
    /// same title (or matching book file) replaces the earlier entry.
    pub fn save_progress(
        &self,
        article: &Article,
        index: usize,
        done: &[bool],
        book_file: Option<&str>,
        paragraph_size: usize,
    ) {
        if article.paragraphs.is_empty() {
            return;
        }
        let mut inner = self.lock();
        let id = inner.next_id;
        inner.next_id += 1;
        if let Some(file) = book_file {
            inner
                .progress
                .retain(|entry| entry.book_file.as_deref() != Some(file));
        } else {
            inner
                .progress
                .retain(|entry| !(entry.book_file.is_none() && entry.title == article.title));
        }
        let preview = article
            .paragraphs
            .get(index)
            .map(|text| text.chars().take(40).collect())
            .unwrap_or_default();
        inner.progress.push(ArticleProgress {
            id,
            title: article.title.clone(),
            paragraphs: if book_file.is_some() {
                Vec::new()
            } else {
                article.paragraphs.clone()
            },
            index,
            done: done.to_vec(),
            updated: now_secs(),
            book_file: book_file.map(ToString::to_string),
            paragraph_size,
            total_paragraphs: article.paragraphs.len(),
            preview,
        });
        inner
            .progress
            .sort_by_key(|entry| std::cmp::Reverse(entry.updated));
        inner.progress.truncate(MAX_PROGRESS_ARTICLES);
    }

    #[must_use]
    pub fn progress_list(&self) -> Vec<ProgressItem> {
        let inner = self.lock();
        inner
            .progress
            .iter()
            .map(|entry| {
                let count = if entry.total_paragraphs > 0 {
                    entry.total_paragraphs
                } else {
                    entry.paragraphs.len()
                };
                let preview = entry
                    .paragraphs
                    .get(entry.index)
                    .map(|text| text.chars().take(40).collect())
                    .unwrap_or_else(|| entry.preview.clone());
                ProgressItem {
                    id: entry.id,
                    title: entry.title.clone(),
                    index: entry.index,
                    count,
                    done: entry.done.iter().filter(|done| **done).count(),
                    updated: entry.updated,
                    preview,
                }
            })
            .collect()
    }

    /// Take one saved article out by id.
    #[must_use]
    pub fn take_progress(&self, id: u64) -> Option<ArticleProgress> {
        let inner = self.lock();
        inner.progress.iter().find(|entry| entry.id == id).cloned()
    }

    /// Today's stored totals plus the live run.
    #[must_use]
    pub fn today(&self, live: &SessionInfo, live_correct: u64, live_wrong: u64) -> Today {
        let inner = self.lock();
        let today = typing::today();
        let key = today.key();
        let stored = inner.daily.get(&key).cloned().unwrap_or_default();
        let live_chars = live_correct + live_wrong;
        let days = inner.daily.values().filter(|day| day.chars > 0).count() as u64;
        let total_chars = inner.daily.values().map(|day| day.chars).sum::<u64>() + live_chars;
        // The streak runs through today when today has typing (stored or
        // live), and through yesterday otherwise: a day that has only just
        // started must not look like the habit was broken.
        let has_today = stored.chars > 0 || live_chars > 0;
        let mut streak = u64::from(has_today);
        let mut date = today.add_days(-1);
        while inner
            .daily
            .get(&date.key())
            .is_some_and(|day| day.chars > 0)
        {
            streak += 1;
            date = date.add_days(-1);
        }
        let left = inner.daily.values().map(|day| day.left).sum::<u64>() + live.left;
        let right = inner.daily.values().map(|day| day.right).sum::<u64>() + live.right;
        let mut keys = BTreeMap::new();
        for day in inner.daily.values() {
            for (key, count) in &day.keys {
                *keys.entry(key.clone()).or_insert(0) += count;
            }
        }
        for (key, count) in &live.keys_by_key {
            *keys.entry(key.clone()).or_insert(0) += count;
        }
        Today {
            correct: stored.correct + live_correct,
            wrong: stored.wrong + live_wrong,
            chars: stored.chars + live_chars,
            total_chars,
            days: days.max(u64::from(has_today)),
            streak,
            backspaces: stored.backspaces + live.backspaces,
            enters: stored.enters + live.enters,
            replaces: stored.replaces + live.replaces,
            phrases: stored.phrases + live.phrases,
            selective: stored.selective + live.selective,
            left,
            right,
            balance: balance_of(left, right),
            keys,
        }
    }
}

/// Left/right balance of a key split: 100 when even, 0 when one hand alone
/// typed, and 0 when nothing was pressed.
fn balance_of(left: u64, right: u64) -> f64 {
    let total = left + right;
    if total == 0 {
        return 0.0;
    }
    let delta = left.abs_diff(right);
    round2(100.0 - delta as f64 / total as f64 * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(host: &PracticeHost, body: serde_json::Value) -> serde_json::Value {
        let answer = host.handle(&body.to_string());
        serde_json::from_str(&answer).expect("response is JSON")
    }

    fn call(host: &PracticeHost, body: serde_json::Value) -> serde_json::Value {
        let answer = request(host, body);
        assert_eq!(answer["ok"], true, "request failed: {answer}");
        answer
    }

    fn state(host: &PracticeHost) -> serde_json::Value {
        call(host, serde_json::json!({ "op": "state" }))["state"].clone()
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hime-practice-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dictionary() -> Dictionary {
        Dictionary::parse_str("你\tfl\n好\tvb\n你好\tflvb\n的\td\n了\tl\n").unwrap()
    }

    #[test]
    fn prepare_keeps_the_given_title_and_splits_blank_lines() {
        let article = prepare(
            Some("一段文字"),
            "第一行\n第二行\n\n另一段\n",
            LoadOptions::default(),
        );
        assert_eq!(article.title, "一段文字");
        assert_eq!(article.paragraphs, ["第一行第二行", "另一段"]);
        assert!(!article.truncated);
    }

    #[test]
    fn prepare_only_takes_a_title_before_a_blank_line() {
        let with_blank = prepare(None, "小标题\n\n正文第一段", LoadOptions::default());
        assert_eq!(with_blank.title, "小标题");
        assert_eq!(with_blank.paragraphs, ["正文第一段"]);

        let without_blank = prepare(None, "短句\n下一行", LoadOptions::default());
        assert_eq!(without_blank.title, "自由练习");
        assert_eq!(without_blank.paragraphs, ["短句下一行"]);
    }

    #[test]
    fn prepare_splits_a_posted_paragraph_block() {
        let text = "092五笔正规闲聊群日赛第808期——原因很多\n\
                    我面向墙躺着，王主任坐在我身后许久不说什么。\n\
                    -----第999段-共224字-r0cq-小极赛文管理系统\n";
        let article = prepare(None, text, LoadOptions::default());
        assert_eq!(article.title, "092五笔正规闲聊群日赛第808期——原因很多");
        assert_eq!(article.paragraphs, ["我面向墙躺着，王主任坐在我身后许久不说什么。"]);
        assert_eq!(article.marker_paragraph.as_deref(), Some("999"));
    }

    #[test]
    fn prepare_keeps_a_lettered_posted_section_whole() {
        let body = "算法会记录每一次滑动、停留、点赞，快速搭建用户画像，不断推送更容易触发情绪波动的内容。".repeat(8);
        assert!(body.chars().count() > PARAGRAPH_TARGET_CHARS);

        // Without the marker the same long block is split by length.
        let plain = prepare(None, &format!("标题行\n\n{body}"), LoadOptions::default());
        assert!(plain.paragraphs.len() > 1);

        let article = prepare(
            None,
            &format!("算法之下的注意力困境\n{body}\n-----第hb段-共344字"),
            LoadOptions::default(),
        );
        assert_eq!(article.title, "算法之下的注意力困境");
        assert_eq!(article.paragraphs, [body]);
        assert_eq!(article.marker_paragraph.as_deref(), Some("hb"));
    }

    #[test]
    fn prepare_keeps_a_two_line_block_without_inventing_a_title() {
        let article = prepare(None, "正文一句。\n-----第3段-共5字", LoadOptions::default());
        assert_eq!(article.title, "自由练习");
        assert_eq!(article.paragraphs, ["正文一句。"]);
        assert_eq!(article.marker_paragraph.as_deref(), Some("3"));
    }

    #[test]
    fn prepare_hyphen_lines_that_quote_no_paragraph_stay_text() {
        let article = prepare(None, "第一段。\n-----分隔----\n第二段。", LoadOptions::default());
        assert_eq!(article.title, "自由练习");
        assert_eq!(article.paragraphs, ["第一段。-----分隔----第二段。"]);
        assert_eq!(article.marker_paragraph, None);
    }

    #[test]
    fn prepare_gives_an_explicit_title_over_a_posted_one() {
        let text = "发文标题\n正文一句。\n-----第12段-共5字";
        let article = prepare(Some("我的标题"), text, LoadOptions::default());
        assert_eq!(article.title, "我的标题");
        assert_eq!(article.paragraphs, ["正文一句。"]);
        assert_eq!(article.marker_paragraph.as_deref(), Some("12"));
    }

    #[test]
    fn prepare_drops_spaces_and_maps_ascii_punctuation() {
        let article = prepare(
            None,
            "你好, 世界! \"测试\"",
            LoadOptions {
                replace_spaces: true,
                replace_symbols: true,
                ..LoadOptions::default()
            },
        );
        assert_eq!(article.paragraphs, ["你好，世界！“测试”"]);

        let kept = prepare(
            None,
            "hello, world",
            LoadOptions {
                replace_spaces: false,
                replace_symbols: false,
                ..LoadOptions::default()
            },
        );
        assert_eq!(kept.paragraphs, ["hello, world"]);
    }

    #[test]
    fn prepare_splits_long_blocks_at_a_bounded_length() {
        let text = "练习跟打是一件需要耐心的事情，".repeat(40);
        let article = prepare(None, &text, LoadOptions::default());
        assert!(article.paragraphs.len() > 1);
        for paragraph in &article.paragraphs {
            assert!(paragraph.chars().count() <= PARAGRAPH_TARGET_CHARS);
        }
        assert_eq!(
            article.paragraphs.concat().chars().count(),
            text.chars().count()
        );
    }

    #[test]
    fn shuffle_keeps_every_character() {
        let text = "春夏秋冬风花雪月";
        let article = prepare(
            None,
            text,
            LoadOptions {
                shuffle: true,
                ..LoadOptions::default()
            },
        );
        let mut expected: Vec<char> = text.chars().collect();
        let mut actual: Vec<char> = article.paragraphs[0].chars().collect();
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn ideal_path_prefers_a_whole_word_code() {
        let dict = dictionary();
        let ideal = ideal_codes("你好", &dict, 0);
        // 你 (fl) + 好 (vb) also costs four keys; the tie goes to the word.
        assert_eq!(ideal.keys, 4);
        assert_eq!(ideal.segments.len(), 1);
        assert_eq!(ideal.segments[0].code, "flvb");
        assert_eq!(ideal.segments[0].select, 1);
    }

    #[test]
    fn ideal_path_prices_selection_keys() {
        let dict = Dictionary::parse_str("你们\tflvb\n你泥\tflvb\n").unwrap();
        let ideal = ideal_codes("你们", &dict, 0);
        assert_eq!(ideal.segments.len(), 1);
        assert_eq!(ideal.segments[0].select, 1);
        assert_eq!(ideal.keys, 4);

        let dict = Dictionary::parse_str("你泥\tflvb\n你们\tflvb\n").unwrap();
        let ideal = ideal_codes("你们", &dict, 0);
        assert_eq!(ideal.segments[0].select, 2);
        assert_eq!(ideal.keys, 5, "the second candidate costs one more key");
    }

    /// 琉璃 sets `type = 2` and `max_code = 4`: a code under four keys is
    /// still open to longer words, so the first candidate needs a space and
    /// the hint shows that space as `_`.
    #[test]
    fn a_shape_scheme_pays_a_space_for_an_incomplete_code() {
        let dict = Dictionary::parse_str("嗨\tpms\n好\tflvb\n").unwrap();

        let ideal = ideal_codes("嗨", &dict, 4);
        assert_eq!(ideal.keys, 4, "pms plus the confirming space");
        assert_eq!(ideal.segments[0].code, "pms", "the table code stays pure");
        assert_eq!(ideal.segments[0].display, "pms_", "the drawn code pays it");

        let whole = ideal_codes("好", &dict, 4);
        assert_eq!(whole.keys, 4, "a complete unique code needs no space");
        assert_eq!(whole.segments[0].display, "flvb");
    }

    /// A code that fills `max_code` commits on its own: in continuous
    /// typing the next word's first key displaces the pending candidate, so
    /// no space is paid or drawn — other candidates under the code change
    /// nothing.
    #[test]
    fn a_full_code_pays_no_space_even_with_other_candidates() {
        let dict = Dictionary::parse_str("欢迎使用\tzxiu\n长作\tzxiu\n").unwrap();
        let ideal = ideal_codes("欢迎使用", &dict, 4);
        assert_eq!(ideal.segments[0].select, 1);
        assert_eq!(ideal.keys, 4);
        assert_eq!(ideal.segments[0].display, "zxiu");

        let dict = Dictionary::parse_str("嗨\tpmns\n勦\tpmns\n").unwrap();
        let full = ideal_codes("嗨", &dict, 4);
        assert_eq!(full.keys, 4, "a complete code pays no space");
        assert_eq!(full.segments[0].display, "pmns");
    }

    /// An incomplete code pays the space however ambiguous it is: the next
    /// letter would run on into a longer code, so the word closes with `_`.
    #[test]
    fn an_incomplete_code_pays_the_space_however_ambiguous() {
        let dict = Dictionary::parse_str("嗨\tpms\n").unwrap();
        let ideal = ideal_codes("嗨", &dict, 4);
        assert_eq!(ideal.keys, 4);
        assert_eq!(ideal.segments[0].display, "pms_");

        let dict = Dictionary::parse_str("嗨\tpms\n勦\tpms\n").unwrap();
        let shared = ideal_codes("嗨", &dict, 4);
        assert_eq!(shared.keys, 4);
        assert_eq!(shared.segments[0].display, "pms_");
    }

    /// A candidate past the first is picked with its selection key, which
    /// commits it: no space is added and none is drawn.
    #[test]
    fn a_second_candidate_still_costs_only_its_selection_key() {
        let dict = Dictionary::parse_str("勦\tpms\n嗨\tpms\n").unwrap();

        let ideal = ideal_codes("勦", &dict, 4);
        assert_eq!(ideal.segments[0].select, 1);
        assert_eq!(ideal.keys, 4);

        let other = Dictionary::parse_str("嗨\tpms\n勦\tpms\n").unwrap();
        let second = ideal_codes("勦", &other, 4);
        assert_eq!(second.segments[0].select, 2);
        assert_eq!(second.keys, 4, "pms plus the 2 key, no space");
        assert_eq!(second.segments[0].display, "pms", "no space is drawn");
    }

    /// The padding is the 形码 scheme's rule: with `max_code` unset the
    /// first candidate costs what it always did.
    #[test]
    fn without_max_code_the_first_candidate_pays_no_space() {
        let dict = Dictionary::parse_str("嗨\tpms\n").unwrap();
        let ideal = ideal_codes("嗨", &dict, 0);
        assert_eq!(ideal.keys, 3);
        assert_eq!(ideal.segments[0].display, "pms");
    }

    #[test]
    fn every_spelling_shows_its_own_padding() {
        let dict = Dictionary::parse_str("你\tfl\n你\tflvb\n").unwrap();
        let ideal = ideal_codes("你", &dict, 4);
        let displays: Vec<&str> = ideal.segments[0]
            .codes
            .iter()
            .map(|option| option.display.as_str())
            .collect();
        assert_eq!(
            displays,
            ["fl_", "flvb"],
            "each spelling pays its own space"
        );
    }

    #[test]
    fn ideal_path_types_ascii_directly() {
        let dict = dictionary();
        let ideal = ideal_codes("ok!", &dict, 0);
        assert_eq!(ideal.keys, 3);
        assert!(ideal.segments.iter().all(|segment| segment.code.is_empty()));
    }

    #[test]
    fn canonical_key_folds_shifted_and_named_keys() {
        assert_eq!(canonical_key("?").as_deref(), Some("/"));
        assert_eq!(canonical_key("A").as_deref(), Some("a"));
        assert_eq!(canonical_key("Space").as_deref(), Some("Space"));
        assert_eq!(canonical_key("Return").as_deref(), Some("Enter"));
        assert_eq!(canonical_key("F3"), None);
    }

    #[test]
    fn host_rejects_an_empty_text_without_losing_the_session() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        let answer = request(&host, serde_json::json!({ "op": "load", "text": "   " }));
        assert_eq!(answer["ok"], false);
        assert!(answer["error"].as_str().is_some());
        assert_eq!(state(&host)["status"], "empty");
    }

    #[test]
    fn host_runs_a_paragraph_to_completion() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({ "op": "load", "text": "你好", "title": "练习" }),
        );
        let ready = state(&host);
        assert_eq!(ready["status"], "ready");
        assert_eq!(ready["chars"], 2);

        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        let running = state(&host);
        assert_eq!(running["status"], "running");

        call(&host, serde_json::json!({ "op": "text", "text": "你" }));
        let half = state(&host);
        assert_eq!(half["marks"][0]["kind"], "correct");
        assert_eq!(half["marks"][1]["kind"], "current");
        assert_eq!(half["metrics"]["typed"], 1);

        call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        let finished = state(&host);
        assert_eq!(finished["status"], "finished");
        assert_eq!(finished["input"], "你好");
        assert_eq!(finished["today"]["correct"], 2);
        assert_eq!(finished["today"]["wrong"], 0);

        let page = call(&host, serde_json::json!({ "op": "records" }));
        assert_eq!(page["records"]["total"], 1);
        assert_eq!(page["records"]["records"][0]["title"], "练习");
        assert_eq!(page["records"]["records"][0]["chars"], 2);
    }

    #[test]
    fn wrong_characters_are_marked_and_counted() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        call(&host, serde_json::json!({ "op": "key", "name": "x" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你x" }));

        let half = state(&host);
        assert_eq!(half["marks"][1]["kind"], "wrong");
        assert_eq!(half["metrics"]["errors"], 1);
        assert_eq!(half["today"]["wrong"], 1);
        assert_eq!(half["today"]["correct"], 1);

        call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        let finished = state(&host);
        assert_eq!(finished["status"], "finished");
        assert_eq!(finished["today"]["wrong"], 1, "ever wrong survives the fix");
        let page = call(&host, serde_json::json!({ "op": "records" }));
        assert_eq!(page["records"]["records"][0]["errors"], 1);
    }

    #[test]
    fn fixing_a_wrong_last_char_with_backspace_finishes() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        call(&host, serde_json::json!({ "op": "key", "name": "x" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你x" }));
        assert_eq!(state(&host)["status"], "running");
        call(&host, serde_json::json!({ "op": "key", "name": "Backspace" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        let finished = state(&host);
        assert_eq!(finished["status"], "finished");
    }

    #[test]
    fn deleting_an_extra_char_beyond_the_end_finishes() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        call(&host, serde_json::json!({ "op": "key", "name": "x" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你好x" }));
        assert_eq!(state(&host)["status"], "running");
        call(&host, serde_json::json!({ "op": "key", "name": "Backspace" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        let finished = state(&host);
        assert_eq!(finished["status"], "finished");
    }

    #[test]
    fn pause_stops_the_clock_and_resume_continues() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你" }));
        call(&host, serde_json::json!({ "op": "pause" }));
        let paused = state(&host);
        assert_eq!(paused["status"], "paused");
        assert_eq!(paused["session"]["pauses"], 1);

        call(&host, serde_json::json!({ "op": "resume" }));
        assert_eq!(state(&host)["status"], "running");
    }

    #[test]
    fn retry_restarts_the_same_paragraph() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({ "op": "load", "text": "你好\n\n世界", "title": "练习" }),
        );
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        call(&host, serde_json::json!({ "op": "text", "text": "你" }));
        call(&host, serde_json::json!({ "op": "retry" }));
        let retried = state(&host);
        assert_eq!(retried["status"], "ready");
        assert_eq!(retried["input"], "");
        assert_eq!(retried["retry"], 1);
        assert_eq!(retried["chars"], 2);
    }

    #[test]
    fn paragraph_navigation_changes_the_target() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({ "op": "load", "text": "你好\n\n世界", "title": "练习" }),
        );
        call(&host, serde_json::json!({ "op": "next" }));
        let next = state(&host);
        assert_eq!(next["identity"], 2);
        assert_eq!(next["text"], "世界");
        call(&host, serde_json::json!({ "op": "previous" }));
        assert_eq!(state(&host)["text"], "你好");
    }

    #[test]
    fn a_posted_block_reports_its_paragraph_number() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({
                "op": "load",
                "text": "发文标题\n正文一句。\n-----第999段-共5字"
            }),
        );
        let ready = state(&host);
        assert_eq!(ready["title"], "发文标题");
        assert_eq!(ready["text"], "正文一句。");
        assert_eq!(ready["marker_paragraph"], "999");

        // A body split into several paragraphs no longer is one 段.
        call(
            &host,
            serde_json::json!({
                "op": "load",
                "text": "发文标题\n第一段。\n\n第二段。\n-----第7段-共8字"
            }),
        );
        let ready = state(&host);
        assert_eq!(ready["count"], 2);
        assert!(ready["marker_paragraph"].is_null());
    }

    #[test]
    fn drills_generate_local_practice_text() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        let answer = call(
            &host,
            serde_json::json!({ "op": "drill", "kind": "letters" }),
        );
        let snapshot = &answer["state"];
        assert_eq!(snapshot["count"], DRILL_PARAGRAPHS);
        assert_eq!(snapshot["chars"], DRILL_ALPHABET_CHARS);
        assert!(snapshot["title"].as_str().unwrap().contains("字母"));

        // Built-in 500 drills work without any preloaded article.
        let fresh = PracticeHost::new(PracticeStore::in_memory());
        for (kind, title, raw) in [
            ("front", "常用单字前500 10字乱序", SINGLE_FRONT_500),
            ("middle", "常用单字中500 10字乱序", SINGLE_MIDDLE_500),
            ("end", "常用单字后500 10字乱序", SINGLE_END_500),
        ] {
            let res = call(
                &fresh,
                serde_json::json!({ "op": "drill", "kind": kind }),
            );
            let st = &res["state"];
            assert_eq!(st["title"], title);
            assert_eq!(st["count"], 50);
            assert_eq!(st["chars"], 10);

            let builtin = call(&fresh, serde_json::json!({ "op": "builtin_text", "kind": kind }));
            assert_eq!(builtin["title"], title);
            assert_eq!(builtin["text"].as_str().unwrap().chars().count(), 500);
            assert_eq!(builtin["text"].as_str().unwrap(), raw.trim());
        }

        let random = call(
            &fresh,
            serde_json::json!({ "op": "drill", "kind": "random_article" }),
        );
        assert!(!random["state"]["text"].as_str().unwrap().is_empty());
        assert!(random["state"]["count"].as_u64().unwrap() >= 1);

        let random_preview = call(
            &fresh,
            serde_json::json!({ "op": "builtin_text", "kind": "random_article" }),
        );
        assert!(!random_preview["title"].as_str().unwrap().is_empty());
        assert!(!random_preview["text"].as_str().unwrap().is_empty());
    }

    #[test]
    fn configure_loads_the_shape_table_and_hints() {
        let dir = temp_dir("table");
        let table = dir.join("table.txt");
        fs::write(&table, "你\tfl\n好\tvb\n你好\tflvb\n").unwrap();

        let host = PracticeHost::new(PracticeStore::in_memory());
        let configured = call(
            &host,
            serde_json::json!({ "op": "configure", "table": table, "kind": 2 }),
        );
        assert_eq!(configured["ok"], true);

        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        let snapshot = state(&host);
        assert_eq!(snapshot["ideal_length"], 2.0);
        assert_eq!(snapshot["segments"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["segments"][0]["code"], "flvb");

        let hints = snapshot["hints"].as_array().unwrap();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0]["text"], "你好");
        assert_eq!(hints[0]["code"], "flvb");

        fs::remove_dir_all(dir).unwrap();
    }

    /// `max_code` travels with the scheme: a 形码 table reports codes under
    /// that length with the space they need, and 形码整句 (kind 3) leaves
    /// the codes as they are.
    #[test]
    fn configure_max_code_pads_hints_and_ideal_length() {
        let dir = temp_dir("pad");
        let table = dir.join("table.txt");
        fs::write(&table, "你\tfl\n").unwrap();

        let host = PracticeHost::new(PracticeStore::in_memory());
        let configured = call(
            &host,
            serde_json::json!({
                "op": "configure", "table": table, "kind": 2, "max_code": 4
            }),
        );
        assert_eq!(configured["ok"], true);
        call(&host, serde_json::json!({ "op": "load", "text": "你" }));
        let snapshot = state(&host);
        assert_eq!(snapshot["ideal_length"], 3.0, "fl plus the space");
        assert_eq!(snapshot["segments"][0]["display"], "fl_");
        assert_eq!(snapshot["hints"][0]["display"], "fl_");

        call(&host, serde_json::json!({ "op": "configure", "kind": 3 }));
        let snapshot = state(&host);
        assert_eq!(
            snapshot["ideal_length"], 2.0,
            "a sentence scheme pays its code"
        );
        assert_eq!(snapshot["segments"][0]["display"], "fl");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn configure_skips_the_table_for_pinyin_schemes() {
        let dir = temp_dir("pinyin");
        let table = dir.join("table.txt");
        fs::write(&table, "你\tfl\n").unwrap();

        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({ "op": "configure", "table": table, "kind": 0 }),
        );
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        let snapshot = state(&host);
        assert_eq!(snapshot["ideal_length"], serde_json::Value::Null);
        assert_eq!(snapshot["segments"].as_array().unwrap().len(), 0);
        assert_eq!(snapshot["hints"].as_array().unwrap().len(), 0);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn records_round_trip_through_the_json_image() {
        let dir = temp_dir("records");
        let path = dir.join("practice.json");
        {
            let host = PracticeHost::new(PracticeStore::load(Some(path.clone())));
            call(
                &host,
                serde_json::json!({ "op": "load", "text": "你好", "title": "存档" }),
            );
            call(&host, serde_json::json!({ "op": "key", "name": "a" }));
            call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
            assert!(path.exists(), "finishing a run writes the image");
        }
        let store = PracticeStore::load(Some(path));
        let page = store.record_page(0, 10);
        assert_eq!(page.total, 1);
        assert_eq!(page.records[0].title, "存档");
        assert!(!store.progress_list().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_corrupt_image_is_set_aside() {
        let dir = temp_dir("corrupt");
        let path = dir.join("practice.json");
        fs::write(&path, "{not json").unwrap();
        let store = PracticeStore::load(Some(path.clone()));
        assert_eq!(store.record_page(0, 10).total, 0);
        let files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files.len(), 1, "only the set-aside copy remains: {files:?}");
        assert!(files[0].starts_with("practice.json.bad-"), "got {files:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn records_paginate_and_delete() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        for (index, text) in ["你好", "世界"].iter().enumerate() {
            let title = format!("练习{index}");
            call(
                &host,
                serde_json::json!({ "op": "load", "text": text, "title": title }),
            );
            call(&host, serde_json::json!({ "op": "key", "name": "a" }));
            call(&host, serde_json::json!({ "op": "text", "text": text }));
        }
        let page = call(
            &host,
            serde_json::json!({ "op": "records", "offset": 0, "limit": 1 }),
        );
        assert_eq!(page["records"]["total"], 2);
        assert_eq!(page["records"]["records"].as_array().unwrap().len(), 1);
        let id = page["records"]["records"][0]["id"].as_u64().unwrap();

        let after = call(
            &host,
            serde_json::json!({ "op": "delete_record", "id": id }),
        );
        assert_eq!(after["records"]["total"], 1);
    }

    #[test]
    fn resume_progress_reopens_the_saved_paragraph() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(
            &host,
            serde_json::json!({ "op": "load", "text": "你好\n\n世界", "title": "长文" }),
        );
        call(&host, serde_json::json!({ "op": "next" }));
        let list = call(&host, serde_json::json!({ "op": "progress" }));
        let items = list["progress"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["index"], 1);
        let id = items[0]["id"].as_u64().unwrap();

        call(&host, serde_json::json!({ "op": "welcome" }));
        call(
            &host,
            serde_json::json!({ "op": "resume_progress", "id": id }),
        );
        let snapshot = state(&host);
        assert_eq!(snapshot["title"], "长文");
        assert_eq!(snapshot["identity"], 2);
    }

    #[test]
    fn today_streak_counts_a_live_day() {
        let store = PracticeStore::in_memory();
        let live = SessionInfo {
            left: 2,
            right: 1,
            ..SessionInfo::default()
        };
        let today = store.today(&live, 5, 1);
        assert_eq!(today.correct, 5);
        assert_eq!(today.wrong, 1);
        assert_eq!(today.chars, 6);
        assert_eq!(today.days, 1);
        assert_eq!(today.streak, 1);
        assert_eq!(today.balance, 66.67);
    }

    #[test]
    fn load_options_split_by_paragraph_size_and_shuffle_all() {
        let article = prepare(
            Some("定长分段"),
            "甲乙丙丁戊\n\n己庚辛壬癸",
            LoadOptions {
                paragraph_size: 4,
                shuffle_all: false,
                ..LoadOptions::default()
            },
        );
        assert_eq!(article.paragraphs, ["甲乙丙丁", "戊己庚辛", "壬癸"]);

        let shuffled = prepare(
            Some("全局乱序"),
            "甲乙丙丁戊己庚辛",
            LoadOptions {
                paragraph_size: 4,
                shuffle_all: true,
                ..LoadOptions::default()
            },
        );
        assert_eq!(shuffled.paragraphs.len(), 2);
        let mut expected: Vec<char> = "甲乙丙丁戊己庚辛".chars().collect();
        let mut actual: Vec<char> = shuffled.paragraphs.concat().chars().collect();
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn criteria_advances_and_retries_while_reporting_finished_record() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        // Fail on accuracy (< 100%) with retry action.
        call(
            &host,
            serde_json::json!({
                "op": "set_criteria",
                "criteria": {
                    "enabled": true,
                    "speed": 0.0,
                    "keystroke": 0.0,
                    "accuracy": 100.0,
                    "target_count": 1,
                    "action": "retry"
                }
            }),
        );
        call(
            &host,
            serde_json::json!({ "op": "load", "text": "你好\n\n世界", "title": "指标测试" }),
        );
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        call(&host, serde_json::json!({ "op": "key", "name": "Backspace" }));
        let miss = call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        assert_eq!(miss["state"]["status"], "ready");
        assert_eq!(miss["state"]["identity"], 1);
        assert_eq!(miss["state"]["retry"], 1);
        assert_eq!(miss["finished_record"]["title"], "指标测试");
        assert!(miss["state"]["message"]
            .as_str()
            .unwrap()
            .contains("未达标"));

        // Pass twice to advance to paragraph 2.
        call(
            &host,
            serde_json::json!({
                "op": "set_criteria",
                "criteria": {
                    "enabled": true,
                    "speed": 0.0,
                    "keystroke": 0.0,
                    "accuracy": 0.0,
                    "target_count": 2,
                    "action": "random"
                }
            }),
        );
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        let pass1 = call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        assert_eq!(pass1["state"]["status"], "ready");
        assert_eq!(pass1["state"]["identity"], 1);
        assert_eq!(pass1["state"]["achieved_count"], 1);
        assert!(pass1["finished_record"].is_object());

        let target1 = pass1["state"]["text"].as_str().unwrap().to_string();
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        let pass2 = call(&host, serde_json::json!({ "op": "text", "text": target1 }));
        assert_eq!(pass2["state"]["status"], "ready");
        assert_eq!(pass2["state"]["identity"], 2);
        assert_eq!(pass2["state"]["achieved_count"], 0);
        assert_eq!(pass2["state"]["text"], "世界");
        assert!(pass2["finished_record"].is_object());
    }

    #[test]
    fn pause_accumulates_pause_ms_in_snapshot_and_record() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        call(&host, serde_json::json!({ "op": "load", "text": "你好" }));
        call(&host, serde_json::json!({ "op": "key", "name": "a" }));
        call(&host, serde_json::json!({ "op": "pause" }));
        std::thread::sleep(Duration::from_millis(25));
        let paused = state(&host);
        assert!(paused["session"]["pause_ms"].as_u64().unwrap() >= 20);
        call(&host, serde_json::json!({ "op": "resume" }));
        let finished = call(&host, serde_json::json!({ "op": "text", "text": "你好" }));
        assert!(finished["finished_record"]["pause_ms"].as_u64().unwrap() >= 20);
    }

    #[test]
    fn book_library_supports_upload_external_files_update_start_and_delete() {
        let dir = temp_dir("books");
        let practice_file = dir.join("practice.json");
        let articles_dir = dir.join("articles");
        let host = PracticeHost::new(PracticeStore::load_with_articles(
            Some(practice_file.clone()),
            Some(articles_dir.clone()),
        ));

        // Upload a long book (>120 paragraphs when chunked by 3 chars).
        let content = "天地玄黄宇宙洪荒".repeat(60); // 480 chars -> 160 paragraphs of 3 chars
        let uploaded = call(
            &host,
            serde_json::json!({
                "op": "upload_book",
                "title": "千字文选",
                "text": content,
                "paragraph_size": 3
            }),
        );
        let books = uploaded["books"].as_array().unwrap();
        assert_eq!(books.len(), 1);
        let file_name = books[0]["file_name"].as_str().unwrap().to_string();
        assert_eq!(books[0]["paragraph_count"], 160);
        assert!(articles_dir.join(&file_name).is_file());

        // Drop an external .txt file directly into articles_dir.
        fs::write(articles_dir.join("外部书籍.txt"), "人之初性本善").unwrap();
        let listed = call(&host, serde_json::json!({ "op": "books" }));
        assert_eq!(listed["books"].as_array().unwrap().len(), 2);

        // Update paragraph size and starting paragraph, then start book.
        let updated = call(
            &host,
            serde_json::json!({
                "op": "update_book",
                "file_name": file_name,
                "paragraph_size": 4,
                "start_paragraph": 10
            }),
        );
        let meta = updated["books"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["file_name"] == file_name)
            .unwrap();
        assert_eq!(meta["paragraph_count"], 120);
        assert_eq!(meta["current_paragraph"], 10);

        let started = call(
            &host,
            serde_json::json!({
                "op": "start_book",
                "file_name": file_name,
                "paragraph_size": 3,
                "start_paragraph": 130
            }),
        );
        assert_eq!(started["state"]["count"], 160);
        assert_eq!(started["state"]["identity"], 131);

        // Advance and verify progress persists across resume_progress without storing paragraphs.
        call(&host, serde_json::json!({ "op": "next" }));
        let prog = call(&host, serde_json::json!({ "op": "progress" }));
        let item_id = prog["progress"][0]["id"].as_u64().unwrap();
        assert_eq!(prog["progress"][0]["index"], 131);
        assert_eq!(prog["progress"][0]["count"], 160);

        call(&host, serde_json::json!({ "op": "welcome" }));
        let resumed = call(
            &host,
            serde_json::json!({ "op": "resume_progress", "id": item_id }),
        );
        assert_eq!(resumed["state"]["identity"], 132);
        assert_eq!(resumed["state"]["count"], 160);

        let after_delete = call(
            &host,
            serde_json::json!({ "op": "delete_book", "file_name": file_name }),
        );
        assert_eq!(after_delete["books"].as_array().unwrap().len(), 1);
        assert!(!articles_dir.join(&file_name).exists());

        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn shape_table_skips_untypeable_codes() {
        let dir = std::env::temp_dir().join(format!("hime-practice-table-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("table.txt");
        fs::write(&path, "你\tfl\n𠁠\t'aaaa\n好\tvb\n你好\tflvb\n").unwrap();
        let dict = load_shape_table(path.to_str().unwrap()).expect("table loads");
        assert_eq!(dict.entry_count(), 3);
        assert_eq!(dict.code_for("你"), Some("fl"));
        assert_eq!(dict.code_for("𠁠"), None);
        let ideal = ideal_codes("你好", &dict, 0);
        assert_eq!(ideal.keys, 4);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod normalize_tests {
    use super::*;

    fn loaded(text: &str) -> Vec<String> {
        prepare(None, text, LoadOptions::default()).paragraphs
    }

    #[test]
    fn chinese_spaces_are_dropped_and_latin_spaces_kept() {
        assert_eq!(loaded("你 好 世 界"), ["你好世界"]);
        assert_eq!(loaded("The quick brown fox"), ["The quick brown fox"]);
        assert_eq!(loaded("中文 and English"), ["中文 and English"]);
    }

    #[test]
    fn latin_blocks_keep_ascii_punctuation() {
        assert_eq!(loaded("Hello, world!"), ["Hello, world!"]);
        assert_eq!(loaded("你好, world!"), ["你好，world！"]);
        assert_eq!(loaded("你 好"), ["你好"]);
    }
}

#[cfg(test)]
mod shuffle_tests {
    use super::*;

    #[test]
    fn shuffling_keeps_spaces_in_place() {
        let mut chars: Vec<char> = "ab cd ef".chars().collect();
        let mut rng = Rng::with_seed(7);
        shuffle_keeping_spaces(&mut chars, &mut rng);
        let text: String = chars.iter().collect();
        assert_eq!(text.chars().filter(|ch| *ch == ' ').count(), 2);
        assert_eq!(text.chars().nth(2), Some(' '));
        assert_eq!(text.chars().nth(5), Some(' '));
        let mut letters: Vec<char> = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        letters.sort_unstable();
        assert_eq!(letters, ['a', 'b', 'c', 'd', 'e', 'f']);
    }
}

#[cfg(test)]
mod replace_tests {
    use super::*;

    #[test]
    fn backspace_alone_is_not_a_replacement() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        let answer = host.handle(
            &serde_json::json!({ "op": "load", "text": "你好世界", "title": "练" }).to_string(),
        );
        assert!(answer.contains("\"ok\":true"));
        host.handle(&serde_json::json!({ "op": "text", "text": "你" }).to_string());

        // Two keys, one deletion, no retype yet.
        host.handle(&serde_json::json!({ "op": "key", "name": "a" }).to_string());
        host.handle(&serde_json::json!({ "op": "key", "name": "Backspace" }).to_string());
        host.handle(&serde_json::json!({ "op": "text", "text": "" }).to_string());
        let state = host.handle(&serde_json::json!({ "op": "state" }).to_string());
        assert!(state.contains("\"replaces\":0"), "{state}");

        // Retyping after the deletion is one 回改.
        host.handle(&serde_json::json!({ "op": "text", "text": "你" }).to_string());
        let state = host.handle(&serde_json::json!({ "op": "state" }).to_string());
        assert!(state.contains("\"replaces\":1"), "{state}");
    }
}

#[cfg(test)]
mod equiv_tests {
    use super::*;
    use crate::equiv::table as equiv_table;

    fn host_with(text: &str) -> PracticeHost {
        let host = PracticeHost::new(PracticeStore::in_memory());
        let answer = host.handle(
            &serde_json::json!({ "op": "load", "text": text, "title": "当量" }).to_string(),
        );
        assert!(answer.contains("\"ok\":true"), "{answer}");
        host
    }

    fn press(host: &PracticeHost, name: &str) {
        let answer = host.handle(&serde_json::json!({ "op": "key", "name": name }).to_string());
        assert!(answer.contains("\"ok\":true"), "{answer}");
    }

    fn equiv(host: &PracticeHost) -> Option<f64> {
        let answer = host.handle(&serde_json::json!({ "op": "state" }).to_string());
        let value: serde_json::Value = serde_json::from_str(&answer).unwrap();
        value["state"]["metrics"]["equiv_per_key"].as_f64()
    }

    #[test]
    fn the_run_average_follows_the_typed_pairs() {
        let host = host_with("你好");
        press(&host, "a");
        assert_eq!(equiv(&host), None, "one key is not a pair yet");
        press(&host, "b");
        assert_eq!(equiv(&host), Some(1.8));
        press(&host, "c");
        let expected = round3((1.8 + equiv_table().pair('b', 'c').unwrap()) / 2.0);
        assert_eq!(equiv(&host), Some(expected));
    }

    #[test]
    fn shifted_symbols_share_their_base_key() {
        let host = host_with("你好");
        press(&host, "a");
        press(&host, "!");
        // `!` folds to the `1` key, so the pair is the priced (a, 1) pair.
        assert_eq!(equiv(&host), equiv_table().pair('a', '1'));
    }

    #[test]
    fn untabled_keys_break_the_chain() {
        let host = host_with("你好");
        press(&host, "a");
        press(&host, "Space");
        press(&host, "b");
        assert_eq!(equiv(&host), None, "the pair across a space is not priced");
        press(&host, "c");
        assert_eq!(equiv(&host), equiv_table().pair('b', 'c'));
    }

    #[test]
    fn retry_clears_the_average() {
        let host = host_with("你好");
        press(&host, "a");
        press(&host, "b");
        assert_eq!(equiv(&host), Some(1.8));
        let answer = host.handle(&serde_json::json!({ "op": "retry" }).to_string());
        assert!(answer.contains("\"ok\":true"), "{answer}");
        assert_eq!(equiv(&host), None);
    }
}

#[cfg(test)]
mod streak_tests {
    use super::*;

    #[test]
    fn streak_runs_through_yesterday_until_today_is_practiced() {
        let store = PracticeStore::in_memory();
        let today = typing::today();
        let yesterday = today.add_days(-1);
        let day_before = today.add_days(-2);
        store.fold_day(&yesterday.key(), 30, 0);
        store.fold_day(&day_before.key(), 30, 0);

        let idle_today = store.today(&SessionInfo::default(), 0, 0);
        assert_eq!(
            idle_today.streak, 2,
            "the chain ending yesterday still counts"
        );

        let live = SessionInfo {
            left: 1,
            right: 1,
            ..SessionInfo::default()
        };
        let practiced_today = store.today(&live, 10, 0);
        assert_eq!(practiced_today.streak, 3, "today extends the chain");
        assert_eq!(
            practiced_today.days, 2,
            "stored days do not include the live run"
        );
    }
}

#[cfg(test)]
mod code_variant_tests {
    use super::*;

    fn dict() -> Dictionary {
        Dictionary::parse_str(
            "你\tfl\n你\tfll\n你\tflll\n好\tvb\n你好\tflvb\n，\td\n。\te\n……\ts\n——\ti\n：“\tq\n！\ta\n",
        )
        .unwrap()
    }

    #[test]
    fn every_spelling_is_reported_shortest_first() {
        let dict = dict();
        let codes = dict.codes_for("你");
        assert_eq!(codes, ["fl", "fll", "flll"]);
        let ideal = ideal_codes("你", &dict, 0);
        assert_eq!(ideal.segments[0].code, "fl");
        assert_eq!(ideal.segments[0].codes.len(), 3);
        assert_eq!(ideal.segments[0].codes[2].code, "flll");
    }

    #[test]
    fn ideal_length_uses_the_shortest_spelling() {
        let ideal = ideal_codes("你", &dict(), 0);
        assert_eq!(ideal.keys, 2, "fl is two keys and the first candidate");
        let long = ideal_codes("你好", &dict(), 0);
        assert_eq!(long.segments.len(), 1);
        assert_eq!(long.segments[0].code, "flvb");
    }

    #[test]
    fn punctuation_shortcuts_are_used_and_counted() {
        let ideal = ideal_codes("……", &dict(), 0);
        assert_eq!(ideal.keys, 1, "the table spells the pair with one key");
        assert_eq!(ideal.segments.len(), 1);
        assert_eq!(ideal.segments[0].code, "s");
    }

    #[test]
    fn an_unlisted_punctuation_mark_is_a_direct_key() {
        let ideal = ideal_codes("，。", &dict(), 0);
        assert_eq!(ideal.segments.len(), 2, "each mark is one key of its own");
        assert_eq!(ideal.keys, 2);
        assert!(ideal
            .segments
            .iter()
            .all(|segment| !segment.code.is_empty()));
    }

    #[test]
    fn punctuation_outside_the_table_shows_its_key() {
        let ideal = ideal_codes("？", &Dictionary::parse_str("你\tfl\n").unwrap(), 0);
        assert_eq!(ideal.keys, 1);
        assert_eq!(ideal.segments.len(), 1);
        assert_eq!(ideal.segments[0].code, "?", "the key that types it");
    }

    #[test]
    fn a_character_with_no_single_key_has_no_hint() {
        let glyph = "\u{2014}";
        let table = Dictionary::parse_str("你\tfl\n").unwrap();
        let ideal = ideal_codes(&format!("{glyph}{glyph}"), &table, 0);
        assert_eq!(ideal.keys, 2);
        assert!(ideal.segments.iter().all(|segment| segment.code.is_empty()));
    }

    #[test]
    fn a_table_code_beats_a_plain_key_on_equal_cost() {
        let ideal = ideal_codes("！", &dict(), 0);
        assert_eq!(ideal.keys, 1);
        assert_eq!(
            ideal.segments[0].code, "a",
            "the table spelling is the hint"
        );
    }

    #[test]
    fn ideal_length_covers_punctuation_the_same_way_it_counts_characters() {
        // The paragraph counts five characters and eight keys: 你(fl) 好(vb)
        // as the word 你好(flvb), then ，(d), 。(e) and 你(fl). The punctuation
        // is covered and priced like the text around it.
        let text = "你好，。你";
        let ideal = ideal_codes(text, &dict(), 0);
        assert_eq!(text.chars().count(), 5);
        assert_eq!(ideal.keys, 8, "flvb d e fl");
        let segments: usize = ideal
            .segments
            .iter()
            .map(|segment| segment.end - segment.start)
            .sum();
        assert_eq!(
            segments, 5,
            "every target character is covered exactly once"
        );
    }

    #[test]
    fn hints_carry_all_spellings() {
        let host = PracticeHost::new(PracticeStore::in_memory());
        let dir = std::env::temp_dir().join(format!("hime-variants-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let table = dir.join("table.txt");
        fs::write(&table, "你\tfl\n你\tfll\n你\tflll\n好\tvb\n").unwrap();
        let answer = host.handle(
            &serde_json::json!({ "op": "configure", "table": table, "kind": 2 }).to_string(),
        );
        assert!(answer.contains("\"ok\":true"), "{answer}");
        host.handle(&serde_json::json!({ "op": "load", "text": "你好" }).to_string());
        let state = host.handle(&serde_json::json!({ "op": "state" }).to_string());
        let json: serde_json::Value = serde_json::from_str(&state).unwrap();
        let hints = json["state"]["hints"].as_array().unwrap();
        assert_eq!(hints[0]["text"], "你");
        assert_eq!(hints[0]["code"], "fl");
        assert_eq!(hints[0]["codes"].as_array().unwrap().len(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
}
