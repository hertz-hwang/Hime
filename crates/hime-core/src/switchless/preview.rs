//! Real-time local mixed-segment preview & Smart Auto-Router for Switchless mode.
//!
//! Runs synchronously on every keystroke (< 1 ms) using the active Hime session's
//! native decoder (形码整句 / 双拼整句 / 全拼整句 / 形码词表), without modifying
//! the host text field. Highlights typos/unmatched spans immediately and predicts
//! whether pressing Convert will resolve locally in 0 ms or route to BYOK.

use serde::{Deserialize, Serialize};

use crate::config::CodeType;
use crate::diff::annotate_candidate_diffs;
use crate::punct::{self, QuotePair};
use crate::shuangpin::PrefixTable;
use crate::spacing;
use crate::types::Candidate;

use super::mask::find_protected_spans;
use super::{RoutingMode, SwitchlessSettings};

/// Classification of one visual span inside the live preview strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentKind {
    /// Cleanly decoded into target Chinese text by the active local scheme.
    Decoded,
    /// Preserved English / Latin word, identifier, or number.
    Latin,
    /// Protected URL, file path, inline code, email, secret, or `@handle`.
    Protected,
    /// Spaces and punctuation.
    Punctuation,
    /// Unrecognized / empty-code / potential typo or foreign romanized span
    /// (highlighted in the live preview strip so typos are caught immediately).
    Unmatched,
}

/// One visual run of the live Switchless preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSegment {
    pub raw: String,
    pub display: String,
    pub kind: SegmentKind,
}

/// Predicted conversion route if the user triggers Convert right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteDecision {
    /// Resolve immediately in 0 ms using Hime's local decoded preview.
    Local,
    /// Send to the user's configured BYOK endpoint (multilingual / mixed / typo).
    Byok,
    /// Pure English / numbers / protected spans — nothing requires conversion.
    Passthrough,
}

/// Complete live preview snapshot returned to macOS / Android shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwitchlessPreview {
    /// Whether the floating preview strip should be displayed.
    pub active: bool,
    /// Exact ASCII draft currently tracked in the Shadow Buffer.
    pub raw_draft: String,
    /// UTF-16 code-unit length of `raw_draft` (exact replacement span for
    /// macOS `NSRange` and Android `InputConnection.deleteSurroundingText`).
    pub raw_utf16_len: usize,
    /// Assembled mixed-language live preview text.
    pub preview_text: String,
    /// Per-span breakdown for color-coded rendering (decoded / latin / protected / unmatched).
    pub segments: Vec<PreviewSegment>,
    /// Up to `page_size` selectable local candidates (whole sentence or word).
    pub candidates: Vec<Candidate>,
    /// Predicted route when Convert is triggered.
    pub route: RouteDecision,
    /// Compact badge label for the preview strip (e.g. `"本地 0ms"`, `"AI 混输"`, `"拼写异常"`).
    pub route_reason: String,
    /// `true` when at least one span failed local decoding (typo or foreign script).
    pub has_unmatched: bool,
    /// `true` when the last conversion can be reverted in one action.
    pub can_revert: bool,
    /// Human-readable active scheme family (`"形码整句"`, `"双拼"`, `"全拼"`, `"形码"`).
    pub scheme_label: String,
}

/// Result of running the session's active local decoder on one ASCII token.
#[derive(Debug, Clone, Default)]
pub struct TokenDecodeResult {
    /// Local candidates ranked best-first.
    pub candidates: Vec<Candidate>,
    /// `true` when candidate #0 cleanly covers the entire token without empty
    /// or single-char fallback gaps.
    pub full_coverage: bool,
    /// Optional Shuangpin → full pinyin conversion for BYOK hints.
    pub pinyin_hint: Option<String>,
}

/// Rich internal evaluation bundle (preview + BYOK hints).
#[derive(Debug, Clone)]
pub struct EvaluatedDraft {
    pub preview: SwitchlessPreview,
    /// Combined Shuangpin→Pinyin (or raw mixed) hint for BYOK / `short-v3`.
    pub pinyin_hint: Option<String>,
    /// Alternative local candidate strings for BYOK disambiguation.
    pub local_alternatives: Vec<String>,
}

/// Human-readable label for each Hime scheme `CodeType`.
#[must_use]
pub const fn scheme_label(code_type: CodeType) -> &'static str {
    match code_type {
        CodeType::Quanpin => "全拼",
        CodeType::Shuangpin => "双拼",
        CodeType::Xingma => "形码",
        CodeType::XingmaSentence => "形码整句",
    }
}

/// Evaluate the current Shadow Buffer into a color-coded live preview,
/// selectable local candidates, and a smart Local-vs-BYOK routing decision.
pub fn evaluate_preview(
    raw_draft: &str,
    code_type: CodeType,
    page_size: usize,
    can_revert: bool,
    settings: &SwitchlessSettings,
    english_table: Option<&PrefixTable>,
    decode_token: &mut dyn FnMut(&str) -> TokenDecodeResult,
) -> EvaluatedDraft {
    let label = scheme_label(code_type).to_owned();
    let utf16_len = raw_draft.encode_utf16().count();

    if raw_draft.is_empty() {
        return EvaluatedDraft {
            preview: SwitchlessPreview {
                active: false,
                raw_draft: String::new(),
                raw_utf16_len: 0,
                preview_text: String::new(),
                segments: Vec::new(),
                candidates: Vec::new(),
                route: RouteDecision::Passthrough,
                route_reason: String::new(),
                has_unmatched: false,
                can_revert,
                scheme_label: label,
            },
            pinyin_hint: None,
            local_alternatives: Vec::new(),
        };
    }

    let protected = find_protected_spans(raw_draft);
    let raw_pieces = split_draft_pieces(raw_draft, &protected);

    // Count ASCII word pieces to detect single-token vs mixed/multi-token drafts.
    let alpha_piece_count = raw_pieces
        .iter()
        .filter(|p| matches!(p.kind, PieceKind::Word))
        .count();
    let has_spaces = raw_draft.bytes().any(|b| b == b' ');
    let has_other_non_word = raw_pieces
        .iter()
        .any(|p| matches!(p.kind, PieceKind::Protected | PieceKind::NumericOrIdent));

    let mut segments: Vec<PreviewSegment> = Vec::with_capacity(raw_pieces.len());
    let mut pinyin_hint_parts: Vec<String> = Vec::new();
    let mut any_pinyin_hint = false;

    let mut has_decoded = false;
    let mut has_latin = false;
    let mut has_protected = false;
    let mut has_unmatched = false;
    let mut single_token_cands: Option<Vec<Candidate>> = None;
    let mut last_decoded_alts: Option<(usize, Vec<Candidate>)> = None;

    // Pre-scan whether the draft already looks mixed/English (contains uppercase
    // words, code identifiers, protected spans, or multiple space-separated words).
    let draft_has_english_context = has_other_non_word
        || raw_pieces.iter().any(|p| {
            matches!(p.kind, PieceKind::Word)
                && (p.text.bytes().any(|b| b.is_ascii_uppercase())
                    || is_strong_english_word(p.text, english_table))
        });

    for piece in raw_pieces {
        match piece.kind {
            PieceKind::Protected => {
                has_protected = true;
                segments.push(PreviewSegment {
                    raw: piece.text.to_owned(),
                    display: piece.text.to_owned(),
                    kind: SegmentKind::Protected,
                });
                pinyin_hint_parts.push(piece.text.to_owned());
            }
            PieceKind::Punctuation => {
                segments.push(PreviewSegment {
                    raw: piece.text.to_owned(),
                    display: piece.text.to_owned(),
                    kind: SegmentKind::Punctuation,
                });
                pinyin_hint_parts.push(piece.text.to_owned());
            }
            PieceKind::NumericOrIdent => {
                has_latin = true;
                segments.push(PreviewSegment {
                    raw: piece.text.to_owned(),
                    display: piece.text.to_owned(),
                    kind: SegmentKind::Latin,
                });
                pinyin_hint_parts.push(piece.text.to_owned());
            }
            PieceKind::Word => {
                let text = piece.text;
                let has_upper = text.bytes().any(|b| b.is_ascii_uppercase());
                if has_upper {
                    // Uppercase / CamelCase / ALLCAPS (e.g. `Rust`, `Hime`, `API`):
                    // always preserved as Latin so typing `Rust` never gets mangled.
                    has_latin = true;
                    segments.push(PreviewSegment {
                        raw: text.to_owned(),
                        display: text.to_owned(),
                        kind: SegmentKind::Latin,
                    });
                    pinyin_hint_parts.push(text.to_owned());
                    continue;
                }

                let is_builtin_en = is_builtin_english_word(text);
                let is_dict_en = is_builtin_en
                    || (text.len() >= 3 && english_table.is_some_and(|t| t.contains_exact(text)));

                let decoded = decode_token(text);
                let top_is_cjk = decoded
                    .candidates
                    .first()
                    .is_some_and(|c| c.text.chars().any(is_cjk_char));

                // Decide whether this lowercase token should display as English/Latin,
                // locally decoded Chinese, or Unmatched (typo / foreign romanization).
                let prefer_latin = if !decoded.full_coverage || !top_is_cjk {
                    is_dict_en
                } else {
                    // Even when Shuangpin/Xingma happens to decode an English word
                    // like `rust`, `code`, `test`, `demo`, `mode`, `hello`, `world`,
                    // prefer English when it is a strong English/tech token in a
                    // multi-word/mixed context (or high-signal tech term of len >= 4).
                    let is_tech_collision = is_high_signal_english_word(text)
                        && (has_spaces || draft_has_english_context || text.len() >= 4);
                    let is_en_sentence_word = is_builtin_en
                        && has_spaces
                        && alpha_piece_count >= 2
                        && draft_has_english_context
                        && matches!(code_type, CodeType::Shuangpin | CodeType::Xingma | CodeType::XingmaSentence);
                    is_tech_collision || is_en_sentence_word
                };

                if prefer_latin {
                    has_latin = true;
                    segments.push(PreviewSegment {
                        raw: text.to_owned(),
                        display: text.to_owned(),
                        kind: SegmentKind::Latin,
                    });
                    pinyin_hint_parts.push(text.to_owned());
                    // If this was the sole token and local engine STILL had Chinese
                    // candidates (e.g. user typed a 4-letter Shuangpin code that
                    // collides with an English word), offer both English + Chinese!
                    if alpha_piece_count == 1 && !has_spaces && !has_other_non_word && top_is_cjk {
                        let mut merged = Vec::with_capacity(page_size);
                        merged.push(Candidate::new(text, "EN"));
                        for c in decoded.candidates.into_iter().take(page_size.saturating_sub(1)) {
                            if c.text != text {
                                merged.push(c);
                            }
                        }
                        single_token_cands = Some(merged);
                    }
                } else if decoded.full_coverage && top_is_cjk {
                    has_decoded = true;
                    let top_text = decoded.candidates[0].text.clone();
                    let seg_idx = segments.len();
                    segments.push(PreviewSegment {
                        raw: text.to_owned(),
                        display: top_text,
                        kind: SegmentKind::Decoded,
                    });
                    if let Some(py) = decoded.pinyin_hint {
                        any_pinyin_hint = true;
                        pinyin_hint_parts.push(py);
                    } else {
                        pinyin_hint_parts.push(text.to_owned());
                    }
                    if alpha_piece_count == 1 && !has_spaces && !has_other_non_word {
                        single_token_cands = Some(decoded.candidates);
                    } else if decoded.candidates.len() > 1 {
                        last_decoded_alts = Some((seg_idx, decoded.candidates));
                    }
                } else {
                    // Could not cleanly decode as Chinese and not a known English word:
                    // highlight as `Unmatched` (catches typos in 形码/双拼/全拼 AND
                    // flags foreign romaji/European words like `arigatou` / `bonjour`!).
                    has_unmatched = true;
                    segments.push(PreviewSegment {
                        raw: text.to_owned(),
                        display: text.to_owned(),
                        kind: SegmentKind::Unmatched,
                    });
                    pinyin_hint_parts.push(text.to_owned());
                    if alpha_piece_count == 1
                        && !has_spaces
                        && !has_other_non_word
                        && !decoded.candidates.is_empty()
                    {
                        single_token_cands = Some(decoded.candidates);
                    }
                }
            }
        }
    }

    // Drop bare spaces between consecutive decoded Chinese segments, and map
    // Chinese punctuation when `smart_punctuation` is enabled.
    if has_decoded {
        apply_punctuation_and_spaces(&mut segments, settings.smart_punctuation);
    }

    // Assemble final preview text with optional CJK-ASCII auto spacing.
    let preview_text = assemble_preview_text(&segments, settings.auto_space);

    // Build selectable local candidate list (up to `page_size`).
    let mut candidates = if let Some(mut cands) = single_token_cands {
        cands.truncate(page_size.max(1));
        if matches!(code_type, CodeType::XingmaSentence | CodeType::Quanpin | CodeType::Shuangpin)
            && cands.len() > 1
        {
            annotate_candidate_diffs(&mut cands);
        }
        cands
    } else if has_decoded {
        let mut cands = vec![Candidate::new(preview_text.clone(), "")];
        if let Some((seg_idx, alt_cands)) = last_decoded_alts {
            for alt in alt_cands.into_iter().skip(1) {
                if cands.len() >= page_size.max(1) {
                    break;
                }
                let mut mutated = segments.clone();
                mutated[seg_idx].display = alt.text;
                let assembled = assemble_preview_text(&mutated, settings.auto_space);
                if !cands.iter().any(|existing| existing.text == assembled) {
                    cands.push(Candidate::new(assembled, ""));
                }
            }
            if cands.len() > 1 {
                annotate_candidate_diffs(&mut cands);
            }
        }
        cands
    } else {
        Vec::new()
    };

    // Keep candidate #0 synced with `preview_text` if single-token had trailing punct.
    if let Some(first) = candidates.first_mut() {
        if has_decoded && segments.len() > 1 && first.text != preview_text {
            first.text = preview_text.clone();
        }
    }

    let (route, route_reason) = decide_route(
        settings,
        has_decoded,
        has_latin,
        has_protected,
        has_unmatched,
    );

    let local_alternatives: Vec<String> = candidates
        .iter()
        .skip(1)
        .take(4)
        .map(|c| c.text.clone())
        .collect();

    let pinyin_hint = if any_pinyin_hint {
        Some(pinyin_hint_parts.concat())
    } else {
        None
    };

    EvaluatedDraft {
        preview: SwitchlessPreview {
            active: settings.show_live_preview && !raw_draft.is_empty(),
            raw_draft: raw_draft.to_owned(),
            raw_utf16_len: utf16_len,
            preview_text,
            segments,
            candidates,
            route,
            route_reason,
            has_unmatched,
            can_revert,
            scheme_label: label,
        },
        pinyin_hint,
        local_alternatives,
    }
}

fn decide_route(
    settings: &SwitchlessSettings,
    has_decoded: bool,
    has_latin: bool,
    has_protected: bool,
    has_unmatched: bool,
) -> (RouteDecision, String) {
    let has_foreign_lang = settings
        .target_languages
        .iter()
        .any(|id| id != "zh-Hans" && id != "zh-Hant");

    match settings.routing_mode {
        RoutingMode::LocalOnly => {
            if has_decoded {
                (RouteDecision::Local, "本地 0ms".to_owned())
            } else {
                (RouteDecision::Passthrough, "直通".to_owned())
            }
        }
        RoutingMode::AlwaysByok => (RouteDecision::Byok, "AI 转换".to_owned()),
        RoutingMode::SmartAuto => {
            if has_unmatched {
                (
                    RouteDecision::Byok,
                    if has_foreign_lang {
                        "AI 多语言/纠错".to_owned()
                    } else {
                        "拼写异常 · AI".to_owned()
                    },
                )
            } else if has_decoded && has_latin {
                (RouteDecision::Byok, "AI 混输".to_owned())
            } else if has_decoded {
                // Pure high-confidence Chinese (optionally accompanied by
                // protected URLs/paths/code): resolve locally in 0 ms!
                let reason = if has_protected { "本地 0ms · 保护段" } else { "本地 0ms" };
                (RouteDecision::Local, reason.to_owned())
            } else if has_latin && has_foreign_lang {
                (RouteDecision::Byok, "AI 多语言".to_owned())
            } else {
                (RouteDecision::Passthrough, "纯英文".to_owned())
            }
        }
    }
}

fn apply_punctuation_and_spaces(segments: &mut [PreviewSegment], smart_punctuation: bool) {
    let mut quotes = QuotePair::default();
    let len = segments.len();
    for i in 0..len {
        if segments[i].kind != SegmentKind::Punctuation {
            continue;
        }
        let prev_is_decoded = i > 0 && segments[i - 1].kind == SegmentKind::Decoded;
        let next_is_decoded = i + 1 < len && segments[i + 1].kind == SegmentKind::Decoded;
        let prev_is_latin = i > 0 && matches!(segments[i - 1].kind, SegmentKind::Latin | SegmentKind::Protected);
        let next_is_latin = i + 1 < len && matches!(segments[i + 1].kind, SegmentKind::Latin | SegmentKind::Protected);

        // Keep punctuation half-width when directly between two Latin/numeric spans
        // (e.g. `12:30`, `v0.2.1`, `foo,bar`).
        if prev_is_latin && next_is_latin {
            continue;
        }
        if !prev_is_decoded && !next_is_decoded {
            continue;
        }

        let mut mapped = String::with_capacity(segments[i].raw.len() * 2);
        let pure_spaces = segments[i].raw.trim().is_empty();
        for ch in segments[i].raw.chars() {
            if ch == ' ' {
                // Drop spaces that sit purely between two decoded Chinese tokens.
                if prev_is_decoded && next_is_decoded && pure_spaces {
                    continue;
                }
                mapped.push(' ');
            } else if smart_punctuation && ch.is_ascii() {
                if let Some(cn) = punct::map(ch as u8, &mut quotes) {
                    mapped.push_str(cn);
                } else {
                    mapped.push(ch);
                }
            } else {
                mapped.push(ch);
            }
        }
        segments[i].display = mapped;
    }
}

fn assemble_preview_text(segments: &[PreviewSegment], auto_space: bool) -> String {
    let mut out = String::new();
    for seg in segments {
        if seg.display.is_empty() {
            continue;
        }
        if auto_space {
            let prev = out.chars().next_back();
            let spaced = spacing::insert_spaces(prev, &seg.display);
            out.push_str(&spaced);
        } else {
            out.push_str(&seg.display);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    Protected,
    Word,
    NumericOrIdent,
    Punctuation,
}

struct Piece<'a> {
    text: &'a str,
    kind: PieceKind,
}

fn split_draft_pieces<'a>(
    text: &'a str,
    protected: &[super::mask::ProtectedSpan],
) -> Vec<Piece<'a>> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for span in protected {
        if span.start > cursor {
            tokenize_plain(&text[cursor..span.start], &mut out);
        }
        out.push(Piece { text: &text[span.start..span.end], kind: PieceKind::Protected });
        cursor = span.end;
    }
    if cursor < text.len() {
        tokenize_plain(&text[cursor..], &mut out);
    }
    out
}

fn tokenize_plain<'a>(slice: &'a str, out: &mut Vec<Piece<'a>>) {
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() {
            let start = i;
            let mut has_ident_sep = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c.is_ascii_alphabetic() {
                    i += 1;
                } else if c.is_ascii_digit() || c == b'_' {
                    has_ident_sep = true;
                    i += 1;
                } else if c == b'-'
                    && i + 1 < bytes.len()
                    && bytes[i + 1].is_ascii_alphanumeric()
                {
                    has_ident_sep = true;
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Piece {
                text: &slice[start..i],
                kind: if has_ident_sep {
                    PieceKind::NumericOrIdent
                } else {
                    PieceKind::Word
                },
            });
        } else if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || (matches!(bytes[i], b'.' | b':' | b'-' | b'_')
                        && i + 1 < bytes.len()
                        && bytes[i + 1].is_ascii_digit()))
            {
                i += 1;
            }
            out.push(Piece { text: &slice[start..i], kind: PieceKind::NumericOrIdent });
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_alphanumeric() {
                // Step by UTF-8 char length safely.
                let ch_len = slice[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
            out.push(Piece { text: &slice[start..i], kind: PieceKind::Punctuation });
        }
    }
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3007
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x323AF
    )
}

fn is_strong_english_word(word: &str, english_table: Option<&PrefixTable>) -> bool {
    let lower = word.to_ascii_lowercase();
    is_high_signal_english_word(&lower)
        || (lower.len() >= 4 && english_table.is_some_and(|t| t.contains_exact(&lower)))
}

fn is_builtin_english_word(lower: &str) -> bool {
    BUILTIN_ENGLISH_WORDS.binary_search(&lower).is_ok()
        || HIGH_SIGNAL_ENGLISH_WORDS.binary_search(&lower).is_ok()
}

fn is_high_signal_english_word(lower: &str) -> bool {
    HIGH_SIGNAL_ENGLISH_WORDS.binary_search(&lower).is_ok()
}

/// Sorted list of high-signal English/programming/tech words that frequently
/// appear inside mixed Chinese sentences (and could otherwise collide with
/// even-length Shuangpin or 4-key Xingma codes).
const HIGH_SIGNAL_ENGLISH_WORDS: &[&str] = &[
    "agent",
    "android",
    "api",
    "app",
    "apple",
    "async",
    "auth",
    "backend",
    "bash",
    "branch",
    "brew",
    "bug",
    "build",
    "byok",
    "cache",
    "cargo",
    "chat",
    "chrome",
    "claude",
    "cli",
    "client",
    "cloud",
    "code",
    "commit",
    "config",
    "convert",
    "core",
    "cpu",
    "css",
    "curl",
    "data",
    "debug",
    "deepseek",
    "demo",
    "deploy",
    "diff",
    "docker",
    "docs",
    "draft",
    "edit",
    "email",
    "endpoint",
    "english",
    "error",
    "feature",
    "ffi",
    "figma",
    "file",
    "fix",
    "flutter",
    "frontend",
    "gemini",
    "git",
    "github",
    "golang",
    "google",
    "gpu",
    "gradle",
    "hello",
    "hime",
    "hook",
    "html",
    "http",
    "https",
    "ide",
    "ime",
    "input",
    "ios",
    "iphone",
    "java",
    "jni",
    "json",
    "key",
    "kotlin",
    "latex",
    "linux",
    "llama",
    "llm",
    "local",
    "log",
    "mac",
    "macos",
    "markdown",
    "mcp",
    "merge",
    "mlx",
    "mode",
    "model",
    "next",
    "node",
    "npm",
    "ollama",
    "openai",
    "openrouter",
    "overleaf",
    "path",
    "plugin",
    "polish",
    "port",
    "preview",
    "prompt",
    "proxy",
    "pull",
    "push",
    "python",
    "qwen",
    "react",
    "readme",
    "redis",
    "release",
    "repo",
    "revert",
    "route",
    "rust",
    "safari",
    "script",
    "sdk",
    "server",
    "session",
    "shell",
    "shift",
    "slack",
    "spec",
    "sql",
    "ssh",
    "status",
    "swift",
    "switchless",
    "sync",
    "task",
    "terminal",
    "test",
    "token",
    "toml",
    "tool",
    "type",
    "typescript",
    "ui",
    "unimetype",
    "url",
    "utf",
    "ux",
    "vim",
    "voice",
    "vscode",
    "vue",
    "web",
    "wechat",
    "windows",
    "workflow",
    "world",
    "xcode",
    "yaml",
    "zsh",
];

/// Sorted list of very common English function/everyday words for mixed-sentence
/// context detection.
const BUILTIN_ENGLISH_WORDS: &[&str] = &[
    "about",
    "after",
    "all",
    "also",
    "and",
    "any",
    "are",
    "back",
    "because",
    "before",
    "best",
    "between",
    "both",
    "but",
    "can",
    "check",
    "clean",
    "close",
    "come",
    "could",
    "create",
    "day",
    "default",
    "delete",
    "did",
    "does",
    "done",
    "down",
    "each",
    "even",
    "every",
    "fast",
    "find",
    "first",
    "for",
    "from",
    "full",
    "get",
    "give",
    "good",
    "great",
    "had",
    "has",
    "have",
    "help",
    "here",
    "high",
    "how",
    "into",
    "its",
    "just",
    "keep",
    "know",
    "last",
    "left",
    "let",
    "like",
    "line",
    "list",
    "long",
    "look",
    "make",
    "many",
    "may",
    "more",
    "most",
    "much",
    "must",
    "name",
    "need",
    "new",
    "not",
    "now",
    "off",
    "one",
    "only",
    "open",
    "other",
    "our",
    "out",
    "over",
    "page",
    "part",
    "play",
    "please",
    "print",
    "quick",
    "read",
    "ready",
    "really",
    "right",
    "run",
    "same",
    "save",
    "see",
    "send",
    "set",
    "should",
    "show",
    "simple",
    "some",
    "soon",
    "start",
    "state",
    "still",
    "stop",
    "sure",
    "take",
    "text",
    "than",
    "thank",
    "thanks",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "think",
    "this",
    "time",
    "today",
    "too",
    "try",
    "two",
    "under",
    "update",
    "use",
    "used",
    "user",
    "using",
    "very",
    "want",
    "was",
    "way",
    "well",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "work",
    "would",
    "write",
    "year",
    "yes",
    "you",
    "your",
];
