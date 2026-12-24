//! Switchless Action Hub data models, Mandarin tone bucketing, syllable-level
//! character lookup (`拼音选字`), Simplified/Traditional previews (`简繁字体`),
//! persisted user lexicon memory (`词库记忆`), and categorized punctuation &
//! emoji palettes for the 5-tab floating popover panel.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{CodeType, FuzzyPinyin};
use crate::dictionary::Dictionary;
use crate::paths;
use crate::pinyin::syllables::syllabifications;
use crate::pinyin::{DoublePinyin, PinyinLexicon};
use crate::sentence::SentenceEngine;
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

/// Complete inspection payload backing Tab 1 (`转换`: scheme char picker / `候选词` / `翻译` / `简繁字体` / `词库记忆`).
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
    /// Scheme-aware Tab 1 section title (`"拼音选字"` / `"双拼选字"` / `"形码选字"`).
    pub char_picker_title: String,
    /// Scheme-aware empty-state hint shown when no text/code is active yet.
    pub char_picker_hint: String,
    /// Whether one-click Revert is currently available.
    pub can_revert: bool,
    /// Per-character code/syllable slots for the active scheme's character picker.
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

/// Dynamic Tab 1 character-picker title for each Hime `CodeType`.
#[must_use]
pub const fn char_picker_title(code_type: CodeType) -> &'static str {
    match code_type {
        CodeType::Quanpin => "拼音选字",
        CodeType::Shuangpin => "双拼选字",
        CodeType::Xingma | CodeType::XingmaSentence => "形码选字",
    }
}

/// Dynamic empty-state guidance matching the active Hime `CodeType`.
#[must_use]
pub const fn char_picker_empty_hint(code_type: CodeType) -> &'static str {
    match code_type {
        CodeType::Quanpin => "选中或输入拼音或中文后双击触发键，即可按音节与四声精准选字",
        CodeType::Shuangpin => "选中或输入双拼编码或中文后双击触发键，即可按双拼键位与声调选字",
        CodeType::Xingma | CodeType::XingmaSentence => {
            "选中或输入当前方案形码编码或中文后双击触发键，即可按方案编码与简全码选字"
        }
    }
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

/// Build tone/reading buckets for a Shuangpin 2-key pair (which may decode to
/// one or more full-pinyin syllables via `DoublePinyin::pair_syllables`).
fn build_shuangpin_pair_buckets(
    syllables: &[String],
    lexicon: Option<&PinyinLexicon>,
    shared: Option<&SharedTables>,
    max_all: usize,
) -> Vec<SwitchlessToneBucket> {
    if syllables.is_empty() {
        return Vec::new();
    }
    if syllables.len() == 1 {
        return build_syllable_tone_buckets(&syllables[0], lexicon, shared, max_all);
    }

    // Multiple full-pinyin syllables share this 2-key Shuangpin pair:
    // bucket 0 = "全部", followed by one bucket per syllable, plus tone filters
    // for the primary syllable.
    let mut all_chars: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut per_syl_buckets: Vec<SwitchlessToneBucket> = Vec::new();

    for (idx, syl) in syllables.iter().enumerate() {
        let mut syl_chars: Vec<String> = Vec::new();
        let mut syl_seen: HashSet<String> = HashSet::new();
        if let Some(lex) = lexicon {
            for m in lex.lookup(syl, max_all.saturating_mul(2).max(64)) {
                if m.text.chars().count() == 1 {
                    if syl_seen.insert(m.text.clone()) && syl_chars.len() < max_all {
                        syl_chars.push(m.text.clone());
                    }
                    if seen.insert(m.text.clone()) && all_chars.len() < max_all {
                        all_chars.push(m.text);
                    }
                }
            }
        }
        if !syl_chars.is_empty() {
            per_syl_buckets.push(SwitchlessToneBucket {
                tone: (idx + 1) as u8,
                label: syl.clone(),
                chars: syl_chars,
            });
        }
    }

    let mut buckets = Vec::with_capacity(1 + per_syl_buckets.len());
    buckets.push(SwitchlessToneBucket {
        tone: 0,
        label: "全部".to_owned(),
        chars: all_chars,
    });
    buckets.extend(per_syl_buckets);
    buckets
}

/// Build scheme-native character picker slots for 双拼 (`DoublePinyin` layouts
/// such as 小鹤双拼 / 自然码双拼): Row 1 shows 2-key Shuangpin codes (`hl`, `uu`,
/// `ru`, `fa` / `ni`, `hc`), Row 2 filters by tones or decoded syllables.
#[must_use]
pub fn build_shuangpin_inspect_slots(
    target_text: &str,
    map: &DoublePinyin,
    flykeys: bool,
    fuzzy: FuzzyPinyin,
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
            let py = primary_pinyin_for_char(ch, shared);
            if py.is_empty() {
                continue;
            }
            let (unit_label, decoded_syls) = if let Some([a, b]) = map.encode_syllable(&py) {
                let sp = format!("{}{}", char::from(a), char::from(b));
                let mut syls = map.pair_syllables(a, b, flykeys, fuzzy);
                if !syls.iter().any(|s| s == &py) {
                    syls.insert(0, py.clone());
                } else if let Some(pos) = syls.iter().position(|s| s == &py) {
                    if pos > 0 {
                        let primary = syls.remove(pos);
                        syls.insert(0, primary);
                    }
                }
                (sp, syls)
            } else {
                (py.clone(), vec![py])
            };
            let tones = build_shuangpin_pair_buckets(&decoded_syls, lexicon, shared, 28);
            slots.push(SwitchlessSyllableSlot {
                char_index: idx,
                current_char: ch.to_string(),
                pinyin: unit_label,
                tones,
            });
            if slots.len() >= 12 {
                break;
            }
        }
    } else {
        // Unconverted Shuangpin keys (e.g. `nihc` -> `[ni] [hc]`).
        let bytes: Vec<u8> = target_text
            .bytes()
            .filter(u8::is_ascii_alphabetic)
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let mut i = 0;
        while i + 1 < bytes.len() && slots.len() < 12 {
            let a = bytes[i];
            let b = bytes[i + 1];
            let sp = format!("{}{}", char::from(a), char::from(b));
            let syls = map.pair_syllables(a, b, flykeys, fuzzy);
            let tones = build_shuangpin_pair_buckets(&syls, lexicon, shared, 28);
            if tones.first().is_some_and(|bk| !bk.chars.is_empty()) {
                slots.push(SwitchlessSyllableSlot {
                    char_index: usize::MAX,
                    current_char: String::new(),
                    pinyin: sp,
                    tones,
                });
            }
            i += 2;
        }
    }

    slots
}

/// Build filter buckets (`全部`, exact codes longest-first, and optional prefix
/// expansion) for one 形码 word-table character or raw shape code.
fn build_xingma_code_buckets(
    codes: &[String],
    full_code: &str,
    dict: &Dictionary,
    max_all: usize,
) -> Vec<SwitchlessToneBucket> {
    let mut all_chars: Vec<String> = Vec::new();
    let mut seen_all: HashSet<String> = HashSet::new();
    let mut sub_buckets: Vec<SwitchlessToneBucket> = Vec::new();
    let mut next_id: u8 = 1;

    // Order distinct codes longest (full code) first so exact full-code 重码 sits first.
    let mut ordered: Vec<String> = Vec::new();
    if !full_code.is_empty() {
        ordered.push(full_code.to_owned());
    }
    for c in codes.iter().rev() {
        if !c.is_empty() && !ordered.contains(c) {
            ordered.push(c.clone());
        }
    }

    for code in &ordered {
        let exact = dict.exact_single_chars(code, max_all);
        for ch in &exact {
            if seen_all.insert(ch.clone()) && all_chars.len() < max_all {
                all_chars.push(ch.clone());
            }
        }
        if !exact.is_empty() {
            sub_buckets.push(SwitchlessToneBucket {
                tone: next_id,
                label: code.clone(),
                chars: exact,
            });
            next_id = next_id.saturating_add(1);
        }
    }

    // Prefix expansion (同根字 / 延展编码): add `{full}*` or `{full[..n-1]}*` when helpful.
    let prefix_candidates = if full_code.len() >= 2 {
        let full_pref: Vec<String> = dict
            .lookup(full_code, max_all.saturating_mul(2))
            .into_iter()
            .map(|c| c.text)
            .filter(|t| t.chars().count() == 1)
            .collect();
        if full_pref.len() > sub_buckets.first().map_or(0, |b| b.chars.len()) {
            Some((format!("{full_code}*"), full_pref))
        } else if full_code.len() >= 3 {
            let stem = &full_code[..full_code.len() - 1];
            let stem_pref: Vec<String> = dict
                .lookup(stem, max_all.saturating_mul(2))
                .into_iter()
                .map(|c| c.text)
                .filter(|t| t.chars().count() == 1)
                .collect();
            if !stem_pref.is_empty() {
                Some((format!("{stem}*"), stem_pref))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    if let Some((label, raw_pref)) = prefix_candidates {
        let mut dedup_pref = Vec::new();
        let mut seen_p = HashSet::new();
        for ch in raw_pref {
            if seen_p.insert(ch.clone()) && dedup_pref.len() < max_all {
                dedup_pref.push(ch.clone());
            }
            if seen_all.insert(ch.clone()) && all_chars.len() < max_all {
                all_chars.push(ch);
            }
        }
        if !dedup_pref.is_empty() {
            sub_buckets.push(SwitchlessToneBucket {
                tone: next_id,
                label,
                chars: dedup_pref,
            });
        }
    }

    let mut buckets = Vec::with_capacity(1 + sub_buckets.len());
    buckets.push(SwitchlessToneBucket {
        tone: 0,
        label: "全部".to_owned(),
        chars: all_chars,
    });
    buckets.extend(sub_buckets);
    buckets
}

/// Build scheme-native character picker slots for 形码词表 (`CodeType::Xingma`).
#[must_use]
pub fn build_xingma_inspect_slots(
    target_text: &str,
    dict: &Dictionary,
) -> Vec<SwitchlessSyllableSlot> {
    let mut slots = Vec::new();
    let has_cjk = target_text.chars().any(is_han_char);

    if has_cjk {
        for (idx, ch) in target_text.chars().enumerate() {
            if !is_han_char(ch) {
                continue;
            }
            let ch_str = ch.to_string();
            let codes = dict.codes_for(&ch_str);
            let full_code = dict
                .code_for(&ch_str)
                .or_else(|| codes.last().map(String::as_str))
                .unwrap_or("");
            if full_code.is_empty() {
                continue;
            }
            let tones = build_xingma_code_buckets(codes, full_code, dict, 28);
            slots.push(SwitchlessSyllableSlot {
                char_index: idx,
                current_char: ch_str,
                pinyin: full_code.to_owned(),
                tones,
            });
            if slots.len() >= 12 {
                break;
            }
        }
    } else {
        for tok in target_text.split_whitespace().take(12) {
            let code: String = tok
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if code.is_empty() {
                continue;
            }
            let tones = build_xingma_code_buckets(std::slice::from_ref(&code), &code, dict, 28);
            if tones.first().is_some_and(|b| !b.chars.is_empty()) {
                slots.push(SwitchlessSyllableSlot {
                    char_index: usize::MAX,
                    current_char: String::new(),
                    pinyin: code,
                    tones,
                });
            }
        }
    }

    slots
}

/// Build filter buckets (`全部`, exact codes longest-first, and optional same-root
/// prefix expansion) for one 形码整句 character or segmented code.
pub(crate) fn build_sentence_code_buckets(
    codes: &[String],
    full_code: &str,
    lex: &crate::sentence::SentenceLexicon,
    max_all: usize,
) -> Vec<SwitchlessToneBucket> {
    let mut all_chars: Vec<String> = Vec::new();
    let mut seen_all: HashSet<String> = HashSet::new();
    let mut sub_buckets: Vec<SwitchlessToneBucket> = Vec::new();
    let mut next_id: u8 = 1;

    let mut ordered: Vec<String> = Vec::new();
    if !full_code.is_empty() {
        ordered.push(full_code.to_owned());
    }
    for c in codes.iter().rev() {
        if !c.is_empty() && !ordered.contains(c) {
            ordered.push(c.clone());
        }
    }

    for code in &ordered {
        let mut exact: Vec<(u16, &str)> = lex
            .edges(code)
            .into_iter()
            .flatten()
            .filter(|e| e.text.chars().count() == 1)
            .map(|e| (e.rank, e.text.as_str()))
            .collect();
        exact.sort_by_key(|&(rank, _)| rank);

        let mut chars = Vec::new();
        let mut seen_code = HashSet::new();
        for (_, txt) in exact {
            if seen_code.insert(txt) && chars.len() < max_all {
                chars.push(txt.to_owned());
            }
            if seen_all.insert(txt.to_owned()) && all_chars.len() < max_all {
                all_chars.push(txt.to_owned());
            }
        }
        if !chars.is_empty() {
            sub_buckets.push(SwitchlessToneBucket {
                tone: next_id,
                label: code.clone(),
                chars,
            });
            next_id = next_id.saturating_add(1);
        }
    }

    // Add same-root prefix expansion (`{full}*` or `{full[..n-1]}*`) when it yields
    // extra single-char candidates beyond exact matches.
    let prefix_bucket = if !full_code.is_empty() && lex.is_proper_prefix(full_code) {
        let pref = lex.prefix_single_chars(full_code, max_all);
        if pref.len() > sub_buckets.first().map_or(0, |b| b.chars.len()) {
            Some((format!("{full_code}*"), pref))
        } else {
            None
        }
    } else if full_code.len() >= 3 {
        let stem = &full_code[..full_code.len() - 1];
        let pref = lex.prefix_single_chars(stem, max_all);
        if !pref.is_empty() {
            Some((format!("{stem}*"), pref))
        } else {
            None
        }
    } else {
        None
    };

    if let Some((label, pref_chars)) = prefix_bucket {
        for ch in &pref_chars {
            if seen_all.insert(ch.clone()) && all_chars.len() < max_all {
                all_chars.push(ch.clone());
            }
        }
        sub_buckets.push(SwitchlessToneBucket {
            tone: next_id,
            label,
            chars: pref_chars,
        });
    }

    let mut buckets = Vec::with_capacity(1 + sub_buckets.len());
    buckets.push(SwitchlessToneBucket {
        tone: 0,
        label: "全部".to_owned(),
        chars: all_chars,
    });
    buckets.extend(sub_buckets);
    buckets
}

/// Build scheme-native character picker slots for 形码整句 (`CodeType::XingmaSentence`,
/// e.g. 琉璃 / 虎码 / 五笔 / 小明 / 宇浩 / 松烟 / 飞扬 / 梅影 / 大码).
#[must_use]
pub fn build_sentence_inspect_slots(
    target_text: &str,
    engine: &SentenceEngine,
    context: &str,
) -> Vec<SwitchlessSyllableSlot> {
    let mut slots = Vec::new();
    let has_cjk = target_text.chars().any(is_han_char);

    if has_cjk {
        for (idx, ch) in target_text.chars().enumerate() {
            if !is_han_char(ch) {
                continue;
            }
            let ch_str = ch.to_string();
            let codes = engine.lexicon().codes_for(&ch_str);
            let full_code = engine
                .lexicon()
                .code_for(&ch_str)
                .or_else(|| codes.last().map(String::as_str))
                .unwrap_or("");
            if full_code.is_empty() {
                continue;
            }
            let tones = build_sentence_code_buckets(codes, full_code, engine.lexicon(), 28);
            slots.push(SwitchlessSyllableSlot {
                char_index: idx,
                current_char: ch_str,
                pinyin: full_code.to_owned(),
                tones,
            });
            if slots.len() >= 12 {
                break;
            }
        }
    } else {
        // Unconverted continuous or space-separated shape code: segment with the
        // sentence decoder so each code chunk maps cleanly to a scheme slot.
        let clean: String = target_text
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let segments: Vec<String> = if !clean.is_empty() {
            let decoded = engine.decode(&clean, context);
            if let Some(best) = decoded.first() {
                best.segmented
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            } else {
                vec![clean]
            }
        } else {
            Vec::new()
        };

        for seg in segments.into_iter().take(12) {
            let tones = build_sentence_code_buckets(std::slice::from_ref(&seg), &seg, engine.lexicon(), 28);
            if tones.first().is_some_and(|b| !b.chars.is_empty()) {
                slots.push(SwitchlessSyllableSlot {
                    char_index: usize::MAX,
                    current_char: String::new(),
                    pinyin: seg,
                    tones,
                });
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
