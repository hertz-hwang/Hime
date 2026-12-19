//! Local on-device GGUF speech-to-text and Silero VAD engine powered by
//! `transcribe-cpp` (ggml + Metal GPU / CPU).
//!
//! When the `native-asr` feature is enabled, models are memory-mapped and run
//! synchronously on the caller's worker thread (no async runtime). When built
//! without `native-asr`, stub methods allow pure-Rust unit tests to run
//! instantaneously without linking C++/Metal.

use std::path::{Path, PathBuf};
#[cfg(feature = "native-asr")]
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::audio::has_acoustic_activity;
#[cfg(feature = "native-asr")]
use crate::audio::TARGET_SAMPLE_RATE;
#[cfg(feature = "native-asr")]
use crate::models::{find_catalog, vad_model_path, VocabularyMode};
use crate::settings::{ComputeDevice, VocabularyBoost};

/// Live streaming partial text returned while speaking.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct StreamPartial {
    pub committed: String,
    pub tentative: String,
    pub full: String,
    pub active: bool,
}

/// Output of one local transcription run.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct TranscriptionResult {
    pub text: String,
    pub detected_language: Option<String>,
    pub speech_detected: bool,
    pub inference_ms: u64,
    pub backend: String,
}

/// Probed metadata of a local GGUF / GGML file for custom model import.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProbedModel {
    pub architecture: String,
    pub variant: String,
    pub streams: bool,
    pub supports_auto: bool,
    pub languages: Vec<String>,
}

/// Runtime engine status snapshot reported to the UI.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub native_asr_available: bool,
    pub loaded_model_id: Option<String>,
    pub loaded_model_path: Option<String>,
    pub backend: String,
    pub supports_streaming: bool,
    pub vad_loaded: bool,
    pub last_load_ms: u64,
    pub last_error: Option<String>,
}

/// Parameters controlling one transcription or streaming session.
#[derive(Clone, Debug, Default)]
pub struct TranscribeParams {
    pub model_id: String,
    pub model_path: PathBuf,
    pub language: String,
    pub device: ComputeDevice,
    pub context_prompt: Option<String>,
    pub vocabulary_terms: Vec<String>,
    pub vocabulary_boost: VocabularyBoost,
    pub models_dir: PathBuf,
}

#[cfg(feature = "native-asr")]
mod native {
    use super::*;
    use std::sync::OnceLock;
    use transcribe_cpp::{
        Backend, BackendMask, CancelToken, DeviceType, Model, ModelOptions, Role, RunOptions,
        Session, Stream, StreamOptions, TimestampKind, VadOptions, VadSession,
    };

    static BACKEND_INIT: OnceLock<Result<String, String>> = OnceLock::new();

    fn ensure_backends(device: ComputeDevice) -> Result<String, String> {
        BACKEND_INIT
            .get_or_init(|| {
                transcribe_cpp::disable_logging();
                if device == ComputeDevice::Cpu {
                    transcribe_cpp::init_backends_with(
                        None::<&Path>,
                        BackendMask::for_backend(Backend::Cpu),
                    )
                    .map_err(|e| format!("failed to initialize CPU speech backend: {e}"))?;
                    Ok("CPU".to_owned())
                } else {
                    transcribe_cpp::init_backends_default()
                        .map_err(|e| format!("failed to initialize speech backends: {e}"))?;
                    let has_gpu = transcribe_cpp::devices()
                        .into_iter()
                        .any(|d| matches!(d.device_type, DeviceType::Gpu | DeviceType::Igpu));
                    Ok(if has_gpu { "Metal GPU".to_owned() } else { "CPU".to_owned() })
                }
            })
            .clone()
    }

    pub struct SpeechEngine {
        loaded_id: Option<String>,
        loaded_path: Option<PathBuf>,
        loaded_device: ComputeDevice,
        model: Option<Model>,
        session: Option<Session>,
        vad_path: Option<PathBuf>,
        vad_session: Option<VadSession>,
        backend_label: String,
        supports_streaming: bool,
        last_load_ms: u64,
        last_error: Option<String>,
        cancel_token: Option<CancelToken>,
        active_stream_buf: Vec<f32>,
        streaming_active: bool,
        streaming_last_partial: StreamPartial,
    }

    impl Default for SpeechEngine {
        fn default() -> Self {
            Self::new()
        }
    }

    impl SpeechEngine {
        pub fn new() -> Self {
            Self {
                loaded_id: None,
                loaded_path: None,
                loaded_device: ComputeDevice::Auto,
                model: None,
                session: None,
                vad_path: None,
                vad_session: None,
                backend_label: "未加载".to_owned(),
                supports_streaming: false,
                last_load_ms: 0,
                last_error: None,
                cancel_token: None,
                active_stream_buf: Vec::new(),
                streaming_active: false,
                streaming_last_partial: StreamPartial::default(),
            }
        }

        pub fn status(&self) -> EngineStatus {
            EngineStatus {
                native_asr_available: true,
                loaded_model_id: self.loaded_id.clone(),
                loaded_model_path: self
                    .loaded_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
                backend: self.backend_label.clone(),
                supports_streaming: self.supports_streaming,
                vad_loaded: self.vad_session.is_some(),
                last_load_ms: self.last_load_ms,
                last_error: self.last_error.clone(),
            }
        }

        pub fn unload(&mut self) {
            self.streaming_active = false;
            self.active_stream_buf.clear();
            self.session = None;
            self.model = None;
            self.loaded_id = None;
            self.loaded_path = None;
            self.supports_streaming = false;
            self.backend_label = "未加载".to_owned();
        }

        pub fn cancel_inflight(&self) {
            if let Some(tok) = &self.cancel_token {
                tok.cancel();
            }
        }

        pub fn ensure_loaded(
            &mut self,
            model_id: &str,
            model_path: &Path,
            device: ComputeDevice,
            models_dir: &Path,
        ) -> Result<(), String> {
            self.maybe_load_vad(models_dir);

            if self.loaded_id.as_deref() == Some(model_id)
                && self.loaded_path.as_deref() == Some(model_path)
                && self.loaded_device == device
                && self.session.is_some()
            {
                return Ok(());
            }
            if !model_path.is_file() {
                let err = format!("模型文件不存在：{}", model_path.display());
                self.last_error = Some(err.clone());
                return Err(err);
            }

            let backend_hint = ensure_backends(device)?;
            let started = Instant::now();
            self.unload();

            let backend = match device {
                ComputeDevice::Auto => Backend::Auto,
                ComputeDevice::Gpu => Backend::Metal,
                ComputeDevice::Cpu => Backend::Cpu,
            };
            let opts = ModelOptions {
                backend,
                ..ModelOptions::default()
            };
            let model = Model::load_with(model_path, &opts).map_err(|e| {
                let msg = format!("加载语音模型失败：{e}");
                self.last_error = Some(msg.clone());
                msg
            })?;
            let session = model.session().map_err(|e| {
                let msg = format!("初始化语音推理会话失败：{e}");
                self.last_error = Some(msg.clone());
                msg
            })?;

            let caps = model.capabilities().ok();
            let supports_streaming = caps
                .as_ref()
                .is_some_and(|c| c.supports_streaming)
                || find_catalog(model_id).is_some_and(|c| c.streams);

            let backend_name = format!("{:?}", model.backend());
            self.backend_label = if backend_name.is_empty() {
                backend_hint
            } else {
                backend_name
            };
            self.model = Some(model);
            self.session = Some(session);
            self.loaded_id = Some(model_id.to_owned());
            self.loaded_path = Some(model_path.to_path_buf());
            self.loaded_device = device;
            self.supports_streaming = supports_streaming;
            self.last_load_ms = started.elapsed().as_millis() as u64;
            self.last_error = None;
            Ok(())
        }

        fn maybe_load_vad(&mut self, models_dir: &Path) {
            let path = vad_model_path(models_dir);
            if !path.is_file() {
                return;
            }
            if self.vad_path.as_deref() == Some(path.as_path()) && self.vad_session.is_some() {
                return;
            }
            if ensure_backends(ComputeDevice::Auto).is_err() {
                return;
            }
            let opts = ModelOptions {
                backend: Backend::Cpu,
                ..ModelOptions::default()
            };
            if let Ok(model) = Model::load_with(&path, &opts) {
                if let Ok(vad) = model.vad_session() {
                    self.vad_path = Some(path);
                    self.vad_session = Some(vad);
                }
            }
        }

        /// Detect speech boundaries with Silero VAD v6.2 if installed, falling
        /// back to our pure-Rust acoustic activity gate.
        fn crop_speech<'a>(&mut self, pcm_16k: &'a [f32]) -> Option<&'a [f32]> {
            if pcm_16k.is_empty() {
                return None;
            }
            if !has_acoustic_activity(pcm_16k) {
                return None;
            }
            let Some(vad) = self.vad_session.as_mut() else {
                return Some(pcm_16k);
            };
            let opts = VadOptions {
                threshold: 0.4,
                min_speech_ms: 160,
                min_silence_ms: 100,
                speech_pad_ms: 120,
                ..VadOptions::default()
            };
            match vad.run(pcm_16k, &opts) {
                Ok(res) => {
                    if res.segments.is_empty() {
                        return None;
                    }
                    let first = res
                        .segments
                        .iter()
                        .map(|s| s.start_sample.max(0) as usize)
                        .min()
                        .unwrap_or(0)
                        .min(pcm_16k.len());
                    let last = res
                        .segments
                        .iter()
                        .map(|s| s.end_sample.max(0) as usize)
                        .max()
                        .unwrap_or(pcm_16k.len())
                        .min(pcm_16k.len());
                    let margin = (TARGET_SAMPLE_RATE as usize) / 5; // 200 ms safety pad
                    let start = first.saturating_sub(margin);
                    let end = (last + margin).min(pcm_16k.len());
                    (start < end).then_some(&pcm_16k[start..end])
                }
                Err(_) => Some(pcm_16k),
            }
        }

        pub fn transcribe_offline(
            &mut self,
            pcm_16k: &[f32],
            params: &TranscribeParams,
        ) -> Result<TranscriptionResult, String> {
            self.ensure_loaded(
                &params.model_id,
                &params.model_path,
                params.device,
                &params.models_dir,
            )?;

            let Some(speech_slice) = self.crop_speech(pcm_16k) else {
                return Ok(TranscriptionResult {
                    text: String::new(),
                    detected_language: None,
                    speech_detected: false,
                    inference_ms: 0,
                    backend: self.backend_label.clone(),
                });
            };

            // Pad very short utterances (< 1.0 s) with trailing silence so encoder
            // frames have clean boundary context.
            let min_samples = TARGET_SAMPLE_RATE as usize;
            let padded;
            let input = if speech_slice.len() < min_samples {
                padded = {
                    let mut v = Vec::with_capacity(min_samples + 1600);
                    v.extend_from_slice(&[0.0; 1600]);
                    v.extend_from_slice(speech_slice);
                    v.resize(min_samples + 1600, 0.0);
                    v
                };
                padded.as_slice()
            } else {
                speech_slice
            };

            let run_opts = build_run_options(params);
            let cancel = CancelToken::new();
            self.cancel_token = Some(cancel.clone());

            let started = Instant::now();
            let session = self
                .session
                .as_mut()
                .ok_or_else(|| "语音推理会话未就绪".to_owned())?;
            session.set_cancel_token(&cancel);
            let outcome = session.run(input, &run_opts);
            session.clear_cancel_token();
            self.cancel_token = None;
            let elapsed_ms = started.elapsed().as_millis() as u64;

            let transcript = match outcome {
                Ok(t) => t,
                Err(transcribe_cpp::Error::OutputTruncated { partial: Some(t), .. })
                | Err(transcribe_cpp::Error::OutputRepetition { partial: Some(t), .. }) => *t,
                Err(transcribe_cpp::Error::Aborted { .. }) => {
                    return Ok(TranscriptionResult {
                        text: String::new(),
                        detected_language: None,
                        speech_detected: false,
                        inference_ms: elapsed_ms,
                        backend: self.backend_label.clone(),
                    });
                }
                Err(e) => {
                    let msg = format!("本地语音转写失败：{e}");
                    self.last_error = Some(msg.clone());
                    return Err(msg);
                }
            };

            Ok(TranscriptionResult {
                text: transcript.text.trim().to_owned(),
                detected_language: transcript.language,
                speech_detected: true,
                inference_ms: elapsed_ms,
                backend: self.backend_label.clone(),
            })
        }

        pub fn stream_begin(&mut self, params: &TranscribeParams) -> Result<bool, String> {
            self.ensure_loaded(
                &params.model_id,
                &params.model_path,
                params.device,
                &params.models_dir,
            )?;
            self.active_stream_buf.clear();
            self.streaming_last_partial = StreamPartial::default();
            self.streaming_active = self.supports_streaming;
            Ok(self.streaming_active)
        }

        /// Feed a live 16 kHz chunk and produce updated streaming partial text
        /// using `transcribe-cpp`'s `Session::stream` when supported.
        pub fn stream_feed(
            &mut self,
            chunk_16k: &[f32],
            params: &TranscribeParams,
        ) -> StreamPartial {
            if !self.streaming_active || chunk_16k.is_empty() {
                return self.streaming_last_partial.clone();
            }
            self.active_stream_buf.extend_from_slice(chunk_16k);
            // Only decode incrementally once we have >= 480 ms of audio and throttle
            // refreshes every ~320 ms so Metal GPU stays responsive.
            if self.active_stream_buf.len() < 7_680 {
                return self.streaming_last_partial.clone();
            }
            if let Some(session) = self.session.as_mut() {
                let run_opts = build_run_options(params);
                if let Ok(mut stream) = session.stream(&run_opts, &StreamOptions::default()) {
                    if feed_stream_chunks(&mut stream, &self.active_stream_buf).is_ok() {
                        let st = stream.text();
                        self.streaming_last_partial = StreamPartial {
                            committed: st.committed,
                            tentative: st.tentative,
                            full: st.full,
                            active: true,
                        };
                    }
                    stream.reset();
                }
            }
            self.streaming_last_partial.clone()
        }

        pub fn stream_cancel(&mut self) {
            self.streaming_active = false;
            self.active_stream_buf.clear();
            self.streaming_last_partial = StreamPartial::default();
        }

        pub fn probe_model_file(path: &Path) -> Result<ProbedModel, String> {
            ensure_backends(ComputeDevice::Cpu)?;
            let opts = ModelOptions {
                backend: Backend::Cpu,
                metadata_only: true,
                ..ModelOptions::default()
            };
            let model = Model::load_with(path, &opts)
                .map_err(|e| format!("无法解析模型文件头：{e}"))?;
            if !model.roles().contains(Role::Asr) {
                return Err("该文件不是语音识别 (ASR) 模型".to_owned());
            }
            let arch = model.arch().to_owned();
            let variant = model.variant().to_owned();
            let (streams, supports_auto, languages) = match model.capabilities() {
                Ok(caps) => (
                    caps.supports_streaming,
                    caps.supports_language_detect,
                    caps.languages,
                ),
                Err(_) => (false, true, vec!["*".to_owned()]),
            };
            Ok(ProbedModel {
                architecture: if arch.is_empty() { "unknown".to_owned() } else { arch },
                variant: if variant.is_empty() { "custom".to_owned() } else { variant },
                streams,
                supports_auto,
                languages,
            })
        }
    }

    fn feed_stream_chunks(stream: &mut Stream<'_>, pcm: &[f32]) -> transcribe_cpp::Result<()> {
        for chunk in pcm.chunks(4_000) {
            stream.feed(chunk)?;
        }
        Ok(())
    }

    fn build_run_options(params: &TranscribeParams) -> RunOptions {
        let mut opts = RunOptions {
            timestamps: TimestampKind::None,
            ..RunOptions::default()
        };
        if let Some(cat) = find_catalog(&params.model_id) {
            opts.language = cat.runtime_language_hint(&params.language).map(str::to_owned);
            match cat.vocab_mode {
                VocabularyMode::Prompt => {
                    opts.prompt = params.context_prompt.clone();
                }
                VocabularyMode::Bias => {
                    if params.vocabulary_boost != VocabularyBoost::Off {
                        opts.vocabulary = params.vocabulary_terms.clone();
                    }
                }
                VocabularyMode::None => {}
            }
        } else {
            if !params.language.is_empty() && params.language != "auto" {
                opts.language = Some(params.language.clone());
            }
            opts.prompt = params.context_prompt.clone();
            if params.vocabulary_boost != VocabularyBoost::Off {
                opts.vocabulary = params.vocabulary_terms.clone();
            }
        }
        opts
    }
}

#[cfg(not(feature = "native-asr"))]
mod stub {
    use super::*;

    #[derive(Default)]
    pub struct SpeechEngine {
        last_error: Option<String>,
    }

    impl SpeechEngine {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn status(&self) -> EngineStatus {
            EngineStatus {
                native_asr_available: false,
                backend: "Disabled".to_owned(),
                last_error: self.last_error.clone(),
                ..EngineStatus::default()
            }
        }

        pub fn unload(&mut self) {}
        pub fn cancel_inflight(&self) {}

        pub fn ensure_loaded(
            &mut self,
            _model_id: &str,
            _model_path: &Path,
            _device: ComputeDevice,
            _models_dir: &Path,
        ) -> Result<(), String> {
            Err("native-asr feature is not enabled in this build".to_owned())
        }

        pub fn transcribe_offline(
            &mut self,
            pcm_16k: &[f32],
            _params: &TranscribeParams,
        ) -> Result<TranscriptionResult, String> {
            if !has_acoustic_activity(pcm_16k) {
                return Ok(TranscriptionResult {
                    text: String::new(),
                    detected_language: None,
                    speech_detected: false,
                    inference_ms: 0,
                    backend: "Disabled".to_owned(),
                });
            }
            Err("native-asr feature is not enabled in this build".to_owned())
        }

        pub fn stream_begin(&mut self, _params: &TranscribeParams) -> Result<bool, String> {
            Ok(false)
        }

        pub fn stream_feed(&mut self, _chunk_16k: &[f32], _params: &TranscribeParams) -> StreamPartial {
            StreamPartial::default()
        }

        pub fn stream_cancel(&mut self) {}

        pub fn probe_model_file(path: &Path) -> Result<ProbedModel, String> {
            if !path.is_file() {
                return Err("model file does not exist".to_owned());
            }
            Ok(ProbedModel {
                architecture: "unknown".to_owned(),
                variant: "custom".to_owned(),
                streams: false,
                supports_auto: true,
                languages: vec!["*".to_owned()],
            })
        }
    }
}

#[cfg(feature = "native-asr")]
pub use native::SpeechEngine;
#[cfg(not(feature = "native-asr"))]
pub use stub::SpeechEngine;
