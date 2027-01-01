//! Terminal tools for the Hime engine.
//!
//! Interactive tester (the default): loads a scheme, reads simulated
//! keystroke commands from stdin, and prints the `EngineResponse` JSON for
//! every key — the same payload the macOS shell will receive over FFI.
//!
//! Usage:
//!   cargo run -p hime-cli -- [table.txt]
//!   cargo run -p hime-cli -- --sentence [sentence_table.txt]
//!   cargo run -p hime-cli -- --pinyin [py.hdict]
//!   cargo run -p hime-cli -- --shuangpin [scheme-dir]
//!   cargo run -p hime-cli -- build-index [py.hdict] [-o py.hidx]
//!   cargo run -p hime-cli -- build-words [sentence_table.txt] [-o out.words]
//!   cargo run -p hime-cli -- models
//!   cargo run -p hime-cli -- import-model <file-or-dir>...
//!
//! Without a flag the table is a 形码 word table and each encoding looks up
//! words. With `--sentence` the encoding decodes to whole sentences (形码整句)
//! using the n-gram model; it needs the `.hng` model located the same way as
//! everywhere else (see `ngram::find_model_path`: `HIME_SENTENCE_MODEL`, then
//! the user folder `~/.config/hime/sentence-ngram.hng`, then the bundled
//! `data/sentence-ngram.hng`). With `--pinyin` the encoding is full pinyin
//! (全拼) and candidates are pinyin words, 简拼 abbreviations and — when the
//! same `.hng` model is found — whole-sentence decodings, so a combination the
//! pinyin table lacks still appears as a candidate. In the 形码 and 形码整句
//! modes ` `` ` opens 反查: type full pinyin afterwards and each candidate
//! shows the scheme's complete code. With `--shuangpin` the encoding is
//! 双拼: the positional argument is a scheme folder (default
//! `data/schemes/flypy`) whose `shuangpin.toml` maps each key to an initial
//! and a final, every key pair converts to full pinyin, and candidates come
//! from the shared 全拼 table — a 双拼 scheme folder ships no table of its
//! own (SPEC §8.5). The preedit shows the raw keys; `:dpdisplay` switches it
//! to the converted 全拼.
//!
//! `build-index` is not a typing mode: it compiles a pinyin table into the
//! `.hidx` index the engine maps in place of parsing and sorting that table
//! (SPEC §8.1). `platforms/macos/build.sh` runs it while assembling the app
//! bundle, so a shipped install never parses a table at all.
//!
//! `build-words` is not a typing mode either: it extends a 形码整句 table with
//! one edge per common two-character word, coded as the two characters' own
//! codes strung together, plus a count column the decoder reads as the word's
//! character PMI. The result is a complete table written beside the source as
//! `<table>.words`, which `SentenceLexicon::load` reads in place of the table.
//!
//! Commands (one per line):
//!   letters a-z   each letter is sent as one keystroke ("ad" sends 'a','d')
//!   punctuation   any other printable ASCII (and space) is sent as-is,
//!                 so the `ascii_punct` mode can be exercised end to end
//!   :space :bs :esc :enter          control keys
//!   :1 .. :9      digit keys (candidate selection is :1..:5)
//!   :punct        toggle ascii_punct (0 = English, 1 = Chinese punctuation)
//!   :afteralnum   toggle english_punct_after_alnum (first punctuation after
//!                 letters/digits stays English; pressing it again corrects
//!                 it to 中文标点)
//!   :selquote     toggle semicolon_quote_select (';' / ' select 2nd / 3rd)
//!   :dpdisplay    toggle shuangpin_preedit_pinyin (双拼 preedit shows the
//!                 converted 全拼 instead of the raw keys)
//!   :autospace    toggle auto_space (smart spaces around English/digits)
//!   :help         show this help
//!   :quit         exit

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use hime_core::models::{import_model_path, models_status, MODELSCOPE_REPO_URL};
use hime_core::ngram::{find_model_path, NgramModel};
use hime_core::sentence::{SentenceEngine, SentenceLexicon};
use hime_core::pinyin::SharedPinyin;
use hime_core::eval::{load_corpus, Evaluator};
use hime_core::shuangpin::{
    EnglishUserStore, PinStore, SharedShuangpinTables, ShuangpinAssets,
};
use hime_core::{
    load_scheme, quanpin_pins_path, scan_schemes, shuangpin_english_user_path, shuangpin_pins_path,
    user_lexicon_path, CodeType, Config, Dictionary, DoublePinyin, PinyinLexicon, ReverseLookup,
    Session, ShuangpinMode, UserLexicon, KEY_BACKSPACE, KEY_ENTER, KEY_ESCAPE, KEY_SPACE, KEY_TAB,
    MOD_CTRL, MOD_SHIFT,
};

const HELP: &str = "type letters and punctuation to send one keystroke per char; commands: :space :bs :esc :enter :tab :stab :ctrl <k> :ctrlshift <k> :shift <k> :spmode <hybrid|aux_filter|pure> :1-:9 :punct :afteralnum :selquote :dpdisplay :autospace :help :quit";

/// Word-table path: CLI argument, else the default 形码 scheme table, else the
/// copy next to this source tree.
fn word_table(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    let relative = PathBuf::from("data/schemes/liuli_v1/liuli_table.txt");
    if relative.is_file() {
        return relative;
    }
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/schemes/liuli_v1/liuli_table.txt"
    ))
}

/// Sentence-table path: CLI argument, else the default 形码整句 scheme table,
/// else the copy next to this source tree.
fn sentence_table(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    let relative = PathBuf::from("data/schemes/liuli_v1_sentence/liuli_table.txt");
    if relative.is_file() {
        return relative;
    }
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/schemes/liuli_v1_sentence/liuli_table.txt"
    ))
}

/// Which candidate source the tester runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// 形码 word table.
    Table,
    /// 形码整句 decoder.
    Sentence,
    /// 全拼 pinyin words.
    Pinyin,
    /// 双拼 keys over the shared 全拼 table.
    Shuangpin,
}

/// Split `argv` into the mode flag and the first positional path (a table, or
/// a scheme folder in 双拼 mode).
fn parse_args() -> (Mode, Option<PathBuf>) {
    let mut mode = Mode::Table;
    let mut table: Option<PathBuf> = None;
    for arg in std::env::args().skip(1) {
        if arg == "--sentence" || arg == "-s" {
            mode = Mode::Sentence;
        } else if arg == "--pinyin" || arg == "-p" {
            mode = Mode::Pinyin;
        } else if arg == "--shuangpin" || arg == "-d" {
            mode = Mode::Shuangpin;
        } else if table.is_none() && !arg.starts_with('-') {
            table = Some(PathBuf::from(arg));
        }
    }
    (mode, table)
}

/// Pinyin-table path: CLI argument, else the shipped 全拼 scheme table.
fn pinyin_table(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    let relative = PathBuf::from("data/schemes/pinyin/py.hdict");
    if relative.is_file() {
        return relative;
    }
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/schemes/pinyin/py.hdict"
    ))
}

/// 双拼 scheme folder: CLI argument, else the shipped 小鹤 scheme.
fn scheme_dir(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = explicit {
        return path;
    }
    let relative = PathBuf::from("data/schemes/flypy");
    if relative.is_dir() {
        return relative;
    }
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/schemes/flypy"
    ))
}

/// Compile a pinyin table into the `.hidx` index the engine maps in place of
/// parsing the table (SPEC §8.1):
/// `hime-cli build-index [table] [-o out.hidx]`.
///
/// The table is always read from its rows: an index that is already there is
/// what this replaces, never the input. What it wrote is mapped back before the
/// command reports success, so a bad container fails a build instead of
/// silently costing every user the slow path.
fn build_index(args: &[String]) -> ExitCode {
    let mut table: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-h" || arg == "--help" {
            eprintln!(
                "usage: hime-cli build-index [table.hdict|table.txt] [-o out.hidx]\n\
                 default table: {};\ndefault output: <table>.hidx beside it",
                pinyin_table(None).display()
            );
            return ExitCode::SUCCESS;
        } else if (arg == "-o" || arg == "--output") && index + 1 < args.len() {
            out = Some(PathBuf::from(&args[index + 1]));
            index += 2;
        } else if table.is_none() && !arg.starts_with('-') {
            table = Some(PathBuf::from(arg));
            index += 1;
        } else {
            eprintln!("hime-cli: build-index: unexpected argument {arg}");
            return ExitCode::FAILURE;
        }
    }

    let table = pinyin_table(table);
    if !table.is_file() {
        eprintln!("hime-cli: build-index: no table at {}", table.display());
        return ExitCode::FAILURE;
    }
    let out = out.unwrap_or_else(|| hime_core::pinyin::index_path(&table));

    let started = Instant::now();
    let lexicon = match PinyinLexicon::parse_file(&table) {
        Ok(lexicon) => lexicon,
        Err(e) => {
            eprintln!("hime-cli: build-index: failed to read {}: {e}", table.display());
            return ExitCode::FAILURE;
        }
    };
    let parsed_ms = started.elapsed().as_millis();

    let started = Instant::now();
    if let Err(e) = lexicon.write_index(&out, &table) {
        eprintln!("hime-cli: build-index: failed to write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    let written_ms = started.elapsed().as_millis();
    let file_bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);

    let started = Instant::now();
    let checked = match PinyinLexicon::load(&table) {
        Ok(checked) => checked,
        Err(e) => {
            eprintln!("hime-cli: build-index: the table stopped loading: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mapped_ms = started.elapsed().as_millis();
    if !checked.from_index() {
        eprintln!(
            "hime-cli: build-index: {} was written but the engine still parses the table",
            out.display()
        );
        return ExitCode::FAILURE;
    }
    if checked.entry_count() != lexicon.entry_count()
        || checked.key_count() != lexicon.key_count()
        || checked.slot_count() != lexicon.slot_count()
    {
        eprintln!(
            "hime-cli: build-index: {} does not match the table ({} rows / {} keys / {} slots \
             against {} / {} / {})",
            out.display(),
            checked.entry_count(),
            checked.key_count(),
            checked.slot_count(),
            lexicon.entry_count(),
            lexicon.key_count(),
            lexicon.slot_count()
        );
        return ExitCode::FAILURE;
    }

    eprintln!(
        "hime-cli: parsed {} rows ({} keys, {} slots) from {} in {} ms",
        lexicon.entry_count(),
        lexicon.key_count(),
        lexicon.slot_count(),
        table.display(),
        parsed_ms
    );
    eprintln!(
        "hime-cli: wrote {} of index to {} in {} ms",
        megabytes(file_bytes),
        out.display(),
        written_ms
    );
    eprintln!(
        "hime-cli: loading it back takes {} ms — 反查 and 全拼 no longer parse the table",
        mapped_ms
    );
    ExitCode::SUCCESS
}

/// `hime-cli build-words [table] [-o out.words]`: extend a sentence table with
/// word edges and counts (plan Phase 2 item 2). Writes a complete table — the
/// source rows plus one edge per common two-character word, coded as the two
/// characters' own codes strung together, with the word's count in the third
/// column. `SentenceLexicon::load` reads it in place of the table when it sits
/// beside it as `<table>.words`.
fn build_words(args: &[String]) -> ExitCode {
    let mut table: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut bigram: Option<PathBuf> = None;
    let mut charfreq: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-h" || arg == "--help" {
            eprintln!(
                "usage: hime-cli build-words [table.txt] [-o out.words] \\\n\
                 \x20  [--bigram FILE] [--charfreq FILE]\n\
                 default table: {}\n\
                 --bigram / --charfreq supply the word and character counts (one \
                 `text<TAB>count` row each); without them only the table's own \
                 counts, if any, are used.",
                sentence_table(None).display()
            );
            return ExitCode::SUCCESS;
        } else if (arg == "-o" || arg == "--output") && index + 1 < args.len() {
            out = Some(PathBuf::from(&args[index + 1]));
            index += 2;
        } else if arg == "--bigram" && index + 1 < args.len() {
            bigram = Some(PathBuf::from(&args[index + 1]));
            index += 2;
        } else if arg == "--charfreq" && index + 1 < args.len() {
            charfreq = Some(PathBuf::from(&args[index + 1]));
            index += 2;
        } else if table.is_none() && !arg.starts_with('-') {
            table = Some(PathBuf::from(arg));
            index += 1;
        } else {
            eprintln!("hime-cli: build-words: unexpected argument {arg}");
            return ExitCode::FAILURE;
        }
    }

    let table = sentence_table(table);
    if !table.is_file() {
        eprintln!("hime-cli: build-words: no table at {}", table.display());
        return ExitCode::FAILURE;
    }
    let out = out.unwrap_or_else(|| table.with_extension("words"));

    let started = Instant::now();
    let (words, chars) = match (
        optional_counts(bigram.as_deref(), 2),
        optional_counts(charfreq.as_deref(), 1),
    ) {
        (Ok(words), Ok(chars)) => (words, chars),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("hime-cli: build-words: {e}");
            return ExitCode::FAILURE;
        }
    };
    let lexicon = match SentenceLexicon::load(&table) {
        Ok(lexicon) => lexicon,
        Err(e) => {
            eprintln!("hime-cli: build-words: failed to read {}: {e}", table.display());
            return ExitCode::FAILURE;
        }
    };
    let written = match hime_core::sentence::write_word_edges(&lexicon, &table, words, chars) {
        Ok(written) => written,
        Err(e) => {
            eprintln!("hime-cli: build-words: failed to read {}: {e}", table.display());
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = written.write(&out) {
        eprintln!("hime-cli: build-words: failed to write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    eprintln!(
        "hime-cli: wrote {} rows to {} in {} ms",
        written.rows,
        out.display(),
        started.elapsed().as_millis()
    );
    ExitCode::SUCCESS
}

/// `Some(path)` counts read, `None` passed through; anything else is the read error.
fn optional_counts(
    path: Option<&Path>,
    length: usize,
) -> Result<Option<std::collections::HashMap<String, u64>>, String> {
    path.map(|path| read_counts(path, length)).transpose()
}

/// Read `text<TAB>count` rows, keeping only texts of `length` characters.
fn read_counts(
    path: &Path,
    length: usize,
) -> Result<std::collections::HashMap<String, u64>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut counts = std::collections::HashMap::new();
    for line in text.lines() {
        let mut cols = line.split('\t');
        let (Some(word), Some(count)) = (cols.next(), cols.next()) else { continue };
        if word.chars().count() != length {
            continue;
        }
        let Ok(count) = count.trim().parse::<u64>() else { continue };
        if count > 0 {
            counts.insert(word.to_string(), count);
        }
    }
    Ok(counts)
}

/// Byte count phrased in megabytes, for the build log.
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// `hime-cli eval`: score whole-sentence decoding against a corpus (SPEC §11).
///
/// One row per scheme, plus the misses of the last scheme when `--verbose`.
/// The learned user model is never loaded, so the numbers describe the scheme
/// and the n-gram model alone.
fn eval(args: &[String]) -> ExitCode {
    let mut corpus: Option<PathBuf> = None;
    let mut model: Option<PathBuf> = None;
    let mut word_model: Option<PathBuf> = None;
    let mut no_word_lm = false;
    let mut pinyin_table_arg: Option<PathBuf> = None;
    let mut table_arg: Option<PathBuf> = None;
    let mut export_dir: Option<PathBuf> = None;
    let mut scheme_dirs: Vec<String> = Vec::new();
    let mut all = false;
    let mut limit: usize = 0;
    let mut verbose = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "-h" | "--help" => {
                eprintln!(
                    "usage: hime-cli eval [options]\n\
                     \n\
                     Scores whole-sentence decoding over a corpus of \
                     {{\"text\",\"pinyin\"}} lines.\n\
                     The learned user model is never used.\n\
                     \n\
                     options:\n\
                     \x20 --corpus PATH        corpus file (default: data/corpus/sentences.jsonl)\n\
                     \x20 --model PATH         char n-gram .hng / .hng2 model (default: engine discovery)\n\
                     \x20 --word-model PATH    optional word-level .hwng model (overrides HIME_WORD_LM)\n\
                     \x20 --no-word-lm         disable word-level .hwng fusion for this run\n\
                     \x20 --pinyin-table PATH  全拼 table (default: data/schemes/pinyin/py.hdict)\n\
                     \x20 --table PATH         score a 形码整句 table file directly, no scheme folder\n\
                     \x20 --scheme DIR         scheme folder under data/schemes; repeatable\n\
                     \x20 --all                every bundled sentence scheme (全拼 + 形码整句)\n\
                     \x20 --limit N            score only the first N corpus lines\n\
                     \x20 --export-misses DIR  write each scheme's 错句 as\n\
                     \x20                      <scheme>-misses.tsv into DIR (created);\n\
                     \x20                      columns 原句/编码串/实际首选/正确候选实际排位\n\
                     \x20 --verbose            print the misses of each scheme"
                );
                return ExitCode::SUCCESS;
            }
            "--all" => {
                all = true;
                index += 1;
            }
            "--verbose" | "-v" => {
                verbose = true;
                index += 1;
            }
            "--no-word-lm" => {
                no_word_lm = true;
                index += 1;
            }
            "--corpus" | "--model" | "--word-model" | "--pinyin-table" | "--table" | "--scheme"
            | "--limit" | "--export-misses" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("hime-cli: eval: {arg} needs a value");
                    return ExitCode::FAILURE;
                };
                match arg {
                    "--corpus" => corpus = Some(PathBuf::from(value)),
                    "--model" => model = Some(PathBuf::from(value)),
                    "--word-model" => word_model = Some(PathBuf::from(value)),
                    "--pinyin-table" => pinyin_table_arg = Some(PathBuf::from(value)),
                    "--table" => table_arg = Some(PathBuf::from(value)),
                    "--scheme" => scheme_dirs.push(value.clone()),
                    "--export-misses" => export_dir = Some(PathBuf::from(value)),
                    _ => match value.parse() {
                        Ok(n) => limit = n,
                        Err(_) => {
                            eprintln!("hime-cli: eval: --limit wants a number, got {value:?}");
                            return ExitCode::FAILURE;
                        }
                    },
                }
                index += 2;
            }
            other => {
                eprintln!("hime-cli: eval: unexpected argument {other}");
                return ExitCode::FAILURE;
            }
        }
    }

    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let corpus_path = corpus.unwrap_or_else(|| repo.join("data/corpus/sentences.jsonl"));
    let entries = match load_corpus(&corpus_path) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("hime-cli: eval: {}", e);
            return ExitCode::FAILURE;
        }
    };
    let entries = if limit == 0 || limit >= entries.len() {
        entries
    } else {
        entries[..limit].to_vec()
    };

    if no_word_lm {
        std::env::set_var("HIME_WORD_LM", "none");
        hime_core::word_lm::reset_cache();
    } else if let Some(ref wm) = word_model {
        if !wm.is_file() {
            eprintln!("hime-cli: eval: word model not found at {}", wm.display());
            return ExitCode::FAILURE;
        }
        std::env::set_var("HIME_WORD_LM", wm);
        hime_core::word_lm::reset_cache();
    }

    let model_path = match model {
        Some(path) => path,
        None => match find_model_path() {
            Some(path) => path,
            None => {
                eprintln!(
                    "hime-cli: eval: no n-gram model found; pass --model PATH or install one"
                );
                return ExitCode::FAILURE;
            }
        },
    };
    let pinyin_table_path = pinyin_table_arg.unwrap_or_else(|| pinyin_table(None));

    // A bare table has no folder to scan for; score it as a 形码整句 scheme.
    if let Some(table) = table_arg {
        let started = Instant::now();
        let evaluator = match Evaluator::from_sentence_table(&table, &model_path, "table") {
            Ok(evaluator) => evaluator,
            Err(e) => {
                eprintln!("hime-cli: eval: {e}");
                return ExitCode::FAILURE;
            }
        };
        let report = evaluator.run(&entries, &mut |_, _| {});
        print_report(&report, started.elapsed().as_secs_f64(), verbose);
        if let Some(dir) = &export_dir {
            if let Err(e) = export_misses(dir, &report) {
                eprintln!("hime-cli: eval: {e}");
                return ExitCode::FAILURE;
            }
        }
        return ExitCode::SUCCESS;
    }

    // Which schemes: the named ones, or every sentence scheme when --all.
    // The bundled folder first, then the user's data folder, so a scheme the
    // user dropped in is scored too (same order the panel uses).
    let schemes_root = repo.join("data/schemes");
    let mut wanted: Vec<String> = scheme_dirs;
    if all || wanted.is_empty() {
        let mut roots = vec![schemes_root.clone()];
        if let Some(user) = hime_core::schemes_dir().filter(|dir| dir.is_dir()) {
            roots.push(user);
        }
        for root in roots {
            for info in scan_schemes(&root) {
                if matches!(
                    info.metadata.code_type,
                    CodeType::Quanpin | CodeType::XingmaSentence
                ) && !wanted.contains(&info.dir)
                {
                    wanted.push(info.dir);
                }
            }
        }
    }
    if wanted.is_empty() {
        eprintln!("hime-cli: eval: no sentence scheme to score");
        return ExitCode::FAILURE;
    }

    eprintln!(
        "hime-cli: eval: {} sentences from {}\nhime-cli: eval: model {}",
        entries.len(),
        corpus_path.display(),
        model_path.display()
    );
    if let Some(wpath) = hime_core::word_lm::find_word_lm_path() {
        eprintln!("hime-cli: eval: word-lm {}", wpath.display());
    }

    let mut failures = 0usize;
    for dir in &wanted {
        // A scheme may live in the bundled folder or in the user's data
        // folder; load whichever one has it.
        let mut candidates = vec![schemes_root.join(dir)];
        if let Some(user) = hime_core::schemes_dir() {
            let path = user.join(dir);
            if path != candidates[0] {
                candidates.push(path);
            }
        }
        let Some(folder) = candidates.into_iter().find(|path| path.is_dir()) else {
            eprintln!("hime-cli: eval: scheme {dir}: no such folder");
            failures += 1;
            continue;
        };
        let info = match load_scheme(&folder) {
            Ok(info) => info,
            Err(e) => {
                eprintln!("hime-cli: eval: scheme {dir}: {e}");
                failures += 1;
                continue;
            }
        };
        let evaluator = match Evaluator::load(&info, &pinyin_table_path, &model_path) {
            Ok(evaluator) => evaluator,
            Err(e) => {
                eprintln!("hime-cli: eval: scheme {dir}: {e}");
                failures += 1;
                continue;
            }
        };
        let started = Instant::now();
        let report = evaluator.run(&entries, &mut |_, _| {});
        print_report(&report, started.elapsed().as_secs_f64(), verbose);
        if let Some(dir) = &export_dir {
            if let Err(e) = export_misses(dir, &report) {
                eprintln!("hime-cli: eval: {e}");
                failures += 1;
            }
        }
    }

    if failures > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// One scheme's result line, plus its misses when `verbose`.
fn print_report(report: &hime_core::EvalReport, elapsed: f64, verbose: bool) {
    // The effort column has no number to show until a pair of keys was priced.
    let equiv = report
        .mean_equiv_per_key
        .map_or_else(|| "—".to_string(), |mean| format!("{mean:.3}"));
    println!(
        "{:<20} {:<10} top1 {:6.2}%  top5 {:6.2}%  top{} {:6.2}%  CER {:5.2}%  keys/char {:.3}  equiv/key {:>5}  unencodable {}  ({:.1}s)",
        report.scheme,
        format!("{:?}", report.code_type),
        report.top1_percent(),
        report.top5_percent(),
        hime_core::EVAL_CANDIDATES,
        report.top_any_percent(),
        report.cer_percent(),
        report.mean_keys_per_char,
        equiv,
        report.unencodable,
        elapsed
    );
    if !verbose {
        return;
    }
    for miss in report.misses().iter().take(10) {
        println!(
            "    rank {:>2}  {}\n              got {}",
            miss.rank,
            miss.expected,
            miss.candidates.first().map_or("<none>", String::as_str)
        );
    }
    for example in &report.unencodable_examples {
        println!("    cannot spell: {example}");
    }
}

/// Write one scheme's 错句 as `<scheme>-misses.tsv` under `--export-misses DIR`
/// (SPEC §11.3): 原句, 编码串, 实际首选, 正确候选实际排位. The folder is created
/// on demand, so `--all` can point at a directory that is not there yet.
fn export_misses(dir: &Path, report: &hime_core::EvalReport) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    let path = dir.join(format!("{}-misses.tsv", report.scheme));
    std::fs::write(&path, report.misses_tsv())
        .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    eprintln!(
        "hime-cli: eval: {} 错句 {} 句 → {}",
        report.scheme,
        report.miss_count(),
        path.display()
    );
    Ok(())
}

/// Print the ModelScope model catalog and local installation status.
fn show_models() -> ExitCode {
    let status = models_status();
    println!("ModelScope repo : {}", status.repo_url);
    println!(
        "User data dir   : {}",
        status.data_dir.as_deref().unwrap_or("(unresolved)")
    );
    for asset in &status.assets {
        let state = if asset.installed {
            format!(
                "installed ({})",
                asset.installed_path.as_deref().unwrap_or("—")
            )
        } else if let Some(err) = asset.error.as_deref() {
            format!("invalid ({err})")
        } else {
            format!("missing (~{:.1} MB)", asset.expected_bytes as f64 / 1_000_000.0)
        };
        println!("  {:<22} {}", asset.file_name, state);
    }
    if status.any_missing {
        println!(
            "\nDownload from {} or import local files via:\n  hime-cli import-model <path-to-.hng/.hng2/.hwng/.h4d-or-dir>",
            MODELSCOPE_REPO_URL
        );
    }
    ExitCode::SUCCESS
}

/// Offline import of one or more `.hng` / `.hng2` / `.hwng` / `.h4d` model
/// files (or directories) into the user data directory (`~/.config/hime/`).
fn import_models_cmd(args: &[String]) -> ExitCode {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "usage: hime-cli import-model <file-or-dir>...\n\
             validates and copies .hng / .hng2 / .hwng / .h4d model files into the Hime user data directory"
        );
        return if args.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    let mut any_ok = false;
    let mut had_err = false;
    for raw in args {
        let report = import_model_path(Path::new(raw), false, None);
        if report.ok {
            for item in report.imported {
                any_ok = true;
                println!(
                    "hime-cli: imported {} ({} bytes) -> {}",
                    item.file_name, item.file_bytes, item.target_path
                );
            }
        } else {
            had_err = true;
            eprintln!(
                "hime-cli: import-model {raw}: {}",
                report.error.as_deref().unwrap_or("failed")
            );
        }
    }
    if any_ok && !had_err {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "build-index") {
        return build_index(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "eval") {
        return eval(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "build-words") {
        return build_words(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "models") {
        return show_models();
    }
    if args.first().is_some_and(|arg| arg == "import-model") {
        return import_models_cmd(&args[1..]);
    }
    let (mode, table_arg) = parse_args();
    // 反查 needs a pinyin table beside the active shape scheme. One handle for
    // the whole process, the same table a 全拼 session reads (SPEC §8.4).
    let pinyin_path = pinyin_table(None);
    let shared_pinyin = Arc::new(SharedPinyin::new(&pinyin_path));

    if mode == Mode::Pinyin {
        let path = match &table_arg {
            Some(path) => path.clone(),
            None => pinyin_path.clone(),
        };
        let started = Instant::now();
        let lexicon = match PinyinLexicon::load(&path) {
            Ok(lexicon) => Arc::new(lexicon),
            Err(e) => {
                eprintln!("hime-cli: failed to load pinyin table {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "hime-cli: 全拼 mode — {} entries from {} ({}) in {} ms",
            lexicon.entry_count(),
            path.display(),
            if lexicon.from_index() { "index" } else { "parsed table" },
            started.elapsed().as_millis()
        );
        let model = find_model_path().and_then(|model_path| match NgramModel::load(&model_path) {
            Ok(model) => {
                eprintln!(
                    "hime-cli: 全拼 sentence decoding on ({})",
                    model_path.display()
                );
                Some(Arc::new(model))
            }
            Err(e) => {
                eprintln!("hime-cli: 全拼 sentence decoding off, model failed to load: {e}");
                None
            }
        });
        let scheme_dir = path.parent();
        let shared_sp = SharedShuangpinTables::new();
        let pins = Arc::new(PinStore::load(quanpin_pins_path()));
        let english_user = Arc::new(EnglishUserStore::load(shuangpin_english_user_path()));
        let assets =
            ShuangpinAssets::load_for_scheme(scheme_dir, &shared_sp, pins, english_user);
        let cfg = scheme_dir
            .and_then(|dir| load_scheme(dir).ok())
            .map(|info| info.metadata.defaults_for(Config::default()))
            .unwrap_or_default();
        let ulex = user_lexicon_path().map(|p| Arc::new(UserLexicon::load(p)));
        let mut session = match model {
            Some(model) => Session::pinyin_sentence_with_assets(
                lexicon,
                model,
                None,
                hime_core::delta4::shared(),
                assets,
                cfg,
            ),
            None => Session::pinyin_with_assets(lexicon, assets, cfg),
        }
        .with_user_lexicon(ulex.clone());
        eprintln!("hime-cli: {HELP}");
        let code = run(&mut session);
        if let Some(u) = ulex {
            u.flush();
        }
        return code;
    }

    if mode == Mode::Shuangpin {
        let dir = scheme_dir(table_arg);
        let info = match load_scheme(&dir) {
            Ok(info) => info,
            Err(e) => {
                eprintln!("hime-cli: failed to load scheme {}: {e}", dir.display());
                return ExitCode::FAILURE;
            }
        };
        if info.metadata.code_type != CodeType::Shuangpin {
            eprintln!(
                "hime-cli: --shuangpin: {} is a {:?} scheme, not 双拼",
                dir.display(),
                info.metadata.code_type
            );
            return ExitCode::FAILURE;
        }
        let Some(spelling) = info.spelling else {
            eprintln!(
                "hime-cli: --shuangpin: {} holds no shuangpin.toml",
                dir.display()
            );
            return ExitCode::FAILURE;
        };
        let map = match DoublePinyin::load(&spelling) {
            Ok(map) => map,
            Err(e) => {
                eprintln!("hime-cli: failed to load spelling map {spelling}: {e}");
                return ExitCode::FAILURE;
            }
        };
        // The 双拼 scheme reads the shared 全拼 table (SPEC §8.5): its own
        // folder holds a spelling map, never a word table.
        let path = pinyin_table(None);
        let started = Instant::now();
        let lexicon = match PinyinLexicon::load(&path) {
            Ok(lexicon) => Arc::new(lexicon),
            Err(e) => {
                eprintln!("hime-cli: failed to load pinyin table {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "hime-cli: 双拼 mode — {} from {}, {} shared 全拼 entries from {} ({}) in {} ms",
            info.metadata.name,
            spelling,
            lexicon.entry_count(),
            path.display(),
            if lexicon.from_index() { "index" } else { "parsed table" },
            started.elapsed().as_millis()
        );
        let model = find_model_path().and_then(|model_path| match NgramModel::load(&model_path) {
            Ok(model) => {
                eprintln!("hime-cli: 双拼 sentence decoding on ({})", model_path.display());
                Some(Arc::new(model))
            }
            Err(e) => {
                eprintln!("hime-cli: 双拼 sentence decoding off, model failed to load: {e}");
                None
            }
        });
        let shared_sp = SharedShuangpinTables::new();
        let pins = Arc::new(PinStore::load(shuangpin_pins_path()));
        let english_user = Arc::new(EnglishUserStore::load(shuangpin_english_user_path()));
        let assets = ShuangpinAssets::load_for_scheme(Some(&dir), &shared_sp, pins, english_user);
        let cfg = info.metadata.defaults_for(Config::default());
        let ulex = if cfg.user_ngram {
            user_lexicon_path().map(|p| Arc::new(UserLexicon::load(p)))
        } else {
            None
        };
        let mut session = match model {
            Some(model) => Session::shuangpin_sentence_with_assets(
                map,
                lexicon,
                model,
                None,
                hime_core::delta4::shared(),
                assets,
                cfg,
            ),
            None => Session::shuangpin_with_assets(map, lexicon, assets, cfg),
        }
        .with_user_lexicon(ulex.clone());
        eprintln!("hime-cli: {HELP}");
        let code = run(&mut session);
        if let Some(u) = ulex {
            u.flush();
        }
        return code;
    }

    // Both remaining modes offer 反查, which answers a keystroke only from a
    // table that is already in memory (SPEC §8.4). A terminal has no keystroke
    // deadline and a scripted backtick has to be able to rely on the first one,
    // so the tester reads the table here instead of preheating it; hime-core
    // prints what that cost.
    let _ = shared_pinyin.get();
    let mut session = if mode == Mode::Sentence {
        let Some(model) = find_model_path() else {
            eprintln!(
                "hime-cli: --sentence needs a .hng model (download from {MODELSCOPE_REPO_URL}, import via `hime-cli import-model <path>`, or set HIME_SENTENCE_MODEL)"
            );
            return ExitCode::FAILURE;
        };
        let table = sentence_table(table_arg);
        let engine = match SentenceEngine::load(&model, &table) {
            Ok(engine) => Arc::new(
                engine
                    .with_delta4(hime_core::delta4::shared())
                    .with_word_lm(hime_core::word_lm::shared()),
            ),
            Err(e) => {
                eprintln!(
                    "hime-cli: failed to load sentence engine ({} + {}): {e}",
                    model.display(),
                    table.display()
                );
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "hime-cli: 形码整句 mode — model {}, table {}",
            model.display(),
            table.display()
        );
        Session::sentence(Arc::clone(&engine), Config::default()).with_reverse(Arc::new(
            ReverseLookup::for_sentence(Arc::clone(&shared_pinyin), engine),
        ))
    } else {
        let path = word_table(table_arg);
        let dict = match Dictionary::load(&path) {
            Ok(dict) => Arc::new(dict),
            Err(e) => {
                eprintln!("hime-cli: failed to load dictionary {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        eprintln!(
            "hime-cli: loaded {} entries from {}",
            dict.entry_count(),
            path.display()
        );
        eprintln!("hime-cli: 反查 ready (backtick, then full pinyin)");
        Session::new(Arc::clone(&dict))
            .with_reverse(Arc::new(ReverseLookup::for_table(Arc::clone(&shared_pinyin), dict)))
    };
    eprintln!("hime-cli: {HELP}");
    run(&mut session)
}

/// The keystroke loop: one line in, one JSON line per key out. Returns whether
/// the loop ended cleanly (`:quit` or EOF), so stdin failures still exit
/// non-zero.
fn run(session: &mut Session) -> ExitCode {
    let interactive = io::stdin().is_terminal();
    let mut line = String::new();
    loop {
        if interactive {
            print!("hime> ");
            let _ = io::stdout().flush();
        }
        line.clear();
        match io::stdin().lock().read_line(&mut line) {
            Ok(0) => break, // EOF (Ctrl-D)
            Ok(_) => {}
            Err(e) => {
                eprintln!("hime-cli: stdin read error: {e}");
                return ExitCode::FAILURE;
            }
        }
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if let Some(name) = command_name(input) {
            if !handle_command(session, name) {
                break;
            }
        } else {
            for ch in input.chars() {
                if ch.is_ascii_graphic() || ch == ' ' {
                    send_key(session, ch as u32, &ch.to_string());
                } else {
                    eprintln!("hime-cli: unknown character {ch:?} (ASCII only; commands start with ':')");
                }
            }
        }
    }
    ExitCode::SUCCESS
}

/// A line is a command when it starts with ':' and names a known command.
/// Every other line is keystrokes, so ':' itself (mapped punctuation) can be
/// typed as often as desired without colliding with the command prefix.
fn command_name(input: &str) -> Option<&str> {
    let name = input.strip_prefix(':')?;
    let head = name.split_whitespace().next()?;
    let known = matches!(
        head,
        "space"
            | "bs"
            | "backspace"
            | "esc"
            | "escape"
            | "enter"
            | "cr"
            | "tab"
            | "stab"
            | "ctrl"
            | "ctrlshift"
            | "shift"
            | "spmode"
            | "quit"
            | "exit"
            | "q"
            | "help"
            | "h"
            | "punct"
            | "afteralnum"
            | "selquote"
            | "dpdisplay"
            | "autospace"
    ) || (name.chars().count() == 1 && name.chars().next().is_some_and(|ch| ch.is_ascii_digit()));
    known.then_some(name)
}

/// Named command (without the ':'). Returns false when the loop should stop
/// (`:quit`).
fn handle_command(session: &mut Session, name: &str) -> bool {
    let mut parts = name.split_whitespace();
    let head = parts.next().unwrap_or("");
    let arg = parts.next();

    match head {
        "tab" => {
            send_key_mod(session, KEY_TAB, 0, ":tab");
            return true;
        }
        "stab" => {
            send_key_mod(session, KEY_TAB, MOD_SHIFT, ":stab");
            return true;
        }
        "ctrl" => {
            if let Some(ch) = arg.and_then(|s| s.chars().next()) {
                send_key_mod(session, ch as u32, MOD_CTRL, &format!(":ctrl {ch}"));
            } else {
                eprintln!("hime-cli: usage :ctrl <key>");
            }
            return true;
        }
        "ctrlshift" => {
            if let Some(ch) = arg.and_then(|s| s.chars().next()) {
                send_key_mod(
                    session,
                    ch as u32,
                    MOD_CTRL | MOD_SHIFT,
                    &format!(":ctrlshift {ch}"),
                );
            } else {
                eprintln!("hime-cli: usage :ctrlshift <key>");
            }
            return true;
        }
        "shift" => {
            if let Some(ch) = arg.and_then(|s| s.chars().next()) {
                send_key_mod(session, ch as u32, MOD_SHIFT, &format!(":shift {ch}"));
            } else {
                eprintln!("hime-cli: usage :shift <key>");
            }
            return true;
        }
        "spmode" => {
            let next = match arg {
                Some("hybrid") => Some(ShuangpinMode::Hybrid),
                Some("aux_filter" | "fushai") => Some(ShuangpinMode::AuxFilter),
                Some("pure") => Some(ShuangpinMode::Pure),
                _ => {
                    eprintln!("hime-cli: usage :spmode <hybrid|aux_filter|pure>");
                    None
                }
            };
            if let Some(mode) = next {
                let current = session.config();
                session.set_config(Config { shuangpin_mode: mode, ..current });
                eprintln!("hime-cli: shuangpin_mode = {mode:?}");
            }
            return true;
        }
        _ => {}
    }

    let code = match head {
        "space" => KEY_SPACE,
        "bs" | "backspace" => KEY_BACKSPACE,
        "esc" | "escape" => KEY_ESCAPE,
        "enter" | "cr" => KEY_ENTER,
        "quit" | "exit" | "q" => return false,
        "help" | "h" => {
            eprintln!("hime-cli: {HELP}");
            return true;
        }
        "punct" => {
            let current = session.config();
            let next = if current.ascii_punct == 1 { 0 } else { 1 };
            session.set_config(Config { ascii_punct: next, ..current });
            let mode = if next == 1 { "Chinese" } else { "English" };
            eprintln!("hime-cli: ascii_punct = {next} ({mode} punctuation)");
            return true;
        }
        "afteralnum" => {
            let current = session.config();
            let next = !current.english_punct_after_alnum;
            session.set_config(Config {
                english_punct_after_alnum: next,
                ..current
            });
            eprintln!("hime-cli: english_punct_after_alnum = {next}");
            return true;
        }
        "selquote" => {
            let current = session.config();
            let next = !current.semicolon_quote_select;
            session.set_config(Config {
                semicolon_quote_select: next,
                ..current
            });
            eprintln!("hime-cli: semicolon_quote_select = {next}");
            return true;
        }
        "dpdisplay" => {
            let current = session.config();
            let next = !current.shuangpin_preedit_pinyin;
            session.set_config(Config {
                shuangpin_preedit_pinyin: next,
                ..current
            });
            let shown = if next { "converted 全拼" } else { "raw keys" };
            eprintln!("hime-cli: shuangpin_preedit_pinyin = {next} (preedit shows {shown})");
            return true;
        }
        "autospace" => {
            let current = session.config();
            let next = !current.auto_space;
            session.set_config(Config {
                auto_space: next,
                ..current
            });
            eprintln!("hime-cli: auto_space = {next}");
            return true;
        }
        other => {
            let ch = other.chars().next().unwrap();
            ch as u32
        }
    };
    send_key(session, code, &format!(":{name}"));
    true
}

/// One keystroke in, one JSON line out.
fn send_key(session: &mut Session, code: u32, label: &str) {
    send_key_mod(session, code, 0, label);
}

fn send_key_mod(session: &mut Session, code: u32, modifiers: u32, label: &str) {
    let response = session.process_key_with_modifiers(code, modifiers);
    let json = serde_json::to_string(&response).expect("EngineResponse always serializes");
    println!("{label} => {json}");
    let _ = io::stdout().flush();
}
