//! Persisted voice-input settings, hotkey definitions, output processing rules,
//! and atomic owner-only file persistence under `<config_dir>/voice/settings.json`.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// How the primary voice shortcut controls capture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutMode {
    /// Hold the shortcut while speaking; release to transcribe and insert.
    #[default]
    Hold,
    /// Press once to start recording, press again to finish.
    Toggle,
}

/// Which physical side of a modifier key a shortcut matches.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierSide {
    Left,
    Right,
    #[default]
    Either,
    /// Both left and right keys held simultaneously (e.g. both Option keys).
    Both,
}

/// Modifier keys attached to a shortcut binding.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyModifiers {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<ModifierSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<ModifierSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shift: Option<ModifierSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<ModifierSide>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub function: bool,
}

impl HotkeyModifiers {
    pub const fn option_either() -> Self {
        Self {
            control: None,
            option: Some(ModifierSide::Either),
            shift: None,
            command: None,
            function: false,
        }
    }

    pub const fn option_shift() -> Self {
        Self {
            control: None,
            option: Some(ModifierSide::Either),
            shift: Some(ModifierSide::Either),
            command: None,
            function: false,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.control.is_none()
            && self.option.is_none()
            && self.shift.is_none()
            && self.command.is_none()
            && !self.function
    }
}

/// A persisted global keyboard shortcut. Either modifier-only (`key_code == None`,
/// e.g. Right Option or Fn) or a regular key with optional modifiers (e.g. `⌥⇧V`
/// or `Escape`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyBinding {
    /// macOS virtual key code (e.g. `9` for `V`, `53` for `Escape`), or `None`
    /// for a modifier-only trigger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_code: Option<u16>,
    /// Human-readable key label (e.g. `"V"`, `"Esc"`, `"F5"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_label: Option<String>,
    pub modifiers: HotkeyModifiers,
}

impl Default for HotkeyBinding {
    fn default() -> Self {
        Self::dictation_default()
    }
}

impl HotkeyBinding {
    /// Default voice shortcut: Right Option (or Either Option). Using Option
    /// matches macOS ergonomics without colliding with Caps Lock source switching.
    pub fn dictation_default() -> Self {
        Self {
            key_code: None,
            key_label: None,
            modifiers: HotkeyModifiers {
                control: None,
                option: Some(ModifierSide::Right),
                shift: None,
                command: None,
                function: false,
            },
        }
    }

    /// Default paste-last shortcut: `⌥⇧V` (virtual key code 9 = V).
    pub fn paste_last_default() -> Self {
        Self {
            key_code: Some(9),
            key_label: Some("V".to_owned()),
            modifiers: HotkeyModifiers::option_shift(),
        }
    }

    /// Default cancel shortcut while hands-free / toggle recording: `Escape` (53).
    pub fn cancel_default() -> Self {
        Self {
            key_code: Some(53),
            key_label: Some("Esc".to_owned()),
            modifiers: HotkeyModifiers::default(),
        }
    }

    pub fn is_modifier_only(&self) -> bool {
        self.key_code.is_none() && !self.modifiers.is_empty()
    }
}

/// Chinese character variant written for Chinese voice transcripts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChineseScript {
    #[default]
    Simplified,
    TraditionalTw,
    TraditionalHk,
}

/// What happens to other system audio while a voice recording is active.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingAudioBehavior {
    #[default]
    DoNothing,
    Mute,
    Duck,
    PauseMedia,
}

/// Built-in procedural audio feedback themes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundTheme {
    #[default]
    Signature,
    Classic,
    Click,
    Soft,
    Wood,
    Analog,
    Thock,
    RiseAndFall,
}

impl SoundTheme {
    pub const ALL: [Self; 8] = [
        Self::Signature,
        Self::Classic,
        Self::Click,
        Self::Soft,
        Self::Wood,
        Self::Analog,
        Self::Thock,
        Self::RiseAndFall,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Signature => "signature",
            Self::Classic => "classic",
            Self::Click => "click",
            Self::Soft => "soft",
            Self::Wood => "wood",
            Self::Analog => "analog",
            Self::Thock => "thock",
            Self::RiseAndFall => "rise_and_fall",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s {
            "classic" => Self::Classic,
            "click" => Self::Click,
            "soft" => Self::Soft,
            "wood" => Self::Wood,
            "analog" => Self::Analog,
            "thock" => Self::Thock,
            "rise_and_fall" => Self::RiseAndFall,
            _ => Self::Signature,
        }
    }
}

/// Vertical anchor for the floating voice HUD.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorPosition {
    #[default]
    Top,
    Bottom,
    Hidden,
}

/// Horizontal/notch geometry of the floating HUD when placed at the top.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorPlacement {
    /// Floating smoked-glass pill below the menu bar (or above the Dock).
    #[default]
    Below,
    /// Compact capsule centered in the menu bar (or right of the notch).
    MenuBar,
    /// Dynamic island growing smoothly out of the display notch.
    Notch,
}

/// Animation style while transcribing and post-processing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HudProcessingStyle {
    #[default]
    Flow,
    Sweep,
    Pulse,
}

/// Speech engine compute preference.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputeDevice {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

/// How strongly vocabulary terms bias speech recognition.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VocabularyBoost {
    Off,
    Light,
    #[default]
    Normal,
    Strong,
}

impl VocabularyBoost {
    pub const fn nats(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Light => 1.0,
            Self::Normal => 1.5,
            Self::Strong => 4.0,
        }
    }
}

/// One vocabulary item: canonical spelling plus optional phonetic / misheard aliases.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VocabularyEntry {
    pub term: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds_like: Vec<String>,
}

/// One exact / case-insensitive phrase replacement rule. Empty `output` deletes the phrase.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextReplacement {
    pub matched_phrase: String,
    pub output: String,
}

/// Optional deterministic formatting style applied after cleanup.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationStyle {
    #[default]
    None,
    Verbatim,
    Polished,
    Casual,
    Notes,
}

/// Active speech model + language pair.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelChoice {
    pub model: String,
    pub language: String,
}

impl Default for ModelChoice {
    fn default() -> Self {
        Self {
            model: "qwen3_asr_0_6b".to_owned(),
            language: "zh".to_owned(),
        }
    }
}

/// Optional LLM post-processing rewrite (OpenAI-compatible chat/completions endpoint).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RewriteSettings {
    pub enabled: bool,
    pub endpoint: String,
    pub api_key: String,
    pub model: String,
    pub prompt: String,
    pub deadline_seconds: u64,
    /// Dictations with fewer words/chars than this skip the rewrite; 0 always rewrites.
    pub skip_under_words: u32,
}

impl Default for RewriteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://127.0.0.1:11434/v1/chat/completions".to_owned(),
            api_key: String::new(),
            model: String::new(),
            prompt: "将语音转写整理为自然、准确、无口癖的书面表达，保持原意不变，不要添加任何解释或引号。".to_owned(),
            deadline_seconds: 20,
            skip_under_words: 0,
        }
    }
}

/// Per-app / per-website (or global) output processing mode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationMode {
    pub id: String,
    pub name: String,
    /// App names or bundle IDs (e.g. `com.tinyspeck.slackmacgap` or `Slack`).
    pub applications: Vec<String>,
    /// Browser host patterns (e.g. `github.com`, `mail.google.com`).
    pub browser_hosts: Vec<String>,
    pub replacements: Vec<TextReplacement>,
    /// Ordered built-in transformation IDs (`lowercase`, `no-trailing-punctuation`,
    /// `spongebob-case`, `trim`, `chinese-punct`, `english-punct`).
    pub transformations: Vec<String>,
    pub vocabulary: Vec<VocabularyEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speech: Option<ModelChoice>,
    pub rewrite: RewriteSettings,
}

/// Global mode plus ordered app/website overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationProcessingSettings {
    pub default_mode: DictationMode,
    pub modes: Vec<DictationMode>,
}

impl Default for DictationProcessingSettings {
    fn default() -> Self {
        Self {
            default_mode: DictationMode {
                id: "global".to_owned(),
                name: "全局默认".to_owned(),
                ..Default::default()
            },
            modes: Vec::new(),
        }
    }
}

/// How long retained dictation history entries are kept.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRetention {
    Off,
    Day,
    #[default]
    Week,
    Month,
    Forever,
}

impl HistoryRetention {
    pub const fn max_age_ms(self) -> Option<u64> {
        const HOUR_MS: u64 = 3_600_000;
        match self {
            Self::Off | Self::Forever => None,
            Self::Day => Some(24 * HOUR_MS),
            Self::Week => Some(7 * 24 * HOUR_MS),
            Self::Month => Some(30 * 24 * HOUR_MS),
        }
    }

    pub const fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }

    pub const fn cutoff(self, now_ms: u64) -> Option<u64> {
        match self.max_age_ms() {
            Some(age) => Some(now_ms.saturating_sub(age)),
            None => None,
        }
    }
}

/// Complete persisted voice input configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub enabled: bool,
    pub shortcut_mode: ShortcutMode,
    pub double_tap_lock: bool,
    pub double_tap_only: bool,
    pub dictation_hotkey: HotkeyBinding,
    pub cancel_hotkey: HotkeyBinding,
    pub cancel_in_any_mode: bool,
    pub paste_last_hotkey: Option<HotkeyBinding>,
    pub raw_dictation_hotkey: Option<HotkeyBinding>,
    pub second_dictation_hotkey: Option<HotkeyBinding>,
    pub model_switch_hotkey: Option<HotkeyBinding>,
    pub model_switch_other: Option<ModelChoice>,

    pub selection: ModelChoice,
    pub compute_device: ComputeDevice,
    pub chinese_script: ChineseScript,
    pub cjk_spacing: bool,
    /// Base URL for model downloads (`https://huggingface.co` or `https://hf-mirror.com`).
    pub hf_endpoint: String,
    /// Unload speech model weights after this many idle minutes (0 = keep loaded).
    pub idle_unload_minutes: u32,

    pub microphone: Option<String>,
    pub release_microphone_while_idle: bool,
    pub avoid_bluetooth_microphone: bool,
    pub recording_audio_behavior: RecordingAudioBehavior,
    pub recording_duck_volume: f32,

    pub sound_effects: bool,
    pub sound_effect_volume: f32,
    pub sound_theme: SoundTheme,

    pub indicator_position: IndicatorPosition,
    pub indicator_placement: IndicatorPlacement,
    pub hud_processing_style: HudProcessingStyle,
    pub live_text_preview: bool,

    pub vocabulary: Vec<VocabularyEntry>,
    pub vocabulary_boost: VocabularyBoost,
    pub screen_vocabulary: bool,
    pub learn_from_corrections: bool,

    pub remove_filler_words: bool,
    pub spoken_formatting: bool,
    pub spoken_symbols: bool,
    pub dictation_style: DictationStyle,
    pub stop_phrase_enabled: bool,
    pub stop_phrase: String,
    pub copy_only: bool,
    pub restore_clipboard: bool,
    pub processing: DictationProcessingSettings,

    pub history_retention: HistoryRetention,
    pub keep_recordings: bool,
    pub typing_wpm: u32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            shortcut_mode: ShortcutMode::Hold,
            double_tap_lock: true,
            double_tap_only: false,
            dictation_hotkey: HotkeyBinding::dictation_default(),
            cancel_hotkey: HotkeyBinding::cancel_default(),
            cancel_in_any_mode: true,
            paste_last_hotkey: Some(HotkeyBinding::paste_last_default()),
            raw_dictation_hotkey: None,
            second_dictation_hotkey: None,
            model_switch_hotkey: None,
            model_switch_other: None,

            selection: ModelChoice::default(),
            compute_device: ComputeDevice::Auto,
            chinese_script: ChineseScript::Simplified,
            cjk_spacing: true,
            hf_endpoint: "https://huggingface.co".to_owned(),
            idle_unload_minutes: 0,

            microphone: None,
            release_microphone_while_idle: true,
            avoid_bluetooth_microphone: true,
            recording_audio_behavior: RecordingAudioBehavior::DoNothing,
            recording_duck_volume: 0.2,

            sound_effects: true,
            sound_effect_volume: 0.7,
            sound_theme: SoundTheme::Signature,

            indicator_position: IndicatorPosition::Top,
            indicator_placement: IndicatorPlacement::Below,
            hud_processing_style: HudProcessingStyle::Flow,
            live_text_preview: true,

            vocabulary: Vec::new(),
            vocabulary_boost: VocabularyBoost::Normal,
            screen_vocabulary: true,
            learn_from_corrections: true,

            remove_filler_words: true,
            spoken_formatting: false,
            spoken_symbols: false,
            dictation_style: DictationStyle::None,
            stop_phrase_enabled: false,
            stop_phrase: "stop dictation".to_owned(),
            copy_only: false,
            restore_clipboard: true,
            processing: DictationProcessingSettings::default(),

            history_retention: HistoryRetention::Week,
            keep_recordings: false,
            typing_wpm: 45,
        }
    }
}

impl VoiceSettings {
    /// Clamp numeric fields and normalize endpoints/lists to valid bounds.
    pub fn sanitize(&mut self) {
        self.recording_duck_volume = self.recording_duck_volume.clamp(0.0, 1.0);
        self.sound_effect_volume = self.sound_effect_volume.clamp(0.0, 1.0);
        self.typing_wpm = self.typing_wpm.clamp(10, 200);
        self.hf_endpoint = self.hf_endpoint.trim().trim_end_matches('/').to_owned();
        if self.hf_endpoint.is_empty() {
            self.hf_endpoint = "https://huggingface.co".to_owned();
        }
        if self.vocabulary.len() > 500 {
            self.vocabulary.truncate(500);
        }
        for entry in &mut self.vocabulary {
            entry.term = entry.term.trim().chars().take(64).collect();
            entry.sounds_like.retain(|s| !s.trim().is_empty());
            if entry.sounds_like.len() > 16 {
                entry.sounds_like.truncate(16);
            }
        }
        self.vocabulary.retain(|entry| !entry.term.is_empty());
        if self.processing.default_mode.id.is_empty() {
            self.processing.default_mode.id = "global".to_owned();
        }
        if self.processing.default_mode.name.trim().is_empty() {
            self.processing.default_mode.name = "全局默认".to_owned();
        }
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut settings: Self = serde_json::from_str(&raw).unwrap_or_default();
        settings.sanitize();
        settings
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut clean = self.clone();
        clean.sanitize();
        let bytes = serde_json::to_vec_pretty(&clean)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write_owner_only(path, &bytes)
    }
}

/// Write `bytes` atomically via sibling temp file + rename, restricting file mode
/// to `0600` on Unix so transcripts/settings/keys stay owner-only.
pub fn atomic_write_owner_only(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_sanitize() {
        let dir = std::env::temp_dir().join(format!("hime-voice-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let _ = fs::remove_dir_all(&dir);

        let mut s = VoiceSettings::default();
        s.recording_duck_volume = 5.0;
        s.sound_effect_volume = -1.0;
        s.typing_wpm = 999;
        s.hf_endpoint = "https://hf-mirror.com/".to_owned();
        s.vocabulary.push(VocabularyEntry {
            term: "  Hime  ".to_owned(),
            sounds_like: vec!["嗨输入法".to_owned(), "   ".to_owned()],
        });
        s.save(&path).expect("save settings");

        let loaded = VoiceSettings::load(&path);
        assert_eq!(loaded.recording_duck_volume, 1.0);
        assert_eq!(loaded.sound_effect_volume, 0.0);
        assert_eq!(loaded.typing_wpm, 200);
        assert_eq!(loaded.hf_endpoint, "https://hf-mirror.com");
        assert_eq!(loaded.vocabulary.len(), 1);
        assert_eq!(loaded.vocabulary[0].term, "Hime");
        assert_eq!(loaded.vocabulary[0].sounds_like, vec!["嗨输入法"]);

        let _ = fs::remove_dir_all(&dir);
    }
}
