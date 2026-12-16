//! 双拼 (type 1) through the C ABI, exactly as a macOS shell would call it:
//! the shipped 小鹤 and 自然码 schemes select, convert their codes and serve
//! words from the shared 全拼 table, and the preedit display switch round-
//! trips through the config JSON (SPEC §8.5).
//! Kept to a single #[test] because the FFI engine is global state.

use std::ffi::{CStr, CString};

use hime_ffi::{
    hime_create_session, hime_destroy_session, hime_free_string, hime_get_config, hime_init,
    hime_model_status, hime_process_key, hime_scan_schemes, hime_select_scheme, hime_set_config,
};

const KEY_SPACE: u32 = 32;
const KEY_ESCAPE: u32 = 27;
const KEY_BACKTICK: u32 = 96;
const MOD_CTRL: u32 = 2;

fn sample_dict_path() -> CString {
    CString::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/xingma_sample.tsv"
    ))
    .unwrap()
}

fn schemes_root() -> CString {
    CString::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/schemes")).unwrap()
}

fn process(session: u64, key: u32) -> serde_json::Value {
    process_mod(session, key, 0)
}

fn process_mod(session: u64, key: u32, modifiers: u32) -> serde_json::Value {
    let ptr = hime_process_key(session, key, modifiers);
    assert!(!ptr.is_null(), "process_key({key}, {modifiers}) returned null");
    let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&json).expect("response is valid JSON")
}

fn type_keys(session: u64, keys: &[u8]) -> serde_json::Value {
    let mut response = serde_json::Value::Null;
    for key in keys {
        response = process(session, u32::from(*key));
    }
    response
}

fn get_config() -> serde_json::Value {
    let ptr = hime_get_config();
    assert!(!ptr.is_null(), "hime_get_config returned null");
    let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&json).expect("config is valid JSON")
}

fn set_config(json: &str) -> bool {
    let c = CString::new(json).unwrap();
    unsafe { hime_set_config(c.as_ptr()) }
}

fn select_scheme(path: &str) -> bool {
    let c = CString::new(path).unwrap();
    unsafe { hime_select_scheme(c.as_ptr()) }
}

fn scan_schemes(dir: &CStr) -> Vec<serde_json::Value> {
    let ptr = unsafe { hime_scan_schemes(dir.as_ptr()) };
    assert!(!ptr.is_null(), "hime_scan_schemes returned null");
    let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&json).expect("scheme list is valid JSON")
}

#[test]
fn shuangpin_schemes_type_through_the_shared_pinyin_table() {
    // Pin user data to a scratch directory: 双拼 schemes declare
    // `user_ngram = true` and must not touch the real user files.
    let root = std::env::temp_dir().join(format!("hime-abi-shuangpin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::env::set_var("HIME_CONFIG_HOME", &root);
    std::fs::create_dir_all(root.join("statistics")).ok();
    #[cfg(unix)]
    if let Some(real_model) = std::env::var_os("HOME")
        .map(|h| std::path::PathBuf::from(h).join(".config/hime/sentence-ngram.hng"))
        .filter(|p| p.is_file())
    {
        let _ = std::os::unix::fs::symlink(real_model, root.join("sentence-ngram.hng"));
    }

    let dict = sample_dict_path();
    assert!(unsafe { hime_init(dict.as_ptr()) });

    let schemes = scan_schemes(&schemes_root());
    for (dir, name, hao) in [("flypy", "小鹤双拼", "hc"), ("zrmpy", "自然码双拼", "hk")] {
        let scheme = schemes
            .iter()
            .find(|s| s["dir"] == dir)
            .unwrap_or_else(|| panic!("{dir} is discovered"));
        assert_eq!(scheme["name"], name);
        assert_eq!(scheme["type"], 1, "metadata type 1 = 双拼");
        assert!(
            scheme["spelling"].as_str().unwrap_or_default().ends_with("shuangpin.toml"),
            "{scheme}"
        );
        assert!(scheme["table"].is_null(), "a 双拼 scheme ships no table: {scheme}");

        assert!(select_scheme(scheme["path"].as_str().unwrap()));
        let cfg = get_config();
        assert_eq!(cfg["code_type"], 1);
        assert_eq!(cfg["ascii_punct"], 1, "{dir} types Chinese punctuation");
        assert_eq!(cfg["shuangpin_preedit_pinyin"], false, "raw keys by default");

        // Model status must report online whenever a .hng model was loaded for 双拼.
        let model_status = {
            let ptr = hime_model_status();
            assert!(!ptr.is_null());
            let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
            unsafe { hime_free_string(ptr) };
            serde_json::from_str::<serde_json::Value>(&json).expect("model_status JSON")
        };
        let expected_online = model_status["info"].is_object();
        assert_eq!(
            model_status["online"], expected_online,
            "{dir}: model_status online should match loaded model: {model_status}"
        );

        // 你好: `ni` + `hao` — 小鹤 types hao `hc`, 自然码 types it `hk`.
        let session = hime_create_session();
        let code = format!("ni{hao}");
        let r = type_keys(session, code.as_bytes());
        assert_eq!(r["preedit"], code, "the raw 双拼 keys are shown");
        assert_eq!(r["candidates"][0]["text"], "你好", "{dir}: the shared 全拼 lexicon answers");
        let r = process(session, KEY_SPACE);
        assert_eq!(r["commit_text"], "你好");

        // Moran reverse lookup: backtick opens lookup, then Space commits literal '`'.
        let r = process(session, KEY_BACKTICK);
        assert_eq!(r["handled"], true);
        assert!(r["commit_text"].is_null());
        assert_eq!(r["preedit"], "`");
        let r = process(session, KEY_SPACE);
        assert_eq!(r["commit_text"], "`");

        // Fixed quick code: `d` -> `的 ⚡️`.
        let r = process(session, u32::from(b'd'));
        assert_eq!(r["candidates"][0]["text"], "的");
        assert!(
            r["candidates"][0]["comment"].as_str().unwrap_or("").contains("⚡️"),
            "expected quick-code marker, got {}",
            r["candidates"][0]
        );
        let _ = process(session, KEY_ESCAPE);

        // Live toggle via Ctrl+S syncs back to `hime_get_config`.
        let _ = type_keys(session, b"ls");
        let r_trad = process_mod(session, u32::from(b's'), MOD_CTRL);
        assert_eq!(r_trad["handled"], true);
        assert_eq!(get_config()["shuangpin_traditional"], true);
        // Toggle back off.
        let _ = process_mod(session, u32::from(b's'), MOD_CTRL);
        assert_eq!(get_config()["shuangpin_traditional"], false);
        let _ = process(session, KEY_ESCAPE);

        // New shuangpin_mode config round-trips cleanly.
        let mut cfg = get_config();
        assert_eq!(cfg["shuangpin_mode"], "hybrid");
        cfg["shuangpin_mode"] = serde_json::json!("aux_filter");
        assert!(set_config(&cfg.to_string()));
        assert_eq!(get_config()["shuangpin_mode"], "aux_filter");
        cfg["shuangpin_mode"] = serde_json::json!("hybrid");
        assert!(set_config(&cfg.to_string()));

        // The display switch survives set_config and converts the code.
        let mut cfg = get_config();
        cfg["shuangpin_preedit_pinyin"] = serde_json::json!(true);
        assert!(set_config(&cfg.to_string()));
        assert_eq!(get_config()["shuangpin_preedit_pinyin"], true);
        let r = type_keys(session, code.as_bytes());
        assert_eq!(r["preedit"], "ni hao", "{dir}: the composition shows full pinyin");
        assert_eq!(r["code_line"], "ni hao", "the focused candidate's split matches");
        assert_eq!(r["candidates"][0]["text"], "你好");
        let r = process(session, KEY_SPACE);
        assert_eq!(r["commit_text"], "你好");
        hime_destroy_session(session);

        // Leave the switch off for the next scheme's default assertion.
        let mut cfg = get_config();
        cfg["shuangpin_preedit_pinyin"] = serde_json::json!(false);
        assert!(set_config(&cfg.to_string()));
    }

    // A 双拼 folder without its spelling map is not selectable and leaves
    // the engine on the previous scheme.
    let broken = root.join("broken_shuangpin");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("metadata.toml"), "type = 1\n").unwrap();
    assert!(!select_scheme(&broken.display().to_string()));
    assert_eq!(get_config()["code_type"], 1, "the engine stayed on 自然码双拼");

    // A 双拼 scheme reload replaces the metadata-defined keys but keeps the
    // user's display switch, like every other preference.
    let mut cfg = get_config();
    cfg["shuangpin_preedit_pinyin"] = serde_json::json!(true);
    assert!(set_config(&cfg.to_string()));
    assert!(select_scheme(
        schemes.iter().find(|s| s["dir"] == "flypy").expect("flypy")["path"]
            .as_str()
            .unwrap()
    ));
    assert_eq!(
        get_config()["shuangpin_preedit_pinyin"], true,
        "the preference survives a scheme switch"
    );

    let _ = std::fs::remove_dir_all(&root);
}
