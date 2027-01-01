//! Stateful Shuangpin composition engine owned by [`crate::Session`].
//!
//! Encapsulates all Moran-style interactive state for `CodeType::Quanpin`
//! and `CodeType::Shuangpin` sessions while keeping 形码 and 形码整句 untouched:
//! - Progressive segmented confirmation (`confirmed`) & `Backspace` unconfirm
//! - `Tab` / `Shift+Tab` syllable cursor jumping & mid-code aux insertion
//! - `Ctrl+L` segmentation rotation & `Ctrl+L` / `Ctrl+O` auxiliary-code steal
//! - `Ctrl+T` / `Ctrl+-` / `Ctrl+=` pin management & `codeA//codeB` panacea
//! - `Ctrl+K` user English word deletion
//! - Live toggles (`Ctrl+I`, `Ctrl+.`, `Ctrl+U`, `Ctrl+S`, `Ctrl+Q`, `Ctrl+X`, `Ctrl+Shift+G`)
//! - Smart `;` secondary selection (skipping Emoji on page 1)
//! - Optional idle `;` quick symbols (`;a`..`;z`, `;;`, `;d` repeat)
//! - Optional `Shift+B/L/Y/V/Q` shorthands

use crate::config::{Config, ShuangpinMode};

use super::candidate::{CandSource, SpCandidate};
use super::filters::{apply_filters, FilterContext};
use super::fushai::{AuxPriorityState, FushaiEngine};
use super::hybrid::{HybridEngine, WordIjrqState};
use super::special;

/// Maximum candidates retrieved into the Shuangpin window (matches Hime paging).
pub const SP_WINDOW_LIMIT: usize = 64;

/// One confirmed prefix segment inside an ongoing Shuangpin composition.
#[derive(Debug, Clone)]
pub struct ConfirmedSegment {
    /// Displayed text (may be Traditional if `shuangpin_traditional` was on).
    pub text: String,
    /// Genuine Simplified text (for LM learning & panacea pinning).
    pub genuine: String,
    /// Exact raw bytes consumed from the front of the buffer for this segment.
    pub raw_consumed: String,
    /// Exact trailing aux bytes stripped from the end (Fushai mode; restored on Backspace).
    pub tail_aux_stripped: String,
    /// Whether the final token in `raw_consumed` carried an inline aux code.
    pub last_token_had_aux: bool,
    /// Whether `Ctrl+L` / `Ctrl+O` currently stole the last aux byte into the next segment.
    pub aux_stolen: bool,
    /// The stolen byte (so pressing `Ctrl+L` / `Ctrl+O` again returns it cleanly).
    pub stolen_aux_byte: Option<u8>,
    /// Canonical pinyin syllables matched by this segment (e.g. `["ling"]`),
    /// used for high-confidence same-composition OOV phrase learning.
    pub py_syllables: Vec<String>,
    /// 1-based absolute candidate rank when this segment was selected.
    pub selected_rank: usize,
    /// Origin tag of the candidate selected for this segment.
    pub source: CandSource,
    /// Whether auxiliary-code disambiguation participated in selecting this segment.
    pub had_aux: bool,
}

/// Complete Moran session state machine (owned by `Session` for `CodeType::Quanpin` and `CodeType::Shuangpin`).
#[derive(Debug)]
pub struct ShuangpinComposer {
    pub engine: HybridEngine,
    pub confirmed: Vec<ConfirmedSegment>,
    /// Byte cursor inside `Session::input_buffer` (in `0..=input_buffer.len()`).
    pub cursor_pos: usize,
    /// Rich candidate window corresponding 1:1 with `Session::window`.
    pub sp_window: Vec<SpCandidate>,
    pub word_ijrq: WordIjrqState,
    pub aux_priority: AuxPriorityState,
    /// Most recent committed text (for `;d` quick-symbol repeat).
    pub last_committed: String,
    /// Waiting for the 2nd key after an idle `;` when `shuangpin_quick_symbols` is on.
    pub quick_symbol_pending: bool,
}

impl ShuangpinComposer {
    #[must_use]
    pub fn new(engine: HybridEngine) -> Self {
        Self {
            engine,
            confirmed: Vec::new(),
            cursor_pos: 0,
            sp_window: Vec::new(),
            word_ijrq: WordIjrqState::default(),
            aux_priority: AuxPriorityState::default(),
            last_committed: String::new(),
            quick_symbol_pending: false,
        }
    }

    /// Clear in-progress composition while preserving `last_committed` (for `;d`).
    pub fn clear_composition(&mut self) {
        self.confirmed.clear();
        self.cursor_pos = 0;
        self.sp_window.clear();
        self.word_ijrq.reset();
        self.aux_priority.reset();
        self.quick_symbol_pending = false;
    }

    /// Joined display text of all confirmed segments.
    #[must_use]
    pub fn confirmed_display(&self) -> String {
        let mut s = String::new();
        for seg in &self.confirmed {
            s.push_str(&seg.text);
        }
        s
    }

    /// Joined genuine Simplified text of all confirmed segments.
    #[must_use]
    pub fn confirmed_genuine(&self) -> String {
        let mut s = String::new();
        for seg in &self.confirmed {
            s.push_str(&seg.genuine);
        }
        s
    }

    /// Context string for decoding the active unconfirmed buffer: previous commit
    /// context followed by any already-confirmed segments in this sentence.
    #[must_use]
    pub fn effective_context(&self, commit_context: &str) -> String {
        if self.confirmed.is_empty() {
            return commit_context.to_owned();
        }
        let mut ctx = String::from(commit_context);
        for seg in &self.confirmed {
            ctx.push_str(&seg.genuine);
        }
        let chars: Vec<char> = ctx.chars().collect();
        if chars.len() > 2 {
            chars[chars.len() - 2..].iter().collect()
        } else {
            ctx
        }
    }

    /// Translate the current unconfirmed `raw_input` buffer through the full
    /// Moran Shuangpin stack (panacea / special / reverse / hybrid or fushai /
    /// English / filters) and store the rich window in `self.sp_window`.
    pub fn refresh(&mut self, raw_input: &str, commit_context: &str, config: Config) {
        if raw_input.is_empty() {
            self.sp_window.clear();
            self.word_ijrq.reset();
            self.aux_priority.reset();
            return;
        }

        let context = self.effective_context(commit_context);
        let is_sentence_making = !self.confirmed.is_empty();

        // 1. Panacea `codeA//codeB` (when pinning is enabled).
        if config.shuangpin_pin_enable {
            if let Some((_pin_code, query)) = special::split_panacea(raw_input) {
                if query.is_empty() {
                    self.sp_window.clear();
                    return;
                }
                let raw_cands = self.translate_core(query, &context, config, is_sentence_making);
                self.sp_window = apply_filters(
                    raw_cands,
                    FilterContext {
                        raw_input: query,
                        is_special_or_reverse: false,
                        suppress_emoji: true,
                        suppress_pin: true,
                    },
                    &self.engine.assets,
                    config,
                    SP_WINDOW_LIMIT,
                );
                return;
            }
        }

        // 2. Special & reverse translators.
        if let Some(special_cands) = self.try_special_or_reverse(raw_input, config) {
            self.sp_window = apply_filters(
                special_cands,
                FilterContext {
                    raw_input,
                    is_special_or_reverse: true,
                    suppress_emoji: true,
                    suppress_pin: true,
                },
                &self.engine.assets,
                config,
                SP_WINDOW_LIMIT,
            );
            return;
        }

        // 3. Normal Shuangpin + optional English mixing.
        let suppress_emoji = raw_input.starts_with('o') || raw_input.starts_with(';');
        let raw_cands = self.translate_core(raw_input, &context, config, is_sentence_making);
        self.sp_window = apply_filters(
            raw_cands,
            FilterContext {
                raw_input,
                is_special_or_reverse: false,
                suppress_emoji,
                suppress_pin: false,
            },
            &self.engine.assets,
            config,
            SP_WINDOW_LIMIT,
        );
    }

    fn try_special_or_reverse(&self, raw_input: &str, config: Config) -> Option<Vec<SpCandidate>> {
        if let Some(dt) = special::translate_datetime(raw_input) {
            return Some(dt);
        }
        if let Some(num) = special::translate_number(raw_input) {
            return Some(num);
        }
        if let Some(uni) = special::translate_unicode(raw_input) {
            return Some(uni);
        }
        if let Some(syms) = special::translate_symbols(raw_input, &self.engine.assets, SP_WINDOW_LIMIT)
        {
            return Some(syms);
        }
        if let Some(rev) = special::translate_reverse(
            raw_input,
            self.engine.map.as_ref(),
            &self.engine.lexicon,
            &self.engine.assets,
            config,
            SP_WINDOW_LIMIT,
        ) {
            return Some(rev);
        }
        None
    }

    fn translate_core(
        &mut self,
        raw_input: &str,
        context: &str,
        config: Config,
        is_sentence_making: bool,
    ) -> Vec<SpCandidate> {
        // Manual English `/ad` / `/add` word creation takes top priority.
        if config.shuangpin_english && special::is_manual_english_add(raw_input).is_some() {
            return special::translate_english(raw_input, &self.engine.assets, SP_WINDOW_LIMIT);
        }

        let has_upper = raw_input.bytes().any(|b| b.is_ascii_uppercase());
        let is_forced_slash_single = is_hybrid_slash_single(raw_input, self.engine.is_quanpin());
        let has_english_slash = raw_input.contains('/') && !is_forced_slash_single;

        // Uppercase or English slash-phrase (`Panda/Eats`): pure English translator.
        if config.shuangpin_english && (has_upper || has_english_slash) {
            let mut eng = special::translate_english(raw_input, &self.engine.assets, SP_WINDOW_LIMIT);
            if eng.is_empty() {
                eng = special::auto_english_new_word_candidates(raw_input);
            }
            return eng;
        }

        // Main Chinese translator (Shuangpin or Quanpin).
        let mut cands = match config.shuangpin_mode {
            ShuangpinMode::Hybrid | ShuangpinMode::Pure => self.engine.translate(
                raw_input,
                context,
                config,
                is_sentence_making,
                Some(&mut self.word_ijrq),
                SP_WINDOW_LIMIT,
            ),
            ShuangpinMode::AuxFilter => FushaiEngine::translate(
                &self.engine,
                raw_input,
                context,
                config,
                Some(&mut self.aux_priority),
                SP_WINDOW_LIMIT,
            ),
        };

        // English mixed-input merging for lowercase length >= 4 (e.g. `iphone`, `hello`).
        if config.shuangpin_english && special::should_query_english(raw_input) {
            let mut eng = special::translate_english(raw_input, &self.engine.assets, 16);
            if !eng.is_empty() {
                let has_full_cn = cands
                    .iter()
                    .any(|c| c.consumed_bytes == raw_input.len() && !c.has_incomplete_tail);
                if !has_full_cn {
                    // No full-span Chinese match (e.g. `iphone`): English takes #1!
                    let mut merged = eng;
                    merged.extend(cands);
                    cands = merged;
                } else if self.engine.is_quanpin() {
                    // In Quanpin, pure Chinese words like `women`/`name` and single
                    // syllables like `long`/`chan` should not be crowded by English
                    // prefix completions: keep only exact English matches for multi-
                    // syllable words, placed near the end of page 1.
                    if !crate::pinyin::syllables::is_syllable_text(raw_input) {
                        eng.retain(|c| c.text.eq_ignore_ascii_case(raw_input));
                        if !eng.is_empty() {
                            let insert_at = cands.len().min(config.page_size.saturating_sub(1).max(3));
                            let tail = cands.split_off(insert_at);
                            cands.extend(eng.into_iter().take(1));
                            cands.extend(tail);
                        }
                    }
                } else {
                    // Insert English candidates right after top 2 Chinese candidates so both
                    // Chinese words and English words are reachable on page 1.
                    let insert_at = cands.len().min(2);
                    let tail = cands.split_off(insert_at);
                    cands.extend(eng);
                    cands.extend(tail);
                }
            } else if cands.is_empty() {
                cands = special::auto_english_new_word_candidates(raw_input);
            }
        }

        cands
    }

    /// Build the inline `preedit` and candidate-window `code_line` for the
    /// current Shuangpin composition state.
    #[must_use]
    pub fn format_display(
        &self,
        raw_input: &str,
        focused_abs: usize,
        config: Config,
    ) -> (String, String) {
        if self.quick_symbol_pending {
            return (";".to_owned(), "; 〔快符〕".to_owned());
        }

        let confirmed = self.confirmed_display();
        let focused = self.sp_window.get(focused_abs);

        // Panacea prompt display: `〔加词 | codeA〕 <query>`
        let is_qp = self.engine.is_quanpin();
        let show_pinyin = is_qp || config.shuangpin_preedit_pinyin;
        if config.shuangpin_pin_enable {
            if let Some((pin_code, query)) = special::split_panacea(raw_input) {
                let active_split = if query.is_empty() {
                    String::new()
                } else if let Some(cand) = focused.filter(|c| c.consumed_bytes == query.len()) {
                    if show_pinyin
                        && !cand.py_split.is_empty()
                        && (!is_qp || quanpin_split_matches_input(&cand.py_split, query))
                    {
                        cand.py_split.clone()
                    } else if !is_qp && !cand.sp_split.is_empty() {
                        cand.sp_split.clone()
                    } else {
                        query.to_owned()
                    }
                } else {
                    query.to_owned()
                };
                let preedit = if confirmed.is_empty() {
                    raw_input.to_owned()
                } else {
                    format!("{confirmed}{raw_input}")
                };
                let code_line = if active_split.is_empty() {
                    format!("〔加词 | {pin_code}〕 {confirmed}")
                } else {
                    format!("〔加词 | {pin_code}〕 {confirmed}{active_split}")
                };
                return (preedit, code_line.trim_end().to_owned());
            }
        }

        // Caret indicator when `Tab` moved cursor inside `raw_input`.
        let caret_in_mid = self.cursor_pos < raw_input.len();
        if caret_in_mid {
            let split_at = self.cursor_pos.min(raw_input.len());
            let marked = format!("{}|{}", &raw_input[..split_at], &raw_input[split_at..]);
            let full = if confirmed.is_empty() {
                marked
            } else {
                format!("{confirmed}{marked}")
            };
            return (full.clone(), full);
        }

        // Standard preedit and code_line.
        let active_preedit = if is_qp {
            raw_input.to_owned()
        } else if config.shuangpin_preedit_pinyin {
            focused
                .and_then(|c| {
                    (c.consumed_bytes == raw_input.len() && !c.py_split.is_empty())
                        .then(|| c.py_split.clone())
                })
                .or_else(|| self.engine.map.as_ref().and_then(|m| m.display(raw_input)))
                .unwrap_or_else(|| raw_input.to_owned())
        } else {
            raw_input.to_owned()
        };

        let active_code_line = if show_pinyin {
            focused
                .and_then(|c| {
                    (c.consumed_bytes == raw_input.len()
                        && !c.py_split.is_empty()
                        && (!is_qp || quanpin_split_matches_input(&c.py_split, raw_input)))
                        .then(|| c.py_split.clone())
                })
                .or_else(|| self.engine.map.as_ref().and_then(|m| m.display(raw_input)))
                .unwrap_or_else(|| raw_input.to_owned())
        } else {
            focused
                .and_then(|c| {
                    (c.consumed_bytes == raw_input.len() && !c.sp_split.is_empty())
                        .then(|| c.sp_split.clone())
                })
                .unwrap_or_else(|| raw_input.to_owned())
        };

        if confirmed.is_empty() {
            (active_preedit, active_code_line)
        } else {
            (
                format!("{confirmed}{active_preedit}"),
                format!("{confirmed} {active_code_line}"),
            )
        }
    }

    /// Compute the next byte cursor position inside `raw_input` for `Tab` / `Shift+Tab`.
    #[must_use]
    pub fn next_tab_cursor(
        &self,
        raw_input: &str,
        focused_abs: usize,
        backward: bool,
    ) -> usize {
        let len = raw_input.len();
        if len == 0 {
            return 0;
        }
        let mut stops: Vec<usize> = Vec::new();
        if let Some(cand) = self.sp_window.get(focused_abs) {
            if !cand.token_lens.is_empty() && cand.consumed_bytes == len {
                let mut acc = 0usize;
                for &tlen in &cand.token_lens {
                    acc = (acc + tlen).min(len);
                    if acc > 0 && stops.last().copied() != Some(acc) {
                        stops.push(acc);
                    }
                }
            }
        }
        if stops.is_empty() {
            if self.engine.is_quanpin() {
                if raw_input.bytes().all(|b| b.is_ascii_lowercase()) {
                    if let Some(form) = crate::pinyin::syllables::segmentations(raw_input, 1).into_iter().next() {
                        let mut acc = 0usize;
                        for pat in form {
                            acc = (acc + pat.text.len()).min(len);
                            if acc > 0 && stops.last().copied() != Some(acc) {
                                stops.push(acc);
                            }
                        }
                    }
                }
            }
            if stops.is_empty() {
                let mut pos = 2usize;
                while pos < len {
                    stops.push(pos);
                    pos += 2;
                }
            }
            stops.push(len);
        }
        if stops.last().copied() != Some(len) {
            stops.push(len);
        }

        if backward {
            if let Some(&prev) = stops.iter().rev().find(|&&s| s < self.cursor_pos) {
                prev
            } else {
                *stops.last().unwrap_or(&len)
            }
        } else if let Some(&next) = stops.iter().find(|&&s| s > self.cursor_pos) {
            next
        } else {
            stops[0]
        }
    }

    /// Try Moran's `Ctrl+L` / `Ctrl+O` auxiliary-code steal/return from the
    /// immediately preceding confirmed segment.
    ///
    /// Returns `true` if the buffer was modified.
    pub fn try_steal_or_return_aux(&mut self, raw_input: &mut String) -> bool {
        let Some(last) = self.confirmed.last_mut() else {
            return false;
        };
        if last.aux_stolen {
            // Return the stolen byte back out of `raw_input`.
            if let Some(stolen) = last.stolen_aux_byte.take() {
                if raw_input.as_bytes().first().copied() == Some(stolen) {
                    raw_input.remove(0);
                    self.cursor_pos = self.cursor_pos.saturating_sub(1).min(raw_input.len());
                }
            }
            last.aux_stolen = false;
            return true;
        }
        if !last.last_token_had_aux {
            return false;
        }
        // Take the last lowercase ASCII letter from `last.raw_consumed` (trailing aux).
        let Some(aux_byte) = last
            .raw_consumed
            .as_bytes()
            .iter()
            .rev()
            .copied()
            .find(|b| b.is_ascii_lowercase())
        else {
            return false;
        };
        raw_input.insert(0, char::from(aux_byte));
        self.cursor_pos = (self.cursor_pos + 1).min(raw_input.len());
        last.aux_stolen = true;
        last.stolen_aux_byte = Some(aux_byte);
        true
    }
}

/// Check whether `raw` is a Hybrid forced single-char code:
/// - Shuangpin: `YYX/` or `YYXX/`
/// - Quanpin: `<...>`<1..=2 aux>/` (without `//`)
pub(crate) fn is_hybrid_slash_single(raw: &str, is_quanpin: bool) -> bool {
    if is_quanpin {
        if raw.contains("//") || !raw.ends_with('/') {
            return false;
        }
        let Some((left, right)) = raw.rsplit_once('`') else {
            return false;
        };
        !left.is_empty()
            && matches!(right.len(), 2 | 3)
            && right[..right.len() - 1]
                .bytes()
                .all(|c| c.is_ascii_lowercase())
    } else {
        let b = raw.as_bytes();
        matches!(b.len(), 4 | 5)
            && b[b.len() - 1] == b'/'
            && b[..b.len() - 1].iter().all(|c| c.is_ascii_lowercase())
    }
}

/// Moran `Ctrl+L` forced segmentation rotation (`moran_processor.lua`).
///
/// For Shuangpin (`is_quanpin = false`), supports raw lengths 4, 5, 6, 7:
/// - 4: `2'2 → 4`, `4 → 2'2`
/// - 5: `2-3 → 3'2`, `3-2 → 2'3`, `4o → 2'3`
/// - 6: `2-2-2 → 3'3`, `3-3 → 2'2'2`, `4-2 → 3'3`, `2-4 → 3'3`
/// - 7: `2-2-3 → 2'3'2`, `2-3-2 → 3'2'2`, `3-2-2 → 2'2'3`
///
/// For Quanpin (`is_quanpin = true`), cycles through distinct complete syllable
/// segmentations of `clean` (e.g. `xian` ↔ `xi'an`, `fangan` ↔ `fang'an`).
#[must_use]
pub fn rotate_segmentation(
    raw_input: &str,
    focused: Option<&SpCandidate>,
    is_quanpin: bool,
) -> Option<String> {
    if is_quanpin {
        return rotate_quanpin_segmentation(raw_input, focused);
    }
    let clean: String = raw_input.chars().filter(|&c| c != '\'').collect();
    if !clean.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }

    // Determine current segment lengths from explicit `'` or focused candidate's `token_lens`.
    let current_lens: Vec<usize> = if raw_input.contains('\'') {
        raw_input.split('\'').filter(|s| !s.is_empty()).map(str::len).collect()
    } else if let Some(cand) = focused {
        if cand.consumed_bytes == raw_input.len() && !cand.token_lens.is_empty() {
            cand.token_lens.clone()
        } else {
            vec![clean.len()]
        }
    } else {
        vec![clean.len()]
    };

    let next_lens: &[usize] = match (clean.len(), current_lens.as_slice()) {
        (4, [2, 2]) if raw_input.contains('\'') => &[4],
        (4, _) => &[2, 2],
        (5, [2, 3]) => &[3, 2],
        (5, [3, 2]) => &[2, 3],
        (5, [5]) if clean.ends_with('o') => &[2, 3],
        (5, _) => &[2, 3],
        (6, [2, 2, 2]) => &[3, 3],
        (6, [3, 3]) => &[2, 2, 2],
        (6, [4, 2]) | (6, [2, 4]) => &[3, 3],
        (6, _) => &[3, 3],
        (7, [2, 2, 3]) => &[2, 3, 2],
        (7, [2, 3, 2]) => &[3, 2, 2],
        (7, [3, 2, 2]) => &[2, 2, 3],
        (7, _) => &[2, 3, 2],
        _ => return None,
    };

    let mut out = String::with_capacity(clean.len() + next_lens.len());
    let mut pos = 0usize;
    for (idx, &seg_len) in next_lens.iter().enumerate() {
        if idx > 0 {
            out.push('\'');
        }
        out.push_str(&clean[pos..pos + seg_len]);
        pos += seg_len;
    }
    Some(out)
}

fn rotate_quanpin_segmentation(
    raw_input: &str,
    focused: Option<&SpCandidate>,
) -> Option<String> {
    if raw_input.contains('`') {
        return None;
    }
    let clean: String = raw_input.chars().filter(|&c| c != '\'').collect();
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let forms = crate::pinyin::syllables::syllabifications(&clean, 8);
    if forms.len() < 2 {
        return None;
    }
    let mut options: Vec<Vec<String>> = Vec::with_capacity(forms.len());
    for form in forms {
        let mut pos = 0usize;
        let mut slices = Vec::with_capacity(form.len());
        let mut valid = true;
        for syl in form {
            let next = pos + syl.len();
            if next > clean.len() {
                valid = false;
                break;
            }
            slices.push(clean[pos..next].to_owned());
            pos = next;
        }
        if valid && pos == clean.len() && !options.contains(&slices) {
            options.push(slices);
        }
    }
    if options.len() < 2 {
        return None;
    }

    let current: Vec<String> = if raw_input.contains('\'') {
        raw_input
            .split('\'')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    } else if let Some(cand) = focused {
        if cand.consumed_bytes == raw_input.len() && !cand.py_split.is_empty() {
            cand.py_split
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        } else {
            options[0].clone()
        }
    } else {
        options[0].clone()
    };

    let canon_eq = |a: &[String], b: &[String]| -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(x, y)| crate::pinyin::syllables::canonical(x) == crate::pinyin::syllables::canonical(y))
    };
    let next_idx = options
        .iter()
        .position(|opt| canon_eq(opt, &current))
        .map_or(0, |idx| (idx + 1) % options.len());
    let chosen = &options[next_idx];
    if chosen.len() == 1 {
        Some(chosen[0].clone())
    } else {
        Some(chosen.join("'"))
    }
}

/// Apply Moran's optional `Shift+B/L/Y/V/Q` shorthand transform to `text`.
#[must_use]
pub fn apply_shorthand(key: u8, text: &str, traditional: bool) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    match key {
        b'B' => Some(format!("{text}不{text}")),
        b'L' => Some(format!("{text}了{text}")),
        b'Y' => Some(format!("{text}一{text}")),
        b'V' => {
            let zhe = if traditional { "著" } else { "着" };
            Some(format!("{text}{zhe}{text}{zhe}"))
        }
        b'Q' => {
            let lai = if traditional { "來" } else { "来" };
            Some(format!("{text}{lai}{text}去"))
        }
        _ => None,
    }
}

/// Pick the smart `;` secondary selection index on the rendered page.
///
/// Mirrors `moran_processor.lua`:
/// - If the rendered page has only 1 candidate, picks `0`.
/// - On pages > 0, picks `1` (2nd candidate).
/// - On page 0, scans `1..page_len` for the first non-Emoji candidate whose
///   text starts with CJK or ASCII alphanumeric; falls back to `1`.
#[must_use]
pub fn pick_smart_semicolon(
    sp_window: &[SpCandidate],
    page: usize,
    page_size: usize,
    page_len: usize,
) -> Option<usize> {
    if page_len == 0 {
        return None;
    }
    if page_len == 1 {
        return Some(0);
    }
    if page > 0 {
        return Some(1);
    }
    let base = page * page_size;
    for i in 1..page_len {
        if let Some(cand) = sp_window.get(base + i) {
            if cand.source == CandSource::Emoji {
                continue;
            }
            if let Some(first) = cand.text.chars().next() {
                if first.is_ascii_alphanumeric() || crate::spacing::is_cjk(first) {
                    return Some(i);
                }
            }
        }
    }
    Some(1)
}

/// Whether a Quanpin candidate's `py_split` is a faithful formatting of the
/// typed `raw` keys (never expanding abbreviations/prefixes such as `"m"` ->
/// `"mei"`, `"ga"` -> `"gao"`, `"gaod"` -> `"gao du"`, or `"kf"` -> `"kai fa"`).
fn quanpin_split_matches_input(split: &str, raw: &str) -> bool {
    if raw.ends_with('`') != split.ends_with('`') {
        return false;
    }
    let split_it = split
        .chars()
        .filter(|&c| !matches!(c, ' ' | '[' | ']' | '`'))
        .map(|c| if c == '°' { 'o' } else { c });
    let raw_it = raw.chars().filter(|&c| !matches!(c, '\'' | '`'));
    split_it.eq(raw_it)
}

#[cfg(test)]
mod tests {
    use super::quanpin_split_matches_input;

    #[test]
    fn quanpin_split_matches_input_rejects_expansions_and_accepts_formatted_splits() {
        let cases = [
            ("mei", "m", false),
            ("ge", "g", false),
            ("gao", "ga", false),
            ("gao du", "gaod", false),
            ("kai fa", "kf", false),
            ("ni hao", "nih", false),
            ("lve", "lue", false),
            ("m", "m`", false),
            ("ni hao", "nihao", true),
            ("xi an", "xi'an", true),
            ("ni[re] hao[nz] ma", "ni`rehao`nzma", true),
            ("hao[nz]°", "hao`nzo", true),
            ("hao[nz]/", "hao`nz/", true),
            ("lian jie`", "lianjie`", true),
            ("gao de ai de pang de shou d", "gaodeaidepangdeshoud", true),
        ];
        for (split, raw, expected) in cases {
            assert_eq!(
                quanpin_split_matches_input(split, raw),
                expected,
                "split={split:?}, raw={raw:?}"
            );
        }
    }
}
