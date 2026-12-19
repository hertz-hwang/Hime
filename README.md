<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime</h1>

<p align="center">
  An offline Chinese input method for macOS &amp; Android powered by a synchronous Rust core and stateless platform shells.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-0E8078?style=flat-square" alt="MIT License">
  <a href="https://github.com/hertz-hwang/Hime/releases/tag/v0.2.1"><img src="https://img.shields.io/badge/release-v0.2.1-0E8078?style=flat-square" alt="Release v0.2.1"></a>
  <img src="https://img.shields.io/badge/macOS-13%2B-12211F?style=flat-square&logo=apple&logoColor=white" alt="macOS 13+">
  <img src="https://img.shields.io/badge/Android-8.0%2B-12211F?style=flat-square&logo=android&logoColor=white" alt="Android 8.0+">
  <img src="https://img.shields.io/badge/Rust-2021-12211F?style=flat-square&logo=rust&logoColor=white" alt="Rust 2021">
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_CN.md">简体中文</a>
</p>

> Type `wjxvgkownllcfzfuc` in Liuli Sentence mode and Hime puts `我想去北京看电影` in the first slot — **99.00% top-1 accuracy** across the 49,984-sentence corpus in this repo, completely offline in synchronous Rust. Prefer phonetic typing? Xiaohe and Ziranma Shuangpin ship with a Moran-style hybrid engine, inline auxiliary codes, quick codes, and built-in tools out of the box.

<p align="center">
  <img src="assets/demo.gif" alt="Typing one sentence in Quanpin, Xiaohe Shuangpin, and Liuli Sentence via hime-cli" width="880">
</p>

<p align="center">
  <em>One sentence typed in Quanpin (29 keys), Xiaohe Shuangpin (16 keys), and Liuli Sentence (15 keys). Recorded directly from <code>hime-cli</code> with the sentence model loaded.</em>
</p>

<details>
<summary>Raw JSON response from the third example</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":4}
```

Every keystroke returns an `EngineResponse` over the C ABI. The macOS shell renders these fields directly without holding any local typing state.

</details>

---

**Contents:** [Who Is This For](#who-is-this-for) · [Key Features](#key-features) · [Quick Start](#quick-start) · [Usage](#usage) · [Input Schemes](#input-schemes) · [Architecture](#architecture) · [Documentation](#documentation) · [Security](#security) · [Contributing](#contributing) · [License](#license)

## Who Is This For

| If you want to... | Start here |
|---|---|
| Download & install the `v0.2.1` release on macOS or Android | [Quick Start](#quick-start) |
| Type with Moran-style Shuangpin, Quanpin, or shape tables (or load your own) | [Usage](#usage) / [Input Schemes](#input-schemes) |
| Inspect sentence accuracy, reverse lookup, and CLI workflows | [Usage](#usage) |
| Explore the Rust core, C ABI / JNI, or contribute | [Architecture](#architecture) / [Contributing](#contributing) |

## Key Features

- **Offline whole-sentence decoding**: beam search over a word graph scored by a memory-mapped character 3-gram model (`.hng`), optional 4-gram delta table (`.h4d`), session cache LM, and local user model.
- **Moran-style Shuangpin engine**: Xiaohe and Ziranma ship with Hybrid, Aux-Filter, and Pure modes, inline ZRM auxiliary codes, fixed quick codes, flykeys, 8 fuzzy-pinyin pairs, persistent pins, and built-in calendar, number, Unicode, symbol, and English tools.
- **Five built-in schemes, drop-in overrides**: includes Quanpin, Xiaohe Shuangpin, Ziranma Shuangpin, Liuli Word, and Liuli Sentence; place any scheme folder with `metadata.toml` in `~/.config/hime/schemes/` to add or override schemes.
- **Multi-mode reverse lookup**: press `` ` `` in shape schemes for pinyin lookup annotated with full shape codes, or use `` ` `` / `olf` (two-part ZRLF), `obh` (five-stroke), and wildcard queries in Shuangpin.
- **Smart punctuation and auto-spacing**: maps 20 full-width keys, stages half-width punctuation after letters or digits as inline Marked Text (press twice to flip to full-width, working in terminals and WeChat), and inserts half-width spaces at CJK/ASCII boundaries (`auto_space`).
- **Local user learning**: updates a local user n-gram model from committed text (preserving Simplified frequencies even under Traditional output), paired with a dedicated manager window to search, edit, or delete entries.
- **Typing analytics and built-in trainer**: tracks speed, keystrokes/s, code length, first-choice rate, a 53-week activity grid, and per-scheme keyboard heatmaps; bundles Higen Datch (standalone typing trainer) alongside `hime-cli eval`.
- **Fat core, stateless multi-platform shells**: synchronous Rust (`hime-core`) owns all state and decoding (including preedit delete-undo via `KEY_UNDO_DELETE`) behind a minimal JSON C ABI / UTF-16 JNI boundary, powering both macOS (Swift / 120Hz morphing candidate window) and Android (Kotlin / instant key-down haptics, zero-IPC Canvas overlay, unified 56dp strip height, Spacebar cursor glide, Backspace delete/undo/clear gestures, and customizable 28-key Up/Down flick symbols).

## Quick Start

### Download prebuilt releases (`v0.2.1`)

Prebuilt packages are published on [GitHub Releases (`v0.2.1`)](https://github.com/hertz-hwang/Hime/releases/tag/v0.2.1) with `SHA256SUMS.txt`:

| Platform | Artifact | Requirements |
|---|---|---|
| **macOS** (Apple Silicon & Intel Universal) | [`Hime-v0.2.1-macos-universal.zip`](https://github.com/hertz-hwang/Hime/releases/download/v0.2.1/Hime-v0.2.1-macos-universal.zip) | macOS 13.0+ (includes `Hime.app` & `Higen Datch`) |
| **Android** (`arm64-v8a` & `x86_64`) | [`Hime-v0.2.1-android.apk`](https://github.com/hertz-hwang/Hime/releases/download/v0.2.1/Hime-v0.2.1-android.apk) | Android 8.0+ (API 26+, R8-optimized release APK) |

- **macOS quick install**: unzip `Hime-v0.2.1-macos-universal.zip`, move `Hime.app` into `~/Library/Input Methods/`, clear quarantine if downloaded via browser (`xattr -dr com.apple.quarantine ~/Library/Input\ Methods/Hime.app`), then enable **Hime** in **System Settings → Keyboard → Input Sources → +** (re-login once if macOS caches the menu).
- **Android quick install**: install `Hime-v0.2.1-android.apk` directly on your device (or via `adb install -r Hime-v0.2.1-android.apk`), open **Hime**, and follow the two-step setup on the home tab.

### Build release packages from source

Use the root [`build.sh`](build.sh) script to build optimized multi-platform release packages (`dist/v0.2.1/` + `SHA256SUMS.txt`) in one command:

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
./build.sh              # Build both macOS Universal (.pkg) and Android Release (.apk)
./build.sh --macos      # Build macOS release installer (.pkg) only
./build.sh --android    # Build Android R8-minified release APK only
```

The macOS release installer (`Hime-<version>-macos-<arch>.pkg`) installs `Hime.app` (and `Higen Datch`) into `/Library/Input Methods/`, removes any legacy `~/Library/Input Methods/Hime.app` copy to avoid duplicate input sources, and automatically registers and enables the input source for the active user (preserves `~/.config/hime/` untouched; for unsigned downloads, approve via **System Settings → Privacy & Security → Open Anyway** or run `sudo installer -pkg Hime-<version>-macos-universal.pkg -target /`).

### Build & install on macOS

Requires macOS 13+, Xcode Command Line Tools (`swiftc`), and a recent stable Rust toolchain. No Xcode project is used; `platforms/macos/build.sh` compiles and packages everything from the command line:

```bash
platforms/macos/build.sh --install             # Build for host arch and install to ~/Library/Input Methods/
platforms/macos/build.sh --universal           # Build Apple Silicon + Intel universal Hime.app
```

The script builds `libhime_ffi.a` and the Swift binaries (`Hime` and `Higen Datch`), compiles the pinyin `.hidx` index, bundles `data/schemes/` and `data/shuangpin/`, ad-hoc signs `Hime.app`, installs it to `~/Library/Input Methods/`, registers the input source, and restarts the menu agent.

Enable **Hime** in **System Settings → Keyboard → Input Sources → +**. Open Preferences from the input menu or via `open -a Hime`, and press `⌘R` (or click the sidebar reload footer) to reload edited schemes or models without restarting. On first launch, if no sentence models exist in `~/.config/hime/`, Hime automatically prompts you to download all models online from ModelScope or import local `.hng` / `.h4d` files offline.

<details>
<summary>Build without installing</summary>

```bash
platforms/macos/build.sh
```

Produces `platforms/macos/build/Hime.app` without modifying `~/Library/Input Methods/`.

</details>

### Build & install on Android

Requires Android 8.0+ (API 26+), JDK 17, Android SDK (API 35) / NDK (27+), and Rust Android targets (`rustup target add aarch64-linux-android x86_64-linux-android`):

```bash
platforms/android/build.sh --release --debug-sign --install  # Build R8 release APK & install via adb
platforms/android/build.sh                                   # Build debug APK and run JVM unit tests
```

Open **Hime** and follow the two-step setup on the home tab to enable and select the keyboard. On first launch, if no sentence models are present in the app data directory, Hime prompts you to download all models online from ModelScope or import local `.hng` / `.h4d` files offline (and you can manage them anytime from **Home** or **Advanced**).

The Android keyboard includes a strictly unified 56dp candidate/toolbar strip across idle and composing states, instant key-down haptics (`KEYBOARD_PRESS`) with a zero-IPC Canvas overlay, Spacebar left/right cursor positioning, Backspace left/right/up gestures (grapheme delete / undo / delete-to-line-start when idle; code delete / Rust `KEY_UNDO_DELETE` undo / clear preedit when composing), customizable 28-key Up/Down flick symbols (with `;` quick-symbol and `//` panacea defaults plus clickable strip shortcuts), and full physical Bluetooth keyboard support. See [`docs/SPEC_ANDROID.md`](docs/SPEC_ANDROID.md).

### Try in the terminal

Test the exact same engine without installing the macOS IME:

```bash
cargo run -q --release -p hime-cli -- --shuangpin   # Xiaohe Shuangpin (Moran hybrid)
cargo run -q --release -p hime-cli -- --pinyin      # Quanpin
```

Type letters and press Enter to see the JSON response per keystroke. On a fresh checkout, the first run parses the 11.4 MB Quanpin table (~4 s); running `build-index` once builds the `.hidx` file so subsequent starts load in ~0 ms via `mmap`:

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
```

### Sentence models (ModelScope)

The whole-sentence language models are hosted on **ModelScope**: [`hertzovo/hime-sentence-ngram`](https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram) (not checked into Git due to size):

| File | Size | Role |
|---|---|---|
| `sentence-ngram.hng` | ~527 MB (552,667,712 B) | Core character 3-gram language model (`HFNGMF v1`) for Quanpin, Shuangpin, and Liuli Sentence |
| `sentence-delta4.h4d` | ~113 MB (118,168,216 B) | Character 4-gram delta rerank table (`HMD4G02`) improving homophone disambiguation |

Without models installed, word lookup, Shuangpin quick codes, reverse lookup, tools, punctuation, statistics, and the trainer still work normally (`offLine` in Preferences → Model). Once installed, Quanpin, Shuangpin, and Liuli Sentence switch to `onAir` automatically.

**First-use setup (macOS & Android):**

When Hime starts for the first time and detects missing model files in the user data directory (`~/.config/hime/` on macOS, `<filesDir>/hime/` on Android), it opens a setup prompt with two options (also accessible anytime under **Preferences → Model** on macOS or **Home / Advanced** on Android):

1. **Online download all models**: downloads missing files directly from ModelScope into the user data directory with live progress, speed, cancel support, SHA-256 + binary header verification, and automatic hot-reload (no restart needed).
2. **Offline import**: import previously downloaded `.hng` / `.h4d` files (single/multiple files or a whole folder on macOS; multi-file system picker on Android) — Hime validates headers and copies them atomically into the user data directory.

**Terminal / CLI setup:**

```bash
# Check local model status and target user data directory
cargo run -q --release -p hime-cli -- models

# Download both models directly from ModelScope into ~/.config/hime/
mkdir -p ~/.config/hime
curl -fL "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-ngram.hng" \
  -o ~/.config/hime/sentence-ngram.hng
curl -fL "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-delta4.h4d" \
  -o ~/.config/hime/sentence-delta4.h4d

# Or validate and import locally downloaded .hng / .h4d files (or a folder)
cargo run -q --release -p hime-cli -- import-model ~/Downloads/sentence-ngram.hng ~/Downloads/sentence-delta4.h4d
```

Hime checks these locations in order and uses the first readable file:

1. Explicit path set in Preferences → Model (`hime_set_model_path`; if explicitly set and missing, Hime reports the error instead of falling back)
2. `HIME_SENTENCE_MODEL` (and `HIME_DELTA4`) environment variables
3. User data directory: `~/.config/hime/sentence-ngram.hng` (and `sentence-delta4.h4d` beside it)
4. `data/sentence-ngram.hng` (and `data/sentence-delta4.h4d`) in the repository checkout or current working directory

## Usage

### Whole-sentence and word lookup (`hime-cli`)

`hime-cli` reads simulated keystrokes from stdin and prints one `EngineResponse` JSON line per key. Extract the segmented code line and candidates with `jq`:

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

With the `.hng` model installed, the full sentence decodes in one pass:

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

Without a sentence model, lookup falls back to words (`我想去`, `我想`, `我向`, `我像`). Switch schemes with CLI flags:

```bash
cargo run -q --release -p hime-cli -- --pinyin                         # Quanpin
cargo run -q --release -p hime-cli -- --shuangpin                      # Xiaohe Shuangpin (default)
cargo run -q --release -p hime-cli -- --shuangpin data/schemes/zrmpy   # Ziranma Shuangpin
cargo run -q --release -p hime-cli -- --sentence                       # Liuli Sentence
cargo run -q --release -p hime-cli --                                  # Liuli Word
```

In interactive sessions, use `:1`..`:9`, `:space`, `:bs`, `:esc`, `:enter`, `:tab`, `:stab`, `:ctrl <k>`, `:ctrlshift <k>`, and `:shift <k>` for keys and modifiers; `:spmode <hybrid|aux_filter|pure>`, `:punct`, `:afteralnum`, `:selquote`, `:dpdisplay`, and `:autospace` toggle options; `:help` lists all commands and `:quit` exits.

### Moran-style Shuangpin

Both `flypy` (Xiaohe) and `zrmpy` (Ziranma) run in **Hybrid (`hybrid`)** mode by default, combining whole-sentence decoding with optional inline ZRM auxiliary codes, fixed quick codes (`⚡️`), dynamic/inflexible 4-key phrases, and live hints.

Append one auxiliary key right onto a homophone word to disambiguate without hunting through pages:

```bash
for code in yzli yzlig yzliw; do
  printf '%s\n' "$code" | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
    | tail -1 | sed 's/.* => //' | jq -r '"\(.code_line) -> \(.candidates[0].text)"'
done
```

```text
yz li -> 有利
yz lig -> 有力
yz liw -> 有理
```

Toggle chaifen decomposition hints on the fly with `Ctrl+I` (`:ctrl i` in CLI):

```bash
printf 'li\n:ctrl i\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.candidates[:4][] | "\(.text)\t\(.comment)"'
```

```text
里	⚡️ 〔〔丨一 aa｜田土 tt〕〕
粒	⚡️ 〔〔米立 ml〕〕
李	〔〔木子 mz〕〕
利	〔〔禾刂 hd｜刂禾 dh〕〕
```

Built-in reverse lookup, number/currency formatting, Unicode, symbols, and `//` custom-word creation work in any Shuangpin mode:

```bash
for code in '`mumu' 'S123.45' 'U9b54' '/orz' 'sf//uurufa'; do
  printf '%s\n' "$code" | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
    | tail -1 | sed 's/.* => //' | jq -r '"\(.code_line) -> \(.candidates[0].text)\t\(.candidates[0].comment)"'
done
```

```text
`mumu -> 林	lb[mm]
S123.45 -> 一百二十三点四五	〔常规〕
U9b54 -> 魔	U+9b54
/orz -> _(:з」∠)_	/orz
〔加词 | sf〕 uu ru fa -> 输入法	
```

Toggle `:dpdisplay` (or **Shuangpin → Show full pinyin** in Preferences) to display decoded full pinyin instead of raw double-pinyin keys:

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

<details>
<summary>Shuangpin modes, composition shortcuts, and built-in triggers</summary>

**Modes (`Config.shuangpin_mode`):**
- `hybrid` (default): mixed-stream lattice supporting `YY`, `YYX`, `YYXX`, high-priority single-char `YYXXo` / `YYXX/` / `YYX/`, `ppXX` radicals, fixed quick codes (`⚡️`), single-char & word-level IJRQ, and 5/7-key word aux filtering.
- `aux_filter`: pure Shuangpin decoding with trailing 1–2 keys acting as dynamic first/last-char aux filters (`▾` priority sink) and automatic tail-aux stripping on confirmation.
- `pure`: pure Shuangpin sentence decoding without aux codes or fixed quick codes, keeping all shortcuts and tools.

**Composition shortcuts** (active while composing; passed through untouched to the host app when idle):

| Shortcut | Action |
|---|---|
| `Tab` / `Shift+Tab` | Jump the insertion cursor (`\|`) across syllable boundaries to insert aux codes mid-sentence |
| `Ctrl+L` | Rotate forced `'` segmentation (`4↔2'2`, `2'3↔3'2`, `2'2'2↔3'3`, etc.), or steal aux from the previous confirmed segment |
| `Ctrl+O` | Steal or return trailing aux code from the previous confirmed segment |
| `Ctrl+T` / `Ctrl+-` / `Ctrl+=` | Pin or unpin (`📌`) the focused candidate (up to 8 per code) and reorder pins in `~/.config/hime/shuangpin/pins.json` |
| `Ctrl+I` / `Ctrl+.` / `Ctrl+U` | Toggle chaifen hints, pinyin tone marks, or Unicode code point annotations |
| `Ctrl+S` / `Ctrl+Q` / `Ctrl+X` / `Ctrl+Shift+G` | Toggle Traditional output (still learning Simplified), Emoji suggestions, inflexible 4-key mode, or extended charset |
| `Ctrl+K` | Delete the focused custom English word from `~/.config/hime/shuangpin/english_user.json` |
| `;` (composing) | Smart 2nd candidate selection (automatically skips page-1 Emoji) |

**Built-in triggers:**
- **Reverse lookup**: `` ` `` / `olf` (two-part ZRLF), `obh` (five-stroke), wildcard (`` hk`z ``, `` ``nz ``) — annotated with the active scheme's `sp[aux]`.
- **Date & calendar**: `orq` / `odate`, `osj` / `otime`, `oxq` / `oweek`, `oww`, `onl` (lunar 1899–2100), `ojq` (24 solar terms), `ors`, `oepoch`, `NYYYY[MM[DD]]`.
- **Utilities**: `S<num>` (Chinese & financial currency numbers), `U<hex>` (Unicode), `/<code|orz>` (248 symbols & kaomoji), `codeA//codeB` (panacea custom word), English mixed input with Capitalizer, `/` space, and `/add`, optional idle `;a`–`;z` / `;d` quick symbols, and optional `Shift+B/L/Y/V/Q` shorthands.

</details>

### Shape reverse lookup

In shape-based modes (`liuli_v1`, `liuli_v1_sentence`), prefix full pinyin with `` ` `` to inspect each candidate's code in the active scheme (`comment` field):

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

This queries the local tables directly and does not require the sentence model.

### Smart punctuation and auto-spacing

- **Inline Marked Text punctuation correction**: with Chinese punctuation and *English punctuation after letters or digits* enabled, typing `12:` stages `:` in inline Marked Text (`preedit: ":"`) so `12:30` stays half-width. Pressing `:` a second time replaces the staged mark directly with `：` (`commit_text: "："`) without relying on `TSMDocumentAccess`, so it works reliably in terminals and WeChat.
- **Automatic CJK/ASCII spacing (`auto_space`)**: enabled by default across schemes, Hime tracks the character immediately before the caret via `hime_set_context_char` and inserts half-width spaces between CJK characters and ASCII letters or digits (e.g., typing `12` followed by `dm` + Space commits `" 点"` → `12 点`).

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

Evaluation ignores the learned user model for reproducible cross-machine comparisons. Pass `--export-misses DIR` to write missed sentences as UTF-8 BOM TSV files with the code, top candidate, and actual rank of the expected sentence.

<details>
<summary>Offline index and word-edge builds</summary>

```bash
# Pre-compile the Quanpin table into a memory-mappable .hidx index
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict

# Augment a shape sentence table with two-character word edges (requires external corpus counts)
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`platforms/macos/build.sh` runs `build-index` automatically during packaging. See [`plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md`](plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md) (§5.8) for `build-words` details (which raised Liuli Sentence top-1 from 99.00% to 99.27%). Generated `.hidx` and `.words` artifacts are gitignored.

</details>

## Input Schemes

| Folder | Name | Type | Assets | Author |
|---|---|---|---|---|
| `pinyin` | Quanpin | `0` (Quanpin) | 992,524 entries in `py.hdict` (11.4 MB, deflate) | — |
| `flypy` | Xiaohe Shuangpin | `1` (Shuangpin) | `shuangpin.toml` + `fixed.hdict`, shares Quanpin & `data/shuangpin/` (10 tables, 2.0 MB) | 鹤大 |
| `zrmpy` | Ziranma Shuangpin | `1` (Shuangpin) | `shuangpin.toml` (with flykeys) + `fixed.hdict`, shares Quanpin & `data/shuangpin/` | 周志农 |
| `liuli_v1` | Liuli Word | `2` (Shape) | 372,473 rows | 荒 |
| `liuli_v1_sentence` | Liuli Sentence | `3` (Shape + sentence) | 131,539 rows | 荒 |

Each scheme lives in a folder with `metadata.toml` plus its table (`*.txt` / `*.hdict`) or `shuangpin.toml`. `metadata.toml` defines per-scheme defaults (`max_code`, `auto_commit`, `auto_commit_length`, `commit_next_code`, `ascii_punct`, `user_ngram`). Personal preferences — including page size, candidate orientation, inline vs. window preedit, smart punctuation, `;`/`'` selection, `auto_space`, and all `shuangpin_*` settings — persist across scheme switches.

User files live under `~/.config/hime/` (overridable via `HIME_CONFIG_HOME` or `XDG_CONFIG_HOME`). User schemes and Shuangpin tables with matching filenames override the bundled copies:

| Path | Purpose |
|---|---|
| `~/.config/hime/schemes/<name>` | Custom or overridden input schemes |
| `~/.config/hime/shuangpin/` | Shuangpin table overrides (`.txt`/`.hdict`), `pins.json`, and `english_user.json` |
| `~/.config/hime/sentence-ngram.hng` | Whole-sentence 3-gram model (plus `sentence-delta4.h4d` 4-gram delta rerank table, downloadable from ModelScope) |
| `~/.config/hime/userNgram/user.hng` | Learned user n-gram model |
| `~/.config/hime/statistics/typing.json` | Typing statistics and keyboard heatmaps |
| `~/.config/hime/statistics/practice.json` | Higen Datch practice records and progress |
| `~/.config/hime/articles/` | Imported books for Higen Datch |

## Architecture

```mermaid
flowchart LR
    K[keyDown] --> S["macOS IMK Shell<br/>HimeInputController"]
    S -->|"key + modifiers"| F["hime-ffi<br/>31 C ABI fns (JSON)"]
    F --> P["Processor / ShuangpinComposer<br/>key + state -> Action"]
    P --> SE["Session<br/>Single owner of typing state"]
    SE --> PL["Pipeline<br/>Translators -> Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>ShuangpinAssets / SentenceLexicon"]
    PL --> N["3-gram + delta4 + User Model"]
    L --> SE
    N --> SE
    SE -->|"EngineResponse JSON"| F
    F --> W["120Hz Candidate Window<br/>Stateless renderer"]
```

| Component | Responsibility |
|---|---|
| `crates/hime-core` | State machine, Moran Shuangpin composer & tools, lexicons, whole-sentence decoder, model catalog & validation, punctuation, `auto_space`, statistics, typing practice, and evaluation |
| `crates/hime-ffi` | 31 C ABI functions in [`crates/hime-ffi/hime.h`](crates/hime-ffi/hime.h) plus Android UTF-16 JNI bridge; structured data crosses as JSON strings freed via `hime_free_string` |
| `crates/hime-cli` | Interactive keystroke/modifier tester, `models`, `import-model`, `build-index`, `build-words`, and `eval` |
| `platforms/macos` | IMK server, 120Hz morphing candidate window, grouped preferences UI (with first-use ModelScope model download & offline import, Shuangpin tab, and `⌘R` reload footer), user-model editor, and Higen Datch trainer |
| `platforms/android` | Kotlin `InputMethodService`, zero-IPC Canvas overlay & low-latency touch keyboard (unified 56dp strip, Spacebar cursor glide, Backspace gestures, customizable Up/Down flick symbols), hardware keyboard mapper, and Jetpack Compose settings app with first-use ModelScope model download, SAF offline import, user-ngram editor, and stats |

The engine evaluates every keystroke synchronously on the caller's thread with no async runtime. Translators and filters are `Send + Sync` so the FFI layer can safely accept calls from any thread.

<details>
<summary>Repository layout</summary>

```text
build.sh              One-command multi-platform release packager (macOS Universal .pkg + Android .apk + SHA256SUMS)
crates/               Rust workspace (hime-core, hime-ffi, hime-cli)
data/schemes/         Bundled input schemes (table / shuangpin.toml + fixed.hdict + metadata.toml)
data/shuangpin/       Shared Moran Shuangpin HDCT tables (aux, ZRLF, stroke, emoji, English, symbols, s2t/t2s)
data/corpus/          49,984 evaluation sentences and 12,004 practice streams
data/practice/        Built-in single-character 500 drills and random articles
data/equivalence.txt  Key-pair effort table shared by trainer and evaluator
scripts/              Asset and corpus build scripts (build_moran_assets.py, build_eval_corpus.py)
docs/                 Engine and platform specifications (SPEC.md, SPEC_MACOS.md, SPEC_ANDROID.md)
plans/                Performance plans and benchmark reports
platforms/macos/      Swift IMK shell, Higen Datch trainer, build.sh, pkg/ installer builder, icon assets
platforms/android/    Kotlin InputMethodService, Canvas keyboard, Compose settings app, build.sh
assets/               README dark/light logos and vhs demo tape/GIF
```

</details>

## Documentation

| Document | Contents |
|---|---|
| [`docs/SPEC.md`](docs/SPEC.md) | Engine specification: data structures, key model, Moran Shuangpin, pipeline, sentence decoding, statistics, practice, and evaluation (Chinese) |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | macOS IMK layer: `Info.plist`, key/modifier forwarding, 120Hz candidate window, preferences, and Higen Datch (Chinese) |
| [`docs/SPEC_ANDROID.md`](docs/SPEC_ANDROID.md) | Android IME layer: UTF-16 JNI bridge, stateless `InputMethodService`, touch/hardware keyboards, and Compose settings app (Chinese) |
| [`AGENTS.md`](AGENTS.md) | Architecture rules, testing requirements, and commit conventions |
| [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) | Upstream attributions and licenses for bundled Shuangpin data tables |
| [`plans/`](plans/) | Optimization plans and benchmark reports, including rejected experiments |

## Security

Because an input method observes every keystroke, Hime keeps its attack surface and permissions minimal:

- **Offline engine & opt-in model download**: `hime-core`, `hime-ffi`, `hime-cli`, and the Android `InputMethodService` make zero network, HTTP, or DNS calls — all typing and decoding run 100% offline with zero telemetry. Direct Rust dependencies remain strictly limited to `serde`, `serde_json`, `toml`, `memmap2`, `miniz_oxide`, and `libc`. Network access only occurs in the macOS/Android settings UI when the user explicitly triggers an online download from ModelScope (`https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram`), where every file is checked for size, SHA-256 digest, and binary container headers before loading. Offline import requires no network access at all.
- **Synchronous key path**: key processing executes synchronously on the caller's thread with no async runtime or remote telemetry queue.
- **Idle shortcut passthrough**: modifier combinations (such as `Ctrl+I`, `Ctrl+S`, `Ctrl+T`) are handled only while actively composing in Shuangpin; when idle, they pass straight through to the host application.
- **Local storage only**: Hime writes exclusively to `~/.config/hime/` and macOS `UserDefaults` for UI preferences. Corrupted statistics files are backed up and reset without interrupting input.
- **Explicit clipboard access**: the input engine never reads the clipboard. Higen Datch reads the pasteboard only when importing text or copying results, and enabling *Block clipboard reads* blocks both `⌘V` and menu import.
- **Release signing & checksums**: macOS app bundles are ad-hoc signed (`codesign --sign -`, override via `HIME_CODESIGN_IDENTITY`) and packaged as `.pkg` installers (unsigned by default; sign with a Developer ID Installer certificate via `HIME_INSTALLER_IDENTITY`). Android release APKs are R8-minified and non-debuggable (`debuggable=false`), signed for direct sideloading (or signed with your own keystore via `HIME_KEYSTORE_PATH`). Every release includes `SHA256SUMS.txt`.

To report a security issue privately, please use the **Report a vulnerability** form in the repository's Security tab.

## Contributing

Contributions are welcome. Please read [`AGENTS.md`](AGENTS.md) before opening a pull request:

1. Keep all typing state and decoding logic in `hime-core`; the platform shell stays stateless.
2. Add or update tests for any `hime-core` change and verify `cargo test --workspace` passes.
3. Make one logical change per commit with explicit `git add <paths>` and commit messages in the format `feat[hime-core]: ...` / `fix[hime-ffi]: ...`.
4. Record benchmark results in `plans/reports/` for performance-related changes.
5. Open an issue first before changing the FFI surface, key model, or `Info.plist` input source keys.

Common local commands:

```bash
cargo build --release          # build engine, FFI staticlib, and CLI
cargo test --workspace         # run unit, ABI, and corpus tests
./build.sh                     # build macOS Universal pkg & Android release APK into dist/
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

Hime's source code is licensed under the [MIT License](LICENSE). Bundled Shuangpin data tables under `data/shuangpin/` and `data/schemes/{zrmpy,flypy}/fixed.hdict` retain their respective upstream open-source licenses — see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for full details. Individual scheme tables retain the authorship noted in each scheme's `metadata.toml`.

<details>
<summary>FAQ</summary>

**Why is neural reranking not included?**
A `bert-base-chinese` listwise reranker was evaluated (+0.21 pp raw, +0.27 pp calibrated), falling short of the gain threshold in `plans/`. The character 4-gram delta table met the target (+1.97 pp) and is supported as `sentence-delta4.h4d`. See [`docs/SPEC.md`](docs/SPEC.md) §8.6 and [`plans/reports/`](plans/reports/).

**Why does Quanpin score 58.67% while Liuli Sentence scores 99.00%?**
Quanpin averages 3.001 keys/char with heavy homophone ambiguity, whereas Liuli encodes glyph shape in 2.255 keys/char. Increasing beam width changes Quanpin top-1 by only ±0.5 pp, showing the bottleneck is the character-level language model rather than search width.

**Can I customize the Moran Shuangpin tables or turn off auxiliary codes?**
Yes. Switch between **Hybrid**, **Aux-Filter**, and **Pure** in Preferences → Shuangpin (or `:spmode` in `hime-cli`). To override any bundled Shuangpin dictionary (auxiliary codes, quick codes, emoji, symbols, English, etc.), drop a `.txt` or `.hdict` file with the same stem into `~/.config/hime/shuangpin/` and press `⌘R` to reload.

**Can I use Higen Datch with other input methods?**
Yes. Higen Datch runs as a standalone app and records input from whichever macOS input source is active, so you can also use it to practice or compare other IMEs.

**Why is there no Xcode project?**
Hime builds with `swiftc` and `platforms/macos/build.sh` so anyone with Xcode Command Line Tools can compile it reproducibly without opening Xcode.

**Are Linux or Windows supported?**
`hime-core` and `hime-cli` are portable Rust and run cross-platform; GUI IME shells currently target macOS (Swift / InputMethodKit) and Android (Kotlin / InputMethodService).

</details>
