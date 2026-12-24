//! BYOK HTTP request construction and response sanitization for Switchless mode.
//!
//! Supports both:
//! - Universal OpenAI-compatible `/v1/chat/completions` (OpenAI, DeepSeek,
//!   Gemini OpenAI endpoint, OpenRouter, Ollama, LM Studio, mlx-serve, etc.)
//! - UnimeType's zero-system-prompt `unimetype-convert-short-v3` protocol for
//!   open-weight local transliteration models (`UnimeType/Transliteration`).
//!
//! Pure synchronous builders only — platform shells (`URLSession` on macOS,
//! `HttpURLConnection` on Android) perform the actual network call.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{ByokProtocol, SwitchlessSettings};

/// Static metadata for one supported Switchless conversion language.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanguageSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub native_name: &'static str,
    pub input_hint: &'static str,
    pub short_v3_mode: &'static str,
}

/// Complete catalog of supported multilingual conversion targets (matching
/// UnimeType's 12 languages + Traditional Chinese & Korean).
pub const SUPPORTED_LANGUAGES: &[LanguageSpec] = &[
    LanguageSpec {
        id: "zh-Hans",
        name: "简体中文",
        native_name: "简体中文",
        input_hint: "Pinyin / Shuangpin / Xingma",
        short_v3_mode: "zh-Hans",
    },
    LanguageSpec {
        id: "zh-Hant",
        name: "繁體中文",
        native_name: "繁體中文",
        input_hint: "Pinyin / Shuangpin / Xingma",
        short_v3_mode: "zh-Hant",
    },
    LanguageSpec {
        id: "ja",
        name: "日语（汉字/假名）",
        native_name: "日本語",
        input_hint: "Romaji",
        short_v3_mode: "ja",
    },
    LanguageSpec {
        id: "ja-kana",
        name: "日语（纯假名）",
        native_name: "ひらがな",
        input_hint: "Romaji",
        short_v3_mode: "ja-kana",
    },
    LanguageSpec {
        id: "ko",
        name: "韩语",
        native_name: "한국어",
        input_hint: "Romanized Korean",
        short_v3_mode: "ko",
    },
    LanguageSpec {
        id: "hi",
        name: "印地语",
        native_name: "हिन्दी",
        input_hint: "Hinglish",
        short_v3_mode: "hi",
    },
    LanguageSpec {
        id: "ar",
        name: "阿拉伯语",
        native_name: "العربية",
        input_hint: "Arabizi",
        short_v3_mode: "ar",
    },
    LanguageSpec {
        id: "ru",
        name: "俄语",
        native_name: "Русский",
        input_hint: "Latin Translit",
        short_v3_mode: "ru",
    },
    LanguageSpec {
        id: "el",
        name: "希腊语",
        native_name: "Ελληνικά",
        input_hint: "Greeklish",
        short_v3_mode: "el",
    },
    LanguageSpec {
        id: "vi",
        name: "越南语",
        native_name: "Tiếng Việt",
        input_hint: "Unaccented Vietnamese",
        short_v3_mode: "vi",
    },
    LanguageSpec {
        id: "fr",
        name: "法语",
        native_name: "Français",
        input_hint: "Unaccented French",
        short_v3_mode: "fr",
    },
    LanguageSpec {
        id: "es",
        name: "西班牙语",
        native_name: "Español",
        input_hint: "Unaccented Spanish",
        short_v3_mode: "es",
    },
    LanguageSpec {
        id: "de",
        name: "德语",
        native_name: "Deutsch",
        input_hint: "Unaccented German",
        short_v3_mode: "de",
    },
    LanguageSpec {
        id: "pt",
        name: "葡萄牙语",
        native_name: "Português",
        input_hint: "Unaccented Portuguese",
        short_v3_mode: "pt",
    },
    LanguageSpec {
        id: "it",
        name: "意大利语",
        native_name: "Italiano",
        input_hint: "Unaccented Italian",
        short_v3_mode: "it",
    },
];

/// Quick-start provider presets displayed in macOS & Android Settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ByokPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub endpoint: &'static str,
    pub model: &'static str,
    pub protocol: ByokProtocol,
    pub requires_key: bool,
}

pub const BYOK_PRESETS: &[ByokPreset] = &[
    ByokPreset {
        id: "openai",
        label: "OpenAI",
        endpoint: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
        protocol: ByokProtocol::OpenAiChat,
        requires_key: true,
    },
    ByokPreset {
        id: "deepseek",
        label: "DeepSeek",
        endpoint: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
        protocol: ByokProtocol::OpenAiChat,
        requires_key: true,
    },
    ByokPreset {
        id: "openrouter",
        label: "OpenRouter",
        endpoint: "https://openrouter.ai/api/v1",
        model: "google/gemini-2.5-flash-lite",
        protocol: ByokProtocol::OpenAiChat,
        requires_key: true,
    },
    ByokPreset {
        id: "ollama",
        label: "Ollama (本地)",
        endpoint: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:3b",
        protocol: ByokProtocol::OpenAiChat,
        requires_key: false,
    },
    ByokPreset {
        id: "lmstudio",
        label: "LM Studio (本地)",
        endpoint: "http://127.0.0.1:1234/v1",
        model: "unimetype-transliteration-4b",
        protocol: ByokProtocol::UnimeTypeShortV3,
        requires_key: false,
    },
    ByokPreset {
        id: "mlx",
        label: "mlx-serve (本地)",
        endpoint: "http://127.0.0.1:11234/v1",
        model: "unimetype-transliteration-4b",
        protocol: ByokProtocol::UnimeTypeShortV3,
        requires_key: false,
    },
];

/// Look up language metadata by id.
#[must_use]
pub fn find_language(id: &str) -> Option<&'static LanguageSpec> {
    SUPPORTED_LANGUAGES.iter().find(|l| l.id == id)
}

/// Normalize a user-supplied base URL (strips trailing slashes, prepends `http://`
/// when scheme is omitted).
#[must_use]
pub fn normalize_base_url(raw: &str) -> String {
    let mut s = raw.trim().to_owned();
    while s.ends_with('/') {
        s.pop();
    }
    if s.is_empty() {
        return s;
    }
    if !s.contains("://") {
        s = format!("http://{s}");
    }
    s
}

fn is_bare_origin(url: &str) -> bool {
    match url.find("://") {
        Some(pos) => !url[pos + 3..].contains('/'),
        None => true,
    }
}

/// Resolve the OpenAI-compatible `/chat/completions` URL from any user base URL.
#[must_use]
pub fn resolve_chat_completions_url(raw: &str) -> String {
    let base = normalize_base_url(raw);
    if base.is_empty() {
        return base;
    }
    if base.ends_with("/chat/completions") {
        return base;
    }
    if base.ends_with("/chat") {
        return format!("{base}/completions");
    }
    if is_bare_origin(&base) {
        format!("{base}/v1/chat/completions")
    } else {
        format!("{base}/chat/completions")
    }
}

/// Resolve the OpenAI-compatible `/models` probe URL from any user base URL.
#[must_use]
pub fn resolve_models_url(raw: &str) -> String {
    let base = normalize_base_url(raw);
    if base.is_empty() {
        return base;
    }
    if let Some(stem) = base.strip_suffix("/chat/completions") {
        return format!("{stem}/models");
    }
    if let Some(stem) = base.strip_suffix("/chat") {
        return format!("{stem}/models");
    }
    if base.ends_with("/models") {
        return base;
    }
    if is_bare_origin(&base) {
        format!("{base}/v1/models")
    } else {
        format!("{base}/models")
    }
}

/// Serializable HTTP request plan handed to macOS/Android shells.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ByokHttpRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub timeout_seconds: u32,
}

/// Context passed into `build_convert_request`.
#[derive(Debug, Clone)]
pub struct ConvertRequestInput<'a> {
    /// Masked raw ASCII draft (sensitive/code spans replaced by `⟪Pn⟫`).
    pub masked_draft: &'a str,
    /// Optional masked preceding context (up to `settings.context_chars`).
    pub context_before: Option<&'a str>,
    /// Active Hime scheme label (`"形码整句"`, `"双拼"`, `"全拼"`, `"形码"`).
    pub scheme_label: &'a str,
    /// Masked live local preview produced by Hime's local decoder (critical for
    /// 形码 / 双拼 where the LLM cannot read raw key codes directly!).
    pub local_preview: Option<&'a str>,
    /// Optional Shuangpin→Full-Pinyin conversion hint for mixed segments.
    pub pinyin_hint: Option<&'a str>,
    /// Optional top alternative local candidates for homophone disambiguation.
    pub local_alternatives: &'a [String],
}

/// Context passed into `build_polish_request`.
#[derive(Debug, Clone)]
pub struct PolishRequestInput<'a> {
    pub masked_text: &'a str,
    pub context_before: Option<&'a str>,
}

/// Build the HTTP request for a Switchless Convert call.
pub fn build_convert_request(
    settings: &SwitchlessSettings,
    input: &ConvertRequestInput<'_>,
) -> Result<ByokHttpRequest, String> {
    let url = resolve_chat_completions_url(&settings.endpoint);
    if url.is_empty() {
        return Err("请先配置 BYOK API 地址".to_owned());
    }
    let model = settings.model.trim();
    if model.is_empty() {
        return Err("请先配置 BYOK 模型名称".to_owned());
    }

    let body = match settings.protocol {
        ByokProtocol::OpenAiChat => build_openai_convert_body(settings, model, input),
        ByokProtocol::UnimeTypeShortV3 => build_short_v3_convert_body(settings, model, input),
    };

    Ok(ByokHttpRequest {
        url,
        method: "POST".to_owned(),
        headers: build_headers(settings),
        body,
        timeout_seconds: settings.timeout_seconds,
    })
}

/// Build the HTTP request for an in-place Polish call.
pub fn build_polish_request(
    settings: &SwitchlessSettings,
    input: &PolishRequestInput<'_>,
) -> Result<ByokHttpRequest, String> {
    let url = resolve_chat_completions_url(&settings.endpoint);
    if url.is_empty() {
        return Err("请先配置 BYOK API 地址".to_owned());
    }
    let model = settings.model.trim();
    if model.is_empty() {
        return Err("请先配置 BYOK 模型名称".to_owned());
    }

    let mut sys = String::from(
        "You are an in-place multilingual text polisher inside an input method.\n\
         Rules:\n\
         1. Improve grammar, spelling, punctuation, and natural phrasing while preserving the original meaning and language mix.\n\
         2. Keep ALL placeholders like ⟪P0⟫, ⟪P1⟫, code identifiers, numbers, and technical terms intact and in place.\n\
         3. Do NOT translate between languages unless fixing obvious typos.\n\
         4. Output ONLY the polished text — no quotes, no markdown fences, no explanations.",
    );
    let custom = settings.polish_prompt.trim();
    if !custom.is_empty() {
        sys.push_str("\nAdditional tone/style preference: ");
        sys.push_str(custom);
    }

    let mut user = String::new();
    if let Some(ctx) = input.context_before.filter(|c| !c.trim().is_empty()) {
        user.push_str("Preceding context (read-only): ");
        user.push_str(ctx);
        user.push_str("\n\n");
    }
    user.push_str("Text to polish:\n");
    user.push_str(input.masked_text);

    let payload = json!({
        "model": model,
        "temperature": 0.2,
        "max_tokens": 512,
        "messages": [
            { "role": "system", "content": sys },
            { "role": "user", "content": user }
        ]
    });

    Ok(ByokHttpRequest {
        url,
        method: "POST".to_owned(),
        headers: build_headers(settings),
        body: payload.to_string(),
        timeout_seconds: settings.timeout_seconds,
    })
}

fn build_headers(settings: &SwitchlessSettings) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
    ];
    let key = settings.api_key.trim();
    if !key.is_empty() {
        headers.push(("Authorization".to_owned(), format!("Bearer {key}")));
    }
    headers
}

fn active_language_descriptions(settings: &SwitchlessSettings) -> String {
    let mut parts = Vec::new();
    for id in &settings.target_languages {
        if let Some(spec) = find_language(id) {
            parts.push(format!("{} ({}, input: {})", spec.id, spec.native_name, spec.input_hint));
        } else {
            parts.push(id.clone());
        }
    }
    if parts.is_empty() {
        "zh-Hans (简体中文, input: Pinyin)".to_owned()
    } else {
        parts.join("; ")
    }
}

fn build_openai_convert_body(
    settings: &SwitchlessSettings,
    model: &str,
    input: &ConvertRequestInput<'_>,
) -> String {
    let langs = active_language_descriptions(settings);
    let punct_rule = if settings.smart_punctuation {
        "Use natural target-language punctuation for converted clauses while keeping ASCII punctuation inside English, numbers (12:30), code, and placeholders."
    } else {
        "Keep half-width ASCII punctuation unchanged."
    };

    let sys = format!(
        "You are a switchless multilingual IME converter.\n\
         Active target languages: {langs}.\n\
         Rules:\n\
         1. Convert romanized/phonetic or unaccented spans into the appropriate active target language(s) (e.g. Pinyin→Chinese, Romaji→Japanese, unaccented French/German/Spanish/Vietnamese→accented native script).\n\
         2. Keep English words, technical terms, product/library names, code identifiers, numbers, and EVERY placeholder like ⟪P0⟫ verbatim without translating them.\n\
         3. When `Local IME decode` is provided (especially for Chinese 形码/双拼 where raw key codes are non-phonetic), trust those decoded Chinese characters as the ground-truth decoding for Chinese code spans, while converting any remaining English/foreign romanized spans and fixing obvious homophone/boundary ambiguities.\n\
         4. {punct_rule}\n\
         5. Output ONLY the final converted text. No quotes, no markdown, no commentary."
    );

    let mut user = String::new();
    if let Some(ctx) = input.context_before.filter(|c| !c.trim().is_empty()) {
        user.push_str("Preceding context (do NOT repeat in output): ");
        user.push_str(ctx);
        user.push('\n');
    }
    user.push_str("Input scheme: ");
    user.push_str(input.scheme_label);
    user.push('\n');
    user.push_str("Raw draft: ");
    user.push_str(input.masked_draft);
    if let Some(local) = input.local_preview.filter(|s| !s.is_empty() && *s != input.masked_draft) {
        user.push_str("\nLocal IME decode: ");
        user.push_str(local);
    }
    if let Some(py) = input.pinyin_hint.filter(|s| !s.is_empty()) {
        user.push_str("\nShuangpin→Pinyin hint: ");
        user.push_str(py);
    }
    if !input.local_alternatives.is_empty() {
        user.push_str("\nLocal alternatives: ");
        user.push_str(&input.local_alternatives.join(" | "));
    }

    json!({
        "model": model,
        "temperature": 0.0,
        "max_tokens": 512,
        "messages": [
            { "role": "system", "content": sys },
            { "role": "user", "content": user }
        ]
    })
    .to_string()
}

/// Zero-system-prompt `unimetype-convert-short-v3` protocol payload for local
/// fine-tuned `UnimeType/Transliteration` open-weight models (0.8B / 2B / 4B / 9B).
fn build_short_v3_convert_body(
    settings: &SwitchlessSettings,
    model: &str,
    input: &ConvertRequestInput<'_>,
) -> String {
    let modes: Vec<&str> = settings
        .target_languages
        .iter()
        .take(3)
        .map(|id| find_language(id).map_or(id.as_str(), |spec| spec.short_v3_mode))
        .collect();
    let mode_tag = if modes.is_empty() {
        "zh-Hans".to_owned()
    } else {
        modes.join(",")
    };

    // For Shuangpin / Xingma where local engine already decoded or converted to
    // full pinyin, feed the model the phonetic/decoded form rather than opaque
    // shape codes so open-weight transliteration models can process mixed spans.
    let effective_text = if let Some(py) = input.pinyin_hint.filter(|s| !s.is_empty()) {
        py
    } else if input.scheme_label.contains("形码") {
        input.local_preview.filter(|s| !s.is_empty()).unwrap_or(input.masked_draft)
    } else {
        input.masked_draft
    };

    let mut prompt = String::new();
    if let Some(ctx) = input.context_before.filter(|c| !c.trim().is_empty()) {
        prompt.push_str("<ctx>");
        prompt.push_str(ctx);
        prompt.push_str("</ctx>\n");
    }
    prompt.push('[');
    prompt.push_str(&mode_tag);
    prompt.push_str("] ");
    prompt.push_str(effective_text);

    // Strictly 0 system-prompt tokens + greedy decoding (temperature = 0.0).
    json!({
        "model": model,
        "temperature": 0.0,
        "max_tokens": 512,
        "messages": [
            { "role": "user", "content": prompt }
        ]
    })
    .to_string()
}

/// Parse an OpenAI-compatible HTTP JSON response body (or plain text content)
/// and sanitize `<think>` blocks, accidental code fences, or wrapping quotes.
pub fn extract_and_clean_response(raw_response: &str, original_draft: &str) -> Result<String, String> {
    let trimmed = raw_response.trim();
    if trimmed.is_empty() {
        return Err("API 返回了空响应".to_owned());
    }

    let content = if trimmed.starts_with('{') {
        match serde_json::from_str::<serde_json::Value>(trimmed) {
            Ok(val) => {
                if let Some(err) = val.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| err.as_str())
                        .unwrap_or("未知 API 错误");
                    return Err(msg.to_owned());
                }
                val.get("choices")
                    .and_then(|c| c.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|first| {
                        first
                            .get("message")
                            .and_then(|m| m.get("content"))
                            .and_then(|c| c.as_str())
                            .or_else(|| first.get("text").and_then(|t| t.as_str()))
                    })
                    .or_else(|| val.get("output").and_then(|v| v.as_str()))
                    .or_else(|| val.get("text").and_then(|v| v.as_str()))
                    .ok_or_else(|| "API 响应中缺少 choices[0].message.content".to_owned())?
                    .to_owned()
            }
            Err(_) => trimmed.to_owned(),
        }
    } else {
        trimmed.to_owned()
    };

    let cleaned = sanitize_llm_text(&content, original_draft);
    if cleaned.is_empty() {
        return Err("模型返回了空结果".to_owned());
    }
    Ok(cleaned)
}

fn sanitize_llm_text(text: &str, original_draft: &str) -> String {
    // 1. Strip `<think>...</think>` reasoning blocks emitted by thinking models.
    let mut s = strip_think_blocks(text);
    s = s.trim().to_owned();

    // 2. Strip outer markdown code fence if the original draft didn't use one.
    if !original_draft.contains("```") && s.starts_with("```") && s.ends_with("```") && s.len() >= 6 {
        let inner = &s[3..s.len() - 3];
        let inner = match inner.find('\n') {
            Some(nl) => &inner[nl + 1..],
            None => inner,
        };
        s = inner.trim().to_owned();
    }

    // 3. Strip wrapping quotes if the original draft was not quoted.
    if s.len() >= 2 {
        let orig_trimmed = original_draft.trim();
        for (open, close) in [('"', '"'), ('\'', '\''), ('「', '」'), ('“', '”')] {
            if s.starts_with(open)
                && s.ends_with(close)
                && !(orig_trimmed.starts_with(open) && orig_trimmed.ends_with(close))
            {
                let open_len = open.len_utf8();
                let close_len = close.len_utf8();
                if s.len() > open_len + close_len {
                    s = s[open_len..s.len() - close_len].trim().to_owned();
                }
            }
        }
    }

    s
}

fn strip_think_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<think>") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + "<think>".len()..];
        if let Some(end) = after_open.find("</think>") {
            rest = &after_open[end + "</think>".len()..];
        } else {
            // Unclosed think block — stop appending reasoning text.
            return out;
        }
    }
    out.push_str(rest);
    out
}
