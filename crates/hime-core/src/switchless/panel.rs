//! Switchless Action Hub data models, Mandarin tone bucketing, syllable-level
//! character lookup (`拼音选字`), Simplified/Traditional previews (`简繁字体`),
//! persisted user lexicon memory (`词库记忆`), and categorized punctuation &
//! emoji palettes for the 5-tab floating popover panel.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::pinyin::syllables::syllabifications;
use crate::pinyin::PinyinLexicon;
use crate::shuangpin::special::strip_pinyin_tones;
use crate::shuangpin::SharedTables;

/// Maximum entries persisted in `<config_dir>/switchless/memory.json`.
pub const MAX_MEMORY_ENTRIES: usize = 200;

/// One categorized grid section for the Punctuation (`4 标点`) or Emoji (`5 表情`) tabs.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CategoryPalette {
    pub id: &'static str,
    pub label: &'static str,
    pub items: &'static [&'static str],
}

/// Categorized punctuation tables for Tab 4 (`标点`).
pub const PUNCTUATION_CATEGORIES: &[CategoryPalette] = &[
    CategoryPalette {
        id: "common",
        label: "常用标点",
        items: &["、", "。", "，", "？", "！", "；", "：", "……", "——", "·", "～", "¥"],
    },
    CategoryPalette {
        id: "brackets",
        label: "括号引号",
        items: &[
            "「", "」", "『", "』", "《", "》", "（", "）", "【", "】", "“", "”", "‘", "’",
            "〈", "〉", "〔", "〕", "［", "］", "｛", "｝",
        ],
    },
    CategoryPalette {
        id: "arrows",
        label: "箭头标记",
        items: &[
            "→", "←", "↑", "↓", "↔", "⇒", "⇐", "⇔", "↗", "↘", "✓", "✗", "★", "☆", "●",
            "○", "◆", "◇", "▶", "•", "※",
        ],
    },
    CategoryPalette {
        id: "math",
        label: "数学运算",
        items: &[
            "±", "×", "÷", "≈", "≠", "≤", "≥", "∞", "∑", "∏", "√", "∫", "∂", "∆", "π",
            "°", "‰", "²", "³", "∈", "⊂",
        ],
    },
    CategoryPalette {
        id: "currency",
        label: "货币单位",
        items: &[
            "¥", "$", "€", "£", "₩", "₽", "₹", "₿", "¢", "℃", "℉", "㎡", "㎞", "㎏", "㎖",
            "％", "§", "№", "™", "©", "®",
        ],
    },
    CategoryPalette {
        id: "numbering",
        label: "编号序号",
        items: &[
            "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", "⑴", "⑵", "⑶", "⑷", "⑸",
            "一", "二", "三", "Ⅰ", "Ⅱ", "Ⅲ",
        ],
    },
];

/// Categorized emoji tables for Tab 5 (`表情`).
pub const EMOJI_CATEGORIES: &[CategoryPalette] = &[
    CategoryPalette {
        id: "frequent",
        label: "常用表情",
        items: &[
            "😂", "🤣", "😊", "🥰", "😭", "🙏", "👍", "❤️",
            "🔥", "🎉", "✨", "🤔", "😅", "😍", "🙌", "👏",
            "💯", "😎", "🥳", "🥺", "😘", "🤗", "🫶", "💪",
            "👌", "👀", "🤝", "🚀", "✅", "💡", "🫡", "🫠",
        ],
    },
    CategoryPalette {
        id: "smileys",
        label: "笑脸情绪",
        items: &[
            "😀", "😃", "😄", "😁", "😆", "🥹", "🥲", "😉",
            "😌", "😍", "🥰", "😘", "😗", "😙", "😚", "😋",
            "😛", "😝", "😜", "🤪", "🤨", "🧐", "🤓", "😎",
            "🥸", "🤩", "🥳", "😏", "😒", "😞", "😔", "😟",
        ],
    },
    CategoryPalette {
        id: "gestures",
        label: "人物手势",
        items: &[
            "👋", "🤚", "🖐️", "✋", "🖖", "👌", "🤌", "🤏",
            "✌️", "🤞", "🫰", "🤟", "🤘", "🤙", "👈", "👉",
            "👆", "👇", "☝️", "👍", "👎", "✊", "👊", "🤛",
            "🤜", "👏", "🙌", "🫶", "👐", "🤲", "🤝", "🙏",
        ],
    },
    CategoryPalette {
        id: "nature",
        label: "动物自然",
        items: &[
            "🐶", "🐱", "🐭", "🐹", "🐰", "🦊", "🐻", "🐼",
            "🐨", "🐯", "🦁", "🐮", "🐷", "🐸", "🐵", "🐔",
            "🐧", "🐦", "🦆", "🦅", "🦉", "🦄", "🐝", "🦋",
            "🌸", "🌼", "🌻", "🍀", "🌈", "☀️", "🌙", "⭐",
        ],
    },
    CategoryPalette {
        id: "food",
        label: "食物饮品",
        items: &[
            "🍎", "🍊", "🍋", "🍉", "🍇", "🍓", "🫐", "🍒",
            "🍑", "🥭", "🍍", "🥥", "🥑", "🍅", "🥐", "🍞",
            "🧀", "🍳", "🍔", "🍟", "🍕", "🌭", "🍜", "🍣",
            "🍱", "🥟", "🍰", "🧁", "☕", "🍵", "🧋", "🍺",
        ],
    },
    CategoryPalette {
        id: "travel",
        label: "旅行地点",
        items: &[
            "🚗", "🚕", "🚌", "🚑", "🚒", "✈️", "🚀", "🛸",
            "⛵", "🚂", "🏠", "🏢", "🏥", "🏫", "🗼", "🗽",
            "⛲", "⛺", "🏖️", "🏔️", "🌋", "🗾", "🌍", "🧭",
            "🌠", "🎆", "🎇", "🌇", "🌃", "🌉", "🎡", "🎢",
        ],
    },
];

/// Supported target languages for Tab 2 (`润色` → `换语言`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TranslateTargetSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub prompt_name: &'static str,
}

pub const TRANSLATE_TARGETS: &[TranslateTargetSpec] = &[
    TranslateTargetSpec { id: "en", label: "English", prompt_name: "natural, idiomatic English" },
    TranslateTargetSpec { id: "zh-Hans", label: "简体中文", prompt_name: "natural Simplified Chinese (简体中文)" },
    TranslateTargetSpec { id: "zh-Hant", label: "繁體中文", prompt_name: "natural Traditional Chinese (繁體中文)" },
    TranslateTargetSpec { id: "ja", label: "日本語", prompt_name: "natural Japanese (日本語)" },
    TranslateTargetSpec { id: "ko", label: "한국어", prompt_name: "natural Korean (한국어)" },
    TranslateTargetSpec { id: "fr", label: "Français", prompt_name: "natural French (Français)" },
    TranslateTargetSpec { id: "de", label: "Deutsch", prompt_name: "natural German (Deutsch)" },
    TranslateTargetSpec { id: "es", label: "Español", prompt_name: "natural Spanish (Español)" },
];

/// Look up translation target metadata by id.
#[must_use]
pub fn find_translate_target(id: &str) -> Option<&'static TranslateTargetSpec> {
    TRANSLATE_TARGETS.iter().find(|t| t.id.eq_ignore_ascii_case(id))
}

/// One tone filter bucket for a syllable in Tab 1 (`转换` → `拼音选字`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwitchlessToneBucket {
    /// `0` = 全部, `1..=4` = 阴平/阳平/上声/去声, `5` = 轻声.
    pub tone: u8,
    /// Display label (`"全部"`, `"hāi"`, `"hái"`, `"hǎi"`, `"hài"`, `"·hai"`).
    pub label: String,
    /// Frequency-ranked single Hanzi candidates matching this tone.
    pub chars: Vec<String>,
}

/// One editable character / syllable slot in Tab 1 (`转换` → `拼音选字`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwitchlessSyllableSlot {
    /// 0-based character index inside `SwitchlessInspectResult::target_text`
    /// (`usize::MAX` when `target_text` is raw unconverted pinyin and replacing
    /// commits/replaces the whole syllable or decoded phrase).
    pub char_index: usize,
    /// Current character at this slot (or empty for raw pinyin).
    pub current_char: String,
    /// Plain ASCII Mandarin syllable (e.g. `"hai"`).
    pub pinyin: String,
    /// Tone filter buckets (`全部`, `1声`..`4声`, `轻声`).
    pub tones: Vec<SwitchlessToneBucket>,
}

/// Complete inspection payload backing Tab 1 (`转换`: `拼音选字` / `候选词` / `简繁字体` / `词库记忆`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwitchlessInspectResult {
    /// Text being inspected (decoded Chinese or raw draft).
    pub target_text: String,
    /// Exact text in the host editor to replace when an item is picked.
    pub expected_original: String,
    /// UTF-16 code unit length of `expected_original`.
    pub replace_utf16_len: usize,
    /// Whether `expected_original` came from an active host selection.
    pub from_selection: bool,
    /// Active Hime scheme family label (`"全拼"`, `"双拼"`, `"形码整句"`, `"形码"`).
    pub scheme_label: String,
    /// Whether one-click Revert is currently available.
    pub can_revert: bool,
    /// Per-character syllable slots for `拼音选字`.
    pub syllables: Vec<SwitchlessSyllableSlot>,
    /// Multi-character / sentence candidates for `候选词`.
    pub candidates: Vec<String>,
    /// Simplified Chinese conversion preview (`0 ms`).
    pub simplified: String,
    /// Traditional Chinese conversion preview (`0 ms`).
    pub traditional: String,
    /// User-remembered custom phrases for `词库记忆`.
    pub memory_entries: Vec<String>,
}

/// Detect the Mandarin tone number (`1..=4`, or `5` for neutral/unmarked) of a
/// tone-marked pinyin syllable such as `"hāi"` → `1`, `"hái"` → `2`, `"hǎi"` → `3`,
/// `"hài"` → `4`, `"de"` → `5`.
#[must_use]
pub fn detect_pinyin_tone(marked: &str) -> u8 {
    for ch in marked.chars() {
        match ch {
            'ā' | 'ē' | 'ī' | 'ō' | 'ū' | 'ǖ' => return 1,
            'á' | 'é' | 'í' | 'ó' | 'ú' | 'ǘ' | 'ń' | 'ḿ' => return 2,
            'ǎ' | 'ě' | 'ǐ' | 'ǒ' | 'ǔ' | 'ǚ' | 'ň' => return 3,
            'à' | 'è' | 'ì' | 'ò' | 'ù' | 'ǜ' | 'ǹ' => return 4,
            _ => {}
        }
    }
    5
}

/// Format a plain ASCII Mandarin syllable with standard tone marks (`1..=4`) or
/// neutral dot prefix (`5`, e.g. `"·hai"`).
#[must_use]
pub fn format_syllable_with_tone(plain: &str, tone: u8) -> String {
    let lower = plain.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    let display_base = lower.replace('v', "ü");
    if tone == 0 {
        return display_base;
    }
    if tone >= 5 {
        return format!("·{display_base}");
    }

    // Standard Pinyin tone-mark placement rules:
    // 1. Always on `a` or `e` if present.
    // 2. Otherwise on `o` in `ou`.
    // 3. Otherwise on the LAST vowel (`i`, `u`, `ü`, `o`).
    let chars: Vec<char> = display_base.chars().collect();
    let target_idx = chars
        .iter()
        .position(|&c| c == 'a' || c == 'e')
        .or_else(|| {
            if display_base.contains("ou") {
                chars.iter().position(|&c| c == 'o')
            } else {
                None
            }
        })
        .or_else(|| {
            chars
                .iter()
                .rposition(|&c| matches!(c, 'i' | 'u' | 'ü' | 'o'))
        });

    let Some(idx) = target_idx else {
        return display_base;
    };

    let marked = match (chars[idx], tone) {
        ('a', 1) => 'ā', ('a', 2) => 'á', ('a', 3) => 'ǎ', ('a', 4) => 'à',
        ('e', 1) => 'ē', ('e', 2) => 'é', ('e', 3) => 'ě', ('e', 4) => 'è',
        ('i', 1) => 'ī', ('i', 2) => 'í', ('i', 3) => 'ǐ', ('i', 4) => 'ì',
        ('o', 1) => 'ō', ('o', 2) => 'ó', ('o', 3) => 'ǒ', ('o', 4) => 'ò',
        ('u', 1) => 'ū', ('u', 2) => 'ú', ('u', 3) => 'ǔ', ('u', 4) => 'ù',
        ('ü', 1) => 'ǖ', ('ü', 2) => 'ǘ', ('ü', 3) => 'ǚ', ('ü', 4) => 'ǜ',
        (other, _) => other,
    };

    let mut out = String::with_capacity(display_base.len() + 2);
    for (i, ch) in chars.into_iter().enumerate() {
        out.push(if i == idx { marked } else { ch });
    }
    out
}

/// Build the tone-bucketed single-character grid for one plain ASCII syllable
/// using Hime's `PinyinLexicon` + `PinyinHintDb`.
#[must_use]
pub fn build_syllable_tone_buckets(
    plain_syllable: &str,
    lexicon: Option<&PinyinLexicon>,
    shared: Option<&SharedTables>,
    max_all: usize,
) -> Vec<SwitchlessToneBucket> {
    let normalized = plain_syllable.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Vec::new();
    }

    let mut all_chars: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    if let Some(lex) = lexicon {
        // Query a generous slice and keep single Hanzi entries in frequency order.
        for m in lex.lookup(&normalized, max_all.saturating_mul(3).max(96)) {
            if m.text.chars().count() == 1 && seen.insert(m.text.clone()) {
                all_chars.push(m.text);
                if all_chars.len() >= max_all {
                    break;
                }
            }
        }
    }

    let mut by_tone: [Vec<String>; 5] = Default::default();
    for ch_str in &all_chars {
        let Some(ch) = ch_str.chars().next() else { continue };
        let mut matched_tones: u8 = 0; // bitmask for tones 1..=5
        if let Some(hint_str) = shared.and_then(|s| s.pinyin_hint.hint(ch)) {
            for raw_reading in hint_str.split([' ', ',', ';', '〔', '〕', '｜', '|', '/']) {
                let raw_reading = raw_reading.trim();
                if raw_reading.is_empty() {
                    continue;
                }
                let ascii = strip_pinyin_tones(raw_reading);
                if ascii == normalized {
                    let t = detect_pinyin_tone(raw_reading);
                    if (1..=5).contains(&t) {
                        matched_tones |= 1u8 << (t - 1);
                    }
                }
            }
        }
        for tone_idx in 0..5usize {
            if (matched_tones & (1u8 << tone_idx)) != 0 {
                by_tone[tone_idx].push(ch_str.clone());
            }
        }
    }

    let mut buckets = Vec::with_capacity(6);
    buckets.push(SwitchlessToneBucket {
        tone: 0,
        label: "全部".to_owned(),
        chars: all_chars,
    });
    for tone in 1u8..=5 {
        let chars = std::mem::take(&mut by_tone[(tone - 1) as usize]);
        buckets.push(SwitchlessToneBucket {
            tone,
            label: format_syllable_with_tone(&normalized, tone),
            chars,
        });
    }
    buckets
}

/// Extract per-character syllable slots for `target_text` (works for both
/// already-converted Chinese text like `"还输入法"` and unconverted continuous
/// Pinyin like `"haishurufa"`).
#[must_use]
pub fn build_inspect_syllables(
    target_text: &str,
    lexicon: Option<&PinyinLexicon>,
    shared: Option<&SharedTables>,
) -> Vec<SwitchlessSyllableSlot> {
    let mut slots = Vec::new();
    let has_cjk = target_text.chars().any(is_han_char);

    if has_cjk {
        for (idx, ch) in target_text.chars().enumerate() {
            if !is_han_char(ch) {
                continue;
            }
            let pinyin = primary_pinyin_for_char(ch, shared);
            if pinyin.is_empty() {
                continue;
            }
            let tones = build_syllable_tone_buckets(&pinyin, lexicon, shared, 28);
            slots.push(SwitchlessSyllableSlot {
                char_index: idx,
                current_char: ch.to_string(),
                pinyin,
                tones,
            });
            if slots.len() >= 12 {
                break;
            }
        }
    } else {
        // Pure Latin / Pinyin draft: segment into syllables so the user can
        // still browse tone-filtered Hanzi per syllable.
        let alpha_only: String = target_text
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if let Some(seg) = syllabifications(&alpha_only, 1).into_iter().next() {
            for syl in seg.into_iter().take(12) {
                let tones = build_syllable_tone_buckets(&syl, lexicon, shared, 28);
                if tones.first().is_some_and(|b| !b.chars.is_empty()) {
                    slots.push(SwitchlessSyllableSlot {
                        char_index: usize::MAX,
                        current_char: String::new(),
                        pinyin: syl,
                        tones,
                    });
                }
            }
        }
    }

    slots
}

/// Primary ASCII pinyin syllable for one Hanzi character using `PinyinHintDb`.
#[must_use]
pub fn primary_pinyin_for_char(ch: char, shared: Option<&SharedTables>) -> String {
    let Some(hint) = shared.and_then(|s| s.pinyin_hint.hint(ch)) else {
        return String::new();
    };
    for raw in hint.split([' ', ',', ';', '〔', '〕', '｜', '|', '/']) {
        let ascii = strip_pinyin_tones(raw.trim());
        if !ascii.is_empty() {
            return ascii;
        }
    }
    String::new()
}

/// Build whole-word / whole-phrase local candidates for `target_text` using
/// `PinyinLexicon` (lookup by joined pinyin of the Chinese phrase or raw pinyin).
#[must_use]
pub fn build_inspect_candidates(
    target_text: &str,
    extra_candidates: &[String],
    lexicon: Option<&PinyinLexicon>,
    shared: Option<&SharedTables>,
    limit: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for c in extra_candidates {
        let trimmed = c.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
            if out.len() >= limit {
                return out;
            }
        }
    }

    let Some(lex) = lexicon else {
        return out;
    };

    let query: String = if target_text.chars().any(is_han_char) {
        target_text
            .chars()
            .filter(|&c| is_han_char(c))
            .map(|c| primary_pinyin_for_char(c, shared))
            .collect()
    } else {
        target_text
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };

    if !query.is_empty() && query.len() <= 32 {
        for m in lex.lookup(&query, limit.saturating_mul(2)) {
            if !m.text.is_empty() && seen.insert(m.text.clone()) {
                out.push(m.text);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }

    out
}

fn is_han_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3007
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x323AF
    )
}

// ---------------------------------------------------------------------------
// Persisted Switchless Lexicon Memory (`<config_dir>/switchless/memory.json`)
// ---------------------------------------------------------------------------

fn memory_file_path() -> Option<PathBuf> {
    paths::switchless_dir().map(|dir| dir.join("memory.json"))
}

/// Load persisted Switchless custom memory phrases (MRU order).
#[must_use]
pub fn load_memory_entries() -> Vec<String> {
    let Some(path) = memory_file_path() else {
        return Vec::new();
    };
    load_memory_from_path(&path)
}

#[must_use]
pub fn load_memory_from_path(path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
}

pub fn save_memory_to_path(path: &Path, entries: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(entries)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Add (or bump to front) one phrase in `<config_dir>/switchless/memory.json`.
pub fn add_memory_entry(phrase: &str) -> Vec<String> {
    let trimmed = phrase.trim();
    let mut entries = load_memory_entries();
    if trimmed.is_empty() {
        return entries;
    }
    entries.retain(|e| e != trimmed);
    entries.insert(0, trimmed.to_owned());
    entries.truncate(MAX_MEMORY_ENTRIES);
    if let Some(path) = memory_file_path() {
        let _ = save_memory_to_path(&path, &entries);
    }
    entries
}

/// Remove one phrase from `<config_dir>/switchless/memory.json`.
pub fn remove_memory_entry(phrase: &str) -> Vec<String> {
    let trimmed = phrase.trim();
    let mut entries = load_memory_entries();
    entries.retain(|e| e != trimmed);
    if let Some(path) = memory_file_path() {
        let _ = save_memory_to_path(&path, &entries);
    }
    entries
}
