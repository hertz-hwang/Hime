//! Speech recognition model catalog, Silero VAD artifact, custom GGUF import
//! manifest, language metadata, per-language recommendations, and local install
//! verification.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::settings::{atomic_write_owner_only, OpenAiAsrEndpoint};

pub const AUTO_LANGUAGE: &str = "auto";
pub const APPLE_SPEECH_ID: &str = "apple_speech";

/// Supported dictation languages in UI display order.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "自动检测 (Auto)"),
    ("zh", "中文 (普通话)"),
    ("en", "英语 (English)"),
    ("yue", "粤语 (Cantonese)"),
    ("ja", "日语 (日本語)"),
    ("ko", "韩语 (한국어)"),
    ("fr", "法语 (Français)"),
    ("de", "德语 (Deutsch)"),
    ("es", "西班牙语 (Español)"),
    ("it", "意大利语 (Italiano)"),
    ("pt", "葡萄牙语 (Português)"),
    ("ru", "俄语 (Русский)"),
    ("nl", "荷兰语 (Nederlands)"),
    ("pl", "波兰语 (Polski)"),
    ("tr", "土耳其语 (Türkçe)"),
    ("ar", "阿拉伯语 (العربية)"),
    ("vi", "越南语 (Tiếng Việt)"),
    ("th", "泰语 (ไทย)"),
    ("id", "印尼语 (Indonesia)"),
    ("hi", "印地语 (हिन्दी)"),
    ("uk", "乌克兰语 (Українська)"),
    ("sv", "瑞典语 (Svenska)"),
    ("no", "挪威语 (Norsk)"),
    ("da", "丹麦语 (Dansk)"),
    ("fi", "芬兰语 (Suomi)"),
    ("cs", "捷克语 (Čeština)"),
    ("el", "希腊语 (Ελληνικά)"),
    ("he", "希伯来语 (עברית)"),
    ("ro", "罗马尼亚语 (Română)"),
    ("hu", "匈牙利语 (Magyar)"),
];

const QWEN_LANGUAGES: &[&str] = &[
    "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
    "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "ro", "hu", "mk",
];

const COHERE_LANGUAGES: &[&str] = &[
    "en", "fr", "de", "es", "it", "pt", "nl", "pl", "el", "ar", "ja", "zh", "vi", "ko",
];

const PARAKEET_V3_LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "ru", "sk", "sl", "es", "sv", "uk",
];

const NEMOTRON_LANGUAGES: &[&str] = &[
    "en", "es", "fr", "de", "it", "pt", "nl", "tr", "ru", "uk", "pl", "cs", "sk", "bg", "hr", "ro",
    "hu", "sv", "da", "fi", "et", "ar", "hi", "ja", "ko", "zh", "vi",
];

const NEMOTRON_LOCALES: &[(&str, &str)] = &[
    ("en", "en-US"),
    ("es", "es-ES"),
    ("fr", "fr-FR"),
    ("de", "de-DE"),
    ("it", "it-IT"),
    ("pt", "pt-BR"),
    ("nl", "nl-NL"),
    ("tr", "tr-TR"),
    ("ru", "ru-RU"),
    ("uk", "uk-UA"),
    ("pl", "pl-PL"),
    ("cs", "cs-CZ"),
    ("sk", "sk-SK"),
    ("bg", "bg-BG"),
    ("hr", "hr-HR"),
    ("ro", "ro-RO"),
    ("hu", "hu-HU"),
    ("sv", "sv-SE"),
    ("da", "da-DK"),
    ("fi", "fi-FI"),
    ("et", "et-EE"),
    ("ar", "ar-AR"),
    ("hi", "hi-IN"),
    ("ja", "ja-JP"),
    ("ko", "ko-KR"),
    ("zh", "zh-CN"),
    ("vi", "vi-VN"),
];

const GRANITE_LANGUAGES: &[&str] = &["en", "fr", "de", "es", "pt", "it", "ja"];

/// How a speech model consumes custom vocabulary terms.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VocabularyMode {
    Prompt,
    Bias,
    None,
}

/// Recommendation badge displayed in the model picker for the chosen language.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecommendationBadge {
    Recommended,
    Fastest,
    MostAccurate,
    Vocabulary,
}

/// Static catalog descriptor for a downloadable GGUF / GGML artifact.
#[derive(Clone, Debug)]
pub struct CatalogArtifact {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub filename: &'static str,
    pub stored_as: Option<&'static str>,
    pub repository: &'static str,
    pub revision: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub architecture: &'static str,
    pub streams: bool,
    pub supports_auto: bool,
    pub accepts_language_hint: bool,
    pub vocab_mode: VocabularyMode,
    pub languages: &'static [&'static str],
}

impl CatalogArtifact {
    pub fn local_name(&self) -> &'static str {
        self.stored_as.unwrap_or(self.filename)
    }

    pub fn download_url(&self, endpoint: &str) -> String {
        let base = endpoint.trim().trim_end_matches('/');
        format!(
            "{base}/{}/resolve/{}/{}",
            self.repository, self.revision, self.filename
        )
    }

    pub fn supports_language(&self, lang: &str) -> bool {
        if lang == AUTO_LANGUAGE {
            self.supports_auto
        } else {
            self.languages.contains(&"*") || self.languages.contains(&lang)
        }
    }

    pub fn runtime_language_hint<'a>(&self, lang: &'a str) -> Option<&'a str> {
        if lang == AUTO_LANGUAGE || !self.accepts_language_hint {
            return None;
        }
        // Omit forced Chinese hint on Qwen3-ASR so Mandarin-English code-switching
        // preserves English tokens instead of transliterating them into Hanzi.
        if lang == "zh" && self.architecture == "qwen3_asr" {
            return None;
        }
        if self.id == "nemotron_3_5_asr" {
            return NEMOTRON_LOCALES
                .iter()
                .find_map(|(k, v)| (*k == lang).then_some(*v))
                .or(Some(lang));
        }
        Some(lang)
    }
}

/// Silero VAD v6.2 artifact used to reject silence/noise clips before ASR.
pub const SILERO_VAD_ARTIFACT: CatalogArtifact = CatalogArtifact {
    id: "silero_vad_v6_2",
    name: "Silero VAD v6.2",
    summary: "静音与人声活动检测，防止静音幻觉",
    filename: "silero-vad-v6.2-F32.gguf",
    stored_as: None,
    repository: "handy-computer/silero-vad-v6.2-gguf",
    revision: "a9b2d61c20ae4ddf3644edb34969e8185a485448",
    bytes: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    architecture: "silero_vad",
    streams: false,
    supports_auto: false,
    accepts_language_hint: false,
    vocab_mode: VocabularyMode::None,
    languages: &[],
};

/// Built-in local speech recognition model catalog.
pub const CATALOG_MODELS: &[CatalogArtifact] = &[
    CatalogArtifact {
        id: "qwen3_asr_0_6b",
        name: "Qwen3-ASR 0.6B",
        summary: "中文与 30 种语言首选，支持中英混说与词表提示，速度极快",
        filename: "Qwen3-ASR-0.6B-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/Qwen3-ASR-0.6B-gguf",
        revision: "e4e16599b900eb0cb36e524514756bb92eb092b7",
        bytes: 850_423_456,
        sha256: "f081b2d5e23bd669d92cc331d722a8a0681943b8e6f34b48996fd5c319b5acd8",
        architecture: "qwen3_asr",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: QWEN_LANGUAGES,
    },
    CatalogArtifact {
        id: "qwen3_asr_1_7b",
        name: "Qwen3-ASR 1.7B",
        summary: "中文最高准确率，支持粤语与 30 种语言及词表提示",
        filename: "Qwen3-ASR-1.7B-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/Qwen3-ASR-1.7B-gguf",
        revision: "0e0a596e3959c3f3f2ab7d443a5b6f0f4a4bba6f",
        bytes: 2_185_030_624,
        sha256: "9a0d81792dfea2d5f278b8a63deb3ea6e02139ce42c2301f32ea19c4f77526b7",
        architecture: "qwen3_asr",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: QWEN_LANGUAGES,
    },
    CatalogArtifact {
        id: "whisper_large_v3_turbo",
        name: "Whisper large-v3-turbo",
        summary: "全语种通用模型，自动语种识别，完整支持自定义词表",
        filename: "whisper-large-v3-turbo-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/whisper-large-v3-turbo-gguf",
        revision: "d222c9f621c1128299248f2ded4d8a1820519780",
        bytes: 886_381_824,
        sha256: "d5e65f2b0828802ae2c231673d31982cebe3a778c95d9494a9f3efee6bd17448",
        architecture: "whisper",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["*"],
    },
    CatalogArtifact {
        id: "nemotron_3_5_asr",
        name: "Nemotron 3.5 ASR",
        summary: "边说边出字的实时流式多语种模型（含中英日韩等 27 语种）",
        filename: "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf",
        revision: "53ce288f69326b415aeef030cfcb02a08a8096dd",
        bytes: 751_094_240,
        sha256: "b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c",
        architecture: "parakeet",
        streams: true,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Bias,
        languages: NEMOTRON_LANGUAGES,
    },
    CatalogArtifact {
        id: "parakeet_unified_en",
        name: "Parakeet Unified English",
        summary: "英语实时流式首选，边说边出字、松手即上屏",
        filename: "parakeet-unified-en-0.6b-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/parakeet-unified-en-0.6b-gguf",
        revision: "7e948f21b7bdbac698d3318db9d350f1096f3b6c",
        bytes: 731_357_568,
        sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
        architecture: "parakeet",
        streams: true,
        supports_auto: false,
        accepts_language_hint: false,
        vocab_mode: VocabularyMode::Bias,
        languages: &["en"],
    },
    CatalogArtifact {
        id: "parakeet_v3",
        name: "Parakeet TDT v3",
        summary: "25 种欧洲语言自动识别，极速推理与词表偏置",
        filename: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/parakeet-tdt-0.6b-v3-gguf",
        revision: "85ac09ea12fc4b1112fa76810059364bc6adc9de",
        bytes: 739_508_576,
        sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
        architecture: "parakeet",
        streams: false,
        supports_auto: true,
        accepts_language_hint: false,
        vocab_mode: VocabularyMode::Bias,
        languages: PARAKEET_V3_LANGUAGES,
    },
    CatalogArtifact {
        id: "parakeet_v2",
        name: "Parakeet TDT v2",
        summary: "经典英语高精度快速度模型",
        filename: "parakeet-tdt-0.6b-v2-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/parakeet-tdt-0.6b-v2-gguf",
        revision: "07cee0616125a08ef619729bb47f40ef747e4bc4",
        bytes: 729_574_912,
        sha256: "f0d0e99cebb6d3b83f1f7069b82b5d3c2e39a54545b0da039cb4bafd9c4e5caa",
        architecture: "parakeet",
        streams: false,
        supports_auto: false,
        accepts_language_hint: false,
        vocab_mode: VocabularyMode::Bias,
        languages: &["en"],
    },
    CatalogArtifact {
        id: "cohere_transcribe_2",
        name: "Cohere Transcribe 2.0",
        summary: "14 语种超高精度旗舰模型，自动语种与词级时间戳",
        filename: "cohere-transcribe-2.0-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/cohere-transcribe-2.0-gguf",
        revision: "c5ee570b152bafdede71a08da15a10526d889209",
        bytes: 2_352_361_856,
        sha256: "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca",
        architecture: "cohere_v2",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::None,
        languages: COHERE_LANGUAGES,
    },
    CatalogArtifact {
        id: "cohere_transcribe_2_nano",
        name: "Cohere Transcribe 2.0 Nano",
        summary: "轻量级 14 语种高速模型（含中文）",
        filename: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/cohere-transcribe-2.0-nano-gguf",
        revision: "e964315c3683c5c767418452ccce0819f455ac11",
        bytes: 527_797_280,
        sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        architecture: "cohere_v2",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::None,
        languages: COHERE_LANGUAGES,
    },
    CatalogArtifact {
        id: "granite_speech_5",
        name: "Granite Speech 5.0",
        summary: "IBM 7 语种带标点快速模型（英法德西葡意日）",
        filename: "granite-speech-5.0-470m-turboctc-multilingual-Q8_0.gguf",
        stored_as: None,
        repository: "17slever17/granite-speech-5.0-470m-turboctc-multilingual-GGUF",
        revision: "62f64d9d5ad35989b06caf199cafe7155944a22b",
        bytes: 505_663_136,
        sha256: "f3efdc05b85b3a764bb5bb7022e69f61cafcecc11605c881c6396a6ed07ec91b",
        architecture: "granite_speech5_ctc",
        streams: false,
        supports_auto: true,
        accepts_language_hint: false,
        vocab_mode: VocabularyMode::None,
        languages: GRANITE_LANGUAGES,
    },
    CatalogArtifact {
        id: "gigaam_v3",
        name: "GigaAM v3",
        summary: "俄语专用高精度轻量模型（274 MB）",
        filename: "gigaam-v3-e2e-rnnt-Q8_0.gguf",
        stored_as: None,
        repository: "handy-computer/gigaam-v3-e2e-rnnt-gguf",
        revision: "3efd5b39882ceadca5570a8fb9fa1a2c801d6d6d",
        bytes: 273_724_832,
        sha256: "78d63b47723b7f8d78c6113a6ef983b5a86e2a86f6c273e1f5cb6967b1c4467a",
        architecture: "gigaam",
        streams: false,
        supports_auto: false,
        accepts_language_hint: false,
        vocab_mode: VocabularyMode::None,
        languages: &["ru"],
    },
    CatalogArtifact {
        id: "ivrit_whisper_large_v3_turbo",
        name: "ivrit.ai Whisper",
        summary: "希伯来语微调 Whisper large-v3-turbo",
        filename: "ivrit-whisper-large-v3-turbo-Q8_0.gguf",
        stored_as: None,
        repository: "adolan/ivrit-whisper-large-v3-turbo-gguf",
        revision: "a12befaff80add995ac6a8fe10cbb7f38438c7b5",
        bytes: 886_381_536,
        sha256: "23756afa3d3c52cd3cb55e259c8373373eba6d19c3858a67531ba2772b7f272f",
        architecture: "whisper",
        streams: false,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["he"],
    },
    CatalogArtifact {
        id: "nb_whisper_medium",
        name: "NB-Whisper Medium",
        summary: "挪威语微调 Whisper Medium",
        filename: "ggml-model-q5_0.bin",
        stored_as: None,
        repository: "NbAiLab/nb-whisper-medium",
        revision: "0ed074d5985bd56ca4140159a9dbffbc3fb5117e",
        bytes: 539_212_484,
        sha256: "18733de634af639a43b0f8c5f5a2ea0920de4c5b32a5570ec130981581c0e5e7",
        architecture: "whisper",
        streams: false,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["no"],
    },
    CatalogArtifact {
        id: "kb_whisper_medium",
        name: "KB-Whisper Medium",
        summary: "瑞典语微调 Whisper Medium",
        filename: "ggml-model-q5_0.bin",
        stored_as: Some("kb-whisper-medium-q5_0.bin"),
        repository: "KBLab/kb-whisper-medium",
        revision: "0abe10b9d7f75d0902656e5c06c5c4d549604dc5",
        bytes: 539_212_484,
        sha256: "7f8762e0ade9e0073674c0d5acae942a0b1ea98add9baa008ee89c94eaba43d0",
        architecture: "whisper",
        streams: false,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["sv"],
    },
    CatalogArtifact {
        id: "qwencleo_asr_1_7b",
        name: "QwenCleo-ASR 1.7B",
        summary: "阿拉伯语与阿英混说专用微调模型",
        filename: "QwenCleo-ASR-1.7B-Q8_0.gguf",
        stored_as: None,
        repository: "reomar15/QwenCleo-ASR-transcribe-cpp-GGUF",
        revision: "08c66976a0496e1e3f1a88965eea123631e634fa",
        bytes: 2_185_030_816,
        sha256: "43bae9d5d7a26684b4a0faf1abc6e872b5825cc9147dbb7200da9ff4c5d12f87",
        architecture: "qwen3_asr",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["ar", "en"],
    },
];

/// User-imported local GGUF model entry persisted in `<models_dir>/custom_models.json`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CustomModelEntry {
    pub id: String,
    pub name: String,
    pub file_path: String,
    pub architecture: String,
    pub variant: String,
    pub bytes: u64,
    pub sha256: String,
    pub streams: bool,
    pub supports_auto: bool,
    pub languages: Vec<String>,
}

/// JSON snapshot describing one model (catalog, custom, or Apple system speech)
/// for the UI picker and download manager.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelStatusEntry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub architecture: String,
    pub file_name: String,
    pub download_url: String,
    pub sha256: String,
    pub expected_bytes: u64,
    pub installed: bool,
    pub installed_bytes: Option<u64>,
    pub local_path: String,
    pub is_custom: bool,
    pub is_system: bool,
    #[serde(default)]
    pub is_remote: bool,
    #[serde(default)]
    pub api_base_url: String,
    #[serde(default)]
    pub api_model: String,
    pub streams: bool,
    pub supports_auto: bool,
    pub vocab_mode: VocabularyMode,
    pub languages: Vec<String>,
    pub badge: Option<RecommendationBadge>,
}

/// Full models listing snapshot returned by `list_models`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModelsSnapshot {
    pub models_dir: String,
    pub hf_endpoint: String,
    pub vad_installed: bool,
    pub vad_path: String,
    pub vad_download_url: String,
    pub vad_sha256: String,
    pub vad_expected_bytes: u64,
    pub active_model: String,
    pub active_language: String,
    pub languages: Vec<LanguageOption>,
    pub models: Vec<ModelStatusEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LanguageOption {
    pub code: String,
    pub label: String,
}

#[derive(Serialize, Deserialize)]
struct VerificationReceipt {
    bytes: u64,
    sha256: String,
    modified_ns: u64,
}

pub fn find_catalog(id: &str) -> Option<&'static CatalogArtifact> {
    CATALOG_MODELS.iter().find(|m| m.id == id)
}

pub fn recommended_badge(model_id: &str, language: &str) -> Option<RecommendationBadge> {
    use RecommendationBadge::*;
    match (language, model_id) {
        ("auto", "whisper_large_v3_turbo") => Some(Recommended),
        ("auto", "qwen3_asr_0_6b") => Some(Fastest),
        ("zh", "qwen3_asr_0_6b") => Some(Recommended),
        ("zh", "qwen3_asr_1_7b") => Some(MostAccurate),
        ("zh", "nemotron_3_5_asr") => Some(Fastest),
        ("yue" | "ko", "qwen3_asr_0_6b") => Some(Recommended),
        ("yue" | "ko", "whisper_large_v3_turbo") => Some(Vocabulary),
        ("en", "parakeet_unified_en") => Some(Recommended),
        ("en", "cohere_transcribe_2") => Some(MostAccurate),
        ("en", "whisper_large_v3_turbo") => Some(Vocabulary),
        ("ja", "whisper_large_v3_turbo") => Some(Recommended),
        ("ja", "qwen3_asr_0_6b") => Some(Fastest),
        ("ru", "gigaam_v3") => Some(Recommended),
        ("he", "ivrit_whisper_large_v3_turbo") => Some(Recommended),
        ("no", "nb_whisper_medium") => Some(Recommended),
        ("sv", "kb_whisper_medium") => Some(Recommended),
        ("ar", "whisper_large_v3_turbo") => Some(Recommended),
        ("ar", "qwencleo_asr_1_7b") => Some(MostAccurate),
        (_, "parakeet_v3") if PARAKEET_V3_LANGUAGES.contains(&language) => Some(Recommended),
        (_, "cohere_transcribe_2") if COHERE_LANGUAGES.contains(&language) => Some(MostAccurate),
        (_, "whisper_large_v3_turbo") => Some(Vocabulary),
        _ => None,
    }
}

pub fn load_custom_models(models_dir: &Path) -> Vec<CustomModelEntry> {
    let manifest = models_dir.join("custom_models.json");
    let Ok(raw) = fs::read_to_string(manifest) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_custom_models(models_dir: &Path, entries: &[CustomModelEntry]) -> io::Result<()> {
    let manifest = models_dir.join("custom_models.json");
    let bytes = serde_json::to_vec_pretty(entries)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    atomic_write_owner_only(&manifest, &bytes)
}

/// Resolve the local file path of a catalog or custom model ID.
pub fn resolve_model_path(models_dir: &Path, model_id: &str) -> Option<PathBuf> {
    if model_id == APPLE_SPEECH_ID {
        return None;
    }
    if let Some(cat) = find_catalog(model_id) {
        return Some(models_dir.join(cat.local_name()));
    }
    load_custom_models(models_dir)
        .into_iter()
        .find(|m| m.id == model_id)
        .map(|m| PathBuf::from(m.file_path))
}

pub fn vad_model_path(models_dir: &Path) -> PathBuf {
    models_dir.join(SILERO_VAD_ARTIFACT.local_name())
}

/// Check if an artifact is installed on disk with matching file size (or verified receipt).
pub fn is_artifact_installed(path: &Path, expected_bytes: u64) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    if expected_bytes == 0 || len == expected_bytes {
        Some(len)
    } else {
        None
    }
}

/// Streaming SHA-256 digest of a file on disk, formatted as lowercase base16.
pub fn file_sha256(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Verify a model file against `expected_sha256`, caching a sidecar receipt keyed
/// by size + mtime so subsequent startup checks stay instant.
pub fn verify_artifact(path: &Path, expected_sha256: &str) -> io::Result<bool> {
    let meta = fs::metadata(path)?;
    let bytes = meta.len();
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let receipt_path = PathBuf::from(format!("{}.receipt.json", path.display()));
    if let Ok(raw) = fs::read_to_string(&receipt_path) {
        if let Ok(receipt) = serde_json::from_str::<VerificationReceipt>(&raw) {
            if receipt.bytes == bytes
                && receipt.modified_ns == modified_ns
                && receipt.sha256.eq_ignore_ascii_case(expected_sha256)
            {
                return Ok(true);
            }
        }
    }
    let actual = file_sha256(path)?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Ok(false);
    }
    let receipt = VerificationReceipt {
        bytes,
        sha256: actual,
        modified_ns,
    };
    if let Ok(json) = serde_json::to_vec(&receipt) {
        let _ = atomic_write_owner_only(&receipt_path, &json);
    }
    Ok(true)
}

/// Build the full model picker snapshot for UI & download management.
pub fn build_models_snapshot(
    models_dir: &Path,
    hf_endpoint: &str,
    active_model: &str,
    active_language: &str,
    openai_models: &[OpenAiAsrEndpoint],
) -> ModelsSnapshot {
    let mut models = Vec::with_capacity(CATALOG_MODELS.len() + openai_models.len() + 4);

    // 0. User-configured OpenAI-compatible API ASR endpoints (e.g. local mlx-serve)
    for ep in openai_models {
        let tx_url = ep.transcriptions_url();
        models.push(ModelStatusEntry {
            id: ep.id.clone(),
            name: ep.display_name().to_owned(),
            summary: format!("OpenAI API · {} · {}", ep.model, tx_url),
            architecture: "openai_api".to_owned(),
            file_name: ep.model.clone(),
            download_url: String::new(),
            sha256: String::new(),
            expected_bytes: 0,
            installed: true,
            installed_bytes: Some(0),
            local_path: tx_url,
            is_custom: true,
            is_system: false,
            is_remote: true,
            api_base_url: ep.base_url.clone(),
            api_model: ep.model.clone(),
            streams: false,
            supports_auto: true,
            vocab_mode: if ep.send_prompt {
                VocabularyMode::Prompt
            } else {
                VocabularyMode::None
            },
            languages: vec!["*".to_owned()],
            badge: None,
        });
    }

    // 1. Built-in GGUF speech models
    for cat in CATALOG_MODELS {
        let local_path = models_dir.join(cat.local_name());
        let installed_bytes = is_artifact_installed(&local_path, cat.bytes);
        models.push(ModelStatusEntry {
            id: cat.id.to_owned(),
            name: cat.name.to_owned(),
            summary: cat.summary.to_owned(),
            architecture: cat.architecture.to_owned(),
            file_name: cat.local_name().to_owned(),
            download_url: cat.download_url(hf_endpoint),
            sha256: cat.sha256.to_owned(),
            expected_bytes: cat.bytes,
            installed: installed_bytes.is_some(),
            installed_bytes,
            local_path: local_path.to_string_lossy().into_owned(),
            is_custom: false,
            is_system: false,
            is_remote: false,
            api_base_url: String::new(),
            api_model: String::new(),
            streams: cat.streams,
            supports_auto: cat.supports_auto,
            vocab_mode: cat.vocab_mode,
            languages: cat.languages.iter().map(|s| (*s).to_owned()).collect(),
            badge: recommended_badge(cat.id, active_language),
        });
    }

    // 2. macOS built-in Apple Speech (zero-download on-device recognizer)
    models.push(ModelStatusEntry {
        id: APPLE_SPEECH_ID.to_owned(),
        name: "Apple 系统语音识别".to_owned(),
        summary: "macOS 内置离线识别引擎，无需下载模型，即开即用".to_owned(),
        architecture: "apple_speech".to_owned(),
        file_name: String::new(),
        download_url: String::new(),
        sha256: String::new(),
        expected_bytes: 0,
        installed: true,
        installed_bytes: Some(0),
        local_path: String::new(),
        is_custom: false,
        is_system: true,
        is_remote: false,
        api_base_url: String::new(),
        api_model: String::new(),
        streams: true,
        supports_auto: false,
        vocab_mode: VocabularyMode::Prompt,
        languages: vec!["*".to_owned()],
        badge: None,
    });

    // 3. User-imported custom GGUF models
    for custom in load_custom_models(models_dir) {
        let path = PathBuf::from(&custom.file_path);
        let installed_bytes = fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len());
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| custom.id.clone());
        let vocab_mode = match custom.architecture.as_str() {
            "whisper" | "qwen3_asr" => VocabularyMode::Prompt,
            "parakeet" => VocabularyMode::Bias,
            _ => VocabularyMode::None,
        };
        models.push(ModelStatusEntry {
            id: custom.id,
            name: custom.name,
            summary: format!("自定义本地模型 ({} · {})", custom.architecture, custom.variant),
            architecture: custom.architecture,
            file_name,
            download_url: String::new(),
            sha256: custom.sha256,
            expected_bytes: custom.bytes,
            installed: installed_bytes.is_some(),
            installed_bytes,
            local_path: custom.file_path,
            is_custom: true,
            is_system: false,
            is_remote: false,
            api_base_url: String::new(),
            api_model: String::new(),
            streams: custom.streams,
            supports_auto: custom.supports_auto,
            vocab_mode,
            languages: if custom.languages.is_empty() {
                vec!["*".to_owned()]
            } else {
                custom.languages
            },
            badge: None,
        });
    }

    let vad_path = vad_model_path(models_dir);
    let vad_installed = is_artifact_installed(&vad_path, SILERO_VAD_ARTIFACT.bytes).is_some();

    ModelsSnapshot {
        models_dir: models_dir.to_string_lossy().into_owned(),
        hf_endpoint: hf_endpoint.to_owned(),
        vad_installed,
        vad_path: vad_path.to_string_lossy().into_owned(),
        vad_download_url: SILERO_VAD_ARTIFACT.download_url(hf_endpoint),
        vad_sha256: SILERO_VAD_ARTIFACT.sha256.to_owned(),
        vad_expected_bytes: SILERO_VAD_ARTIFACT.bytes,
        active_model: active_model.to_owned(),
        active_language: active_language.to_owned(),
        languages: LANGUAGES
            .iter()
            .map(|(code, label)| LanguageOption {
                code: (*code).to_owned(),
                label: (*label).to_owned(),
            })
            .collect(),
        models,
    }
}

/// Register a user-provided local GGUF / GGML model file in `custom_models.json`.
pub fn register_custom_model(
    models_dir: &Path,
    source_path: &Path,
    display_name: Option<&str>,
    probed_arch: &str,
    probed_variant: &str,
    streams: bool,
    supports_auto: bool,
    languages: Vec<String>,
) -> io::Result<CustomModelEntry> {
    if !source_path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "model file does not exist",
        ));
    }
    let meta = fs::metadata(source_path)?;
    let sha256 = file_sha256(source_path)?;
    let id = format!("custom-{}", &sha256[..16]);
    let name = display_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            source_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| id.clone());

    let entry = CustomModelEntry {
        id: id.clone(),
        name,
        file_path: source_path.to_string_lossy().into_owned(),
        architecture: probed_arch.to_owned(),
        variant: probed_variant.to_owned(),
        bytes: meta.len(),
        sha256,
        streams,
        supports_auto,
        languages,
    };

    let mut existing = load_custom_models(models_dir);
    existing.retain(|item| item.id != id);
    existing.push(entry.clone());
    save_custom_models(models_dir, &existing)?;
    Ok(entry)
}

/// Remove an installed catalog model file or unregister a custom model entry.
pub fn remove_model(models_dir: &Path, model_id: &str) -> io::Result<bool> {
    if let Some(cat) = find_catalog(model_id) {
        let path = models_dir.join(cat.local_name());
        let receipt = PathBuf::from(format!("{}.receipt.json", path.display()));
        let mut removed = false;
        if path.exists() {
            fs::remove_file(&path)?;
            removed = true;
        }
        let _ = fs::remove_file(receipt);
        return Ok(removed);
    }
    let mut existing = load_custom_models(models_dir);
    let before = existing.len();
    existing.retain(|item| item.id != model_id);
    if existing.len() != before {
        save_custom_models(models_dir, &existing)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_urls_and_recommendations_work() {
        let qwen = find_catalog("qwen3_asr_0_6b").unwrap();
        assert_eq!(
            qwen.download_url("https://hf-mirror.com/"),
            "https://hf-mirror.com/handy-computer/Qwen3-ASR-0.6B-gguf/resolve/e4e16599b900eb0cb36e524514756bb92eb092b7/Qwen3-ASR-0.6B-Q8_0.gguf"
        );
        // Qwen3-ASR omits forced zh hint for Mandarin-English code-switching.
        assert_eq!(qwen.runtime_language_hint("zh"), None);
        assert_eq!(qwen.runtime_language_hint("ja"), Some("ja"));
        assert_eq!(
            recommended_badge("qwen3_asr_0_6b", "zh"),
            Some(RecommendationBadge::Recommended)
        );
        assert_eq!(
            recommended_badge("parakeet_unified_en", "en"),
            Some(RecommendationBadge::Recommended)
        );
    }

    #[test]
    fn custom_model_register_and_remove_roundtrip() {
        let dir = std::env::temp_dir().join(format!("hime-voice-models-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let dummy = dir.join("my-custom.gguf");
        fs::write(&dummy, b"GGUFdummyweights").unwrap();

        let entry = register_custom_model(
            &dir,
            &dummy,
            Some("My Custom ASR"),
            "whisper",
            "custom-q8",
            false,
            true,
            vec!["zh".into(), "en".into()],
        )
        .unwrap();
        assert!(entry.id.starts_with("custom-"));
        assert!(verify_artifact(&dummy, &entry.sha256).unwrap());

        let snap = build_models_snapshot(&dir, "https://huggingface.co", &entry.id, "zh", &[]);
        assert!(snap.models.iter().any(|m| m.id == entry.id && m.installed));

        assert!(remove_model(&dir, &entry.id).unwrap());
        let snap2 = build_models_snapshot(&dir, "https://huggingface.co", "qwen3_asr_0_6b", "zh", &[]);
        assert!(!snap2.models.iter().any(|m| m.id == entry.id));

        let _ = fs::remove_dir_all(&dir);
    }
}
