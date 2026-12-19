# Third-Party Data Notices

Hime's source code is licensed under the MIT License (see [LICENSE](LICENSE)).

The Shuangpin auxiliary-code, quick-code, reverse-lookup, orthography, emoji,
symbol, and English dictionaries bundled under `data/shuangpin/` and
`data/schemes/{zrmpy,flypy}/fixed.hdict` are derived from the following upstream
open-source projects and remain subject to their respective licenses:

1. **Project Moran (`rime-moran`)** — https://github.com/rimeinn/rime-moran/
   - `data/shuangpin/aux_zrm.hdict` (derived from `components/chars/source/moran_chai.txt`):
     Copyright (C) 2024–2026 Project Moran (ksqsf & contributors). Licensed under
     **CC BY-NC-SA 4.0** (https://creativecommons.org/licenses/by-nc-sa/4.0/).
   - `data/schemes/zrmpy/fixed.hdict` & `data/schemes/flypy/fixed.hdict`
     (derived from `components/fixed/moran_fixed_simp.dict.yaml`):
     Authors: 吕奉先, SunShine, 小幽幽, ksqsf, sky, Kuroame, 吾因孰. Licensed under
     **CC BY-SA 4.0+** (https://creativecommons.org/licenses/by-sa/4.0/).
   - `data/shuangpin/zrlf.hdict`, `charset.hdict`, `pinyinhint.hdict`, `t2s.hdict`,
     `s2t.hdict`, `emoji.hdict`, `symbols.hdict` (derived from `rime-moran` components,
     OpenCC orthography tables, and Rime prelude `symbols.yaml`):
     Licensed under **GPLv3 / Apache-2.0 / LGPLv3** as specified in upstream `rime-moran`.
   - `data/shuangpin/english.hdict` (derived from `components/english/moran_english.dict.yaml`,
     originally from Moby Words): **Public Domain**.

2. **Rime Five-Stroke (`rime-stroke`)** — https://github.com/rime/rime-stroke/
   - `data/shuangpin/stroke.hdict` (derived from `stroke.dict.yaml`, main table from
     CNS11643 Open Data): Licensed under **LGPLv3** (https://www.gnu.org/licenses/lgpl-3.0.html).

3. **transcribe.cpp (`transcribe-cpp`) & ggml** — https://github.com/handy-computer/transcribe.cpp / https://github.com/ggml-org/ggml
   - Used by `crates/hime-voice` (via the `transcribe-cpp` Rust crate) for local GGUF/GGML
     speech recognition and Silero VAD inference on CPU and Apple Metal GPU.
   - Licensed under the **MIT License**.

Users may replace or override any table locally by placing a plain-text `.txt` or
`.hdict` file of the same stem in `~/.config/hime/shuangpin/` (or the scheme folder).
