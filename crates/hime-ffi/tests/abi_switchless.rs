use std::ffi::{CStr, CString};
use std::path::PathBuf;

use hime_ffi::{
    hime_create_session, hime_destroy_session, hime_free_string, hime_process_key,
    hime_select_scheme, hime_set_data_dir, hime_switchless_dispatch,
};
use serde_json::{json, Value};

fn call_switchless(req: Value) -> Value {
    let c = CString::new(req.to_string()).expect("cstring");
    let raw = unsafe { hime_switchless_dispatch(c.as_ptr()) };
    assert!(!raw.is_null(), "hime_switchless_dispatch returned null");
    let text = unsafe { CStr::from_ptr(raw) }.to_str().expect("utf8").to_owned();
    unsafe { hime_free_string(raw) };
    serde_json::from_str(&text).expect("valid json response")
}

fn process_key_json(session_id: u64, key: u32, mods: u32) -> Value {
    let raw = hime_process_key(session_id, key, mods);
    assert!(!raw.is_null());
    let text = unsafe { CStr::from_ptr(raw) }.to_str().expect("utf8").to_owned();
    unsafe { hime_free_string(raw) };
    serde_json::from_str(&text).expect("valid engine response json")
}

fn schemes_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/schemes")
}

#[test]
fn switchless_ffi_end_to_end_across_pinyin_and_flypy_schemes() {
    // Isolate persisted switchless settings in a temporary data dir.
    let tmp_dir = std::env::temp_dir().join(format!("hime_abi_switchless_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let tmp_c = CString::new(tmp_dir.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_set_data_dir(tmp_c.as_ptr()) });

    // Select real bundled 全拼 scheme.
    let pinyin_dir = schemes_dir().join("pinyin");
    let pinyin_c = CString::new(pinyin_dir.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_select_scheme(pinyin_c.as_ptr()) });

    // Enable switchless + configure BYOK settings via FFI.
    let updated = call_switchless(json!({
        "op": "set_settings",
        "settings": {
            "enabled": true,
            "show_live_preview": true,
            "endpoint": "https://api.example.com/v1",
            "api_key": "sk-test-byok-key-999999",
            "model": "gpt-4o-mini",
            "protocol": "openai_chat",
            "routing_mode": "smart_auto",
            "target_languages": ["zh-Hans", "ja"]
        }
    }));
    assert_eq!(updated["ok"], true);
    assert_eq!(updated["saved"], true);
    assert_eq!(updated["settings"]["enabled"], true);
    assert_eq!(updated["chat_url"], "https://api.example.com/v1/chat/completions");
    assert_eq!(updated["models_url"], "https://api.example.com/v1/models");

    let sid = hime_create_session();
    assert_ne!(sid, 0);

    // 1. Pure Chinese pinyin passes through as ASCII with live preview & Local 0ms route.
    let mut last_resp = Value::Null;
    for b in b"nihao" {
        last_resp = process_key_json(sid, u32::from(*b), 0);
        assert_eq!(last_resp["handled"], false);
        assert!(last_resp["commit_text"].is_null());
        assert_eq!(last_resp["preedit"], "");
    }
    let preview = &last_resp["switchless"];
    assert_eq!(preview["active"], true);
    assert_eq!(preview["raw_draft"], "nihao");
    assert_eq!(preview["preview_text"], "你好");
    assert_eq!(preview["route"], "local");

    let local_conv = call_switchless(json!({
        "op": "prepare_convert",
        "session_id": sid,
        "force_ai": false
    }));
    assert_eq!(local_conv["ok"], true);
    assert_eq!(local_conv["outcome"]["mode"], "local");
    assert_eq!(local_conv["outcome"]["commit_text"], "你好");
    assert_eq!(local_conv["outcome"]["replace_utf16_len"], 5);

    // Revert restores `nihao`.
    let rev = call_switchless(json!({ "op": "revert", "session_id": sid }));
    assert_eq!(rev["ok"], true);
    assert_eq!(rev["reverted"]["restore_text"], "nihao");
    assert_eq!(rev["reverted"]["expected_committed"], "你好");

    // 1a. Selected-text conversion converts ONLY the selected encoding (`from_selection = true`)
    //     without touching surrounding context or stale Shadow Buffer.
    let sel_local = call_switchless(json!({
        "op": "prepare_convert",
        "session_id": sid,
        "force_ai": false,
        "selected_text": " nihao ",
        "context_before": "前缀内容"
    }));
    assert_eq!(sel_local["ok"], true);
    assert_eq!(sel_local["outcome"]["mode"], "local");
    assert_eq!(sel_local["outcome"]["from_selection"], true);
    assert_eq!(sel_local["outcome"]["expected_original"], " nihao ");
    assert_eq!(sel_local["outcome"]["commit_text"], " 你好 ");
    assert_eq!(sel_local["outcome"]["replace_utf16_len"], 7);

    // Reset draft and test mixed Chinese + English + secret -> BYOK route.
    let _ = call_switchless(json!({ "op": "reset", "session_id": sid, "keep_revert": false }));
    for b in b"nihao Rust sk-live1234567890abcdef" {
        let mods = if b.is_ascii_uppercase() { 1 } else { 0 };
        let _ = process_key_json(sid, u32::from(*b), mods);
    }
    let byok_conv = call_switchless(json!({
        "op": "prepare_convert",
        "session_id": sid,
        "force_ai": false,
        "context_before": "这是前文"
    }));
    assert_eq!(byok_conv["ok"], true);
    assert_eq!(byok_conv["outcome"]["mode"], "byok");
    let req_id = byok_conv["outcome"]["request_id"].as_u64().unwrap();
    let http_body = byok_conv["outcome"]["http"]["body"].as_str().unwrap();
    assert!(!http_body.contains("sk-live1234567890abcdef"));
    assert!(http_body.contains("⟪P0⟫"));

    let completed = call_switchless(json!({
        "op": "complete_remote",
        "session_id": sid,
        "request_id": req_id,
        "raw_response": json!({"choices":[{"message":{"content":"你好 Rust ⟪P0⟫"}}]}).to_string()
    }));
    assert_eq!(completed["ok"], true);
    assert_eq!(
        completed["applied"]["commit_text"],
        "你好 Rust sk-live1234567890abcdef"
    );

    // 1b. 4-slot Polish + pick_polish_option over C ABI
    let polish_prep = call_switchless(json!({
        "op": "prepare_polish",
        "session_id": sid,
        "selected_text": "这个功能先这样吧"
    }));
    assert_eq!(polish_prep["ok"], true);
    assert_eq!(polish_prep["outcome"]["action"], "polish");
    let polish_req_id = polish_prep["outcome"]["request_id"].as_u64().unwrap();
    let polish_done = call_switchless(json!({
        "op": "complete_remote",
        "session_id": sid,
        "request_id": polish_req_id,
        "raw_response": json!({"choices":[{"message":{"content":"这个功能先这样吧。\n<<<ALT>>>\n先这样。\n<<<ALT>>>\n该功能目前按此方案执行。\n<<<ALT>>>\n这个功能我们先这样推进，你看可以吗？"}}]}).to_string()
    }));
    assert_eq!(polish_done["ok"], true);
    assert_eq!(polish_done["applied"]["polish_options"].as_array().unwrap().len(), 4);
    let polish_pick = call_switchless(json!({
        "op": "pick_polish_option",
        "session_id": sid,
        "index": 3
    }));
    assert_eq!(polish_pick["ok"], true);
    assert_eq!(polish_pick["applied"]["commit_text"], "这个功能我们先这样推进，你看可以吗？");

    // 1c. Explain over C ABI (display-only, replace_utf16_len == 0)
    let explain_prep = call_switchless(json!({
        "op": "prepare_explain",
        "session_id": sid,
        "selected_text": "LGTM",
        "app_name": "Slack"
    }));
    assert_eq!(explain_prep["ok"], true);
    assert_eq!(explain_prep["outcome"]["action"], "explain");
    let explain_req_id = explain_prep["outcome"]["request_id"].as_u64().unwrap();
    let explain_done = call_switchless(json!({
        "op": "complete_remote",
        "session_id": sid,
        "request_id": explain_req_id,
        "raw_response": json!({"choices":[{"message":{"content":"Looks Good To Me 的缩写，代码评审中表示认可改动、可以合并。"}}]}).to_string()
    }));
    assert_eq!(explain_done["ok"], true);
    assert_eq!(explain_done["applied"]["action"], "explain");
    assert_eq!(explain_done["applied"]["replace_utf16_len"], 0);
    assert!(explain_done["applied"]["explanation"].as_str().unwrap().contains("Looks Good To Me"));

    // 1d. Action Hub inspect_text (syllable tone buckets + simplified/traditional + memory)
    assert!(updated["punctuation_categories"].as_array().unwrap().len() >= 6);
    assert!(updated["emoji_categories"].as_array().unwrap().len() >= 6);
    assert!(updated["translate_targets"].as_array().unwrap().len() >= 6);

    let inspected = call_switchless(json!({
        "op": "inspect_text",
        "session_id": sid,
        "selected_text": "还输入法"
    }));
    assert_eq!(inspected["ok"], true);
    assert_eq!(inspected["inspect"]["target_text"], "还输入法");
    assert_eq!(inspected["inspect"]["traditional"], "還輸入法");
    assert_eq!(inspected["inspect"]["char_picker_title"], "拼音选字");
    let syls = inspected["inspect"]["syllables"].as_array().unwrap();
    assert_eq!(syls.len(), 4);
    assert_eq!(syls[0]["pinyin"], "hai");
    assert_eq!(syls[0]["char_index"], 0);

    // Raw unconverted pinyin must serialize `char_index` as JSON null (never u64::MAX).
    let inspected_raw_py = call_switchless(json!({
        "op": "inspect_text",
        "session_id": sid,
        "selected_text": "haishurufa"
    }));
    let raw_py_syls = inspected_raw_py["inspect"]["syllables"].as_array().unwrap();
    assert_eq!(raw_py_syls.len(), 4);
    assert!(raw_py_syls.iter().all(|s| s["char_index"].is_null()));

    let mem_added = call_switchless(json!({
        "op": "memory_add",
        "session_id": sid,
        "text": "嗨输入法"
    }));
    assert_eq!(mem_added["ok"], true);
    assert!(mem_added["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "嗨输入法"));

    let mem_removed = call_switchless(json!({
        "op": "memory_remove",
        "text": "嗨输入法"
    }));
    assert_eq!(mem_removed["ok"], true);
    assert!(!mem_removed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "嗨输入法"));

    // 1e. Tab 2 Translate & Tab 3 Reply over C ABI
    let tr_prep = call_switchless(json!({
        "op": "prepare_translate",
        "session_id": sid,
        "target_lang": "en",
        "selected_text": "你好世界"
    }));
    assert_eq!(tr_prep["ok"], true);
    assert_eq!(tr_prep["outcome"]["action"], "translate");
    let tr_id = tr_prep["outcome"]["request_id"].as_u64().unwrap();
    let tr_done = call_switchless(json!({
        "op": "complete_remote",
        "session_id": sid,
        "request_id": tr_id,
        "raw_response": json!({"choices":[{"message":{"content":"Hello world"}}]}).to_string()
    }));
    assert_eq!(tr_done["ok"], true);
    assert_eq!(tr_done["applied"]["commit_text"], "Hello world");

    let rep_prep = call_switchless(json!({
        "op": "prepare_explain",
        "session_id": sid,
        "mode": "reply",
        "output_lang": "zh",
        "explicit_text": "明天上午开会可以吗？"
    }));
    assert_eq!(rep_prep["ok"], true);
    assert_eq!(rep_prep["outcome"]["action"], "reply");
    let rep_id = rep_prep["outcome"]["request_id"].as_u64().unwrap();
    let rep_done = call_switchless(json!({
        "op": "complete_remote",
        "session_id": sid,
        "request_id": rep_id,
        "raw_response": json!({"choices":[{"message":{"content":"可以的！\n<<<ALT>>>\n没问题，几点开始？\n<<<ALT>>>\n上午有点忙，下午方便吗？"}}]}).to_string()
    }));
    assert_eq!(rep_done["ok"], true);
    assert_eq!(rep_done["applied"]["reply_options"].as_array().unwrap().len(), 3);

    // 2. Switch to real bundled 小鹤双拼 (`flypy`) — Switchless survives scheme switch!
    let flypy_dir = schemes_dir().join("flypy");
    let flypy_c = CString::new(flypy_dir.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_select_scheme(flypy_c.as_ptr()) });
    for b in b"nihc" {
        last_resp = process_key_json(sid, u32::from(*b), 0);
        assert_eq!(last_resp["handled"], false);
    }
    assert_eq!(last_resp["switchless"]["preview_text"], "你好");
    assert_eq!(last_resp["switchless"]["scheme_label"], "双拼");

    // 2a. Action Hub inspect_text adapts to 小鹤双拼 (`双拼选字` + 2-key Shuangpin slots).
    let flypy_ins = call_switchless(json!({
        "op": "inspect_text",
        "session_id": sid,
        "selected_text": "还输入法"
    }));
    assert_eq!(flypy_ins["inspect"]["char_picker_title"], "双拼选字");
    let flypy_units: Vec<&str> = flypy_ins["inspect"]["syllables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["pinyin"].as_str().unwrap())
        .collect();
    assert_eq!(flypy_units, vec!["hd", "uu", "ru", "fa"]);

    let flypy_raw = call_switchless(json!({
        "op": "inspect_text",
        "session_id": sid,
        "selected_text": "nihc"
    }));
    let flypy_raw_syls = flypy_raw["inspect"]["syllables"].as_array().unwrap();
    assert_eq!(flypy_raw_syls.len(), 2);
    assert_eq!(flypy_raw_syls[0]["pinyin"], "ni");
    assert_eq!(flypy_raw_syls[1]["pinyin"], "hc");
    assert!(flypy_raw_syls.iter().all(|s| s["char_index"].is_null()));

    // 3. Switch to real bundled 形码词表 (`liuli_v1`) -> `形码选字` with real shape codes.
    let liuli_dir = schemes_dir().join("liuli_v1");
    let liuli_c = CString::new(liuli_dir.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_select_scheme(liuli_c.as_ptr()) });
    let liuli_ins = call_switchless(json!({
        "op": "inspect_text",
        "session_id": sid,
        "selected_text": "还输入法"
    }));
    assert_eq!(liuli_ins["inspect"]["scheme_label"], "形码");
    assert_eq!(liuli_ins["inspect"]["char_picker_title"], "形码选字");
    let liuli_syls = liuli_ins["inspect"]["syllables"].as_array().unwrap();
    assert_eq!(liuli_syls.len(), 4);
    let liuli_codes: Vec<&str> = liuli_syls
        .iter()
        .map(|s| s["pinyin"].as_str().unwrap())
        .collect();
    eprintln!("liuli_v1 codes for 还输入法: {liuli_codes:?}");
    assert_ne!(liuli_codes, vec!["hai", "shu", "ru", "fa"]);
    assert!(liuli_syls.iter().all(|s| !s["tones"][0]["chars"].as_array().unwrap().is_empty()));

    // 4. Switch to real bundled 形码整句 (`liuli_v1_sentence`) when an `.hng` model is available.
    let sent_dir = schemes_dir().join("liuli_v1_sentence");
    let sent_c = CString::new(sent_dir.to_string_lossy().as_ref()).unwrap();
    if unsafe { hime_select_scheme(sent_c.as_ptr()) } {
        let sent_ins = call_switchless(json!({
            "op": "inspect_text",
            "session_id": sid,
            "selected_text": "还输入法"
        }));
        assert_eq!(sent_ins["inspect"]["scheme_label"], "形码整句");
        assert_eq!(sent_ins["inspect"]["char_picker_title"], "形码选字");
        let sent_syls = sent_ins["inspect"]["syllables"].as_array().unwrap();
        assert_eq!(sent_syls.len(), 4);
        let sent_codes: Vec<&str> = sent_syls
            .iter()
            .map(|s| s["pinyin"].as_str().unwrap())
            .collect();
        eprintln!("liuli_v1_sentence codes for 还输入法: {sent_codes:?}");
        assert_ne!(sent_codes, vec!["hai", "shu", "ru", "fa"]);
        assert!(sent_syls
            .iter()
            .all(|s| !s["tones"][0]["chars"].as_array().unwrap().is_empty()));
    }

    // Restore flypy before checking normal IME resume on `n`.
    assert!(unsafe { hime_select_scheme(flypy_c.as_ptr()) });

    // Disable switchless -> normal Hime IME resumes cleanly.
    let disabled = call_switchless(json!({ "op": "set_enabled", "enabled": false }));
    assert_eq!(disabled["ok"], true);
    let normal = process_key_json(sid, u32::from(b'n'), 0);
    assert_eq!(normal["handled"], true);
    assert!(normal["switchless"].is_null());

    hime_destroy_session(sid);
    let _ = unsafe { hime_set_data_dir(std::ptr::null()) };
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
