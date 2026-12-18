//! ABI test for the whole-sentence rerank assets (plan Phase 2 items 2/3,
//! SPEC §7.3/§7.7): `hime_rerank_status` reports the char 4-gram delta table,
//! the 形码整句 word-edge graph and the session Cache LM.
//!
//! Kept to a single `#[test]` because the engine and the data folder are
//! process globals shared by every test in this binary.

use std::ffi::CStr;
use std::os::raw::c_char;

use hime_ffi::{
    hime_create_session, hime_free_string, hime_rerank_status, hime_select_scheme,
};

/// Take ownership of a returned JSON string, free it, parse it.
fn take_json(ptr: *mut c_char) -> serde_json::Value {
    assert!(!ptr.is_null(), "hime_rerank_status returned null");
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&text).expect("hime_rerank_status returned invalid JSON")
}

fn rerank_status() -> serde_json::Value {
    take_json(hime_rerank_status())
}

#[test]
fn rerank_status_describes_delta4_word_edges_and_cache() {
    // Pin the data folder so the test never touches ~/.config.
    let root = std::env::temp_dir().join(format!("hime-abi-rerank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::env::set_var("HIME_CONFIG_HOME", &root);

    // Before any engine exists the document shape is complete: delta4 is
    // reported (path or error), word_edges is null, and the cache is inactive.
    let status = rerank_status();
    let delta4 = &status["delta4"];
    assert!(delta4.get("enabled").is_some(), "{status}");
    assert!(delta4.get("path").is_some());
    assert!(delta4.get("loaded").is_some());
    assert!(delta4.get("info").is_some());
    let word_lm = &status["word_lm"];
    assert!(word_lm.get("enabled").is_some(), "{status}");
    assert!(word_lm.get("path").is_some());
    assert!(word_lm.get("loaded").is_some());
    assert!(word_lm.get("info").is_some());
    assert!(status["word_edges"].is_null(), "no scheme selected yet");
    let cache = &status["cache_lm"];
    assert_eq!(cache["active"], false);
    assert_eq!(cache["window"].as_u64(), Some(64));
    assert_eq!(cache["max_tracked"].as_u64(), Some(512));
    assert_eq!(cache["characters"].as_u64(), Some(0));
    assert_eq!(cache["top"].as_array().map(Vec::len), Some(0));

    // Selecting the shipped 形码整句 scheme exposes its word graph and creates
    // sessions that hold a (still empty) Cache LM.
    let Some(model) = hime_core::ngram::find_model_path() else {
        eprintln!("skip: no .hng model (set HIME_SENTENCE_MODEL or add data/sentence-ngram.hng)");
        let _ = std::fs::remove_dir_all(&root);
        return;
    };
    std::env::set_var("HIME_SENTENCE_MODEL", &model);
    let scheme = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/schemes/liuli_v1_sentence"
    ));
    let c_scheme = std::ffi::CString::new(scheme.to_string_lossy().as_bytes()).unwrap();
    assert!(
        unsafe { hime_select_scheme(c_scheme.as_ptr()) },
        "selecting the shipped 形码整句 scheme must succeed when the model is present"
    );
    assert_ne!(hime_create_session(), 0);

    let status = rerank_status();
    let edges = &status["word_edges"];
    assert_eq!(edges["active"], true, "形码整句 decodes from its word graph: {status}");
    assert!(edges["entries"].as_u64().unwrap() > 0);
    assert!(edges["max_code_length"].as_u64().unwrap() > 0);
    assert!(edges.get("from_sidecar").is_some());
    assert!(edges.get("has_association").is_some());
    assert_eq!(status["cache_lm"]["active"], true, "a sentence session holds a cache");
    assert_eq!(status["cache_lm"]["characters"].as_u64(), Some(0), "nothing typed yet");

    let _ = std::fs::remove_dir_all(&root);
}
