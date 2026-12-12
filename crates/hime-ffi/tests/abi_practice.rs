//! End-to-end smoke test for the 跟打 ABI: the helper process loads a text,
//! forwards a key and the editor text, finishes a run and reads the record
//! back. One test because the practice host is global state.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use hime_ffi::{hime_free_string, hime_practice, hime_practice_save};

fn take_json(ptr: *mut c_char) -> serde_json::Value {
    assert!(!ptr.is_null(), "hime_practice returned null");
    let json = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&json).expect("answer is JSON")
}

fn call(body: serde_json::Value) -> serde_json::Value {
    let request = CString::new(body.to_string()).unwrap();
    take_json(unsafe { hime_practice(request.as_ptr()) })
}

#[test]
fn practice_flow_through_c_abi() {
    let root = std::env::temp_dir().join(format!("hime-abi-practice-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::env::set_var("HIME_CONFIG_HOME", &root);

    assert!(unsafe { hime_practice(std::ptr::null()) }.is_null());

    let bad = call(serde_json::json!({ "op": "nope" }));
    assert_eq!(bad["ok"], false);
    assert!(bad["error"].as_str().is_some());

    let loaded = call(serde_json::json!({
        "op": "load",
        "text": "你好",
        "title": "接口测试",
        "options": { "replace_spaces": true, "replace_symbols": true }
    }));
    assert_eq!(loaded["ok"], true);
    assert_eq!(loaded["state"]["status"], "ready");
    assert_eq!(loaded["state"]["chars"], 2);

    // Keys are counted separately from the editor text, exactly as the
    // window forwards them.
    call(serde_json::json!({ "op": "key", "name": "a", "composing": false }));
    let half = call(serde_json::json!({ "op": "text", "text": "你" }));
    assert_eq!(half["state"]["status"], "running");
    assert_eq!(half["state"]["marks"][0]["kind"], "correct");
    assert_eq!(half["state"]["metrics"]["typed"], 1);

    let finished = call(serde_json::json!({ "op": "text", "text": "你好" }));
    assert_eq!(finished["state"]["status"], "finished");
    assert_eq!(finished["state"]["today"]["correct"], 2);
    assert_eq!(finished["finished_record"]["title"], "接口测试");

    let records = call(serde_json::json!({ "op": "records", "offset": 0, "limit": 10 }));
    assert_eq!(records["records"]["total"], 1);
    assert_eq!(records["records"]["records"][0]["title"], "接口测试");

    let progress = call(serde_json::json!({ "op": "progress" }));
    assert_eq!(progress["progress"].as_array().unwrap().len(), 1);

    let shared = call(serde_json::json!({ "op": "share" }));
    assert!(shared["text"].as_str().unwrap().contains("接口测试"));

    // Built-in drills and random article through the C ABI.
    let front = call(serde_json::json!({ "op": "drill", "kind": "front" }));
    assert_eq!(front["state"]["title"], "常用单字前500 10字乱序");
    assert_eq!(front["state"]["count"], 50);
    assert_eq!(front["state"]["chars"], 10);

    let random = call(serde_json::json!({ "op": "drill", "kind": "random_article" }));
    assert_eq!(random["ok"], true);
    assert!(!random["state"]["text"].as_str().unwrap().is_empty());

    // Criteria update and book library management under <HIME_CONFIG_HOME>/articles.
    let criteria = call(serde_json::json!({
        "op": "set_criteria",
        "criteria": {
            "enabled": true,
            "speed": 30.0,
            "keystroke": 2.0,
            "accuracy": 95.0,
            "target_count": 2,
            "action": "retry"
        }
    }));
    assert_eq!(criteria["state"]["criteria"]["enabled"], true);
    assert_eq!(criteria["state"]["criteria"]["target_count"], 2);

    let uploaded = call(serde_json::json!({
        "op": "upload_book",
        "title": "测试书",
        "text": "子曰学而时习之不亦说乎",
        "paragraph_size": 4
    }));
    assert_eq!(uploaded["books"].as_array().unwrap().len(), 1);
    let file_name = uploaded["books"][0]["file_name"].as_str().unwrap().to_string();
    assert!(root.join("articles").join(&file_name).is_file());

    let updated = call(serde_json::json!({
        "op": "update_book",
        "file_name": file_name,
        "paragraph_size": 5,
        "start_paragraph": 1
    }));
    assert_eq!(updated["books"][0]["paragraph_size"], 5);
    assert_eq!(updated["books"][0]["current_paragraph"], 1);

    let started = call(serde_json::json!({
        "op": "start_book",
        "file_name": file_name
    }));
    assert_eq!(started["state"]["title"], "测试书");
    assert_eq!(started["state"]["identity"], 2);

    let after_delete = call(serde_json::json!({
        "op": "delete_book",
        "file_name": file_name
    }));
    assert!(after_delete["books"].as_array().unwrap().is_empty());

    // A posted 段 block: title line, body and a trailing 第x段 marker line
    // (the label may be digits or letters). Only the body becomes typing
    // text, kept as the one 段 it was posted as.
    let posted = call(serde_json::json!({
        "op": "load",
        "text": "接口测试标题\n正文一句。\n-----第999段-共5字"
    }));
    assert_eq!(posted["state"]["title"], "接口测试标题");
    assert_eq!(posted["state"]["text"], "正文一句。");
    assert_eq!(posted["state"]["chars"], 5);
    assert_eq!(posted["state"]["marker_paragraph"], "999");

    let lettered = call(serde_json::json!({
        "op": "load",
        "text": "字母段号\n正文一句。\n-----第hb段-共5字"
    }));
    assert_eq!(lettered["state"]["title"], "字母段号");
    assert_eq!(lettered["state"]["text"], "正文一句。");
    assert_eq!(lettered["state"]["marker_paragraph"], "hb");

    assert!(hime_practice_save());
    std::fs::remove_dir_all(root).ok();
}
