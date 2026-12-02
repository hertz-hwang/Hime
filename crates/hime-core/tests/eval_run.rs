//! End-to-end whole-sentence evaluation against the real scheme files.
//!
//! These tests need the whole-sentence n-gram model, which is not in the
//! repository (it is large and resolved at runtime, SPEC §7.1). Each test skips
//! itself when the model is absent, so a checkout without it still builds and
//! tests everything else.

use std::path::PathBuf;

use hime_core::eval::{load_corpus, Evaluator};
use hime_core::ngram::find_model_path;
use hime_core::{load_scheme, scan_schemes, CodeType};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus_path() -> PathBuf {
    repo().join("data/corpus/sentences.jsonl")
}

fn pinyin_table() -> PathBuf {
    repo().join("data/schemes/pinyin/py.hdict")
}

/// The model the machine has, or `None` when this checkout has none.
fn model() -> Option<PathBuf> {
    find_model_path()
}

fn scheme(dir: &str) -> Option<hime_core::SchemeInfo> {
    let folder = repo().join("data/schemes").join(dir);
    if !folder.join("metadata.toml").is_file() {
        return None;
    }
    Some(load_scheme(&folder).expect("the bundled scheme loads"))
}

/// A 全拼 run over a small slice of the corpus produces the promised shape.
#[test]
fn quanpin_evaluation_reports_a_consistent_breakdown() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("pinyin") else {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    };
    assert_eq!(info.metadata.code_type, CodeType::Quanpin);

    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    corpus.truncate(60);
    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");
    let report = evaluator.run(&corpus, &mut |_, _| {});

    assert_eq!(report.total, corpus.len());
    assert_eq!(report.scheme, "pinyin");
    assert_eq!(report.unencodable, 0, "全拼 can spell every corpus line");
    assert_eq!(report.results.len(), report.total);

    // The counters must agree with the per-line detail, or the panel's headline
    // number would not be the one a reader can audit.
    let top1 = report.results.iter().filter(|r| r.rank == 1).count();
    let top5 = report.results.iter().filter(|r| r.in_top(5)).count();
    let any = report.results.iter().filter(|r| r.rank > 0).count();
    assert_eq!(report.top1, top1);
    assert_eq!(report.top5, top5);
    assert_eq!(report.top_any, any);
    assert!(report.top1 <= report.top5 && report.top5 <= report.top_any);

    // Keys are the syllables run together: one letter string, no spaces.
    for result in &report.results {
        assert!(!result.keys.is_empty());
        assert!(!result.keys.contains(' '));
        assert!(result.candidates.len() <= hime_core::EVAL_CANDIDATES);
    }
    assert!(report.mean_keys_per_char > 1.0, "mean keys/char {}", report.mean_keys_per_char);
    // 键均当量 is the mean of priced letter pairs, so it must sit inside the
    // range the table gives letters (1.0 to 2.1 in data/equivalence.txt).
    let equiv = report.mean_equiv_per_key.expect("全拼 keys form pairs");
    assert!(
        (1.0..=2.1).contains(&equiv),
        "键均当量 {equiv} outside the table range"
    );
}

/// A 形码整句 run derives its keys from its own table and reports the
/// shortest-path key length.
#[test]
fn xingma_sentence_evaluation_uses_its_own_table() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("liuli_v1_sentence") else {
        eprintln!("skipping: the sentence scheme folder is absent");
        return;
    };
    assert_eq!(info.metadata.code_type, CodeType::XingmaSentence);

    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    corpus.truncate(40);
    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");
    let report = evaluator.run(&corpus, &mut |_, _| {});

    assert_eq!(report.scheme, "liuli_v1_sentence");
    assert_eq!(report.total, corpus.len());
    // A sentence table spells characters with a code, so the mean key count is
    // above one per character and the keys are letters only.
    assert!(report.mean_keys_per_char >= 1.0);
    let equiv = report
        .mean_equiv_per_key
        .expect("a sentence table encodes to key pairs");
    assert!(
        (1.0..=2.1).contains(&equiv),
        "键均当量 {equiv} outside the table range"
    );
    for result in &report.results {
        assert!(
            result.keys.chars().all(|c| c.is_ascii_lowercase()),
            "unexpected keys {:?} for {}",
            result.keys,
            result.expected
        );
    }
    // Whatever the scheme cannot spell must be reported, not dropped.
    assert_eq!(report.results.len() + report.unencodable, report.total);
}

/// A word-table scheme has no whole-sentence stage and is refused, rather than
/// scoring zero and looking like a bad sentence table.
#[test]
fn a_word_table_scheme_is_refused() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("liuli_v1") else {
        eprintln!("skipping: the word scheme folder is absent");
        return;
    };
    let error = Evaluator::load(&info, pinyin_table(), &model)
        .expect_err("a word table has no sentence stage");
    assert!(error.to_string().contains("whole-sentence"));
}

/// The evaluation never reads the learned user model: two runs over the same
/// corpus agree exactly, and the result does not depend on any learned file.
#[test]
fn evaluation_is_deterministic_and_ignores_learned_data() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("pinyin") else {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    };
    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    corpus.truncate(25);
    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");
    let first = evaluator.run(&corpus, &mut |_, _| {});
    let second = evaluator.run(&corpus, &mut |_, _| {});
    assert_eq!(first, second, "the evaluation must be reproducible");
}

/// A parallel run reports exactly what the per-line path reports. The engine
/// splits the corpus across threads, so this pins the claim that the split is
/// invisible in the numbers.
#[test]
fn parallel_run_matches_per_line_results() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("pinyin") else {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    };
    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    // Above the engine's parallel threshold, so the threaded path runs.
    corpus.truncate(150);
    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");

    let report = evaluator.run(&corpus, &mut |_, _| {});
    assert_eq!(report.results.len(), corpus.len());

    // Recompose the aggregates from the per-line results; they must agree.
    let top1 = report.results.iter().filter(|r| r.rank == 1).count();
    let top5 = report.results.iter().filter(|r| r.in_top(5)).count();
    assert_eq!(report.top1, top1);
    assert_eq!(report.top5, top5);

    // Each line's own evaluation, computed one at a time, must match the row
    // the parallel run produced for it (same candidates, same rank).
    for (index, entry) in corpus.iter().enumerate() {
        let single = evaluator.evaluate_one(entry).expect("spellable");
        let row = &report.results[index];
        assert_eq!(row.index, index);
        assert_eq!(row.expected, single.expected);
        assert_eq!(row.keys, single.keys);
        assert_eq!(row.candidates, single.candidates);
        assert_eq!(row.rank, single.rank);
    }
}

/// A bare table file scores the same as the scheme folder that wraps it: the
/// table is what decides the encoding and the decode, the folder only labels.
#[test]
fn a_bare_table_scores_like_its_scheme_folder() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("liuli_v1_sentence") else {
        eprintln!("skipping: the sentence scheme folder is absent");
        return;
    };
    let table = info.table.clone().expect("the sentence scheme ships a table");
    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    corpus.truncate(40);

    let from_folder = Evaluator::load(&info, pinyin_table(), &model).expect("evaluable");
    let from_table =
        Evaluator::from_sentence_table(&table, &model, "table").expect("evaluable");
    let a = from_folder.run(&corpus, &mut |_, _| {});
    let b = from_table.run(&corpus, &mut |_, _| {});

    assert_eq!(a.total, b.total);
    assert_eq!(a.top1, b.top1);
    assert_eq!(a.unencodable, b.unencodable);
    assert_eq!(a.results.len(), b.results.len());
    for (left, right) in a.results.iter().zip(&b.results) {
        assert_eq!(left.keys, right.keys, "keys for {}", left.expected);
        assert_eq!(left.candidates, right.candidates, "candidates for {}", left.expected);
    }
}

/// The evaluation never reads the learned user model: with a user model file
/// sitting in the data folder, the numbers are byte-identical.
#[test]
fn evaluation_ignores_a_present_user_model() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = scheme("pinyin") else {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    };
    let mut corpus = load_corpus(corpus_path()).expect("corpus");
    corpus.truncate(30);

    // Note: the evaluator takes explicit model and table paths and nothing
    // else — there is no user-model parameter to pass. This test pins that by
    // planting a user model where a session *would* find one and requiring the
    // report to be unchanged.
    let root = std::env::temp_dir().join(format!("hime-eval-user-{}", std::process::id()));
    let user_dir = root.join("userNgram");
    std::fs::create_dir_all(&user_dir).expect("temp user dir");
    let user_path = user_dir.join("user.hng");
    let user = hime_core::UserNgram::empty(&user_path);
    user.record("在光线较弱时调整键盘亮度", "");
    user.save().expect("write user model");

    let before = std::env::var_os("HIME_CONFIG_HOME");
    // SAFETY: this test owns the variable for its duration and restores it.
    std::env::set_var("HIME_CONFIG_HOME", &root);

    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");
    let with_user_model = evaluator.run(&corpus, &mut |_, _| {});

    match before {
        Some(value) => std::env::set_var("HIME_CONFIG_HOME", value),
        None => std::env::remove_var("HIME_CONFIG_HOME"),
    }
    let _ = std::fs::remove_dir_all(&root);

    let clean = Evaluator::load(&info, pinyin_table(), &model).expect("evaluator");
    let without = clean.run(&corpus, &mut |_, _| {});
    assert_eq!(
        with_user_model, without,
        "a present user model must not change the evaluation"
    );
}

/// Every bundled scheme the panel offers is either evaluable or explicitly
/// rejected — never silently missing.
#[test]
fn every_bundled_scheme_has_a_defined_verdict() {
    let Some(model) = model() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let dir = repo().join("data/schemes");
    let schemes = scan_schemes(&dir);
    assert!(!schemes.is_empty());
    let mut evaluable = 0;
    for info in &schemes {
        let loaded = Evaluator::load(info, pinyin_table(), &model);
        match info.metadata.code_type {
            CodeType::Quanpin | CodeType::XingmaSentence => {
                assert!(loaded.is_ok(), "{} should be evaluable: {:?}", info.dir, loaded.err());
                evaluable += 1;
            }
            CodeType::Xingma | CodeType::Shuangpin => {
                assert!(loaded.is_err(), "{} should be refused", info.dir);
            }
        }
    }
    assert!(evaluable >= 2, "expected 全拼 and 形码整句 to be evaluable");
}
