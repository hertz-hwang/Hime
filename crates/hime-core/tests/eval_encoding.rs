//! The evaluation's encoding rules, tested directly.
//!
//! These matter more than they look: a wrong encoding makes a good scheme
//! score zero and a bad one score high, so the rules are pinned here rather
//! than inferred from a corpus run.

use hime_core::eval::{parse_corpus, CorpusEntry};
use hime_core::ngram::find_model_path;
use hime_core::sentence::{SentenceDecoder, SentenceLexicon};
use hime_core::Evaluator;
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
