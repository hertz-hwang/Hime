// End-to-end check of the session Cache LM (plan Phase 2 item 3) through the
// real `Session`: replay each continuous stream one sentence at a time in ONE
// session per stream (so the cache carries exactly what a live session would
// have committed), and score the top-1 / CER of what the candidate window
// offers. Run once with `HIME_CACHE_LM=none` and once without to get the A/B.
use std::path::PathBuf;
use std::sync::Arc;

use hime_core::eval::CorpusEntry;
use hime_core::ngram::NgramModel;
use hime_core::pinyin::lexicon::PinyinLexicon;
use hime_core::{Config, Session, KEY_SPACE};

fn load_streams(path: &PathBuf) -> Vec<(u64, CorpusEntry)> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let entry: CorpusEntry = serde_json::from_value(value.clone()).expect("fields");
        out.push((value["stream_id"].as_u64().unwrap_or(0), entry));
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

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut corpus_path = root.join("data/corpus/streams.jsonl");
    let mut limit = usize::MAX;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--corpus" => corpus_path = PathBuf::from(args.next().expect("path")),
            "--limit" => limit = args.next().and_then(|s| s.parse().ok()).unwrap_or(limit),
            other => panic!("unknown {other}"),
        }
    }
    let lines = load_streams(&corpus_path);
    let lexicon = Arc::new(PinyinLexicon::load(root.join("data/schemes/pinyin/py.hdict")).unwrap());
    let model = Arc::new(NgramModel::load(hime_core::ngram::find_model_path().unwrap()).unwrap());

    let mut streams: Vec<(u64, Vec<CorpusEntry>)> = Vec::new();
    for (stream, entry) in lines {
        match streams.last_mut() {
            Some((id, entries)) if *id == stream => entries.push(entry),
            _ => streams.push((stream, vec![entry])),
        }
    }

    let mut n = 0usize;
    let mut top1 = 0usize;
    let mut edits = 0usize;
    let mut gold = 0usize;
    for (_, sentences) in streams.iter().take(limit) {
        let mut session = Session::pinyin_sentence(
            Arc::clone(&lexicon),
            Arc::clone(&model),
            None,
            Config::default(),
        );
        for entry in sentences {
            let keys = entry.pinyin.concat();
            for byte in keys.bytes() {
                session.process_key(u32::from(byte));
            }
            // Read the window's top candidate without committing the wrong
            // text: `process_key` has already refreshed it.
            let response = session.process_key(0xFFFF_FFFE); // no-op key
            let top = response
                .candidates
                .first()
                .map(|candidate| candidate.text.clone())
                .unwrap_or_default();
            n += 1;
            top1 += usize::from(top == entry.text);
            edits += char_edit(&top, &entry.text);
            gold += entry.text.chars().count();
            // Space commits the window's top-1, so the cache sees exactly what
            // a live session would have produced (errors included) — the
            // honest lower bound the offline harness measured.
            session.process_key(KEY_SPACE);
        }
    }
    println!(
        "n {n} top1 {:.2}% CER {:.3}%  (cache {})",
        top1 as f64 / n as f64 * 100.0,
        edits as f64 / gold.max(1) as f64 * 100.0,
        if hime_core::cache_lm::enabled() { "on" } else { "off" }
    );
}
