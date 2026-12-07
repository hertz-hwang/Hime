//! The evaluation corpus and the metrics computed from it (SPEC §11).
//!
//! Two things are tested here: that the shipped corpus is usable (it is data,
//! so a bad line would silently skew every future model comparison), and that
//! the report arithmetic is the one the panel promises.

use hime_core::eval::{parse_corpus, CorpusEntry, EvalReport, SentenceResult, MAX_SENTENCE_CHARS};
use hime_core::pinyin::syllables;
use hime_core::CodeType;

/// The corpus shipped in the repository must parse cleanly and stay usable.
#[test]
fn shipped_corpus_parses_and_is_well_formed() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/corpus/sentences.jsonl");
    let text = std::fs::read_to_string(path).expect("the evaluation corpus ships with the repo");
    let entries = parse_corpus(&text).expect("every line is a valid corpus entry");
    assert!(entries.len() >= 1000, "corpus is too small to mean anything: {}", entries.len());

    // Every reading must be a syllable the engine knows, one per character.
    for entry in &entries {
        assert_eq!(
            entry.text.chars().count(),
            entry.pinyin.len(),
            "one syllable per character: {}",
            entry.text
        );
        assert!(entry.text.chars().count() <= MAX_SENTENCE_CHARS);
        for syllable in &entry.pinyin {
            assert!(
                syllables::is_syllable_text(syllable),
                "{syllable:?} is not a syllable the engine can type (in {})",
                entry.text
            );
        }
    }

    // No duplicate sentences: a copy would double-weight one example.
    let mut seen = std::collections::HashSet::new();
    for entry in &entries {
        assert!(seen.insert(entry.text.clone()), "duplicate sentence: {}", entry.text);
    }
}

#[test]
fn corpus_rejects_a_mismatched_reading() {
    let text = r#"{"text":"调整","pinyin":["diao"]}"#;
    let error = parse_corpus(text).expect_err("two characters need two syllables");
    let message = error.to_string();
    assert!(message.contains("corpus line 1"), "{message}");
    assert!(message.contains("2 characters"), "{message}");
}

#[test]
fn corpus_rejects_an_unknown_syllable() {
    let text = r#"{"text":"啊","pinyin":["qqq"]}"#;
    assert!(parse_corpus(text).is_err(), "qqq is not a syllable");
}

#[test]
fn corpus_skips_blank_and_comment_lines() {
    let text = "\n# a note\n{\"text\":\"啊\",\"pinyin\":[\"a\"]}\n\n";
    let entries = parse_corpus(text).expect("blank and comment lines are skipped");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].text, "啊");
}

#[test]
fn corpus_rejects_a_broken_json_line() {
    let error = parse_corpus("{not json}").expect_err("not a corpus entry");
    assert!(error.to_string().contains("corpus line 1"));
}

#[test]
fn full_pinyin_keys_run_the_syllables_together() {
    let entry = CorpusEntry {
        text: "你好".to_string(),
        pinyin: vec!["ni".to_string(), "hao".to_string()],
    };
    assert_eq!(entry.full_pinyin_keys(), "nihao");
    assert!(entry.is_well_formed());
}

/// The percentages and the top-n rules the panel reports.
#[test]
fn report_percentages_and_top_n() {
    let results = vec![
        rank_result(0, 1),
        rank_result(1, 3),
        rank_result(2, 0),
        rank_result(3, 5),
    ];
    let report = EvalReport {
        scheme: "test".to_string(),
        name: "测试".to_string(),
        code_type: CodeType::Quanpin,
        total: 4,
        unencodable: 0,
        top1: 1,
        top5: 3,
        top_any: 3,
        cer: 0.25,
        mean_keys_per_char: 2.5,
        mean_equiv_per_key: Some(1.4),
        results,
        unencodable_examples: Vec::new(),
    };
    assert!((report.top1_percent() - 25.0).abs() < 1e-9);
    assert!((report.top5_percent() - 75.0).abs() < 1e-9);
    assert!((report.top_any_percent() - 75.0).abs() < 1e-9);

    // A rank of 0 means absent, which is not "in the top anything".
    let absent = &report.results[2];
    assert!(!absent.in_top(5));
    assert!(!absent.is_top1());
    // Rank 5 is inside the first five; rank 1 is the only top-1.
    assert!(report.results[3].in_top(5));
    assert!(report.results[0].is_top1());
    assert!(!report.results[1].is_top1());
}

#[test]
fn report_misses_put_absent_sentences_first() {
    let results = vec![
        rank_result(0, 1),
        rank_result(1, 4),
        rank_result(2, 0),
        rank_result(3, 2),
    ];
    let report = EvalReport {
        scheme: "test".to_string(),
        name: "测试".to_string(),
        code_type: CodeType::XingmaSentence,
        total: 4,
        unencodable: 0,
        top1: 1,
        top5: 4,
        top_any: 3,
        cer: 0.25,
        mean_keys_per_char: 4.0,
        mean_equiv_per_key: Some(1.4),
        results,
        unencodable_examples: Vec::new(),
    };
    let misses = report.misses();
    assert_eq!(misses.len(), 3);
    // Absent first, then by rank.
    assert_eq!(misses[0].rank, 0);
    assert_eq!(misses[1].rank, 2);
    assert_eq!(misses[2].rank, 4);
}

#[test]
fn an_empty_report_is_zero_not_a_division_error() {
    let report = EvalReport {
        scheme: "test".to_string(),
        name: "测试".to_string(),
        code_type: CodeType::Quanpin,
        total: 0,
        unencodable: 0,
        top1: 0,
        top5: 0,
        top_any: 0,
        cer: 0.0,
        mean_keys_per_char: 0.0,
        mean_equiv_per_key: None,
        results: Vec::new(),
        unencodable_examples: Vec::new(),
    };
    assert_eq!(report.top1_percent(), 0.0);
    assert_eq!(report.top5_percent(), 0.0);
    assert!(report.misses().is_empty());
}

fn rank_result(index: usize, rank: usize) -> SentenceResult {
    SentenceResult {
        index,
        expected: format!("句子{index}"),
        keys: "ceshi".to_string(),
        candidates: Vec::new(),
        rank,
    }
}
