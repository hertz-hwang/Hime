<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img src="assets/logo-light.svg" alt="Hime logo" height="88">
  </picture>
</p>

<h1 align="center">Hime · 嗨输入法</h1>

<p align="center">
  一款由同步 Rust 核心驱动的本地中文输入法（支持 macOS 与 Android），平台外壳保持无状态，仅负责按键转发与界面渲染。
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

> 在「琉璃整句」方案下输入 `wjxvgkownllcfzfuc`，首选项直接给出「我想去北京看电影」——在本仓库内置的 49,984 句测评语料上，整句首选率达到 **99.00%**，全部状态维护与解码都在本地同步 Rust 引擎中完成，无需联网。偏爱音形输入？小鹤与自然码双拼开箱即带魔然风格混输引擎、行内辅助码、简快码与全套内置工具。

<p align="center">
  <img src="assets/demo.gif" alt="Typing one sentence in Quanpin, Xiaohe Shuangpin, and Liuli Sentence via hime-cli" width="880">
</p>

<p align="center">
  <em>同一句话的三种打法：全拼（29 键）、小鹤双拼（16 键）、琉璃整句（15 键）。以上画面由 <code>hime-cli</code> 加载整句模型实际运行录制。</em>
</p>

<details>
<summary>查看第三段示例对应的原始 JSON 响应</summary>

```json
{"handled":true,"commit_text":null,"replace_text":null,"preedit":"wjxvgkownllcfzfuc","code_line":"wj xv gk ow nll cf zf uc","code_in_window":false,"candidates":[{"text":"我想去北京看电影","comment":"","code":"wj xv gk ow nll cf zf uc","spans":[]}, ...],"focus":0,"page":1,"page_count":4}
```

每次按键都会通过 C ABI 返回一份 `EngineResponse`。macOS 外壳直接按返回字段渲染候选窗，不在 Swift 侧保存任何打字状态。

</details>

---

**目录：** [适合哪些人](#适合哪些人) · [主要特性](#主要特性) · [快速开始](#快速开始) · [使用示例](#使用示例) · [输入方案](#输入方案) · [架构与目录](#架构与目录) · [文档](#文档) · [安全与隐私](#安全与隐私) · [参与贡献](#参与贡献) · [许可证](#许可证)

## 适合哪些人

| 如果你想… | 建议直接看 |
|---|---|
| 在 macOS 或 Android 上直接下载安装 `v0.2.1` 正式包 | [快速开始](#快速开始) |
| 使用魔然风格双拼、全拼或形码方案，或导入自己的码表 | [使用示例](#使用示例) / [输入方案](#输入方案) |
| 查看整句解码准确率、反查与命令行用法 | [使用示例](#使用示例) |
| 了解 Rust 引擎设计、C ABI / JNI 接口或参与开发 | [架构与目录](#架构与目录) / [参与贡献](#参与贡献) |

## 主要特性

- **离线整句解码**：在词图上执行 Beam Search，结合内存映射（`mmap`）的字级 3-gram 语言模型（`.hng`）、可选 4-gram delta 增量表（`.h4d`）、会话缓存模型与本地用户模型。
- **魔然风格拼音与双拼引擎**：全拼、小鹤双拼与自然码双拼统一开箱支持混输、辅筛、纯拼音/纯双拼三模式，内置自然码行内辅码（全拼经 `` ` `` 引导，如 `hao`nz`）、固定简快码、飞键、8 组模糊音、分方案持久置顶，以及日历、数字金额、Unicode、符号与英文混输工具。
- **内置五套方案，支持覆盖扩展**：自带全拼、小鹤双拼、自然码双拼、琉璃字词与琉璃整句；将带 `metadata.toml` 的方案目录放入 `~/.config/hime/schemes/` 即可新增或覆盖方案。
- **多模式反查**：形码方案下按 `` ` `` 用全拼反查并标注完整形码；全拼与双拼方案下支持 `` ` `` / `olf` 两分反查、`obh` 五笔画反查及通配符反查，并按当前方案标注拼音/双拼与辅码。
- **智能标点与中英自动空格**：映射 20 个全角标点键，英文或数字后的标点以内嵌 Marked Text 暂存为半角（再按一次原地切换为全角，终端与微信均可用），并在中英文/数字边界自动补半角空格（`auto_space`）。
- **本地自学习**：根据上屏记录自动更新本地用户 n-gram 模型（繁体输出下仍保留简体词频学习），配套独立管理窗口随时搜索、修改或删除词条。
- **打字统计与内置跟打器**：统计速度、击键、码长、首选率、53 周活跃点阵图与分方案键盘用指热力图；随包内置独立应用「嗨跟打器（Higen Datch）」与 `hime-cli eval` 语料测评工具。
- **胖内核、跨平台无状态外壳**：同步 Rust 核心（`hime-core`）独占全部状态与解码（含 `KEY_UNDO_DELETE` 预编辑退格撤销），暴露极简 JSON C ABI / UTF-16 JNI 接口；macOS（Swift / 120Hz 形变候选窗）与 Android（Kotlin / 按下即震低延迟触感、零 IPC Canvas 悬浮层、空闲与组字统一 56dp 高度、空格光标滑动、退格左/右/上划删除与撤销、可自定义 28 键上下划符号）均不持有任何打字状态。

## 快速开始

### 直接下载 `v0.2.1` 发布包

预编译安装包托管在 [GitHub Releases (`v0.2.1`)](https://github.com/hertz-hwang/Hime/releases/tag/v0.2.1) 并附带 `SHA256SUMS.txt`：

| 平台 | 发布产物 | 系统要求 |
|---|---|---|
| **macOS**（Apple Silicon 与 Intel 通用） | [`Hime-v0.2.1-macos-universal.zip`](https://github.com/hertz-hwang/Hime/releases/download/v0.2.1/Hime-v0.2.1-macos-universal.zip) | macOS 13.0+（内置 `Hime.app` 与「嗨跟打器」） |
| **Android**（`arm64-v8a` 与 `x86_64`） | [`Hime-v0.2.1-android.apk`](https://github.com/hertz-hwang/Hime/releases/download/v0.2.1/Hime-v0.2.1-android.apk) | Android 8.0+（API 26+，R8 优化 Release 包） |

- **macOS 安装**：解压 `Hime-v0.2.1-macos-universal.zip`，将 `Hime.app` 移入 `~/Library/Input Methods/`，浏览器下载需先清除隔离属性（`xattr -dr com.apple.quarantine ~/Library/Input\ Methods/Hime.app`），随后前往 **系统设置 → 键盘 → 输入法 → + → 嗨输入法** 启用（若未立即显示，注销重登一次即可）。
- **Android 安装**：在手机上直接安装 `Hime-v0.2.1-android.apk`（或 `adb install -r Hime-v0.2.1-android.apk`），打开「嗨输入法」按首页两步引导启用并切换。

### 从源码一键构建多端 Release 包

使用仓库根目录的 [`build.sh`](build.sh) 一键打包 macOS 与 Android 的 Release 产物（输出到 `dist/v0.2.1/` 并自动生成 `SHA256SUMS.txt`）：

```bash
git clone https://github.com/hertz-hwang/Hime.git
cd Hime
./build.sh              # 一键构建 macOS Universal (.pkg) 与 Android Release (.apk)
./build.sh --macos      # 仅构建 macOS Release 安装包 (.pkg)
./build.sh --android    # 仅构建 Android R8 优化 Release 包
```

macOS Release 安装包（`Hime-<version>-macos-<arch>.pkg`）会将 `Hime.app`（内置「嗨跟打器」）安装到 `/Library/Input Methods/`，自动清理旧版 `~/Library/Input Methods/Hime.app` 以免出现重复输入源，并自动为当前用户注册启用输入源（保留 `~/.config/hime/` 全部配置与模型；未公证包首次从浏览器下载可在 **系统设置 → 隐私与安全性 → 仍要打开** 放行，或运行 `sudo installer -pkg Hime-<version>-macos-universal.pkg -target /`）。

### 在 macOS 上从源码构建与安装

环境要求：macOS 13 及以上、Xcode Command Line Tools（`swiftc`）以及较新的稳定版 Rust 工具链。项目不使用 `.xcodeproj`，直接通过命令行脚本构建安装：

```bash
platforms/macos/build.sh --install             # 按当前架构编译并安装到 ~/Library/Input Methods/
platforms/macos/build.sh --universal           # 构建 Apple Silicon + Intel 通用 Hime.app
```

脚本会依次编译 `libhime_ffi.a` 与 Swift 二进制（`Hime` 与 `Higen Datch`）、预编译全拼 `.hidx` 索引、打包 `data/schemes/` 与 `data/shuangpin/`、执行本地 ad-hoc 签名、将 `Hime.app` 安装到 `~/Library/Input Methods/`，并注册输入源、重启输入法菜单进程。

安装完成后，前往 **系统设置 → 键盘 → 输入法 → + → 嗨输入法** 启用即可。可在输入法菜单中打开「Hime 首选项…」或执行 `open -a Hime` 唤起面板；修改方案或模型后，在首选项按 `⌘R`（或点击侧栏底部重新载入按钮）即可不重启刷新。首次启动时若检测到 `~/.config/hime/` 缺少整句模型，首选项会自动弹出引导，支持一键从魔搭社区在线下载全部模型或离线导入本地 `.hng` / `.h4d` 文件。

<details>
<summary>仅构建，不安装到系统目录</summary>

```bash
platforms/macos/build.sh
```

仅在 `platforms/macos/build/Hime.app` 生成安装包，不改动 `~/Library/Input Methods/`。

</details>

### 在 Android 上从源码构建与安装

环境要求：Android 8.0+（API 26+）、JDK 17、Android SDK（API 35）/ NDK（27+）以及 Rust Android 目标（`rustup target add aarch64-linux-android x86_64-linux-android`）：

```bash
platforms/android/build.sh --release --debug-sign --install  # 构建 R8 优化 Release 包并通过 adb 安装
platforms/android/build.sh                                   # 构建 Debug 包并运行 JVM 单元测试
```

安装后打开「嗨输入法」，按首页两步引导在系统键盘设置中启用并切换即可。首次打开时若检测到数据目录缺少整句模型，应用会自动提示从魔搭社区在线下载全部模型或通过系统文件选择器离线导入本地 `.hng` / `.h4d` 文件（后续也可随时在「首页」或「高级」页管理）。

Android 软键盘支持空闲/组字严格统一 56dp 高度、按下即震低延迟触感反馈（`KEYBOARD_PRESS` + 同窗口零 IPC Canvas 悬浮动画层）、空格左右划丝滑光标定位、退格左/右/上划手势（无编码时逐字删除/逐字撤销/删至行首；有编码时逐编码删除/Rust `KEY_UNDO_DELETE` 逐编码撤销/清空 preedit）、28 键可可视化自定义的上下划符号（默认顺手直达 `;` 快符与 `//` 灵活造词，并配顶部 `; 快符` 速查条与 `//造词` 胶囊）以及完整实体蓝牙键盘映射。详情见 [`docs/SPEC_ANDROID.md`](docs/SPEC_ANDROID.md)。

### 在终端试用

不安装 macOS 输入法，也可以直接通过 `hime-cli` 体验同一套引擎：

```bash
cargo run -q --release -p hime-cli -- --shuangpin   # 小鹤双拼（魔然混输）
cargo run -q --release -p hime-cli -- --pinyin      # 全拼
```

输入字母并回车即可查看每击的 JSON 响应。刚克隆仓库时，首次运行会解析 11.4 MB 的全拼码表（约 4 秒）；运行一次 `build-index` 生成 `.hidx` 索引后，后续启动即可通过 `mmap` 以 ~0 ms 秒开：

```bash
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict
```

### 获取整句模型（魔搭社区）

整句语言模型已托管在 **魔搭社区（ModelScope）**：[`hertzovo/hime-sentence-ngram`](https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram)（因体积较大未提交到 Git 仓库）：

| 文件 | 体积 | 用途 |
|---|---|---|
| `sentence-ngram.hng` | 约 527 MB（552,667,712 B） | 全拼、双拼与琉璃整句解码核心字级 3-gram 语言模型（`HFNGMF v1`） |
| `sentence-delta4.h4d` | 约 113 MB（118,168,216 B） | 提升整句同音词消歧精度的字级 4-gram 增量重排表（`HMD4G02`） |

缺少模型时，词库查词、双拼简快码、反查、扩展工具、标点、打字统计与跟打器均可正常使用，仅关闭整句候选（首选项「模型」页显示 `offLine`）。模型安装后，全拼、双拼与琉璃整句会自动切换为 `onAir`。

**首次使用自动引导（macOS 与 Android）：**

用户首次启动时，若 Hime 检测到用户数据目录（macOS 为 `~/.config/hime/`，Android 为应用私有 `<filesDir>/hime/`）缺少模型文件，会自动弹出配置引导（之后也可随时在 macOS「首选项 → 高级 → 模型」或 Android「首页 / 高级」中操作）：

1. **在线下载全部模型**：直接从魔搭社区将缺失模型下载至用户数据目录，展示实时进度与速率、支持随时取消，校验 SHA-256 摘要与二进制格式头后原子落盘并自动重载引擎（无需重启）。
2. **离线导入模型**：选择本地已下载好的 `.hng` / `.h4d` 文件（macOS 支持多选文件或直接选整个模型目录；Android 支持系统文件选择器多选导入），自动校验格式并写入用户数据目录。

**命令行获取 / 离线导入：**

```bash
# 查看本地模型安装状态与目标用户数据目录
cargo run -q --release -p hime-cli -- models

# 直接从魔搭社区下载全部模型到 ~/.config/hime/
mkdir -p ~/.config/hime
curl -fL "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-ngram.hng" \
  -o ~/.config/hime/sentence-ngram.hng
curl -fL "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-delta4.h4d" \
  -o ~/.config/hime/sentence-delta4.h4d

# 或校验并离线导入本地已下载的 .hng / .h4d 文件（或目录）
cargo run -q --release -p hime-cli -- import-model ~/Downloads/sentence-ngram.hng ~/Downloads/sentence-delta4.h4d
```

引擎按以下顺序查找模型文件，命中第一个可读文件即生效：

1. 首选项「模型」页手动指定的路径（`hime_set_model_path`；显式指定后若文件缺失会直接报错，不再静默回退）
2. 环境变量 `HIME_SENTENCE_MODEL`（以及 `HIME_DELTA4`）
3. 用户数据目录 `~/.config/hime/sentence-ngram.hng`（及同目录 `sentence-delta4.h4d`）
4. 仓库或当前工作目录下的 `data/sentence-ngram.hng`（及 `data/sentence-delta4.h4d`）

## 使用示例

### 命令行整句与词级测试（`hime-cli`）

`hime-cli` 从标准输入读取模拟按键，每按一个键输出一行 `EngineResponse` JSON。配合 `jq` 可直接提取分节码串与候选列表：

```bash
echo woxiangqubeijingkandianying | cargo run -q --release -p hime-cli -- --pinyin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line, .candidates[].text'
```

配置 `.hng` 模型后，长编码一次解码出整句：

```text
wo xiang qu bei jing kan dian ying
我想去北京看电影
我像去北京看电影
我想去背景看电影
我想去北京看点映
我想去北京看点应
```

未配置整句模型时，查词自动回退为词级候选（`我想去`、`我想`、`我向`、`我像`）。常用启动参数：

```bash
cargo run -q --release -p hime-cli -- --pinyin                         # 全拼
cargo run -q --release -p hime-cli -- --shuangpin                      # 小鹤双拼（默认）
cargo run -q --release -p hime-cli -- --shuangpin data/schemes/zrmpy   # 自然码双拼
cargo run -q --release -p hime-cli -- --sentence                       # 琉璃整句
cargo run -q --release -p hime-cli --                                  # 琉璃字词
```

交互模式下可用 `:1`..`:9`、`:space`、`:bs`、`:esc`、`:enter`、`:tab`、`:stab`、`:ctrl <k>`、`:ctrlshift <k>` 与 `:shift <k>` 模拟按键与修饰键；`:spmode <hybrid|aux_filter|pure>`、`:punct`、`:afteralnum`、`:selquote`、`:dpdisplay`、`:autospace` 切换开关；`:help` 查看完整指令，`:quit` 退出。

### 魔然风格全拼与双拼

`pinyin`（全拼）、`flypy`（小鹤）与 `zrmpy`（自然码）默认运行在**混输模式（`hybrid`）**，把整句解码与可选行内自然码辅码、固定简快码（`⚡️`）、4 码动/固词以及实时提示融为一体（全拼用 `` ` `` 引导辅码以免与全拼字母冲突，如 `hao`nz`、`youli`h`、`youli`g`）。

遇到同音词时，直接在词尾补 1 键自然码辅码即可精准消歧，无需翻页：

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

组字时按 `Ctrl+I`（CLI 下为 `:ctrl i`）可即时开关拆分提示：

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

两分反查、金额大写、Unicode、符号颜文字以及 `//` 灵活加词在所有双拼模式下均开箱可用：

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

开启 `:dpdisplay`（或首选项「双拼 → 双拼显示全拼」）后，编码区会显示转换后的全拼分节而不是双拼原键：

```bash
printf ':dpdisplay\nwoxlqvbwjkkjdmyk\n' | cargo run -q --release -p hime-cli -- --shuangpin 2>/dev/null \
  | tail -1 | sed 's/.* => //' | jq -r '.code_line'
```

```text
wo xiang qu bei jing kan dian ying
```

<details>
<summary>双拼三模式、组字快捷键与内置引导码速查</summary>

**三种模式（`Config.shuangpin_mode`）：**
- `hybrid`（默认）：混输词图同时接受 `YY`、`YYX`、`YYXX`、高优先级单字 `YYXXo` / `YYXX/` / `YYX/` 与 `ppXX` 偏旁直输，叠加固定简快码（`⚡️`）、单字与词级出简让全（IJRQ）及 5/7 码词辅筛选。
- `aux_filter`：按纯双拼解码，将末尾 1–2 键动态作为首字/末字辅码筛选并支持首选下沉（`▾`），选词时自动剥离尾辅，退格无损还原。
- `pure`：关闭辅助码与固定简码，保留纯拼音/纯双拼整句、渐进选词、快捷键与扩展工具。

**组字快捷键**（仅组字态生效，空闲态透传宿主应用）：

| 快捷键 | 功能 |
|---|---|
| `Tab` / `Shift+Tab` | 按音节边界循环移动插入光标（`\|`），方便回到句中任意音节补插辅码 |
| `Ctrl+L` | 轮换强制 `'` 切分（`4↔2'2`、`2'3↔3'2`、`2'2'2↔3'3` 等），或从上一段偷取/归还辅码 |
| `Ctrl+O` | 专职从上一已确认段偷取或归还尾部辅码 |
| `Ctrl+T` / `Ctrl+-` / `Ctrl+=` | 置顶或取消置顶焦点候选（`📌`，每码最多 8 条）并调整置顶顺位，持久化至 `pins.json`（双拼）或 `pins_pinyin.json`（全拼） |
| `Ctrl+I` / `Ctrl+.` / `Ctrl+U` | 切换拆分提示、声调拼音标注或 Unicode 码位提示 |
| `Ctrl+S` / `Ctrl+Q` / `Ctrl+X` / `Ctrl+Shift+G` | 切换简繁输出（保持简体学习）、Emoji 联想、固词/动词模式或增广字集 |
| `Ctrl+K` | 删除焦点中的用户自定义英文词（`~/.config/hime/shuangpin/english_user.json`） |
| `;`（组字态） | 智能次选（首页自动跳过 Emoji 候选） |

**内置引导码：**
- **反查**：`` ` `` / `olf`（自然两分 ZRLF）、`obh`（五笔画）、通配符反查（`` hk`z ``、`` ``nz ``），候选自动按当前方案标注 `双拼[辅码]`。
- **日期与历法**：`orq` / `odate`、`osj` / `otime`、`oxq` / `oweek`、`oww`、`onl`（1899–2100 农历）、`ojq`（24 节气）、`ors`、`oepoch`、`NYYYY[MM[DD]]`。
- **实用工具**：`S<数字>`（中文大小写与财务金额）、`U<十六进制>`（Unicode 直输）、`/<编码|orz>`（248 组符号与颜文字）、`编码A//编码B`（灵活造词并置顶）、英文混输（Capitalizer 大小写自适应、`/` 转空格、`/add` 造词）、可选空闲快符 `;a`–`;z` / `;d`，以及可选 `Shift+B/L/Y/V/Q` 略码。

</details>

### 形码拼音反查

在形码方案（`liuli_v1`、`liuli_v1_sentence`）下输入 `` ` `` 后接全拼，每条候选的 `comment` 字段会给出当前方案的完整编码：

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

反查只查询本地码表，不要求安装整句模型。

### 智能标点与自动加空格

- **内嵌 Marked Text 标点纠正**：开启中文标点与「英文/数字后使用英文标点」后，输入 `12:` 会把 `:` 暂存在内嵌 Marked Text（`preedit: ":"`），使 `12:30` 保持半角；紧接着再按一次 `:` 则直接以全角 `：`（`commit_text: "："`）覆盖暂存内容，不依赖 `TSMDocumentAccess`，在终端与微信中均可稳定生效。
- **中英文/数字自动空格（`auto_space`）**：默认开启且跨方案保留，宿主通过 `hime_set_context_char` 同步光标前字符，引擎在中文与半角字母/数字交界处自动插入半角空格（如输入 `12` 后再打 `dm` + 空格，提交 `" 点"` → `12 点`）。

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

测评全程忽略用户自学习模型，保证不同机器上结果可复现。加上 `--export-misses DIR` 可将错句导出为带 UTF-8 BOM 的 TSV 文件，列出原句、编码、实际首选及正确候选实际排位。

<details>
<summary>离线索引与词边表构建</summary>

```bash
# 将全拼码表预编译为可直接 mmap 的 .hidx 索引
cargo run -q --release -p hime-cli -- build-index data/schemes/pinyin/py.hdict

# 为形码整句码表补充二字词边（需提供外部语料词频文件）
cargo run -q --release -p hime-cli -- build-words data/schemes/liuli_v1_sentence/liuli_table.txt
```

`platforms/macos/build.sh` 打包时会自动执行 `build-index`。`build-words` 的实验数据见 [`plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md`](plans/reports/2026-12-06-candidate-pool-and-4gram-delta.md) §5.8（加上词边后琉璃整句首选率从 99.00% 提升至 99.27%）。生成的 `.hidx` 与 `.words` 产物均已加入 `.gitignore`。

</details>

## 输入方案

| 目录 | 方案名 | 类型 | 码表与资产 | 作者 |
|---|---|---|---|---|
| `pinyin` | 全拼 | `0`（全拼） | `py.hdict` 992,524 条（11.4 MB，deflate 压缩）+ `fixed.hdict`，共享 `data/shuangpin/` | — |
| `flypy` | 小鹤双拼 | `1`（双拼） | `shuangpin.toml` + `fixed.hdict`，共享全拼词表与 `data/shuangpin/`（10 张表，2.0 MB） | 鹤大 |
| `zrmpy` | 自然码双拼 | `1`（双拼） | `shuangpin.toml`（含飞键）+ `fixed.hdict`，共享全拼词表与 `data/shuangpin/` | 周志农 |
| `liuli_v1` | 琉璃字词 | `2`（形码） | 372,473 行 | 荒 |
| `liuli_v1_sentence` | 琉璃整句 | `3`（形码整句） | 131,539 行 | 荒 |

每个方案是一个独立目录，包含 `metadata.toml` 以及码表（`*.txt` / `*.hdict`）或 `shuangpin.toml`。`metadata.toml` 定义方案默认参数（`max_code`、`auto_commit`、`auto_commit_length`、`commit_next_code`、`ascii_punct`、`user_ngram`）；每页候选数、横竖排、编码显示位置、智能标点、`;`/`'` 二三选、`auto_space` 以及全部 `shuangpin_*` 个人偏好在切换方案时会跨方案保留。

用户数据统一存放在 `~/.config/hime/`（可通过 `HIME_CONFIG_HOME` 或 `XDG_CONFIG_HOME` 修改），同名方案目录与双拼码表会自动覆盖随包内置版本：

| 路径 | 用途 |
|---|---|
| `~/.config/hime/schemes/<方案名>` | 自定义或覆盖的输入方案 |
| `~/.config/hime/shuangpin/` | 双拼数据表覆盖（`.txt`/`.hdict`）、`pins.json`、`pins_pinyin.json` 与 `english_user.json` |
| `~/.config/hime/sentence-ngram.hng` | 整句 3-gram 语言模型（及同目录 `sentence-delta4.h4d` 4-gram 重排增量表，支持魔搭在线下载或离线导入） |
| `~/.config/hime/userNgram/user.hng` | 本地自学习用户模型 |
| `~/.config/hime/statistics/typing.json` | 打字统计与键盘热力图数据 |
| `~/.config/hime/statistics/practice.json` | 嗨跟打器练习记录与进度 |
| `~/.config/hime/articles/` | 嗨跟打器导入的本地书籍 |

## 架构与目录

```mermaid
flowchart LR
    K[keyDown] --> S["macOS IMK 外壳<br/>HimeInputController"]
    S -->|"键码 + 修饰键"| F["hime-ffi<br/>31 个 C ABI 函数（JSON）"]
    F --> P["Processor / ShuangpinComposer<br/>按键 + 状态 -> Action"]
    P --> SE["Session<br/>唯一状态持有者"]
    SE --> PL["Pipeline<br/>Translators -> Filters"]
    PL --> L["Dictionary / PinyinLexicon<br/>ShuangpinAssets / SentenceLexicon"]
    PL --> N["3-gram + delta4 + 用户模型"]
    L --> SE
    N --> SE
    SE -->|"EngineResponse JSON"| F
    F --> W["120Hz 候选窗<br/>无状态渲染"]
```

| 模块 | 职责 |
|---|---|
| `crates/hime-core` | 状态机、魔然双拼编排与内置工具、词库、整句解码器、模型清单与校验、标点、`auto_space`、打字统计、跟打逻辑与测评模块 |
| `crates/hime-ffi` | [`crates/hime-ffi/hime.h`](crates/hime-ffi/hime.h) 中的 31 个 C ABI 函数与 Android UTF-16 JNI 桥接，复杂数据序列化为 JSON 字符串传递，由 `hime_free_string` 释放 |
| `crates/hime-cli` | 终端按键/修饰键测试器、`models`、`import-model`、`build-index`、`build-words` 与 `eval` 工具 |
| `platforms/macos` | IMK 服务、120Hz 形变候选窗、分组首选项界面（含首次使用魔搭模型下载与离线导入、双拼专页与 `⌘R` 重载操作区）、用户模型管理窗与嗨跟打器 |
| `platforms/android` | Kotlin `InputMethodService`、零 IPC Canvas 悬浮层与低延迟自绘软键盘（统一 56dp 高度、空格光标定位、退格左/右/上划手势、28 键自定义上下划符号）、实体键盘映射及 Jetpack Compose 设置应用（含魔搭模型下载、SAF 离线导入、用户词库与统计） |

引擎本身不引入异步运行时，每次按键都在调用线程上同步求值。所有 Translator 与 Filter 均实现 `Send + Sync`，确保 FFI 层可以安全地跨线程调用。

<details>
<summary>仓库目录结构</summary>

```text
build.sh              根目录多端 Release 一键打包脚本（macOS Universal .pkg + Android .apk + SHA256SUMS）
crates/               Rust workspace（hime-core、hime-ffi、hime-cli）
data/schemes/         内置输入方案（码表 / shuangpin.toml + fixed.hdict + metadata.toml）
data/shuangpin/       共享魔然双拼 HDCT 数据表（辅码、两分、笔画、Emoji、英文、符号、简繁）
data/corpus/          49,984 句测评语料、12,004 段练习流
data/practice/        内置单字 500 练习表与随机文章
data/equivalence.txt  键对当量表，供跟打器与测评共用
scripts/              数据资产与语料构建脚本（build_moran_assets.py、build_eval_corpus.py）
docs/                 引擎与平台外壳规格文档（SPEC.md、SPEC_MACOS.md、SPEC_ANDROID.md）
plans/                性能优化计划与实测报告
platforms/macos/      Swift IMK 外壳、嗨跟打器、build.sh、pkg/ 安装包脚本与图标资源
platforms/android/    Kotlin InputMethodService、自绘软键盘、Compose 设置应用与 build.sh
assets/               README 深浅双色 Logo 与 vhs 演示脚本/录屏
```

</details>

## 文档

| 文档 | 说明 |
|---|---|
| [`docs/SPEC.md`](docs/SPEC.md) | 引擎规格说明：数据结构、按键模型、魔然双拼、检索管线、整句解码、统计、跟打与测评 |
| [`docs/SPEC_MACOS.md`](docs/SPEC_MACOS.md) | macOS 宿主层文档：`Info.plist`、按键与修饰键转发、120Hz 候选窗、首选项与嗨跟打器 |
| [`docs/SPEC_ANDROID.md`](docs/SPEC_ANDROID.md) | Android 宿主层文档：UTF-16 JNI 桥接、无状态 `InputMethodService`、软/硬键盘与 Compose 设置应用 |
| [`AGENTS.md`](AGENTS.md) | 架构红线、测试要求与提交规范 |
| [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) | 随包双拼数据表的上游出处与第三方许可证说明 |
| [`plans/`](plans/) | 性能优化计划与实测报告（包含未采纳方案的实验数据） |

## 安全与隐私

输入法会接收用户的每一次按键，Hime 在数据与权限上遵循以下边界：

- **离线引擎与按需下载**：`hime-core`、`hime-ffi`、`hime-cli` 与 Android 输入法服务进程（`HimeInputMethodService`）均不含任何网络请求、HTTP 客户端或 DNS 调用，所有打字与解码 100% 本地离线执行、零遥测；直接 Rust 依赖保持仅有 `serde`、`serde_json`、`toml`、`memmap2`、`miniz_oxide` 和 `libc`。仅当用户在 macOS / Android 设置界面显式点击在线下载模型时，才会经 HTTPS 访问魔搭社区（`https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram`），并对下载文件做大小、SHA-256 摘要与二进制容器头校验；离线导入全程无需联网。
- **同步按键路径**：按键处理在调用方线程同步返回，不引入异步运行时，也不维护后台遥测队列。
- **空闲态快捷键透传**：双拼修饰键组合（如 `Ctrl+I`、`Ctrl+S`、`Ctrl+T`）仅在组字态由引擎消费；空闲时原样透传给宿主应用。
- **数据仅落盘到本地目录**：除 macOS `UserDefaults` 存储界面偏好外，所有文件均写入 `~/.config/hime/`。统计文件损坏时会自动备份并重置，不影响正常打字。
- **剪贴板显式授权**：输入法引擎从不读取剪贴板。嗨跟打器仅在手动载文或复制成绩时访问剪贴板，开启「禁止读取剪贴板」后会同时拦截 `⌘V` 与菜单载文。
- **发布包签名与校验**：macOS 应用包默认采用 ad-hoc 签名（`codesign --sign -`，可通过 `HIME_CODESIGN_IDENTITY` 指定证书）并打包为 `.pkg` 安装器（默认未签名，可通过 `HIME_INSTALLER_IDENTITY` 指定 Developer ID Installer 证书）；Android 发布包为关闭 `debuggable` 的 R8 压缩包，默认签名以支持直接侧载安装（也可通过 `HIME_KEYSTORE_PATH` 指定自有密钥库）；每次发布均附带 `SHA256SUMS.txt` 供核验。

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
./build.sh                     # 一键构建 macOS Universal pkg 与 Android Release APK 到 dist/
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

Hime 源码采用 [MIT 许可证](LICENSE)。随包附带的 `data/shuangpin/` 与 `data/schemes/{zrmpy,flypy}/fixed.hdict` 双拼数据表源自上游开源项目并沿用各自许可证，详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。各内置方案码表的原作者署名保留在对应目录的 `metadata.toml` 中。

<details>
<summary>常见问题</summary>

**为什么没有内置神经网络重排？**
我们实测过基于 `bert-base-chinese` 的 listwise 重排模型，离线重排增益仅 +0.21 pp（校准后 +0.27 pp），未达到 `plans/` 中设定的收益门槛，因此没有合入主线。字级 4-gram delta 增量表带来了 +1.97 pp 提升，已作为可选的 `sentence-delta4.h4d` 接入。详见 [`docs/SPEC.md`](docs/SPEC.md) §8.6 与 [`plans/reports/`](plans/reports/)。

**为什么全拼首选率是 58.67%，而琉璃整句能到 99.00%？**
两者的单字编码信息量差异很大：全拼平均 3.001 键/字且同音重码极多，琉璃形码包含字形信息，平均仅 2.255 键/字。放宽 Beam 宽度对全拼首选率的影响只有 ±0.5 pp，说明瓶颈在字级语言模型本身，而非搜索宽度。

**可以自定义魔然双拼数据表，或关闭辅助码吗？**
可以。在首选项「双拼」页（或 `hime-cli` 中用 `:spmode`）可随时切换「混输 / 辅筛 / 纯双拼」三种模式；如需替换任意内置双拼表（辅码、简快码、Emoji、符号、英文等），将同名 `.txt` 或 `.hdict` 文件放入 `~/.config/hime/shuangpin/` 并按 `⌘R` 重载即可生效。

**嗨跟打器必须搭配 Hime 输入法使用吗？**
不需要。嗨跟打器是独立进程应用，直接接收系统当前激活的输入法输入，因此也可以搭配其他输入法练习或做横向对比。

**为什么没有 Xcode 工程？**
项目刻意使用 `swiftc` 配合 `platforms/macos/build.sh` 编译打包，只要装了 Xcode Command Line Tools 就能直接复现构建，无需打开 Xcode。

**后续会支持 Linux 或 Windows 吗？**
`hime-core` 和 `hime-cli` 都是跨平台 Rust 代码，可以无界面运行；目前 GUI 输入法外壳已支持 macOS（Swift / InputMethodKit）与 Android（Kotlin / InputMethodService），后续可扩展至 Linux / Windows。

</details>
