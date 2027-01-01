//! 全拼 (type 0) Moran features through the C ABI, verifying fixed quick codes,
//! backtick inline/fushai auxiliary codes, separate `pins_pinyin.json`, live
//! modifier toggles, special tools, English mixed input, and smart capitals.
//! Kept to a single #[test] because the FFI engine is global state.

use std::ffi::{CStr, CString};

use hime_ffi::{
    hime_create_session, hime_destroy_session, hime_free_string, hime_get_config, hime_init,
    hime_model_status, hime_process_key, hime_scan_schemes, hime_select_scheme, hime_set_config,
};

const KEY_ESCAPE: u32 = 27;
const KEY_SPACE: u32 = 32;
const KEY_BACKTICK: u32 = 96;
const KEY_ARROW_RIGHT: u32 = 0x2192;
const MOD_SHIFT: u32 = 1;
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
fn quanpin_scheme_exposes_all_moran_features_over_c_abi() {
    let root = std::env::temp_dir().join(format!("hime-abi-quanpin-{}", std::process::id()));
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
    let pinyin = schemes
        .iter()
        .find(|s| s["dir"] == "pinyin")
        .expect("pinyin scheme discovered");
    assert_eq!(pinyin["name"], "全拼");
    assert_eq!(pinyin["type"], 0, "metadata type 0 = 全拼");
    assert!(select_scheme(pinyin["path"].as_str().unwrap()));

    let cfg = get_config();
    assert_eq!(cfg["code_type"], 0);
    assert_eq!(cfg["ascii_punct"], 1);

    let model_status = {
        let ptr = hime_model_status();
        assert!(!ptr.is_null());
        let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
        unsafe { hime_free_string(ptr) };
        serde_json::from_str::<serde_json::Value>(&json).expect("model_status JSON")
    };
    assert_eq!(model_status["online"], model_status["info"].is_object());

    let session = hime_create_session();

    // 1. Fixed quick codes (`d` -> `的 ⚡️`, `cpp` -> `C++`, `zsrs` under Ctrl+X inflexible -> `这是人性的扭曲还是道德的沦丧`).
    let r = process(session, u32::from(b'd'));
    assert_eq!(r["candidates"][0]["text"], "的");
    assert!(
        r["candidates"][0]["comment"].as_str().unwrap_or("").contains("⚡️"),
        "expected ⚡️ comment: {}",
        r["candidates"][0]
    );
    let r_space = process(session, KEY_SPACE);
    assert_eq!(r_space["commit_text"], "的");

    let r = type_keys(session, b"cpp");
    assert_eq!(r["candidates"][0]["text"], "C++");
    let _ = process(session, KEY_ESCAPE);

    // Enable inflexible mode (Ctrl+X while composing `zsrs`) so 4-key fixed phrase takes #1.
    let _ = type_keys(session, b"zsrs");
    let r_inf = process_mod(session, u32::from(b'x'), MOD_CTRL);
    assert_eq!(get_config()["shuangpin_inflexible"], true);
    assert_eq!(r_inf["candidates"][0]["text"], "这是人性的扭曲还是道德的沦丧");
    let _ = process_mod(session, u32::from(b'x'), MOD_CTRL);
    assert_eq!(get_config()["shuangpin_inflexible"], false);
    let _ = process(session, KEY_ESCAPE);

    // 2. Inline backtick aux (`hao`nz` -> `好`, `youli`h` -> `有利`).
    let r = type_keys(session, b"hao`nz");
    assert_eq!(r["candidates"][0]["text"], "好");
    let _ = process(session, KEY_ESCAPE);
    let r = type_keys(session, b"youli`h");
    assert_eq!(r["candidates"][0]["text"], "有利");
    let _ = process(session, KEY_ESCAPE);

    // 3. Fushai (`aux_filter`) mode: `he`k` -> `喝`.
    let mut cfg = get_config();
    cfg["shuangpin_mode"] = serde_json::json!("aux_filter");
    assert!(set_config(&cfg.to_string()));
    assert_eq!(get_config()["shuangpin_mode"], "aux_filter");
    let r = type_keys(session, b"he`k");
    assert_eq!(r["candidates"][0]["text"], "喝");
    let _ = process(session, KEY_ESCAPE);
    cfg["shuangpin_mode"] = serde_json::json!("hybrid");
    assert!(set_config(&cfg.to_string()));

    // 4. Live Ctrl+S toggle syncs back to `hime_get_config`.
    let _ = type_keys(session, b"long");
    let r_trad = process_mod(session, u32::from(b's'), MOD_CTRL);
    assert_eq!(r_trad["handled"], true);
    assert_eq!(get_config()["shuangpin_traditional"], true);
    let _ = process_mod(session, u32::from(b's'), MOD_CTRL);
    assert_eq!(get_config()["shuangpin_traditional"], false);
    let _ = process(session, KEY_ESCAPE);

    // 5. `Ctrl+T` pin persists strictly to `shuangpin/pins_pinyin.json`, not `pins.json`.
    let r_nh = type_keys(session, b"nihao");
    let cands = r_nh["candidates"].as_array().expect("candidates");
    if let Some(pos) = cands.iter().position(|c| c["text"] == "拟好") {
        for _ in 0..pos {
            let _ = process(session, KEY_ARROW_RIGHT);
        }
        let r_pin = process_mod(session, u32::from(b't'), MOD_CTRL);
        assert_eq!(r_pin["candidates"][0]["text"], "拟好");
        assert!(root.join("shuangpin/pins_pinyin.json").is_file());
        assert!(!root.join("shuangpin/pins.json").exists());
        // Unpin again so state stays clean.
        let _ = process_mod(session, u32::from(b't'), MOD_CTRL);
    } else {
        panic!("expected 拟好 in nihao candidates: {cands:?}");
    }
    let _ = process(session, KEY_ESCAPE);

    // 6. Special tools (`S123.45`, `U9b54`, `/orz`, `` `mumu ``).
    let r_num = type_keys(session, b"S123.45");
    assert_eq!(r_num["candidates"][0]["text"], "一百二十三点四五");
    let _ = process(session, KEY_ESCAPE);

    let r_uni = type_keys(session, b"U9b54");
    assert_eq!(r_uni["candidates"][0]["text"], "魔");
    let _ = process(session, KEY_ESCAPE);

    let r_sym = type_keys(session, b"/orz");
    assert!(!r_sym["candidates"].as_array().unwrap().is_empty());
    let _ = process(session, KEY_ESCAPE);

    let _ = process(session, KEY_BACKTICK);
    let r_rev = type_keys(session, b"mumu");
    let lin = r_rev["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["text"] == "林")
        .expect("林 in ZRLF reverse lookup");
    assert!(
        lin["comment"].as_str().unwrap_or("").contains("lin["),
        "comment={}",
        lin["comment"]
    );
    let _ = process(session, KEY_ESCAPE);

    // 7. English mixed input (`iPhone`) & smart `Shift+Uppercase` (`nihao` + `Shift+P` + idle `Shift+R`).
    let r_iphone = type_keys(session, b"iPhone");
    assert!(
        r_iphone["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["text"] == "iPhone"),
        "expected iPhone candidate: {}",
        r_iphone["candidates"]
    );
    let _ = process(session, KEY_ESCAPE);

    let _ = type_keys(session, b"nihao");
    let r_p = process_mod(session, u32::from(b'P'), MOD_SHIFT);
    assert_eq!(r_p["handled"], true);
    assert_eq!(r_p["commit_text"], "你好 P");
    let r_idle_r = process_mod(session, u32::from(b'R'), MOD_SHIFT);
    assert_eq!(r_idle_r["handled"], false, "idle Shift+R after uppercase passes through");

    hime_destroy_session(session);
    let _ = std::fs::remove_dir_all(&root);
}
