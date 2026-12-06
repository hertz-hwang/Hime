// Phase 0/2: does a long left context help on a *continuous* stream of
// sentences? `sentences.jsonl` is alphabetically sorted and cannot answer this,
// so this reads the stream corpus from tools/build_streams_corpus.py and
// decodes each line with the real decoder twice:
//
//   * `plain`   — no context (BOS), the shipped behaviour;
//   * `tail`    — the previous two sentences of the same stream as the model
//                 history (what an extended `commit_context` would feed);
//   * `cache`   — plain scores plus a bonus for characters this stream has
//                 already produced (a session cache LM, SPEC Phase 2 item 3).
//
// Offline only: nothing here is a core change until a signal survives.
//
// Usage: context_eval [--corpus PATH] [--bonus B] [--decay D]
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use hime_core::eval::CorpusEntry;
use hime_core::ngram::NgramModel;
use hime_core::pinyin::decoder;
use hime_core::pinyin::lexicon::PinyinLexicon;

fn load_streams(path: &PathBuf) -> Vec<(u64, CorpusEntry)> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let entry: CorpusEntry = serde_json::from_value(value.clone()).expect("corpus fields");
        let stream = value["stream_id"].as_u64().unwrap_or(0);
        out.push((stream, entry));
    }
    out
}

fn char_edit(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

struct Tally {
    n: usize,
    top1: usize,
    edits: usize,
    gold: usize,
}

impl Tally {
    fn new() -> Self {
        Self { n: 0, top1: 0, edits: 0, gold: 0 }
    }
    fn add(&mut self, pick: &str, gold: &str) {
        self.n += 1;
        self.top1 += usize::from(pick == gold);
        self.edits += char_edit(pick, gold);
        self.gold += gold.chars().count();
    }
    fn show(&self, label: &str) {
        println!(
            "{label:<10} top1 {:6.2}%  CER {:5.3}%",
            self.top1 as f64 / self.n.max(1) as f64 * 100.0,
            self.edits as f64 / self.gold.max(1) as f64 * 100.0
        );
    }
}

/// The cache the decoder would see if context memory grew to `window`
/// characters: per-character weights over the last `window` chars of the
/// stream history (previous sentences only, never the sentence being scored —
/// the model must not see the answer). Weight `decay^age` approximates the
/// plan's exponential time decay.
fn cache_counts(history: &[String], window: usize, decay: f64) -> HashMap<char, f64> {
    let text: String = history.concat();
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(window);
    let mut counts: HashMap<char, f64> = HashMap::new();
    for (age, ch) in chars[start..].iter().rev().enumerate() {
        *counts.entry(*ch).or_insert(0.0) += decay.powi(age as i32);
    }
    counts
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut corpus_path = PathBuf::from("/tmp/streams_corpus.jsonl");
    let mut bonus = 0.5f64;
    let mut decay = 1.0f64;
    let mut gold_history = false;
    let mut windows: Vec<usize> = vec![usize::MAX];
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--corpus" => corpus_path = PathBuf::from(args.next().expect("path")),
            "--bonus" => bonus = args.next().unwrap().parse().unwrap(),
            "--decay" => decay = args.next().unwrap().parse().unwrap(),
            "--gold-history" => gold_history = true,
            "--window" => windows = args.next().unwrap().split(',').filter_map(|w| w.parse().ok()).collect(),
            other => panic!("unknown {other}"),
        }
    }
    let lines = load_streams(&corpus_path);
    let lexicon = PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap();
    let model = NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap();
    let delta4 = hime_core::delta4::shared();

    let mut streams: HashMap<u64, Vec<CorpusEntry>> = HashMap::new();
    let mut order: Vec<u64> = Vec::new();
    for (stream, entry) in lines {
        if !streams.contains_key(&stream) {
            order.push(stream);
        }
        streams.entry(stream).or_default().push(entry);
    }

    let mut plain = Tally::new();
    let mut tail = Tally::new();
    let mut cache: Vec<Tally> = windows.iter().map(|_| Tally::new()).collect();
    for stream_id in &order {
        let sentences = &streams[stream_id];
        let mut history: Vec<String> = Vec::new();
        for entry in sentences {
            let keys = entry.pinyin.concat();
            let context = history.join("");
            let with_tail = decoder::decode(&model, &lexicon, &keys, &context, 10);
            let plain_cands = decoder::decode(&model, &lexicon, &keys, "", 10);
            let fuse = |paths: &mut Vec<decoder::PinyinCandidate>| {
                for path in paths.iter_mut() {
                    path.score += delta4.as_deref().map_or(0.0, |table| table.score(&path.text));
                }
                paths.sort_by(|a, b| b.score.total_cmp(&a.score));
            };
            let mut plain_cands = plain_cands;
            let mut with_tail = with_tail;
            fuse(&mut plain_cands);
            fuse(&mut with_tail);
            let pick = |paths: &[decoder::PinyinCandidate]| {
                paths.first().map(|p| p.text.clone()).unwrap_or_default()
            };
            plain.add(&pick(&plain_cands), &entry.text);
            tail.add(&pick(&with_tail), &entry.text);
            for (index, &window) in windows.iter().enumerate() {
                let seen = cache_counts(&history, window, decay);
                let mut best: Option<(f64, String)> = None;
                for path in &plain_cands {
                    let mut value = 0.0f64;
                    for ch in path.text.chars() {
                        if let Some(&count) = seen.get(&ch) {
                            value += bonus * (1.0 + count.ln());
                        }
                    }
                    let total = path.score + value;
                    if best.as_ref().is_none_or(|(score, _)| total > *score) {
                        best = Some((total, path.text.clone()));
                    }
                }
                cache[index].add(&best.map(|(_, text)| text).unwrap_or_default(), &entry.text);
            }
            // The history is what a real session would have committed: the
            // decoder's own top-1 pick, not the gold. That makes the next
            // sentence's cache carry the previous errors too, exactly as a
            // live session's `commit_context` would.
            history.push(if gold_history { entry.text.clone() } else { pick(&plain_cands) });
            if history.len() > 2 {
                history.remove(0);
            }
        }
    }
    plain.show("plain");
    tail.show("tail-ctx");
    for (index, &window) in windows.iter().enumerate() {
        let label = if window == usize::MAX { "cache-all".to_string() } else { format!("cache-{window}") };
        cache[index].show(&label);
    }
    println!("(bonus {bonus} decay {decay}; {} streams; context = {} history)", order.len(), if gold_history {"gold (oracle)"} else {"decoded (live session)"});
}
