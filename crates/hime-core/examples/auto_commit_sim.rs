// Auto-commit replay simulator (plan Phase 0 item 2): type each corpus
// sentence's 形码 keys key by key through a real `Session` with auto-commit
// on, and measure what the auto-committed text costs in CER against the gold.
// A false commit is an auto-commit whose text is not a prefix of the gold
// sentence (the composition then cannot be completed to gold by more typing).
//
// Usage: auto_commit_sim [--limit N] [--table PATH] [--model PATH]
// Prints: sentences, auto-commit events, false commits, characters committed
// early vs total, and the CER of the concatenation of every commit against
// gold (the flush CER: what the user sees in the host document).
use std::path::PathBuf;
use std::sync::Arc;

use hime_core::eval::load_corpus;
use hime_core::sentence::{SentenceEngine, SentenceLexicon};
use hime_core::{Config, Session, KEY_SPACE};

fn keys_for(text: &str, lexicon: &SentenceLexicon) -> Option<String> {
    // Same rule as eval::sentence_keys: longest word the table can spell with
    // a usable code (first candidate for multi-char words, any rank for one
    // character).
    let chars: Vec<char> = text.chars().collect();
    let mut keys = String::new();
    let mut at = 0;
    while at < chars.len() {
        let limit = 8.min(chars.len() - at);
        let mut hit = None;
        for len in (1..=limit).rev() {
            let word: String = chars[at..at + len].iter().collect();
            let single = len == 1;
            let code = lexicon.spellings_for(&word).iter().find(|code| {
                code.chars().count() >= 2
                    && lexicon.edges(code).is_some_and(|edges| {
                        edges.iter().any(|e| e.text == word && (single || e.rank == 1))
                    })
            });
            if let Some(code) = code {
                hit = Some((code.clone(), len));
                break;
            }
        }
        let (code, len) = hit?;
        keys.push_str(&code);
        at += len;
    }
    Some(keys)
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
    let mut limit = usize::MAX;
    let mut table = root.join("data/schemes/liuli_v1_sentence/liuli_table.txt");
    let mut model = hime_core::ngram::find_model_path().expect("a .hng model");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--limit" => limit = args.next().and_then(|s| s.parse().ok()).unwrap_or(limit),
            "--table" => table = PathBuf::from(args.next().expect("--table needs a path")),
            "--model" => model = PathBuf::from(args.next().expect("--model needs a path")),
            other => panic!("unknown argument {other}"),
        }
    }
    let corpus = load_corpus(root.join("data/corpus/sentences.jsonl")).unwrap();
    let lexicon = SentenceLexicon::load(&table).unwrap();
    let engine = Arc::new(
        SentenceEngine::load(&model, &table).unwrap().with_delta4(hime_core::delta4::shared()),
    );
    let config = Config {
        auto_commit: true,
        auto_commit_length: 4,
        ..Config::default()
    };

    let (mut sentences, mut typed) = (0usize, 0usize);
    let (mut events, mut false_commits) = (0usize, 0usize);
    let (mut auto_chars, mut gold_chars) = (0usize, 0usize);
    let (mut flush_edits, mut flush_gold) = (0usize, 0usize);
    let (mut finish_ok, mut finish_bad) = (0usize, 0usize);
    let mut false_examples: Vec<String> = Vec::new();
    for entry in corpus.iter().take(limit) {
        let Some(keys) = keys_for(&entry.text, &lexicon) else { continue };
        let mut session = Session::sentence(Arc::clone(&engine), config.clone());
        let mut committed = String::new();
        let mut falsey = false;
        for byte in keys.bytes() {
            let response = session.process_key(u32::from(byte));
            if let Some(text) = response.commit_text {
                events += 1;
                auto_chars += text.chars().count();
                committed.push_str(&text);
                if !entry.text.starts_with(&committed) {
                    false_commits += 1;
                    falsey = true;
                    if false_examples.len() < 10 {
                        false_examples
                            .push(format!("{} -> committed {:?}", entry.text, committed));
                    }
                }
            }
        }
        // Finish the composition with Space (commits the remaining tail).
        let response = session.process_key(KEY_SPACE);
        if let Some(text) = response.commit_text {
            committed.push_str(&text);
        }
        sentences += 1;
        typed += keys.len();
        gold_chars += entry.text.chars().count();
        flush_gold += entry.text.chars().count();
        flush_edits += char_edit(&committed, &entry.text);
        if committed == entry.text {
            finish_ok += 1;
        } else if !falsey {
            finish_bad += 1;
        }
    }
    println!(
        "sentences {sentences} keys {typed} auto-commit events {events} \
         ({:.2}/sentence) false commits {false_commits} ({:.3}%/event)",
        events as f64 / sentences as f64,
        false_commits as f64 / events.max(1) as f64 * 100.0
    );
    println!(
        "auto-committed chars {auto_chars} of gold {gold_chars} ({:.1}% typed ahead)",
        auto_chars as f64 / gold_chars.max(1) as f64 * 100.0
    );
    println!(
        "flush CER {:.3}%  exact sentences {:.2}%  non-exact without a false commit {:.3}%",
        flush_edits as f64 / flush_gold.max(1) as f64 * 100.0,
        finish_ok as f64 / sentences.max(1) as f64 * 100.0,
        finish_bad as f64 / sentences.max(1) as f64 * 100.0
    );
    for example in &false_examples {
        println!("FALSE {example}");
    }
}
