//! Switchless (免切换输入) settings, Shadow Buffer state machine, smart routing,
//! BYOK protocol orchestration, privacy masking, and one-tap Revert.
//!
//! Architectural boundary (AGENTS.md §1):
//! - All typing/draft state, live mixed-segment preview evaluation, routing,
//!   privacy masking/unmasking, prompt/protocol construction, and revert
//!   snapshots live synchronously inside `crates/hime-core`.
//! - Platform shells (macOS Swift / Android Kotlin) never keep typing state;
//!   they only mirror keystrokes through `Session`, perform the async HTTP
//!   request described by `ByokHttpRequest`, and apply in-place text
//!   replacements returned by Rust.

pub mod mask;
pub mod panel;
pub mod preview;
pub mod protocol;

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths;

pub use mask::{find_protected_spans, mask_text, unmask_text, MaskEntry, MaskedText, ProtectedKind, ProtectedSpan};
pub use panel::{
    add_memory_entry, build_inspect_candidates, build_inspect_syllables,
    build_sentence_inspect_slots, build_shuangpin_inspect_slots, build_syllable_tone_buckets,
    build_xingma_inspect_slots, char_picker_empty_hint, char_picker_title, detect_pinyin_tone,
    find_translate_target, format_syllable_with_tone, load_memory_entries, load_memory_from_path,
    primary_pinyin_for_char, remove_memory_entry, save_memory_to_path, CategoryPalette,
    SwitchlessInspectResult, SwitchlessSyllableSlot, SwitchlessToneBucket, TranslateTargetSpec,
    EMOJI_CATEGORIES, PUNCTUATION_CATEGORIES, TRANSLATE_TARGETS,
};
pub use preview::{
    evaluate_preview, scheme_label, EvaluatedDraft, PreviewSegment, RouteDecision, SegmentKind,
    SwitchlessPreview, TokenDecodeResult,
};
pub use protocol::{
    build_convert_request, build_explain_request, build_polish_request, build_translate_request,
    extract_and_clean_response, extract_explain_response, extract_polish_options,
    extract_reply_options, find_language, is_short_v3_transliteration_model, normalize_base_url,
    resolve_chat_completions_url, resolve_models_url, ByokHttpRequest, ByokPreset,
    ConvertRequestInput, ExplainRequestInput, LanguageSpec, PolishRequestInput,
    TranslateRequestInput, BYOK_PRESETS, POLISH_ALT_DELIMITER, POLISH_SLOT_LABELS, QUICK_EMOJIS,
    QUICK_PUNCTUATION, SUPPORTED_LANGUAGES,
};

/// Maximum UTF-8 bytes retained in a session's Switchless Shadow Buffer.
pub const MAX_SHADOW_BUFFER_BYTES: usize = 512;

/// Primary macOS / desktop trigger key for Switchless in-place conversion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKey {
    /// Caps Lock (UnimeType default; requires disabling macOS "Use Caps Lock to switch ABC").
    #[default]
    CapsLock,
    /// Option + Return (zero conflict with macOS system settings).
    OptionReturn,
    /// Right Option key tap.
    RightOption,
    /// Control + Space.
    CtrlSpace,
}

/// Dedicated hotkey that always forces BYOK multilingual conversion (skipping
/// local 0 ms auto-routing and double-tap debounce).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForceAiKey {
    /// Option + Return (default when Caps Lock is the primary trigger).
    #[default]
    OptionReturn,
    /// Shift + Caps Lock.
    ShiftCapsLock,
    /// Control + Return.
    CtrlReturn,
}

/// How single-tap Convert decides between Hime's local decoder and BYOK.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    /// Pure high-confidence 形码/双拼/全拼 resolves locally in 0 ms; mixed
    /// English, foreign languages, or unmatched/typo spans route to BYOK.
    #[default]
    SmartAuto,
    /// Always send Convert requests to BYOK (local decoder still provides
    /// instant live preview and context hints for 形码/双拼).
    AlwaysByok,
    /// Never make network requests; always resolve locally in 0 ms.
    LocalOnly,
}

/// Remote / local LLM wire protocol for BYOK conversion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ByokProtocol {
    /// Standard OpenAI-compatible `/v1/chat/completions` with structured
    /// multilingual system prompt (works with OpenAI, DeepSeek, Gemini,
    /// OpenRouter, Ollama, LM Studio, mlx-serve, etc.).
    #[default]
    #[serde(rename = "openai_chat")]
    OpenAiChat,
    /// Zero-system-prompt `unimetype-convert-short-v3` protocol optimized for
    /// open-weight `UnimeType/Transliteration` local models (0.8B / 2B / 4B / 9B).
    #[serde(rename = "unimetype_short_v3")]
    UnimeTypeShortV3,
}

/// Action kind tracked by a pending BYOK request or apply outcome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchlessActionKind {
    #[default]
    Convert,
    Polish,
    Translate,
    Explain,
    Reply,
}

/// One styled rewrite returned by the 4-slot Polish prompt (`校对` / `精简` / `专业` / `委婉`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolishOption {
    pub slot: u8,
    pub label: String,
    pub text: String,
}

/// Cached 4-slot Polish options awaiting the user's `1..4` pick (Fat Core).
#[derive(Debug, Clone)]
pub struct PendingPolishSelection {
    pub original_raw: String,
    pub original_utf16_len: usize,
    pub from_selection: bool,
    pub options: Vec<PolishOption>,
}

/// Persisted Switchless & BYOK configuration (`<config_dir>/switchless/settings.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitchlessSettings {
    /// Master switch: when `true`, Hime passes ASCII straight through to the
    /// host while rendering a non-intrusive live decoded preview strip.
    pub enabled: bool,
    /// Show the floating live preview strip while typing ASCII drafts.
    pub show_live_preview: bool,
    /// Primary single-tap Convert trigger key (macOS / hardware keyboard).
    pub trigger_key: TriggerKey,
    /// Secondary key that always forces BYOK conversion immediately.
    pub force_ai_key: ForceAiKey,
    /// Double-tapping the trigger key opens the Convert / Polish / Revert bar.
    pub double_tap_menu: bool,
    /// Double-tap detection window in milliseconds (`120..=500`, default `220`).
    pub double_tap_window_ms: u32,
    /// Smart Local-vs-BYOK routing strategy.
    pub routing_mode: RoutingMode,
    /// Wire protocol for BYOK requests (`openai_chat` or `unime_type_short_v3`).
    pub protocol: ByokProtocol,
    /// OpenAI-compatible API base URL (cloud or local Ollama/LM Studio/mlx-serve).
    pub endpoint: String,
    /// User-supplied API key (stored owner-only `0600`; optional for local servers).
    pub api_key: String,
    /// Model identifier (e.g. `gpt-4o-mini`, `deepseek-chat`, `qwen2.5:3b`).
    pub model: String,
    /// HTTP timeout in seconds (`3..=60`, default `15`).
    pub timeout_seconds: u32,
    /// Active target conversion languages (1..=3 IDs from `SUPPORTED_LANGUAGES`).
    pub target_languages: Vec<String>,
    /// Preceding context window passed to BYOK (`0..=300` chars, default `100`).
    pub context_chars: usize,
    /// Mask secrets, API keys, payment cards, and emails locally before sending.
    pub privacy_masking: bool,
    /// Convert Chinese sentence punctuation outside protected/English spans.
    pub smart_punctuation: bool,
    /// Apply CJK-ASCII automatic half-width spacing to converted output.
    pub auto_space: bool,
    /// Optional custom tone/style hint for the Polish action.
    pub polish_prompt: String,
}

impl Default for SwitchlessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            show_live_preview: true,
            trigger_key: TriggerKey::CapsLock,
            force_ai_key: ForceAiKey::OptionReturn,
            double_tap_menu: true,
            double_tap_window_ms: 220,
            routing_mode: RoutingMode::SmartAuto,
            protocol: ByokProtocol::OpenAiChat,
            endpoint: String::new(),
            api_key: String::new(),
            model: String::new(),
            timeout_seconds: 15,
            target_languages: vec!["zh-Hans".to_owned(), "ja".to_owned()],
            context_chars: 100,
            privacy_masking: true,
            smart_punctuation: true,
            auto_space: true,
            polish_prompt: String::new(),
        }
    }
}

impl SwitchlessSettings {
    /// Clamp numeric fields and deduplicate/cap `target_languages` (`1..=3`).
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        self.double_tap_window_ms = self.double_tap_window_ms.clamp(120, 500);
        self.timeout_seconds = self.timeout_seconds.clamp(3, 60);
        self.context_chars = self.context_chars.min(300);
        self.endpoint = self.endpoint.trim().to_owned();
        self.api_key = self.api_key.trim().to_owned();
        self.model = self.model.trim().to_owned();
        self.polish_prompt = self.polish_prompt.trim().to_owned();

        let mut langs = Vec::with_capacity(3);
        for id in self.target_languages {
            if find_language(&id).is_some() && !langs.contains(&id) {
                langs.push(id);
                if langs.len() == 3 {
                    break;
                }
            }
        }
        if langs.is_empty() {
            langs.push("zh-Hans".to_owned());
        }
        self.target_languages = langs;
        self
    }

    /// Whether a BYOK endpoint and model are configured.
    #[must_use]
    pub fn has_byok_configured(&self) -> bool {
        !self.endpoint.trim().is_empty() && !self.model.trim().is_empty()
    }

    /// Load settings from `<config_dir>/switchless/settings.json`, falling back
    /// cleanly to defaults when absent or unreadable.
    #[must_use]
    pub fn load_default() -> Self {
        let Some(path) = paths::switchless_settings_path() else {
            return Self::default();
        };
        Self::load_from_path(&path)
    }

    /// Load settings from an explicit path.
    #[must_use]
    pub fn load_from_path(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw)
            .map(Self::sanitized)
            .unwrap_or_default()
    }

    /// Persist settings atomically with owner-only (`0600`) permissions on Unix.
    pub fn save_default(&self) -> io::Result<()> {
        paths::ensure_switchless_dir()?;
        let path = paths::switchless_settings_path().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "switchless settings path unavailable")
        })?;
        self.save_to_path(&path)
    }

    /// Persist settings atomically to an explicit path.
    pub fn save_to_path(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(&self.clone().sanitized())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// Snapshot of the most recent completed conversion, enabling one-action Revert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertRecord {
    pub original_raw: String,
    pub committed_text: String,
    pub committed_utf16_len: usize,
}

/// In-flight BYOK remote request owned by a `Session`.
#[derive(Debug, Clone)]
pub struct PendingByokTask {
    pub request_id: u64,
    pub action: SwitchlessActionKind,
    pub original_raw: String,
    pub original_utf16_len: usize,
    pub replacements: Vec<MaskEntry>,
    pub from_selection: bool,
    pub apply_auto_space: bool,
    pub leading_ws: String,
    pub trailing_ws: String,
}

/// Maximum recent phrasing samples kept in memory per session for Polish `<voice>`.
pub const MAX_VOICE_SAMPLES: usize = 5;

/// Per-session Switchless typing state held inside `crate::Session` (Fat Core).
#[derive(Debug, Default)]
pub struct SwitchlessSessionState {
    pub shadow_buffer: String,
    pub last_preview: Option<EvaluatedDraft>,
    pub revert: Option<RevertRecord>,
    pub pending_byok: Option<PendingByokTask>,
    pub pending_polish: Option<PendingPolishSelection>,
    pub recent_voice_samples: Vec<String>,
    next_request_id: u64,
}

impl SwitchlessSessionState {
    /// Append one printable ASCII character to the Shadow Buffer (enforcing a
    /// bounded cap so a huge paste/session never grows unbounded).
    pub fn push_ascii(&mut self, byte: u8) {
        if self.shadow_buffer.len() >= MAX_SHADOW_BUFFER_BYTES {
            // Trim at the oldest whitespace boundary (or front half) so recent
            // typing remains convertible.
            if let Some(ws) = self.shadow_buffer[self.shadow_buffer.len() / 2..].find(' ') {
                let cut = self.shadow_buffer.len() / 2 + ws + 1;
                self.shadow_buffer.drain(..cut);
            } else {
                self.shadow_buffer.clear();
            }
        }
        self.shadow_buffer.push(char::from(byte));
        // Starting a fresh draft invalidates any stale pending remote task or polish picker.
        self.pending_byok = None;
        self.pending_polish = None;
    }

    /// Pop the last character on Backspace; returns `true` if buffer changed.
    pub fn pop_char(&mut self) -> bool {
        self.pending_byok = None;
        self.pending_polish = None;
        self.shadow_buffer.pop().is_some()
    }

    /// Clear the active Shadow Buffer and cached preview (optionally keeping
    /// the Revert snapshot so the user can still undo a conversion).
    pub fn clear_draft(&mut self, keep_revert: bool) {
        self.shadow_buffer.clear();
        self.last_preview = None;
        self.pending_byok = None;
        self.pending_polish = None;
        if !keep_revert {
            self.revert = None;
        }
    }

    /// Record a short real user phrasing sample for the Polish `<voice>` block
    /// (in-memory session ring buffer only; never persisted to disk).
    pub fn record_voice_sample(&mut self, text: &str) {
        let trimmed = text.trim();
        let len = trimmed.chars().count();
        if !(2..=80).contains(&len) || trimmed.contains('\n') {
            return;
        }
        if self.recent_voice_samples.last().is_some_and(|s| s == trimmed) {
            return;
        }
        self.recent_voice_samples.retain(|s| s != trimmed);
        self.recent_voice_samples.push(trimmed.to_owned());
        if self.recent_voice_samples.len() > MAX_VOICE_SAMPLES {
            let drain = self.recent_voice_samples.len() - MAX_VOICE_SAMPLES;
            self.recent_voice_samples.drain(..drain);
        }
    }

    /// Record a completed replacement so `Revert` can restore `original_raw`.
    pub fn record_revert(&mut self, original_raw: String, committed_text: String) {
        let committed_utf16_len = committed_text.encode_utf16().count();
        self.revert = Some(RevertRecord {
            original_raw,
            committed_text,
            committed_utf16_len,
        });
    }

    /// Allocate a monotonically increasing per-session BYOK request id.
    pub fn alloc_request_id(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        self.next_request_id
    }
}

/// Outcome returned by `Session::switchless_prepare_convert` / `prepare_polish`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SwitchlessPrepareOutcome {
    /// Nothing convertible in the Shadow Buffer or selection.
    Noop { reason: String },
    /// Resolved immediately in 0 ms via Hime's local decoder.
    Local {
        replace_utf16_len: usize,
        expected_original: String,
        commit_text: String,
        #[serde(default)]
        from_selection: bool,
        can_revert: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        notice: Option<String>,
    },
    /// Needs asynchronous BYOK HTTP call executed by the platform shell.
    Byok {
        request_id: u64,
        action: SwitchlessActionKind,
        replace_utf16_len: usize,
        expected_original: String,
        from_selection: bool,
        http: ByokHttpRequest,
    },
}

/// Outcome returned by `Session::switchless_complete_remote`, `pick_candidate`,
/// or `pick_polish_option`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwitchlessApplyOutcome {
    #[serde(default)]
    pub action: SwitchlessActionKind,
    pub replace_utf16_len: usize,
    pub expected_original: String,
    pub commit_text: String,
    pub from_selection: bool,
    pub can_revert: bool,
    /// Non-empty when Polish returns multiple styled rewrites (`1..4`) for the
    /// user to choose from before replacing text in-place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polish_options: Vec<PolishOption>,
    /// Non-empty for `Explain` (display-only card; never replaces host text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explanation: Option<String>,
    /// Non-empty for `Reply` (3 clickable quick-reply cards for Tab 3 → `回复`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reply_options: Vec<String>,
}

/// Outcome returned by `Session::switchless_revert`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwitchlessRevertOutcome {
    pub replace_utf16_len: usize,
    pub expected_committed: String,
    pub restore_text: String,
    pub can_revert: bool,
}

/// Extract the trailing convertible clause (up to `max_chars`) from host text
/// immediately before the caret when the Shadow Buffer is empty (e.g. user
/// clicked back to the end of an existing sentence to polish or convert it).
#[must_use]
pub fn extract_trailing_clause(host_before: &str, max_chars: usize) -> String {
    let trimmed_end = host_before.trim_end_matches(['\r', '\n']);
    if trimmed_end.is_empty() {
        return String::new();
    }
    let last_line = trimmed_end.rsplit('\n').next().unwrap_or(trimmed_end);
    let chars: Vec<char> = last_line.chars().collect();
    if chars.len() <= max_chars {
        last_line.trim_start().to_owned()
    } else {
        chars[chars.len() - max_chars..].iter().collect::<String>().trim_start().to_owned()
    }
}

#[cfg(test)]
mod tests;

/// Split `s` into `(leading_whitespace, trimmed_core, trailing_whitespace)` so
/// selected-text conversions can decode/rewrite only `trimmed_core` while
/// preserving exact surrounding spaces/newlines inside the host selection range.
#[must_use]
pub fn split_boundary_whitespace(s: &str) -> (&str, &str, &str) {
    let trimmed_start = s.trim_start();
    let lead_len = s.len() - trimmed_start.len();
    let core = trimmed_start.trim_end();
    let trail_start = lead_len + core.len();
    (&s[..lead_len], core, &s[trail_start..])
}

/// Trim preceding context to at most `max_chars` characters on a clean boundary.
#[must_use]
pub fn clamp_context(text: &str, max_chars: usize) -> Option<String> {
    if max_chars == 0 {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        Some(trimmed.to_owned())
    } else {
        Some(chars[chars.len() - max_chars..].iter().collect())
    }
}
