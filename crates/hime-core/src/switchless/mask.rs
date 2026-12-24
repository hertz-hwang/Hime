//! Protected-span scanning and reversible privacy masking for Switchless BYOK.
//!
//! Before any draft leaves the device toward a BYOK API endpoint, sensitive
//! values (API keys, JWTs, Luhn-valid payment cards, emails) and structural
//! code tokens (inline backtick code, URLs, file paths, `@handles`) are
//! replaced by deterministic placeholders `⟪P0⟫`, `⟪P1⟫`, … and restored
//! locally once the remote response arrives.

use serde::{Deserialize, Serialize};

/// Category of a protected or sensitive span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectedKind {
    Code,
    Url,
    Path,
    Handle,
    Email,
    Secret,
    Card,
}

impl ProtectedKind {
    /// Whether this span carries sensitive personal/secret data (gated by
    /// `privacy_masking`). Structural spans (`Code`, `Url`, `Path`, `Handle`)
    /// are always protected from LLM mangling.
    #[must_use]
    pub const fn is_sensitive(self) -> bool {
        matches!(self, Self::Email | Self::Secret | Self::Card)
    }
}

/// Byte range in the source string that should be preserved verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectedSpan {
    pub start: usize,
    pub end: usize,
    pub kind: ProtectedKind,
}

/// One reversible placeholder mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskEntry {
    pub placeholder: String,
    pub original: String,
    pub kind: ProtectedKind,
}

/// Result of masking a text before remote submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedText {
    pub masked: String,
    pub replacements: Vec<MaskEntry>,
}

/// Find all non-overlapping protected and sensitive spans in `text`, sorted by
/// start offset.
#[must_use]
pub fn find_protected_spans(text: &str) -> Vec<ProtectedSpan> {
    let mut candidates = Vec::new();
    scan_backtick_code(text, &mut candidates);
    scan_urls(text, &mut candidates);
    scan_secrets(text, &mut candidates);
    scan_emails(text, &mut candidates);
    scan_cards(text, &mut candidates);
    scan_paths(text, &mut candidates);
    scan_handles(text, &mut candidates);

    // Earliest start first; ties broken by longest span, then higher priority kind.
    candidates.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| (b.end - b.start).cmp(&(a.end - a.start)))
            .then_with(|| kind_priority(a.kind).cmp(&kind_priority(b.kind)))
    });

    let mut out: Vec<ProtectedSpan> = Vec::new();
    let mut cursor = 0usize;
    for span in candidates {
        if span.start >= cursor && span.end > span.start {
            cursor = span.end;
            out.push(span);
        }
    }
    out
}

const fn kind_priority(kind: ProtectedKind) -> u8 {
    match kind {
        ProtectedKind::Code => 0,
        ProtectedKind::Secret => 1,
        ProtectedKind::Url => 2,
        ProtectedKind::Email => 3,
        ProtectedKind::Card => 4,
        ProtectedKind::Path => 5,
        ProtectedKind::Handle => 6,
    }
}

/// Replace protected spans (and sensitive spans when `mask_sensitive` is true)
/// with deterministic placeholders `⟪P0⟫`, `⟪P1⟫`, …
#[must_use]
pub fn mask_text(text: &str, mask_sensitive: bool) -> MaskedText {
    let spans = find_protected_spans(text);
    if spans.is_empty() {
        return MaskedText { masked: text.to_owned(), replacements: Vec::new() };
    }
    let mut masked = String::with_capacity(text.len());
    let mut replacements = Vec::new();
    let mut cursor = 0usize;

    for span in spans {
        if span.kind.is_sensitive() && !mask_sensitive {
            continue;
        }
        if span.start < cursor {
            continue;
        }
        masked.push_str(&text[cursor..span.start]);
        let placeholder = format!("⟪P{}⟫", replacements.len());
        let original = text[span.start..span.end].to_owned();
        masked.push_str(&placeholder);
        replacements.push(MaskEntry { placeholder, original, kind: span.kind });
        cursor = span.end;
    }
    masked.push_str(&text[cursor..]);
    MaskedText { masked, replacements }
}

/// Restore placeholders `⟪P0⟫` (and whitespace-padded variants `⟪ P0 ⟫`) back
/// into their original strings.
#[must_use]
pub fn unmask_text(output: &str, replacements: &[MaskEntry]) -> String {
    if replacements.is_empty() {
        return output.to_owned();
    }
    let mut result = output.to_owned();
    for (idx, entry) in replacements.iter().enumerate() {
        if result.contains(&entry.placeholder) {
            result = result.replace(&entry.placeholder, &entry.original);
            continue;
        }
        // Tolerate models inserting spaces around placeholder contents.
        let padded = format!("⟪ P{idx} ⟫");
        if result.contains(&padded) {
            result = result.replace(&padded, &entry.original);
        }
    }
    result
}

fn is_token_boundary_before(bytes: &[u8], pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let prev = bytes[pos - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_')
}

fn is_url_char(b: u8) -> bool {
    b.is_ascii_graphic()
        && !matches!(b, b'<' | b'>' | b'"' | b'\'' | b'`' | b'(' | b')' | b'[' | b']' | b'{' | b'}')
}

fn trim_trailing_punct(slice: &str) -> usize {
    let mut end = slice.len();
    while end > 0 {
        let last = slice.as_bytes()[end - 1];
        if matches!(last, b'.' | b',' | b';' | b':' | b'!' | b'?') {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

fn scan_backtick_code(text: &str, out: &mut Vec<ProtectedSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            let mut ticks = 0;
            while i < bytes.len() && bytes[i] == b'`' {
                ticks += 1;
                i += 1;
            }
            // Find matching closing backtick run of same length.
            let mut j = i;
            let mut found = None;
            while j + ticks <= bytes.len() {
                if bytes[j..j + ticks].iter().all(|&b| b == b'`') {
                    found = Some(j + ticks);
                    break;
                }
                j += 1;
            }
            if let Some(end) = found {
                if end > start + ticks * 2 {
                    out.push(ProtectedSpan { start, end, kind: ProtectedKind::Code });
                    i = end;
                    continue;
                }
            }
        } else {
            i += 1;
        }
    }
}

fn scan_urls(text: &str, out: &mut Vec<ProtectedSpan>) {
    const PREFIXES: &[&str] = &["https://", "http://", "ftp://", "ssh://", "git@"];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let matched = PREFIXES
            .iter()
            .find(|&&p| bytes[i..].starts_with(p.as_bytes()));
        if let Some(&prefix) = matched {
            if is_token_boundary_before(bytes, i) {
                let mut end = i + prefix.len();
                while end < bytes.len() && is_url_char(bytes[end]) {
                    end += 1;
                }
                let trimmed = i + trim_trailing_punct(&text[i..end]);
                if trimmed > i + prefix.len() {
                    out.push(ProtectedSpan { start: i, end: trimmed, kind: ProtectedKind::Url });
                    i = trimmed;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn scan_secrets(text: &str, out: &mut Vec<ProtectedSpan>) {
    const SECRET_PREFIXES: &[&str] = &[
        "sk-proj-",
        "sk-ant-",
        "sk-or-",
        "sk-",
        "AIza",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "AKIA",
        "ASIA",
        "eyJ",
    ];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Check `Bearer <token>`
        if bytes[i..].starts_with(b"Bearer ") && is_token_boundary_before(bytes, i) {
            let tok_start = i + 7;
            let mut end = tok_start;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric()
                    || matches!(bytes[end], b'-' | b'_' | b'.' | b'+' | b'/' | b'='))
            {
                end += 1;
            }
            if end - tok_start >= 12 {
                out.push(ProtectedSpan { start: i, end, kind: ProtectedKind::Secret });
                i = end;
                continue;
            }
        }

        if is_token_boundary_before(bytes, i) {
            if let Some(&prefix) = SECRET_PREFIXES
                .iter()
                .find(|&&p| bytes[i..].starts_with(p.as_bytes()))
            {
                let mut end = i + prefix.len();
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_' | b'.'))
                {
                    end += 1;
                }
                let len = end - i;
                let valid = if prefix == "eyJ" {
                    len >= 24 && text[i..end].contains('.')
                } else if prefix == "sk-" {
                    len >= 16
                } else {
                    len >= prefix.len() + 8
                };
                if valid {
                    out.push(ProtectedSpan { start: i, end, kind: ProtectedKind::Secret });
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn scan_emails(text: &str, out: &mut Vec<ProtectedSpan>) {
    let bytes = text.as_bytes();
    for (at, &b) in bytes.iter().enumerate() {
        if b != b'@' || at == 0 || at + 3 >= bytes.len() {
            continue;
        }
        let mut start = at;
        while start > 0 && is_email_local(bytes[start - 1]) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < bytes.len() && is_email_domain(bytes[end]) {
            end += 1;
        }
        let domain_end = at + 1 + trim_trailing_punct(&text[at + 1..end]);
        let local = &text[start..at];
        let domain = &text[at + 1..domain_end];
        if !local.is_empty()
            && !local.starts_with('.')
            && !local.ends_with('.')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
        {
            if let Some(tld) = domain.rsplit('.').next() {
                if tld.len() >= 2 && tld.bytes().all(|c| c.is_ascii_alphabetic()) {
                    out.push(ProtectedSpan {
                        start,
                        end: domain_end,
                        kind: ProtectedKind::Email,
                    });
                }
            }
        }
    }
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn scan_cards(text: &str, out: &mut Vec<ProtectedSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() || (i > 0 && bytes[i - 1].is_ascii_alphanumeric()) {
            i += 1;
            continue;
        }
        let start = i;
        let mut digits = Vec::with_capacity(20);
        let mut end = i;
        let mut last_digit_end = i;
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_digit() {
                digits.push(b - b'0');
                end += 1;
                last_digit_end = end;
            } else if matches!(b, b' ' | b'-')
                && end + 1 < bytes.len()
                && bytes[end + 1].is_ascii_digit()
            {
                end += 1;
            } else {
                break;
            }
        }
        if (13..=19).contains(&digits.len()) && luhn_valid(&digits) {
            out.push(ProtectedSpan { start, end: last_digit_end, kind: ProtectedKind::Card });
            i = last_digit_end;
        } else {
            i = end.max(i + 1);
        }
    }
}

fn luhn_valid(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    let mut double = false;
    for &d in digits.iter().rev() {
        let mut v = u32::from(d);
        if double {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
        double = !double;
    }
    sum % 10 == 0
}

fn scan_paths(text: &str, out: &mut Vec<ProtectedSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_rel = bytes[i..].starts_with(b"~/")
            || bytes[i..].starts_with(b"./")
            || bytes[i..].starts_with(b"../");
        let is_abs = bytes[i] == b'/' && i + 1 < bytes.len() && is_path_segment_start(bytes[i + 1]);
        let is_win = i + 2 < bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && bytes[i + 2] == b'\\';

        if (is_rel || is_abs || is_win) && is_token_boundary_before(bytes, i) {
            let mut end = i;
            while end < bytes.len() && is_path_char(bytes[end]) {
                end += 1;
            }
            let trimmed = i + trim_trailing_punct(&text[i..end]);
            let slice = &text[i..trimmed];
            let slash_count = slice.bytes().filter(|&b| b == b'/' || b == b'\\').count();
            let valid = if is_abs {
                // Require at least two `/` (e.g. `/usr/bin`) or a filename extension (`/foo.rs`)
                // so a single `/word` command/fraction is not over-captured as a file path.
                slash_count >= 2 || slice.contains('.')
            } else {
                slice.len() >= 3
            };
            if valid {
                out.push(ProtectedSpan { start: i, end: trimmed, kind: ProtectedKind::Path });
                i = trimmed;
                continue;
            }
        }
        i += 1;
    }
}

fn is_path_segment_start(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

fn is_path_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'/' | b'\\' | b'.' | b'_' | b'-' | b'~' | b':')
}

fn scan_handles(text: &str, out: &mut Vec<ProtectedSpan>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@'
            && is_token_boundary_before(bytes, i)
            && i + 2 <= bytes.len()
            && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'_')
        {
            let mut end = i + 2;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'-' | b'.'))
            {
                end += 1;
            }
            let trimmed = i + trim_trailing_punct(&text[i..end]);
            if trimmed >= i + 3 {
                out.push(ProtectedSpan { start: i, end: trimmed, kind: ProtectedKind::Handle });
                i = trimmed;
                continue;
            }
        }
        i += 1;
    }
}
