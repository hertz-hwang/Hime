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
pub const ANDROID_SPEECH_ID: &str = "android_speech";

pub fn is_system_speech_id(id: &str) -> bool {
    id == APPLE_SPEECH_ID || id == ANDROID_SPEECH_ID
}

/// Exclusive official download origin for built-in voice models (ModelScope / 魔搭社区).
pub const MODELSCOPE_BASE_URL: &str = "https://www.modelscope.cn";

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

const SENSEVOICE_LANGUAGES: &[&str] = &["zh", "en", "yue", "ja", "ko"];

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

    pub fn download_url(&self) -> String {
        format!(
            "{MODELSCOPE_BASE_URL}/models/{}/resolve/{}/{}",
            self.repository, self.revision, self.filename
        )
    }

    pub fn modelscope_page_url(&self) -> String {
        format!("{MODELSCOPE_BASE_URL}/models/{}", self.repository)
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

/// Silero VAD v6.2 artifact hosted on ModelScope (`modelscope.cn`) used to reject
/// silence/noise clips before ASR.
pub const SILERO_VAD_ARTIFACT: CatalogArtifact = CatalogArtifact {
    id: "silero_vad_v6_2",
    name: "Silero VAD v6.2",
    summary: "静音与人声活动检测，防止静音幻觉",
    filename: "silero-vad-v6.2-F32.gguf",
    stored_as: None,
    repository: "Brynnhhj/silero-vad-v6.2-gguf",
    revision: "master",
    bytes: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    architecture: "silero_vad",
    streams: false,
    supports_auto: false,
    accepts_language_hint: false,
    vocab_mode: VocabularyMode::None,
    languages: &[],
};

/// Built-in local speech recognition model catalog — exclusively hosted on
/// ModelScope (`https://www.modelscope.cn/`).
pub const CATALOG_MODELS: &[CatalogArtifact] = &[
    CatalogArtifact {
        id: "qwen3_asr_0_6b",
        name: "Qwen3-ASR 0.6B",
        summary: "中文与 30 种语言首选，支持中英混说与词表提示，速度极快",
        filename: "Qwen3-ASR-0.6B-Q8_0.gguf",
        stored_as: None,
        repository: "Brynnhhj/Qwen3-ASR-0.6B-gguf",
        revision: "master",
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
        repository: "voconly/Qwen3-ASR-1.7B-gguf",
        revision: "master",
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
        id: "sensevoice_small",
        name: "SenseVoice Small",
        summary: "超轻量极速多语种模型（253 MB），专注中英粤日韩识别",
        filename: "sensevoice-small-Q8_0.gguf",
        stored_as: None,
        repository: "voconly/sensevoice-small-gguf",
        revision: "master",
        bytes: 252_684_608,
        sha256: "6c759ee4c9748c9b3f7a5a60ca74f0f7e685fb9d45d1378fce7cfd62f59adf29",
        architecture: "sensevoice",
        streams: false,
        supports_auto: true,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::None,
        languages: SENSEVOICE_LANGUAGES,
    },
    CatalogArtifact {
        id: "whisper_large_v3_turbo",
        name: "Whisper large-v3-turbo",
        summary: "全语种通用模型，自动语种识别，完整支持自定义词表",
        filename: "whisper-large-v3-turbo-Q8_0.gguf",
        stored_as: None,
        repository: "voconly/whisper-large-v3-turbo-gguf",
        revision: "master",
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
        repository: "voconly/nemotron-3.5-asr-streaming-0.6b-gguf",
        revision: "master",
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
        repository: "voconly/parakeet-unified-en-0.6b-gguf",
        revision: "master",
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
        repository: "voconly/parakeet-tdt-0.6b-v3-gguf",
        revision: "master",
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
        id: "cohere_transcribe_2_nano",
        name: "Cohere Transcribe 2.0 Nano",
        summary: "轻量级 14 语种高速模型（含中文）",
        filename: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        stored_as: None,
        repository: "denglong/cohere-transcribe-2-nano-q8-gguf",
        revision: "master",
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
        id: "cohere_transcribe",
        name: "Cohere Transcribe 2B",
        summary: "14 语种高精度旗舰模型（含中文、日语、韩语与欧洲主流语言）",
        filename: "cohere-transcribe-03-2026-Q8_0.gguf",
        stored_as: None,
        repository: "voconly/cohere-transcribe-03-2026-gguf",
        revision: "master",
        bytes: 2_410_655_232,
        sha256: "931916663432fd895423a4291a8400221802b288967ca2d435fc5e3141c9e71e",
        architecture: "cohere",
        streams: false,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::None,
        languages: COHERE_LANGUAGES,
    },
    CatalogArtifact {
        id: "kb_whisper_medium",
        name: "KB-Whisper Medium",
        summary: "瑞典语微调 Whisper Medium",
        filename: "ggml-model-q5_0.bin",
        stored_as: Some("kb-whisper-medium-q5_0.bin"),
        repository: "KBLab/kb-whisper-medium",
        revision: "master",
        bytes: 539_212_484,
        sha256: "7f8762e0ade9e0073674c0d5acae942a0b1ea98add9baa008ee89c94eaba43d0",
        architecture: "whisper",
        streams: false,
        supports_auto: false,
        accepts_language_hint: true,
        vocab_mode: VocabularyMode::Prompt,
        languages: &["sv"],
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
    pub modelscope_base_url: String,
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
        ("auto", "sensevoice_small") => Some(Fastest),
        ("zh", "qwen3_asr_0_6b") => Some(Recommended),
        ("zh", "qwen3_asr_1_7b") => Some(MostAccurate),
        ("zh", "sensevoice_small") => Some(Fastest),
        ("zh", "whisper_large_v3_turbo") => Some(Vocabulary),
        ("yue" | "ko", "qwen3_asr_0_6b") => Some(Recommended),
        ("yue" | "ko", "sensevoice_small") => Some(Fastest),
        ("yue" | "ko", "whisper_large_v3_turbo") => Some(Vocabulary),
        ("en", "parakeet_unified_en") => Some(Recommended),
        ("en", "cohere_transcribe") => Some(MostAccurate),
        ("en", "whisper_large_v3_turbo") => Some(Vocabulary),
        ("ja", "whisper_large_v3_turbo") => Some(Recommended),
        ("ja", "sensevoice_small") => Some(Fastest),
        ("sv", "kb_whisper_medium") => Some(Recommended),
        ("ar", "whisper_large_v3_turbo") => Some(Recommended),
        (_, "parakeet_v3") if PARAKEET_V3_LANGUAGES.contains(&language) => Some(Recommended),
        (_, "cohere_transcribe") if COHERE_LANGUAGES.contains(&language) => Some(MostAccurate),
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
    if is_system_speech_id(model_id) {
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
            download_url: cat.download_url(),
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

    // 2. Platform built-in system recognizer (zero-download fallback)
    #[cfg(target_os = "android")]
    let (sys_id, sys_name, sys_summary, sys_arch) = (
        ANDROID_SPEECH_ID,
        "Android 系统语音识别",
        "Android 系统内置语音识别引擎，无需下载模型，即开即用",
        "android_speech",
    );
    #[cfg(not(target_os = "android"))]
    let (sys_id, sys_name, sys_summary, sys_arch) = (
        APPLE_SPEECH_ID,
        "Apple 系统语音识别",
        "macOS 内置离线识别引擎，无需下载模型，即开即用",
        "apple_speech",
    );
    models.push(ModelStatusEntry {
        id: sys_id.to_owned(),
        name: sys_name.to_owned(),
        summary: sys_summary.to_owned(),
        architecture: sys_arch.to_owned(),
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
        modelscope_base_url: MODELSCOPE_BASE_URL.to_owned(),
        vad_installed,
        vad_path: vad_path.to_string_lossy().into_owned(),
        vad_download_url: SILERO_VAD_ARTIFACT.download_url(),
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
            qwen.download_url(),
            "https://www.modelscope.cn/models/Brynnhhj/Qwen3-ASR-0.6B-gguf/resolve/master/Qwen3-ASR-0.6B-Q8_0.gguf"
        );
        // Every catalog artifact and Silero VAD must download exclusively from ModelScope.
        assert!(SILERO_VAD_ARTIFACT
            .download_url()
            .starts_with("https://www.modelscope.cn/models/"));
        for cat in CATALOG_MODELS {
            let url = cat.download_url();
            assert!(
                url.starts_with("https://www.modelscope.cn/models/"),
                "expected ModelScope URL for {}, got {url}",
                cat.id
            );
            assert!(!url.contains("huggingface"));
            assert!(!url.contains("hf-mirror"));
        }
        // Qwen3-ASR omits forced zh hint for Mandarin-English code-switching.
        assert_eq!(qwen.runtime_language_hint("zh"), None);
        assert_eq!(qwen.runtime_language_hint("ja"), Some("ja"));
        assert_eq!(
            recommended_badge("qwen3_asr_0_6b", "zh"),
            Some(RecommendationBadge::Recommended)
        );
        assert_eq!(
            recommended_badge("sensevoice_small", "zh"),
            Some(RecommendationBadge::Fastest)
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

        let snap = build_models_snapshot(&dir, &entry.id, "zh", &[]);
        assert_eq!(snap.modelscope_base_url, "https://www.modelscope.cn");
        assert!(snap.models.iter().any(|m| m.id == entry.id && m.installed));

        assert!(remove_model(&dir, &entry.id).unwrap());
        let snap2 = build_models_snapshot(&dir, "qwen3_asr_0_6b", "zh", &[]);
        assert!(!snap2.models.iter().any(|m| m.id == entry.id));

        let _ = fs::remove_dir_all(&dir);
    }
}
