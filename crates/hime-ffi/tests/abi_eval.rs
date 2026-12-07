//! ABI tests for the whole-sentence evaluation (SPEC §11): `hime_eval_status`,
//! `hime_eval_run` and `hime_eval_export`.
//!
//! Kept to a single `#[test]` because the evaluator reads process-global state
//! (the data folder, the model resolution) that the other ABI tests in this
//! binary also touch.

use std::env;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use hime_ffi::{
    hime_eval_export, hime_eval_run, hime_eval_status, hime_free_string, hime_set_model_path,
};

/// Both tests repoint the process data folder, so they take turns.
static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn take_json(ptr: *mut c_char, what: &str) -> serde_json::Value {
    assert!(!ptr.is_null(), "{what} returned null");
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what} returned invalid JSON: {e}"))
}

fn run(request: &str) -> *mut c_char {
    let c = CString::new(request).unwrap();
    unsafe { hime_eval_run(c.as_ptr()) }
}

fn export(request: &str) -> *mut c_char {
    let c = CString::new(request).unwrap();
    unsafe { hime_eval_export(c.as_ptr()) }
}

/// The status call always answers, even when the corpus or model is missing:
/// the panel needs a reply to decide what to show.
#[test]
fn eval_status_and_run() {
    let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = env::temp_dir().join(format!("hime-abi-eval-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    env::set_var("HIME_CONFIG_HOME", &root);

    let status = take_json(hime_eval_status(), "hime_eval_status");
    assert!(status.get("schemes").is_some(), "status always lists schemes");
    assert!(status.get("corpus").is_some());
    assert!(status.get("model").is_some());

    // The bundled sentence schemes must appear even though the user's data
    // folder is empty — the panel shows them out of the box.
    let dirs: Vec<&str> = status["schemes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scheme| scheme["dir"].as_str().unwrap())
        .collect();
    assert!(dirs.contains(&"pinyin"), "bundled 全拼 missing: {dirs:?}");
    assert!(
        dirs.contains(&"liuli_v1_sentence"),
        "bundled 形码整句 missing: {dirs:?}"
    );
    // A word-table scheme has no whole-sentence stage and must not be listed.
    assert!(!dirs.contains(&"liuli_v1"), "word table listed: {dirs:?}");

    // A scheme dropped into the user data folder is listed too.
    let user_scheme = root.join("schemes/userpin");
    std::fs::create_dir_all(&user_scheme).unwrap();
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::copy(
        repo.join("data/schemes/pinyin/metadata.toml"),
        user_scheme.join("metadata.toml"),
    )
    .unwrap();
    std::fs::copy(
        repo.join("data/schemes/pinyin/py.hdict"),
        user_scheme.join("py.hdict"),
    )
    .unwrap();
    let status = take_json(hime_eval_status(), "hime_eval_status");
    let dirs: Vec<&str> = status["schemes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scheme| scheme["dir"].as_str().unwrap())
        .collect();
    assert!(dirs.contains(&"userpin"), "user scheme missing: {dirs:?}");

    // An unknown scheme is refused rather than scored as zero.
    assert!(run(r#"{"scheme":"does-not-exist"}"#).is_null());

    // A null pointer is refused.
    assert!(unsafe { hime_eval_run(std::ptr::null()) }.is_null());

    // Malformed JSON is refused.
    assert!(run("{not json}").is_null());

    let _ = std::fs::remove_dir_all(&root);
    unsafe { hime_set_model_path(std::ptr::null()) };
}

/// With a real model and the bundled corpus, a run reports a consistent
/// breakdown. Skips when this machine has no model.
#[test]
fn eval_run_reports_a_real_scheme() {
    let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let model = match hime_core::ngram::find_model_path() {
        Some(path) => path,
        None => {
            eprintln!("skipping: no n-gram model on this machine");
            return;
        }
    };
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scheme_dir = repo.join("data/schemes/pinyin");
    if !scheme_dir.join("metadata.toml").is_file() {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    }

    // Point the data folder at a scratch tree holding a copy of the scheme,
    // so the test does not depend on ~/.config.
    let root = env::temp_dir().join(format!("hime-abi-eval-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("schemes")).unwrap();
    let target = root.join("schemes/pinyin");
    std::fs::create_dir_all(&target).unwrap();
    for name in ["metadata.toml", "py.hdict"] {
        let source = scheme_dir.join(name);
        if source.is_file() {
            std::fs::copy(source, target.join(name)).unwrap();
        }
    }
    // The lexicon prefers its compiled index; copy it beside the table so the
    // scratch scheme loads the same way the bundled one does.
    let index = scheme_dir.join("py.hidx");
    if index.is_file() {
        std::fs::copy(index, target.join("py.hidx")).unwrap();
    }
    env::set_var("HIME_CONFIG_HOME", &root);

    let request = format!(
        r#"{{"scheme":"pinyin","limit":20,"model":{:?}}}"#,
        model.display().to_string()
    );
    let value = take_json(run(&request), "hime_eval_run");
    assert_eq!(value["scheme"], "pinyin");
    assert_eq!(value["total"], 20);
    assert_eq!(value["unencodable"], 0, "全拼 spells every corpus line");
    let top1 = value["top1"].as_u64().unwrap();
    let top5 = value["top5"].as_u64().unwrap();
    let any = value["top_any"].as_u64().unwrap();
    assert!(top1 <= top5 && top5 <= any && any <= 20);
    // The reported percentage must be the one a reader can recompute.
    let percent = value["top1_percent"].as_f64().unwrap();
    assert!((percent - top1 as f64 / 20.0 * 100.0).abs() < 1e-6, "{percent}");
    assert!(value["mean_keys_per_char"].as_f64().unwrap() > 1.0);
    // 键均当量 is a mean of priced letter pairs, so it stays inside the range
    // data/equivalence.txt gives letters, and never comes back null.
    let equiv = value["mean_equiv_per_key"]
        .as_f64()
        .expect("letters always pair");
    assert!(
        (1.0..=2.1).contains(&equiv),
        "键均当量 {equiv} outside the table range"
    );
    assert!(value["corpus"].as_str().is_some_and(|c| c.ends_with(".jsonl")));

    let _ = std::fs::remove_dir_all(&root);
    unsafe { hime_set_model_path(std::ptr::null()) };
    env::remove_var("HIME_CONFIG_HOME");
}

/// `hime_eval_export` writes one row per 错句, in the four columns the sheet
/// needs, and reuses the rows of the run it follows. Skips when this machine
/// has no model.
#[test]
fn eval_export_writes_the_miss_rows() {
    let _guard = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let model = match hime_core::ngram::find_model_path() {
        Some(path) => path,
        None => {
            eprintln!("skipping: no n-gram model on this machine");
            return;
        }
    };
    let out = env::temp_dir().join(format!("hime-abi-eval-miss-{}.tsv", std::process::id()));
    let _ = std::fs::remove_file(&out);

    let request = format!(
        r#"{{"scheme":"pinyin","limit":200,"model":{:?},"path":{:?}}}"#,
        model.display().to_string(),
        out.to_str().unwrap()
    );
    let answer = take_json(export(&request), "hime_eval_export");
    assert_eq!(answer["scheme"], "pinyin");
    assert_eq!(answer["path"], out.to_str().unwrap());

    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with('\u{feff}'), "a spreadsheet needs the BOM");
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("\u{feff}原句\t编码串\t实际首选\t正确候选实际排位")
    );
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split('\t').collect()).collect();
    assert_eq!(
        rows.len(),
        answer["misses"].as_u64().unwrap() as usize,
        "the reply counts the rows it wrote"
    );
    // 全拼 does not rank every line first, so a 200-line slice has rows to check.
    assert!(!rows.is_empty());
    for row in &rows {
        assert_eq!(row.len(), 4, "every row has the four columns: {row:?}");
        assert!(!row[0].is_empty(), "原句");
        assert!(!row[1].is_empty(), "编码串");
        // The first candidate is wrong by definition; rank 0 = not in the list.
        let rank: usize = row[3].parse().expect("a rank");
        assert_ne!(rank, 1, "{row:?}");
        assert!(row[2] != row[0], "首选非正确的句子不该出现在表里: {row:?}");
    }

    // The run's own number is the one the export describes: misses = scored -
    // top1, so a row count read from the file cannot disagree with the panel.
    let run_request = format!(
        r#"{{"scheme":"pinyin","limit":200,"model":{:?}}}"#,
        model.display().to_string()
    );
    let score = take_json(run(&run_request), "hime_eval_run");
    assert_eq!(
        score["misses"].as_u64().unwrap(),
        answer["misses"].as_u64().unwrap()
    );
    assert_eq!(
        score["misses"].as_u64().unwrap(),
        score["total"].as_u64().unwrap()
            - score["top1"].as_u64().unwrap()
            - score["unencodable"].as_u64().unwrap()
    );

    // Exporting after that run writes the same rows again: they come from the
    // run the panel is showing, so the file and the screen cannot disagree and
    // the corpus is not decoded twice.
    let answer = take_json(
        unsafe { hime_eval_export(CString::new(request).unwrap().as_ptr()) },
        "hime_eval_export",
    );
    assert_eq!(answer["misses"], score["misses"]);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), text);

    let _ = std::fs::remove_file(&out);
    unsafe { hime_set_model_path(std::ptr::null()) };
}
