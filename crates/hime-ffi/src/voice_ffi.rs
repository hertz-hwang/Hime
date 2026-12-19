//! C-ABI bridge for the Hime local voice input engine (`crates/hime-voice`).
//!
//! Keeps the HUD physics simulator on its own dedicated mutex so 120 Hz
//! overlay rendering never stalls behind speech model loading or inference.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
#[cfg(feature = "voice")]
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

#[cfg(feature = "voice")]
use std::sync::{Mutex, OnceLock};

#[cfg(feature = "voice")]
use hime_voice::hud::{HudEvent, WaveMatrixEngine};
#[cfg(feature = "voice")]
use hime_voice::settings::HudProcessingStyle;
#[cfg(feature = "voice")]
use hime_voice::text::AppContext;
#[cfg(feature = "voice")]
use hime_voice::VoiceHost;

#[cfg(feature = "voice")]
static VOICE_HOST: OnceLock<Mutex<VoiceHost>> = OnceLock::new();
#[cfg(feature = "voice")]
static VOICE_HUD: OnceLock<Mutex<WaveMatrixEngine>> = OnceLock::new();

#[cfg(feature = "voice")]
fn host_lock() -> &'static Mutex<VoiceHost> {
    VOICE_HOST.get_or_init(|| Mutex::new(VoiceHost::open_default()))
}

#[cfg(feature = "voice")]
fn hud_lock() -> &'static Mutex<WaveMatrixEngine> {
    VOICE_HUD.get_or_init(|| {
        let mut engine = WaveMatrixEngine::new();
        if let Ok(host) = host_lock().try_lock() {
            engine.set_processing_style(host.settings.hud_processing_style);
        }
        Mutex::new(engine)
    })
}

fn to_c_string(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(c) => c.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// Dispatch one JSON-tagged voice command (`{"op":"..."}`) and return a JSON
/// response string. Release the returned pointer with `hime_free_string`.
///
/// # Safety
/// `json` must be null or point to a NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn hime_voice_dispatch(json: *const c_char) -> *mut c_char {
    if json.is_null() {
        return ptr::null_mut();
    }
    let request = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(s) => s,
        Err(_) => return ptr::null_mut(),
    };
    #[cfg(feature = "voice")]
    {
        let answer = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(request) {
                let op = val.get("op").and_then(serde_json::Value::as_str).unwrap_or("");
                if op == "hud_event" {
                    let mut hud = hud_lock().lock().unwrap_or_else(|e| e.into_inner());
                    if let Ok(ev) = serde_json::from_value::<HudEvent>(val) {
                        hud.handle(ev);
                        let frame = hud.step(0.0);
                        return serde_json::json!({ "ok": true, "frame": frame }).to_string();
                    }
                    return serde_json::json!({ "ok": false, "error": "invalid hud_event" }).to_string();
                }
            }
            let mut host = host_lock().lock().unwrap_or_else(|e| e.into_inner());
            let out = host.dispatch_json(request);
            // Keep HUD processing style synchronized after settings changes.
            if let Ok(mut hud) = hud_lock().try_lock() {
                hud.set_processing_style(host.settings.hud_processing_style);
            }
            out
        }));
        match answer {
            Ok(s) => to_c_string(s),
            Err(_) => {
                eprintln!("hime-ffi: hime_voice_dispatch panicked");
                ptr::null_mut()
            }
        }
    }
    #[cfg(not(feature = "voice"))]
    {
        let _ = request;
        to_c_string(r#"{"ok":false,"error":"voice feature is not enabled in this build"}"#.to_owned())
    }
}

/// Transcribe one mono f32 PCM clip at `sample_rate` Hz using the active local
/// speech model (plus Silero VAD and the full text post-processing pipeline),
/// record it in history, and return a `DictationOutcome` JSON string.
///
/// `options_json` may be null or `{"context":{...},"raw":false}`.
/// Release the returned pointer with `hime_free_string`.
///
/// # Safety
/// When `sample_count > 0`, `samples` must point to `sample_count` readable `f32`s.
/// `options_json` must be null or point to a NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn hime_voice_transcribe_pcm(
    samples: *const f32,
    sample_count: u32,
    sample_rate: u32,
    options_json: *const c_char,
) -> *mut c_char {
    #[cfg(feature = "voice")]
    {
        let pcm: &[f32] = if samples.is_null() || sample_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(samples, sample_count as usize) }
        };
        let opts_str = if options_json.is_null() {
            ""
        } else {
            unsafe { CStr::from_ptr(options_json) }.to_str().unwrap_or("")
        };
        let answer = catch_unwind(AssertUnwindSafe(|| {
            let parsed: serde_json::Value =
                serde_json::from_str(opts_str).unwrap_or(serde_json::Value::Null);
            let ctx: AppContext = parsed
                .get("context")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let raw_mode = parsed
                .get("raw")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let mut host = host_lock().lock().unwrap_or_else(|e| e.into_inner());
            let outcome = host.transcribe_pcm(pcm, sample_rate, ctx, raw_mode);
            serde_json::to_string(&outcome)
                .unwrap_or_else(|e| format!(r#"{{"ok":false,"error":"{e}"}}"#))
        }));
        match answer {
            Ok(s) => to_c_string(s),
            Err(_) => {
                eprintln!("hime-ffi: hime_voice_transcribe_pcm panicked");
                ptr::null_mut()
            }
        }
    }
    #[cfg(not(feature = "voice"))]
    {
        let _ = (samples, sample_count, sample_rate, options_json);
        to_c_string(r#"{"ok":false,"error":"voice feature is not enabled in this build"}"#.to_owned())
    }
}

/// Feed a live PCM audio chunk into the active streaming speech session and
/// return `StreamPartial` JSON (`{"committed","tentative","full","active"}`).
///
/// # Safety
/// When `sample_count > 0`, `samples` must point to `sample_count` readable `f32`s.
#[no_mangle]
pub unsafe extern "C" fn hime_voice_stream_feed(
    samples: *const f32,
    sample_count: u32,
    sample_rate: u32,
) -> *mut c_char {
    #[cfg(feature = "voice")]
    {
        let pcm: &[f32] = if samples.is_null() || sample_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(samples, sample_count as usize) }
        };
        let answer = catch_unwind(AssertUnwindSafe(|| {
            let mut host = host_lock().lock().unwrap_or_else(|e| e.into_inner());
            let partial = host.stream_feed_pcm(pcm, sample_rate);
            serde_json::to_string(&partial).unwrap_or_else(|_| "{}".to_owned())
        }));
        match answer {
            Ok(s) => to_c_string(s),
            Err(_) => ptr::null_mut(),
        }
    }
    #[cfg(not(feature = "voice"))]
    {
        let _ = (samples, sample_count, sample_rate);
        to_c_string(r#"{"committed":"","tentative":"","full":"","active":false}"#.to_owned())
    }
}

/// Push one HUD lifecycle event JSON (`{"event":"start","holding":true}`,
/// `{"event":"processing"}`, `{"event":"done"}`, `{"event":"failed"}`,
/// `{"event":"cancel"}`, `{"event":"holding","holding":false}`,
/// `{"event":"demo_voice","enabled":true}`, `{"style":"flow"|"sweep"|"pulse"}`).
/// Never blocks on speech inference.
///
/// # Safety
/// `json` must be null or point to a NUL-terminated UTF-8 C string.
#[no_mangle]
pub unsafe extern "C" fn hime_voice_hud_event(json: *const c_char) -> bool {
    if json.is_null() {
        return false;
    }
    let text = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(s) => s,
        Err(_) => return false,
    };
    #[cfg(feature = "voice")]
    {
        catch_unwind(AssertUnwindSafe(|| {
            let mut hud = hud_lock().lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                if let Some(style_val) = val.get("style").cloned() {
                    if let Ok(style) = serde_json::from_value::<HudProcessingStyle>(style_val) {
                        hud.set_processing_style(style);
                        if val.get("event").is_none() {
                            return true;
                        }
                    }
                }
                if let Ok(ev) = serde_json::from_value::<HudEvent>(val) {
                    hud.handle(ev);
                    return true;
                }
            }
            false
        }))
        .unwrap_or(false)
    }
    #[cfg(not(feature = "voice"))]
    {
        let _ = text;
        false
    }
}

/// Advance the 240 Hz WaveMatrix HUD physics simulation by `dt_seconds` (optionally
/// applying a new microphone meter reading in dBFS) and return the rendered
/// `HudFrame` JSON. Never blocks on speech inference.
#[no_mangle]
pub extern "C" fn hime_voice_hud_step(
    dt_seconds: f32,
    meter_dbfs: f32,
    has_meter: bool,
) -> *mut c_char {
    #[cfg(feature = "voice")]
    {
        let answer = catch_unwind(AssertUnwindSafe(|| {
            let mut hud = hud_lock().lock().unwrap_or_else(|e| e.into_inner());
            if has_meter {
                hud.handle(HudEvent::Meter { dbfs: meter_dbfs });
            }
            let frame = hud.step(dt_seconds);
            serde_json::to_string(&frame).unwrap_or_else(|_| "{}".to_owned())
        }));
        match answer {
            Ok(s) => to_c_string(s),
            Err(_) => ptr::null_mut(),
        }
    }
    #[cfg(not(feature = "voice"))]
    {
        let _ = (dt_seconds, meter_dbfs, has_meter);
        to_c_string(r#"{"phase":"hidden","visible":false,"active":false}"#.to_owned())
    }
}
