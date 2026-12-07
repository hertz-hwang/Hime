// Build a teacher-scored distillation set on the REAL 全拼 K-best pool
// (plans §3.2 route), in the JSONL shape `scripts/train_student.py rerank`
// reads. The teacher is the shipped char n-gram the L1 decoder already uses:
//   teacher_logprob = the candidate's position-summed logp under the n-gram,
//   an absolute LM score, which is exactly the fusion term the translator adds.
// The point is *hard examples from the pool the model will rank* (not random
// LM windows): the student sees the same candidate sets production produces.
//
// Usage: build_rerank_distill [n] [pool] [out.jsonl]
use std::io::Write;

use hime_core::eval::load_corpus;
use hime_core::ngram::{NgramModel, CP_BOS, CP_EOS};
use hime_core::pinyin::{decoder, lexicon::PinyinLexicon};

fn sequence_logp(model: &NgramModel, text: &str) -> f64 {
    let cps: Vec<u32> = text.chars().map(|c| c as u32).collect();
    let (mut prev2, mut prev1) = (CP_BOS, CP_BOS);
    let mut total = 0.0;
    for &cp in &cps {
        total += model.logp(prev2, prev1, cp);
        prev2 = prev1;
        prev1 = cp;
    }
    total + model.logp(prev2, prev1, CP_EOS)
}

fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus = load_corpus(root.join("data/corpus/sentences.jsonl")).unwrap();
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20000);
    let skip: usize = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let pool: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(20);
    let out_path = std::env::args().nth(3).unwrap_or_else(|| "/tmp/rerank_distill.jsonl".into());
    let lexicon = PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap();
    let model = NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap();

    let mut out = std::io::BufWriter::new(std::fs::File::create(out_path).unwrap());
    let (mut rows, mut in_pool, mut total) = (0usize, 0usize, 0usize);
    for entry in corpus.iter().skip(skip).take(n) {
        let keys = entry.pinyin.join("");
        let cands = decoder::decode(&model, &lexicon, &keys, "", pool);
        if cands.len() < 2 {
            continue;
        }
        total += 1;
        let mut rank = 0usize;
        for (i, c) in cands.iter().enumerate() {
            if c.text == entry.text {
                rank = i + 1;
            }
        }
        if rank > 0 {
            in_pool += 1;
        }
        let mut cand = String::new();
        for (i, c) in cands.iter().enumerate() {
            if i > 0 {
                cand.push(',');
            }
            cand.push_str(&format!(
                "{{\"text\":{},\"teacher_logprob\":{:.6}}}",
                serde_json::to_string(&c.text).unwrap(),
                sequence_logp(&model, &c.text),
            ));
        }
        writeln!(out, "{{\"input\":{},\"expected\":{},\"rank\":{},\"candidates\":[{}]}}",
            serde_json::to_string(&keys).unwrap(),
            serde_json::to_string(&entry.text).unwrap(),
            rank,
            cand,
        ).unwrap();
        rows += 1;
    }
    eprintln!("rows {rows} from {total} sentences, in-pool {in_pool} ({:.1}%)",
        in_pool as f64 / total.max(1) as f64 * 100.0);
}
