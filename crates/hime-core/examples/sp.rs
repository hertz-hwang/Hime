// 双拼 end-to-end top1: encode each corpus sentence's syllables with the
// golden syllable->code table, then decode the key stream through the scheme's
// DoublePinyinTranslator.
use std::collections::HashMap;
use std::sync::Arc;
use hime_core::eval::load_corpus;
use hime_core::ngram::NgramModel;
use hime_core::pinyin::{DoublePinyin, DoublePinyinTranslator};
use hime_core::pinyin::lexicon::PinyinLexicon;
use hime_core::pinyin::translator::PinyinTranslator;
use hime_core::translator::Translator;

fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = load_corpus(root.join("data/corpus/sentences.jsonl")).unwrap();
    let limit: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(3000);
    let scheme = std::env::args().nth(2).unwrap_or_else(|| "flypy".into());
    let mut golden: HashMap<(String, String), String> = HashMap::new();
    let tsv = std::fs::read_to_string(root.join("crates/hime-core/tests/data/shuangpin_golden.tsv")).unwrap();
    for line in tsv.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() == 3 { golden.insert((f[0].to_owned(), f[1].to_owned()), f[2].to_owned()); }
    }
    let lexicon = Arc::new(PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap());
    let model = Arc::new(NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap());
    let inner = PinyinTranslator::with_model(Arc::clone(&lexicon), Arc::clone(&model))
        .with_delta4(hime_core::delta4::shared())
        .with_word_lm(hime_core::word_lm::shared());
    let map = DoublePinyin::load(root.join(format!("data/schemes/{scheme}/shuangpin.toml"))).unwrap();
    let translator = DoublePinyinTranslator::new(map, inner);
    let (mut t1, mut t5, mut n) = (0, 0, 0);
    for entry in corpus.iter().take(limit) {
        let mut parts: Vec<&str> = Vec::new();
        let mut ok = true;
        for s in &entry.pinyin {
            match golden.get(&(scheme.clone(), s.clone())) { Some(c) => parts.push(c.as_str()), None => { ok = false; break; } }
        }
        if !ok { continue; }
        let keys: String = parts.concat();
        let keys = keys;
        n += 1;
        let cands = translator.translate(&keys, 10);
        let rank = cands.iter().position(|c| c.text == entry.text).map(|p| p + 1).unwrap_or(0);
        if rank == 1 { t1 += 1; }
        if rank >= 1 && rank <= 5 { t5 += 1; }
    }
    println!("{scheme} n {n} top1 {:.2}% top5 {:.2}%", t1 as f64 / n as f64 * 100.0, t5 as f64 / n as f64 * 100.0);
}
