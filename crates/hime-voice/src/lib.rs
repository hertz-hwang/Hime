//! Hime Voice Input Engine (`hime-voice`).
//!
//! Owns all voice dictation configuration, local GGUF speech model catalog &
//! verification, Silero VAD + `transcribe-cpp` inference, text post-processing
//! pipeline, retained history & audio archive, procedural sound feedback, and
//! the 240 Hz WaveMatrix HUD physics state machine.

pub mod audio;
pub mod engine;
pub mod history;
pub mod hud;
pub mod models;
pub mod settings;
pub mod text;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::audio::{decode_wav_i16, resample_mono, synthesize_cue_wav, SoundCue, TARGET_SAMPLE_RATE};
use crate::engine::{SpeechEngine, StreamPartial, TranscribeParams};
use crate::history::{HistoryEntry, HistoryKind, HistoryStore, NewHistoryEntry};
use crate::hud::{HudEvent, HudFrame, WaveMatrixEngine};
use crate::models::{
    build_models_snapshot, find_catalog, register_custom_model, remove_model, resolve_model_path,
    verify_artifact, APPLE_SPEECH_ID, SILERO_VAD_ARTIFACT,
};
use crate::settings::{SoundTheme, VocabularyEntry, VoiceSettings};
use crate::text::{
    apply_continuation_join, build_bias_terms, build_context_prompt, effective_vocabulary_entries,
    export_vocabulary_csv, import_vocabulary_csv, process_transcript, select_mode, AppContext,
    ProcessedOutput,
};

/// Resolve `<config_dir>/voice` (falling back to a temp directory only when
/// no config root exists at all).
pub fn voice_dir() -> PathBuf {
    hime_core::config_dir()
        .unwrap_or_else(|| std::env::temp_dir().join("hime"))
        .join("voice")
}

pub fn voice_models_dir(root: &Path) -> PathBuf {
    root.join("models")
}

pub fn voice_recordings_dir(root: &Path) -> PathBuf {
    root.join("recordings")
}

pub fn voice_settings_path(root: &Path) -> PathBuf {
    root.join("settings.json")
}

pub fn voice_history_path(root: &Path) -> PathBuf {
    root.join("history.json")
}

pub fn voice_usage_path(root: &Path) -> PathBuf {
    root.join("usage.json")
}

/// Complete response from `transcribe_pcm` / `finalize_external_transcript`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DictationOutcome {
    pub ok: bool,
    pub speech_detected: bool,
    pub raw_text: String,
    pub final_text: String,
    pub insert_text: String,
    pub mode_id: String,
    pub mode_name: String,
    pub applied_steps: Vec<String>,
    pub model_name: String,
    pub language: String,
    pub audio_ms: u64,
    pub inference_ms: u64,
    pub processing_ms: u64,
    pub total_ms: u64,
    pub entry: Option<HistoryEntry>,
    pub error: Option<String>,
}

/// Stateful host coordinating all voice subsystems behind a single mutex in FFI.
pub struct VoiceHost {
    root: PathBuf,
    pub settings: VoiceSettings,
    pub history: HistoryStore,
    pub engine: SpeechEngine,
    pub hud: WaveMatrixEngine,
    last_insert_at: Option<Instant>,
    last_insert_char: Option<char>,
    active_context: AppContext,
    active_language: String,
    active_model_id: String,
}

impl VoiceHost {
    pub fn open_default() -> Self {
        Self::open_at(voice_dir())
    }

    pub fn open_at(root: PathBuf) -> Self {
        let _ = fs::create_dir_all(voice_models_dir(&root));
        let _ = fs::create_dir_all(voice_recordings_dir(&root));
        let settings = VoiceSettings::load(&voice_settings_path(&root));
        let history = HistoryStore::load(
            voice_history_path(&root),
            voice_usage_path(&root),
            voice_recordings_dir(&root),
        );
        let mut hud = WaveMatrixEngine::new();
        hud.set_processing_style(settings.hud_processing_style);
        let active_language = settings.selection.language.clone();
        let active_model_id = settings.selection.model.clone();
        Self {
            root,
            settings,
            history,
            engine: SpeechEngine::new(),
            hud,
            last_insert_at: None,
            last_insert_char: None,
            active_context: AppContext::default(),
            active_language,
            active_model_id,
        }
    }

    pub fn models_dir(&self) -> PathBuf {
        voice_models_dir(&self.root)
    }

    fn resolve_selection(&self, context: &AppContext) -> (String, String) {
        let mode = select_mode(&self.settings, context);
        if let Some(speech) = &mode.speech {
            (speech.model.clone(), speech.language.clone())
        } else {
            (
                self.settings.selection.model.clone(),
                self.settings.selection.language.clone(),
            )
        }
    }

    fn build_transcribe_params(&self, context: &AppContext, override_model: Option<(&str, &str)>) -> Result<TranscribeParams, String> {
        let (model_id, language) = match override_model {
            Some((m, l)) => (m.to_owned(), l.to_owned()),
            None => self.resolve_selection(context),
        };
        let models_dir = self.models_dir();
        let model_path = resolve_model_path(&models_dir, &model_id)
            .ok_or_else(|| format!("未找到模型路径：{model_id}"))?;
        let mode = select_mode(&self.settings, context);
        let entries = effective_vocabulary_entries(&self.settings, mode, &context.screen_terms);
        let context_prompt = build_context_prompt(&entries, self.settings.vocabulary_boost);
        let vocabulary_terms = build_bias_terms(&entries, self.settings.vocabulary_boost);

        Ok(TranscribeParams {
            model_id,
            model_path,
            language,
            device: self.settings.compute_device,
            context_prompt,
            vocabulary_terms,
            vocabulary_boost: self.settings.vocabulary_boost,
            models_dir,
        })
    }

    /// Begin an optional live streaming session before PCM chunks arrive.
    pub fn stream_begin(&mut self, context: AppContext) -> Result<bool, String> {
        self.active_context = context.clone();
        let (model_id, language) = self.resolve_selection(&context);
        self.active_model_id = model_id.clone();
        self.active_language = language;
        if model_id == APPLE_SPEECH_ID {
            return Ok(false);
        }
        let params = self.build_transcribe_params(&context, None)?;
        self.engine.stream_begin(&params)
    }

    /// Feed a live PCM chunk (arbitrary device sample rate) into the streaming engine.
    pub fn stream_feed_pcm(&mut self, samples: &[f32], sample_rate: u32) -> StreamPartial {
        let pcm_16k = resample_mono(samples, sample_rate, TARGET_SAMPLE_RATE);
        let Ok(params) = self.build_transcribe_params(&self.active_context, None) else {
            return StreamPartial::default();
        };
        self.engine.stream_feed(&pcm_16k, &params)
    }

    /// Transcribe a finished PCM recording (arbitrary sample rate), run the full
    /// post-processing pipeline, save to history, and compute continuation join.
    pub fn transcribe_pcm(
        &mut self,
        samples: &[f32],
        sample_rate: u32,
        context: AppContext,
        raw_mode: bool,
    ) -> DictationOutcome {
        let total_started = Instant::now();
        self.engine.stream_cancel();

        let pcm_16k = resample_mono(samples, sample_rate, TARGET_SAMPLE_RATE);
        let audio_ms = ((pcm_16k.len() as u64) * 1000) / u64::from(TARGET_SAMPLE_RATE);
        let (model_id, language) = self.resolve_selection(&context);
        let model_display = model_display_name(&self.models_dir(), &model_id);

        let params = match self.build_transcribe_params(&context, Some((&model_id, &language))) {
            Ok(p) => p,
            Err(err) => {
                return DictationOutcome {
                    ok: false,
                    speech_detected: false,
                    raw_text: String::new(),
                    final_text: String::new(),
                    insert_text: String::new(),
                    mode_id: String::new(),
                    mode_name: String::new(),
                    applied_steps: Vec::new(),
                    model_name: model_display,
                    language,
                    audio_ms,
                    inference_ms: 0,
                    processing_ms: 0,
                    total_ms: total_started.elapsed().as_millis() as u64,
                    entry: None,
                    error: Some(err),
                };
            }
        };

        let transcription = match self.engine.transcribe_offline(&pcm_16k, &params) {
            Ok(res) => res,
            Err(err) => {
                return DictationOutcome {
                    ok: false,
                    speech_detected: false,
                    raw_text: String::new(),
                    final_text: String::new(),
                    insert_text: String::new(),
                    mode_id: String::new(),
                    mode_name: String::new(),
                    applied_steps: Vec::new(),
                    model_name: model_display,
                    language,
                    audio_ms,
                    inference_ms: 0,
                    processing_ms: 0,
                    total_ms: total_started.elapsed().as_millis() as u64,
                    entry: None,
                    error: Some(err),
                };
            }
        };

        if !transcription.speech_detected || transcription.text.trim().is_empty() {
            return DictationOutcome {
                ok: true,
                speech_detected: false,
                raw_text: String::new(),
                final_text: String::new(),
                insert_text: String::new(),
                mode_id: String::new(),
                mode_name: String::new(),
                applied_steps: Vec::new(),
                model_name: model_display,
                language,
                audio_ms,
                inference_ms: transcription.inference_ms,
                processing_ms: 0,
                total_ms: total_started.elapsed().as_millis() as u64,
                entry: None,
                error: None,
            };
        }

        let effective_lang = transcription
            .detected_language
            .clone()
            .unwrap_or_else(|| language.clone());
        self.finalize_transcript(
            &transcription.text,
            &context,
            raw_mode,
            &model_display,
            &effective_lang,
            audio_ms,
            transcription.inference_ms,
            total_started,
            Some(&pcm_16k),
        )
    }

    /// Run post-processing, continuation join, and history recording on a text
    /// transcript obtained from an external recognizer (such as macOS Apple Speech).
    #[allow(clippy::too_many_arguments)]
    pub fn finalize_transcript(
        &mut self,
        raw_text: &str,
        context: &AppContext,
        raw_mode: bool,
        model_display: &str,
        language: &str,
        audio_ms: u64,
        inference_ms: u64,
        total_started: Instant,
        pcm_16k: Option<&[f32]>,
    ) -> DictationOutcome {
        let proc_started = Instant::now();
        let processed: ProcessedOutput =
            process_transcript(raw_text, &self.settings, context, language, raw_mode);
        let processing_ms = proc_started.elapsed().as_millis() as u64;
        let total_ms = total_started.elapsed().as_millis() as u64;

        if processed.final_text.trim().is_empty() {
            return DictationOutcome {
                ok: true,
                speech_detected: false,
                raw_text: processed.raw_text,
                final_text: String::new(),
                insert_text: String::new(),
                mode_id: processed.mode_id,
                mode_name: processed.mode_name,
                applied_steps: processed.applied_steps,
                model_name: model_display.to_owned(),
                language: language.to_owned(),
                audio_ms,
                inference_ms,
                processing_ms,
                total_ms,
                entry: None,
                error: None,
            };
        }

        // Continuation join when a second dictation lands within 8 seconds.
        let prev_char = self
            .last_insert_at
            .filter(|t| t.elapsed().as_secs() <= 8)
            .and(self.last_insert_char);
        let insert_text =
            apply_continuation_join(prev_char, &processed.final_text, self.settings.cjk_spacing);
        self.last_insert_at = Some(Instant::now());
        self.last_insert_char = insert_text.chars().next_back();

        let entry = self.history.record(
            NewHistoryEntry {
                kind: if raw_mode {
                    HistoryKind::Raw
                } else {
                    HistoryKind::Dictation
                },
                raw_text: processed.raw_text.clone(),
                final_text: processed.final_text.clone(),
                application: context.app_name.clone(),
                mode_name: Some(processed.mode_name.clone()),
                processing_ms,
                audio_ms,
                inference_ms,
                total_ms,
                model: Some(model_display.to_owned()),
                language: Some(language.to_owned()),
            },
            self.settings.history_retention,
            self.settings.keep_recordings,
            pcm_16k,
        );

        DictationOutcome {
            ok: true,
            speech_detected: true,
            raw_text: processed.raw_text,
            final_text: processed.final_text,
            insert_text,
            mode_id: processed.mode_id,
            mode_name: processed.mode_name,
            applied_steps: processed.applied_steps,
            model_name: model_display.to_owned(),
            language: language.to_owned(),
            audio_ms,
            inference_ms,
            processing_ms,
            total_ms,
            entry,
            error: None,
        }
    }

    /// Re-transcribe a saved history recording using any installed GGUF model.
    pub fn retranscribe_history_entry(
        &mut self,
        id: u64,
        model_id: &str,
        language: &str,
    ) -> Result<HistoryEntry, String> {
        let wav_path = self.history.recording_path(id);
        let wav_bytes = fs::read(&wav_path)
            .map_err(|_| "该条历史记录未保存录音文件，无法重新转写".to_owned())?;
        let (pcm, sr) = decode_wav_i16(&wav_bytes)
            .map_err(|e| format!("读取录音文件失败：{e}"))?;
        let pcm_16k = resample_mono(&pcm, sr, TARGET_SAMPLE_RATE);

        let existing_app = self
            .history
            .entry(id)
            .and_then(|e| e.application.clone());
        let ctx = AppContext {
            app_name: existing_app,
            ..AppContext::default()
        };
        let params = self.build_transcribe_params(&ctx, Some((model_id, language)))?;
        let result = self.engine.transcribe_offline(&pcm_16k, &params)?;
        let eff_lang = result
            .detected_language
            .clone()
            .unwrap_or_else(|| language.to_owned());
        let processed = process_transcript(&result.text, &self.settings, &ctx, &eff_lang, false);
        let model_name = model_display_name(&self.models_dir(), model_id);
        self.history
            .apply_retranscription(
                id,
                processed.raw_text,
                processed.final_text,
                model_name,
                Some(eff_lang),
                result.inference_ms,
            )
            .ok_or_else(|| "找不到对应的历史记录".to_owned())
    }

    /// Handle one HUD event or advance the WaveMatrix simulation by `dt` seconds.
    pub fn step_hud(&mut self, dt: f32) -> HudFrame {
        self.hud.step(dt)
    }

    /// Execute one JSON-tagged RPC command (matching `hime_practice` conventions).
    pub fn dispatch_json(&mut self, request: &str) -> String {
        let val: Value = match serde_json::from_str(request) {
            Ok(v) => v,
            Err(e) => return json!({ "ok": false, "error": format!("invalid json: {e}") }).to_string(),
        };
        let op = val.get("op").and_then(Value::as_str).unwrap_or("");
        let resp = match op {
            "get_settings" => json!({
                "ok": true,
                "settings": self.settings,
                "voice_dir": self.root.to_string_lossy(),
                "settings_path": voice_settings_path(&self.root).to_string_lossy(),
            }),
            "set_settings" => {
                let raw = val.get("settings").cloned().unwrap_or(Value::Null);
                match serde_json::from_value::<VoiceSettings>(raw) {
                    Ok(mut next) => {
                        next.sanitize();
                        self.hud.set_processing_style(next.hud_processing_style);
                        if next.history_retention != self.settings.history_retention {
                            self.history
                                .prune(next.history_retention, history::now_unix_ms());
                        }
                        self.settings = next;
                        let saved = self.settings.save(&voice_settings_path(&self.root));
                        match saved {
                            Ok(()) => json!({ "ok": true, "settings": self.settings }),
                            Err(e) => json!({ "ok": false, "error": e.to_string() }),
                        }
                    }
                    Err(e) => json!({ "ok": false, "error": format!("invalid settings: {e}") }),
                }
            }
            "list_models" => {
                let lang = val
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.language);
                let snap = build_models_snapshot(
                    &self.models_dir(),
                    &self.settings.hf_endpoint,
                    &self.settings.selection.model,
                    lang,
                );
                json!({ "ok": true, "models": snap })
            }
            "verify_model" => {
                let id = val.get("id").and_then(Value::as_str).unwrap_or("");
                let result = if id == SILERO_VAD_ARTIFACT.id {
                    let path = models::vad_model_path(&self.models_dir());
                    verify_artifact(&path, SILERO_VAD_ARTIFACT.sha256)
                } else if let Some(cat) = find_catalog(id) {
                    let path = self.models_dir().join(cat.local_name());
                    verify_artifact(&path, cat.sha256)
                } else {
                    Ok(true)
                };
                match result {
                    Ok(valid) => json!({ "ok": true, "valid": valid }),
                    Err(e) => json!({ "ok": false, "valid": false, "error": e.to_string() }),
                }
            }
            "register_custom_model" => {
                let path_str = val.get("path").and_then(Value::as_str).unwrap_or("");
                let name = val.get("name").and_then(Value::as_str);
                let path = Path::new(path_str);
                match SpeechEngine::probe_model_file(path) {
                    Ok(probed) => match register_custom_model(
                        &self.models_dir(),
                        path,
                        name,
                        &probed.architecture,
                        &probed.variant,
                        probed.streams,
                        probed.supports_auto,
                        probed.languages,
                    ) {
                        Ok(entry) => json!({ "ok": true, "model": entry }),
                        Err(e) => json!({ "ok": false, "error": e.to_string() }),
                    },
                    Err(err) => json!({ "ok": false, "error": err }),
                }
            }
            "remove_model" => {
                let id = val.get("id").and_then(Value::as_str).unwrap_or("");
                if self.engine.status().loaded_model_id.as_deref() == Some(id) {
                    self.engine.unload();
                }
                match remove_model(&self.models_dir(), id) {
                    Ok(removed) => json!({ "ok": true, "removed": removed }),
                    Err(e) => json!({ "ok": false, "error": e.to_string() }),
                }
            }
            "prepare_model" => {
                let model_id = val
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.model)
                    .to_owned();
                if model_id == APPLE_SPEECH_ID {
                    json!({ "ok": true, "status": self.engine.status() })
                } else if let Some(path) = resolve_model_path(&self.models_dir(), &model_id) {
                    let models_dir = self.models_dir();
                    match self.engine.ensure_loaded(
                        &model_id,
                        &path,
                        self.settings.compute_device,
                        &models_dir,
                    ) {
                        Ok(()) => json!({ "ok": true, "status": self.engine.status() }),
                        Err(err) => json!({ "ok": false, "error": err, "status": self.engine.status() }),
                    }
                } else {
                    json!({ "ok": false, "error": "未知的语音模型" })
                }
            }
            "unload_model" => {
                self.engine.unload();
                json!({ "ok": true, "status": self.engine.status() })
            }
            "engine_status" => json!({ "ok": true, "status": self.engine.status() }),
            "cancel_inflight" => {
                self.engine.cancel_inflight();
                self.engine.stream_cancel();
                json!({ "ok": true })
            }
            "stream_begin" => {
                let ctx: AppContext = val
                    .get("context")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                match self.stream_begin(ctx) {
                    Ok(streaming) => json!({ "ok": true, "streaming": streaming }),
                    Err(err) => json!({ "ok": false, "streaming": false, "error": err }),
                }
            }
            "stream_cancel" => {
                self.engine.stream_cancel();
                json!({ "ok": true })
            }
            "process_text" => {
                let text = val.get("text").and_then(Value::as_str).unwrap_or("");
                let language = val
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.language);
                let raw_mode = val.get("raw").and_then(Value::as_bool).unwrap_or(false);
                let ctx: AppContext = val
                    .get("context")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let out = process_transcript(text, &self.settings, &ctx, language, raw_mode);
                json!({ "ok": true, "result": out })
            }
            "finalize_external_transcript" => {
                let text = val.get("text").and_then(Value::as_str).unwrap_or("");
                let language = val
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.language)
                    .to_owned();
                let model_name = val
                    .get("model_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Apple 系统语音识别")
                    .to_owned();
                let audio_ms = val.get("audio_ms").and_then(Value::as_u64).unwrap_or(0);
                let inference_ms = val.get("inference_ms").and_then(Value::as_u64).unwrap_or(0);
                let raw_mode = val.get("raw").and_then(Value::as_bool).unwrap_or(false);
                let ctx: AppContext = val
                    .get("context")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let outcome = self.finalize_transcript(
                    text,
                    &ctx,
                    raw_mode,
                    &model_name,
                    &language,
                    audio_ms,
                    inference_ms,
                    Instant::now(),
                    None,
                );
                json!({ "ok": outcome.ok, "outcome": outcome })
            }
            "history_query" => {
                let query = val.get("query").and_then(Value::as_str).unwrap_or("");
                let limit = val.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
                let entries = self.history.search(query, limit);
                json!({ "ok": true, "entries": entries })
            }
            "history_delete" => {
                let id = val.get("id").and_then(Value::as_u64).unwrap_or(0);
                let deleted = self.history.delete(id);
                json!({ "ok": true, "deleted": deleted })
            }
            "history_clear" => {
                self.history.clear_all();
                json!({ "ok": true })
            }
            "history_stats" => {
                let stats = self.history.stats(self.settings.typing_wpm);
                json!({ "ok": true, "stats": stats })
            }
            "history_last_paste" => json!({
                "ok": true,
                "text": self.history.last_paste_text(),
            }),
            "history_recording_path" => {
                let id = val.get("id").and_then(Value::as_u64).unwrap_or(0);
                let path = self.history.recording_path(id);
                let exists = path.is_file();
                json!({
                    "ok": true,
                    "exists": exists,
                    "path": path.to_string_lossy(),
                })
            }
            "history_restore_version" => {
                let id = val.get("id").and_then(Value::as_u64).unwrap_or(0);
                let index = val.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                match self.history.restore_version(id, index) {
                    Some(entry) => json!({ "ok": true, "entry": entry }),
                    None => json!({ "ok": false, "error": "版本索引无效" }),
                }
            }
            "retranscribe_entry" => {
                let id = val.get("id").and_then(Value::as_u64).unwrap_or(0);
                let model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.model)
                    .to_owned();
                let language = val
                    .get("language")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.settings.selection.language)
                    .to_owned();
                match self.retranscribe_history_entry(id, &model, &language) {
                    Ok(entry) => json!({ "ok": true, "entry": entry }),
                    Err(err) => json!({ "ok": false, "error": err }),
                }
            }
            "hud_event" => match serde_json::from_value::<HudEvent>(val) {
                Ok(ev) => {
                    self.hud.handle(ev);
                    let frame = self.hud.step(0.0);
                    json!({ "ok": true, "frame": frame })
                }
                Err(e) => json!({ "ok": false, "error": format!("invalid hud event: {e}") }),
            },
            "sound_wav_file" => {
                let theme_id = val
                    .get("theme")
                    .and_then(Value::as_str)
                    .unwrap_or(self.settings.sound_theme.id());
                let cue_str = val.get("cue").and_then(Value::as_str).unwrap_or("start");
                let theme = SoundTheme::from_id(theme_id);
                let Some(cue) = SoundCue::from_str(cue_str) else {
                    return json!({ "ok": false, "error": "unknown sound cue" }).to_string();
                };
                let sounds_dir = self.root.join("sounds");
                let _ = fs::create_dir_all(&sounds_dir);
                let file_path = sounds_dir.join(format!("{}_{}.wav", theme.id(), cue_str));
                if !file_path.is_file() {
                    let wav = synthesize_cue_wav(theme, cue);
                    let _ = fs::write(&file_path, &wav);
                }
                json!({ "ok": true, "path": file_path.to_string_lossy() })
            }
            "vocabulary_export_csv" => json!({
                "ok": true,
                "csv": export_vocabulary_csv(&self.settings.vocabulary),
            }),
            "vocabulary_import_csv" => {
                let csv = val.get("csv").and_then(Value::as_str).unwrap_or("");
                let imported = import_vocabulary_csv(csv);
                let mut added = 0usize;
                for entry in imported {
                    if !self
                        .settings
                        .vocabulary
                        .iter()
                        .any(|e| e.term.eq_ignore_ascii_case(&entry.term))
                    {
                        self.settings.vocabulary.push(entry);
                        added += 1;
                    }
                }
                self.settings.sanitize();
                let _ = self.settings.save(&voice_settings_path(&self.root));
                json!({ "ok": true, "added": added, "vocabulary": self.settings.vocabulary })
            }
            "learn_correction" => {
                let wrong = val.get("wrong").and_then(Value::as_str).unwrap_or("").trim();
                let right = val.get("right").and_then(Value::as_str).unwrap_or("").trim();
                if self.settings.learn_from_corrections && !right.is_empty() && wrong != right {
                    if let Some(existing) = self
                        .settings
                        .vocabulary
                        .iter_mut()
                        .find(|e| e.term.eq_ignore_ascii_case(right))
                    {
                        if !wrong.is_empty()
                            && !existing
                                .sounds_like
                                .iter()
                                .any(|s| s.eq_ignore_ascii_case(wrong))
                        {
                            existing.sounds_like.push(wrong.to_owned());
                        }
                    } else {
                        let sounds_like = if wrong.is_empty() {
                            Vec::new()
                        } else {
                            vec![wrong.to_owned()]
                        };
                        self.settings.vocabulary.push(VocabularyEntry {
                            term: right.to_owned(),
                            sounds_like,
                        });
                    }
                    self.settings.sanitize();
                    let _ = self.settings.save(&voice_settings_path(&self.root));
                    json!({ "ok": true, "learned": true, "vocabulary": self.settings.vocabulary })
                } else {
                    json!({ "ok": true, "learned": false })
                }
            }
            _ => json!({ "ok": false, "error": format!("unknown op: {op}") }),
        };
        resp.to_string()
    }
}

fn model_display_name(models_dir: &Path, model_id: &str) -> String {
    if model_id == APPLE_SPEECH_ID {
        return "Apple 系统语音识别".to_owned();
    }
    if let Some(cat) = find_catalog(model_id) {
        return cat.name.to_owned();
    }
    models::load_custom_models(models_dir)
        .into_iter()
        .find(|m| m.id == model_id)
        .map(|m| m.name)
        .unwrap_or_else(|| model_id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_host_dispatch_roundtrip() {
        let dir = std::env::temp_dir().join(format!("hime-voice-host-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut host = VoiceHost::open_at(dir.clone());

        let s: Value = serde_json::from_str(&host.dispatch_json(r#"{"op":"get_settings"}"#)).unwrap();
        assert_eq!(s["ok"], true);
        assert_eq!(s["settings"]["selection"]["model"], "qwen3_asr_0_6b");

        let m: Value = serde_json::from_str(&host.dispatch_json(r#"{"op":"list_models"}"#)).unwrap();
        assert_eq!(m["ok"], true);
        assert!(m["models"]["models"].as_array().unwrap().len() >= 15);

        let p: Value = serde_json::from_str(
            &host.dispatch_json(r#"{"op":"process_text","text":"Um, 你好世界 3.5。谢谢观看","language":"zh"}"#),
        )
        .unwrap();
        assert_eq!(p["ok"], true);
        assert_eq!(p["result"]["final_text"], "Um, 你好世界 3.5。");

        let ext: Value = serde_json::from_str(
            &host.dispatch_json(r#"{"op":"finalize_external_transcript","text":"测试语音输入","language":"zh","audio_ms":1200}"#),
        )
        .unwrap();
        assert_eq!(ext["ok"], true);
        assert_eq!(ext["outcome"]["final_text"], "测试语音输入");

        let last: Value = serde_json::from_str(&host.dispatch_json(r#"{"op":"history_last_paste"}"#)).unwrap();
        assert_eq!(last["text"], "测试语音输入");

        let snd: Value = serde_json::from_str(&host.dispatch_json(r#"{"op":"sound_wav_file","theme":"wood","cue":"start"}"#)).unwrap();
        assert_eq!(snd["ok"], true);
        assert!(Path::new(snd["path"].as_str().unwrap()).is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
