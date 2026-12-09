//! The evaluation's encoding rules, tested directly.
//!
//! These matter more than they look: a wrong encoding makes a good scheme
//! score zero and a bad one score high, so the rules are pinned here rather
//! than inferred from a corpus run.

use hime_core::eval::{parse_corpus, CorpusEntry};
use hime_core::ngram::find_model_path;
use hime_core::sentence::{SentenceDecoder, SentenceLexicon};
use hime_core::Evaluator;
use std::fs;
use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sentence_scheme() -> Option<hime_core::SchemeInfo> {
    let folder = repo().join("data/schemes/liuli_v1_sentence");
    folder
        .join("metadata.toml")
        .is_file()
        .then(|| hime_core::load_scheme(&folder).expect("the sentence scheme loads"))
}

fn pinyin_table() -> PathBuf {
    repo().join("data/schemes/pinyin/py.hdict")
}

/// A one-key code is a top-level prefix, not a standalone abbreviation: the
/// encoder must skip it, or the stream decodes to a different sentence.
#[test]
fn the_encoder_never_uses_a_one_key_code() {
    let Some(info) = sentence_scheme() else {
        eprintln!("skipping: the sentence scheme folder is absent");
        return;
    };
    let Some(model) = find_model_path() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let evaluator =
        Evaluator::load(&info, pinyin_table(), &model).expect("the sentence scheme is evaluable");
    let corpus = parse_corpus(
        r#"{"text":"一个人在养护所躁动","pinyin":["yi","ge","ren","zai","yang","hu","suo","zao","dong"]}"#,
    )
    .expect("corpus");
    let keys = evaluator.keys_for(&corpus[0]).expect("the table can spell this");

    // 一 has the one-key code `f`; the encoder must use its 2-key code instead,
    // so the stream starts `fk…` and contains no bare `f` standing for 一.
    assert!(
        keys.starts_with("fk"),
        "expected the 2-key code for 一, got {keys:?}"
    );
    // Every character must contribute at least two keys.
    assert!(
        keys.chars().count() >= 2 * corpus[0].text.chars().count(),
        "a {}-character sentence cannot be typed in {} keys",
        corpus[0].text.chars().count(),
        keys.chars().count()
    );
}

/// The encoded stream must decode back to the sentence it came from. This is
/// the property that makes the number meaningful: if the encoder and decoder
/// disagree, the evaluation measures the disagreement instead of the scheme.
#[test]
fn encoded_keys_decode_back_to_the_sentence() {
    let Some(model_path) = find_model_path() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = sentence_scheme() else {
        eprintln!("skipping: the sentence scheme folder is absent");
        return;
    };
    let evaluator = Evaluator::load(&info, pinyin_table(), &model_path).expect("evaluable");
    let model = hime_core::NgramModel::load(&model_path).expect("model");
    let lexicon = SentenceLexicon::load(
        repo().join("data/schemes/liuli_v1_sentence/liuli_table.txt"),
    )
    .expect("table");

    // A fixed sample, so a regression names the sentence that broke.
    let sentences = [
        "今天天气很好",
        "我们一起吃饭",
        "这个办法不错",
        "他们去了北京",
        "中国是一个历史悠久的国家",
        "科学技术是第一生产力",
        "一个人在养护所躁动",
        "我们明天下午三点见面",
    ];
    let mut checked = 0;
    for text in sentences {
        let entry = CorpusEntry {
            text: text.to_string(),
            pinyin: Vec::new(),
        };
        let Ok(keys) = evaluator.keys_for(&entry) else {
            continue; // the table cannot spell this one; reported, not failed
        };
        let candidates = SentenceDecoder::decode(&model, &lexicon, &keys, "", true);
        let first = candidates.first().map_or("", |candidate| candidate.text.as_str());
        assert_eq!(
            first, text,
            "{text:?} encoded to {keys:?} but decoded to {first:?}"
        );
        checked += 1;
    }
    assert!(checked >= 6, "too few sentences were encodable: {checked}");
}

/// A single character's rank-2 code is typeable in 形码整句: the decoder's
/// 单字重码组句 admits every rank, so the evaluator must not reject the line as
/// unencodable. L33119 is the reported regression: 呛's only usable code is
/// `pgj`, whose first candidate in the table is 啥.
#[test]
fn a_rank_two_single_code_is_typeable_in_sentence_mode() {
    let Some(model_path) = find_model_path() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let Some(info) = sentence_scheme() else {
        eprintln!("skipping: the sentence scheme folder is absent");
        return;
    };
    let evaluator = Evaluator::load(&info, pinyin_table(), &model_path).expect("evaluable");
    let text = "法院外则有蓝绿群众互呛泛蓝群众大喊把吴淑珍抓起来";
    let entry = CorpusEntry {
        text: text.to_string(),
        pinyin: Vec::new(),
    };

    let result = evaluator
        .evaluate_one(&entry)
        .expect("sentence mode accepts a rank-2 single-character code");
    assert!(
        result.keys.contains("pgj"),
        "呛 must be spelled with its rank-2 code `pgj`, got {:?}",
        result.keys
    );
    assert_eq!(
        result.rank, 1,
        "the sentence must decode to the expected first place; candidates: {:?}",
        result.candidates
    );
}

/// 全拼 keys are the syllables run together, and the translator scores them
/// with the sentence stage in front.
#[test]
fn quanpin_keys_are_the_plain_syllables() {
    let Some(model) = find_model_path() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let folder = repo().join("data/schemes/pinyin");
    if !folder.join("metadata.toml").is_file() {
        eprintln!("skipping: the pinyin scheme folder is absent");
        return;
    }
    let info = hime_core::load_scheme(&folder).expect("pinyin scheme");
    let evaluator = Evaluator::load(&info, pinyin_table(), &model).expect("evaluable");
    let entry = CorpusEntry {
        text: "你好".to_string(),
        pinyin: vec!["ni".to_string(), "hao".to_string()],
    };
    assert_eq!(evaluator.keys_for(&entry).expect("spellable"), "nihao");
}

/// A scratch scheme folder with a two-character table that spells 的/是 with a
/// one-key code and a two-key code.
fn temp_one_key_scheme(tag: &str, auto_commit: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hime-eval-onekey-{}-{tag}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp folder");
    fs::write(
        dir.join("metadata.toml"),
        format!(
            "name = \"{tag}\"\ntype = 3\nmax_code = 0\nauto_commit = {auto_commit}\n"
        ),
    )
    .expect("metadata");
    fs::write(dir.join("table.txt"), "的\te\n是\tu\n的\tde\n是\tsu\n").expect("table");
    dir
}

/// 单键出字: `auto_commit` and `auto_commit_length = 1` let a scheme spell a
/// character with one key, because the session commits it before the next key.
/// The evaluation must encode it that way and still decode the stream back.
/// Every other scheme keeps the two-key minimum.
#[test]
fn a_single_key_scheme_encodes_with_one_key_codes() {
    let Some(model) = find_model_path() else {
        eprintln!("skipping: no n-gram model on this machine");
        return;
    };
    let one_key = temp_one_key_scheme("one", "true\nauto_commit_length = 1");
    let strict = temp_one_key_scheme("strict", "false\nauto_commit_length = 4");
    let one_info = hime_core::load_scheme(&one_key).expect("one-key scheme");
    let strict_info = hime_core::load_scheme(&strict).expect("strict scheme");
    let one_eval = Evaluator::load(&one_info, pinyin_table(), &model).expect("one-key evaluable");
    let strict_eval = Evaluator::load(&strict_info, pinyin_table(), &model).expect("strict evaluable");

    let entry = CorpusEntry {
        text: "的是".to_string(),
        pinyin: Vec::new(),
    };
    assert_eq!(
        one_eval.keys_for(&entry).expect("one-key table spells it"),
        "eu",
        "the one-key codes are what the typist presses"
    );
    assert_eq!(
        strict_eval.keys_for(&entry).expect("strict table spells it"),
        "desu",
        "without 单键出字 the encoder still takes two-key codes"
    );

    // The stream with one-key edges must decode back, or the encoding rule
    // would blame the scheme for the evaluator's own segmentation.
    let result = one_eval.evaluate_one(&entry).expect("decodable");
    assert_eq!(result.rank, 1, "candidates: {:?}", result.candidates);
}
