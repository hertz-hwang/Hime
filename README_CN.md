<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime · 嗨输入法</h1>

<p align="center">
  一款 macOS 中文输入法：整颗引擎都写在 Rust 里，Swift 外壳只负责转发按键、
  画出 Rust 交回来的东西。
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

> **15 次按键，8 个汉字，一整句。**
> 敲下 `wjxvgkownllcfzfuc`，首选候选就是 我想去北京看电影——而在本仓库自带的语料上，这套形码整句方案对 **49,984 个句子中的 99.00%** 都能把正确句子排在第一位。没有云端，没有上报，每一次按键只是一次同步的 Rust 函数调用。

<p align="center">
  <img src="assets/demo.gif" alt="One sentence typed in three input schemes, decoded by hime-cli" width="900">
</p>

<p align="center"><em>同一句话的三种打法：全拼 29 键、小鹤双拼 16 键、琉璃整句 15 键。<br>画面在装有整句模型的状态下由 <code>hime-cli</code> 驱动真实引擎录制——编码行与每一条候选都是 <code>jq</code> 从 <code>EngineResponse</code> 里直接取出来的。</em></p>

<details>
<summary>第三段画面背后的原始响应（Swift 外壳收到的就是它）</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":1}
```

外壳不做比对、不分段、不翻页：`code_line` 由解码器切好，`focus` 与 `page` 是引擎状态，候选窗只是把字段画出来。

</details>

---

**目录：**[适合谁](#适合谁) · [核心特性](#核心特性) · [在终端里试用](#在终端里试用) · [在 macOS 上安装](#在-macos-上安装) · [输入方案](#输入方案) · [使用](#使用) · [工作原理](#工作原理) · [文档](#文档) · [安全](#安全) · [贡献](#贡献) · [许可证](#许可证)

## 适合谁

| 你是谁 | 从这里开始 |
|-------------|-----------|
| 想找一款真正能打整句的本地中文输入法的 macOS 用户 | [在 macOS 上安装](#在-macos-上安装) |
| 换输入法之前想先看解码质量的人 | [整句测评](#整句测评) |
| 想用自己码表的方案作者：琉璃 / 小鹤 / 自然码 | [输入方案](#输入方案) |
| 想改引擎的开发者 | [在终端里试用](#在终端里试用) 与 [贡献](#贡献) |

## 核心特性

- **整句解码，全程离线。** 解码器在词图上跑 beam 搜索，用 mmap 载入的字级三 gram 模型
  （HFNGMF `.hng`，可选字级 4-gram delta 表）打分，长编码直接给出句子，不用逐词拼。
- **随包五套方案**：全拼、小鹤双拼、自然码双拼、琉璃字词（词表）、琉璃整句（整句表）。
  一套方案就是一个带 `metadata.toml` 的文件夹，放进 `~/.config/hime/schemes/` 即出现在面板里。
- **反查**：按 `` ` `` 再敲全拼，每条候选都会带上它在当前形码方案里的完整编码——学新码表
  最快的路子。
- **标点是一套引擎，不是张键位表。** 20 个键输出全角，`'`/`"` 在整个会话里开闭交替；
  英文或数字之后的那枚标点先保持半角（`12:30`），同一键紧接着再按一次就把它原地改成全角
  （`12：`）。
- **胖内核，薄外壳。** 编码缓冲、页码、焦点候选、引号配对、最近放行的标点——所有打字状态
  都在 `hime-core`。Swift 侧一份不持有，两个宿主不可能各说各话。
- **本地学习。** 用户 n-gram 模型随上屏文字生长，配套的管理窗口可以查、改、删每一条。
- **值得看的统计。** 速度、击键（次/秒）、码长（键/字）、首选率、53 周活动点阵，还有按方案
  记录的键盘热力图与左右手、分指分布。
- **跟打器与测评都在仓库里。** 嗨跟打器（Higen Datch）是独立的跟打练习应用，带编码提示
  与键均当量；`hime-cli eval` 用仓库自带的 49,984 句语料给任何整句方案打分。

## 在终端里试用

不必安装输入法。测试器驱动的就是外壳用的那颗引擎会话，打印的也是同一份 JSON。

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
cargo run -q --release -p hime-cli -- --pinyin
```

第一次运行会有两个时间：`cargo run --release` 冷编译 24 个 crate 花 8 秒（Apple M3 Max 实测）；之后每次启动还要花约 4 秒解析 11.4 MB 的全拼码表，因为引擎真正 mmap 的 `.hidx` 索引是生成物、没有入库。跑一次
`cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict` 把这 4 秒
付掉，之后加载码表是 0 ms。

你输入的每一行都是一串按键，测试器对每个按键回一行 `EngineResponse` JSON——这正是 macOS 外壳收到的内容。把最后一行用 `jq` 拆开，就是一份候选页：

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

刚克隆下来的仓库还没有整句模型，答案因此停在词级，编码行也不分段：

```text
woxiangqubeijingkandianying
我想去
我想
我向
我像
```

装上模型（见[整句模型](#整句模型)），同一条命令直接给出整句：

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

真实候选窗里这些候选编号 1–5：数字键选词，`Space` 提交焦点候选，`-`/`=` 翻页，方向键移动焦点。在测试器里用 `:1`…`:9`、`:space`、`:bs`、`:esc`、`:enter` 送出这些键；`:punct`、
`:afteralnum`、`:selquote`、`:dpdisplay` 切换行为，`:help` 列出命令，`:quit` 退出。形码类
方案还可用 `` ` `` 进反查。

整句模式需要 n-gram 模型（见[整句模型](#整句模型)）：

```bash
cargo run -q --release -p hime-cli -- --pinyin      # 全拼（找到模型时自带整句）
cargo run -q --release -p hime-cli -- --shuangpin   # 双拼，查共享全拼表
cargo run -q --release -p hime-cli -- --sentence    # 形码整句解码
cargo run -q --release -p hime-cli --               # 形码词表
```

## 在 macOS 上安装

前置条件：Xcode Command Line Tools（`swiftc`）、较新的稳定版 Rust 工具链、macOS 13 及以上。仓库刻意不放 `.xcodeproj`——应用由 `swiftc` 编译、由脚本组装：

```bash
platforms/macos/build.sh --install
```

这条命令会构建 `libhime_ffi.a`、编译 Swift 源码、把全拼码表编译成 `.hidx` 索引、生成图标、ad-hoc 签名 `Hime.app`、拷到 `~/Library/Input Methods/`、注册输入源并重启菜单 agent。随后打开**系统设置 → 键盘 → 输入法 → + → 嗨输入法**即可打字。输入法菜单里有 **Hime 首选项…**与**打开嗨跟打器**两项；`open -a Hime` 可直接打开首选项。

去掉 `--install` 只构建到 `platforms/macos/build/Hime.app`。

### 整句模型

训练好的 527 MB `.hng` 模型没有入库（否则每次克隆都要背上它）。`ngram::find_model_path()` 按下列顺序取第一个能读到的文件：

1. 首选项模型页指定的路径（`hime_set_model_path`，启动时回放）——这是权威覆盖，指定过之后
  就不再回退，文件被移动或删除时直接失败，绝不悄悄换用另一份模型；
2. `HIME_SENTENCE_MODEL` 环境变量；
3. `~/.config/hime/sentence-ngram.hng`；
4. 本仓库的 `data/sentence-ngram.hng`（先编译时所在的那份检出，再当前工作目录）。

没有模型时，词库检索、反查、标点、统计与跟打器照常工作，只是没有整句候选。首选项模型页会显示 `onAir`/`offLine`，当前状态一眼可辨。

## 输入方案

| 文件夹 | 名称 | `type` | 规模 | 作者 |
|--------|------|--------|------|--------|
| `pinyin` | 全拼 | 0 全拼 | `py.hdict` 内 992,524 条（11.4 MB，deflate） | — |
| `flypy` | 小鹤双拼 | 1 双拼 | 只有拼写映射 | 鹤大 |
| `zrmpy` | 自然码双拼 | 1 双拼 | 只有拼写映射 | 周志农 |
| `liuli_v1` | 琉璃字词 | 2 形码 | 372,473 行 | 荒 |
| `liuli_v1_sentence` | 琉璃整句 | 3 形码整句 | 131,539 行 | 荒 |

方案文件夹放 `metadata.toml` 与码表（`*.txt`）；双拼方案放的是 `shuangpin.toml` 拼写映射，它查共享的全拼表，因此自带目录里没有码表。`metadata.toml` 给出该方案被选中时套用的默认值
（`max_code`、`auto_commit`、`auto_commit_length`、`commit_next_code`、`ascii_punct`、
`user_ngram`），读取向前兼容：未知键忽略、缺键取内置默认、越界值钳进合法区间。另有六项设置属于用户而非方案，切换方案时
保留：每页候选数、候选排列、输入码是否显示在候选窗、英文数字后用英文标点、分号/引号二三选、双拼显示全拼。

用户数据与应用内的码表目录结构一致，因此同名文件夹下你放的方案会覆盖随包方案：

| 路径 | 内容 |
|------|----------|
| `~/.config/hime/schemes/<文件夹>` | 你自己的方案 |
| `~/.config/hime/sentence-ngram.hng` | 整句模型 |
| `~/.config/hime/userNgram/user.hng` | 学到的用户模型 |
| `~/.config/hime/statistics/typing.json` | 打字统计 |

`HIME_CONFIG_HOME` 可整体改位置（也支持 `XDG_CONFIG_HOME` 与 `HOME`）。

## 使用

### 反查 —— 查一个词怎么打

形码类方案下 `` ` `` 打开反查，接着敲全拼，每条候选都会带上它在当前方案里的编码。编码写在
`comment` 字段里，用上面那条 `jq` 就能两列并排打出来：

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

右边那一列就是琉璃里要打的东西。这条路径不依赖整句模型，纯查表；候选窗画的是同一批内容，只是会对齐。

### 标点跟着你的意图走

打开中文标点后，`,` `.` `?` `:` 等 20 个键输出全角，`'`/`"` 在整个会话里开引号闭引号交替。再打开「英文/数字后使用英文标点」，`12:30` 保持半角；同一键紧接着再按一次会把那枚半角标点改成 `12：`——引擎返回 `replace_text`，外壳据此原地替换那一个字符，光标前更靠前的文字不会被牵连。

### 双拼编码显示

`shuangpin_preedit_pinyin` 在原始按键与转换出的全拼之间切换编码区显示。无论显示切成哪一头，
按键判定、候选检索与提交始终按你敲的键进行：

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

去掉 `:dpdisplay` 这一行，同样的输入打出来的是 `woxlqvbwjkkjdmyk`。两种显示的编码行都是转换后的读法；至于上面是词还是整句，仍然取决于模型。

### 整句测评

```bash
cargo run -q --release -p hime-cli -- eval --scheme liuli_v1_sentence --scheme pinyin
```

在 `2d03dd2` 这份代码上实测（Apple M3 Max，49,984 句，模型
`~/.config/hime/sentence-ngram.hng`）：

```text
liuli_v1_sentence    XingmaSentence top1  99.00%  top5  99.99%  top10 100.00%  CER  0.10%  keys/char 2.255  equiv/key 1.322  unencodable 0  (5.6s)
pinyin               Quanpin    top1  58.67%  top5  77.18%  top10  79.10%  CER  5.04%  keys/char 3.001  equiv/key 1.290  unencodable 0  (14.1s)
```

分母永远是语料总行数；学习到的用户模型一律不参与（同一份文件在两台机器上给出同一个分数）；
`--export-misses DIR` 会把每个方案的错句写成 TSV，列里给出编码、实际首选，以及正确候选的真实
排位。`data/corpus/sentences.jsonl` 逐字带人工读法，因为让引擎自己猜读法，测的就是编码器而不是解码质量。

### 离线构建

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`build-index` 把全拼码表编译成 `.hidx`，引擎直接 mmap，省掉在一次按键里解析 992,524 行；
`build.sh` 组装 bundle 时就会跑它。`build-words` 给整句码表补上二字词边（需要语料计数；见
`plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md` §5.8，同一张表加上词边后测得
99.27% 首选率）。生成的 `.hidx` 与 `.words` 刻意不入库。

## 工作原理

```mermaid
flowchart LR
    K[keyDown] --> S["IMK 外壳<br/>HimeInputController"]
    S -->|"键码"| F["hime-ffi<br/>C ABI，跨界只走 JSON 字符串"]
    F --> P["Processor::decide<br/>按键 + 状态 → Action"]
    P --> SE["Session<br/>打字状态的唯一持有者"]
    SE --> PL["Pipeline：Translators → Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>SentenceLexicon"]
    PL --> N["n-gram + delta4 + 用户模型"]
    L --> SE
    N --> SE
    SE -->|EngineResponse JSON| F
    F --> W["候选窗<br/>只渲染字段，不持状态"]
```

| Crate | 职责 | 规模 |
|-------|------|------|
| `crates/hime-core` | 状态机、词库、整句解码、标点、统计、跟打、测评 | 约 31,000 行 Rust |
| `crates/hime-ffi` | 27 个 C-ABI 函数；复杂结构序列化成 JSON 字符串跨界，调用方用 `hime_free_string` 释放 | `crates/hime-ffi/hime.h` |
| `crates/hime-cli` | 交互式按键测试器、`build-index`、`build-words`、`eval` | 终端工具 |
| `platforms/macos` | IMK server、自绘候选窗、首选项、用户模型管理、嗨跟打器 | 约 9,000 行 Swift |

目录结构：

```text
crates/          Rust workspace：hime-core、hime-ffi、hime-cli
data/schemes/    每套方案一个文件夹（码表 + metadata.toml）
data/corpus/     49,984 句测评语料、12,004 段跟打文稿
data/equivalence.txt  键对代价表，跟打器与测评共用
docs/            SPEC.md（引擎）、SPEC_MACOS.md（外壳）、assets
plans/           性能计划与实测报告，含被否决的路线
platforms/macos/ Swift 外壳、build.sh、图标源文件
assets/          README 的成对 Logo 与 vhs 演示脚本、录制的 GIF
```

引擎自己不开线程、不引异步运行时：按键是纯函数在显式状态上的一次同步求值；Translator 与 Filter 都要求 `Send + Sync`，因为 FFI 可能从任意线程投递按键。

## 文档

| 文档 | 约定了什么 |
|----------|---------------|
| [`docs/SPEC.md`](docs/SPEC.md) | 引擎契约：数据结构、按键模型、检索管线、整句解码、统计、跟打、测评 |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | IMK 宿主层：`Info.plist` 要求、按键转换、候选窗、首选项、跟打器 |
| [`AGENTS.md`](AGENTS.md) | 贡献者与自动化工具的规则：架构红线、测试义务、提交信息格式 |
| [`plans/`](plans/) | 性能计划与其背后的测量，包括试过但没要的东西 |

## 安全

输入法看得见每一次按键，因此边界要说清楚：

- **不联网。** `hime-core`、`hime-ffi`、`hime-cli` 里没有 socket、HTTP 客户端、DNS 调用；
  依赖树只有 `serde`、`serde_json`、`toml`、`memmap2`、`miniz_oxide`、`libc` 及其传递依赖。
  没有任何东西被上传，整句解码断网照常工作。
- **没有异步运行时，没有后台 worker。** 一次按键进、一次响应出，跑在调用方线程里；按键不会
  被暂存到别处。
- **写入只落在用户的 Hime 目录**：`~/.config/hime/`（方案、模型、用户模型、统计），外加
  macOS `UserDefaults` 存偏好。统计文件读坏时改名让路，输入不受影响。
- **剪贴板是显式的。** 跟打器只在「剪贴板载文」时读、在「分享成绩」时写；打开
  「禁止读取剪贴板」后 ⌘V 与菜单两条路径都会被挡住；引擎从不碰剪贴板。
- **只做本地签名。** `build.sh` 用 ad-hoc 签名（`codesign --sign -`）安装它构建的 bundle；
  没有公证，本仓库也不分发安装包。

报告漏洞请用仓库 Security 页的 **Report a vulnerability** 表单，让披露保持在私密范围内。

## 贡献

先读 [`AGENTS.md`](AGENTS.md)，它很短且有约束力。最要紧的几条：

1. 引擎逻辑写进 `hime-core`，平台层不放逻辑，外壳保持无状态。
2. 改动 `hime-core` 必须同步更新测试，`cargo test --workspace` 要全绿（当前 422 项）。
3. 一次提交只做一个逻辑改动，只 `git add` 明确路径，信息格式为
  `feat[hime-core]: …` / `fix[hime-ffi]: …`。
4. 性能结论要有 `plans/reports/` 里的测量支撑——仓库连负结果一起留档，走不通的路线会一直
  明明白白写着走不通。
5. 动到 FFI 接口、按键模型或 `Info.plist` 声明之前先开 issue；这些改动有系统级副作用，
  细节见 `docs/SPEC_MACOS.md`。

本地构建与检查：

```bash
cargo build --release          # 引擎 + FFI + CLI
cargo test --workspace         # 单元测试、ABI 测试、语料测试
platforms/macos/build.sh       # 组装到 platforms/macos/build/Hime.app
```

### 重新录制演示

需要 [vhs](https://github.com/charmbracelet/vhs)、`jq`，以及一份引擎能找到的整句模型：

```bash
vhs assets/demo.tape   # 输出 assets/demo.gif
```

## 许可证

MIT，见 [LICENSE](LICENSE)。各方案码表的署名写在方案自己的 `metadata.toml` 里。

<details>
<summary>常见问题</summary>

**为什么不发 4-gram / 神经重排？**

`bert-base-chinese` 的 listwise 重排确实训练并测量过：诚实重排 +0.21 pp，校准 +0.27 pp，
没达到 `plans/` 里定的门槛，因此留在 `main` 之外。字级 4-gram delta 表过了门槛（+1.97 pp），作为 `sentence-delta4.h4d` 支持。细节见 `docs/SPEC.md` §8.6 与 `plans/reports/`。

**全拼 58.67%，琉璃整句 99.00%，差在哪？**

每个按键携带的信息量不同。全拼要 3.001 键/字，全是同音歧义；形码带字形信息，2.255 键/字。把束宽放开，全拼的 top-1 只动 ±0.5 pp——天花板在字级模型，不在搜索宽度。同一份语料、同一套计分代码，`hime-cli eval` 两个数一起打出来。

**跟打器必须配 Hime 用吗？**

不必。嗨跟打器用系统当前选中的输入法打字，因此也能拿它横向比较别的输入法。

**为什么没有 Xcode 工程？**

按项目约定，应用由 `swiftc` 编译、`platforms/macos/build.sh` 打包，只用 Command Line Tools 就能复现构建。

**有 Linux 或 Windows 前端吗？**

`hime-core` 是可移植的 Rust，`hime-cli` 已经能无界面跑；目前只有 macOS 的 IMK 外壳。

</details>
