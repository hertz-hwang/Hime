// G2 per-key latency for 双拼 (both layouts): replay 60-key prefixes of each
// corpus sentence through a real shuangpin session, warmed. Keys are the
// golden syllable→code table's double-pinyin codes (the same encoding as
// `examples/sp.rs`), so the stream is what a 双拼 typist actually presses.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use hime_core::config::Config;
use hime_core::eval::load_corpus;
use hime_core::ngram::NgramModel;
use hime_core::pinyin::lexicon::PinyinLexicon;
use hime_core::pinyin::DoublePinyin;
use hime_core::session::Session;

fn replay(session: &mut Session, keys: &[u32]) -> Vec<f64> {
    let mut times = Vec::with_capacity(keys.len());
    for &key in keys {
        let at = Instant::now();
        let _ = session.process_key(key);
        times.push(at.elapsed().as_secs_f64() * 1000.0);
    }
    times
}

fn pct(values: &mut Vec<f64>, q: f64) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[((values.len() as f64 * q) as usize).min(values.len() - 1)]
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut limit = 1000usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--limit" {
            limit = args.next().and_then(|s| s.parse().ok()).unwrap_or(limit);
        }
    }
    let corpus = load_corpus(root.join("data/corpus/sentences.jsonl")).unwrap();
    let lexicon = Arc::new(PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap());
    let model = Arc::new(NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap());
    let mut golden: HashMap<(String, String), String> = HashMap::new();
    let tsv =
        std::fs::read_to_string(root.join("crates/hime-core/tests/data/shuangpin_golden.tsv")).unwrap();
    for line in tsv.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() == 3 {
            golden.insert((fields[0].to_owned(), fields[1].to_owned()), fields[2].to_owned());
        }
    }
    let cap = 60usize;
    for layout in ["flypy", "zrmpy"] {
        let mut sets: Vec<Vec<u32>> = Vec::new();
        for entry in &corpus {
            if sets.len() >= limit {
                break;
            }
            let mut keys = String::new();
            let mut ok = true;
            for syllable in &entry.pinyin {
                match golden.get(&(layout.to_owned(), syllable.clone())) {
                    Some(code) => keys.push_str(code),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && keys.len() >= cap {
                sets.push(keys.bytes().take(cap).map(u32::from).collect());
            }
        }
        let map = DoublePinyin::load(root.join(format!("data/schemes/{layout}/shuangpin.toml")))
            .expect("layout map");
        let mut times = Vec::new();
        for keys in &sets {
            let _ = replay(
                &mut Session::shuangpin_sentence(
                    map.clone(),
                    Arc::clone(&lexicon),
                    Arc::clone(&model),
                    None,
                    Config::default(),
                ),
                keys,
            );
            times.extend(replay(
                &mut Session::shuangpin_sentence(
                    map.clone(),
                    Arc::clone(&lexicon),
                    Arc::clone(&model),
                    None,
                    Config::default(),
                ),
                keys,
            ));
        }
        println!(
            "双拼 {layout:<6} n={} p50 {:.3} p95 {:.3} p99 {:.3} p99.9 {:.3} max {:.3} ms",
            times.len(),
            pct(&mut times.clone(), 0.5),
            pct(&mut times.clone(), 0.95),
            pct(&mut times.clone(), 0.99),
            pct(&mut times.clone(), 0.999),
            pct(&mut times, 1.0)
        );
    }
}
