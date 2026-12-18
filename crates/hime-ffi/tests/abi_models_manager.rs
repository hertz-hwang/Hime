//! ABI integration test for `hime_models_status`, `hime_import_model`, and
//! `hime_remove_model`, including dynamic `.h4d` cache reload after startup.

use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::c_char;
use std::path::PathBuf;

use hime_ffi::{
    hime_free_string, hime_import_model, hime_models_status, hime_remove_model, hime_rerank_status,
    hime_set_data_dir, hime_set_model_path,
};

fn take_json(ptr: *mut c_char, what: &str) -> serde_json::Value {
    assert!(!ptr.is_null(), "{what} returned null");
    let text = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
    unsafe { hime_free_string(ptr) };
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what} returned invalid JSON: {e}"))
}

fn align64(n: usize) -> usize {
    (n + 63) & !63
}

fn minimal_hng_bytes() -> Vec<u8> {
    let vocab: usize = 4;
    let hot: usize = 3;
    let cpmap_len = 0x10000 * 2;
    let uni_len = vocab * 2;
    let bi_index_len = vocab * 4;
    let tri_dir_len = (vocab + 1) * 4;
    let hot_tri_len = hot * hot * 4;
    let meta = br#"{"format":"HFNGMF v1"}"#;
    let vocab_len = vocab * 4;

    let mut sect = [0usize; 13];
    let mut cursor = 256usize;
    for (i, len) in [
        cpmap_len,
        uni_len,
        bi_index_len,
        tri_dir_len,
        hot_tri_len,
        0,
        0,
        0,
        0,
        0,
        0,
        meta.len(),
        vocab_len,
    ]
    .into_iter()
    .enumerate()
    {
        sect[i] = cursor;
        cursor = align64(cursor + len);
    }
    let file_size = cursor;
    let mut out = vec![0u8; file_size];
    out[0..8].copy_from_slice(b"HFNGMF01");
    out[8..12].copy_from_slice(&1u32.to_le_bytes());
    out[12..16].copy_from_slice(&256u32.to_le_bytes());
    out[16..24].copy_from_slice(&(file_size as u64).to_le_bytes());
    out[24..28].copy_from_slice(&64u32.to_le_bytes());
    out[32..36].copy_from_slice(&(vocab as u32).to_le_bytes());
    out[36..40].copy_from_slice(&(hot as u32).to_le_bytes());
    out[48] = 3;
    out[49] = 16;
    out[52..54].copy_from_slice(&1u16.to_le_bytes());
    out[54..56].copy_from_slice(&2u16.to_le_bytes());
    for (i, &start) in sect.iter().enumerate() {
        out[56 + 8 * i..56 + 8 * i + 8].copy_from_slice(&(start as u64).to_le_bytes());
    }
    out[160..168].copy_from_slice(&(sect[6] as u64).to_le_bytes());
    out[168..176].copy_from_slice(&(meta.len() as u64).to_le_bytes());
    out[232..240].copy_from_slice(b"abi_hng\0");
    for chunk in out[sect[0]..sect[0] + cpmap_len].chunks_exact_mut(2) {
        chunk.copy_from_slice(&0xFFFFu16.to_le_bytes());
    }
    out[sect[11]..sect[11] + meta.len()].copy_from_slice(meta);
    out
}

fn minimal_h4d_bytes() -> Vec<u8> {
    let vocab = ['你', '好', '吗', '呀'];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"HMD4G02\0");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&(vocab.len() as u32).to_le_bytes());
    for c in vocab {
        bytes.extend_from_slice(&(c as u32).to_le_bytes());
    }
    let key = (0u64 << 39) | (1u64 << 26) | (2u64 << 13) | 3u64;
    let entry = (key << 12) | 370u64;
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&entry.to_le_bytes());
    bytes
}

fn minimal_hwng_bytes() -> Vec<u8> {
    // Minimal valid HFNGMF v2 word 3-gram (.hwng): 4-word vocab (<unk>, <s>, </s>, "你好").
    let words: [&str; 4] = ["<unk>", "<s>", "</s>", "你好"];
    let vocab = words.len();
    let hot = 3usize;
    let mut str_bytes = Vec::new();
    let mut offsets = Vec::with_capacity(vocab + 1);
    for w in &words {
        offsets.push(str_bytes.len() as u32);
        str_bytes.extend_from_slice(w.as_bytes());
    }
    offsets.push(str_bytes.len() as u32);

    let mut vocab_data = Vec::with_capacity((vocab + 1) * 4 + str_bytes.len());
    for off in offsets {
        vocab_data.extend_from_slice(&off.to_le_bytes());
    }
    vocab_data.extend_from_slice(&str_bytes);

    let slots = 16usize;
    let mask = slots - 1;
    let mut htab = vec![(0u32, 0u32); slots];
    for (id, w) in words.iter().enumerate() {
        // Matches word_lm::fast_hash64 (FNV-1a + Murmur3 finalizer).
        let mut h = 0xcbf29ce484222325u64;
        for &b in w.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51afd7ed558ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ceb9fe1a85ec53);
        h ^= h >> 33;
        let tag = (h >> 32) as u32;
        let mut pos = (h as usize) & mask;
        while htab[pos].1 != 0 {
            pos = (pos + 1) & mask;
        }
        htab[pos] = (tag, (id as u32) + 1);
    }
    let mut lookup = Vec::with_capacity(slots * 8);
    for (tag, id_p1) in htab {
        lookup.extend_from_slice(&tag.to_le_bytes());
        lookup.extend_from_slice(&id_p1.to_le_bytes());
    }

    let luts_len = 4 * 256 * 4;
    let uni_len = vocab * 4;
    let bi_index_len = vocab * 4;
    let tri_dir_len = (vocab + 1) * 4;
    let hot_tri_len = hot * hot * 4;
    let meta = br#"{"format":"HFNGMF v2","unit":"word"}"#;

    let raw_lens = [
        lookup.len(),
        vocab_data.len(),
        luts_len,
        uni_len,
        bi_index_len,
        tri_dir_len,
        hot_tri_len,
        0,
        0,
        0,
        0,
        0,
        0,
        meta.len(),
    ];
    let mut sect = [0usize; 14];
    let mut cursor = 256usize;
    for (i, len) in raw_lens.into_iter().enumerate() {
        sect[i] = cursor;
        cursor = align64(cursor + len);
    }
    let mut out = vec![0u8; cursor];
    out[0..8].copy_from_slice(b"HFNGMF02");
    out[8..12].copy_from_slice(&2u32.to_le_bytes());
    out[12..16].copy_from_slice(&256u32.to_le_bytes());
    out[16..24].copy_from_slice(&(cursor as u64).to_le_bytes());
    out[24..28].copy_from_slice(&64u32.to_le_bytes());
    out[28] = 1; // V2_UNIT_WORD
    out[29] = 3; // order
    out[30] = 4; // id_bytes
    out[31] = 8; // quant_bits
    out[32..36].copy_from_slice(&2u32.to_le_bytes()); // max_word_chars
    out[36..40].copy_from_slice(&(vocab as u32).to_le_bytes());
    out[40..44].copy_from_slice(&(hot as u32).to_le_bytes());
    out[56..60].copy_from_slice(&(slots as u32).to_le_bytes()); // word_hash_slots
    for (i, &start) in sect.iter().enumerate() {
        out[64 + 8 * i..72 + 8 * i].copy_from_slice(&(start as u64).to_le_bytes());
    }
    out[176..184].copy_from_slice(&(meta.len() as u64).to_le_bytes());
    out[224..233].copy_from_slice(b"abi_hwng\0");
    out[sect[0]..sect[0] + lookup.len()].copy_from_slice(&lookup);
    out[sect[1]..sect[1] + vocab_data.len()].copy_from_slice(&vocab_data);
    out[sect[13]..sect[13] + meta.len()].copy_from_slice(meta);
    out
}

#[test]
fn models_status_import_remove_and_delta4_hot_reload() {
    let root = PathBuf::from(std::env::temp_dir()).join(format!(
        "hime-abi-models-manager-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let data_dir = root.join("user_data");
    let offline_dir = root.join("offline");
    fs::create_dir_all(&offline_dir).unwrap();

    std::env::remove_var("HIME_SENTENCE_MODEL");
    std::env::remove_var("HIME_DELTA4");
    std::env::remove_var("HIME_WORD_LM");
    hime_core::delta4::reset_cache();
    hime_core::word_lm::reset_cache();

    let data_c = CString::new(data_dir.to_string_lossy().as_ref()).unwrap();
    unsafe {
        assert!(hime_set_data_dir(data_c.as_ptr()));
        assert!(hime_set_model_path(std::ptr::null()));
    }

    // 1. Fresh directory reports all three catalog models missing.
    let status = take_json(hime_models_status(), "hime_models_status");
    assert_eq!(
        status["repo_url"],
        "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram"
    );
    assert_eq!(status["all_installed"], false);
    assert_eq!(status["any_missing"], true);
    assert_eq!(status["missing_count"], 3);
    assert_eq!(status["assets"].as_array().unwrap().len(), 3);

    // Calling shared() before any .h4d / .hwng exists must NOT lock them to None forever.
    assert!(hime_core::delta4::shared().is_none());
    assert!(hime_core::word_lm::shared().is_none());

    // 2. Reject invalid file.
    let junk = offline_dir.join("bad.hng");
    fs::write(&junk, b"garbage").unwrap();
    let bad_req = CString::new(serde_json::json!({ "path": junk }).to_string()).unwrap();
    let bad_resp = take_json(unsafe { hime_import_model(bad_req.as_ptr()) }, "hime_import_model");
    assert_eq!(bad_resp["ok"], false);

    // 3. Import .hng (copy mode), .h4d (move mode), and .hwng (move mode).
    let hng_src = offline_dir.join("sentence-ngram.hng");
    let h4d_src = offline_dir.join("sentence-delta4.h4d");
    let hwng_src = offline_dir.join("word-ngram.hwng");
    fs::write(&hng_src, minimal_hng_bytes()).unwrap();
    fs::write(&h4d_src, minimal_h4d_bytes()).unwrap();
    fs::write(&hwng_src, minimal_hwng_bytes()).unwrap();

    // Set a broken override first to confirm importing .hng clears it.
    let junk_c = CString::new(junk.to_string_lossy().as_ref()).unwrap();
    assert!(unsafe { hime_set_model_path(junk_c.as_ptr()) });

    let req1 = CString::new(
        serde_json::json!({ "path": hng_src, "move_file": false, "expected_id": "sentence_ngram" })
            .to_string(),
    )
    .unwrap();
    let res1 = take_json(unsafe { hime_import_model(req1.as_ptr()) }, "hime_import_model");
    assert_eq!(res1["ok"], true, "{res1}");
    assert!(hng_src.is_file(), "copy mode preserves source");

    let req2 = CString::new(
        serde_json::json!({ "path": h4d_src, "move_file": true, "expected_id": "sentence_delta4" })
            .to_string(),
    )
    .unwrap();
    let res2 = take_json(unsafe { hime_import_model(req2.as_ptr()) }, "hime_import_model");
    assert_eq!(res2["ok"], true, "{res2}");
    assert!(!h4d_src.exists(), "move mode consumes staging file");

    let req3 = CString::new(
        serde_json::json!({ "path": hwng_src, "move_file": true, "expected_id": "word_ngram" })
            .to_string(),
    )
    .unwrap();
    let res3 = take_json(unsafe { hime_import_model(req3.as_ptr()) }, "hime_import_model");
    assert_eq!(res3["ok"], true, "{res3}");
    assert!(!hwng_src.exists(), "move mode consumes staging file");

    let status = take_json(hime_models_status(), "hime_models_status");
    assert_eq!(status["all_installed"], true);
    assert_eq!(status["any_missing"], false);
    assert_eq!(status["missing_count"], 0);

    // Before first decode, word_lm_status already probes header info while loaded stays false.
    let pre_rerank = take_json(hime_rerank_status(), "hime_rerank_status");
    assert_eq!(pre_rerank["word_lm"]["loaded"], false);
    assert_eq!(pre_rerank["word_lm"]["info"]["vocab"], 4);

    // Newly imported .h4d and .hwng are picked up by shared() and visible in hime_rerank_status!
    assert!(hime_core::delta4::shared().is_some());
    assert!(hime_core::word_lm::shared().is_some());
    let rerank = take_json(hime_rerank_status(), "hime_rerank_status");
    assert_eq!(rerank["delta4"]["loaded"], true);
    assert_eq!(rerank["delta4"]["info"]["entries"], 1);
    assert_eq!(rerank["word_lm"]["loaded"], true);
    assert_eq!(rerank["word_lm"]["info"]["vocab"], 4);

    // 4. Remove all models and verify clean state.
    let all_c = CString::new("all").unwrap();
    let rm = take_json(unsafe { hime_remove_model(all_c.as_ptr()) }, "hime_remove_model");
    assert_eq!(rm["ok"], true);
    assert_eq!(rm["removed"].as_array().unwrap().len(), 3);

    let status = take_json(hime_models_status(), "hime_models_status");
    assert_eq!(status["all_installed"], false);
    assert_eq!(status["missing_count"], 3);
    assert!(hime_core::delta4::loaded().is_none());
    assert!(hime_core::word_lm::loaded().is_none());

    // 5. Directory offline import installs all three models in one call.
    fs::write(offline_dir.join("sentence-delta4.h4d"), minimal_h4d_bytes()).unwrap();
    fs::write(offline_dir.join("word-ngram.hwng"), minimal_hwng_bytes()).unwrap();
    let dir_req = CString::new(serde_json::json!({ "path": offline_dir }).to_string()).unwrap();
    let dir_res = take_json(unsafe { hime_import_model(dir_req.as_ptr()) }, "hime_import_model");
    assert_eq!(dir_res["ok"], true, "{dir_res}");
    assert_eq!(dir_res["imported"].as_array().unwrap().len(), 3);
    assert_eq!(
        take_json(hime_models_status(), "hime_models_status")["all_installed"],
        true
    );

    unsafe {
        assert!(hime_set_data_dir(std::ptr::null()));
    }
    let _ = fs::remove_dir_all(&root);
}
