//! End-to-end C ABI tests for the dynamic word-level user lexicon (Hime-BMR):
//! `hime_user_lexicon_status`, `hime_user_lexicon_query`,
//! `hime_user_lexicon_edit`, `hime_user_lexicon_ensure_dir`,
//! `hime_user_lexicon_save`, progressive same-composition learning,
//! cross-scheme sharing (Quanpin <-> Flypy), Backspace undo rollback, and
//! `Ctrl+K` deletion. Kept to one #[test] because engine & config dir are
//! process globals.

use std::env;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;

use hime_ffi::{
    hime_create_session, hime_destroy_session, hime_free_string, hime_process_key,
    hime_select_scheme, hime_user_lexicon_edit, hime_user_lexicon_ensure_dir,
    hime_user_lexicon_query, hime_user_lexicon_save, hime_user_lexicon_status,
};

const KEY_BACKSPACE: u32 = 8;
const KEY_ESCAPE: u32 = 27;
const KEY_PAGE_DOWN: u32 = 61;
const MOD_CTRL: u32 = 2;

fn take(ptr: *mut c_char, what: &str) -> String {
    assert!(!ptr.is_null(), "{what} returned null");
    let text = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    unsafe { hime_free_string(ptr) };
    text
}

fn take_json(ptr: *mut c_char, what: &str) -> serde_json::Value {
    let text = take(ptr, what);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what} returned invalid JSON: {e}"))
}

fn status() -> serde_json::Value {
    take_json(hime_user_lexicon_status(), "hime_user_lexicon_status")
}

fn query(json: &str) -> serde_json::Value {
    let c = CString::new(json).unwrap();
    take_json(
        unsafe { hime_user_lexicon_query(c.as_ptr()) },
        "hime_user_lexicon_query",
    )
}

fn edit(json: &str) -> bool {
    let c = CString::new(json).unwrap();
    unsafe { hime_user_lexicon_edit(c.as_ptr()) }
}

fn select(dir: &str) -> bool {
    let path = CString::new(dir).unwrap();
    unsafe { hime_select_scheme(path.as_ptr()) }
}

fn process(session: u64, key: u32, mods: u32) -> serde_json::Value {
    take_json(hime_process_key(session, key, mods), "hime_process_key")
}

fn type_str(session: u64, s: &str) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for b in s.bytes() {
        last = process(session, u32::from(b), 0);
    }
    last
}

fn find_and_select(session: u64, mut resp: serde_json::Value, target: &str) -> serde_json::Value {
    for _ in 0..20 {
        if let Some(arr) = resp["candidates"].as_array() {
            if let Some(idx) = arr.iter().position(|c| c["text"].as_str() == Some(target)) {
                return process(session, u32::from(b'1') + idx as u32, 0);
            }
        }
        let prev_page = resp["page"].as_u64().unwrap_or(0);
        resp = process(session, KEY_PAGE_DOWN, 0);
        if resp["page"].as_u64().unwrap_or(0) == prev_page {
            break;
        }
    }
    panic!("target {target:?} not found; last response: {resp}");
}

#[test]
fn user_lexicon_abi_management_learning_undo_and_ctrl_k() {
    let root = env::temp_dir().join(format!("hime-abi-ulex-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    env::set_var("HIME_CONFIG_HOME", &root);

    let expected: PathBuf = root.join("userDict").join("user_dict.hud");
    let s = status();
    assert_eq!(s["active"], false);
    assert_eq!(s["path"].as_str(), Some(expected.to_string_lossy().as_ref()));
    assert_eq!(s["info"]["exists"], false);

    // Ensure dir creates folder without writing file.
    assert_eq!(
        take(hime_user_lexicon_ensure_dir(), "hime_user_lexicon_ensure_dir"),
        expected.to_string_lossy()
    );
    assert!(root.join("userDict").is_dir());
    assert!(!expected.exists());

    // Management CRUD round-trip over C ABI.
    assert!(edit(r#"{"action":"add","code":"ling bai","text":"灵摆","count":2}"#));
    assert!(expected.is_file());
    let q = query(r#"{"query":"灵摆"}"#);
    assert_eq!(q["total"], 1, "{q}");
    assert_eq!(q["entries"][0]["pinyin"], "ling bai");
    assert_eq!(q["entries"][0]["text"], "灵摆");
    assert_eq!(q["entries"][0]["commits"], 2);
    assert_eq!(q["entries"][0]["origin"], "manual");

    assert!(edit(r#"{"action":"set","code":"lingbai","text":"灵摆","count":5}"#));
    assert_eq!(query(r#"{"query":"lingbai"}"#)["entries"][0]["commits"], 5);
    assert!(hime_user_lexicon_save());

    assert!(edit(r#"{"action":"delete","text":"灵摆"}"#));
    assert_eq!(query(r#"{}"#)["total"], 0);

    // Bad edits rejected cleanly.
    assert!(!edit(r#"{"action":"add","code":"ling","text":"灵摆"}"#));
    assert!(!edit(r#"{"action":"add","code":"ling bai","text":"ab"}"#));
    assert!(!edit("not json"));

    // Corrupt file blocks writes until clear.
    std::fs::write(&expected, b"junk-bytes").unwrap();
    assert!(status()["info"]["error"].is_string());
    assert!(!hime_user_lexicon_save());
    assert!(!edit(r#"{"action":"add","code":"ling bai","text":"灵摆"}"#));
    assert!(edit(r#"{"action":"clear"}"#));
    assert!(status()["info"]["error"].is_null());

    // Live scheme activation & end-to-end Quanpin -> Flypy learning.
    let schemes = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/schemes");
    assert!(select(&format!("{schemes}/liuli_v1")));
    assert_eq!(status()["active"], false, "Xingma table scheme does not activate user lexicon");

    assert!(select(&format!("{schemes}/pinyin")));
    assert_eq!(status()["active"], true, "Quanpin activates user lexicon");
    let sid = hime_create_session();
    assert_ne!(sid, 0);

    // Progressive same-composition assembly: `lingbai` -> pick `灵` then `摆`.
    let r = type_str(sid, "lingbai");
    assert_eq!(r["candidates"][0]["text"], "零百");
    let r = find_and_select(sid, r, "灵");
    let r = find_and_select(sid, r, "摆");
    assert_eq!(r["commit_text"], "灵摆");
    assert_eq!(query(r#"{"query":"灵摆"}"#)["total"], 1);

    // Immediate 2x idle Backspace rolls back the mistyped commit!
    assert_eq!(process(sid, KEY_BACKSPACE, 0)["handled"], false);
    assert_eq!(process(sid, KEY_BACKSPACE, 0)["handled"], false);
    assert_eq!(query(r#"{"query":"灵摆"}"#)["total"], 0);

    // Re-assemble `灵摆` cleanly.
    let r = type_str(sid, "lingbai");
    let r = find_and_select(sid, r, "灵");
    let r = find_and_select(sid, r, "摆");
    assert_eq!(r["commit_text"], "灵摆");

    // 1st hit: `零百` stays #1, `灵摆` appears on page 1.
    let r1 = type_str(sid, "lingbai");
    assert_eq!(r1["candidates"][0]["text"], "零百");
    assert!(
        r1["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["text"] == "灵摆"),
        "{r1}"
    );

    // 2nd hit promotes `灵摆` to #1!
    let r = find_and_select(sid, r1, "灵摆");
    assert_eq!(r["commit_text"], "灵摆");
    let r2 = type_str(sid, "lingbai");
    assert_eq!(r2["candidates"][0]["text"], "灵摆", "{r2}");
    process(sid, KEY_ESCAPE, 0);

    // Flush & switch to Flypy Shuangpin: `lkbd` immediately shares `灵摆` at #1!
    hime_destroy_session(sid);
    assert!(select(&format!("{schemes}/flypy")));
    assert_eq!(status()["active"], true);
    let sid_sp = hime_create_session();
    let r_sp = type_str(sid_sp, "lkbd");
    assert_eq!(r_sp["candidates"][0]["text"], "灵摆", "{r_sp}");

    // `Ctrl+K` removes `灵摆` immediately!
    let r_del = process(sid_sp, u32::from(b'k'), MOD_CTRL);
    assert_eq!(r_del["candidates"][0]["text"], "零百", "{r_del}");
    assert_eq!(query(r#"{"query":"灵摆"}"#)["total"], 0);

    hime_destroy_session(sid_sp);
    let _ = std::fs::remove_dir_all(&root);
}
