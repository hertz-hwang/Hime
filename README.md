<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime</h1>

<p align="center">
  An offline Chinese input method for macOS with a Rust core and a stateless Swift shell.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-0E8078?style=flat-square" alt="MIT License">
  <img src="https://img.shields.io/badge/version-0.1.0-0E8078?style=flat-square" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/macOS-13%2B-12211F?style=flat-square&logo=apple&logoColor=white" alt="macOS 13+">
  <img src="https://img.shields.io/badge/Rust-2021-12211F?style=flat-square&logo=rust&logoColor=white" alt="Rust 2021">
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_CN.md">简体中文</a>
</p>

> Type `wjxvgkownllcfzfuc` in Liuli Sentence mode and Hime puts `我想去北京看电影` in the first slot. Across the 49,984-sentence benchmark corpus in this repo, top-1 accuracy reaches **99.00%** offline, with all state and decoding running in synchronous Rust.

<p align="center">
  <img src="assets/demo.gif" alt="Typing one sentence in Quanpin, Xiaohe Shuangpin, and Liuli Sentence via hime-cli" width="880">
</p>

<p align="center">
  <em>Typing the same sentence in Quanpin (29 keys), Xiaohe Shuangpin (16 keys), and Liuli Sentence (15 keys). Recorded directly from <code>hime-cli</code> with the sentence model loaded.</em>
</p>

<details>
<summary>Raw JSON response from the third example</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":1}
```

Every keystroke returns an `EngineResponse` over the C ABI. The macOS shell renders these fields directly without maintaining local typing state.

</details>

---

**Contents:** [Who Is This For](#who-is-this-for) · [Key Features](#key-features) · [Quick Start](#quick-start) · [Usage](#usage) · [Input Schemes](#input-schemes) · [Architecture](#architecture) · [Documentation](#documentation) · [Security](#security) · [Contributing](#contributing) · [License](#license)

## Who Is This For

| If you want to... | Start here |
|---|---|
| Install and use an offline Chinese IME on macOS | [Quick Start](#quick-start) |
| Run Quanpin, Shuangpin, or shape-based tables (or load your own) | [Input Schemes](#input-schemes) |
| Check sentence decoding accuracy and CLI workflows | [Usage](#usage) |
| Explore the Rust core, FFI layer, or contribute | [Architecture](#architecture) / [Contributing](#contributing) |

## Key Features

- **Offline whole-sentence decoding**: beam search over a word graph scored by a memory-mapped character 3-gram model (`.hng`, with optional 4-gram delta table).
- **Five built-in schemes**: ships with Quanpin, Xiaohe Shuangpin, Ziranma Shuangpin, Liuli Word, and Liuli Sentence; drop a scheme folder with `metadata.toml` into `~/.config/hime/schemes/` to add your own.
- **Pinyin reverse lookup**: in shape-based schemes, type `` ` `` followed by full pinyin to look up characters and see their exact shape codes next to each candidate.
- **Context-aware punctuation**: maps 20 full-width keys, alternates open/close quotes across a session, and keeps punctuation half-width after letters or digits (`12:30`) until pressed a second time to switch to full-width (`12：`).
- **Local user learning**: updates a local user n-gram model from committed text, with a built-in window to search, edit, or remove entries.
- **Typing statistics and heatmaps**: tracks speed, keystrokes/s, code length, first-choice rate, a 53-week activity grid, and per-scheme keyboard heatmaps with hand and finger balance.
- **Built-in trainer and evaluator**: bundles Higen Datch (a standalone typing trainer with code hints, built-in drills, book imports, and key-effort metrics) alongside `hime-cli eval` for corpus benchmarking.
- **Stateless macOS shell**: all typing state, lexicons, and decoding live in synchronous Rust (`hime-core`), while Swift only forwards keys and renders responses over a small JSON C ABI.

## Quick Start

### Install on macOS

Requires macOS 13+, Xcode Command Line Tools (`swiftc`), and a recent stable Rust toolchain. No Xcode project is needed; `build.sh` compiles everything from the command line:

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
platforms/macos/build.sh --install
```

The script compiles `libhime_ffi.a` and the Swift sources, builds the pinyin `.hidx` index, ad-hoc signs `Hime.app`, installs it into `~/Library/Input Methods/`, registers the input source, and restarts the menu agent.

Then enable **Hime (嗨输入法)** in **System Settings → Keyboard → Input Sources → +**. You can open preferences from the input menu or via `open -a Hime`.

<details>
<summary>Build without installing</summary>

```bash
platforms/macos/build.sh
```

Outputs `platforms/macos/build/Hime.app` without touching `~/Library/Input Methods/`.

</details>

### Try in the terminal

You can test the exact same engine without installing the macOS IME:

```bash
cargo run -q --release -p hime-cli -- --pinyin
```

Type letters and press Enter to inspect the engine response. On a fresh checkout, the first run parses the 11.4 MB Quanpin table (~4 s); running `build-index` once generates the `.hidx` file so subsequent starts load immediately via `mmap`:

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
```

### Sentence model

The 527 MB `.hng` language model is not checked into Git. Without it, word lookup, reverse lookup, punctuation, statistics, and the trainer still work normally, and only whole-sentence candidates are disabled (shown as `offLine` in the preferences model page).

Hime checks the following locations in order and uses the first readable file:

1. Custom path set in Preferences → Model (`hime_set_model_path`; if explicitly set and missing, Hime stops here instead of falling back)
2. `HIME_SENTENCE_MODEL` environment variable
3. `~/.config/hime/sentence-ngram.hng`
4. `data/sentence-ngram.hng` in the repository checkout or working directory

## Usage

### Whole-sentence and word lookup (`hime-cli`)

`hime-cli` reads simulated keystrokes from stdin and prints one `EngineResponse` JSON line per key. Extract the final candidate list with `jq`:

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

Without a sentence model installed, lookup falls back to words:

```text
woxiangqubeijingkandianying
我想去
我想
我向
我像
```

With the `.hng` model installed, the same command decodes the full sentence:

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

Switch modes with CLI flags:

```bash
cargo run -q --release -p hime-cli -- --pinyin      # Quanpin (words + sentences with model)
cargo run -q --release -p hime-cli -- --shuangpin   # Shuangpin (defaults to Xiaohe)
cargo run -q --release -p hime-cli -- --sentence    # Shape-based sentence decoding (Liuli)
cargo run -q --release -p hime-cli --               # Shape-based word table (Liuli)
```

In interactive sessions, use `:1`..`:9`, `:space`, `:bs`, `:esc`, and `:enter` for selection and control keys; `:punct`, `:afteralnum`, `:selquote`, and `:dpdisplay` toggle options; `:help` lists all commands and `:quit` exits.

### Reverse lookup

In shape-based modes, prefix full pinyin with `` ` `` to see each candidate's code in the active scheme (returned in the `comment` field):

```bash
printf '`nihao\n' | cargo run -q --release -p hime-cli -- 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, (.candidates[] | "\(.text)\t\(.comment)")'
```

```text
`ni hao
你好	flol
拟好	vyol
你好像	flll olgu iwpu
你好好	flll olgu olgu
你好吗	fopw
```

This runs directly against the lookup tables and does not require the sentence model.

### Punctuation and Shuangpin display

- **Smart half-width after alphanumeric input**: with Chinese punctuation and *English punctuation after letters or digits* enabled, typing `12:30` keeps `:` half-width. Pressing `:` a second time immediately replaces it in place with `：` (`12：`) via `replace_text`.
- **Shuangpin pinyin preview**: toggle `:dpdisplay` (or `shuangpin_preedit_pinyin` in preferences) to show converted full pinyin instead of raw double-pinyin keys in `code_line`:

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

### Whole-sentence evaluation

Benchmark any sentence-capable scheme against the bundled 49,984-sentence corpus (`data/corpus/sentences.jsonl`):

```bash
cargo run -q --release -p hime-cli -- eval --scheme liuli_v1_sentence --scheme pinyin
```

Measured on commit `2d03dd2` (Apple M3 Max, 49,984 sentences, `~/.config/hime/sentence-ngram.hng`):

```text
liuli_v1_sentence    XingmaSentence top1  99.00%  top5  99.99%  top10 100.00%  CER  0.10%  keys/char 2.255  equiv/key 1.322  unencodable 0  (5.6s)
pinyin               Quanpin    top1  58.67%  top5  77.18%  top10 79.10%  CER  5.04%  keys/char 3.001  equiv/key 1.290  unencodable 0  (14.1s)
```

Evaluation ignores the learned user model so scores stay reproducible across machines. Pass `--export-misses DIR` to write missed sentences as TSV files with the code, top candidate, and actual rank of the expected sentence.

<details>
<summary>Offline index and word-edge builds</summary>

```bash
# Pre-compile the Quanpin table into a memory-mappable .hidx index
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict

# Augment a shape sentence table with two-character word edges (requires external corpus counts)
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`platforms/macos/build.sh` runs `build-index` automatically during packaging. See `plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md` (§5.8) for `build-words` details (which raised Liuli Sentence top-1 from 99.00% to 99.27%). Generated `.hidx` and `.words` artifacts are gitignored.

</details>

## Input Schemes

| Folder | Name | Type | Table | Author |
|---|---|---|---|---|
| `pinyin` | Quanpin | `0` (Quanpin) | 992,524 entries in `py.hdict` (11.4 MB, deflate) | — |
| `flypy` | Xiaohe Shuangpin | `1` (Shuangpin) | Spelling map (`shuangpin.toml`), shares Quanpin table | 鹤大 |
| `zrmpy` | Ziranma Shuangpin | `1` (Shuangpin) | Spelling map (`shuangpin.toml`), shares Quanpin table | 周志农 |
| `liuli_v1` | Liuli Word | `2` (Shape) | 372,473 rows | 荒 |
| `liuli_v1_sentence` | Liuli Sentence | `3` (Shape + sentence) | 131,539 rows | 荒 |

Each scheme lives in a folder with `metadata.toml` plus a `*.txt` table (or `shuangpin.toml` for Shuangpin). `metadata.toml` defines per-scheme defaults (`max_code`, `auto_commit`, `auto_commit_length`, `commit_next_code`, `ascii_punct`, `user_ngram`). User preferences such as page size, candidate orientation, inline vs. window preedit, smart alphanumeric punctuation, `;`/`'` selection, and Shuangpin display persist across scheme switches.

User files follow the same layout under `~/.config/hime/` (overridable via `HIME_CONFIG_HOME` or `XDG_CONFIG_HOME`). A user scheme with the same folder name overrides the bundled one:

| Path | Purpose |
|---|---|
| `~/.config/hime/schemes/<name>` | Custom or overridden input schemes |
| `~/.config/hime/sentence-ngram.hng` | Whole-sentence n-gram model |
| `~/.config/hime/userNgram/user.hng` | Learned user n-gram model |
| `~/.config/hime/statistics/typing.json` | Typing statistics and keyboard heatmaps |
| `~/.config/hime/statistics/practice.json` | Higen Datch practice records and progress |
| `~/.config/hime/articles/` | Imported books for Higen Datch |

## Architecture

```mermaid
flowchart LR
    K[keyDown] --> S["macOS IMK Shell<br/>HimeInputController"]
    S -->|"key code"| F["hime-ffi<br/>C ABI (JSON)"]
    F --> P["Processor::decide<br/>key + state -> Action"]
    P --> SE["Session<br/>Single owner of typing state"]
    SE --> PL["Pipeline<br/>Translators -> Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>SentenceLexicon"]
    PL --> N["3-gram + delta4 + User Model"]
    L --> SE
    N --> SE
    SE -->|"EngineResponse JSON"| F
    F --> W["Candidate Window<br/>Stateless renderer"]
```

| Component | Responsibility |
|---|---|
| `crates/hime-core` | State machine, lexicons, whole-sentence decoder, punctuation, statistics, typing practice, and evaluation |
| `crates/hime-ffi` | 27 C ABI functions in [`crates/hime-ffi/hime.h`](crates/hime-ffi/hime.h); structured data crosses as JSON strings freed via `hime_free_string` |
| `crates/hime-cli` | Interactive keystroke tester, `build-index`, `build-words`, and `eval` |
| `platforms/macos` | IMK server, custom candidate window, preferences UI, user-model editor, and Higen Datch trainer |

The engine runs synchronously on the caller's thread with no async runtime or background worker threads. Translators and filters are `Send + Sync` so the FFI layer can safely accept calls from any thread.

<details>
<summary>Repository layout</summary>

```text
crates/               Rust workspace (hime-core, hime-ffi, hime-cli)
data/schemes/         Bundled input schemes (table + metadata.toml)
data/corpus/          49,984 evaluation sentences and 12,004 practice streams
data/practice/        Built-in single-character 500 drills and random articles
data/equivalence.txt  Key-pair effort table shared by trainer and evaluator
docs/                 Engine and macOS specifications (SPEC.md, SPEC_MACOS.md)
plans/                Performance plans and benchmark reports
platforms/macos/      Swift IMK shell, Higen Datch trainer, build.sh, icon assets
assets/               README logos and vhs demo script/recording
```

</details>

## Documentation

| Document | Contents |
|---|---|
| [`docs/SPEC.md`](docs/SPEC.md) | Engine specification: data structures, key model, retrieval pipeline, sentence decoding, statistics, practice, and evaluation (Chinese) |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | macOS IMK layer: `Info.plist` constraints, key mapping, candidate window, preferences, and Higen Datch (Chinese) |
| [`AGENTS.md`](AGENTS.md) | Architecture rules, testing requirements, and commit conventions |
| [`plans/`](plans/) | Optimization plans and benchmark reports, including rejected experiments |

## Security

Because an input method processes every keystroke, Hime keeps its boundaries minimal:

- **No network access**: `hime-core`, `hime-ffi`, and `hime-cli` make no socket, HTTP, or DNS calls. Direct dependencies are limited to `serde`, `serde_json`, `toml`, `memmap2`, `miniz_oxide`, and `libc`. All decoding runs offline.
- **No background workers**: key processing is synchronous on the caller's thread with no background queues or async runtime.
- **Local storage only**: Hime writes only to `~/.config/hime/` and macOS `UserDefaults` for UI preferences. Corrupted statistics files are backed up and reset without interrupting input.
- **Explicit clipboard access**: the input engine never reads the clipboard. Higen Datch only accesses the pasteboard when importing text or copying results, and enabling *Block clipboard reads* disables both `⌘V` and menu import.
- **Local ad-hoc signing**: `build.sh` ad-hoc signs (`codesign --sign -`) local builds; this repository does not distribute notarized binaries.

To report a security issue privately, please use the **Report a vulnerability** form in the repository's Security tab.

## Contributing

Contributions are welcome. Please read [`AGENTS.md`](AGENTS.md) before opening a pull request. The key guidelines:

1. Keep all typing state and decoding logic in `hime-core`; the platform shell stays stateless.
2. Add or update tests for any `hime-core` change and make sure `cargo test --workspace` passes.
3. Make one logical change per commit using explicit `git add <paths>` and the format `feat[hime-core]: ...` / `fix[hime-ffi]: ...`.
4. Include benchmark numbers in `plans/reports/` for performance-related changes.
5. Open an issue first before changing the FFI surface, key model, or `Info.plist` input source keys.

Common local commands:

```bash
cargo build --release          # build engine, FFI library, and CLI
cargo test --workspace         # run unit, ABI, and corpus tests
platforms/macos/build.sh       # build platforms/macos/build/Hime.app
```

<details>
<summary>Regenerate the demo GIF</summary>

Requires [vhs](https://github.com/charmbracelet/vhs), `jq`, and a configured sentence model:

```bash
vhs assets/demo.tape   # writes assets/demo.gif
```

</details>

## License

Licensed under the [MIT License](LICENSE). Individual scheme tables retain the authorship noted in each scheme's `metadata.toml`.

<details>
<summary>FAQ</summary>

**Why is neural reranking not included?**
A `bert-base-chinese` listwise reranker was evaluated (+0.21 pp raw, +0.27 pp calibrated), which fell short of the gain threshold in `plans/`. The character 4-gram delta table met the target (+1.97 pp) and is supported as `sentence-delta4.h4d`. See `docs/SPEC.md` §8.6 and `plans/reports/`.

**Why does Quanpin score 58.67% while Liuli Sentence scores 99.00%?**
Quanpin averages 3.001 keys/char with heavy homophone ambiguity, whereas Liuli encodes glyph shape in 2.255 keys/char. Increasing beam width changes Quanpin top-1 by only ±0.5 pp, showing the bottleneck is the character-level language model rather than search width.

**Can I use Higen Datch with other input methods?**
Yes. Higen Datch runs as a standalone app and records input from whichever macOS input source is active, so you can also use it to practice or compare other IMEs.

**Why is there no Xcode project?**
Hime builds with `swiftc` and `platforms/macos/build.sh` so anyone with Xcode Command Line Tools can compile it reproducibly without opening Xcode.

**Are Linux or Windows supported?**
`hime-core` and `hime-cli` are portable Rust and run cross-platform, while the GUI IME shell currently targets macOS (InputMethodKit) only.

</details>
