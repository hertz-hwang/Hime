//! Moran-style post-translation candidate filters for Shuangpin mode:
//! 1. Common charset filter (`!shuangpin_extended_charset`, `Ctrl+Shift+G`)
//! 2. Pin filter (`shuangpin_pin_enable`, `Ctrl+T` / `Ctrl+-` / `Ctrl+=` / `//`)
//! 3. Emoji injection (`shuangpin_emoji`, `Ctrl+Q`)
//! 4. Simplified → Traditional conversion (`shuangpin_traditional`, `Ctrl+S`)
//! 5. Composable inspection comments: aux hint, quick-code hint, chaifen
//!    (`Ctrl+I`), tone-marked pinyin (`Ctrl+.`), and Unicode (`Ctrl+U`)
//! 6. Displayed-text deduplication

use std::collections::{HashMap, HashSet};

use crate::config::{Config, ShuangpinMode};

use super::assets::ShuangpinAssets;
use super::candidate::{CandSource, SpCandidate};
use super::hybrid::{PIN_INDICATOR, QUICK_CODE_INDICATOR};

/// Context passed into [`apply_filters`].
#[derive(Debug, Clone, Copy)]
pub struct FilterContext<'a> {
    /// Active unconfirmed raw input buffer (for pin lookup & quick-code exclusion).
    pub raw_input: &'a str,
    /// Skip charset/pin/emoji filters when displaying reverse lookup or special tools.
    pub is_special_or_reverse: bool,
    /// Skip emoji injection (e.g. inside `o`-commands, `;`, `/`, panacea).
    pub suppress_emoji: bool,
    /// Skip pin lookup (e.g. inside panacea `codeA//codeB` query segment).
    pub suppress_pin: bool,
}

/// Apply the full Moran filter stack to a candidate list.
#[must_use]
pub fn apply_filters(
    mut candidates: Vec<SpCandidate>,
    ctx: FilterContext<'_>,
    assets: &ShuangpinAssets,
    config: Config,
    limit: usize,
) -> Vec<SpCandidate> {
    // 1. Common charset filter (only filters non-common single characters when
    //    `shuangpin_extended_charset` is false and not in reverse/special mode).
    if !config.shuangpin_extended_charset
        && !ctx.is_special_or_reverse
        && !assets.shared.charset.is_empty()
    {
        let filtered: Vec<SpCandidate> = candidates
            .iter()
            .filter(|c| keep_under_charset(c, &assets.shared.charset))
            .cloned()
            .collect();
        if !filtered.is_empty() {
            candidates = filtered;
        }
    }

    // 2. Pin filter: prepend user-pinned candidates for the active code.
    let clean_code: String = ctx.raw_input.chars().filter(|&c| c != '\'').collect();
    if config.shuangpin_pin_enable && !ctx.is_special_or_reverse && !ctx.suppress_pin && !clean_code.is_empty() {
        let pinned = assets.pins.get(&clean_code);
        if !pinned.is_empty() {
            let existing_meta: HashMap<&str, &SpCandidate> = candidates
                .iter()
                .map(|c| (c.genuine.as_str(), c))
                .collect();
            let mut merged = Vec::with_capacity(pinned.len() + candidates.len());
            let mut pinned_set = HashSet::new();
            for text in pinned {
                pinned_set.insert(text.clone());
                let mut cand = if let Some(orig) = existing_meta.get(text.as_str()) {
                    let mut c = (*orig).clone();
                    c.source = CandSource::Pinned;
                    c.comment = PIN_INDICATOR.to_owned();
                    c.consumed_bytes = ctx.raw_input.len();
                    c.strip_tail_aux = 0;
                    c
                } else {
                    SpCandidate {
                        genuine: text.clone(),
                        text,
                        comment: PIN_INDICATOR.to_owned(),
                        sp_split: ctx.raw_input.to_owned(),
                        py_split: ctx.raw_input.to_owned(),
                        consumed_bytes: ctx.raw_input.len(),
                        strip_tail_aux: 0,
                        source: CandSource::Pinned,
                        token_lens: vec![ctx.raw_input.len()],
                        quality: 1000.0,
                        last_token_had_aux: false,
                        is_quick_code: false,
                        has_incomplete_tail: false,
                    }
                };
                cand.is_quick_code = false;
                merged.push(cand);
            }
            for cand in candidates {
                if !pinned_set.contains(&cand.genuine) {
                    merged.push(cand);
                }
            }
            candidates = merged;
        }
    }

    // 3. Emoji injection (inserts matching Emoji right after triggering Chinese words).
    if config.shuangpin_emoji && !ctx.is_special_or_reverse && !ctx.suppress_emoji {
        let mut with_emoji = Vec::with_capacity(candidates.len() + 4);
        let mut total_emoji = 0usize;
        let mut seen_emoji = HashSet::new();
        for (idx, cand) in candidates.into_iter().enumerate() {
            let trigger = idx < 8
                && total_emoji < 4
                && !matches!(
                    cand.source,
                    CandSource::English
                        | CandSource::EnglishNewWord
                        | CandSource::Special
                        | CandSource::Reverse
                        | CandSource::Emoji
                );
            let emojis: Vec<String> = if trigger {
                assets
                    .shared
                    .emoji
                    .emojis_for(&cand.genuine)
                    .iter()
                    .filter(|e| seen_emoji.insert((*e).clone()))
                    .take(2)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let consumed = cand.consumed_bytes;
            let strip = cand.strip_tail_aux;
            let sp_split = cand.sp_split.clone();
            let py_split = cand.py_split.clone();
            with_emoji.push(cand);
            for em in emojis {
                total_emoji += 1;
                with_emoji.push(SpCandidate {
                    genuine: em.clone(),
                    text: em,
                    comment: String::new(),
                    sp_split: sp_split.clone(),
                    py_split: py_split.clone(),
                    consumed_bytes: consumed,
                    strip_tail_aux: strip,
                    source: CandSource::Emoji,
                    token_lens: Vec::new(),
                    quality: 0.0,
                    last_token_had_aux: false,
                    is_quick_code: false,
                    has_incomplete_tail: false,
                });
            }
        }
        candidates = with_emoji;
    }

    // 4. Simplified → Traditional conversion (`Ctrl+S`), preserving `genuine` Simplified!
    if config.shuangpin_traditional {
        for cand in &mut candidates {
            if !matches!(
                cand.source,
                CandSource::English | CandSource::EnglishNewWord | CandSource::Emoji
            ) {
                cand.text = assets.shared.script.to_traditional(&cand.genuine);
            }
        }
    }

    // 5. Inspection comments (aux hint, quick-code hint, chaifen, pinyin, unicode).
    let is_fushai = config.shuangpin_mode == ShuangpinMode::AuxFilter;
    let is_pure = config.shuangpin_mode == ShuangpinMode::Pure;
    for cand in &mut candidates {
        if matches!(
            cand.source,
            CandSource::Special
                | CandSource::Reverse
                | CandSource::English
                | CandSource::EnglishNewWord
                | CandSource::Emoji
        ) {
            continue;
        }
        annotate_candidate(cand, &clean_code, is_fushai, is_pure, assets, config);
    }

    // 6. Deduplicate by displayed text and truncate to `limit`.
    let mut seen_display = HashSet::new();
    let mut out = Vec::with_capacity(candidates.len().min(limit));
    for cand in candidates {
        if seen_display.insert(cand.text.clone()) {
            out.push(cand);
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn keep_under_charset(cand: &SpCandidate, charset: &super::assets::CharsetDb) -> bool {
    if matches!(
        cand.source,
        CandSource::Pinned
            | CandSource::Reverse
            | CandSource::Special
            | CandSource::Emoji
            | CandSource::English
            | CandSource::EnglishNewWord
    ) {
        return true;
    }
    let mut it = cand.genuine.chars();
    match (it.next(), it.next()) {
        (Some(ch), None) => charset.is_common(ch),
        _ => true,
    }
}

fn annotate_candidate(
    cand: &mut SpCandidate,
    clean_code: &str,
    is_fushai: bool,
    is_pure: bool,
    assets: &ShuangpinAssets,
    config: Config,
) {
    let chars: Vec<char> = cand.genuine.chars().collect();
    if chars.is_empty() {
        return;
    }
    let single = chars.len() == 1;

    // 5a. Aux hint + Quick-code hint (Moran `moran_hint_filter.lua` style).
    let aux_hint = if config.shuangpin_aux_hint {
        if single {
            let codes: Vec<String> = assets
                .shared
                .aux
                .entries(chars[0])
                .iter()
                .map(|e| format!("{}{}", char::from(e.aux[0]), char::from(e.aux[1])))
                .collect();
            (!codes.is_empty()).then(|| codes.join(" "))
        } else if is_fushai && matches!(cand.source, CandSource::Smart | CandSource::AuxMatched) {
            let mut parts = Vec::with_capacity(chars.len());
            let mut ok = true;
            for &ch in &chars {
                if let Some(a) = assets.shared.aux.primary_aux(ch) {
                    parts.push(format!("{}{}", char::from(a[0]), char::from(a[1])));
                } else {
                    ok = false;
                    break;
                }
            }
            (ok && !parts.is_empty()).then(|| parts.join(" "))
        } else {
            None
        }
    } else {
        None
    };

    let qc_hint = if config.shuangpin_quick_code_hint && !is_fushai && !is_pure {
        let codes: Vec<&str> = assets
            .fixed
            .codes_for(&cand.genuine)
            .iter()
            .filter(|code| {
                (code.len() < 4 || (config.shuangpin_inject_fixed_words && chars.len() >= 3))
                    && code.as_str() != clean_code
            })
            .map(String::as_str)
            .collect();
        (!codes.is_empty()).then(|| codes.join(" "))
    } else {
        None
    };

    match (aux_hint, qc_hint) {
        (Some(a), Some(q)) => {
            let hint = format!("{a}{QUICK_CODE_INDICATOR}{q}");
            if cand.comment.is_empty() || cand.comment == QUICK_CODE_INDICATOR {
                cand.comment = hint;
            } else {
                cand.comment = format!("{} ¦ {hint}", cand.comment);
            }
        }
        (Some(a), None) => {
            if !is_fushai && cand.comment.is_empty() {
                cand.comment = a;
            } else if !is_fushai && cand.comment == QUICK_CODE_INDICATOR {
                cand.comment = format!("{a}{QUICK_CODE_INDICATOR}");
            } else if cand.comment.is_empty() {
                cand.comment = a;
            } else {
                cand.comment = format!("{} ¦ {a}", cand.comment);
            }
        }
        (None, Some(q)) => {
            if cand.comment.is_empty() {
                cand.comment = format!("{QUICK_CODE_INDICATOR}{q}");
            } else if cand.comment == QUICK_CODE_INDICATOR {
                cand.comment = format!("{QUICK_CODE_INDICATOR}{q}");
            } else {
                cand.comment = format!("{} ¦ {QUICK_CODE_INDICATOR}{q}", cand.comment);
            }
        }
        (None, None) => {}
    }

    // 5b. Chaifen (`Ctrl+I`, 拆分滤镜).
    if config.shuangpin_chaifen && single {
        if let Some(chai) = assets.shared.aux.chaifen_hint(chars[0]) {
            push_comment_part(&mut cand.comment, &format!("〔{chai}〕"));
        }
    }

    // 5c. Pinyin tone hint (`Ctrl+.`, 拼音滤镜).
    if config.shuangpin_pinyin_hint && chars.len() <= 4 {
        let mut pys = Vec::with_capacity(chars.len());
        for &ch in &chars {
            if let Some(py) = assets.shared.pinyin_hint.hint(ch) {
                let first = py
                    .split([' ', ',', ';', '〔', '〕', '｜', '|'])
                    .find(|s| !s.is_empty())
                    .unwrap_or(py);
                pys.push(first);
            }
        }
        if pys.len() == chars.len() {
            push_comment_part(&mut cand.comment, &pys.join(" "));
        }
    }

    // 5d. Unicode hint (`Ctrl+U`, Unicode 滤镜).
    if config.shuangpin_unicode_hint && single {
        let cp = cand.text.chars().next().unwrap_or(chars[0]) as u32;
        cand.comment.push_str(&format!("[U+{cp:x}]"));
    }
}

fn push_comment_part(comment: &mut String, part: &str) {
    if part.is_empty() {
        return;
    }
    if !comment.is_empty() {
        comment.push(' ');
    }
    comment.push_str(part);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::shuangpin::assets::{
        EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets,
    };

    fn shipped_assets_with_pins() -> ShuangpinAssets {
        let zrm_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/schemes/zrmpy");
        let pins = Arc::new(PinStore::in_memory());
        ShuangpinAssets::load_for_scheme(
            Some(&zrm_dir),
            &SharedShuangpinTables::new(),
            pins,
            Arc::new(EnglishUserStore::in_memory()),
        )
    }

    #[test]
    fn charset_pin_emoji_s2t_and_inspection_filters() {
        let assets = shipped_assets_with_pins();
        assets.pins.toggle_pin("nihk", "拟好");

        let mut cfg = Config::default();
        cfg.shuangpin_extended_charset = false;
        cfg.shuangpin_pin_enable = true;
        cfg.shuangpin_emoji = true;
        cfg.shuangpin_traditional = true;
        cfg.shuangpin_chaifen = true;
        cfg.shuangpin_pinyin_hint = true;
        cfg.shuangpin_unicode_hint = true;
        cfg.shuangpin_aux_hint = true;

        // Include a rare CJK Ext-B char `𠀀` that should be filtered when extended_charset=false.
        let input = vec![
            SpCandidate::simple("好", "", "hk", 2, CandSource::Smart),
            SpCandidate::simple("龙", "", "ls", 2, CandSource::Smart),
            SpCandidate::simple("𠀀", "", "aa", 2, CandSource::Smart),
        ];
        let ctx = FilterContext {
            raw_input: "nihk",
            is_special_or_reverse: false,
            suppress_emoji: false,
            suppress_pin: false,
        };
        let out = apply_filters(input, ctx, &assets, cfg, 20);

        // Pin `拟好` prepended at #1, converted to Traditional `擬好` while genuine stays `拟好`!
        assert_eq!(out[0].source, CandSource::Pinned);
        assert_eq!(out[0].genuine, "拟好");
        assert_eq!(out[0].text, "擬好");
        assert!(out[0].comment.contains(PIN_INDICATOR));

        // Rare char filtered out.
        assert!(!out.iter().any(|c| c.genuine == "𠀀"));

        // `龙` converted to `龍`, genuine stays `龙`, has chaifen/pinyin/unicode/aux comments!
        let dragon = out.iter().find(|c| c.genuine == "龙").expect("龙 present");
        assert_eq!(dragon.text, "龍");
        assert!(dragon.comment.contains("[U+9f8d]"), "comment={}", dragon.comment);
        assert!(dragon.comment.contains("lóng"), "comment={}", dragon.comment);

        // `好` has chaifen `女子`, aux `nz`, pinyin `hǎo`, unicode `[U+597d]`.
        let hao = out.iter().find(|c| c.genuine == "好").expect("好 present");
        assert!(hao.comment.contains("nz"), "comment={}", hao.comment);
        assert!(hao.comment.contains("女子"), "comment={}", hao.comment);
        assert!(hao.comment.contains("hǎo"), "comment={}", hao.comment);
        assert!(hao.comment.contains("[U+597d]"), "comment={}", hao.comment);

        // Emoji injected after matching Chinese word (e.g. `龙` -> 🐉).
        assert!(out.iter().any(|c| c.source == CandSource::Emoji), "expected emoji in {:?}", out.iter().map(|c| &c.text).collect::<Vec<_>>());
    }
}
