use std::sync::Arc;

use crate::config::Config;
use crate::dictionary::Dictionary;
use crate::pinyin::{DoublePinyin, PinyinLexicon};
use crate::session::Session;
use crate::shuangpin::ShuangpinAssets;
use crate::{KEY_BACKSPACE, KEY_ENTER, KEY_ESCAPE, MOD_CTRL, MOD_SHIFT};

use super::*;

fn sample_xingma_dict() -> Arc<Dictionary> {
    let tsv = "a\t工\t100\naa\t式\t90\npms\t你好\t100\npms\t你号\t50\nsdf\t世界\t100\n";
    Arc::new(Dictionary::parse_str(tsv).expect("sample xingma dict"))
}

fn sample_pinyin_lexicon() -> Arc<PinyinLexicon> {
    let table = "你好\tnihao\t1000\n你号\tnihao\t200\n今天\tjintian\t900\n用\tyong\t800\n写\txie\t700\n了\tle\t900\n";
    Arc::new(PinyinLexicon::parse(table))
}

fn switchless_on_settings() -> SwitchlessSettings {
    SwitchlessSettings {
        enabled: true,
        show_live_preview: true,
        endpoint: "https://api.example.com/v1".to_owned(),
        api_key: "sk-test-secret-key-1234567890".to_owned(),
        model: "gpt-4o-mini".to_owned(),
        target_languages: vec!["zh-Hans".to_owned(), "ja".to_owned()],
        ..SwitchlessSettings::default()
    }
}

fn type_str(session: &mut Session, text: &str) {
    for b in text.bytes() {
        let (key, mods) = if b.is_ascii_uppercase() {
            (u32::from(b), MOD_SHIFT)
        } else {
            (u32::from(b), 0)
        };
        let resp = session.process_key_with_modifiers(key, mods);
        assert!(!resp.handled, "switchless mode must pass ASCII key {b} through");
        assert!(resp.commit_text.is_none());
        assert!(resp.preedit.is_empty());
    }
}

#[test]
fn mask_and_unmask_preserves_secrets_cards_emails_urls_code_and_paths() {
    let input = "send sk-proj-abc1234567890XYZ and alice@example.com card 4532-0151-1283-0366 \
                 check https://unimetype.com/docs and `cargo test` at ~/workspace/Hime @hertz_dev";
    let masked = mask_text(input, true);
    assert!(!masked.masked.contains("sk-proj-"));
    assert!(!masked.masked.contains("alice@example.com"));
    assert!(!masked.masked.contains("4532-0151-1283-0366"));
    assert!(!masked.masked.contains("https://unimetype.com/docs"));
    assert!(!masked.masked.contains("`cargo test`"));
    assert!(!masked.masked.contains("~/workspace/Hime"));
    assert!(!masked.masked.contains("@hertz_dev"));
    assert_eq!(masked.replacements.len(), 7);

    // Simulate LLM converting surrounding text while keeping placeholders (one with spaces).
    let simulated_llm = masked.masked.replacen("⟪P0⟫", "⟪ P0 ⟫", 1);
    let restored = unmask_text(&simulated_llm, &masked.replacements);
    assert_eq!(restored, input);

    // When privacy_masking is off, code/URL/path/handle stay protected while email/secret are left raw.
    let structural_only = mask_text("alice@example.com https://hime.dev `fn main()`", false);
    assert!(structural_only.masked.contains("alice@example.com"));
    assert!(!structural_only.masked.contains("https://hime.dev"));
    assert!(!structural_only.masked.contains("`fn main()`"));
}

#[test]
fn url_resolution_handles_bare_origins_v1_and_full_endpoints() {
    assert_eq!(
        resolve_chat_completions_url("http://127.0.0.1:11434"),
        "http://127.0.0.1:11434/v1/chat/completions"
    );
    assert_eq!(
        resolve_chat_completions_url("https://api.openai.com/v1/"),
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(
        resolve_chat_completions_url("https://custom.host/v1/chat/completions"),
        "https://custom.host/v1/chat/completions"
    );
    assert_eq!(
        resolve_models_url("https://api.deepseek.com/v1/chat/completions"),
        "https://api.deepseek.com/v1/models"
    );
    assert_eq!(
        resolve_models_url("127.0.0.1:1234"),
        "http://127.0.0.1:1234/v1/models"
    );
}

#[test]
fn short_v3_protocol_uses_zero_system_prompt_and_greedy_decoding() {
    let mut settings = switchless_on_settings();
    settings.protocol = ByokProtocol::UnimeTypeShortV3;
    settings.endpoint = "http://127.0.0.1:1234/v1".to_owned();
    settings.api_key.clear();
    settings.model = "unimetype-transliteration-4b".to_owned();

    let req = build_convert_request(
        &settings,
        &ConvertRequestInput {
            masked_draft: "jmtm yk Rust",
            context_before: Some("上文"),
            scheme_label: "双拼",
            local_preview: Some("今天用 Rust"),
            pinyin_hint: Some("jintian yong Rust"),
            local_alternatives: &[],
            app_name: Some("Antigravity"),
            bundle_id: Some("com.google.antigravity"),
        },
    )
    .expect("short-v3 request");

    let body: serde_json::Value = serde_json::from_str(&req.body).expect("json body");
    assert_eq!(body["temperature"], 0.0);
    let msgs = body["messages"].as_array().expect("messages array");
    assert_eq!(msgs.len(), 1, "short-v3 must have 0 system-prompt tokens");
    assert_eq!(msgs[0]["role"], "user");
    let content = msgs[0]["content"].as_str().unwrap();
    assert!(content.contains("[zh-Hans,ja]"));
    assert!(content.contains("jintian yong Rust"));
    assert!(req.headers.iter().all(|(k, _)| k != "Authorization"));
}

#[test]
fn short_v3_protocol_falls_back_to_openai_chat_for_general_llm_models() {
    let mut settings = switchless_on_settings();
    settings.protocol = ByokProtocol::UnimeTypeShortV3;
    settings.endpoint = "http://127.0.0.1:11234/v1".to_owned();
    settings.api_key.clear();
    settings.model = "Qwen3.8-Flash-Next".to_owned();
    settings.target_languages = vec!["zh-Hans".to_owned()];

    assert!(!is_short_v3_transliteration_model("Qwen3.8-Flash-Next"));
    assert!(is_short_v3_transliteration_model("unimetype-transliteration-4b"));
    assert!(is_short_v3_transliteration_model("UnimeType/Transliteration-2B"));

    let req = build_convert_request(
        &settings,
        &ConvertRequestInput {
            masked_draft: "nikeyigeizhegecangkutiyigeprma",
            context_before: None,
            scheme_label: "全拼",
            local_preview: None,
            pinyin_hint: None,
            local_alternatives: &[],
            app_name: Some("TextEdit"),
            bundle_id: Some("com.apple.TextEdit"),
        },
    )
    .expect("fallback openai_chat request");

    let body: serde_json::Value = serde_json::from_str(&req.body).expect("json body");
    let msgs = body["messages"].as_array().expect("messages array");
    assert_eq!(msgs.len(), 2, "general chat model must receive structured IME system prompt");
    assert_eq!(msgs[0]["role"], "system");
    assert!(msgs[0]["content"].as_str().unwrap().contains("Never explain"));
    assert!(msgs[1]["content"]
        .as_str()
        .unwrap()
        .contains("<hime_target>\nnikeyigeizhegecangkutiyigeprma\n</hime_target>"));

    // Local server presets must default to OpenAiChat so general local models work out of the box.
    for preset in BYOK_PRESETS {
        if matches!(preset.id, "lmstudio" | "mlx" | "ollama") {
            assert_eq!(preset.protocol, ByokProtocol::OpenAiChat);
        }
    }
}

#[test]
fn non_selection_context_before_strips_duplicate_trailing_target_and_output_prefix() {
    let mut settings = switchless_on_settings();
    settings.target_languages = vec!["zh-Hans".to_owned()];
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(settings));

    type_str(&mut session, "nikeyigeizhegecangkutiyigeprma");
    let outcome = session
        .switchless_prepare_convert(
            false,
            None,
            Some("请帮忙看一下：nikeyigeizhegecangkutiyigeprma"),
            Some("请帮忙看一下：nikeyigeizhegecangkutiyigeprma"),
        )
        .expect("prepare convert");
    match outcome {
        SwitchlessPrepareOutcome::Byok { http, .. } => {
            let body: serde_json::Value = serde_json::from_str(&http.body).expect("json");
            let usr = body["messages"][1]["content"].as_str().unwrap();
            assert!(usr.contains("context_before: 请帮忙看一下："));
            assert!(!usr.contains("context_before: 请帮忙看一下：nikeyigeizhegecangkutiyigeprma"));
        }
        other => panic!("expected Byok, got {other:?}"),
    }

    let echoed = serde_json::json!({
        "choices": [{
            "message": { "content": "Output: 你可以给这个仓库提一个 PR 吗" }
        }]
    })
    .to_string();
    let cleaned = extract_and_clean_response(&echoed, "nikeyigeizhegecangkutiyigeprma")
        .expect("strip echoed Output prefix");
    assert_eq!(cleaned, "你可以给这个仓库提一个 PR 吗");
}

#[test]
fn clean_llm_output_strips_think_tags_fences_and_stray_quotes() {
    let raw = serde_json::json!({
        "choices": [{
            "message": {
                "content": "<think>analyze pinyin</think>\n```\n\"你好 Rust\"\n```"
            }
        }]
    })
    .to_string();
    let cleaned = extract_and_clean_response(&raw, "nihao Rust").expect("clean output");
    assert_eq!(cleaned, "你好 Rust");
}

#[test]
fn xingma_session_live_preview_local_commit_and_revert() {
    let mut session = Session::with_config(sample_xingma_dict(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    type_str(&mut session, "pms");
    let preview = session.switchless_preview();
    assert!(preview.active);
    assert_eq!(preview.raw_draft, "pms");
    assert_eq!(preview.preview_text, "你好");
    assert_eq!(preview.route, RouteDecision::Local);
    assert!(!preview.has_unmatched);
    assert_eq!(preview.candidates.len(), 2);
    assert_eq!(preview.candidates[1].text, "你号");

    // Pick candidate #2 directly from preview strip.
    let picked = session.switchless_pick_candidate(1).expect("pick #2");
    assert_eq!(picked.commit_text, "你号");
    assert_eq!(picked.replace_utf16_len, 3);
    assert!(picked.can_revert);

    // Revert restores exact ASCII draft back into Shadow Buffer.
    let rev = session.switchless_revert().expect("revert");
    assert_eq!(rev.expected_committed, "你号");
    assert_eq!(rev.restore_text, "pms");
    assert_eq!(session.switchless_preview().raw_draft, "pms");

    // Smart single-tap Convert resolves pure 形码 in 0 ms locally!
    let outcome = session
        .switchless_prepare_convert(false, None, None, None)
        .expect("local convert");
    match outcome {
        SwitchlessPrepareOutcome::Local { commit_text, replace_utf16_len, .. } => {
            assert_eq!(commit_text, "你好");
            assert_eq!(replace_utf16_len, 3);
        }
        other => panic!("expected Local 0ms route, got {other:?}"),
    }
}

#[test]
fn pinyin_mixed_draft_routes_to_byok_with_masking_and_unmasking() {
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    type_str(&mut session, "jintian yong Rust sk-secret1234567890abcdef");
    let preview = session.switchless_preview();
    assert!(preview.active);
    assert_eq!(preview.route, RouteDecision::Byok);
    assert!(preview.preview_text.contains("今天"));
    assert!(preview.preview_text.contains("Rust"));

    let outcome = session
        .switchless_prepare_convert(false, None, Some("前文"), None)
        .expect("prepare byok");
    let request_id = match outcome {
        SwitchlessPrepareOutcome::Byok { request_id, http, .. } => {
            assert!(!http.body.contains("sk-secret1234567890abcdef"), "secret must be masked");
            assert!(http.body.contains("⟪P0⟫"));
            assert!(http.body.contains("local_ime_decode:"));
            assert!(http.body.contains("<hime_target>"));
            request_id
        }
        other => panic!("expected Byok route, got {other:?}"),
    };

    // Stale request id is rejected cleanly.
    assert!(session.switchless_complete_remote(request_id + 99, "bad").is_err());

    let remote_json = serde_json::json!({
        "choices": [{
            "message": { "content": "今天用 Rust ⟪P0⟫" }
        }]
    })
    .to_string();
    let applied = session
        .switchless_complete_remote(request_id, &remote_json)
        .expect("complete remote");
    assert_eq!(applied.commit_text, "今天用 Rust sk-secret1234567890abcdef");
    assert!(applied.can_revert);
}

#[test]
fn typo_unmatched_segment_highlights_error_and_backspace_fixes_it() {
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    type_str(&mut session, "nihaoq");
    let bad = session.switchless_preview();
    assert!(bad.has_unmatched);
    assert_eq!(bad.route, RouteDecision::Byok);

    // One Backspace removes the typo and restores clean Local 0 ms route!
    let resp = session.process_key(KEY_BACKSPACE);
    assert!(!resp.handled);
    let fixed = resp.switchless.expect("switchless preview");
    assert!(!fixed.has_unmatched);
    assert_eq!(fixed.preview_text, "你好");
    assert_eq!(fixed.route, RouteDecision::Local);

    // Enter / Escape / Ctrl chords clear Shadow Buffer cleanly.
    let _ = session.process_key(KEY_ENTER);
    assert!(!session.switchless_preview().active);

    type_str(&mut session, "nihao");
    let _ = session.process_key_with_modifiers(u32::from(b'c'), MOD_CTRL);
    assert!(!session.switchless_preview().active);

    type_str(&mut session, "nihao");
    let _ = session.process_key(KEY_ESCAPE);
    assert!(!session.switchless_preview().active);
}

#[test]
fn shuangpin_provides_pinyin_hint_to_byok_and_polish_falls_back_to_last_commit() {
    let flypy_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/schemes/flypy/shuangpin.toml");
    let map = DoublePinyin::load(&flypy_path).expect("load real flypy shuangpin.toml");
    let mut session = Session::shuangpin_with_assets(
        map,
        sample_pinyin_lexicon(),
        ShuangpinAssets::empty(),
        Config::default(),
    )
    .with_switchless_settings(Arc::new(switchless_on_settings()));

    type_str(&mut session, "nihc");
    let preview = session.switchless_preview();
    assert_eq!(preview.preview_text, "你好");
    assert_eq!(preview.route, RouteDecision::Local);

    // Force AI passes Shuangpin->Pinyin hint (`ni hao`)!
    let force_ai = session
        .switchless_prepare_convert(true, None, None, None)
        .expect("force ai");
    let req_id = match force_ai {
        SwitchlessPrepareOutcome::Byok { request_id, http, .. } => {
            assert!(http.body.contains("shuangpin_pinyin_hint:"));
            assert!(http.body.contains("ni hao"));
            request_id
        }
        other => panic!("expected Byok, got {other:?}"),
    };
    let _ = session
        .switchless_complete_remote(req_id, r#"{"choices":[{"message":{"content":"你好！"}}]}"#)
        .expect("complete");

    // With empty Shadow Buffer right after conversion, Polish targets last committed text
    // and includes recent `<voice>` samples plus 4-slot `<<<ALT>>>` prompt instructions!
    let polish = session
        .switchless_prepare_polish(None, None, None)
        .expect("polish after commit");
    let polish_req_id = match polish {
        SwitchlessPrepareOutcome::Byok { request_id, expected_original, action, http, .. } => {
            assert_eq!(action, SwitchlessActionKind::Polish);
            assert_eq!(expected_original, "你好！");
            assert!(http.body.contains("<<<ALT>>>"));
            assert!(http.body.contains("<voice>"));
            assert!(http.body.contains("<message>"));
            request_id
        }
        other => panic!("expected Polish Byok, got {other:?}"),
    };

    // Completing Polish with 4 `<<<ALT>>>` options stages the 4-slot picker in Rust.
    let polish_raw = serde_json::json!({
        "choices": [{
            "message": {
                "content": "你好！\n<<<ALT>>>\n你好\n<<<ALT>>>\n您好！\n<<<ALT>>>\n你好呀，最近怎么样？"
            }
        }]
    })
    .to_string();
    let polish_done = session
        .switchless_complete_remote(polish_req_id, &polish_raw)
        .expect("complete 4-slot polish");
    assert_eq!(polish_done.action, SwitchlessActionKind::Polish);
    assert_eq!(polish_done.polish_options.len(), 4);
    assert_eq!(polish_done.polish_options[0].label, "仅改错字");
    assert_eq!(polish_done.polish_options[1].label, "去水精简");
    assert_eq!(polish_done.polish_options[2].label, "职场专业");
    assert_eq!(polish_done.polish_options[3].label, "委婉得体");
    assert_eq!(polish_done.polish_options[2].text, "您好！");

    // Picking slot #3 (`index = 2`) commits in place and updates Revert!
    let picked_polish = session.switchless_pick_polish_option(2).expect("pick polish #3");
    assert_eq!(picked_polish.commit_text, "您好！");
    assert_eq!(picked_polish.expected_original, "你好！");
    assert!(picked_polish.can_revert);
}

#[test]
fn explain_builds_colleague_prompt_and_returns_display_only_text_with_unmasking() {
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    let outcome = session
        .switchless_prepare_explain(
            Some("check https://hime.dev/docs ECONNREFUSED"),
            Some("terminal error log"),
            None,
            Some("Ghostty"),
        )
        .expect("prepare explain");

    let req_id = match outcome {
        SwitchlessPrepareOutcome::Byok {
            request_id,
            action,
            replace_utf16_len,
            http,
            ..
        } => {
            assert_eq!(action, SwitchlessActionKind::Explain);
            assert_eq!(replace_utf16_len, 0, "Explain must never replace host text");
            let parsed: serde_json::Value = serde_json::from_str(&http.body).expect("json");
            assert_eq!(parsed["temperature"], 0.15);
            assert_eq!(parsed["max_tokens"], 1536);
            let sys = parsed["messages"][0]["content"].as_str().unwrap();
            assert!(sys.contains("Simplified Chinese (简体中文)"));
            assert!(sys.contains("colleague"));
            let usr = parsed["messages"][1]["content"].as_str().unwrap();
            assert!(usr.contains("app_name: Ghostty"));
            assert!(usr.contains("⟪P0⟫"));
            assert!(!usr.contains("https://hime.dev/docs"));
            request_id
        }
        other => panic!("expected Explain Byok, got {other:?}"),
    };

    let done = session
        .switchless_complete_remote(
            req_id,
            &serde_json::json!({
                "choices": [{
                    "message": { "content": "<think>short</think>连接 ⟪P0⟫ 被目标端口拒绝，通常是本地服务未启动。" }
                }]
            })
            .to_string(),
        )
        .expect("complete explain");
    assert_eq!(done.action, SwitchlessActionKind::Explain);
    assert_eq!(done.replace_utf16_len, 0);
    assert!(done.commit_text.is_empty());
    assert_eq!(
        done.explanation.as_deref(),
        Some("连接 https://hime.dev/docs 被目标端口拒绝，通常是本地服务未启动。")
    );
}

#[test]
fn openai_convert_prompt_includes_modular_invariants_xml_envelope_and_dynamic_max_tokens() {
    let settings = switchless_on_settings();
    let req = build_convert_request(
        &settings,
        &ConvertRequestInput {
            masked_draft: "zhe si senme qingkuang",
            context_before: Some("刚才看到一条消息"),
            scheme_label: "全拼",
            local_preview: None,
            pinyin_hint: None,
            local_alternatives: &[],
            app_name: Some("Antigravity"),
            bundle_id: Some("com.google.antigravity"),
        },
    )
    .expect("openai convert request");

    let body: serde_json::Value = serde_json::from_str(&req.body).expect("json");
    assert_eq!(body["temperature"], 0.0);
    let max_tokens = body["max_tokens"].as_u64().unwrap();
    assert!((96..=512).contains(&max_tokens));
    let sys = body["messages"][0]["content"].as_str().unwrap();
    assert!(sys.contains("# Configured multilingual IME"));
    assert!(sys.contains("- [ENABLED] English (preserve)"));
    assert!(sys.contains("- [PRIMARY] Chinese"));
    assert!(sys.contains("- [ENABLED] Japanese"));
    assert!(sys.contains("Bidirectional fuzzy Pinyin"));
    assert!(sys.contains("## Relevant examples"));
    let usr = body["messages"][1]["content"].as_str().unwrap();
    assert!(usr.contains("<hime_context>"));
    assert!(usr.contains("app_name: Antigravity"));
    assert!(usr.contains("bundle_id: com.google.antigravity"));
    assert!(usr.contains("<hime_target>\nzhe si senme qingkuang\n</hime_target>"));
}

#[test]
fn unconfigured_byok_gracefully_falls_back_to_local_preview() {
    let mut settings = switchless_on_settings();
    settings.endpoint.clear();
    settings.model.clear();

    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(settings));
    type_str(&mut session, "nihao Rust");

    let outcome = session
        .switchless_prepare_convert(true, None, None, None)
        .expect("fallback local");
    match outcome {
        SwitchlessPrepareOutcome::Local { commit_text, notice, .. } => {
            assert_eq!(commit_text, "你好 Rust");
            assert!(notice.is_some());
        }
        other => panic!("expected graceful Local fallback, got {other:?}"),
    }
}

#[test]
fn settings_persist_atomically_and_sanitize_bounds() {
    let tmp = std::env::temp_dir().join(format!(
        "hime_switchless_settings_{}.json",
        std::process::id()
    ));
    let mut s = SwitchlessSettings::default();
    s.enabled = true;
    s.double_tap_window_ms = 9999;
    s.timeout_seconds = 1;
    s.target_languages = vec![
        "zh-Hans".to_owned(),
        "ja".to_owned(),
        "invalid".to_owned(),
        "fr".to_owned(),
        "de".to_owned(),
    ];
    s.save_to_path(&tmp).expect("save settings");
    let loaded = SwitchlessSettings::load_from_path(&tmp);
    let _ = std::fs::remove_file(&tmp);

    assert!(loaded.enabled);
    assert_eq!(loaded.double_tap_window_ms, 500);
    assert_eq!(loaded.timeout_seconds, 3);
    assert_eq!(loaded.target_languages, vec!["zh-Hans", "ja", "fr"]);
}

#[test]
fn mask_is_utf8_safe_with_cjk_and_emoji_surrounding_protected_spans() {
    let input = "你好😀，请看 https://hime.dev/doc 和密钥 sk-1234567890abcdefg，还有邮箱 test@hime.dev！";
    let masked = mask_text(input, true);
    assert_eq!(masked.replacements.len(), 3);
    assert_eq!(unmask_text(&masked.masked, &masked.replacements), input);
}

#[test]
fn selected_text_converts_only_selection_locally_preserving_whitespace_and_cjk() {
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    // Simulate a stale Shadow Buffer from earlier typing: selection must take
    // strict priority and never convert or erase surrounding text.
    type_str(&mut session, "jintian yong Rust");
    assert_eq!(session.switchless_preview().raw_draft, "jintian yong Rust");

    // 1. Pure local code selected with boundary spaces -> 0ms Local, preserves spaces,
    // marks `from_selection = true` so shells replace ONLY the selected range.
    let outcome = session
        .switchless_prepare_convert(false, Some(" nihao "), Some("前文"), Some("前文"))
        .expect("local selection convert");
    match outcome {
        SwitchlessPrepareOutcome::Local {
            replace_utf16_len,
            expected_original,
            commit_text,
            from_selection,
            can_revert,
            ..
        } => {
            assert!(from_selection, "Local selection outcome must carry from_selection = true");
            assert_eq!(expected_original, " nihao ");
            assert_eq!(replace_utf16_len, " nihao ".encode_utf16().count());
            assert_eq!(commit_text, " 你好 ");
            assert!(can_revert);
        }
        other => panic!("expected Local 0ms route for pure pinyin selection, got {other:?}"),
    }

    // 2. Selection containing already-written Chinese + pinyin must preserve UTF-8 Chinese cleanly.
    let mixed_cjk = session
        .switchless_prepare_convert(false, Some("请帮我 nihao"), Some("标题："), Some("标题："))
        .expect("mixed cjk + pinyin selection");
    match mixed_cjk {
        SwitchlessPrepareOutcome::Local {
            expected_original,
            commit_text,
            from_selection,
            ..
        } => {
            assert!(from_selection);
            assert_eq!(expected_original, "请帮我 nihao");
            assert_eq!(commit_text, "请帮我 你好");
        }
        other => panic!("expected Local route preserving UTF-8 CJK, got {other:?}"),
    }

    // 3. Selection containing only non-ASCII Chinese text -> Noop (never alters or wastes BYOK).
    let already_cn = session
        .switchless_prepare_convert(false, Some("已经是中文内容"), None, None)
        .expect("already Chinese selection");
    assert!(matches!(already_cn, SwitchlessPrepareOutcome::Noop { .. }));
}

#[test]
fn selected_text_byok_converts_only_selection_and_restores_boundary_whitespace() {
    let mut settings = switchless_on_settings();
    settings.target_languages = vec!["zh-Hans".to_owned()];
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(settings));

    // Stale Shadow Buffer must be ignored when text is selected.
    type_str(&mut session, "unrelated draft");

    let prep = session
        .switchless_prepare_convert(
            false,
            Some("  nikeyigeizhegecangkutiyigeprma\n"),
            Some("前面的文字不会受影响："),
            Some("前面的文字不会受影响："),
        )
        .expect("prepare selection byok");

    let req_id = match prep {
        SwitchlessPrepareOutcome::Byok {
            request_id,
            replace_utf16_len,
            expected_original,
            from_selection,
            http,
            ..
        } => {
            assert!(from_selection);
            assert_eq!(expected_original, "  nikeyigeizhegecangkutiyigeprma\n");
            assert_eq!(
                replace_utf16_len,
                "  nikeyigeizhegecangkutiyigeprma\n".encode_utf16().count()
            );
            let body: serde_json::Value = serde_json::from_str(&http.body).expect("json");
            let usr = body["messages"][1]["content"].as_str().unwrap();
            assert!(usr.contains("context_before: 前面的文字不会受影响："));
            assert!(usr.contains("<hime_target>\nnikeyigeizhegecangkutiyigeprma\n</hime_target>"));
            assert!(!usr.contains("unrelated draft"));
            request_id
        }
        other => panic!("expected Byok selection route, got {other:?}"),
    };

    let done = session
        .switchless_complete_remote(
            req_id,
            r#"{"choices":[{"message":{"content":"你可以给这个仓库提一个PR吗"}}]}"#,
        )
        .expect("complete selection byok");
    assert!(done.from_selection);
    assert_eq!(done.expected_original, "  nikeyigeizhegecangkutiyigeprma\n");
    assert_eq!(done.commit_text, "  你可以给这个仓库提一个 PR 吗\n");
}

#[test]
fn tone_formatting_and_action_hub_inspect_with_real_shared_tables() {
    assert_eq!(format_syllable_with_tone("hai", 1), "hāi");
    assert_eq!(format_syllable_with_tone("hai", 2), "hái");
    assert_eq!(format_syllable_with_tone("hai", 3), "hǎi");
    assert_eq!(format_syllable_with_tone("hai", 4), "hài");
    assert_eq!(format_syllable_with_tone("hai", 5), "·hai");
    assert_eq!(format_syllable_with_tone("liu", 2), "liú");
    assert_eq!(format_syllable_with_tone("gui", 1), "guī");
    assert_eq!(format_syllable_with_tone("lv", 4), "lǜ");

    let shuangpin_dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/shuangpin"
    ));
    let shared = Arc::new(crate::shuangpin::SharedTables::load(
        Some(&shuangpin_dir),
        None,
    ));
    let lex_table = "\
还\thai\t1000
孩\thai\t900
海\thai\t850
害\thai\t800
嗨\thai\t700
输\tshu\t900
入\tru\t900
法\tfa\t900
嗨输入法\thaishurufa\t500
还输入法\thaishurufa\t400
";
    let lex = Arc::new(PinyinLexicon::parse(lex_table));
    let mut session = Session::pinyin(lex, Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()))
        .with_switchless_shared(Some(shared));

    let inspected = session.switchless_inspect_text(Some("还输入法"), None);
    assert!(inspected.from_selection);
    assert_eq!(inspected.target_text, "还输入法");
    let pinyins: Vec<&str> = inspected.syllables.iter().map(|s| s.pinyin.as_str()).collect();
    assert_eq!(pinyins, vec!["hai", "shu", "ru", "fa"]);

    let hai_slot = &inspected.syllables[0];
    assert_eq!(hai_slot.tones.len(), 6);
    assert_eq!(hai_slot.tones[0].label, "全部");
    assert_eq!(hai_slot.tones[1].label, "hāi");
    assert!(hai_slot.tones[0].chars.contains(&"嗨".to_owned()));
    assert!(hai_slot.tones[1].chars.contains(&"嗨".to_owned()));
    assert!(hai_slot.tones[2].chars.contains(&"孩".to_owned()));
    assert!(hai_slot.tones[3].chars.contains(&"海".to_owned()));
    assert!(hai_slot.tones[4].chars.contains(&"害".to_owned()));

    assert_eq!(inspected.traditional, "還輸入法");
    assert_eq!(inspected.simplified, "还输入法");
    assert!(inspected.candidates.iter().any(|c| c == "嗨输入法"));

    // Local replacement records revert and returns exact apply payload.
    let applied = session.switchless_apply_local_replacement("还输入法", "嗨输入法", true);
    assert!(applied.from_selection);
    assert_eq!(applied.commit_text, "嗨输入法");
    assert!(applied.can_revert);
}

#[test]
fn translate_and_explain_lang_and_reply_roundtrip() {
    let mut session = Session::pinyin(sample_pinyin_lexicon(), Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()));

    // 1. Tab 2 -> 换语言 (Translate to English)
    let tr = session
        .switchless_prepare_translate("en", Some(" 你好世界 "), None, None)
        .expect("prepare translate");
    let tr_id = match tr {
        SwitchlessPrepareOutcome::Byok {
            request_id,
            action,
            from_selection,
            http,
            ..
        } => {
            assert_eq!(action, SwitchlessActionKind::Translate);
            assert!(from_selection);
            assert!(http.body.contains("English"));
            request_id
        }
        other => panic!("expected Translate Byok, got {other:?}"),
    };
    let tr_done = session
        .switchless_complete_remote(
            tr_id,
            r#"{"choices":[{"message":{"content":"Hello world"}}]}"#,
        )
        .expect("complete translate");
    assert_eq!(tr_done.action, SwitchlessActionKind::Translate);
    assert_eq!(tr_done.commit_text, " Hello world ");

    // 2. Tab 3 -> Explain in English (`[EN]` toggle) with explicit clipboard text
    let exp = session
        .switchless_prepare_explain_with_options(
            None,
            None,
            None,
            None,
            Some("en"),
            false,
            Some("还输入法"),
        )
        .expect("prepare english explain");
    match exp {
        SwitchlessPrepareOutcome::Byok { action, http, .. } => {
            assert_eq!(action, SwitchlessActionKind::Explain);
            assert!(http.body.contains("in English"));
        }
        other => panic!("expected Explain Byok, got {other:?}"),
    }

    // 3. Tab 3 -> Reply suggestions (`回复`)
    let rep = session
        .switchless_prepare_explain_with_options(
            Some("晚上七点开会方便吗？"),
            None,
            None,
            None,
            Some("zh"),
            true,
            None,
        )
        .expect("prepare reply");
    let rep_id = match rep {
        SwitchlessPrepareOutcome::Byok { request_id, action, .. } => {
            assert_eq!(action, SwitchlessActionKind::Reply);
            request_id
        }
        other => panic!("expected Reply Byok, got {other:?}"),
    };
    let rep_done = session
        .switchless_complete_remote(
            rep_id,
            r#"{"choices":[{"message":{"content":"可以的，七点见。\n<<<ALT>>>\n没问题，我准时参加！\n<<<ALT>>>\n七点有点紧，能改到七点半吗？"}}]}"#,
        )
        .expect("complete reply");
    assert_eq!(rep_done.action, SwitchlessActionKind::Reply);
    assert_eq!(rep_done.reply_options.len(), 3);
    assert_eq!(rep_done.reply_options[0], "可以的，七点见。");
}

#[test]
fn inspect_adapts_char_picker_to_active_shuangpin_xingma_and_sentence_schemes() {
    let shuangpin_dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/shuangpin"
    ));
    let shared = Arc::new(crate::shuangpin::SharedTables::load(
        Some(&shuangpin_dir),
        None,
    ));

    // 1. 双拼 (小鹤双拼): uses 2-key Shuangpin codes (`ni`, `hc`) instead of full pinyin.
    let flypy_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/schemes/flypy/shuangpin.toml");
    let map = DoublePinyin::load(&flypy_path).expect("load flypy");
    let lex = Arc::new(PinyinLexicon::parse("你\tni\t900\n拟\tni\t500\n好\thao\t900\n号\thao\t600\n你好\tnihao\t900\n"));
    let mut sp_session = Session::shuangpin_with_assets(
        map,
        lex,
        ShuangpinAssets::from_parts(Arc::clone(&shared), Arc::new(crate::shuangpin::FixedDict::default())),
        Config::default(),
    )
    .with_switchless_settings(Arc::new(switchless_on_settings()));

    let sp_cn = sp_session.switchless_inspect_text(Some("你好"), None);
    assert_eq!(sp_cn.char_picker_title, "双拼选字");
    let sp_units: Vec<&str> = sp_cn.syllables.iter().map(|s| s.pinyin.as_str()).collect();
    assert_eq!(sp_units, vec!["ni", "hc"]);
    assert_eq!(sp_cn.syllables[0].char_index, Some(0));
    assert_eq!(sp_cn.syllables[1].char_index, Some(1));
    assert!(sp_cn.syllables[1].tones[0].chars.contains(&"好".to_owned()));

    // Raw Shuangpin ASCII (`nihc`) also splits into `[ni, hc]` with JSON-safe `None` char_index.
    let sp_raw = sp_session.switchless_inspect_text(Some("nihc"), None);
    let sp_raw_units: Vec<&str> = sp_raw.syllables.iter().map(|s| s.pinyin.as_str()).collect();
    assert_eq!(sp_raw_units, vec!["ni", "hc"]);
    assert!(sp_raw.syllables.iter().all(|s| s.char_index.is_none()));
    let sp_raw_json = serde_json::to_string(&sp_raw).expect("serialize sp_raw");
    assert!(sp_raw_json.contains(r#""char_index":null"#));

    // 2. 形码词表: uses active table's own shape codes + exact/prefix buckets.
    let xm_dict = Arc::new(
        Dictionary::parse_str("a\t工\t100\naa\t式\t90\naaa\t工\t80\naab\t巧\t70\ng\t王\t100\ngi\t一\t90\n")
            .expect("xm dict"),
    );
    let mut xm_session = Session::with_config(xm_dict, Config::default())
        .with_switchless_settings(Arc::new(switchless_on_settings()))
        .with_switchless_shared(Some(Arc::clone(&shared)));
    let xm_ins = xm_session.switchless_inspect_text(Some("工式"), None);
    assert_eq!(xm_ins.char_picker_title, "形码选字");
    assert_eq!(xm_ins.syllables.len(), 2);
    assert_eq!(xm_ins.syllables[0].pinyin, "aaa");
    assert_eq!(xm_ins.syllables[1].pinyin, "aa");
    assert!(xm_ins.syllables[0].tones.iter().any(|b| b.label == "aaa"));
    assert!(xm_ins.syllables[0].tones.iter().any(|b| b.label == "a"));
    assert!(xm_ins.syllables[1].tones[0].chars.contains(&"式".to_owned()));

    // 3. 形码整句: uses SentenceLexicon's own shape codes + exact/prefix同根 buckets.
    let sent_lex = crate::sentence::SentenceLexicon::parse(
        "工\ta\t100\n工\taaa\t100\n式\taa\t90\n巧\taab\t80\n王\tg\t90\n",
    );
    let buckets = panel::build_sentence_code_buckets(
        sent_lex.codes_for("工"),
        sent_lex.code_for("工").unwrap_or(""),
        &sent_lex,
        28,
    );
    assert!(buckets.iter().any(|b| b.label == "aaa"));
    assert!(buckets.iter().any(|b| b.label == "aa*"));
    assert!(buckets[0].chars.contains(&"巧".to_owned()));

    if let Some(model_path) = crate::ngram::find_model_path() {
        if let Ok(model) = crate::ngram::NgramModel::load(&model_path) {
            let sent_engine = Arc::new(crate::sentence::SentenceEngine::new(model, sent_lex));
            let mut sent_session = Session::sentence(sent_engine, Config::default())
                .with_switchless_settings(Arc::new(switchless_on_settings()))
                .with_switchless_shared(Some(shared));
            let sent_ins = sent_session.switchless_inspect_text(Some("工式"), None);
            assert_eq!(sent_ins.char_picker_title, "形码选字");
            assert_eq!(sent_ins.syllables.len(), 2);
            assert_eq!(sent_ins.syllables[0].pinyin, "aaa");
            assert_eq!(sent_ins.syllables[1].pinyin, "aa");
            assert!(sent_ins.syllables[0].tones.iter().any(|b| b.label == "aa*"));
        }
    }
}
