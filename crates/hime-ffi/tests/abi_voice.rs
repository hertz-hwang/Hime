//! Integration tests for the `hime_voice_*` C-ABI surface.

use std::ffi::{CStr, CString};

use hime_ffi::{
    hime_free_string, hime_set_data_dir, hime_voice_dispatch, hime_voice_hud_event,
    hime_voice_hud_step, hime_voice_transcribe_pcm,
};
use serde_json::Value;

fn call_dispatch(req: &str) -> Value {
    let c = CString::new(req).unwrap();
    let ptr = unsafe { hime_voice_dispatch(c.as_ptr()) };
    assert!(!ptr.is_null());
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&text).expect("valid JSON from hime_voice_dispatch")
}

#[test]
fn voice_ffi_roundtrip_and_hud_simulation() {
    let dir = std::env::temp_dir().join(format!("hime-ffi-voice-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let c_dir = CString::new(dir.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_set_data_dir(c_dir.as_ptr()) });

    let resp = call_dispatch(r#"{"op":"get_settings"}"#);
    if cfg!(feature = "voice") {
        assert_eq!(resp["ok"], true);
        assert!(resp["settings"].is_object());

        let models = call_dispatch(r#"{"op":"list_models"}"#);
        assert_eq!(models["ok"], true);
        assert_eq!(
            models["models"]["modelscope_base_url"],
            "https://www.modelscope.cn"
        );
        let list = models["models"]["models"].as_array().unwrap();
        assert!(list.len() >= 10);
        for item in list {
            let url = item["download_url"].as_str().unwrap_or("");
            if !url.is_empty() {
                assert!(url.starts_with("https://www.modelscope.cn/models/"));
            }
        }

        let silent = vec![0.0_f32; 3200];
        let opts = CString::new(r#"{"raw":false}"#).unwrap();
        let out_ptr = unsafe {
            hime_voice_transcribe_pcm(silent.as_ptr(), silent.len() as u32, 16_000, opts.as_ptr())
        };
        assert!(!out_ptr.is_null());
        let out_str = unsafe { CStr::from_ptr(out_ptr) }.to_str().unwrap().to_owned();
        unsafe { hime_free_string(out_ptr) };
        let out_json: Value = serde_json::from_str(&out_str).unwrap();
        assert!(out_json.is_object());

        let ev = CString::new(r#"{"event":"start","holding":true}"#).unwrap();
        assert!(unsafe { hime_voice_hud_event(ev.as_ptr()) });
        let f_ptr = hime_voice_hud_step(0.05, -20.0, true);
        assert!(!f_ptr.is_null());
        let f_str = unsafe { CStr::from_ptr(f_ptr) }.to_str().unwrap().to_owned();
        unsafe { hime_free_string(f_ptr) };
        let frame: Value = serde_json::from_str(&f_str).unwrap();
        assert_eq!(frame["phase"], "recording");
        assert_eq!(frame["visible"], true);
    } else {
        assert_eq!(resp["ok"], false);
    }

    let _ = std::fs::remove_dir_all(&dir);
}
