//! Internal rich candidate representation for the Moran Shuangpin engine.
//!
//! `Session` holds `Vec<SpCandidate>` for Shuangpin sessions so it can carry
//! per-candidate consumption spans, aux-stripping counts, syllable token
//! boundaries (for `Tab` jump and `Ctrl+L`/`Ctrl+O`), genuine Simplified text
//! (for learning and pinning even under Traditional output), and source tags
//! (for smart `;` emoji skipping) — while converting cleanly to the public
//! [`Candidate`] wire type sent across FFI to shells.

use crate::types::Candidate;

/// Origin of a Shuangpin candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandSource {
    /// Pinned via `Ctrl+T` or `codeA//codeB`.
    Pinned,
    /// Fixed quick-code table (`fixed.hdict`, `⚡️`).
    Fixed,
    /// Lexicon word or single-char match.
    Smart,
    /// Whole-sentence beam decoding.
    Sentence,
    /// Hybrid word-level aux filter (`enable_word_filter`).
    WordFilter,
    /// Aux-filter (`moran_aux`) matched candidate.
    AuxMatched,
    /// Special translator (date/time, number, unicode, symbols, quick symbols).
    Special,
    /// English dictionary / user word match.
    English,
    /// English `/add` or empty-code new word creation candidate.
    EnglishNewWord,
    /// Reverse lookup (wildcard, two-part, stroke).
    Reverse,
    /// Injected Emoji suggestion (skipped by smart `;` on page 1).
    Emoji,
}

/// Rich candidate inside the Shuangpin engine.
#[derive(Debug, Clone)]
pub struct SpCandidate {
    /// Displayed text (may be converted to Traditional under `Ctrl+S`).
    pub text: String,
    /// Genuine Simplified text (used for learning, pinning, and hints).
    pub genuine: String,
    /// Annotation displayed beside the candidate.
    pub comment: String,
    /// Segmented display in Shuangpin form (e.g. `"ni hk"`, `"jwlk°"`).
    pub sp_split: String,
    /// Segmented display in full-pinyin form (e.g. `"ni hao"`).
    pub py_split: String,
    /// Bytes consumed from the start of the active unconfirmed buffer on select.
    pub consumed_bytes: usize,
    /// Aux-filter mode: trailing aux bytes to strip from the end of the buffer.
    pub strip_tail_aux: usize,
    /// Origin tag.
    pub source: CandSource,
    /// Byte lengths of each syllable/character token (in raw input order).
    pub token_lens: Vec<usize>,
    /// Quality score (higher is better; used for adaptive merging).
    pub quality: f64,
    /// Whether the last consumed token carried an auxiliary letter (for `Ctrl+L/O` steal).
    pub last_token_had_aux: bool,
    /// Whether this entry represents a quick-code hit carrying `⚡️`.
    pub is_quick_code: bool,
    /// Whether this candidate ends in a synthetically completed trailing
    /// initial/prefix syllable rather than a complete syllable or lexicon hit.
    pub has_incomplete_tail: bool,
}

impl SpCandidate {
    /// Convert to the public wire [`Candidate`] for [`crate::types::EngineResponse`].
    #[must_use]
    pub fn to_wire(&self, preedit_pinyin: bool) -> Candidate {
        let code = if preedit_pinyin && !self.py_split.is_empty() {
            self.py_split.clone()
        } else {
            self.sp_split.clone()
        };
        Candidate {
            text: self.text.clone(),
            comment: self.comment.clone(),
            code,
            spans: Vec::new(),
        }
    }

    /// Build a simple full-buffer candidate (used by special translators / reverse lookup).
    #[must_use]
    pub fn simple(
        text: impl Into<String>,
        comment: impl Into<String>,
        code: impl Into<String>,
        consumed_bytes: usize,
        source: CandSource,
    ) -> Self {
        let text = text.into();
        let code = code.into();
        Self {
            genuine: text.clone(),
            text,
            comment: comment.into(),
            sp_split: code.clone(),
            py_split: code,
            consumed_bytes,
            strip_tail_aux: 0,
            source,
            token_lens: Vec::new(),
            quality: 0.0,
            last_token_had_aux: false,
            is_quick_code: false,
            has_incomplete_tail: false,
        }
    }
}
