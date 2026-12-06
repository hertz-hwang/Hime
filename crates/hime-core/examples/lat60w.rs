// G2 60-key latency: cold (fresh session per sentence) and warmed, 全拼.
use hime_core::config::Config;
use hime_core::eval::load_corpus;
use hime_core::ngram::NgramModel;
use hime_core::pinyin::lexicon::PinyinLexicon;
use hime_core::session::Session;
use std::sync::Arc;
use std::time::Instant;
fn run(lexicon: &Arc<PinyinLexicon>, model: &Arc<NgramModel>, keys: &[char]) -> Vec<f64> {
    let mut s = Session::pinyin_sentence(Arc::clone(lexicon), Arc::clone(model), None, Config::default());
    let mut t = Vec::new();
    for &ch in keys {
        let i = Instant::now();
        let _ = s.process_key(ch as u32);
        t.push(i.elapsed().as_secs_f64() * 1000.0);
    }
    t
}
fn pct(v: &[f64], q: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 * q) as usize).min(v.len() - 1)]
}
fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = load_corpus(root.join("data/corpus/sentences.jsonl")).unwrap();
    let lexicon = Arc::new(PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap());
    let model = Arc::new(NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap());
    let cap = 60usize;
    let sets: Vec<Vec<char>> = corpus
        .iter()
        .filter(|e| e.pinyin.join("").len() >= cap)
        .take(1000)
        .map(|e| e.pinyin.iter().flat_map(|p| p.chars()).take(cap).collect())
        .collect();
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    for keys in &sets {
        cold.extend(run(&lexicon, &model, keys));
        let _ = run(&lexicon, &model, keys);
        warm.extend(run(&lexicon, &model, keys));
    }
    println!(
        "cap60 n={} keys: COLD p50 {:.3} p95 {:.3} p99 {:.3} p99.9 {:.3} max {:.3}",
        cold.len(),
        pct(&cold, 0.5),
        pct(&cold, 0.95),
        pct(&cold, 0.99),
        pct(&cold, 0.999),
        cold.iter().cloned().fold(0.0, f64::max)
    );
    println!(
        "              WARM p50 {:.3} p95 {:.3} p99 {:.3} p99.9 {:.3} max {:.3}",
        pct(&warm, 0.5),
        pct(&warm, 0.95),
        pct(&warm, 0.99),
        pct(&warm, 0.999),
        warm.iter().cloned().fold(0.0, f64::max)
    );
}
