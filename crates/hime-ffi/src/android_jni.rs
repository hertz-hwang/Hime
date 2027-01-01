//! Minimal, zero-dependency Android JNI bridge for `com.hime.ime.engine.NativeEngine`.
//!
//! Every exported function is a stateless adapter that converts JNI arguments,
//! invokes the corresponding C-ABI entry point in `lib.rs`, releases any
//! Rust-allocated C string via `hime_free_string`, and returns the result.
//!
//! Strings cross JNI via UTF-16 (`NewString` / `GetStringLength` /
//! `GetStringRegion`) rather than Modified UTF-8 (`NewStringUTF`), avoiding ART
//! crashes on 4-byte UTF-8 sequences such as Emoji and CJK Extension B–H.

#[cfg(target_os = "android")]
use std::ffi::{c_char, CStr};
use std::ffi::{c_void, CString};
use std::ptr;

#[cfg(target_os = "android")]
use crate::{
    hime_create_session, hime_destroy_session, hime_ensure_data_dir, hime_ensure_pinyin_index,
    hime_free_string, hime_get_config, hime_import_model, hime_init, hime_model_status,
    hime_models_status, hime_process_key, hime_remove_model, hime_rerank_status, hime_scan_schemes,
    hime_schemes_dir, hime_select_scheme, hime_set_bundled_dir, hime_set_config,
    hime_set_context_char, hime_set_data_dir, hime_set_model_path, hime_switchless_dispatch,
    hime_typing_ensure_dir, hime_typing_save, hime_typing_stats, hime_user_lexicon_edit,
    hime_user_lexicon_ensure_dir, hime_user_lexicon_query, hime_user_lexicon_save,
    hime_user_lexicon_status, hime_user_ngram_edit, hime_user_ngram_ensure_dir,
    hime_user_ngram_query, hime_user_ngram_save, hime_user_ngram_status, hime_voice_dispatch, hime_voice_hud_event, hime_voice_hud_step,
    hime_voice_stream_feed, hime_voice_transcribe_pcm,
};

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jboolean = u8;
#[allow(non_camel_case_types)]
pub type jchar = u16;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jfloat = f32;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jint = i32;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jlong = i64;
#[allow(non_camel_case_types)]
pub type jsize = jint;
#[allow(non_camel_case_types)]
pub type jobject = *mut c_void;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jclass = jobject;
#[allow(non_camel_case_types)]
pub type jstring = jobject;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jarray = jobject;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[allow(non_camel_case_types)]
pub type jfloatArray = jarray;
#[allow(non_camel_case_types)]
pub type JNIEnv = *const *const c_void;

// Frozen JNI 1.2+ JNINativeInterface function table indices (verified against
// Android NDK 27 <jni.h> via _Static_assert).
const IDX_NEW_STRING: usize = 163;
const IDX_GET_STRING_LENGTH: usize = 164;
const IDX_GET_ARRAY_LENGTH: usize = 171;
const IDX_GET_FLOAT_ARRAY_REGION: usize = 205;
const IDX_GET_STRING_REGION: usize = 220;

type NewStringFn = unsafe extern "C" fn(*mut JNIEnv, *const jchar, jsize) -> jstring;
type GetStringLengthFn = unsafe extern "C" fn(*mut JNIEnv, jstring) -> jsize;
type GetArrayLengthFn = unsafe extern "C" fn(*mut JNIEnv, jarray) -> jsize;
type GetFloatArrayRegionFn = unsafe extern "C" fn(*mut JNIEnv, jfloatArray, jsize, jsize, *mut jfloat);
type GetStringRegionFn = unsafe extern "C" fn(*mut JNIEnv, jstring, jsize, jsize, *mut jchar);

#[inline]
unsafe fn vtable_entry(env: *mut JNIEnv, index: usize) -> *const c_void {
    let table = *env;
    *table.add(index)
}

/// Convert a JNI `jstring` to a NUL-free Rust `CString` via UTF-16 `GetStringRegion`.
/// Returns `None` when `s` is null, invalid, or contains embedded NUL bytes.
unsafe fn jstring_to_cstring(env: *mut JNIEnv, s: jstring) -> Option<CString> {
    if env.is_null() || s.is_null() {
        return None;
    }
    let get_len: GetStringLengthFn = std::mem::transmute(vtable_entry(env, IDX_GET_STRING_LENGTH));
    let len = get_len(env, s);
    if len < 0 {
        return None;
    }
    if len == 0 {
        return CString::new("").ok();
    }
    let mut buf = vec![0u16; len as usize];
    let get_region: GetStringRegionFn =
        std::mem::transmute(vtable_entry(env, IDX_GET_STRING_REGION));
    get_region(env, s, 0, len, buf.as_mut_ptr());
    let text = String::from_utf16_lossy(&buf);
    CString::new(text).ok()
}

/// Create a JNI `jstring` from a Rust `&str` via UTF-16 `NewString` (supports
/// full Unicode including Emoji and CJK Extension B–H without MUTF-8 issues).
unsafe fn str_to_jstring(env: *mut JNIEnv, text: &str) -> jstring {
    if env.is_null() {
        return ptr::null_mut();
    }
    let new_str: NewStringFn = std::mem::transmute(vtable_entry(env, IDX_NEW_STRING));
    if text.is_empty() {
        let empty: jchar = 0;
        return new_str(env, &empty, 0);
    }
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let len = jsize::try_from(utf16.len()).unwrap_or(0);
    new_str(env, utf16.as_ptr(), len)
}

/// Copy a JNI `jfloatArray` into a Rust `Vec<f32>` via `GetFloatArrayRegion`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
unsafe fn jfloatarray_to_vec(env: *mut JNIEnv, arr: jfloatArray) -> Vec<f32> {
    if env.is_null() || arr.is_null() {
        return Vec::new();
    }
    let get_len: GetArrayLengthFn = std::mem::transmute(vtable_entry(env, IDX_GET_ARRAY_LENGTH));
    let len = get_len(env, arr);
    if len <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0.0_f32; len as usize];
    let get_region: GetFloatArrayRegionFn =
        std::mem::transmute(vtable_entry(env, IDX_GET_FLOAT_ARRAY_REGION));
    get_region(env, arr, 0, len, buf.as_mut_ptr());
    buf
}

/// Convert a Rust-owned C string returned by `hime_*` into a JNI `jstring`,
/// always releasing `raw` with `hime_free_string`.
#[cfg(target_os = "android")]
unsafe fn take_c_string(env: *mut JNIEnv, raw: *mut c_char) -> jstring {
    if raw.is_null() {
        return ptr::null_mut();
    }
    let out = match CStr::from_ptr(raw).to_str() {
        Ok(text) => str_to_jstring(env, text),
        Err(_) => ptr::null_mut(),
    };
    hime_free_string(raw);
    out
}

#[cfg(target_os = "android")]
#[inline]
fn to_jbool(value: bool) -> jboolean {
    u8::from(value)
}

#[cfg(target_os = "android")]
mod exports {
    use super::*;

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_setDataDir(
        env: *mut JNIEnv,
        _cls: jclass,
        path: jstring,
    ) -> jboolean {
        let c = jstring_to_cstring(env, path);
        let ptr = c.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        to_jbool(hime_set_data_dir(ptr))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_setBundledDir(
        env: *mut JNIEnv,
        _cls: jclass,
        path: jstring,
    ) -> jboolean {
        let c = jstring_to_cstring(env, path);
        let ptr = c.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        to_jbool(hime_set_bundled_dir(ptr))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_ensureDataDir(
        _env: *mut JNIEnv,
        _cls: jclass,
    ) -> jboolean {
        to_jbool(hime_ensure_data_dir())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_schemesDir(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_schemes_dir())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_scanSchemes(
        env: *mut JNIEnv,
        _cls: jclass,
        dir: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, dir) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_scan_schemes(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_selectScheme(
        env: *mut JNIEnv,
        _cls: jclass,
        scheme_dir: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, scheme_dir) else {
            return 0;
        };
        to_jbool(hime_select_scheme(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_ensurePinyinIndex(
        env: *mut JNIEnv,
        _cls: jclass,
        table_path: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, table_path) else {
            return 0;
        };
        to_jbool(hime_ensure_pinyin_index(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_initDict(
        env: *mut JNIEnv,
        _cls: jclass,
        dict_path: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, dict_path) else {
            return 0;
        };
        to_jbool(hime_init(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_createSession(
        _env: *mut JNIEnv,
        _cls: jclass,
    ) -> jlong {
        hime_create_session() as jlong
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_destroySession(
        _env: *mut JNIEnv,
        _cls: jclass,
        session_id: jlong,
    ) {
        if session_id > 0 {
            hime_destroy_session(session_id as u64);
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_processKey(
        env: *mut JNIEnv,
        _cls: jclass,
        session_id: jlong,
        key_code: jint,
        modifiers: jint,
    ) -> jstring {
        if session_id <= 0 || key_code < 0 || modifiers < 0 {
            return ptr::null_mut();
        }
        take_c_string(env, hime_process_key(session_id as u64, key_code as u32, modifiers as u32))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_setContextChar(
        _env: *mut JNIEnv,
        _cls: jclass,
        session_id: jlong,
        scalar: jint,
    ) {
        if session_id > 0 && scalar >= 0 {
            hime_set_context_char(session_id as u64, scalar as u32);
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_getConfig(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_get_config())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_setConfig(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, json) else {
            return 0;
        };
        to_jbool(hime_set_config(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_setModelPath(
        env: *mut JNIEnv,
        _cls: jclass,
        path: jstring,
    ) -> jboolean {
        let c = jstring_to_cstring(env, path);
        let ptr = c.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        to_jbool(hime_set_model_path(ptr))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_modelStatus(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_model_status())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_modelsStatus(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_models_status())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_importModel(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, json) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_import_model(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_removeModel(
        env: *mut JNIEnv,
        _cls: jclass,
        id: jstring,
    ) -> jstring {
        let c = jstring_to_cstring(env, id);
        let ptr = c.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        take_c_string(env, hime_remove_model(ptr))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_rerankStatus(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_rerank_status())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userNgramStatus(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_user_ngram_status())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userNgramQuery(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, json) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_user_ngram_query(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userNgramEdit(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, json) else {
            return 0;
        };
        to_jbool(hime_user_ngram_edit(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userNgramEnsureDir(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_user_ngram_ensure_dir())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userNgramSave(
        _env: *mut JNIEnv,
        _cls: jclass,
    ) -> jboolean {
        to_jbool(hime_user_ngram_save())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userLexiconStatus(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_user_lexicon_status())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userLexiconQuery(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, json) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_user_lexicon_query(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userLexiconEdit(
        env: *mut JNIEnv,
        _cls: jclass,
        json: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, json) else {
            return 0;
        };
        to_jbool(hime_user_lexicon_edit(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userLexiconEnsureDir(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_user_lexicon_ensure_dir())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_userLexiconSave(
        _env: *mut JNIEnv,
        _cls: jclass,
    ) -> jboolean {
        to_jbool(hime_user_lexicon_save())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_typingStats(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_typing_stats())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_typingEnsureDir(
        env: *mut JNIEnv,
        _cls: jclass,
    ) -> jstring {
        take_c_string(env, hime_typing_ensure_dir())
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_typingSave(
        _env: *mut JNIEnv,
        _cls: jclass,
    ) -> jboolean {
        to_jbool(hime_typing_save())
    }

    // ---- Voice Dictation & HUD FFI ----

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_voiceDispatch(
        env: *mut JNIEnv,
        _cls: jclass,
        request_json: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, request_json) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_voice_dispatch(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_voiceTranscribePcm(
        env: *mut JNIEnv,
        _cls: jclass,
        samples: jfloatArray,
        sample_rate: jint,
        options_json: jstring,
    ) -> jstring {
        if sample_rate <= 0 {
            return ptr::null_mut();
        }
        let pcm = jfloatarray_to_vec(env, samples);
        let opts = jstring_to_cstring(env, options_json);
        let opts_ptr = opts.as_ref().map_or(ptr::null(), |s| s.as_ptr());
        take_c_string(
            env,
            hime_voice_transcribe_pcm(
                pcm.as_ptr(),
                pcm.len() as u32,
                sample_rate as u32,
                opts_ptr,
            ),
        )
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_voiceStreamFeed(
        env: *mut JNIEnv,
        _cls: jclass,
        samples: jfloatArray,
        sample_rate: jint,
    ) -> jstring {
        if sample_rate <= 0 {
            return ptr::null_mut();
        }
        let pcm = jfloatarray_to_vec(env, samples);
        take_c_string(
            env,
            hime_voice_stream_feed(pcm.as_ptr(), pcm.len() as u32, sample_rate as u32),
        )
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_voiceHudEvent(
        env: *mut JNIEnv,
        _cls: jclass,
        event_json: jstring,
    ) -> jboolean {
        let Some(c) = jstring_to_cstring(env, event_json) else {
            return 0;
        };
        to_jbool(hime_voice_hud_event(c.as_ptr()))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_voiceHudStep(
        env: *mut JNIEnv,
        _cls: jclass,
        dt_seconds: jfloat,
        meter_dbfs: jfloat,
        has_meter: jboolean,
    ) -> jstring {
        take_c_string(env, hime_voice_hud_step(dt_seconds, meter_dbfs, has_meter != 0))
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_hime_ime_engine_NativeEngine_switchlessDispatch(
        env: *mut JNIEnv,
        _cls: jclass,
        request_json: jstring,
    ) -> jstring {
        let Some(c) = jstring_to_cstring(env, request_json) else {
            return ptr::null_mut();
        };
        take_c_string(env, hime_switchless_dispatch(c.as_ptr()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn mock_new_string(
        _env: *mut JNIEnv,
        unicode: *const jchar,
        len: jsize,
    ) -> jstring {
        let slice = if len <= 0 { &[] } else { std::slice::from_raw_parts(unicode, len as usize) };
        let boxed: Box<Vec<u16>> = Box::new(slice.to_vec());
        Box::into_raw(boxed) as jstring
    }

    unsafe extern "C" fn mock_get_string_length(_env: *mut JNIEnv, s: jstring) -> jsize {
        let vec = &*(s as *const Vec<u16>);
        vec.len() as jsize
    }

    unsafe extern "C" fn mock_get_string_region(
        _env: *mut JNIEnv,
        s: jstring,
        start: jsize,
        len: jsize,
        buf: *mut jchar,
    ) {
        let vec = &*(s as *const Vec<u16>);
        let src = &vec[start as usize..(start + len) as usize];
        ptr::copy_nonoverlapping(src.as_ptr(), buf, len as usize);
    }

    unsafe extern "C" fn mock_get_array_length(_env: *mut JNIEnv, a: jarray) -> jsize {
        let vec = &*(a as *const Vec<f32>);
        vec.len() as jsize
    }

    unsafe extern "C" fn mock_get_float_array_region(
        _env: *mut JNIEnv,
        a: jfloatArray,
        start: jsize,
        len: jsize,
        buf: *mut jfloat,
    ) {
        let vec = &*(a as *const Vec<f32>);
        let src = &vec[start as usize..(start + len) as usize];
        ptr::copy_nonoverlapping(src.as_ptr(), buf, len as usize);
    }

    #[test]
    fn utf16_jni_roundtrip_handles_cjk_emoji_and_ext_b() {
        let mut table = [ptr::null::<c_void>(); 225];
        table[IDX_NEW_STRING] = mock_new_string as *const c_void;
        table[IDX_GET_STRING_LENGTH] = mock_get_string_length as *const c_void;
        table[IDX_GET_ARRAY_LENGTH] = mock_get_array_length as *const c_void;
        table[IDX_GET_FLOAT_ARRAY_REGION] = mock_get_float_array_region as *const c_void;
        table[IDX_GET_STRING_REGION] = mock_get_string_region as *const c_void;
        let mut env: JNIEnv = table.as_ptr();

        let sample = "嗨输入法😀𠀀Rust⚡";
        unsafe {
            let js = str_to_jstring(&mut env, sample);
            assert!(!js.is_null());
            let back = jstring_to_cstring(&mut env, js).expect("roundtrip succeeds");
            assert_eq!(back.to_str().unwrap(), sample);
            drop(Box::from_raw(js as *mut Vec<u16>));

            let empty_js = str_to_jstring(&mut env, "");
            let empty_back = jstring_to_cstring(&mut env, empty_js).expect("empty roundtrip");
            assert_eq!(empty_back.to_str().unwrap(), "");
            drop(Box::from_raw(empty_js as *mut Vec<u16>));

            assert!(jstring_to_cstring(&mut env, ptr::null_mut()).is_none());

            let pcm = Box::into_raw(Box::new(vec![0.25_f32, -0.5_f32, 0.75_f32])) as jfloatArray;
            let copied = jfloatarray_to_vec(&mut env, pcm);
            assert_eq!(copied, vec![0.25_f32, -0.5_f32, 0.75_f32]);
            drop(Box::from_raw(pcm as *mut Vec<f32>));
            assert!(jfloatarray_to_vec(&mut env, ptr::null_mut()).is_empty());
        }
    }
}
