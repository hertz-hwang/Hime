//! Synchronous text post-processing pipeline for voice input:
//! 1. Hallucination cleanup (trailing subtitle credits + vocabulary prompt echoes)
//! 2. Spoken stop-phrase stripping
//! 3. Spoken formatting & spoken symbols
//! 4. Filler-word removal
//! 5. Vocabulary sounds-like correction & custom word replacements (with protected terms)
//! 6. Dictation style (Verbatim / Polished / Casual / Notes)
//! 7. CJK spaceless tidying, Chinese Simplified/Traditional (TW/HK) script conversion,
//!    and CJK-Latin automatic spacing
//! 8. Built-in transformations (lowercase, no-trailing-punctuation, etc.)
//! 9. Per-app / per-website mode selection & continuation smart joining

use std::path::Path;
use std::sync::OnceLock;

use hime_core::shuangpin::ScriptConverter;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::settings::{
    ChineseScript, DictationMode, DictationStyle, TextReplacement, VocabularyBoost,
    VocabularyEntry, VoiceSettings,
};

/// Foreground application context captured when dictation starts.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppContext {
    pub app_name: Option<String>,
    pub bundle_id: Option<String>,
    pub browser_host: Option<String>,
    #[serde(default)]
    pub screen_terms: Vec<String>,
}

/// Result of running the full post-processing pipeline on a raw transcript.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProcessedOutput {
    pub raw_text: String,
    pub final_text: String,
    pub mode_id: String,
    pub mode_name: String,
    pub applied_steps: Vec<String>,
}

// ============================================================================
// 1. CJK Classification, Tidying & Script Conversion
// ============================================================================

pub fn is_han(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{20000}'..='\u{2fa1f}'
    )
}

pub fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}')
}

pub fn is_wide_punctuation(c: char) -> bool {
    matches!(
        c,
        '\u{3000}'..='\u{303f}'
            | '\u{ff01}'..='\u{ff0f}'
            | '\u{ff1a}'..='\u{ff20}'
            | '\u{ff3b}'..='\u{ff40}'
            | '\u{ff5b}'..='\u{ff65}'
    )
}

pub fn is_spaceless(c: char) -> bool {
    is_han(c) || is_kana(c) || is_wide_punctuation(c)
}

fn to_full_width_punct(c: char) -> Option<char> {
    Some(match c {
        ',' => '，',
        '?' => '？',
        '!' => '！',
        ';' => '；',
        ':' => '：',
        '.' => '。',
        _ => return None,
    })
}

fn to_half_width_punct(c: char) -> Option<char> {
    Some(match c {
        '，' => ',',
        '？' => '?',
        '！' => '!',
        '；' => ';',
        '：' => ':',
        '。' => '.',
        '（' => '(',
        '）' => ')',
        _ => return None,
    })
}

/// Remove spurious spaces inserted between Han/kana characters by tokenizers,
/// widen sentence punctuation after Han characters (preserving decimal numbers
/// like `3.5`), and keep spaces around Latin words/numbers.
pub fn tidy_cjk(text: &str) -> String {
    if !text.chars().any(is_spaceless) {
        return text.to_owned();
    }
    let widen = !text.chars().any(is_kana);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() && ch != '\n' {
            let mut end = i + 1;
            while end < chars.len() && chars[end].is_whitespace() && chars[end] != '\n' {
                end += 1;
            }
            let before = out.chars().next_back();
            let after = chars.get(end).copied();
            let drop = match (before, after) {
                (Some(b), Some(a)) => {
                    (is_spaceless(b) && is_spaceless(a))
                        || is_wide_punctuation(b)
                        || is_wide_punctuation(a)
                        || (widen && is_han(b) && to_full_width_punct(a).is_some())
                }
                _ => false,
            };
            if !drop {
                out.push(' ');
            }
            i = end;
            continue;
        }
        let after_han = out.chars().next_back().is_some_and(is_han);
        let next = chars.get(i + 1).copied();
        let joined_dot = ch == '.' && next.is_some_and(|n| !n.is_whitespace());
        match to_full_width_punct(ch) {
            Some(wide) if widen && after_han && !joined_dot => out.push(wide),
            _ => out.push(ch),
        }
        i += 1;
    }
    out
}

/// Insert or remove a single half-width space between Han characters and ASCII
/// letters/digits according to `cjk_spacing`.
pub fn apply_cjk_spacing(text: &str, cjk_spacing: bool) -> String {
    if !text.chars().any(is_han) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    for (idx, &ch) in chars.iter().enumerate() {
        if cjk_spacing {
            if let Some(prev) = out.chars().next_back() {
                if (is_han(prev) && ch.is_ascii_alphanumeric())
                    || (prev.is_ascii_alphanumeric() && is_han(ch))
                {
                    out.push(' ');
                }
            }
            out.push(ch);
        } else {
            if ch == ' ' {
                let prev = out.chars().next_back();
                let next = chars.get(idx + 1).copied();
                if let (Some(p), Some(n)) = (prev, next) {
                    if (is_han(p) && n.is_ascii_alphanumeric())
                        || (p.is_ascii_alphanumeric() && is_han(n))
                    {
                        continue;
                    }
                }
            }
            out.push(ch);
        }
    }
    out
}

/// Join consecutive transcript chunks seamlessly without injecting extra spaces
/// between spaceless CJK characters or around full-width punctuation.
pub fn join_pieces<'a>(pieces: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for piece in pieces {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        if let (Some(before), Some(after)) = (out.chars().next_back(), piece.chars().next()) {
            let no_space = (is_spaceless(before) && is_spaceless(after))
                || is_wide_punctuation(before)
                || is_wide_punctuation(after);
            if !no_space {
                out.push(' ');
            }
        }
        out.push_str(piece);
    }
    out
}

static SCRIPT_CONVERTER: OnceLock<ScriptConverter> = OnceLock::new();

fn script_converter() -> &'static ScriptConverter {
    SCRIPT_CONVERTER.get_or_init(load_script_converter)
}

fn load_script_converter() -> ScriptConverter {
    let mut candidates = Vec::new();
    if let Some(bundled) = hime_core::bundled_dir_override() {
        candidates.push(bundled.join("shuangpin"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(contents) = exe.parent().and_then(Path::parent) {
            candidates.push(contents.join("Resources").join("shuangpin"));
        }
    }
    if let Some(cfg) = hime_core::config_dir() {
        candidates.push(cfg.join("shuangpin"));
    }
    candidates.push(Path::new("data/shuangpin").to_path_buf());

    for dir in candidates {
        let s2t = read_hdict_or_text(&dir.join("s2t.hdict"));
        let t2s = read_hdict_or_text(&dir.join("t2s.hdict"));
        if !s2t.is_empty() || !t2s.is_empty() {
            return ScriptConverter::parse(&s2t, &t2s);
        }
    }
    ScriptConverter::default()
}

fn read_hdict_or_text(path: &Path) -> String {
    if !path.is_file() {
        return String::new();
    }
    hime_core::hdict::load_table_text(path).unwrap_or_default()
}

/// Convert Chinese text to the requested script variant (Simplified / TW / HK).
pub fn convert_chinese_script(text: &str, script: ChineseScript) -> String {
    if !text.chars().any(is_han) {
        return text.to_owned();
    }
    let conv = script_converter();
    match script {
        ChineseScript::Simplified => conv.to_simplified(text),
        ChineseScript::TraditionalTw => {
            let trad = conv.to_traditional(text);
            apply_tw_variants(&trad)
        }
        ChineseScript::TraditionalHk => {
            let trad = conv.to_traditional(text);
            apply_hk_variants(&trad)
        }
    }
}

fn apply_tw_variants(text: &str) -> String {
    text.replace("軟件", "軟體")
        .replace("網絡", "網路")
        .replace("信息", "資訊")
        .replace("數據", "資料")
        .replace("視頻", "影片")
        .replace("裏", "裡")
}

fn apply_hk_variants(text: &str) -> String {
    text.replace("裡", "裏")
        .replace("軟體", "軟件")
        .replace("網路", "網絡")
        .replace("資訊", "信息")
}

// ============================================================================
// 2. Hallucination Cleanup (Subtitle Credits & Vocabulary Prompt Echoes)
// ============================================================================

const SUBTITLE_CREDITS: &[&str] = &[
    "谢谢观看",
    "謝謝觀看",
    "感谢观看",
    "感謝觀看",
    "谢谢大家收看",
    "謝謝大家收看",
    "感谢收看",
    "感謝收看",
    "字幕由 Amara.org 社区提供",
    "字幕由 Amara.org 社群提供",
    "请不吝点赞 订阅 转发 打赏支持明镜与点点栏目",
    "請不吝點讚 訂閱 轉發 打賞支持明镜与点点栏目",
    "未完待续",
    "未完待續",
    "优优独播剧场",
    "優優獨播劇場",
    "Subtitles by the Amara.org community",
    "Sous-titrage Société Radio-Canada",
    "Sous-titres réalisés par la communauté d'Amara.org",
    "Untertitel der Amara.org-Community",
    "İzlediğiniz için teşekkür ederim",
    "Продолжение следует",
    "Takk for at du så på",
    "Thank you for watching",
    "Thanks for watching",
];

fn fold_tokens(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut start = None;
    for (idx, ch) in text.char_indices() {
        if is_han(ch) {
            if let Some(s) = start.take() {
                out.push((s, text[s..idx].to_lowercase()));
            }
            out.push((idx, ch.to_string()));
        } else if ch.is_alphanumeric() {
            start.get_or_insert(idx);
        } else if let Some(s) = start.take() {
            out.push((s, text[s..idx].to_lowercase()));
        }
    }
    if let Some(s) = start {
        out.push((s, text[s..].to_lowercase()));
    }
    out
}

/// Remove hallucinated broadcast/subtitle credit lines from the end of a transcript.
pub fn strip_subtitle_credits(text: &str) -> String {
    let mut current = text.trim().to_owned();
    loop {
        let tokens = fold_tokens(&current);
        let mut cut_at: Option<usize> = None;
        for credit in SUBTITLE_CREDITS {
            let c_tokens: Vec<String> = fold_tokens(credit).into_iter().map(|(_, t)| t).collect();
            if c_tokens.is_empty() || tokens.len() < c_tokens.len() {
                continue;
            }
            let start_idx = tokens.len() - c_tokens.len();
            let matches = tokens[start_idx..]
                .iter()
                .zip(&c_tokens)
                .all(|((_, a), b)| a == b);
            if matches {
                cut_at = Some(tokens[start_idx].0);
                break;
            }
        }
        if let Some(byte_pos) = cut_at {
            current = current[..byte_pos]
                .trim_end_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | '-' | '—' | '–')
                })
                .to_owned();
        } else {
            break;
        }
    }
    current
}

const PROMPT_WRAPPERS: &[&str] = &[
    "vocabulary",
    "glossary",
    "hotwords",
    "hotword list",
    "terms",
    "keywords",
    "context",
    "prompt",
    "词汇",
    "詞彙",
    "词表",
    "詞表",
    "热词",
    "熱詞",
];

/// Strip prompt-echo artifacts when Whisper/Qwen3 repeats the vocabulary prompt
/// verbatim on silence or noise.
pub fn strip_prompt_echo(text: &str, vocab_terms: &[String]) -> String {
    if vocab_terms.is_empty() {
        return text.to_owned();
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let unwrapped = strip_prompt_wrapper(trimmed).unwrap_or(trimmed);
    let norm_cand = normalize_echo_text(unwrapped);
    let norm_terms: Vec<String> = vocab_terms
        .iter()
        .map(|t| normalize_echo_text(t))
        .filter(|t| !t.is_empty())
        .collect();
    if norm_terms.is_empty() || norm_cand.is_empty() {
        return text.to_owned();
    }
    if norm_terms.len() >= 2 && norm_cand == norm_terms.join(" ") {
        return String::new();
    }
    if norm_terms.len() >= 2 && norm_cand == norm_terms.concat() {
        return String::new();
    }
    if strip_prompt_wrapper(trimmed).is_some()
        && norm_terms.iter().any(|t| t == &norm_cand)
    {
        return String::new();
    }
    text.to_owned()
}

fn strip_prompt_wrapper(text: &str) -> Option<&str> {
    for prefix in PROMPT_WRAPPERS {
        if text.len() > prefix.len()
            && text.is_char_boundary(prefix.len())
            && text[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            let rest = text[prefix.len()..].trim_start();
            if let Some(after) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('：')) {
                return Some(after.trim_start());
            }
        }
    }
    None
}

fn normalize_echo_text(text: &str) -> String {
    text.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | '，' | '；' | '、' | '.' | '。')
    })
    .filter(|w| !w.is_empty())
    .map(|w| w.to_lowercase())
    .collect::<Vec<_>>()
    .join(" ")
}

// ============================================================================
// 3. Vocabulary Prompt / Bias & CSV Helpers
// ============================================================================

/// Merge per-mode vocabulary, shared vocabulary, and ephemeral on-screen terms
/// in priority order (deduplicated case-insensitively, capped at 128 terms).
pub fn effective_vocabulary_entries(
    settings: &VoiceSettings,
    mode: &DictationMode,
    screen_terms: &[String],
) -> Vec<VocabularyEntry> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |entry: VocabularyEntry| {
        let key = entry.term.trim().to_lowercase();
        if key.is_empty() || out.len() >= 128 || !seen.insert(key) {
            return;
        }
        out.push(entry);
    };
    for e in &mode.vocabulary {
        push(e.clone());
    }
    for e in &settings.vocabulary {
        push(e.clone());
    }
    if settings.screen_vocabulary {
        for term in screen_terms {
            let trimmed = term.trim();
            if !trimmed.is_empty() && trimmed.chars().count() <= 48 {
                push(VocabularyEntry {
                    term: trimmed.to_owned(),
                    sounds_like: Vec::new(),
                });
            }
        }
    }
    out
}

/// Build a comma-separated prompt string for Whisper / Qwen3-ASR models.
pub fn build_context_prompt(entries: &[VocabularyEntry], boost: VocabularyBoost) -> Option<String> {
    if boost == VocabularyBoost::Off || entries.is_empty() {
        return None;
    }
    let limit = match boost {
        VocabularyBoost::Off => 0,
        VocabularyBoost::Light => 24,
        VocabularyBoost::Normal => 64,
        VocabularyBoost::Strong => 128,
    };
    let joined = entries
        .iter()
        .take(limit)
        .map(|e| e.term.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    (!joined.is_empty()).then_some(joined)
}

/// Build flat term list for transducer vocabulary biasing (Parakeet / Nemotron).
pub fn build_bias_terms(entries: &[VocabularyEntry], boost: VocabularyBoost) -> Vec<String> {
    if boost == VocabularyBoost::Off {
        return Vec::new();
    }
    entries
        .iter()
        .take(128)
        .map(|e| e.term.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Export vocabulary entries to a clean UTF-8 CSV (`term,sounds_like`).
pub fn export_vocabulary_csv(entries: &[VocabularyEntry]) -> String {
    let mut out = String::from("term,sounds_like\n");
    for entry in entries {
        let term = csv_escape(&entry.term);
        let aliases = csv_escape(&entry.sounds_like.join(" | "));
        out.push_str(&format!("{term},{aliases}\n"));
    }
    out
}

/// Parse CSV lines (`term,sounds_like`) into `VocabularyEntry` items.
pub fn import_vocabulary_csv(csv: &str) -> Vec<VocabularyEntry> {
    let mut out = Vec::new();
    for (idx, line) in csv.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols = parse_csv_row(trimmed);
        if cols.is_empty() {
            continue;
        }
        if idx == 0 && cols[0].eq_ignore_ascii_case("term") {
            continue;
        }
        let term = cols[0].trim().to_owned();
        if term.is_empty() {
            continue;
        }
        let sounds_like = cols
            .get(1)
            .map(|s| {
                s.split(['|', ';', '、'])
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        out.push(VocabularyEntry { term, sounds_like });
    }
    out
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

fn parse_csv_row(line: &str) -> Vec<String> {
    let mut cols = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if in_quotes {
            if ch == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    cur.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            cols.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    cols.push(cur);
    cols
}

// ============================================================================
// 4. Filler Words, Spoken Formatting, Spoken Symbols, Stop Phrase & Style
// ============================================================================

const EN_FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "erm", "er", "ah"];

/// Strip standalone English hesitation fillers ("um", "uh", "erm", "er", "ah")
/// while closing surrounding spaces/commas and repairing sentence-start capitals.
pub fn remove_filler_words(text: &str, language: &str) -> String {
    let lang = primary_language(language);
    if !matches!(lang.as_deref(), Some("en") | None) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut removed = false;
    let mut capitalize = false;
    let mut idx = 0;
    while idx < chars.len() {
        if let Some(end) = filler_span_at(&chars, idx) {
            while out.ends_with([' ', '\t']) {
                out.pop();
            }
            if !removed {
                let at_start = out.trim_end().is_empty()
                    || out.trim_end().ends_with(['.', '!', '?', '\n']);
                capitalize = chars[idx].is_uppercase() && at_start;
            }
            idx = end;
            while idx < chars.len() && matches!(chars[idx], ',' | '…' | ' ' | '\t') {
                idx += 1;
            }
            removed = true;
            continue;
        }
        let c = chars[idx];
        idx += 1;
        if removed {
            if matches!(c, ' ' | '\t') {
                continue;
            }
            if c == '\n' {
                removed = false;
                capitalize = false;
                out.push(c);
                continue;
            }
            let at_start =
                out.trim_end().is_empty() || out.trim_end().ends_with(['.', '!', '?', '\n']);
            if matches!(c, '.' | '!' | '?' | ',') && at_start {
                continue;
            }
            removed = false;
            let closing = matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}');
            if closing {
                while out.ends_with([' ', '\t', ',']) {
                    out.pop();
                }
                capitalize = false;
            } else {
                if !out.is_empty() && !out.ends_with([' ', '\t', '\n', '(', '[', '"', '“']) {
                    out.push(' ');
                }
                if std::mem::take(&mut capitalize) {
                    out.extend(c.to_uppercase());
                    continue;
                }
            }
        }
        out.push(c);
    }
    if removed {
        while out.ends_with([' ', '\t', ',']) {
            out.pop();
        }
    }
    out
}

fn filler_span_at(chars: &[char], start: usize) -> Option<usize> {
    let joins = |c: char| c.is_alphanumeric() || matches!(c, '-' | '\'' | '’');
    if start > 0 && joins(chars[start - 1]) {
        return None;
    }
    let len = chars[start..].iter().take_while(|&&c| joins(c)).count();
    if len == 0 {
        return None;
    }
    let slice = &chars[start..start + len];
    let matched = EN_FILLERS.iter().any(|f| {
        slice.len() == f.len()
            && slice.iter().zip(f.chars()).enumerate().all(|(i, (&c, exp))| {
                c == exp || (i == 0 && c == exp.to_ascii_uppercase())
            })
    });
    matched.then_some(start + len)
}

/// Convert spoken formatting commands (`new paragraph`, `new line`, `line break`,
/// `open quote`, `close quote`, `另起一段`, `换行`) into line breaks & quotes.
pub fn apply_spoken_formatting(text: &str) -> String {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        [
            (r"(?i)\s*[,，.。]?\s*\bnew\s+paragraph\b\s*[,，.。]?\s*", "\n\n"),
            (r"(?i)\s*[,，.。]?\s*\b(new\s+line|line\s+break)\b\s*[,，.。]?\s*", "\n"),
            (r"(?i)\bopen\s+quote\b\s*[,，]?\s*", "\""),
            (r"(?i)\s*[,，]?\s*\bclose\s+quote\b", "\""),
            (r"\s*[，。,]?\s*(另起一段|新段落)\s*[，。,]?\s*", "\n\n"),
            (r"\s*[，。,]?\s*换行\s*[，。,]?\s*", "\n"),
        ]
        .into_iter()
        .filter_map(|(pat, rep)| Regex::new(pat).ok().map(|re| (re, rep)))
        .collect()
    });
    let mut out = text.to_owned();
    for (re, rep) in patterns {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

/// Convert spoken symbol words (`hashtag`, `at sign`, `underscore`, `hyphen`,
/// `slash`, `comma`, `semicolon`, `colon`) into punctuation joined cleanly.
pub fn apply_spoken_symbols(text: &str) -> String {
    static SYM_PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let patterns = SYM_PATTERNS.get_or_init(|| {
        [
            (r"(?i)\b(hashtag|hash\s+sign)\b\s+", "#"),
            (r"(?i)\bat\s+sign\b\s+", "@"),
            (r"(?i)\s*\bunderscore\b\s*", "_"),
            (r"(?i)\s*\bhyphen\b\s*", "-"),
            (r"(?i)\s*\bslash\b\s*", "/"),
            (r"(?i)\s*\bcomma\b\s*", ", "),
            (r"(?i)\s*\bsemicolon\b\s*", "; "),
            (r"(?i)\s*\bcolon\b\s*", ": "),
        ]
        .into_iter()
        .filter_map(|(pat, rep)| Regex::new(pat).ok().map(|re| (re, rep)))
        .collect()
    });
    let mut out = text.to_owned();
    for (re, rep) in patterns {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out.trim().to_owned()
}

/// Check if `text` ends with the configured stop phrase (case/punctuation-insensitive).
pub fn ends_with_stop_phrase(text: &str, phrase: &str) -> bool {
    trailing_stop_phrase_byte(text, phrase).is_some()
}

/// Strip a trailing stop phrase from `text`, preserving sentence-ending punctuation
/// before it and discarding joining commas/spaces.
pub fn strip_trailing_stop_phrase(text: &str, phrase: &str) -> Option<String> {
    let start = trailing_stop_phrase_byte(text, phrase)?;
    let trimmed = text[..start]
        .trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | ':' | '：' | '—' | '–')
        })
        .to_owned();
    Some(trimmed)
}

fn trailing_stop_phrase_byte(text: &str, phrase: &str) -> Option<usize> {
    let p_tokens: Vec<String> = fold_tokens(phrase).into_iter().map(|(_, t)| t).collect();
    if p_tokens.is_empty() {
        return None;
    }
    let t_tokens = fold_tokens(text);
    if t_tokens.len() < p_tokens.len() {
        return None;
    }
    let offset = t_tokens.len() - p_tokens.len();
    let matched = t_tokens[offset..]
        .iter()
        .zip(&p_tokens)
        .all(|((_, a), b)| a == b);
    matched.then_some(t_tokens[offset].0)
}

/// Apply optional deterministic dictation style.
pub fn apply_dictation_style(text: &str, style: DictationStyle, language: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let english = primary_language(language).as_deref() == Some("en");
    match style {
        DictationStyle::None => text.to_owned(),
        DictationStyle::Verbatim => collapse_spaces(trimmed),
        DictationStyle::Polished => {
            let mut s = collapse_spaces(trimmed);
            if english {
                s = capitalize_sentence_starts(&s);
                s = fix_english_pronoun_i(&s);
            }
            s
        }
        DictationStyle::Casual => {
            let mut s = collapse_spaces(trimmed);
            if s.ends_with('.') && !s.ends_with("...") {
                s.pop();
            } else if s.ends_with('。') {
                s.pop();
            }
            s
        }
        DictationStyle::Notes => {
            let mut s = collapse_spaces(trimmed);
            if english {
                s = capitalize_sentence_starts(&s);
            }
            // Convert explicit spoken bullet transitions into newline bullets.
            static BULLET_RE: OnceLock<Regex> = OnceLock::new();
            let re = BULLET_RE.get_or_init(|| {
                Regex::new(r"(?i)(?:^|[\.\n]\s*)(?:point\s+(?:one|two|three|four|five|\d+)|first|second|third|next)\s*[,:]?\s+")
                    .unwrap()
            });
            if re.find_iter(&s).count() >= 2 {
                let mut lines = Vec::new();
                let mut last = 0;
                for m in re.find_iter(&s) {
                    if m.start() > last {
                        let pre = s[last..m.start()].trim();
                        if !pre.is_empty() {
                            lines.push(pre.to_owned());
                        }
                    }
                    last = m.end();
                }
                if last < s.len() {
                    let tail = s[last..].trim();
                    if !tail.is_empty() {
                        lines.push(tail.to_owned());
                    }
                }
                if lines.len() >= 2 {
                    return lines
                        .into_iter()
                        .map(|l| format!("- {l}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                }
            }
            s
        }
    }
}

fn collapse_spaces(text: &str) -> String {
    text.lines()
        .map(|line| {
            line.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn capitalize_sentence_starts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cap_next = true;
    for ch in text.chars() {
        if cap_next && ch.is_alphabetic() {
            out.extend(ch.to_uppercase());
            cap_next = false;
        } else {
            out.push(ch);
            if matches!(ch, '.' | '!' | '?' | '\n') {
                cap_next = true;
            } else if !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '(' | '[') {
                cap_next = false;
            }
        }
    }
    out
}

fn fix_english_pronoun_i(text: &str) -> String {
    static PRONOUN_I: OnceLock<Regex> = OnceLock::new();
    let re = PRONOUN_I.get_or_init(|| Regex::new(r"\bi('(?:m|ve|ll|d))?\b").unwrap());
    re.replace_all(text, |caps: &regex::Captures| {
        match caps.get(1) {
            Some(suf) => format!("I{}", suf.as_str()),
            None => "I".to_owned(),
        }
    })
    .into_owned()
}

fn primary_language(language: &str) -> Option<String> {
    let trimmed = language.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    let code = trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    (!code.is_empty()).then_some(code)
}

// ============================================================================
// 5. Longest-Match Replacement Set (Word Replacements & Vocabulary Aliases)
// ============================================================================

#[derive(Clone)]
struct CompiledRule {
    matcher: Regex,
    output: String,
    protected: bool,
    boundary_left: bool,
    boundary_right: bool,
}

#[derive(Clone, Default)]
pub struct ReplacementSet {
    rules: Vec<CompiledRule>,
}

impl ReplacementSet {
    pub fn new(rules: &[TextReplacement]) -> Self {
        let compiled = rules
            .iter()
            .filter_map(|r| compile_rule(&r.matched_phrase, &r.output, false))
            .collect();
        Self { rules: compiled }
    }

    pub fn protecting(mut self, phrases: &[&str]) -> Self {
        let mut protected: Vec<CompiledRule> = phrases
            .iter()
            .filter_map(|p| compile_rule(p, "", true))
            .collect();
        protected.append(&mut self.rules);
        self.rules = protected;
        self
    }

    pub fn replace(&self, text: &str) -> String {
        if self.rules.is_empty() || text.is_empty() {
            return text.to_owned();
        }
        #[derive(Clone, Copy)]
        struct Hit {
            start: usize,
            end: usize,
            rule: usize,
        }
        let mut hits = Vec::new();
        for (rule_idx, rule) in self.rules.iter().enumerate() {
            for m in rule.matcher.find_iter(text) {
                if !check_boundaries(text, m.start(), m.end(), rule.boundary_left, rule.boundary_right)
                {
                    continue;
                }
                hits.push(Hit {
                    start: m.start(),
                    end: m.end(),
                    rule: rule_idx,
                });
            }
        }
        if hits.is_empty() {
            return text.to_owned();
        }
        // Longest match wins; ties broken by earliest start, then earlier rule.
        hits.sort_by(|a, b| {
            (b.end - b.start)
                .cmp(&(a.end - a.start))
                .then_with(|| a.start.cmp(&b.start))
                .then_with(|| a.rule.cmp(&b.rule))
        });
        let mut selected: Vec<Hit> = Vec::new();
        for hit in hits {
            if selected
                .iter()
                .any(|e| hit.start < e.end && e.start < hit.end)
            {
                continue;
            }
            selected.push(hit);
        }
        selected.sort_by_key(|h| h.start);

        let mut out = String::with_capacity(text.len());
        let mut cursor = 0usize;
        let mut cap_next = false;

        for (i, hit) in selected.iter().enumerate() {
            if cursor < hit.start {
                push_with_cap(&mut out, &text[cursor..hit.start], &mut cap_next);
            }
            let rule = &self.rules[hit.rule];
            if rule.protected {
                out.push_str(&text[hit.start..hit.end]);
                cap_next = false;
                cursor = hit.end;
                continue;
            }
            if !rule.output.is_empty() {
                push_with_cap(&mut out, &rule.output, &mut cap_next);
                cursor = hit.end;
                continue;
            }
            // Empty output = deletion rule: clean surrounding commas/spaces & repair capitalization.
            let next_limit = selected.get(i + 1).map_or(text.len(), |n| n.start);
            let between = &text[hit.end..next_limit];
            let at_start =
                out.trim_end_matches([' ', '\t']).is_empty()
                    || out
                        .trim_end_matches([' ', '\t'])
                        .ends_with(['.', '!', '?', '\n']);
            if at_start {
                if text[hit.start..hit.end]
                    .chars()
                    .find(|c| c.is_alphabetic())
                    .is_some_and(char::is_uppercase)
                {
                    cap_next = true;
                }
                let after_punct = between.trim_start_matches(['.', '!', '?', ',', ';', ':']);
                let after_ws = after_punct.trim_start_matches([' ', '\t']);
                cursor = hit.end + (between.len() - after_ws.len());
            } else {
                let remaining = text[hit.end..].trim_start_matches([' ', '\t']);
                if between.starts_with(['.', '!', '?', ',', ';', ':'])
                    || remaining.is_empty()
                    || remaining.starts_with('\n')
                {
                    while out.ends_with([' ', '\t']) {
                        out.pop();
                    }
                    if out.ends_with(',') {
                        out.pop();
                    }
                    if remaining.is_empty() || remaining.starts_with('\n') {
                        let after_ws = between.trim_start_matches([' ', '\t']);
                        cursor = hit.end + (between.len() - after_ws.len());
                    } else {
                        cursor = hit.end;
                    }
                } else if out.ends_with([' ', '\t']) {
                    let after_ws = between.trim_start_matches([' ', '\t']);
                    cursor = hit.end + (between.len() - after_ws.len());
                } else {
                    cursor = hit.end;
                }
            }
        }
        if cursor < text.len() {
            push_with_cap(&mut out, &text[cursor..], &mut cap_next);
        }
        out
    }
}

fn compile_rule(phrase: &str, output: &str, protected: bool) -> Option<CompiledRule> {
    let phrase = phrase.trim();
    if phrase.is_empty() {
        return None;
    }
    let first = phrase.chars().next()?;
    let last = phrase.chars().next_back()?;
    let matcher = RegexBuilder::new(&regex::escape(phrase))
        .case_insensitive(true)
        .unicode(true)
        .build()
        .ok()?;
    Some(CompiledRule {
        matcher,
        output: output.to_owned(),
        protected,
        boundary_left: first.is_ascii_alphanumeric(),
        boundary_right: last.is_ascii_alphanumeric(),
    })
}

fn check_boundaries(text: &str, start: usize, end: usize, left: bool, right: bool) -> bool {
    if left {
        if let Some(prev) = text[..start].chars().next_back() {
            if prev.is_ascii_alphanumeric() || prev == '_' {
                return false;
            }
        }
    }
    if right {
        if let Some(next) = text[end..].chars().next() {
            if next.is_ascii_alphanumeric() || next == '_' {
                return false;
            }
        }
    }
    true
}

fn push_with_cap(out: &mut String, segment: &str, cap_next: &mut bool) {
    if !*cap_next || segment.is_empty() {
        out.push_str(segment);
        return;
    }
    let mut chars = segment.chars();
    if let Some(first) = chars.next() {
        if first.is_alphabetic() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
            *cap_next = false;
            return;
        }
    }
    out.push_str(segment);
}

// ============================================================================
// 6. Built-in Transformations & Per-App Mode Selection
// ============================================================================

/// Apply one built-in transformation by stable ID.
pub fn apply_builtin_transformation(id: &str, text: &str) -> Option<String> {
    match id {
        "lowercase" => Some(text.to_lowercase()),
        "uppercase" => Some(text.to_uppercase()),
        "no-trailing-punctuation" => {
            let trimmed = text.trim_end();
            let stripped = trimmed
                .strip_suffix('.')
                .filter(|s| !s.ends_with(".."))
                .or_else(|| trimmed.strip_suffix('。'))
                .unwrap_or(trimmed);
            Some(stripped.to_owned())
        }
        "trim" => Some(text.trim().to_owned()),
        "chinese-punct" => Some(
            text.chars()
                .map(|c| to_full_width_punct(c).unwrap_or(c))
                .collect(),
        ),
        "english-punct" => Some(
            text.chars()
                .map(|c| to_half_width_punct(c).unwrap_or(c))
                .collect(),
        ),
        "spongebob-case" => {
            let mut upper = false;
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                if c.is_alphabetic() {
                    if upper {
                        out.extend(c.to_uppercase());
                    } else {
                        out.extend(c.to_lowercase());
                    }
                    upper = !upper;
                } else {
                    out.push(c);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// Resolve which `DictationMode` matches the foreground application / website.
pub fn select_mode<'a>(settings: &'a VoiceSettings, context: &AppContext) -> &'a DictationMode {
    for mode in &settings.processing.modes {
        if mode_matches_context(mode, context) {
            return mode;
        }
    }
    &settings.processing.default_mode
}

fn mode_matches_context(mode: &DictationMode, ctx: &AppContext) -> bool {
    if let Some(host) = ctx.browser_host.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let host_lower = host.to_ascii_lowercase();
        for pat in &mode.browser_hosts {
            let p = pat.trim().to_ascii_lowercase();
            if p.is_empty() {
                continue;
            }
            if host_lower == p || host_lower.ends_with(&format!(".{p}")) {
                return true;
            }
        }
    }
    let app_lower = ctx.app_name.as_deref().map(|s| s.trim().to_ascii_lowercase());
    let bundle_lower = ctx.bundle_id.as_deref().map(|s| s.trim().to_ascii_lowercase());
    for target in &mode.applications {
        let t = target.trim().to_ascii_lowercase();
        if t.is_empty() {
            continue;
        }
        if app_lower.as_deref() == Some(t.as_str()) || bundle_lower.as_deref() == Some(t.as_str()) {
            return true;
        }
    }
    false
}

/// Run the full synchronous voice post-processing pipeline on `raw_text`.
pub fn process_transcript(
    raw_text: &str,
    settings: &VoiceSettings,
    context: &AppContext,
    language: &str,
    raw_mode: bool,
) -> ProcessedOutput {
    let mode = select_mode(settings, context);
    let vocab_entries = effective_vocabulary_entries(settings, mode, &context.screen_terms);
    let vocab_terms: Vec<String> = vocab_entries.iter().map(|e| e.term.clone()).collect();

    // Always clean hallucinated subtitle credits & prompt echoes first.
    let mut text = strip_subtitle_credits(raw_text);
    text = strip_prompt_echo(&text, &vocab_terms);
    text = tidy_cjk(&text);

    if raw_mode {
        return ProcessedOutput {
            raw_text: raw_text.to_owned(),
            final_text: text,
            mode_id: "raw".to_owned(),
            mode_name: "无处理直出".to_owned(),
            applied_steps: vec!["hallucination_cleanup".to_owned()],
        };
    }

    let mut steps = Vec::new();

    if settings.stop_phrase_enabled && !settings.stop_phrase.trim().is_empty() {
        if let Some(stripped) = strip_trailing_stop_phrase(&text, &settings.stop_phrase) {
            text = stripped;
            steps.push("stop_phrase".to_owned());
        }
    }

    if settings.spoken_formatting {
        let next = apply_spoken_formatting(&text);
        if next != text {
            text = next;
            steps.push("spoken_formatting".to_owned());
        }
    }

    if settings.spoken_symbols {
        let next = apply_spoken_symbols(&text);
        if next != text {
            text = next;
            steps.push("spoken_symbols".to_owned());
        }
    }

    if settings.remove_filler_words {
        let next = remove_filler_words(&text, language);
        if next != text {
            text = next;
            steps.push("filler_words".to_owned());
        }
    }

    // Apply vocabulary sounds-like corrections before custom replacements,
    // protecting canonical vocabulary spellings from accidental clobbering.
    let sounds_like_rules: Vec<TextReplacement> = vocab_entries
        .iter()
        .flat_map(|entry| {
            entry.sounds_like.iter().map(|alias| TextReplacement {
                matched_phrase: alias.clone(),
                output: entry.term.clone(),
            })
        })
        .collect();
    if !sounds_like_rules.is_empty() {
        let protected: Vec<&str> = vocab_entries.iter().map(|e| e.term.as_str()).collect();
        let next = ReplacementSet::new(&sounds_like_rules)
            .protecting(&protected)
            .replace(&text);
        if next != text {
            text = next;
            steps.push("vocabulary".to_owned());
        }
    }

    // Mode word replacements (or global if default mode).
    if !mode.replacements.is_empty() {
        let protected: Vec<&str> = vocab_entries.iter().map(|e| e.term.as_str()).collect();
        let next = ReplacementSet::new(&mode.replacements)
            .protecting(&protected)
            .replace(&text);
        if next != text {
            text = next;
            steps.push("replacements".to_owned());
        }
    }

    // Dictation style.
    if settings.dictation_style != DictationStyle::None {
        let next = apply_dictation_style(&text, settings.dictation_style, language);
        if next != text {
            text = next;
            steps.push("style".to_owned());
        }
    }

    // Chinese script & CJK-Latin auto spacing.
    if text.chars().any(is_han) {
        let converted = convert_chinese_script(&text, settings.chinese_script);
        if converted != text {
            text = converted;
            steps.push("chinese_script".to_owned());
        }
        let spaced = apply_cjk_spacing(&text, settings.cjk_spacing);
        if spaced != text {
            text = spaced;
            steps.push("cjk_spacing".to_owned());
        }
    }

    // Built-in transformations configured on the active mode.
    for transform_id in &mode.transformations {
        if let Some(next) = apply_builtin_transformation(transform_id, &text) {
            if next != text {
                text = next;
            }
            steps.push(transform_id.clone());
        }
    }

    ProcessedOutput {
        raw_text: raw_text.to_owned(),
        final_text: text,
        mode_id: mode.id.clone(),
        mode_name: mode.name.clone(),
        applied_steps: steps,
    }
}

/// Smartly join a newly dictated `text` immediately after a previous insertion
/// ending with `previous_char` within the continuation window.
pub fn apply_continuation_join(previous_char: Option<char>, text: &str, cjk_spacing: bool) -> String {
    let Some(prev) = previous_char else {
        return text.to_owned();
    };
    let Some(first) = text.chars().next() else {
        return String::new();
    };
    if prev.is_whitespace() || first.is_whitespace() {
        return text.to_owned();
    }
    if is_wide_punctuation(prev) || is_wide_punctuation(first) || (is_spaceless(prev) && is_spaceless(first)) {
        return text.to_owned();
    }
    if (is_han(prev) && first.is_ascii_alphanumeric()) || (prev.is_ascii_alphanumeric() && is_han(first)) {
        return if cjk_spacing {
            format!(" {text}")
        } else {
            text.to_owned()
        };
    }
    if matches!(first, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']') {
        return text.to_owned();
    }
    format!(" {text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_tidying_and_spacing_handle_mixed_text() {
        assert_eq!(
            tidy_cjk("我 们 走 吧, 好 吗? 版 本 3.5 很 好!"),
            "我们走吧，好吗？版本 3.5 很好！"
        );
        assert_eq!(apply_cjk_spacing("我用Hime写Rust代码", true), "我用 Hime 写 Rust 代码");
        assert_eq!(apply_cjk_spacing("我用 Hime 写 Rust 代码", false), "我用Hime写Rust代码");
        assert_eq!(
            join_pieces(["帮我把这个功能", "合并到主分支"]),
            "帮我把这个功能合并到主分支"
        );
        assert_eq!(
            join_pieces(["帮我把这个", "PR merge 一下"]),
            "帮我把这个 PR merge 一下"
        );
    }

    #[test]
    fn subtitle_credits_and_prompt_echo_stripped() {
        assert_eq!(strip_subtitle_credits("今天天气不错。谢谢观看"), "今天天气不错。");
        assert_eq!(strip_subtitle_credits("Hello world. Thanks for watching"), "Hello world.");
        assert_eq!(
            strip_prompt_echo("Hime, Shuangpin, Whisper", &["Hime".into(), "Shuangpin".into(), "Whisper".into()]),
            ""
        );
        assert_eq!(
            strip_prompt_echo("我正在用 Hime 写代码", &["Hime".into(), "Shuangpin".into()]),
            "我正在用 Hime 写代码"
        );
    }

    #[test]
    fn filler_words_and_replacements_and_transforms_compose() {
        let mut settings = VoiceSettings::default();
        settings.remove_filler_words = true;
        settings.vocabulary.push(VocabularyEntry {
            term: "OpenCode".into(),
            sounds_like: vec!["open code".into()],
        });
        settings.processing.default_mode.replacements.push(TextReplacement {
            matched_phrase: "hi me".into(),
            output: "Hime".into(),
        });
        settings.processing.default_mode.transformations = vec!["no-trailing-punctuation".into()];

        let out = process_transcript(
            "Um, open code shipped hi me today.",
            &settings,
            &AppContext::default(),
            "en",
            false,
        );
        assert_eq!(out.final_text, "OpenCode shipped Hime today");
    }

    #[test]
    fn spoken_formatting_symbols_and_stop_phrase_work() {
        assert_eq!(
            apply_spoken_formatting("Hello new line world new paragraph next."),
            "Hello\nworld\n\nnext."
        );
        assert_eq!(
            apply_spoken_symbols("hashtag release my underscore var"),
            "#release my_var"
        );
        assert!(ends_with_stop_phrase("we ship friday. Stop dictation!", "stop dictation"));
        assert_eq!(
            strip_trailing_stop_phrase("we ship friday. Stop dictation!", "stop dictation").as_deref(),
            Some("we ship friday.")
        );
    }

    #[test]
    fn per_app_and_browser_host_mode_selection() {
        let mut settings = VoiceSettings::default();
        let mut slack_mode = DictationMode {
            id: "chat".into(),
            name: "聊天模式".into(),
            applications: vec!["Slack".into()],
            browser_hosts: vec!["discord.com".into()],
            transformations: vec!["lowercase".into(), "no-trailing-punctuation".into()],
            ..Default::default()
        };
        slack_mode.replacements.push(TextReplacement {
            matched_phrase: "lgtm".into(),
            output: "LGTM".into(),
        });
        settings.processing.modes.push(slack_mode);

        let ctx = AppContext {
            app_name: Some("Slack".into()),
            ..Default::default()
        };
        let out = process_transcript("Looks Great.", &settings, &ctx, "en", false);
        assert_eq!(out.mode_id, "chat");
        assert_eq!(out.final_text, "looks great");

        let browser_ctx = AppContext {
            app_name: Some("Google Chrome".into()),
            browser_host: Some("app.discord.com".into()),
            ..Default::default()
        };
        assert_eq!(select_mode(&settings, &browser_ctx).id, "chat");
    }

    #[test]
    fn vocabulary_csv_roundtrip() {
        let entries = vec![
            VocabularyEntry {
                term: "Hime".into(),
                sounds_like: vec!["嗨米".into(), "hi me".into()],
            },
            VocabularyEntry {
                term: "Rust".into(),
                sounds_like: vec![],
            },
        ];
        let csv = export_vocabulary_csv(&entries);
        let parsed = import_vocabulary_csv(&csv);
        assert_eq!(parsed, entries);
    }
}
