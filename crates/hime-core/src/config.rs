//! Engine configuration (SPEC §2.3).
//!
//! [`Config`] carries the knobs the user can change from the preferences
//! window; a selected scheme supplies its defaults from `metadata.toml`
//! (see [`crate::scheme`]). It is a plain value: the FFI layer stores one
//! global copy, hands it to every [`Session`](crate::session::Session), and
//! each session consults it when it decides key meanings or cuts a candidate
//! page. Defaults equal the compiled-in constants, so behavior without a
//! preferences change is unchanged.

use serde::{Deserialize, Serialize};

use crate::{MAX_CANDIDATES, MAX_CODE_LEN};

/// Largest page size the key model can honor: selection keys are digits
/// `1`-`9`, so a bigger page would hold candidates no key can reach.
pub const PAGE_SIZE_MAX: usize = 9;

/// Largest encoding cap worth accepting as a scheme's `max_code`. A 形码 scheme
/// needs 4, and the shipped 全拼 scheme declares 32, the longest code one of its
/// table's rows carries. 全拼 and 双拼 ignore this key outright: one of their
/// encodings is a whole sentence, bounded by
/// [`crate::pinyin::MAX_QUERY_LEN`] (SPEC §2.3/§8.2).
pub const MAX_CODE_LEN_LIMIT: usize = 32;

/// How encodings are read, from the `type` key of a scheme's `metadata.toml`
/// (0 全拼 / 1 双拼 / 2 形码 / 3 形码整句). Crosses the FFI boundary as that
/// same number; unknown numbers clamp to the largest variant at parse time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub enum CodeType {
    /// 全拼: full pinyin syllables.
    Quanpin,
    /// 双拼: one key per initial and final.
    Shuangpin,
    /// 形码: shape (grapheme) codes; the retrieval source is a table.
    Xingma,
    /// 形码整句: shape codes covering whole sentences.
    XingmaSentence,
}

impl CodeType {
    /// The `metadata.toml` / `Config` number for this type.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Quanpin => 0,
            Self::Shuangpin => 1,
            Self::Xingma => 2,
            Self::XingmaSentence => 3,
        }
    }

    /// Number to type; values above the last known type clamp upward.
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Quanpin,
            1 => Self::Shuangpin,
            2 => Self::Xingma,
            _ => Self::XingmaSentence,
        }
    }
}

impl From<u8> for CodeType {
    fn from(code: u8) -> Self {
        Self::from_code(code)
    }
}

impl From<CodeType> for u8 {
    fn from(ty: CodeType) -> u8 {
        ty.code()
    }
}

/// Which Moran experience mode is active (`CodeType::Quanpin` / `CodeType::Shuangpin`).
///
/// - [`Self::Hybrid`]: Moran default mode — inline auxiliary codes anywhere in a
///   sentence (`YY`, `YYX`, `YYXX`, `YYXXo`, `YYXX/`), fixed quick codes (`⚡️`),
///   dynamic vs inflexible 4-key mode, and 4-key secondary injection. Fully
///   backward-compatible with pure Shuangpin typing.
/// - [`Self::AuxFilter`]: Moran `moran_aux` mode — type pure Shuangpin first,
///   then append 1–2 auxiliary code letters at the end to filter the leading
///   word/character (stripping the aux letters on selection).
/// - [`Self::Pure`]: Pure Shuangpin without auxiliary codes or quick-code table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShuangpinMode {
    #[default]
    Hybrid,
    AuxFilter,
    Pure,
}

/// Secondary-slot injection priority on 4-key inputs in dynamic (动词) mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InjectPrioritize {
    #[default]
    Any,
    Char,
    Word,
}

/// Which character(s) of the leading word an auxiliary code matches in
/// [`ShuangpinMode::AuxFilter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuxPosition {
    #[default]
    Any,
    First,
    Last,
}

/// Fuzzy pinyin expansion switches for Shuangpin syllable decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FuzzyPinyin {
    pub z_zh: bool,
    pub c_ch: bool,
    pub s_sh: bool,
    pub n_l: bool,
    pub h_f: bool,
    pub in_ing: bool,
    pub en_eng: bool,
    pub an_ang: bool,
}

impl FuzzyPinyin {
    /// Whether any fuzzy pair is enabled.
    #[must_use]
    pub const fn any(self) -> bool {
        self.z_zh
            || self.c_ch
            || self.s_sh
            || self.n_l
            || self.h_f
            || self.in_ing
            || self.en_eng
            || self.an_ang
    }
}

/// The settings exposed by the preferences window; a scheme's
/// `metadata.toml` supplies their defaults (see [`crate::scheme`]).
///
/// Deserialization is field-wise partial (missing fields keep their
/// defaults), which lets a shell update one knob without naming the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Candidates one page holds and the shell puts behind digit keys.
    pub page_size: usize,
    /// Maximum letters in one encoding.
    pub max_code_len: usize,
    /// How encodings are read; selects the candidate sources a future
    /// pipeline wires up (the engine retrieves from the table either way).
    pub code_type: CodeType,
    /// Commit automatically once [`Self::auto_commit_length`] letters are
    /// typed and the candidate list holds exactly one entry.
    pub auto_commit: bool,
    /// Code length [`Self::auto_commit`] needs; inert while auto-commit is
    /// off.
    pub auto_commit_length: usize,
    /// The N-th letter commits the candidate of the first N-1 letters and
    /// starts a fresh encoding with itself; `0` turns the rule off.
    pub commit_next_code: usize,
    /// Punctuation output, the `metadata.toml` `ascii_punct` key: `0` English
    /// (ASCII) punctuation, `1` Chinese punctuation. A number, never a bool.
    pub ascii_punct: u8,
    /// Learn the user's committed text into the per-user n-gram model and
    /// blend that model with the default one when re-ranking candidates (the
    /// `metadata.toml` `user_ngram` key). Scheme-defined, replaced on a scheme
    /// switch, read-only in the panel.
    pub user_ngram: bool,
    /// Release the first punctuation key after English letters or digits to
    /// the host as ASCII instead of mapping it to 中文标点 (the `12:30`
    /// case). Pressing that same key again right away corrects the released
    /// character to 中文标点 (SPEC §3.1). Schemes do not define it; it
    /// survives a scheme switch.
    pub english_punct_after_alnum: bool,
    /// While a candidate is on screen, `;` selects the 2nd candidate and
    /// `'` the 3rd, clamped to the last candidate of the rendered page; the
    /// 2nd/3rd-select rule. Schemes do not define it; it survives a scheme
    /// switch.
    pub semicolon_quote_select: bool,
    /// Show the encoding in the candidate window (the non-embedded preedit
    /// mode) instead of inline in the input field. Schemes do not define it;
    /// it survives a scheme switch.
    pub show_code_in_window: bool,
    /// Candidate window orientation: `false` lays candidates in one
    /// horizontal row, `true` stacks them in a vertical column. The key model
    /// follows it: horizontal candidates move focus with Left/Right, vertical
    /// ones with Up/Down. Schemes do not define it; it survives a scheme
    /// switch.
    pub vertical_candidates: bool,
    /// 双拼: the composition shows the full pinyin the keys decode to instead
    /// of the raw 双拼 letters (SPEC §8.5). Schemes do not define it; it
    /// survives a scheme switch.
    pub shuangpin_preedit_pinyin: bool,
    /// Smart typography: automatically insert a half-width space between CJK
    /// characters and ASCII letters/digits (`明天 12 点`, `使用 Rust 重写`).
    /// Enabled by default; schemes do not define it and it survives a scheme
    /// switch.
    pub auto_space: bool,

    // --- Shuangpin (Moran-inspired) preferences; all survive scheme switches ---

    /// Shuangpin sub-mode: `hybrid` (Moran default), `aux_filter` (辅筛), or `pure`.
    pub shuangpin_mode: ShuangpinMode,
    /// Enable layout flykeys (e.g. ZRM `qx→qo`, `xq→xo`, `wz→wk`).
    pub shuangpin_flykeys: bool,
    /// Fuzzy pinyin pairs for Shuangpin decoding.
    pub shuangpin_fuzzy: FuzzyPinyin,
    /// Hybrid 4-key mode: `false` = dynamic (动词, default), `true` = fixed 2-char words (固词, `Ctrl+Shift+G`).
    pub shuangpin_inflexible: bool,
    /// Inject fixed 3+-char words into the secondary slot on 4-key input (default `true`).
    pub shuangpin_inject_fixed_words: bool,
    /// Inject fixed single chars into the secondary slot on 4-key input (default `false`).
    pub shuangpin_inject_fixed_chars: bool,
    /// Priority between injected chars and words in dynamic 4-key mode (`any` / `char` / `word`).
    pub shuangpin_inject_prioritize: InjectPrioritize,
    /// Single-character 出简让全 (defer full-code chars that have a shorter quick code).
    pub shuangpin_ijrq: bool,
    /// Word-level 出简让全 / 首选下沉 when adding an auxiliary letter leaves top word unchanged.
    pub shuangpin_ijrq_word: bool,
    /// Hybrid word-level aux filter on 5-key / 7-key inputs (`lmjxz` → 连接).
    pub shuangpin_word_filter: bool,
    /// Aux-filter mode matching target (`any` / `first` / `last`).
    pub shuangpin_aux_position: AuxPosition,
    /// Aux-filter mode: sink previously-top candidate on aux input (`▾`).
    pub shuangpin_aux_priority: bool,
    /// Aux-filter mode: prefer sentence candidate on odd long inputs to avoid length jitter.
    pub shuangpin_sentence_priority: bool,
    /// Aux-filter mode: prioritize single char over 2-char words on 4-key input.
    pub shuangpin_char_priority: bool,
    /// Display auxiliary codes in candidate comments.
    pub shuangpin_aux_hint: bool,
    /// Display shorter quick-code hints (`⚡xxx`) in candidate comments.
    pub shuangpin_quick_code_hint: bool,
    /// Enable idle `;` quick symbols (`;a`–`;z`, `;;`, `;d` repeat last commit); off by default.
    pub shuangpin_quick_symbols: bool,
    /// Enable English mixed input and `/add` word creation.
    pub shuangpin_english: bool,
    /// Enable Emoji suggestions (`Ctrl+Q` live toggle).
    pub shuangpin_emoji: bool,
    /// Convert Simplified Chinese output to Traditional (`Ctrl+S` live toggle).
    pub shuangpin_traditional: bool,
    /// Show extended CJK charset instead of common charset (`Ctrl+X` live toggle).
    pub shuangpin_extended_charset: bool,
    /// Show radical decomposition in candidate comments (`Ctrl+I` live toggle).
    pub shuangpin_chaifen: bool,
    /// Show tone-marked pinyin readings in candidate comments (`Ctrl+.` live toggle).
    pub shuangpin_pinyin_hint: bool,
    /// Show Unicode codepoint in candidate comments (`Ctrl+U` live toggle).
    pub shuangpin_unicode_hint: bool,
    /// Enable repetitive shorthands (`Shift+B/L/Y/V/Q` while composing).
    pub shuangpin_shorthands: bool,
    /// Enable `Ctrl+T` candidate pinning and `codeA//codeB` panacea word creation.
    pub shuangpin_pin_enable: bool,
    /// Smart `;` secondary selection in Shuangpin (skips emoji, commits single candidate).
    pub shuangpin_smart_semicolon: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            page_size: MAX_CANDIDATES,
            max_code_len: MAX_CODE_LEN,
            code_type: CodeType::Xingma,
            auto_commit: false,
            auto_commit_length: MAX_CODE_LEN,
            commit_next_code: 0,
            ascii_punct: 0,
            user_ngram: false,
            english_punct_after_alnum: false,
            semicolon_quote_select: false,
            show_code_in_window: false,
            vertical_candidates: false,
            shuangpin_preedit_pinyin: false,
            auto_space: true,
            shuangpin_mode: ShuangpinMode::Hybrid,
            shuangpin_flykeys: true,
            shuangpin_fuzzy: FuzzyPinyin::default(),
            shuangpin_inflexible: false,
            shuangpin_inject_fixed_words: true,
            shuangpin_inject_fixed_chars: false,
            shuangpin_inject_prioritize: InjectPrioritize::Any,
            shuangpin_ijrq: true,
            shuangpin_ijrq_word: false,
            shuangpin_word_filter: false,
            shuangpin_aux_position: AuxPosition::Any,
            shuangpin_aux_priority: true,
            shuangpin_sentence_priority: true,
            shuangpin_char_priority: false,
            shuangpin_aux_hint: false,
            shuangpin_quick_code_hint: false,
            shuangpin_quick_symbols: false,
            shuangpin_english: true,
            shuangpin_emoji: false,
            shuangpin_traditional: false,
            shuangpin_extended_charset: false,
            shuangpin_chaifen: false,
            shuangpin_pinyin_hint: false,
            shuangpin_unicode_hint: false,
            shuangpin_shorthands: false,
            shuangpin_pin_enable: true,
            shuangpin_smart_semicolon: true,
        }
    }
}

impl Config {
    /// Clamp into the range the key model can honor. Out-of-range requests
    /// are clamped rather than rejected, so a bad stored value degrades
    /// instead of breaking typing.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.page_size = self.page_size.clamp(1, PAGE_SIZE_MAX);
        self.max_code_len = self.max_code_len.clamp(1, MAX_CODE_LEN_LIMIT);
        self.auto_commit_length = self.auto_commit_length.clamp(1, MAX_CODE_LEN_LIMIT);
        // The rule needs a first code to keep, so 1 is meaningless and 0
        // means "off"; both end up off.
        self.commit_next_code = if self.commit_next_code < 2 {
            0
        } else {
            self.commit_next_code.min(MAX_CODE_LEN_LIMIT)
        };
        // The punctuation flag is binary: other numbers clamp to the top.
        self.ascii_punct = self.ascii_punct.min(1);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_compiled_in_constants() {
        let config = Config::default();
        assert_eq!(config.page_size, MAX_CANDIDATES);
        assert_eq!(config.max_code_len, MAX_CODE_LEN);
        assert_eq!(
            config.code_type,
            CodeType::Xingma,
            "the engine retrieves a 形码 table"
        );
        assert!(!config.auto_commit);
        assert_eq!(config.auto_commit_length, MAX_CODE_LEN);
        assert_eq!(
            config.commit_next_code, 0,
            "overflow commit is off by default"
        );
        assert_eq!(config.ascii_punct, 0, "English punctuation is the default");
        assert!(
            !config.user_ngram,
            "the user model is opt-in through a scheme"
        );
        assert!(!config.english_punct_after_alnum, "the rule is opt-in");
        assert!(
            !config.semicolon_quote_select,
            "; and ' stay punctuation by default"
        );
        assert!(
            !config.show_code_in_window,
            "the encoding is inline by default"
        );
        assert!(
            !config.vertical_candidates,
            "candidates are horizontal by default"
        );
        assert!(
            !config.shuangpin_preedit_pinyin,
            "双拼 shows the raw typed keys by default"
        );
        assert!(
            config.auto_space,
            "smart CJK/ASCII spacing is on by default"
        );
    }

    /// The punctuation switches, preedit placement and candidate layout cross
    /// JSON as plain bools; a JSON that names none of them keeps them off
    /// (except `auto_space`, which defaults to `true`).
    #[test]
    fn preference_switches_cross_json_as_bools() {
        let config: Config = serde_json::from_str(
            r#"{"english_punct_after_alnum":true,"semicolon_quote_select":true,"show_code_in_window":true,"vertical_candidates":true,"shuangpin_preedit_pinyin":true,"auto_space":false}"#,
        )
        .unwrap();
        assert!(config.english_punct_after_alnum);
        assert!(config.semicolon_quote_select);
        assert!(config.show_code_in_window);
        assert!(config.vertical_candidates);
        assert!(config.shuangpin_preedit_pinyin);
        assert!(!config.auto_space);

        let json = serde_json::to_string(&config).unwrap();
        assert!(
            json.contains(r#""english_punct_after_alnum":true"#),
            "{json}"
        );
        assert!(json.contains(r#""semicolon_quote_select":true"#), "{json}");
        assert!(json.contains(r#""show_code_in_window":true"#), "{json}");
        assert!(json.contains(r#""vertical_candidates":true"#), "{json}");
        assert!(
            json.contains(r#""shuangpin_preedit_pinyin":true"#),
            "{json}"
        );
        assert!(json.contains(r#""auto_space":false"#), "{json}");

        let off: Config = serde_json::from_str("{}").unwrap();
        assert!(!off.english_punct_after_alnum);
        assert!(!off.semicolon_quote_select);
        assert!(!off.show_code_in_window);
        assert!(!off.vertical_candidates);
        assert!(!off.shuangpin_preedit_pinyin);
        assert!(off.auto_space, "omitted auto_space keeps its true default");
    }

    #[test]
    fn sanitize_clamps_both_ends_into_range() {
        let low = Config {
            page_size: 0,
            max_code_len: 0,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(low.page_size, 1);
        assert_eq!(low.max_code_len, 1);

        let high = Config {
            page_size: 42,
            max_code_len: 999,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(high.page_size, PAGE_SIZE_MAX);
        assert_eq!(high.max_code_len, MAX_CODE_LEN_LIMIT);

        let ok = Config {
            page_size: 9,
            max_code_len: 16,
            ..Config::default()
        };
        assert_eq!(ok.sanitized(), ok);
    }

    #[test]
    fn sanitize_normalizes_the_scheme_behavior_keys() {
        let config = Config {
            auto_commit_length: 0,
            commit_next_code: 1,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(config.auto_commit_length, 1);
        assert_eq!(
            config.commit_next_code, 0,
            "1 is not a usable overflow position"
        );

        let config = Config {
            auto_commit_length: 99,
            commit_next_code: 99,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(config.auto_commit_length, MAX_CODE_LEN_LIMIT);
        assert_eq!(config.commit_next_code, MAX_CODE_LEN_LIMIT);

        let config = Config {
            commit_next_code: 5,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(config.commit_next_code, 5, "the 5th code stays usable");
    }

    /// `ascii_punct` crosses JSON as the metadata.toml number (0 英文标点 /
    /// 1 中文标点), never as a bool; other numbers clamp to the top.
    #[test]
    fn ascii_punct_crosses_json_as_its_number() {
        let config: Config = serde_json::from_str(r#"{"ascii_punct":1}"#).unwrap();
        assert_eq!(config.ascii_punct, 1);
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""ascii_punct":1"#), "{json}");

        let clamped = Config {
            ascii_punct: 7,
            ..Config::default()
        }
        .sanitized();
        assert_eq!(clamped.ascii_punct, 1, "unknown numbers clamp to 中文标点");
    }

    /// The scheme-defined user-model switch crosses JSON as a plain bool and
    /// survives nothing: a scheme switch reloads it like the other metadata
    /// keys.
    #[test]
    fn user_ngram_crosses_json_as_a_bool() {
        let config: Config = serde_json::from_str(r#"{"user_ngram":true}"#).unwrap();
        assert!(config.user_ngram);
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""user_ngram":true"#), "{json}");

        assert!(!serde_json::from_str::<Config>("{}").unwrap().user_ngram);
    }

    #[test]
    fn json_may_set_either_field_and_ignores_unknown_ones() {
        let config: Config = serde_json::from_str(r#"{"page_size":3,"ignored":1}"#).unwrap();
        assert_eq!(config.page_size, 3);
        assert_eq!(
            config.max_code_len, MAX_CODE_LEN,
            "missing field keeps its default"
        );
    }

    /// The scheme metadata and the preferences panel exchange the code type
    /// as the metadata.toml number (0 全拼 / 1 双拼 / 2 形码 / 3 形码整句).
    #[test]
    fn code_type_crosses_json_as_its_number() {
        let config: Config =
            serde_json::from_str(r#"{"code_type":0,"auto_commit":true,"commit_next_code":5}"#)
                .unwrap();
        assert_eq!(config.code_type, CodeType::Quanpin);
        assert!(config.auto_commit);
        assert_eq!(config.commit_next_code, 5);

        let json = serde_json::to_string(&Config::default()).unwrap();
        assert!(json.contains(r#""code_type":2"#), "{json}");

        let clamped: Config = serde_json::from_str(r#"{"code_type":9}"#).unwrap();
        assert_eq!(
            clamped.code_type,
            CodeType::XingmaSentence,
            "unknown numbers clamp up"
        );

        for (number, ty) in [
            (0u8, CodeType::Quanpin),
            (1, CodeType::Shuangpin),
            (2, CodeType::Xingma),
            (3, CodeType::XingmaSentence),
        ] {
            assert_eq!(CodeType::from_code(number), ty);
        }
    }

    #[test]
    fn shuangpin_config_defaults_and_json_roundtrip() {
        let def = Config::default();
        assert_eq!(def.shuangpin_mode, ShuangpinMode::Hybrid);
        assert!(def.shuangpin_flykeys);
        assert!(!def.shuangpin_fuzzy.any());
        assert!(!def.shuangpin_inflexible);
        assert!(def.shuangpin_inject_fixed_words);
        assert!(!def.shuangpin_inject_fixed_chars);
        assert_eq!(def.shuangpin_inject_prioritize, InjectPrioritize::Any);
        assert!(def.shuangpin_ijrq);
        assert!(!def.shuangpin_ijrq_word);
        assert!(!def.shuangpin_word_filter);
        assert_eq!(def.shuangpin_aux_position, AuxPosition::Any);
        assert!(def.shuangpin_aux_priority);
        assert!(def.shuangpin_sentence_priority);
        assert!(!def.shuangpin_char_priority);
        assert!(!def.shuangpin_quick_symbols);
        assert!(def.shuangpin_english);
        assert!(def.shuangpin_pin_enable);
        assert!(def.shuangpin_smart_semicolon);

        let parsed: Config = serde_json::from_str(
            r#"{
                "shuangpin_mode":"aux_filter",
                "shuangpin_flykeys":false,
                "shuangpin_fuzzy":{"z_zh":true,"in_ing":true},
                "shuangpin_inflexible":true,
                "shuangpin_inject_prioritize":"char",
                "shuangpin_aux_position":"first",
                "shuangpin_quick_symbols":true,
                "shuangpin_emoji":true
            }"#,
        )
        .unwrap();
        assert_eq!(parsed.shuangpin_mode, ShuangpinMode::AuxFilter);
        assert!(!parsed.shuangpin_flykeys);
        assert!(parsed.shuangpin_fuzzy.z_zh && parsed.shuangpin_fuzzy.in_ing);
        assert!(!parsed.shuangpin_fuzzy.n_l);
        assert!(parsed.shuangpin_inflexible);
        assert_eq!(parsed.shuangpin_inject_prioritize, InjectPrioritize::Char);
        assert_eq!(parsed.shuangpin_aux_position, AuxPosition::First);
        assert!(parsed.shuangpin_quick_symbols);
        assert!(parsed.shuangpin_emoji);
        assert!(parsed.shuangpin_inject_fixed_words, "omitted fields keep defaults");
    }
}
