<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime · 嗨输入法</h1>

<p align="center">
  一款基于 Rust 核心的 macOS 本地中文输入法，支持全拼、双拼与形码整句输入，Swift 层仅负责按键转发与界面渲染。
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

> 在「琉璃整句」方案下输入 `wjxvgkownllcfzfuc`，首选项直接给出「我想去北京看电影」。在本仓库内置的 49,984 句测评语料上，该方案的整句首选率达到 **99.00%**，全部状态维护与解码都在本地同步 Rust 引擎中完成，无需联网。

<p align="center">
  <img src="assets/demo.gif" alt="Typing one sentence in Quanpin, Xiaohe Shuangpin, and Liuli Sentence via hime-cli" width="880">
</p>

<p align="center">
  <em>同一句话的三种打法：全拼（29 键）、小鹤双拼（16 键）、琉璃整句（15 键）。以上画面由 <code>hime-cli</code> 加载整句模型实际运行录制。</em>
</p>

<details>
<summary>查看第三段示例对应的原始 JSON 响应</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":1}
```

每次按键都会通过 C ABI 返回一份 `EngineResponse`。macOS 外壳直接按返回字段渲染候选窗，不在 Swift 侧保存任何打字状态。

</details>

---

**目录：** [适合哪些人](#适合哪些人) · [主要特性](#主要特性) · [快速开始](#快速开始) · [使用示例](#使用示例) · [输入方案](#输入方案) · [架构与目录](#架构与目录) · [文档](#文档) · [安全与隐私](#安全与隐私) · [参与贡献](#参与贡献) · [许可证](#许可证)

## 适合哪些人

| 如果你想… | 建议直接看 |
|---|---|
| 在 macOS 上直接安装使用一款离线中文输入法 | [快速开始](#快速开始) |
| 使用全拼、双拼或形码方案，或导入自己的码表 | [输入方案](#输入方案) |
| 查看整句解码准确率与命令行用法 | [使用示例](#使用示例) |
| 了解 Rust 引擎设计、FFI 接口或参与开发 | [架构与目录](#架构与目录) / [参与贡献](#参与贡献) |

## 主要特性

- **离线整句解码**：在词图上执行 Beam Search，结合内存映射（mmap）的字级 3-gram 语言模型（`.hng`，可选 4-gram delta 增量表），支持长编码直接出整句。
- **内置五套方案，支持扩展**：自带全拼、小鹤双拼、自然码双拼、琉璃字词与琉璃整句；将带 `metadata.toml` 的方案文件夹放入 `~/.config/hime/schemes/` 即可在面板中切换。
- **拼音反查**：在形码方案下输入 `` ` `` 后接全拼，候选词右侧会直接标出当前方案的完整形码编码，方便日常查码和上手新方案。
- **智能中英文标点**：支持 20 个全角标点映射与会话级成对引号切换；英文或数字后默认保留半角标点（如 `12:30`），紧接着再按一次自动原地替换为全角（`12：`）。
- **本地自学习**：根据上屏记录自动更新本地用户 n-gram 模型，配套独立的管理窗口，随时搜索、修改或删除词条。
- **打字统计与指法分析**：统计速度、击键、码长、首选率、53 周活跃热力图，以及分方案的键盘按键热力图与左右手、各指均衡度。
- **自带跟打器与测评工具**：内置独立应用「嗨跟打器（Higen Datch）」，提供编码提示、常用单字/随机文章练习、书籍载文与键均当量统计；同时提供 `hime-cli eval` 对 49,984 句语料做批量测评。
- **胖内核、薄外壳**：所有输入状态、词库检索与整句解码均在同步 Rust 核心（`hime-core`）中完成，macOS Swift 层保持无状态，仅通过精简的 JSON C ABI 交互。

## 快速开始

### 在 macOS 上安装

环境要求：macOS 13 及以上、Xcode Command Line Tools（`swiftc`）以及较新的稳定版 Rust 工具链。项目不使用 `.xcodeproj`，直接通过脚本构建安装：

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
platforms/macos/build.sh --install
```

脚本会依次编译 `libhime_ffi.a` 与 Swift 源码、生成全拼 `.hidx` 索引、执行本地 ad-hoc 签名、将 `Hime.app` 安装到 `~/Library/Input Methods/`，并注册输入源、重启输入法菜单进程。

安装完成后，前往 **系统设置 → 键盘 → 输入法 → + → 嗨输入法** 启用即可。在输入法菜单中可以打开「Hime 首选项…」或「嗨跟打器」，也可以在终端执行 `open -a Hime` 直接唤起首选项。

<details>
<summary>仅构建，不安装到系统目录</summary>

```bash
platforms/macos/build.sh
```

只会在 `platforms/macos/build/Hime.app` 生成安装包，不改动 `~/Library/Input Methods/`。

</details>

### 在终端试用

不安装 macOS 输入法，也可以直接通过 `hime-cli` 运行同一套引擎：

```bash
cargo run -q --release -p hime-cli -- --pinyin
```

输入字母并回车即可看到引擎返回的候选结果。刚克隆仓库时，首次运行会解析 11.4 MB 的全拼码表（耗时约 4 秒）；提前生成一次 `.hidx` 索引后，后续启动即可通过 `mmap` 直接秒开：

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
```

### 配置整句模型

527 MB 的 `.hng` 整句语言模型未提交到 Git 仓库。缺少模型时，词库查词、拼音反查、标点、打字统计和跟打器都可正常使用，仅关闭整句候选（首选项模型页会显示 `offLine`）。

引擎按以下顺序查找模型文件，命中第一个可读文件即生效：

1. 首选项「模型」页手动指定的路径（`hime_set_model_path`；显式指定后如果文件缺失会直接报错，不会静默回退）
2. 环境变量 `HIME_SENTENCE_MODEL`
3. `~/.config/hime/sentence-ngram.hng`
4. 仓库或当前工作目录下的 `data/sentence-ngram.hng`

## 使用示例

### 命令行整句与词级测试（`hime-cli`）

`hime-cli` 从标准输入读取模拟按键，每按一个键输出一行 `EngineResponse` JSON。配合 `jq` 可以直接查看最终候选：

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

未配置整句模型时，仅返回词级候选：

```text
woxiangqubeijingkandianying
我想去
我想
我向
我像
```

配置 `.hng` 模型后，同一条命令会直接输出整句结果：

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

常用启动参数：

```bash
cargo run -q --release -p hime-cli -- --pinyin      # 全拼（有模型时自动启用整句）
cargo run -q --release -p hime-cli -- --shuangpin   # 双拼（默认小鹤双拼）
cargo run -q --release -p hime-cli -- --sentence    # 形码整句（琉璃整句）
cargo run -q --release -p hime-cli --               # 形码字词（琉璃字词）
```

交互模式下可用 `:1`..`:9`、`:space`、`:bs`、`:esc`、`:enter` 模拟选词与控制键；用 `:punct`、`:afteralnum`、`:selquote`、`:dpdisplay` 切换开关；`:help` 查看完整指令，`:quit` 退出。

### 拼音反查

在形码模式下输入 `` ` `` 加全拼，每条候选的 `comment` 字段会附带它在当前方案中的编码：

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

反查只依赖本地码表，不要求安装整句模型。

### 智能标点与双拼显码

- **英文/数字后智能半角标点**：开启中文标点及「英文/数字后使用英文标点」后，输入 `12:30` 会自动保持半角 `:`；紧接着再按一次 `:`，引擎通过 `replace_text` 将它原地替换为全角 `：`（`12：`）。
- **双拼显示全拼**：开启 `:dpdisplay`（首选项中的 `shuangpin_preedit_pinyin`）后，编码区会显示转换后的全拼而不是双拼原始按键：

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

### 整句方案测评

使用内置的 49,984 句语料（`data/corpus/sentences.jsonl`）对任意整句方案跑分：

```bash
cargo run -q --release -p hime-cli -- eval --scheme liuli_v1_sentence --scheme pinyin
```

在提交 `2d03dd2` 上的实测结果（Apple M3 Max，49,984 句，模型 `~/.config/hime/sentence-ngram.hng`）：

```text
liuli_v1_sentence    XingmaSentence top1  99.00%  top5  99.99%  top10 100.00%  CER  0.10%  keys/char 2.255  equiv/key 1.322  unencodable 0  (5.6s)
pinyin               Quanpin    top1  58.67%  top5  77.18%  top10 79.10%  CER  5.04%  keys/char 3.001  equiv/key 1.290  unencodable 0  (14.1s)
```

测评全程不加载用户自学习模型，保证不同机器上结果一致。加上 `--export-misses DIR` 可将错句导出为 TSV，包含原句、编码、实际首选以及正确句子的实际排位。

<details>
<summary>离线索引与词边表构建</summary>

```bash
# 将全拼码表预编译为可直接 mmap 的 .hidx 索引
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict

# 为形码整句码表补充二字词边（需提供外部语料词频文件）
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`platforms/macos/build.sh` 打包时会自动执行 `build-index`。`build-words` 的详细实验数据见 `plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md` §5.8（加上词边后琉璃整句首选率从 99.00% 提升至 99.27%）。生成的 `.hidx` 和 `.words` 文件均已加入 `.gitignore`。

</details>

## 输入方案

| 目录 | 方案名 | 类型 | 码表规模 | 作者 |
|---|---|---|---|---|
| `pinyin` | 全拼 | `0`（全拼） | `py.hdict` 992,524 条（11.4 MB，deflate 压缩） | — |
| `flypy` | 小鹤双拼 | `1`（双拼） | 拼写映射（`shuangpin.toml`），复用全拼码表 | 鹤大 |
| `zrmpy` | 自然码双拼 | `1`（双拼） | 拼写映射（`shuangpin.toml`），复用全拼码表 | 周志农 |
| `liuli_v1` | 琉璃字词 | `2`（形码） | 372,473 行 | 荒 |
| `liuli_v1_sentence` | 琉璃整句 | `3`（形码整句） | 131,539 行 | 荒 |

每个方案是一个独立目录，包含 `metadata.toml` 和对应的 `*.txt` 码表（双拼方案只需 `shuangpin.toml`）。`metadata.toml` 定义方案默认参数（`max_code`、`auto_commit`、`auto_commit_length`、`commit_next_code`、`ascii_punct`、`user_ngram`）；每页候选数、横竖排、编码显示位置、智能半角标点、分号/引号二三选、双拼显全拼等 6 项个人偏好在切换方案时会保持不变。

用户数据统一存放在 `~/.config/hime/`（可通过 `HIME_CONFIG_HOME` 或 `XDG_CONFIG_HOME` 修改），同名方案目录会覆盖随包内置方案：

| 路径 | 用途 |
|---|---|
| `~/.config/hime/schemes/<方案名>` | 自定义或覆盖的输入方案 |
| `~/.config/hime/sentence-ngram.hng` | 整句 n-gram 语言模型 |
| `~/.config/hime/userNgram/user.hng` | 本地自学习用户模型 |
| `~/.config/hime/statistics/typing.json` | 打字统计与键盘热力图数据 |
| `~/.config/hime/statistics/practice.json` | 嗨跟打器练习记录与进度 |
| `~/.config/hime/articles/` | 嗨跟打器导入的本地书籍 |

## 架构与目录

```mermaid
flowchart LR
    K[keyDown] --> S["macOS IMK 外壳<br/>HimeInputController"]
    S -->|"键码"| F["hime-ffi<br/>C ABI（JSON）"]
    F --> P["Processor::decide<br/>按键 + 状态 -> Action"]
    P --> SE["Session<br/>唯一状态持有者"]
    SE --> PL["Pipeline<br/>Translators -> Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>SentenceLexicon"]
    PL --> N["3-gram + delta4 + 用户模型"]
    L --> SE
    N --> SE
    SE -->|"EngineResponse JSON"| F
    F --> W["候选窗<br/>无状态渲染"]
```

| 模块 | 职责 |
|---|---|
| `crates/hime-core` | 状态机、词库、整句解码器、标点处理、打字统计、跟打逻辑与测评模块 |
| `crates/hime-ffi` | [`crates/hime-ffi/hime.h`](crates/hime-ffi/hime.h) 中的 27 个 C ABI 函数，复杂数据序列化为 JSON 字符串传递，由 `hime_free_string` 释放 |
| `crates/hime-cli` | 终端按键测试器、`build-index`、`build-words` 与 `eval` 工具 |
| `platforms/macos` | IMK 服务、自绘候选窗、首选项界面、用户模型管理窗与嗨跟打器 |

引擎本身不引入异步运行时，也不起后台线程，每次按键都在调用线程上同步求值。所有 Translator 与 Filter 均实现 `Send + Sync`，确保 FFI 层可以安全地跨线程调用。

<details>
<summary>仓库目录结构</summary>

```text
crates/               Rust workspace（hime-core、hime-ffi、hime-cli）
data/schemes/         内置输入方案（码表 + metadata.toml）
data/corpus/          49,984 句测评语料、12,004 段练习流
data/practice/        内置单字 500 练习表与随机文章
data/equivalence.txt  键对当量表，供跟打器与测评共用
docs/                 引擎与 macOS 外壳规格文档（SPEC.md、SPEC_MACOS.md）
plans/                性能优化计划与实测报告
platforms/macos/      Swift IMK 外壳、嗨跟打器、build.sh 与图标资源
assets/               README 双色 Logo 与 vhs 演示脚本/录屏
```

</details>

## 文档

| 文档 | 说明 |
|---|---|
| [`docs/SPEC.md`](docs/SPEC.md) | 引擎规格说明：数据结构、按键模型、检索管线、整句解码、统计、跟打与测评 |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | macOS 宿主层文档：`Info.plist` 约束、按键映射、候选窗、首选项与嗨跟打器 |
| [`AGENTS.md`](AGENTS.md) | 架构红线、测试要求与提交规范 |
| [`plans/`](plans/) | 性能优化计划与实测报告（包含未采纳方案的实验数据） |

## 安全与隐私

输入法会接收用户的每一次按键，Hime 在数据与权限上遵循以下约定：

- **完全离线**：`hime-core`、`hime-ffi` 与 `hime-cli` 不含任何网络请求、HTTP 客户端或 DNS 调用。直接依赖仅有 `serde`、`serde_json`、`toml`、`memmap2`、`miniz_oxide` 和 `libc`。
- **无后台线程与队列**：按键处理在调用方线程同步返回，不引入异步运行时，也不在后台缓存按键流。
- **数据仅落盘到本地目录**：除 macOS `UserDefaults` 存储界面偏好外，所有文件均写入 `~/.config/hime/`。统计文件损坏时会自动备份并重置，不影响正常打字。
- **剪贴板显式授权**：输入法引擎从不读取剪贴板。嗨跟打器仅在手动载文或复制成绩时访问剪贴板，开启「禁止读取剪贴板」后会同时拦截 `⌘V` 与菜单载文。
- **本地 ad-hoc 签名**：`build.sh` 仅对本地产物做 `codesign --sign -` 签名，仓库不分发经公证的二进制安装包。

如发现安全问题，请通过仓库 Security 页面的 **Report a vulnerability** 私密提交。

## 参与贡献

欢迎提交 Issue 和 Pull Request。提交改动前请先阅读 [`AGENTS.md`](AGENTS.md)，核心约定如下：

1. 所有打字状态与解码逻辑必须写在 `hime-core`，平台外壳保持无状态。
2. 修改 `hime-core` 时需同步补充或更新测试，确保 `cargo test --workspace` 全部通过。
3. 每次提交只包含一个逻辑改动，使用明确路径 `git add <paths>`，提交信息遵循 `feat[hime-core]: ...` / `fix[hime-ffi]: ...` 格式。
4. 涉及性能优化的改动需在 `plans/reports/` 留下实测对比数据。
5. 修改 FFI 接口、按键模型或 `Info.plist` 输入源声明前请先开 Issue 讨论。

常用本地构建与验证命令：

```bash
cargo build --release          # 编译引擎、FFI 静态库与 CLI
cargo test --workspace         # 运行单元测试、ABI 测试与语料测试
platforms/macos/build.sh       # 构建 platforms/macos/build/Hime.app
```

<details>
<summary>重新录制演示 GIF</summary>

需要安装 [vhs](https://github.com/charmbracelet/vhs)、`jq` 并配置好整句模型：

```bash
vhs assets/demo.tape   # 输出 assets/demo.gif
```

</details>

## 许可证

采用 [MIT 许可证](LICENSE)。各内置方案码表的原作者署名保留在对应目录的 `metadata.toml` 中。

<details>
<summary>常见问题</summary>

**为什么没有内置神经网络重排？**
我们实测过基于 `bert-base-chinese` 的 listwise 重排模型，离线重排增益仅 +0.21 pp（校准后 +0.27 pp），未达到 `plans/` 中设定的收益门槛，因此没有合入主线。字级 4-gram delta 增量表带来了 +1.97 pp 提升，已作为可选的 `sentence-delta4.h4d` 接入。详见 `docs/SPEC.md` §8.6 与 `plans/reports/`。

**为什么全拼首选率是 58.67%，而琉璃整句能到 99.00%？**
两者的单字编码信息量差异很大：全拼平均 3.001 键/字且同音重码极多，琉璃形码包含字形信息，平均仅 2.255 键/字。放宽 Beam 宽度对全拼首选率的影响只有 ±0.5 pp，说明瓶颈在字级语言模型本身，而非搜索宽度。

**嗨跟打器必须搭配 Hime 输入法使用吗？**
不需要。嗨跟打器是独立进程应用，直接接收系统当前激活的输入法输入，因此也可以搭配其他输入法练习或做横向对比。

**为什么没有 Xcode 工程？**
项目刻意使用 `swiftc` 配合 `platforms/macos/build.sh` 编译打包，只要装了 Xcode Command Line Tools 就能直接复现构建，无需打开 Xcode。

**后续会支持 Linux 或 Windows 吗？**
`hime-core` 和 `hime-cli` 都是跨平台 Rust 代码，可以无界面运行；目前 GUI 输入法外壳仅实现了 macOS（InputMethodKit）版本。

</details>
