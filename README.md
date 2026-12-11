<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime · 嗨输入法</h1>

<p align="center">
  A Chinese input method for macOS where the entire engine is Rust, and the Swift layer
  only forwards keystrokes and paints what Rust hands back.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-0E8078?style=flat-square" alt="MIT license">
  <img src="https://img.shields.io/badge/version-0.1.0-0E8078?style=flat-square" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/macOS-13%2B-12211F?style=flat-square&logo=apple&logoColor=white" alt="macOS 13 or newer">
  <img src="https://img.shields.io/badge/Rust-2021_edition-12211F?style=flat-square&logo=rust&logoColor=white" alt="Rust 2021 edition">
  <img src="https://img.shields.io/badge/tests-422_passing-0E8078?style=flat-square" alt="422 tests passing">
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_CN.md">简体中文</a>
</p>

> **15 keystrokes, 8 characters, one sentence.**
> Typing `wjxvgkownllcfzfuc` yields 我想去北京看电影 as the first candidate — and that
> first candidate is the right sentence for **99.00%** of the 49,984 sentences in the
> corpus this repository ships. No cloud, no telemetry, one synchronous Rust function call
> per keystroke.

<p align="center">
  <img src="assets/demo.gif" alt="One sentence typed in three input schemes, decoded by hime-cli" width="900">
</p>

<p align="center"><em>The same sentence typed three ways: 全拼 (29 keys), 小鹤双拼 (16 keys), 琉璃整句 (15 keys).<br>Recorded from <code>hime-cli</code> running the real engine with the sentence model installed — the code line and every candidate are pulled out of <code>EngineResponse</code> by <code>jq</code> — no hand-written output.</em></p>

<details>
<summary>The raw response behind the third scene (what the Swift shell receives)</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":1}
```

The shell does no comparison, segmentation, or paging of its own: `code_line` is split by
the decoder, `focus`/`page` are engine state, and the candidate window only renders fields.

</details>

---

**Contents:** [Who is this for](#who-is-this-for) · [Key features](#key-features) ·
[Try it in the terminal](#try-it-in-the-terminal) · [Install on macOS](#install-on-macos) ·
[Input schemes](#input-schemes) · [Usage](#usage) · [How it works](#how-it-works) ·
[Documentation](#documentation) · [Security](#security) · [Contributing](#contributing) ·
[License](#license)

## Who is this for

| If you are… | Start here |
|-------------|-----------|
| A macOS user who wants a local Chinese IME with real sentence input | [Install on macOS](#install-on-macos) |
| Someone judging decoding quality before switching | [Whole-sentence evaluation](#whole-sentence-evaluation) |
| A scheme author who wants to run 琉璃 / 小鹤 / 自然码 or your own table | [Input schemes](#input-schemes) |
| A developer poking at the engine | [Try it in the terminal](#try-it-in-the-terminal) and [Contributing](#contributing) |

## Key features

- **Whole-sentence decoding, offline.** A beam decoder runs over a word graph scored by a
  memory-mapped character 3-gram model (HFNGMF `.hng`, optional 4-gram delta table), so a
  long code returns a sentence instead of a word you have to assemble by hand.
- **Five schemes in the box**: 全拼, 小鹤双拼, 自然码双拼, 琉璃字词 (word table),
  琉璃整句 (sentence table). A scheme is a folder with a `metadata.toml` — drop one into
  `~/.config/hime/schemes/` and it appears in the panel.
- **反查 (reverse lookup)**: press `` ` ``, type full pinyin, and every candidate shows its
  complete code in the active shape scheme — the fastest way to learn a new table.
- **A punctuation engine, not a keymap.** 20 keys map to 全角, `'`/`"` alternate open and close
  for the whole session, and punctuation typed right after letters or digits stays half-width
  (`12:30`) until you press that key again and it is corrected to 全角 (`12：`) in place.
- **Fat core, thin shell.** Every piece of typing state — encoding buffer, page, focused
  candidate, quote parity, "released punctuation" — lives in `hime-core`. The Swift side
  holds none of it, so two hosts cannot drift apart.
- **It learns, locally.** A user n-gram model grows from what you commit, with a management
  window to inspect, edit, and delete entries.
- **Statistics worth looking at.** Speed, keystrokes/s, keys/char, first-choice rate, a
  53-week activity grid, and a per-scheme keyboard heatmap with hand and finger balance.
- **A trainer and a benchmark built in.** 嗨跟打器 (Higen Datch) is a separate 跟打 practice
  app with encoding hints and key-effort metrics; `hime-cli eval` scores any sentence scheme
  over the shipped 49,984-sentence corpus.

## Try it in the terminal

No IME installation needed. The tester drives the same engine session the macOS shell uses
and prints the same JSON payload.

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
cargo run -q --release -p hime-cli -- --pinyin
```

Two timings you will actually see: the first `cargo run --release` compiles 24 crates in
8 s (cold start, Apple M3 Max), and every start then spends about 4 s parsing the 11.4 MB
全拼 table, because the `.hidx` index the engine normally memory-maps is generated rather
than committed. `cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict`
pays that 4 s once; afterwards the table loads in 0 ms.

Each line you type is a sequence of keystrokes, and the tester answers with one
`EngineResponse` JSON line per key — the exact payload the macOS shell receives. Pull the
last line apart with `jq` and it becomes a candidate page:

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

A fresh checkout has no sentence model yet, so the answer stops at word level and the code
line comes back unsegmented:

```text
woxiangqubeijingkandianying
我想去
我想
我向
我像
```

Install a model ([The sentence model](#the-sentence-model)) and the same command answers in
whole sentences:

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

In the real candidate window those entries are numbered 1–5: digits select, `Space` commits
the focused candidate, `-`/`=` page, arrow keys move focus. In the tester you send them as
`:1`…`:9`, `:space`, `:bs`, `:esc`, `:enter`; `:punct`, `:afteralnum`, `:selquote` and
`:dpdisplay` toggle behaviours, `:help` lists commands, `:quit` exits. Shape-scheme modes
also take `` ` `` for 反查.

Whole-sentence modes need the n-gram model (see [The sentence model](#the-sentence-model)):

```bash
cargo run -q --release -p hime-cli -- --pinyin      # 全拼 (+ sentences when a model is found)
cargo run -q --release -p hime-cli -- --shuangpin   # 双拼 over the shared 全拼 table
cargo run -q --release -p hime-cli -- --sentence    # 形码整句 decoder
cargo run -q --release -p hime-cli --               # 形码 word table
```

## Install on macOS

Requirements: Xcode Command Line Tools (`swiftc`), a recent stable Rust toolchain, macOS 13
or newer. There is deliberately no `.xcodeproj` — the app is compiled with `swiftc` and
assembled by a script:

```bash
platforms/macos/build.sh --install
```

That builds `libhime_ffi.a`, compiles the Swift sources, compiles the 全拼 table into its
`.hidx` index, generates icons, ad-hoc signs `Hime.app`, copies it to
`~/Library/Input Methods/`, registers the input source, and restarts the menu agent. Then
open **System Settings → Keyboard → Input Sources → + → 嗨输入法** and type. The input
method menu carries **Hime 首选项…** (preferences) and **打开嗨跟打器** (trainer);
`open -a Hime` opens preferences directly.

Run `platforms/macos/build.sh` without `--install` to build only
`platforms/macos/build/Hime.app`.

### The sentence model

The trained 527 MB `.hng` model is not committed (it would bloat every clone).
`ngram::find_model_path()` takes the first location that holds a readable file:

1. the path chosen in the preferences model page (`hime_set_model_path`, replayed at
   start-up) — an authoritative override, and if it does not resolve, the search stops there;
2. `HIME_SENTENCE_MODEL`;
3. `~/.config/hime/sentence-ngram.hng`;
4. `data/sentence-ngram.hng` in this repository (the checkout it was built from, then the
   working directory).

Word lookup, 反查, punctuation, statistics and the trainer all work without it. Only whole
sentence candidates are missing — the preferences model page shows `onAir`/`offLine` so you
can tell which state you are in.

## Input schemes

| Folder | Name | `type` | Rows | Author |
|--------|------|--------|------|--------|
| `pinyin` | 全拼 | 0 (Quanpin) | 992,524 entries in `py.hdict` (11.4 MB, deflate) | — |
| `flypy` | 小鹤双拼 | 1 (Shuangpin) | spelling map only | 鹤大 |
| `zrmpy` | 自然码双拼 | 1 (Shuangpin) | spelling map only | 周志农 |
| `liuli_v1` | 琉璃字词 | 2 (Xingma) | 372,473 | 荒 |
| `liuli_v1_sentence` | 琉璃整句 | 3 (Xingma + sentence) | 131,539 | 荒 |

A scheme folder holds `metadata.toml` plus its table (`*.txt`) or, for 双拼, a
`shuangpin.toml` spelling map; 双拼 reads the shared 全拼 table, which is why it ships none.
`metadata.toml` carries the defaults a scheme applies when it is selected (`max_code`,
`auto_commit`, `auto_commit_length`, `commit_next_code`, `ascii_punct`, `user_ngram`), and
reading is forward-compatible: unknown keys are ignored, missing keys take built-in
defaults, out-of-range values are clamped. Six settings belong to the user rather than the
scheme and carry across a switch — page size, candidate layout, showing the code in the
window, half-width punctuation after letters or digits, `;`/`'` two-and-three-way select,
and the 双拼 pinyin display toggle.

User data lives beside the app's copy of the tables, in the same layout, so a folder you
add overrides a bundled one of the same name:

| Path | Contents |
|------|----------|
| `~/.config/hime/schemes/<folder>` | your schemes |
| `~/.config/hime/sentence-ngram.hng` | sentence model |
| `~/.config/hime/userNgram/user.hng` | learned user model |
| `~/.config/hime/statistics/typing.json` | typing statistics |

`HIME_CONFIG_HOME` overrides that location (`XDG_CONFIG_HOME` and `HOME` are also honoured).

## Usage

### 反查 — ask how a word is coded

In the shape-scheme modes, `` ` `` opens reverse lookup; type full pinyin and each candidate
carries its code in the current scheme. The codes ride in the `comment` field, so the `jq`
pipeline above prints them side by side:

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

The right-hand column is exactly what you would type in 琉璃 to get that word. This path needs
no sentence model — it is plain table lookup plus the syllable map — and the candidate window
draws the same pairs, aligned.

### Punctuation that matches what you meant

With 中文标点 on, `,` `.` `?` `:` and 16 more keys emit 全角, and `'`/`"` alternate
open-quote/close-quote for the whole session. Turning on *English punctuation after letters
or digits* keeps `12:30` half-width, and pressing the same key again fixes it into `12：`
in place — the engine returns `replace_text` so the shell replaces exactly that character
and never touches text further back.

### 双拼 display

`shuangpin_preedit_pinyin` switches the editing area between the keys you pressed and the full
pinyin they convert to. Lookup and commit always follow the keys, whichever way the display is
set:

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

Drop the `:dpdisplay` line and the same input prints `woxlqvbwjkkjdmyk`. Either way the code
line is the converted reading; whether the candidates above it are words or whole sentences
still depends on the model.

### Whole-sentence evaluation

```bash
cargo run -q --release -p hime-cli -- eval --scheme liuli_v1_sentence --scheme pinyin
```

Measured on this repository at commit `2d03dd2`, Apple M3 Max, 49,984 sentences, model
`~/.config/hime/sentence-ngram.hng`:

```text
liuli_v1_sentence    XingmaSentence top1  99.00%  top5  99.99%  top10 100.00%  CER  0.10%  keys/char 2.255  equiv/key 1.322  unencodable 0  (5.6s)
pinyin               Quanpin    top1  58.67%  top5  77.18%  top10  79.10%  CER  5.04%  keys/char 3.001  equiv/key 1.290  unencodable 0  (14.1s)
```

The denominator is always the whole corpus, the learned user model is never loaded (so a
file scores identically on two machines), and `--export-misses DIR` writes each scheme's
failed sentences as TSV with the code, what was offered, and the gold candidate's real rank.
`data/corpus/sentences.jsonl` carries a human reading per character, because guessing the
reading would test the encoder rather than the decoder.

### Offline builds

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`build-index` compiles the 全拼 table into the `.hidx` the engine mmaps instead of parsing
992,524 rows inside a keystroke — `build.sh` runs it while assembling the bundle.
`build-words` extends a sentence table with two-character word edges (needs corpus counts;
see `plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md` §5.8, where the same table
measures 99.27% top-1). Generated `.hidx` and `.words` files are gitignored on purpose.

## How it works

```mermaid
flowchart LR
    K[keyDown] --> S["IMK shell<br/>HimeInputController"]
    S -->|"key code"| F["hime-ffi<br/>C ABI, JSON across the boundary"]
    F --> P["Processor::decide<br/>key + state → Action"]
    P --> SE["Session<br/>the only owner of typing state"]
    SE --> PL["Pipeline: Translators → Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>SentenceLexicon"]
    PL --> N["n-gram + delta4 + user model"]
    L --> SE
    N --> SE
    SE -->|EngineResponse JSON| F
    F --> W["Candidates window<br/>renders fields, holds no state"]
```

| Crate | Role | Size |
|-------|------|------|
| `crates/hime-core` | state machine, lexicons, sentence decoder, punctuation, statistics, practice, evaluation | ~31,000 lines of Rust |
| `crates/hime-ffi` | 27 C-ABI functions; structures cross as JSON strings, caller frees with `hime_free_string` | `crates/hime-ffi/hime.h` |
| `crates/hime-cli` | interactive keystroke tester, `build-index`, `build-words`, `eval` | terminal tool |
| `platforms/macos` | IMK server, self-drawn candidate panel, preferences window, user-model editor, 嗨跟打器 | ~9,000 lines of Swift |

Layout:

```text
crates/          Rust workspace: hime-core, hime-ffi, hime-cli
data/schemes/    one folder per input scheme (table + metadata.toml)
data/corpus/     49,984 evaluation sentences, 12,004 practice streams
data/equivalence.txt  key-pair effort table used by trainer and eval
docs/            SPEC.md (engine), SPEC_MACOS.md (shell), assets
plans/           performance plans and measured reports, including rejected routes
platforms/macos/ Swift shell, build.sh, icon sources
assets/          README logo pair and the vhs demo script + recording
```

The engine keeps no threads of its own and no async runtime: keystrokes are synchronous pure
functions over explicit state, and translators and filters are `Send + Sync` because FFI may
deliver a key from any thread.

## Documentation

| Document | What it fixes |
|----------|---------------|
| [`docs/SPEC.md`](docs/SPEC.md) | Engine contract: data structures, key model, retrieval pipeline, sentence decoding, statistics, practice, evaluation (Chinese) |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | IMK host layer: `Info.plist` requirements, key translation, candidate panel, preferences, trainer (Chinese) |
| [`AGENTS.md`](AGENTS.md) | Rules for contributors and automation: architecture red lines, test duty, commit format |
| [`plans/`](plans/) | Performance plans and the measurements behind them, including what was tried and rejected |

## Security

An input method sees every keystroke, so the boundary is worth stating precisely:

- **No network.** `hime-core`, `hime-ffi` and `hime-cli` contain no socket, HTTP client, or
  DNS call; the dependency tree is `serde`, `serde_json`, `toml`, `memmap2`, `miniz_oxide`,
  `libc` and their transitive deps. Nothing is uploaded, and sentence decoding works with the
  machine offline.
- **No async runtime, no background workers.** One key in, one response out, in the caller's
  thread; keystrokes are not queued anywhere.
- **Writes stay in the user's Hime folder**: `~/.config/hime/` (schemes, models, learned
  user model, statistics), plus macOS `UserDefaults` for preferences. A corrupt statistics
  file is renamed aside and input continues.
- **Clipboard is opt-out proof, not implicit.** The trainer reads the pasteboard only for
  载文 (import) and writes only for 分享 (share results); the *禁止读取剪贴板* switch blocks
  both ⌘V and the menu path, and the engine never touches the pasteboard.
- **Local signing only.** `build.sh` ad-hoc signs (`codesign --sign -`) the bundle it
  installs; nothing is notarized, and the app is not distributed by this repository.

To report a vulnerability, use the **Report a vulnerability** form under the repository's
Security tab so the disclosure stays private.

## Contributing

Start with [`AGENTS.md`](AGENTS.md); it is short and binding. The parts that matter most:

1. Engine logic goes in `hime-core`, never in a platform layer. The shell stays stateless.
2. Any change to `hime-core` comes with test updates, and `cargo test --workspace` must be
   green (422 tests today).
3. One logical change per commit, staging explicit paths, with the message format
   `feat[hime-core]: …` / `fix[hime-ffi]: …`.
4. Performance claims need a measurement in `plans/reports/` — the repository keeps negative
   results, too, so a route that failed stays visibly failed.
5. Open an issue before a change that alters the FFI surface, the key model, or `Info.plist`
   declarations; those have system-level side effects documented in `docs/SPEC_MACOS.md`.

Build and check locally:

```bash
cargo build --release          # engine + FFI + CLI
cargo test --workspace         # unit, ABI, and corpus tests
platforms/macos/build.sh       # assembles Hime.app into platforms/macos/build/
```

### Regenerate the demo recording

Needs [vhs](https://github.com/charmbracelet/vhs), `jq`, and a reachable sentence model:

```bash
vhs assets/demo.tape   # writes assets/demo.gif
```

## License

MIT — see [LICENSE](LICENSE). Scheme tables carry their own authorship in each
`metadata.toml`.

<details>
<summary>FAQ</summary>

**Why is the 4-gram/neural rerank not shipped?**

A `bert-base-chinese` listwise reranker was trained and measured: honest reranking gained
+0.21 pp and calibration +0.27 pp, below the bar set in `plans/`, so it stayed out of `main`.
The character 4-gram delta table did clear its bar (+1.97 pp) and is supported as
`sentence-delta4.h4d`. Details: `docs/SPEC.md` §8.6 and `plans/reports/`.

**Why does 全拼 score 58.67% while 琉璃整句 scores 99.00%?**

Different amounts of information per keystroke. 全拼 costs 3.001 keys/char of ambiguous
homophone spelling; a shape code carries glyph information and costs 2.255. Widening the beam
moves 全拼's top-1 by ±0.5 pp, which is why the ceiling is the character-level model rather
than the search. Same corpus, same measurement code — `hime-cli eval` prints both.

**Does the trainer require Hime?**

No. 嗨跟打器 types with whatever input source is selected, which also makes it usable for
comparing other methods.

**Why is there no Xcode project?**

Per the project rules, the app is compiled with `swiftc` and packaged by
`platforms/macos/build.sh`, which keeps the build reproducible from a plain Command Line
Tools install.

**Is there a Linux or Windows front end?**

`hime-core` is portable Rust and `hime-cli` already runs headless; only the macOS IMK shell
exists today.

</details>
