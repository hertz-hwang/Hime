# Hime 技术规格书 (SPEC)

## 1. Cargo Workspace 结构
根 `Cargo.toml` 包含三个 crate：
- `crates/hime-core`：核心引擎库（lib）
- `crates/hime-ffi`：C-ABI 静态库 / 动态库（`crate-type = ["staticlib", "cdylib", "rlib"]`，macOS 链接 `libhime_ffi.a`，Android 经 `#[cfg(target_os = "android")]` UTF-16 JNI 导出 `libhime_ffi.so`）
- `crates/hime-cli`：终端交互式测试工具（bin）

## 2. 核心数据结构 (`hime-core`)

### 2.1 输入按键 (`KeyEvent`)
使用统一的 ASCII 或虚拟键码表示：
- 普通小写字母：`a`-`z` (ASCII 97-122)
- 数字键：`1`-`9` (ASCII 49-57)
- 标点键：按其最终字符的 ASCII 码（33-126）送入；带 Shift 的符号（`?`、`!`、`:`、`"`、`^`、`$`、`{`）就是它们自己的码，见 §3.1
- 控制键常量：
  - `KEY_BACKSPACE = 8`
  - `KEY_ENTER = 13`
  - `KEY_ESCAPE = 27`
  - `KEY_TAB = 9`（双拼组字态跳音节光标；空闲态交还宿主）
  - `KEY_SPACE = 32`
  - 修饰键掩码（传给 `Session::process_key_with_modifiers` 与 `hime_process_key`）：`MOD_SHIFT = 1`、`MOD_CTRL = 2`、`MOD_ALT = 4`、`MOD_SUPER = 8`。空闲态下的 `Ctrl` 组合键恒返回 `handled: false`，不抢占终端与宿主快捷键。
  - 方向键：`KEY_ARROW_LEFT = 0x2190`、`KEY_ARROW_UP = 0x2191`、`KEY_ARROW_RIGHT = 0x2192`、`KEY_ARROW_DOWN = 0x2193`。码位在 ASCII 之上，不会与外壳原样转发的可打印键冲突。有候选时按候选排列决定哪一对移动焦点（见 §3）。
  - 编码撤销删除键：`KEY_UNDO_DELETE = 0x21B6`。码位在 ASCII 之上，供移动端删除键右划逐编码撤销退格使用；按栈恢复本次连续退格前的会话组字快照（含双拼已确认分段、`//` 万能造词与 `; 〔快符〕` 待机态），遇到任意非退格/非撤销键时自动清空，空栈时返回 `handled: false`。
- 翻页键：`KEY_PAGE_UP = 45`（`-`，上翻页）、`KEY_PAGE_DOWN = 61`（`=`，下翻页）。它们就是自身的 ASCII 码（外壳原样转发可打印键），仅在「有候选」时翻页；编码态无候选时被吞掉，空闲态交还宿主（见 §3）。

### 2.2 引擎输出响应 (`EngineResponse` - 需支持 `serde::Serialize`)
```rust
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum DiffKind { Equal, Modified, Deleted, Inserted } // JSON: equal/modified/deleted/inserted

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiffSpan {
    pub text: String,    // 连续候选字符
    pub kind: DiffKind,  // 相对本页首选候选的差异类型
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    pub text: String,         // 候选词文字，如 "工"
    pub comment: String,      // 候选注记：词表前缀匹配的剩余编码（`~d`），或反查里当前方案的完整编码（§8.3）；无注记时为空
    pub code: String,         // 整句候选背后的编码分段，如 "pms sdf gh ds"；词表候选为空
    pub spans: Vec<DiffSpan>, // 相对本页首选候选的差异片段；空表示整体用正常文字色
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EngineResponse {
    pub handled: bool,               // true 表示输入法拦截该按键；false 表示交还给系统处理
    pub commit_text: Option<String>, // 需要直接上屏的文本
    pub replace_text: Option<String>,// 上屏时替换的、光标前已有的文本（历史兼容字段，当前引擎总为 null；标点纠正改用内嵌 Marked Text 原地替换，§3.1）
    pub preedit: String,             // 已输入的原码（双拼开启显示全拼时为转换后的全拼，§8.5）
    pub code_line: String,           // 展示用编码行：焦点候选的 code 恰好覆盖原码时用其分段，否则等于 preedit
    pub code_in_window: bool,        // true = 输入码显示在候选窗（非嵌入模式）；false = 内嵌在输入框
    pub candidates: Vec<Candidate>,  // 当前候选词列表（长度不超过 page_size，见 §2.3）
    pub focus: usize,                // 当前页焦点候选的 0 起索引；无候选时为 0
    pub page: usize,                 // 当前页，1 起；无候选时为 0
    pub page_count: usize,           // 检索窗口的总页数；无候选时为 0
}
```

- `code_line` 由引擎计算：整句候选的 `code` 是解码路径按词的编码切分（空格连接），当去掉空格后与原码一致时作为展示行，否则退回原码。于是输入的码串会随焦点候选自动分段（如 `pmssdfghdskfje` 显示为 `pms sdf gh ds kf je`）；移动焦点时展示行跟随新焦点重新分段。
- `focus` 是打字状态，归 `Session`：候选窗高亮 `candidates[focus]`，空格提交该候选。编码变化、退格、翻页与提交都把它复位到当前页第 1 项；改配置重切页时钳进新页范围。
- `spans` 由引擎在切页后计算，基准是**当前页**的首选候选：等长替换 `modified`、候选侧净短 `deleted`、候选侧净长 `inserted`、相同 `equal`。首选候选自身与词表候选为空。外壳只按类型取色，不做比对。
- `replace_text` 为兼容保留字段，当前版本始终为 `null`——英文/数字后英文标点改为以**内嵌 Marked Text** 暂存（§3.1），再按同键或后续键上屏时宿主直接覆盖 Marked Text，不再依赖 `TSMDocumentAccess` 选区回读。
- `code_in_window` 来自 `Config.show_code_in_window`；外壳据此决定内嵌 Marked Text 还是把 `code_line` 画在候选窗里。
- `page`/`page_count` 供候选窗页码（如 `1/4`）使用，页码是打字状态，归 `Session`。

### 2.3 引擎配置 (`Config` - `hime_core::config`)
首选项窗口能改的参数，纯值类型；FFI 层持有一份全局副本，随会话创建下发给每个 `Session`，`Session` 在决定按键含义、生成响应与截断候选页时读取它。除 `page_size`、`english_punct_after_alnum`、`semicolon_quote_select`、`show_code_in_window`、`vertical_candidates`、`shuangpin_preedit_pinyin`、`auto_space` 外，各键的默认值由所选方案的 `metadata.toml` 给出（见 §5.1）：选中方案时引擎配置整体替换为方案默认值，用户此后的修改在切回该方案前有效。其中 `code_type` 是方案的固有属性，面板只读展示，用户不可改。

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub page_size: usize,         // 每页候选数，也是选词数字键 1..=N 的数量（1..=9）；方案不定义它，切换方案时保留
    pub max_code_len: usize,      // 单条编码最长字母数（1..=32，见 MAX_CODE_LEN_LIMIT），即 metadata 的 max_code；全拼/双拼整句编码不看它（§8.2）
    pub code_type: CodeType,      // 编码类型，即 metadata 的 type：0 全拼 / 1 双拼 / 2 形码 / 3 形码整句，JSON 里就是这个数字；面板只读（全拼的按键模型见 §8.2）
    pub auto_commit: bool,        // 自动上屏开关：形码下=码长达 auto_commit_length 且候选唯一时提交；形码整句(type=3)下=概率/空码整句自动上屏开关（见 §7.6）
    pub auto_commit_length: usize,// auto_commit 需要的码长（1..=32，同 MAX_CODE_LEN_LIMIT），auto_commit 关闭时无效；形码整句下无效
    pub commit_next_code: usize,  // 顶码提交：输入第 N 个字母时提交前 N-1 码的候选并以该字母开新编码；0 关闭，1 视作关闭；形码整句下无效
    pub ascii_punct: u8,          // 标点输出：0 英文标点 / 1 中文标点，即 metadata 的 ascii_punct，JSON 里就是这个数字（非布尔）；sanitized() 把其它值钳到 1
    pub user_ngram: bool,         // 学习用户输入并让用户模型参与候选重排，即 metadata 的 user_ngram（§7.7）；方案定义、切换方案时重载，面板只读
    pub english_punct_after_alnum: bool, // 英文/数字后使用英文标点：中文标点下紧随字母/数字的首个可纠正表键标点以半角暂存为内嵌 Marked Text（如 12:30），同一键紧接着再按一次则转为中文标点，退格丢弃，其他输入先冲刷该半角标点；方案不定义它，切换方案时保留
    pub semicolon_quote_select: bool,    // 使用分号/引号二三选：编码态有候选时 `;` 选第 2、`'` 选第 3 候选；方案不定义它，切换方案时保留
    pub show_code_in_window: bool,       // 输入码显示在候选窗（非嵌入模式），关闭时内嵌在输入框；方案不定义它，切换方案时保留
    pub vertical_candidates: bool,       // 候选竖排：true 一列、false 一行；同时决定焦点方向键（竖排上下、横排左右）；方案不定义它，切换方案时保留
    pub shuangpin_preedit_pinyin: bool,  // 双拼编码区显示转换后的全拼：false（默认）显示原始双拼按键；只作用于双拼（§8.5）；方案不定义它，切换方案时保留
    pub auto_space: bool,                // 智能排版：中文汉字与半角英文/数字前后自动插入半角空格（如「明天 12 点」「使用 Rust 重写」），默认 true；方案不定义它，切换方案时保留
    // 双拼增强配置（魔然风格，全部跨方案保留，缺省反序列化取默认值，见 §8.5）：
    // shuangpin_mode (hybrid/aux_filter/pure)、shuangpin_flykeys、shuangpin_fuzzy（8 组模糊音）、
    // shuangpin_inflexible、shuangpin_inject_fixed_words、shuangpin_inject_fixed_chars、
    // shuangpin_inject_prioritize (any/char/word)、shuangpin_ijrq、shuangpin_ijrq_word、
    // shuangpin_word_filter、shuangpin_aux_position (any/first/last)、shuangpin_aux_priority、
    // shuangpin_sentence_priority、shuangpin_char_priority、shuangpin_aux_hint、
    // shuangpin_quick_code_hint、shuangpin_quick_symbols、shuangpin_english、shuangpin_emoji、
    // shuangpin_traditional、shuangpin_extended_charset、shuangpin_chaifen、
    // shuangpin_pinyin_hint、shuangpin_unicode_hint、shuangpin_shorthands、
    // shuangpin_pin_enable、shuangpin_smart_semicolon
}
```

- 默认值等于编译期常量（`MAX_CANDIDATES = 5`、`MAX_CODE_LEN = 4`、`code_type = 形码`、`auto_commit = false`、`auto_commit_length = 4`、`commit_next_code = 0`、`ascii_punct = 0`、`user_ngram = false`、`english_punct_after_alnum = false`、`semicolon_quote_select = false`、`show_code_in_window = false`、`vertical_candidates = false`、`shuangpin_preedit_pinyin = false`、`auto_space = true`），未设置时行为与从前完全一致。
- `CodeType` 的 serde 表示就是 `metadata.toml` 的数字，未知数字向上涨到已知最大档（形码整句）。
- `max_code_len` 的上限是 `MAX_CODE_LEN_LIMIT = 32`：形码方案是 4，随包的 `pinyin` 方案声明 `max_code = 32`，即它码表里最长一条编码的长度（§8.1）。全拼与双拼的一条编码是一整句拼音，长度由 §8.2 的查询上限决定，`max_code_len` 在这两种方案下不参与判定。
- 形码整句（`code_type = 3`）下 `max_code_len`、`auto_commit_length`、`commit_next_code` 均为无效配置（整句不按词码长截断、不顶码提交，自动上屏走 §7.6 的整句算法而非唯一候选规则）；macOS 面板在 `type = 3` 时置灰这三行，`auto_commit` 保留可编辑。见 §7.4。
- 反序列化按字段可选：缺失字段取默认值，未知字段忽略，允许外壳只更新其中一项。
- `Config::sanitized()` 把越界值钳进合法区间（而不是报错拒绝），存坏的偏好只会退化、不会打断打字。
- `Session::set_config` 只按新页长重切当前页（页码夹进新范围），不再重建检索链或重取候选——页长只影响切页，编码输入中途改配置也从下一次响应起生效。
- `ascii_punct` 由 §3 的按键模型消费：`0` 英文标点，空闲态可打印符号原样放行给宿主，编码态则顶屏提交焦点候选并拼接该半角符号（`-`/`=` 翻页键除外）；`1` 中文标点，标点映射表（§3.1）内的键被引擎拦截并输出该键的映射文字，表外符号空闲态放行、编码态同样顶屏提交焦点候选并拼接原样符号。`english_punct_after_alnum` 只在 `ascii_punct = 1` 下改变表键的处理（§3.1）；`semicolon_quote_select` 与标点模式无关，只改写编码态 `;`/`'` 的含义（§3）。
- `show_code_in_window` 不进按键模型，只决定响应里的 `code_in_window` 与外壳把 `code_line` 画在输入框还是候选窗；它和 `page_size` 一样由用户在面板设置、不被方案元数据覆盖。
- `vertical_candidates` 同时决定候选窗排版与按键模型的方向轴（§3）：它原本是纯 Shell 渲染参数，加入焦点候选后按键语义依赖排列，因此并入引擎配置；方案元数据不定义它，切换方案时保留。
- `shuangpin_preedit_pinyin` 只改双拼编码区的显示文字：打开时引擎把 `preedit` 与 `code_line` 换成按码对转换出的全拼，解不出的那次编码退回原键；按键模型、候选检索与提交仍按按键编码（§8.5）。方案元数据不定义它，切换方案时保留。

## 3. 形码状态机逻辑 (`Session::process_key`)
按键语义集中在 `Processor::decide(key, code, candidate_count, config, last_char, pending_punct, reverse)`，它只读状态、返回 `Action`（`AppendCode` / `DeleteCode` / `Discard` / `Select(index)` / `SelectFocused` / `FocusPrevious` / `FocusNext` / `PageUp` / `PageDown` / `CommitRaw` / `CommitSpacedAscii` / `CommitPunct` / `HoldPunct` / `DiscardPendingPunct` / `CorrectPunct` / `CommitCandidatePunct` / `CommitCandidateAscii` / `Noop` / `Pass`）；`Session` 是唯一持有组字状态的一方，只负责执行 `Action` 并重新检索。`last_char`（§3.1/§3.2 追踪的光标前字符）、`pending_punct`（§3.1 暂存为内嵌 Marked Text、可被下一次同键纠正或退格丢弃的半角标点）、焦点索引与反查开关同样由 `Session` 持有，`Processor` 只读；`reverse` 取 `Unsupported` / `Closed` / `Open` 三态，`Open` 时按键走 §8.3 的 `decide_reverse` 表。翻页（page）与焦点移动由 `Processor` 发对应 `Action`、由 `Session` 维护页码与焦点，不动编码缓冲（详见 §3「翻页」「焦点候选与方向键」条）。
`candidate_count` 传入的是**当前页**渲染的候选数，因此数字键始终只选中当前页上的词，`-`/`=` 的「有候选」判据也只看当前页是否为空。
下面 `input_buffer` 即 `Session` 持有的编码缓冲：

1. **当 `input_buffer` 为空时（空闲状态）**：
   - 输入 `a`-`z`：追加到 `input_buffer`，查词库更新 `preedit` 和 `candidates`，返回 `handled: true`。
   - `ascii_punct = 1` 且输入标点映射表（§3.1）内的键：该键的映射文字直接进 `commit_text`，状态保持空闲，返回 `handled: true`（引号按开/闭交替，见 §3.1）。`english_punct_after_alnum = true` 且 `last_char` 为英文字母/数字时本条不适用——见 §3.1 的英文/数字后规则。
   - `english_punct_after_alnum = true`、中文标点、`last_char` 为英文字母/数字且输入表内可纠正键：该键不直接放行，而是以半角形式**暂存为内嵌 Marked Text**（`pending_punct = Some(key)`、`handled: true`、`preedit` 为该半角字符、`code_line` 为空、`code_in_window: false`）。再按同一键则转为中文标点上屏；按 `KEY_BACKSPACE` 丢弃暂存字符（`last_char` 保留，不回退）；输入任何其他按键（字母、数字、空格、标点、控制键或外壳冲刷键 `0`）时先将暂存的半角标点按顺序冲刷上屏，再按新按键逻辑继续处理（`12:30` 在按 `3` 时一次性提交 `:3` 并回到空闲）。`/`、`` ` ``、`~` 中文映射等于自身，直接按 `Pass` 放行。
   - `auto_space = true` 且 `last_char` 为汉字、输入数字 `0`-`9` 或大写字母 `A`-`Z`：`Action::CommitSpacedAscii` 拦截并上屏 `" <ch>"`（`handled: true`）。
   - 形码 / 形码整句方案（带反查）下输入 `` ` ``：打开反查，`handled: true`（§8.3）；全拼方案下 `` ` `` 是 §3.1 的表键，按上面两条处理。
   - 输入其他任何键（包括 Space, Backspace, Enter, 不触发自动空格的数字/符号，以及任何模式下的表外可打印符号）：输入法不拦截，返回 `handled: false`。

2. **当 `input_buffer` 不为空时（编码输入状态）**：
   - 输入 `a`-`z`（且长度 < `max_code_len`，默认 4，见 §2.3）：追加到 `input_buffer`，重新检索词库，返回 `handled: true`。
   - 顶码提交（`Config.commit_next_code = N ≥ 2`）：编码长度恰为 `N-1` 时再输入字母，把当前第 1 候选放入 `commit_text`（无候选则把已编码字母原样提交），清空状态后把刚输入的字母作为新编码的第 1 位重新检索，返回 `handled: true`（琉璃v1：`max_code = 4`、`N = 5`，连打不断流）。该判定排在码长上限之前：规则生效时有效码长就是 `N-1`；`N-1` 大于 `max_code_len` 时编码到不了 `N-1`，规则自然不可达。`0`/`1` 均为关闭，关闭时超限字母仍按下一条 No-op 吞掉。
   - 自动上屏（`Config.auto_commit`）：追加字母并重新检索后，若码长达到 `auto_commit_length` 且候选恰好只剩 1 个，该候选直接进 `commit_text` 并清空状态，返回 `handled: true`；同一次按键若已因顶码产生提交，两段文字拼接在同一个 `commit_text` 里。只由追加字母触发；Backspace 或改配置恰好留下唯一候选都不触发。本规则只作用于词码会话；形码整句（`code_type = 3`）的 `auto_commit` 走 §7.6 的概率 / 空码整句自动上屏，不受 `auto_commit_length` 约束。
   - 输入 `KEY_BACKSPACE`：删除 `input_buffer` 最后一个字符。若删空，清空 `preedit` 和 `candidates`；若未删空，重新检索词库。返回 `handled: true`。
   - 输入 `KEY_ESCAPE`：清空 `input_buffer`、清空候选，返回 `handled: true`。
   - 输入 `KEY_SPACE`：若有候选词，取**焦点候选**（`focus`，初值 0）放入 `commit_text`；若无候选词，将 `input_buffer` 原样放入 `commit_text`（或清空）。随后清空 `input_buffer`，返回 `handled: true`。
   - 输入 `1`-`N`（`N` = `page_size`，默认 5）：若对应索引（0 起）存在候选词，将该词放入 `commit_text`，清空 `input_buffer`，返回 `handled: true`。数字索引按**当前页**从 0 计，翻页后仍只选当前页上的词。
   - 分号/引号二三选（`Config.semicolon_quote_select`）：当前页有候选时 `;`（59）选第 2 候选、`'`（39）选第 3 候选——候选不足则选中本页最后一个（`Select(min(序号, 候选数-1))`）：唯一候选时两键与 Space 一样提交首选，唯二候选时都提交第 2，≥3 候选时分号第 2、引号第 3。选中即提交上屏、清空状态，返回 `handled: true`；本条排在标点条之前，中文标点下有候选时 `;`/`'` 因此不再输出 `；` 与引号。无候选时本条不适用，两键回到下方标点/放行规则。
   - **翻页**：输入 `KEY_PAGE_UP`（`-`）或 `KEY_PAGE_DOWN`（`=`），当且仅当**当前页有候选**时触发——`=` 下翻页、`-` 上翻页，`input_buffer`、`preedit` 不变，只换 `candidates` 为邻页，返回 `handled: true`。页码由 `Session` 持有，翻页越界（首页再上翻、末页再下翻）停在原地，仍返回 `handled: true`。编码任何变化（追加字母、退格、顶码、方案或配置变更）都把页码复位到第一页；翻页把焦点复位到新页第 1 项。**无候选时** `PageUp`/`PageDown` 不触发，两键按 No-op 拦截：返回 `handled: true`、`commit_text` 为空、`input_buffer` 与 `candidates` 原样保留，两种标点模式一致——既不放行给宿主，也不输出任何标点。编码为空的空闲态两键仍是普通键，按本节第 1 条放行给宿主（`handled: false`）。
   - **焦点候选与方向键**：当前页有候选时，方向键沿候选窗排列的轴移动焦点——`Config.vertical_candidates = false`（横排）用 `KEY_ARROW_LEFT`/`KEY_ARROW_RIGHT` 前移/后移，`true`（竖排）用 `KEY_ARROW_UP`/`KEY_ARROW_DOWN`；与排列正交的另一对方向键被吞掉（`handled: true`、状态不变），不会把宿主光标移进组字区。焦点停在当前页首/末项（越界不动），不自动翻页；编码变化、退格、翻页与任何提交都把焦点复位到 0。移动焦点只改高亮与展示行的分词（`code_line` 取焦点候选的 `code`，§2.2），不动编码缓冲。无候选时四键都按 No-op 吞掉；空闲态按本节第 1 条放行。移动焦点同时按 §7.6 挂起整句自动上屏。
   - 输入 `KEY_ENTER`：将 `input_buffer` 英文原样放入 `commit_text`，清空状态，返回 `handled: true`。
   - `ascii_punct = 1` 且输入标点映射表（§3.1）内的键：焦点候选（无候选则把已编码字母原样）拼接该键的映射文字进 `commit_text`，清空状态，返回 `handled: true`。
   - 两个模式共同：表外可打印符号（含英文标点模式下的全部标点，`-`/`=` 翻页键除外）与大写 `A`-`Z`（`Shift+字母` 的最终字符）一律走 `Action::CommitCandidateAscii` 顶屏——先取焦点候选（无候选则取 `input_buffer` 原码）拼接该半角字符，经 `auto_space` 排版后放入 `commit_text` 并清空组字状态，返回 `handled: true`（例如全拼输入完「你能给这个仓库提一个」后按 `Shift+P` 立刻上屏 `你能给这个仓库提一个 P`，随后空闲态按 `Shift+R` 接出 `R`、再打 `ma` 补空格得 `你能给这个仓库提一个 PR 吗`），彻底避免字符抢在未上屏中文前面。翻页键 `-`/`=` 属表外符号但不参与本条：它们由上面的翻页条接管，无候选时按 No-op 吞掉。编码态下所有按键均由引擎拦截（`handled: true`）。
   - 其他任何按键（含超出码长限制的 `a`-`z`、对应索引无候选词或超出页长的数字、以及所有未列出的键码）：一律作为 No-op 拦截，`input_buffer`、`preedit`、`candidates` 全部保持原状，返回 `handled: true`。目的：编码态存在宿主 Marked Text 时，防止未消费按键落到系统打断内嵌预编辑。

### 3.1 标点键（`punct`，`Config.ascii_punct`）
标点映射与引号配对在 `hime-core::punct`；`Processor` 依 `ascii_punct` 决定拦截或放行（§3），`Session` 执行提交并持有引号配对状态。

- **英文标点（`ascii_punct = 0`）**：引擎在空闲态不认领标点，可打印符号原样放行（返回 `handled: false`），宿主直接插入半角字符；编码态则按 §3 顶屏提交焦点候选并拼接该半角符号（返回 `handled: true`）。翻页键 `-`/`=` 是唯一例外：编码态有候选时翻页、无候选时被吞掉（§3）。
- **中文标点（`ascii_punct = 1`）**：下表内的键由引擎认领，输出该键在表里的映射文字（空闲直接进 `commit_text`；编码态先提交焦点候选再拼接映射文字，见 §3）。认领看的是键本身在不在表里，与上档组合无关——`?`（63）、`^`（94）自身就是表键；表外的可打印符号在空闲态放行、编码态按 §3 顶屏提交焦点候选并拼接原样符号，翻页键 `-`/`=` 同样按 §3 处理（本表不含 `-` 与 `=`，两种模式下它们都不输出标点）。
- **英文/数字后使用英文标点（`Config.english_punct_after_alnum`）**：只在中文标点下生效。`Session` 通过 `last_char` 追踪光标前最近一字符：带 `commit_text` 的响应按提交文字末字符更新（上屏汉字即脱离英文/数字窗口）；被放行的可打印 ASCII 按自身更新（字母/数字可触发规则，Space 与标点退出窗口）；退格/回车/方向键等控制键复位 `last_char`，外壳也可在空闲时通过 `hime_set_context_char` 同步支持 `TSMDocumentAccess` 宿主的实际光标前字符。开启且 `last_char` 为英文字母或数字时，空闲态的首个可纠正表键标点暂存为内嵌 Marked Text（`pending_punct`），仅「首个」标点变英文，随后的标点回到中文映射；表外符号与不可纠正映射（`/`、`` ` ``、`~`）本就放行，照常接续。编码态不受本开关影响：编码中的字母没有交给宿主，标点仍按 §3 提交焦点候选。大写经 §3 放行或自动空格提交后同样处于字母后状态（`A:` 的冒号暂存半角）。
- **按第二次纠正（同一开关）**：暂存为内嵌 Marked Text 的半角标点若**同一个键紧接着再按一次**，引擎直接将该 Marked Text 替换为中文标点上屏——`12` `:` `:` 得到 `12：`，`12:30` 在输入 `3` 时冲刷 `:3` 而不受影响；按退格则直接丢弃该暂存标点并保留此前的 `last_char`。改用内嵌 Marked Text 替代 `replace_text` 后，终端模拟器（Terminal、iTerm2、Ghostty 等）与微信等不实现 `TSMDocumentAccess` 选区回读的宿主也能在第二次按键时直接覆盖暂存的半角字符，不再出现「先出英文又追加中文」的双标点问题。开关关闭时没有暂存，连按两下仍是两次普通中文标点提交。`/`、`` ` ``、`~` 三键的中文映射就是半角自身（§3.1 末条），第二下照常输出映射文字。

### 3.2 智能排版：中英文/数字自动空格 (`spacing`, `Config.auto_space`)
边界判定与字符分类集中于 `hime-core::spacing`，默认开启（`Config::auto_space = true`）：

- **插入条件**：仅在**汉字**（含基本区 `U+4E00..=U+9FFF`、扩展区 A–H、`U+3007` 〇 与兼容汉字，**不含任何中文标点**）与**半角英文字母或数字**（`A`-`Z`、`a`-`z`、`0`-`9`）直接相邻时插入一枚半角空格 `' '`。中/英文标点旁、已有空格旁、汉字与汉字之间、英文/数字相互之间均不加空格。
- **跨提交与词内统一处理**：`Session::response` 在提交 `commit_text` 前调用 `spacing::insert_spaces(self.last_char, &text)`，既自动处理跨多次提交的边界（`明天` → `12` → `点` 得到 `明天 12 点`；`使用` → `Rust` → `重写` 得到 `使用 Rust 重写`），也统一处理含中英混排的词库条目（如 `一年365天` → `一年 365 天`）。
- **空闲态字母/数字接续**：空闲且 `last_char` 为汉字时，直接按数字 `0`-`9` 或大写字母 `A`-`Z` 由 `Action::CommitSpacedAscii` 提交 `" <ch>"`；小写字母进入编码，待选词/原码提交时由 `insert_spaces` 自动补前导空格（`使用` + `rust` + `Enter` + `开发` → `使用 rust 重写`）。
- **统计口径**：`typing.rs` 仅统计非空白字符，自动插入的半角空格不虚增字数或速度样本。

映射表按键码升序，20 个直接映射加两组引号：

| 键 | 输出 | 键 | 输出 | 键 | 输出 | 键 | 输出 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `!` | `！` | `$` | `￥` | `(` | `（` | `)` | `）` |
| `,` | `，` | `.` | `。` | `/` | `/` | `:` | `：` |
| `;` | `；` | `<` | `《` | `>` | `》` | `?` | `？` |
| `[` | `【` | `\` | `、` | `]` | `】` | `^` | `……` |
| `` ` `` | `` ` `` | `{` | `「` | `}` | `」` | `~` | `~` |
| `'` | `‘` 与 `’` 交替 | `"` | `“` 与 `”` 交替 | | | | |

- **半角映射是刻意的**：`/`、`` ` ``、`~` 三键映射到自身。它们在中文标点模式下仍被引擎认领——空闲态直接输出半角自身，编码态按下会顶出焦点候选并拼接该半角字符，结束组字。`` ` `` 在形码 / 形码整句方案的空闲态被反查接管（§8.3）；反查关闭的会话与全拼方案里它仍是本表键。表外可打印符号（如 `*`、`@`）在空闲态放行、编码态同样顶出焦点候选并拼接自身。
- **表外的可打印符号**共 10 个：`#`、`%`、`&`、`*`、`+`、`-`、`=`、`@`、`_`、`|`。其中 8 个在空闲态交还宿主、编码态顶屏提交焦点候选并拼接原样符号；`-`/`=` 是翻页键，编码态由 §3 的翻页条接管（无候选时吞掉），只在空闲态放行。
- 每个映射都是固定字符串（`^` 出 `……`，各占两个码位），无需检索。`map` 取表内首个匹配，因此同一键在表里重复出现时后一条永远不可达——单元测试断言 `DIRECT` 无重复键，也断言认领集合恰等于本表。
- **引号配对**：`'` 与 `"` 首次输出开引号，此后按开→闭→开交替，两种引号各自独立计数。配对状态由 `Session` 持有，提交与清空编码不重置它（中途放弃编码不会让下一枚引号退回开引号），会话销毁才复位：段首 `"` 出 `“`，提交候选后再按 `"` 出 `”`。
- **翻页键不在本表**：`-`（`KEY_PAGE_UP`）与 `=`（`KEY_PAGE_DOWN`）已从本表移除，任何模式下都不输出标点。当前页有候选时两键只做翻页（§3）；无候选时在编码态被吞掉，空闲态交还宿主，`-` 因此再也不会输出 `——`。

## 4. 检索管线 (`Pipeline`：Translator → Filter)
「编码进、候选窗口出」这一步必须是可扩展的管线，全拼/双拼才能作为新数据源接入而不改动状态机。管线交回的窗口宽于一页，切页与翻页由 `Session` 负责（§4.3）。

### 4.1 角色分工
| 角色 | 职责 | 当前实现 | 后续扩展 |
| --- | --- | --- | --- |
| `Processor` | 读按键 + 当前编码 + 当前候选数（当前页），决定追加编码、删码、选词、翻页、放弃、No-op 还是放行给系统 | `Processor::decide` → `Action`（含 `PageUp`/`PageDown`，见 §3） | 自定义翻页键 |
| `Translator` | 把编码转换成候选词，按检索优先级上报，不做取舍 | `TableTranslator`（形码查表，包装 `Dictionary`）、`PinyinTranslator`（全拼查拼音词表，包装 `PinyinLexicon`，§8.2）、`SentenceTranslator`（形码整句） | 双拼、音节图搜索、反查以外的二次筛选 |
| `Filter` | 对**所有 translator 合并后**的候选做删除、重排、注入 | `DedupFilter`（`LimitFilter` 留给自定义链） | 权重混排、简繁转换、Emoji 注入 |
| `Pipeline` | 按注册顺序调用 translators，再依次跑 filters，交回整窗口（不切页） | `Pipeline::table(dict)` = Table → Dedup | `Pipeline::new(Vec<Box<dyn Translator>>, Vec<Box<dyn Filter>>)`，经 `Session::with_pipeline` 注入 |

`Translator` 与 `Filter` 都要求 `Send + Sync`：FFI 层可能由任意线程投递按键（见 §5），会话会被搬到别的线程上。

### 4.2 去重属于 Filter 层
同一个词可以挂在多个编码下（`a`、`aaa`、`aaaa` 都是「工」），将来全拼源还会再报一次。`Dictionary::lookup` 是纯粹的表查询，同一文字按编码逐条上报；`DedupFilter` 才决定窗口里放什么：保留首次出现的那条（精确匹配或权重最高，`comment` 随之保留），后面的重复项丢弃。原因有两个：去重是跨数据源的策略（只有 Filter 看得见合并结果），而候选窗以候选文字作标识，重复文字会塌成一格、编号却仍按数组位置计数（曾出现只剩 `2 戈 / 3 式 / 5 工`、1 和 4 空号的错乱窗口）。

### 4.3 每页数量、检索窗口与翻页
- 一页的候选数（也是候选窗编号数字键能选中的数量、`EngineResponse.candidates` 的长度上限）由 `Config.page_size` 决定（§2.3）；默认值 `MAX_CANDIDATES = 5`。
- `FETCH_CANDIDATES = 32`：每个 Translator 的检索预算，刻意大于每页数量，让窗口宽于一页、能翻页。
- 顺序是「先取满窗口 → 跑完所有 Filter → 交回 `Session`」，被丢弃的重复项让后面的匹配补位、而不是让窗口变短。切页在 `Session` 里做：它保存整个窗口与页码，把第 `page` 页（`window[page*page_size .. ][0..page_size]`）放进 `EngineResponse.candidates`，`PageUp`/`PageDown` 移动页码并夹到首尾页；编码变化即复位到第 0 页。焦点 `focus` 与页码一同切页：新页从第 1 项开始。响应同时给出 1 起的 `page`、总页数 `page_count`（无候选时均为 0）与 `focus`，外壳据此画页码、高亮焦点并处理鼠标翻页。页码与焦点是打字状态，归 `Session`（Fat Core），外壳只渲染当前页。
- 整句方案下，切页后再按当前页首选候选生成每个候选的 `spans`，并按焦点候选的 `code` 生成 `code_line`（§2.2）；翻页把焦点复位到新页第 1 项，因此码串分段跟随焦点，词表方案不做差异标色。

## 5. 词库检索 (`Dictionary`)
- 支持两种码表格式，按首个数据行的列数自动判别（2 列 → 方案码表，3 列 → 带权重 TSV）；`#` 开头的行是注释（真实方案码表以 `#name=`/`#describe=`/`#author=` 元数据块开头），空行忽略：
  - **方案码表** `词组\t编码`：真实方案码表放在 `data/schemes/` 下，默认方案是琉璃v1（`data/schemes/liuli_v1/liuli_table.txt`）。此类码表不带字、词频率，文件本身严格按字典序排序（编码短者在前，同长按字节序，同码保持文件序），检索排名直接沿用该顺序；解析器接受 `a-z` 与数字两种字符，琉璃v1 的码只含 `a-z`——原先 23 条含 `2` 的标点码在「数字=选词」的按键模型（§3）下无键可录入，已从码表删除，所以这个限制当前只属于解析器。
  - **带权重 TSV** `编码\t词组\t权重`：测试夹具 `data/xingma_sample.tsv` 专用；编码限 `a-z`，命中组内按权重从高到低稳定排序。
- 支持**前缀匹配**（两种格式一致）：例如输入 `a`，不仅匹配编码精确为 `a` 的词（`comment` 为空），还应匹配 `aa`, `ad` 等以 `a` 开头的词（此时 `comment` 设为剩余编码如 `~a`, `~d`）；精确匹配优先，组内排序按上述格式各自的规则，再按检索预算（`FETCH_CANDIDATES`）截断。

### 5.1 方案目录与元数据 (`scheme`)
`data/schemes/` 下每个方案一个文件夹（如 `liuli_v1`），内含 `metadata.toml` 与 `*.txt` 码表（按字母序第一个 `*.txt` 即该方案的码表）。双拼方案（`type = 1`，随包 `flypy` 小鹤双拼、`zrmpy` 自然码双拼）的文件夹里没有码表，放的是拼写映射 `shuangpin.toml`（§8.5）。`metadata.toml` 是平铺 TOML 键值（琉璃v1 已提供），键值语义：

| 键 | 类型 | 含义 | 面板可改 |
| --- | --- | --- | --- |
| `name` | 字符串 | 方案码表名称（空白时取文件夹名），供「方案码表」选框显示 | 否（只读） |
| `describe` | 字符串 | 方案描述 | 否（只读） |
| `author` | 字符串 | 作者 | 否（只读） |
| `type` | 0/1/2/3 | 编码类型：0 全拼 / 1 双拼 / 2 形码 / 3 形码整句，即 `Config.code_type`，供「编码类型」只读展示 | 否（只读） |
| `max_code` | 整数 | 码表最大码长，即 `Config.max_code_len` | 是 |
| `auto_commit` | 布尔 | 候选唯一且码长达标时自动上屏 | 是 |
| `auto_commit_length` | 整数 | 自动上屏所需码长，`auto_commit` 关闭时无效 | 是 |
| `commit_next_code` | 整数 | 顶码提交的码位 N，0 为关闭 | 是 |
| `ascii_punct` | 0/1 | 标点输出：0 英文标点 / 1 中文标点，即 `Config.ascii_punct` | 是 |
| `user_ngram` | 布尔 | 学习用户上屏文字并让用户模型参与候选重排，即 `Config.user_ngram`（§7.7）；随包方案里 琉璃v1 为 `false`、琉璃整句与全拼为 `true` | 否（只读） |

- 表里的值是方案的**默认设置**：选中方案（含每次启动）时引擎配置整体替换为方案默认值，此后用户在设置面板修改（`type` 除外：编码类型由方案决定，面板只读跟随）；切换方案时再按新方案的元数据重载默认值（`page_size`、`english_punct_after_alnum`、`semicolon_quote_select`、`show_code_in_window`、`vertical_candidates`、`shuangpin_preedit_pinyin`、`auto_space` 七项不由方案定义，跨方案保留用户设置）。
- 向前兼容：未知键忽略、缺键取内置默认、越界值经 `Config::sanitized()` 钳位，之后扩展新键不影响旧引擎加载。
- `scan_schemes(dir)` 按文件夹名排序扫描，目录不可读返回空表；缺 `metadata.toml` 的普通子文件夹不算方案，单个文件夹坏了记 stderr 跳过，不拖累其余。`load_scheme(dir)` 读取单个文件夹；双拼文件夹缺 `shuangpin.toml` 时报 `MissingSpellingMap`，同样被扫描跳过、不可选中（§6）。对外壳的接口见 §6。

### 5.2 `.hdict` 容器（`hdict`，§8.1）

拼音词表以 `.hdict` 容器随包分发：64 字节小端头 + 单个负载块（raw deflate，负载是
`候选\t连写全拼[\t词频]` 的 UTF-8 行流）。`hdict::load` 校验 magic（`HDCT`）、版本、
codec、声明长度与头部 CRC 后解压；负载 CRC 只做全量扫描、不进载入路径。方案目录里
`*.txt` 与 `*.hdict` 都被认作码表，同目录时 `*.txt` 优先（§5.1），`Dictionary::load`
原样读文件，拼音词表由 `PinyinLexicon::load` 经 `hdict::load_table_text` 解压。

### 5.3 用户数据目录 (`paths`)

- 每个用户有自己的数据目录，**目录结构与仓库 `data/` 一致**：合法方案目录在
  `<数据目录>/schemes/<名字>`（与随应用打包的 `data/schemes/` 并列），整句 `.hng`
  模型与 4-gram 重排增量表 `.h4d` 放在 `<数据目录>/sentence-ngram.hng` 与
  `<数据目录>/sentence-delta4.h4d`。两个模型文件托管在魔搭社区
  （`https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram`），体积较大、
  不入库、不随安装包复制，用户数据目录是其正式部署位置。
- 学到的用户模型放在 `<数据目录>/userNgram/user.hng`（`paths::user_ngram_path`，
  目录由 `ensure_user_ngram_dir` 按需创建；§7.7）。它与整句模型同格式、分文件，
  按用户共用：换方案不换数据，方案的 `user_ngram` 只决定用不用。
- 打字统计放在 `<数据目录>/statistics/typing.json`（`paths::typing_stats_path`，
  目录由 `ensure_statistics_dir` 按需创建；§9）。
- 数据目录解析（`hime-core::paths` 是唯一来源，引擎 / CLI / 外壳 / 测试共用），按
  下列顺序取第一个非空值；空字符串视作未设置：
  1. 进程级覆盖（`paths::set_config_dir_override` / `hime_set_data_dir`，供 Android 等无读写 `$HOME` 且不便调用 `setenv` 的移动外壳使用）；
  2. `HIME_CONFIG_HOME`：直接使用，它本身就指向数据目录；
  3. `XDG_CONFIG_HOME`：追加 `hime` 子目录；
  4. `HOME`：取 `$HOME/.config/hime`。
- macOS 不设 XDG 变量，因此落在 `~/.config/hime`（方案目录 `~/.config/hime/schemes`，
  模型 `~/.config/hime/sentence-ngram.hng`）。三者皆未设置时无数据目录，相关取值
  函数返回空。
- 对外 API：`config_dir()`、`schemes_dir()`、`model_path()`、`delta4_path()`
  （无论文件是否存在都返回路径，只用于定位；真正找可读模型仍走
  `ngram::find_model_path()` 与 `delta4::find_delta4_path()`）、
  `ensure_config_layout()`（按需创建数据目录与 `schemes` 子目录并返回数据目录，
  绝不创建模型文件，无位置可解析时返回 `NotFound`）。

## 6. C-ABI 接口定义 (`hime-ffi`)
头文件 `hime.h` 需暴露以下函数（跟打的 `hime_practice` / `hime_practice_save`
见 §10.6，整句测评的 `hime_eval_status` / `hime_eval_run` / `hime_eval_export`
见 §11.5）：
```c
#include <stdint.h>
#include <stdbool.h>

// 初始化全局引擎与词库，传入 TSV 词库文件的绝对路径
bool hime_init(const char* dict_path);

// 创建/销毁会话 ID (使用全局 Mutex<HashMap<u64, Session>> 管理)
uint64_t hime_create_session(void);
void hime_destroy_session(uint64_t session_id);

// 处理按键，返回 EngineResponse 序列化后的 JSON 字符串指针（需调用方释放）
char* hime_process_key(uint64_t session_id, uint32_t key_code, uint32_t modifiers);

// 同步宿主光标前的一个字符上下文（scalar 为 Unicode 码位，0 表示清空）；组字、反查或暂存待纠正标点期间忽略
void hime_set_context_char(uint64_t session_id, uint32_t scalar);

// 读取当前引擎配置为 JSON（键见 §2.3），hime_init 前返回默认值（需调用方释放）
char* hime_get_config(void);

// 应用 JSON 形式的配置：缺失字段取默认值、越界值钳位，对现有会话与之后
// 创建的会话都生效；null/非法 JSON 返回 false，已存储的配置保持不变
bool hime_set_config(const char* json);

// 扫描 dir（data/schemes 布局）下的方案，按文件夹名排序返回 JSON 数组
// （需调用方释放）；每条目含 dir/path/table/spelling 与 metadata 平铺字段
// （§5.1；双拼方案的 table 为 null，spelling 指向其 shuangpin.toml）。
// 目录不可读返回 "[]"，可随时调用（不要求引擎已初始化）
char* hime_scan_schemes(const char* dir);

// 选中 scheme_dir（scan 条目里的 path）：按方案 type 决定候选来源——形码整句
// (type 3) 用 n-gram 模型 + 方案表构建整句引擎，双拼（type 1）用该目录的
// shuangpin.toml 加共享全拼表建双拼会话（§8.5），其余把方案码表作为词库；其
// metadata 值整体替换引擎配置（切换方案即重载方案默认值，page_size、
// english_punct_after_alnum、semicolon_quote_select、show_code_in_window、
// vertical_candidates、shuangpin_preedit_pinyin、auto_space 保留）。
// 现有会话保持 id、按新来源原地重建并丢弃进行中的编码（词库↔整句可互切）；
// 引擎未初始化则初始化。整句方案缺 .hng 模型、双拼方案缺 shuangpin.toml 或
// schemes 目录下找不到可读的全拼表时返回 false 且引擎不变。
// 非法路径或加载失败返回 false，引擎保持不变
bool hime_select_scheme(const char* scheme_dir);

// 返回用户方案目录 <数据目录>/schemes（§5.3）的 NUL 结尾路径字符串（需调用方
// 释放），无数据目录可解析时返回 NULL。纯路径查询，hime_init 前可用
char* hime_schemes_dir(void);

// 按需创建用户数据目录与 schemes 子目录（绝不创建模型文件，§5.3），返回是否
// 就绪；外壳启动与「重新载入」时调用
bool hime_ensure_data_dir(void);

// 线程安全地设置/清除进程级用户数据目录覆盖（NULL 或空串恢复环境变量解析），
// 供 Android 等移动外壳指向应用私有目录（<filesDir>/hime）
bool hime_set_data_dir(const char* path);

// 设置/清除进程级内置资源根目录（<dir>/schemes、<dir>/shuangpin、<dir>/corpus），
// 令用户目录自定义方案仍可定位内置全拼与双拼共享表
bool hime_set_bundled_dir(const char* path);

// 确保全拼码表旁存在与指纹匹配的 `.hidx` 索引，缺失或过期时原子构建；供精简 APK
// 在端侧首次启动后台一次性生成 mmap 索引
bool hime_ensure_pinyin_index(const char* table_path);

// 指定整句引擎唯一使用的 .hng 模型文件（面板「模型」页），进程级覆盖，优先级
// 高于 §7.1 的定位顺序且不回退；传 NULL 或空串清除覆盖、回到自动查找。运行中
// 的引擎保留已映射的模型，新路径在下一次 hime_select_scheme 时生效。非法 UTF-8
// 或 path 不是已存在文件时返回 false，已存覆盖不变
bool hime_set_model_path(const char* path);

// 为面板「模型」页描述整句 n-gram 模型，返回 JSON（需调用方释放）：
// {"online":bool,"override_path":…,"default_path":…,"path":…,"error":…,
//  "modified_secs":…,"info":{…}|null}。online 表示当前引擎正用模型解码（已选
// 中形码整句方案）；override_path/default_path 对应 hime_set_model_path 与
// <数据目录>/sentence-ngram.hng；path/error/modified_secs/info 描述引擎已加载
// 的文件（离线时为定位顺序当前会命中的文件），info 为 §7.1 头字段
// （format、header_version、order、vocab、hot_limit、bi_rows、tri_rows、
// code_bits、code_range_oct、file_bytes、build_id、meta），无文件可载时为
// null 并给 error。hime_init 前可用（online 为 false）
char* hime_model_status(void);

// 返回官方魔搭模型清单与本地安装状态（sentence-ngram.hng 与 sentence-delta4.h4d）
// 的 JSON（需调用方释放）：{"repo_url":…,"data_dir":…,"all_installed":bool,
// "core_installed":bool,"any_installed":bool,"any_missing":bool,"missing_count":n,
// "total_bytes":n,"missing_bytes":n,"assets":[{"id","name","file_name",
// "description","download_url","expected_bytes","sha256","required","target_path",
// "installed_path","in_data_dir","installed","file_bytes","error"}]}。
// 纯本地探测与头校验，不发起网络请求；hime_init 前可用
char* hime_models_status(void);

// 校验并导入单个模型文件（.hng / .h4d）或含模型文件的目录至 <数据目录>：
// json 为 {"path":"…","move_file":false,"expected_id":null}（后两项可选）。
// 魔数与头校验通过后原子落盘为标准文件名；导入 .hng 时自动清除旧 override，
// 导入 .h4d 时自动重置 delta4 映射缓存。返回
// {"ok":bool,"error":string|null,"imported":[{"id","file_name","target_path","file_bytes"}]}
// （需调用方释放）
char* hime_import_model(const char* json);

// 从 <数据目录> 移除指定模型（"sentence_ngram" / "sentence_delta4"）或全部模型
// （NULL / "" / "all"），同步清除 override 与 delta4 缓存，返回
// {"ok":bool,"error":string|null,"removed":[…]}（需调用方释放）
char* hime_remove_model(const char* id);

// 为面板「整句重排」页（§7.3/§7.7）描述整句重排资产，返回 JSON（需调用方
// 释放）：{"delta4":{"enabled":bool,"path":…,"loaded":bool,"error":…,
// "info":{"vocab","entries","bytes","beta"}|null},
// "word_edges":{"active":bool,"entries":n,"word_edges":n,
// "from_sidecar":bool,"has_association":bool,"max_code_length":n,
// "source":…}|null,"cache_lm":{"active":bool,"enabled":bool,"window":n,
// "max_tracked":n,"bonus":f64,"characters":n,"total":n,
// "top":[{"char","count"}]}}。delta4 描述字符 4-gram delta 表（首次整句解码时
// 才惰性映射，故新进程 loaded 可为 false；HIME_DELTA4=none 时 enabled 为
// false）。word_edges 是所选方案的整句词边图，没有整句阶段的方案为 null。
// cache_lm 是会话字符缓存，恒在；active 表示所选方案的会话持有缓存，characters/
// total/top 描述最新会话的活字符窗口。hime_init 前可用
char* hime_rerank_status(void);

// 为面板「用户模型」页（§7.7）描述学到的用户模型，返回 JSON（需调用方
// 释放）：{"active":bool,"path":…,"folder":…,"info":{…}|null}。active 表示
// 当前方案声明 user_ngram 并已装载句柄（正在学习、正在参与排序）；
// path 为 <数据目录>/userNgram/user.hng，folder 是其目录；info 含
// format/storage/exists/file_bytes/modified_secs/unigrams/bigrams/trigrams/
// vocab/unigram_total/built_unixtime 与读盘失败时的 error。
// hime_init 前可用（active 为 false）
char* hime_user_ngram_status(void);

// 查询用户模型的一张表，返回 JSON（需调用方释放）。json 为
// {"scope":"char"|"bigram"|"trigram","query":子串,"limit":n,"offset":n}，
// 缺省为字符表、不过滤、100 行、无偏移；返回
// {"scope":…,"total":命中行数,"entries":[{"scope","key","prev2","prev",
//  "text","count","total"}],"info":{…}}，每行 total 是该语境自己的总量。
// null / 非法 JSON / 序列化失败返回 NULL
char* hime_user_ngram_query(const char* json);

// 对用户模型执行一次编辑并立即落盘，json 为
// {"action":"add"|"set"|"delete"|"clear","scope":…,"prev2":字符,
//  "prev":字符,"text":字符,"count":n}：add 累加（0 视作 1），set 覆盖
// （0 即删除），delete 删行，clear 清空整份模型并解除坏文件的写入封锁。
// 非法 JSON、text 不是单个可存字符、模型文件不可读时返回 false
bool hime_user_ngram_edit(const char* json);

// 按需创建 userNgram 目录并返回模型路径（需调用方释放）；模型文件在首次
// 保存时出现。无数据目录可解析时返回 NULL
char* hime_user_ngram_ensure_dir(void);

// 立即保存用户模型（打字中按 15 秒节流；会话结束 / 退出前调用）。
// 文件不可读而无法写入时返回 false
bool hime_user_ngram_save(void);

// 描述打字统计（§9），返回 JSON（需调用方释放）：{"path","exists",
//  "file_bytes","modified_secs","active_scheme","error","first_day",
//  "chars":{"total","today","week","month","year"},
//  "speed":{"runs","chars","keys","millis","chars_per_min","keys_per_sec",
//           "code_length"},
//  "first_choice":{"selections","preferred","rate"},
//  "keyboard":{"scheme","total","left","right","thumb","balance","keys":{…},
//              "fingers":[{"id","name","hand","count"}]},
//  "keyboards":[…每个方案一份…],
//  "days":[{"date":"YYYY-MM-DD","chars":n}]}。读的是内存中的实时计数，
// 未落盘的打字也计入；没有数据目录时 path 为空、计数为零。hime_init 前可用
char* hime_typing_stats(void);

// 按需创建 statistics 目录并返回统计文件路径（需调用方释放），无数据目录
// 可解析时返回 NULL。文件在首次保存时出现
char* hime_typing_ensure_dir(void);

// 立即保存打字统计（打字中按 15 秒节流；首选项窗口关闭、应用退出前调用）。
// 全部落盘返回 true
bool hime_typing_save(void);

// 释放 Rust 分配的 C 字符串（hime_process_key / hime_get_config /
// hime_scan_schemes / hime_schemes_dir / hime_model_status /
// hime_rerank_status / hime_user_ngram_status / hime_user_ngram_query /
// hime_user_ngram_ensure_dir / hime_typing_stats / hime_typing_ensure_dir 均用它）
void hime_free_string(char* ptr);
```

## 7. 形码整句（whole-sentence, `ngram` + `sentence`）

形码整句是 `code_type = 3`（`CodeType::XingmaSentence`）的编码类型：长编码不再
逐词查表，而是把整段键流解码成**整句**候选——解码器把键流切成词（词图），由
字级 n-gram 模型给候选链打分，beam search 选出得分最高的整句。它和词库检索
一样全部实现于 `hime-core`，外壳仍只转发按键、按 `EngineResponse` 渲染（
AGENTS.md §1）。`code_type` 随方案固定（§2.3、§5.1，面板只读），整句方案即
`data/schemes/liuli_v1_sentence`。

### 7.1 n-gram 模型（`ngram`，HFNGMF v1 / `.hng`）

- 零拷贝 mmap 的字级三 gram 插值语言模型：magic `HFNGMF01`，256 字节头 + 13
  段，按词表 id 排名做热/冷分桶。一元表、每行的 λ 与定标因子都是 BF16；后继质量
  按头里的 `code_bits` 存——`8` 是每行按 log 定标的整数码（`mass = scale ·
  2^(-q·code_range/255)`，`code_range` 是动态范围的倍频程数），`16` 是直接存 BF16
  绝对质量。低于 `floor_oct` 倍频程的后继在构建期剪掉。读取与打分移植自该模型自带
  的可执行校验脚本，逐位一致（在报告精度上）。打分在 f64 上做三级插值：
  `P1 = uni`、`P2 = s2 + λ2·P1`、`P3 = s3 + λ3·P2`、`logp = ln(max(P3, 1e-300))`。
  BOS / EOS 控制码点为 `CP_BOS = 0x0002`、`CP_EOS = 0x0003`。
- `NgramModel::load` 仅做 open + mmap + 头校验即就绪（无逐进程反序列化拷贝），
  查表为直接索引；`Mmap` 是 `Send + Sync`，故 `Arc<NgramModel>` 可服务所有线程。
- 模型文件 `data/sentence-ngram.hng` 约 527 MB（552667712 字节：`vocab = 20003`、
  `hot_limit = 1024`、`code_bits = 8`、`code_range = floor_oct = 24`、二元行 19366、
  三元行 7618013、三元后继 134689249 条，热区 243.9 MB），体积大、按路径加载、不入库，
  部署时放在用户数据目录 `~/.config/hime/sentence-ngram.hng`（见 §5.3）。定位顺序封装
  在 `ngram::find_model_path()`，引擎 / CLI / 测试共用，命中第一个可读文件：
  面板指定路径 `ngram::set_model_override(Some(path))`（进程级，权威、不再回退，
  经 `hime_set_model_path` 设置，见 §6）→ `HIME_SENTENCE_MODEL` 环境变量 →
  用户数据目录 `~/.config/hime/sentence-ngram.hng` → 仓库 `data/sentence-ngram.hng`
  → 相对路径。`ngram::probe_model()` 按同一顺序做只读探测并解析头字段（`ModelInfo`），
  供 §6 的 `hime_model_status` 展示；展示的模型路径做词典式归一（折叠 `.` 与 `..`
  段，符号链接原样保留）。
- **现网模型的来历**：由参考实现 `Fire/tools/ngram/hng_train` 在 CES 清洗语料的
  **全量** train 分片（`CES/corpus/out/train` 十个文件，30972202335 字节、
  1100690980 行、9086406453 个汉字）上训练，参数
  `--min-tri-count 2 --min-bi-count 1 --discount 1.0 --hot-limit 1024 --code-bits 8
  --code-range 24`，`--max-vocab` 取默认 20000，于是词表 = 20000 字 + UNK/BOS/EOS，
  即上面那个 `vocab = 20003`——规模由词表上限决定，与语料覆盖无关。训练耗时 797 s、
  峰值内存 42.9 GB（14 线程）。产物过 `verify_hng.py --full` 全文件校验；头字段与
  三条探针的逐字 `logp` 由 `ngram` 单测钉死，等于把 Python 校验脚本当作读取端的
  黄金参考。CES 留出集（`corpus/out/eval/holdout.txt`）三元困惑度 53.468。
- **换模型的实测收益**（同一 `hime-cli eval --all`、同一语料，只换模型，见 §11）：
  简码整句 `liuli_v1` 首选率 98.66% → 98.94%，`tiger_sentence` 98.55% → 98.96%，
  `liuli_v2_sentence` 98.41% → 98.95%，全拼 46.64% → 50.75%（top-10 49.41% →
  53.50%）。上一版模型只吃了每个分片的前 400 MiB（合计 4194304000 字节，train 的
  13.5%），是 2026-11-11 HFNGMF 格式迁移
  A/B 的采样产物。语料之外的方向也量过：同语料改 `--code-bits 16`（BF16 绝对质量）
  反而更差（留出困惑度 57.642 → 59.315），原因是 16 位下每行各后继独立取整，
  `Σm̂` 可能超过 1，读取端钳到 1 后 λ 归零、退避质量消失；`--code-range 32` 与
  更宽的精度选项对首选率的影响在小数点后第二位。结论是**加数据有效，加精度无效**。
- **代价**：mmap 是惰性的，`load` 仍然只做 open + 头校验；文件与热区变大只会让常驻
  页数变多。全量整句测评（14 线程）峰值 RSS 由 0.75 GB 升到 1.12 GB，多出的 362 MB
  就是模型里被真正读到的那部分；单方案全量整句测评墙钟基本没动（5.5 s ↔ 5.4 s）。
  全拼整句解码查的上下文多得多，同一测评的耗时由 54.6 s 升到 70.4 s（+29%）。

### 7.2 词图（`sentence::lexicon`）

整句码表（`候选\t编码`，与方案码表同格式，可选第三列频率，`#`/空行忽略）读成
`编码 → 带名次的边`：名次取该编码下的文件序（1 起），不叠加用户词。同时记录
出现的码长集合、每个编码的所有真前缀，以及 `optimal_single` 标志（某单字用了
它的**最短**编码，只可能落在多键码上；同长多码只认先出现的那条，与参考实现对齐）。
只收纯 ASCII 字母编码，编码里的选名次记号（`;` / `'` / 数字）由解码器单独解析。

### 7.3 beam 解码（`sentence::decoder`）

逐位置 beam：同一文本的状态按 log-sum-exp 合并概率质量，保留的代表按（更小
max-rank、更高分、更少边）择定；每个位置先按文本去重、再按码长对应的 beam 宽
截断（`select_exact_top` 精确取前 N），然后才向外扩展。候选一律补 EOS 转移
打分后再排序，输出附 ␣ 连接的码分段串。

排序分两类，这是「码表内条目不重排」的落点（§7.7）：

- **码表条目**：键流恰好命中一条词图边（整段单边），无论这条边是单字还是多字
  （`f` → 一 / “ / 一定要），都保持词库序，默认模型与用户模型都不重排。
- **生成整句**：用户用多条表内条目拼出的路径按分数竞争，两个模型都参与（默认
  n-gram 与用户 n-gram 在概率空间混合）。码表条目恒排在生成整句之前。

`SentenceDecoder::decode(model, lexicon, raw_code, context, allow_duplicate_single)`
与 `decode_with_user(..., user, ...)` 是纯函数（`context` 仅作模型历史，`user` 为
可选的用户模型），其中 `Rc` 引用图与 `Cell` 仅在单次调用内存在，调用结束即释放，
引擎仍 `Send + Sync`。`allow_duplicate_single`（单字重码组句）默认开启。

延迟项（与参考实现中无学习 / 用户数据时等价关闭，均为无数据时归零的附加分项）：
学习通道 A/C1、Aho-Corasick 加权词补充、按会话增量 lattice（纯延迟优化，
此处每次全量重建）、拼音。通道 B（用户 n-gram）已移植，见 §7.7。概率提前上屏
（参考实现的 early-commit）已移植到 `sentence::auto_commit`，见 §7.6；解码器为它
额外暴露 `decode_with_evidence`，返回各候选的路径分段与每个前缀的后验份额等证据
（解码候选输出不变）。

### 7.4 引擎门面与状态机

- `SentenceEngine` 持有模型 + 词图，`load(model_path, table_path)` 构建，提供
  无状态 `decode(code, context)`（沿用默认 单字重码组句 开启），整体以 `Arc`
  跨会话共享。`SentenceTranslator` 把引擎适配为 `Translator`，整句候选因此接入
  既有检索管线（`Pipeline::sentence`，无需去重——解码本就一文本一候选）；整段
  编码已被消费，候选不带 `~剩余码` 注释。解码器给出的 `segmented`（空格连接的
  编码切分）放进 `Candidate.code`；`Session` 切页后按焦点候选的 `code` 生成
  `code_line`，并按本页首选候选给每个候选生成 `spans`（§2.2），外壳无需再做分段
  或比对。
- 状态机（§3）：`code_type = 形码整句` 时字母只受解码器上限约束——不按
  `max_code_len` 截断、也不触发 `commit_next_code` 顶码提交，再按一个字母是延长
  整句。上限随自动上屏开关二选一：关闭时取手动上限 `MAX_RAW_LENGTH = 256`（手动
  逐键打完整句），开启时取更紧的 `AUTO_COMMIT_MAX_RAW_LENGTH = 64`，让近顶回退能在
  键流泄漏前提交成熟前缀（见 §7.6）。因此 `max_code`、`auto_commit_length`、
  `commit_next_code` 三个键在整句下都是无效配置——macOS 面板在 `type = 3` 时置灰
  这三行（`auto_commit` 保留可编辑，作为整句自动上屏开关）。其余键义不变（空格选
  首条 / 数字选备选 / 退格删码 / Esc 丢弃 / 回车提交原始码）。
  `Session::sentence(engine, config)` 装配整句会话并强制 `code_type = 形码整句`，
  分页、数字、空格据此列出并提交整句。

### 7.5 经外壳接入

- **模型清单与热重载（`models` + `delta4`）**：`hime-core::models` 维护魔搭社区仓库
  （`https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram`）中两份官方模型
  （`sentence-ngram.hng` 552,667,712 B 与 `sentence-delta4.h4d` 118,168,216 B）的
  唯一元数据清单、`models_status()` 本地探测与头校验、`import_model_path()` 原子导入
  （按魔数 `HFNGMF01` / `HMD4G02\0` 自动识别，拒绝损坏文件与 `user.hng`；支持单文件
  复制、下载暂存文件移动及目录批量扫描）以及 `remove_installed_models()` 移除逻辑。
  `hime-core` 本身不发起任何网络请求，HTTPS 下载由平台外壳完成。`delta4::shared()`
  采用 `Mutex` 按路径缓存映射并暴露 `delta4::reset_cache()`，确保首次启动无模型时
  在线下载或离线导入 `.h4d` 后，无需重启进程即可在下一次方案重载时立即生效。
- FFI（§6）：`hime_select_scheme` 按方案 `type` 选来源——3 走
  `SentenceEngine::load(模型, 方案表)`，其余按词表；模型缺失时选择整句方案返回
  `false` 且引擎不变。切换方案按新来源原地重建所有活动会话（保留 id、丢弃输入
  中的编码），词库与整句模式可互相切换。
- CLI：`cargo run -p hime-cli -- --sentence [整句表]` 进入整句模式逐键调试；
  `hime-cli models` 查看本地模型安装状态与魔搭仓库地址，`hime-cli import-model
  <文件或目录>...` 支持命令行离线校验导入至用户数据目录。
- 平台外壳（macOS / Android）：模型文件不随安装包打包。首次使用时若 `hime_models_status`
  检测到用户数据目录缺少模型文件，外壳会自动弹出首次模型配置引导，提供两条路径：
  ① **在线下载全部模型**（从魔搭社区直接下载到用户数据目录，显示实时进度与速率、
  校验服务端 SHA-256 与二进制格式头并原子落盘后自动重载引擎）；
  ② **离线导入模型**（选择本地已下载的 `.hng` / `.h4d` 文件或目录，校验复制到用户
  数据目录并自动重载引擎）。macOS 面板「模型」页与 Android「首页 / 高级」页亦随时
  提供模型管理入口（详见 `SPEC_MACOS.md` §5 与 `SPEC_ANDROID.md` §2/§4）。

### 7.6 整句自动上屏（`sentence::auto_commit`，`Config.auto_commit`）

整句候选管线（§7.3）本身无状态：给一个编码返回一个排序候选列表。"在用户按空格
之前就把整句上屏"是跨按键的会话级决策，故其状态放在 `Session` 内的
`SentenceAutoCommit`（胖核心，AGENTS §1）：外壳仍只转发按键并按
`EngineResponse` 刷新。整套逻辑由 `Config.auto_commit` 开关门控——关闭时
`key_pressed` 每键清空证据直接返回不上屏，整句行为与 §7.4 完全一致；唯一候选的
码表自动上屏规则（§3）也只在非整句会话生效，整句会话改走下述算法。移植自参考实现
`SentenceEngine` 的两条机制：

- **概率提前上屏**（`try_early_commit`）：每键重解整段编码，度量各"止于闭合原始
  边界的文本前缀"承载的整句后验份额。一个前缀连续多代稳定持有高份额即"成熟"，
  成熟即上屏、未消费的键尾留在组字区继续打字。门控：前 `FIRST_KEYS_IMMUNITY = 4`
  键永不计证据；beam 去重截断（`confidence_truncated`）使本代证据作废，唯接近上限
  时例外——近顶回退（`near_cap_last_resort`）按最深闭合边界吐字，使键不泄漏。阈值：
  份额 `EARLY_COMMIT_MINIMUM_SHARE = 0.995`（近顶放宽到 `NEAR_CAP_MINIMUM_SHARE =
  0.9`）、闭合边界 `EARLY_COMMIT_CLOSED_BOUNDARY_SHARE`、成熟需连续
  `EARLY_COMMIT_REQUIRED_EVIDENCE = 3` 代或 `EARLY_COMMIT_REQUIRED_STRONG = 2` 次强
  确认；低置信或合并未完成尾的"中性代"只保留既有 tracker、不计代（容忍
  `EARLY_COMMIT_MAXIMUM_NEUTRAL_GAP = 3`）。每次提前上屏保留
  `EARLY_COMMIT_RETAINED_RAW_LENGTH = 3` 键尾，故提交文本恒为整句的前缀、尾字留给
  手动上屏。
- **空码上屏**（`try_empty_code_commit`）：上一码可完整解码，但新字母使剩余尾段无法
  被任何词图边覆盖、且末段不再是合法码前缀时，提交上一码的首候选，保留新字母作为
  新码起点。

会话挂起与复位对齐参考实现：翻页 / 候选焦点移动 → `suspend`（本条整句内挂起自动上屏
并清空证据）；退格 → `evidence_invalidated`（仅作废证据、会话保留，继续敲可重新
积累）；空格 / 数字 / Esc / 回车等消费整码 → `reset`（清空全部状态，仅保留已上屏
片段作跨提交左上下文，供下一条整句打分）。解码用的左上下文取最近至多两条已上屏
片段（`context_text`）；候选展示管线仍用空上下文，二者差异由 ≥0.995 份额、闭合边界
与 `prefix_belongs_to_visible` 约束兜住。参考实现的 supplement（加权词）通道延后，故
`acceptedTop` 守卫恒成立，已并入上文。

### 7.7 用户模型（`user_ngram`，`userNgram/user.hng`）

`metadata.toml` 的 `user_ngram`（→ `Config.user_ngram`）为 `true` 的方案学习用户的
上屏历史，并把学到的字级 n-gram 与默认整句模型一起用于候选重排。随包的三个方案
里，琉璃v1（纯查表）为 `false`，琉璃整句与全拼为 `true`。

**文件与格式**（`core::user_ngram`）

- 一个用户一份数据：`<数据目录>/userNgram/user.hng`（`paths::user_ngram_path`）。
  与整句模型共用 HFNGMF v1 容器（§7.1）与 mmap 读取形态，但**行质量字段存的是
  计数**、`λ` 存语境总量，`meta` 声明 `"hime-kind":"user-ngram"`、
  `"storage":"counts"`。两个读取器互相拒收：整句模型读到 user 文件报错，用户模型
  读到整句文件也报错，所以两份文件不会被混用。
- 词表 id 0/1/2 仍是 UNK/BOS/EOS；其后按一元计数降序排。只收 BMP 内可打印字符，
  含至少一个汉字的文本才学习（标点、英文、纯数字不记），超出 BMP 的字符跳过。
- 只写冷区（热区上限 H = 3，二元/三元行都在 `bi_rows_cold` / `tri_rows_cold`），
  但热 × 热三元矩阵照填，标准读取器按同一格式读得出来。容量上限：一元 2 万、
  二元 20 万、三元 40 万，超出按计数从低到高淘汰并同步语境总量。
- **跨会话隔离**：每个会话从 BOS 起链，上下文只取本会话已上屏文本的末两字；新会话
  的首字永远接 BOS，上一个会话的末字不会成为下一个会话首字的语境。同一会话内的
  多次上屏照常串成一条链。
- 保存是替换式写入（临时文件 + rename），打字中按 15 秒节流（`save_if_due`），
  会话结束 / 方案切换 / 面板「立即保存」走 `flush` / `save`。文件读不出来时
  （损坏或外来格式）**停止写入**并保留用户原文件，直到面板显式「清空」重建。

**打分**（概率空间插值，移植自参考实现 `blendedLogp`）

```text
α             = min(0.35, T(prev1) / (T(prev1) + 8))
p_uni(c)      = (c(c)   + 4·p_general(c)) / (N + 4)
p_bi(c|w)     = (c(w,c) + 2·p_uni(c))     / (T(w) + 2)
p_user(c|v,w) = (c(v,w,c) + 4·p_bi(c|w))  / (T(v,w) + 4)
logp          = ln((1 − α)·e^base + α·p_user)
```

语境从未出现时整式返回 `None`，调用方原样保留默认模型的分数，因此空模型下每个
排名与没有该功能时逐位相同。学习只改**排序分**：整句解码器把学习增量从 `mass`
里剥掉，自动上屏的置信度仍按默认模型校准（§7.6）。

**谁被重排**

- 形码整句：只有用户用多条表内条目拼出的整句按混合分竞争；键流命中码表条目的
  输入（`f` → 一 / “ / 一定要）保持码表序（§7.3）。会话字符缓存（`cache_lm`）的
  字级加成同样只作用于生成整句这一尾段，绝不把码表条目（如 `m` 下的 为 / 」 /
  为什么）抬出码表序——解码器先把码表条目排在前面、生成整句排在后面，缓存重排
  只对这道分割线之后的候选生效。
- 全拼：词表单字与整句路径的每个字符分都过混合式，单音节查询（选字）因此由两个
  模型共同重排；音节词表的非单字行保持词表序。
- 其它方案（`user_ngram = false`）不学习、不混合。

**管理**（`hime_user_ngram_*`，§6；SPEC_MACOS §5）

- `query` 按表（`char` / `bigram` / `trigram`）、子串和分页列出行，每行带
  `count` 与语境总量 `total`，一次往返同时带回统计信息。
- `edit` 有 `add` / `set` / `delete` / `clear` 四个动作，改完立即落盘；`clear`
  同时解除坏文件的写入封锁。
- 首选项「高级 → 用户模型」展示状态与路径，并打开管理窗口做增删改查。

### 7.8 动态用户词库（`user_lexicon`，`userDict/user_dict.hud`，Hime-BMR）

全拼与双拼方案在 `user_ngram = true` 时同步启用词级动态用户词库（`core::user_lexicon`），
解决「渐进拼出的新词（如 `ling bai` → 灵摆）未被记录、同音多字词无法平衡个性化与内置词频」
的问题。形码与纯查表方案不受影响。

- **统一键与跨方案共享**：以规范全拼音节的 9-bit 高位在前打包键 `u128` 为索引（与
  `PinyinLexicon` 同构），全拼、小鹤双拼与自然码双拼共享同一份 `<数据目录>/userDict/user_dict.hud`
  紧凑二进制镜像（`HMUD v1`，CRC32 校验头与负载，15 秒节流原子落盘，坏文件写封锁直到 `clear`），
  容量上限 50,000 条（自动回收过期一次试探词，按留存价值淘汰并永久保留手动词）。
- **高置信自动造词与误触撤回**：
  - 仅在**同一次组字内的渐进选词**（`confirmed.len() >= 2`、2–6 字纯汉字且音节数严格对齐）时
    自动沉淀未登录词（OOV）；分开两次独立单字上屏不自动粘合，避免语流碎片污染。
  - 单步选词按动作意图加权（翻页/辅码/造词 `1.15`、次选 `1.00`、首位被动 `0.65`、短整句 `0.50`），
    并跳过 `FixedDict` 简快码与 `PinStore` 置顶项。
  - 上屏后 3 秒内在空闲态连续按满词长次 `Backspace` 时，引擎自动回滚本次学习增量（纯核心状态，
    外壳零状态）。
- **Hime-BMR 权重平衡排序**：
  - 内置先验取 `0.85 · ln(W + W0(L))`（与解码器 `BETA_LEX = 0.85` 同量纲，`W0(2)=60` 消除 OOV 断崖）；
  - 双时标混合衰减记忆（快工作记忆 200 次 / 0.5 天，慢长期记忆 15,000 次 / 90 天）配合突发阻尼与
    间隔巩固，通过置信门控 S-Log 专家 `(E/(E+θ))·α·ln(1+min(E,C)/τ)` + 同码隐式竞争项 + 左上下文
    PMI 增益联合打分；
  - **首位迟滞保护门与硬优先级红线**：未确认的一次性输入（`commits <= 1`）绝不篡夺真实内置首选；
    `PinStore`（`📌`）与 `FixedDict`（`⚡️`）始终严格高于用户词库；整句词图注入用户词边时，
    词内部字转移不重复叠加 `UserNgram`，已转正 OOV 词免受 `.hwng` 拆字 `UNK` 重罚。
- **删词与管理**：组字态 **`Ctrl+K`** 除删除用户英文词外，亦支持即时删除当前焦点用户词或重置内置词
  用户权重；C ABI 暴露 `hime_user_lexicon_{status,query,edit,ensure_dir,save}` 及对应 Android JNI 桥接。

## 8. 全拼（`pinyin`）、双拼与反查（`reverse`）

全拼是 `code_type = 0` 的方案，随包的 `data/schemes/pinyin` 已经就位：
`metadata.toml` 声明 `type = 0`、`max_code = 32`，码表 `py.hdict` 是 §8.1 的
`.hdict` 容器。它和形码一样完全落在 `hime-core` 里，外壳只转发按键、按
`EngineResponse` 渲染；反查在此基础上复用同一份拼音词表。

### 8.1 词表（`hdict` + `pinyin::lexicon`）

- `py.hdict` 的负载是 `候选\t连写全拼\t词频`（UTF-8、`\n` 分隔、词频降序写盘，文件序
  即同码重码的常用次序）。共约 99 万条，最长码 32 字母。
- `hdict::load` 只校验 magic / 版本 / codec / 声明长度与头部 CRC；负载 CRC 是全文件
  扫描，只有自检才跑，重新压缩过的表照样能载入。
- `hdict::load_table_text` 按魔数判定：`.hdict` 解压，其它文件按 UTF-8 直读，所以
  用户把明文 `py.txt` 丢进方案目录也能用。`Dictionary::load` 也走这条入口，形码
  码表同样可以用 `.hdict` 打包。
- 建索引时每条码按音节切分，把音节序号（`syllables::syllable_id`，411 个音节表内的
  1 起编号）**每音节 9 bit、高位在前**打包成一个 `u128`，得到「音节键」。下标是
  (音节键, 词) 的扁平数组，按 `(音节键, 词频降序, 行号, 词面)` 排好：查询时整数比较
  等价于音节的字典序比较，每个音节位置一次二分即可收窄。
- 一条码可能有多种音节读法（`xian` = `xian` | `xi an`），每种读法都入索引，所以
  「西安」既能被 `xian` 命中、也能被 `xi'an` 命中；行上另记「最少音节读法」用于
  展示，`ni hao xi ang` 这种更细的命中不会出现在编码行里。
- 词表行按 `(词, 码)` 去重（同一拼音同一词只留一行），`lue`/`nue` 归一化为
  `lve`/`nve`，两种 ü 写法都能命中。
- 索引构建是一次全量排序，实测随包词表 release 要 4.3 s、进程峰值驻集约 660 MB；
  落在按键路径上就是一次看得见的冻结，所以索引离线编译成 `.hidx` 容器，读表退化
  成 `open` + mmap + 头校验（实测 0 ms，常驻只有真正查到的那几页）。
- `.hidx`（magic `HIMEIDX1`，256 字节头 + 64 字节对齐的 `blob | rows | keys | slots`
  四段，段内定长记录）与 §7.1 的 `.hng` 同构：`PinyinLexicon` 是这块字节镜像的读取器，
  词面与码用字节区间引用，键表与槽表按下标二分，没有指针、没有逐进程反序列化。
  解析路径拼出的也是同一块镜像（`PinyinLexicon::parse` 直接把行写进 `Builder`），
  所以索引与解析共用全部查询代码，两者答案逐条一致。
- 头部记下源表的长度与容器 CRC（`hdict::fingerprint`：只读表头，不读负载）。对不上
  就是换了表或改了表，索引作废、退回解析。取长度与 CRC 而非 mtime，因为 `cp -R` 与
  `git checkout` 会改 mtime 而内容不变。
- `PinyinLexicon::load` 的顺序：同级同名的 `<stem>.hidx` 校验通过就用，否则读表解析
  （`PinyinLexicon::parse_file` 永远忽略索引，是 `build-index` 的输入）。校验只做
  O(1) 的头部与段长检查（扫记录等于放弃惰性分页），每条记录再各自带边界检查：
  一个损坏的索引表现为退回解析或那一条查不到，不会 panic 一次按键。
- `hime-cli build-index [py.hdict] [-o py.hidx]` 编译索引，写完立刻映射回来核对条目数
  与键、槽数才报成功；`platforms/macos/build.sh` 打包时执行它（§8.4）。第一次真正读
  表时往 stderr 打一行耗时与来源（`index` 或 `parsed table`），那是用户唯一可能感知
  的停顿。
- `pinyin::SharedPinyin` 把一份表包成「首次用到才读」，载入结果（含失败）被记住，
  所有会话共享同一份 `Arc`（§8.4）。

### 8.2 全拼会话（`Session::pinyin` / `Session::pinyin_sentence`）

- 构造：`Session::pinyin(lexicon, config)` 只有词级来源；`Session::pinyin_sentence(
  lexicon, model, config)` 额外接入字级 n-gram 模型。两者都把 `code_type` 强制为
  `Quanpin`，管线是 `Pipeline::pinyin` / `Pipeline::pinyin_sentence`
  （`PinyinTranslator` + `DedupFilter`）。
- 按键模型与形码共用 §3 的全部按键（空格、数字、`;`/`'`、翻页、方向键、标点、回车、
  退格、Esc），差异只有编码长度：全拼一条编码是一整句拼音，`Processor` 在读
  `code_type = 全拼` 时把上限换成 `pinyin::MAX_QUERY_LEN = 256`（与形码整句的手动键流
  上限 `MAX_RAW_LENGTH` 同档），既不按 `max_code_len` 截断、也不触发
  `commit_next_code` 顶码提交。`max_code_len`、`auto_commit_length`、
  `commit_next_code` 三个键在全拼下都不生效。§8.1 的 `MAX_CODE_LEN = 32` 是单条词码的
  行上限，只约束建索引时丢弃的超长行与反查查询，不参与这里的按键截断。
- 查询上限同样放开到 256：`PinyinLexicon::lookup`、`spells_in_full_pinyin` 与
  `syllables::segmentations` 的长度守卫按 `MAX_QUERY_LEN` 判定，超过它才拒绝——否则
  编码打到 32 字母之后切分与查词都会空返回。每次按键都重做切分与解码，代价随编码
  长度上升；词级阶段只枚举覆盖编码尾部若干个音节位置的词（`PREFIX_LOOKBEHIND`），
  所以很长的编码主要由整句阶段回答，没有 `.hng` 模型时段落级的编码没有候选。
- 自动上屏在全拼下不发火：拼音编码多数是更长词的前缀，唯一候选不代表用户想要的
  就是它，选择权留给空格 / 数字。
- 候选的 `code` 是音节切分（`ni hao`），`comment` 为空；`Session` 沿用 §2.2 的
  `code_line` 规则，于是 `nihao` 的显示行自动变成 `ni hao`，移动焦点时跟随该候选
  的音节切分。

#### 8.2.1 查询切分

`pinyin::syllables::segmentations` 把输入切成音节位置（DP，每个位置保留最优若干种）：

- 完整音节（`kai` `fa`），按相等匹配；
- **简拼**声母（`kf` → `k` `f`，`zhg` → `zh` `g`），按前缀匹配，于是 `kf` 直达
  「开发」「开放」；
- 末尾允许一个未打完的音节前缀（`zho` → `zhong`…），按前缀匹配。

排序键为「位置数少 → 不完整位置少 → 靠前音节更长」，与参考实现一致。

#### 8.2.2 词级排序

越小越靠前：音节数差（词的最少音节数与查询位置数之差） → 码完全相等 → 覆盖的查询
字母数 → 简拼位置数 → 末位是否完整音节 → 是否与表内读法一致 → 词频 → 表内行号 →
词长 → 词面。

- 第一条即「音节数完全一致优先」：`n` 时「你」压过「你好」；`kaifa` 时「开发」压过
  「开发者」。
- 长输入还会枚举末尾至多 6 个音节位置的前缀词（`kaifazhe` → 「开发」），否则长句
  没法逐词上屏。

#### 8.2.3 整句解码（`pinyin::decoder`）

这是「表里没有的词也能打出来」的来源：

- 词图以**字母下标**为坐标（统一字节词图）：每个字节位置是一个节点，一条边是一个
  覆盖连续若干字母的表内词（`PinyinLexicon::words_under`，最多 8 音节）。因为边铺在
  **字母**而不是某一条音节切分上，一次搜索同时覆盖全部切分（`xian` 与 `xi an`、
  `fan'gan` 与 `fang'an`、`ji'ao` 与 `jiao` 互相竞争），不再枚举多条全局切分各解一遍。
- 打分是噪声信道形（SPEC §8.2）：转移分 = 字级三级插值 n-gram 的逐字链
  （`logp(prev2, prev1, 下一字)`，与形码整句同一模型、同一口径）
  + `BETA_TABLE · log P(pinyin | text)`（发射先验：一个词在其各读音总权重中的份额，
  零权异读按 `1/EMIT_GUARD` 下限降噪）
  + `BETA_LEX · log P_lex(text)`（表内词频先验，按全表正权重总和归一）
  − `GAMMA_WORD`（每词边界罚）− `0.03 · ln(ordinal)`（重码轻罚，§8.2.3 口径）。
- 同一位置、同样末两字的部分路径合并（真 Viterbi）；每条边可挂在至多
  `PREDECESSORS` 个最优前驱上（不止 1-best，前驱坍缩由此修复），合并后按
  `(prev2, prev1)` 每历史保留 `DIVERSITY` 条，再按分数留束宽（`BEAM_WIDTH = 16`）。
- 整段消耗完补 EOS 转移分，这就是「句子说完了」这一项。
- 某位置表里一个词都没有时，用该音节下最高频单字作兜底边（扣其发射/词频分，
  远低于任何真词边），句子其余部分照常解码。

于是 `huangzhao` 没有表行也能给出「皇朝」「黄昭」「黄照」：黄与照都是单字边，
整句分高于其他读法。

整句阶段对三类输入让位，避免它盖掉更好的词级答案：

1. **单个完整音节**（`xian`）：这是选字，词级单字重码就是答案；`min_query_syllables`
   少于 2 即让位；
2. **表里已能整词全拼读出的查询**（`nihao` → 你好）：解码只会掺进「你耗」「倪浩」
   这类同音噪声；
3. **非完整音节的输入**（`nih`、拼不出音节的串）：`syllables::min_query_syllables`
   为 `None`，这是词级/前缀词的事，不是句子。

整句候选占窗口最前 5 位，同文的词级候选从词表里撤掉，一页不会出现两遍同一个词。
没有 `.hng` 模型时翻译器只走词级，简拼与前缀词照常可用。

### 8.3 反查（`reverse`）

在形码与形码整句方案下，`` ` `` 打开反查：其后输入的是全拼，候选是拼音词，每条候选
的 `comment` 是**当前方案**给出的完整编码：

- 触发条件：会话带 `ReverseLookup`（`Session::with_reverse`）。全拼会话不带，所以
  `` ` `` 在全拼下仍是 §3.1 映射表里的标点键；没有拼音词表的形码会话同样不带，
  `` ` `` 也保持标点语义。
- 按键模型（`Processor::decide_reverse`）：
  - 字母：追加到查询，上限是 §8.1 的表行上限 `MAX_CODE_LEN = 32`——反查查的是一个词的
    完整拼音，长度就是一行编码，用不到 §8.2 的整句上限；
  - `` ` `` / Esc / Enter：关闭反查，不提交任何文字；
  - 空格且查询为空：上屏半个角 `` ` ``（这是中文标点下唯一能打出反引号的途径）；
  - 空格且有候选：提交焦点候选；有查询但没有候选：关闭反查、不提交；
  - 数字 / `;` / `'` / 翻页 / 方向键：与 §3 完全一致，选中的是反查候选；
  - 中文标点下的表键标点，以及任意模式下的表外符号与大写字母 `A`-`Z`：先提交焦点候选再拼接对应标点或原样 ASCII 并关闭反查，与 §3 一致；
  - 其它键：吞掉。
- 状态：标记位 `reversing` 与查询串都归 `Session`，查询串就是 `input_buffer`（不含
  `` ` ``）。于是检索、翻页、数字都与普通编码走同一套代码；`code_line` 在反查时
  前缀一个 `` ` ``（`` `ni hao ``），外壳据此就能看出当前在反查。任何提交、Esc、
  编码清空都会复位 `reversing`。
- 完整编码的取法（`Dictionary::code_for` / `SentenceLexicon::code_for`）：同一个词
  在方案表里常挂在多个码下（「你」有 `fl` / `fll` / `flll`），取**最长**的那条为
  完整码，等长时取字典序最小的一条，结果稳定。词不在方案表里时 `comment` 为空，
  候选照常列出（拼音词表远大于形码表）。
- 数据可得性：`ReverseLookup::lookup` 只读**已经在内存里**的表（`SharedPinyin::get_ready`），
  绝不等待——反查每个按键都要答一次，不能拿一次读表去堵按键路径。表还没读完时这一击
  返回空候选，读完之后的下一击就有候选（载入本身何时开始见 §8.4 的预热）。
- 关闭反查后会话回到原方案的管线，原编码不受影响；反查期间 `auto_commit` 不发火。

### 8.4 接入（`hime-ffi` / `hime-cli` / 打包）

- FFI（§6）：
  - `hime_select_scheme` 按方案 `type` 选来源：`0` → 建全拼会话（加载全拼 Moran 资产、
    独立置顶文件 `pins_pinyin.json`，按 `find_model_path` 找 `.hng` 决定整句或无模型回退并
    打印说明）；`1` → 建双拼会话（读本目录的 `shuangpin.toml`，同全拼一样载全拼表与
    Moran 资产，使用 `pins.json`，找到 `.hng` 就带整句解码，§8.5）；`3` → 整句引擎；其余 → 词表。任何方案都顺带记下拼音表位置：
    优先本方案目录（`type = 0` 自己就是拼音表），否则同一 `schemes` 目录下的
    `pinyin` 方案。
  - 全拼与双拼的候选表就是这份 `SharedPinyin`：`EngineSource::Pinyin` 带可选模型与 Moran 资产、
    `EngineSource::Shuangpin` 带拼写映射、可选模型与 Moran 资产，建会话时都向 `Engine::pinyin` 取
    `Arc<PinyinLexicon>`（OnceLock 命中后是一次原子读加一次
    `Arc` 克隆）。于是一份表在一个进程里只解析一次、只存一份，全拼、双拼与反查读同一个
    `Arc`；路径没变时连句柄都复用，切回来什么都不重读。`type = 0` 与 `type = 1` 在动引擎之前先用
    该句柄试读一次（有索引是 0 ms），读不出候选就让选择失败、引擎保持原样。这次试读
    在引擎锁之外做：`hime_select_scheme` 分三段——锁内取句柄、锁外读表、锁内装引擎，
    因为握着引擎锁读表会把其他线程的按键一起堵住。
  - 读表不在按键路径上。`SharedPinyin` 刻意分两个读者：`get()` 会等载入完成，只给
    全拼与双拼用（选方案时已经读过，实际不会再等）；`get_ready()` 永不等待，正在载入与从未
    载入都返回 `None`，反查用它。`preheat()` 起一个后台 `std::thread` 去调 `get()`
    （标准库线程，无异步运行时，SPEC §2 的 KISS 约束），已加载或正在加载的句柄不再起
    第二个线程，起线程失败也只是退回原来的惰性路径。`hime_init` 与 `hime_select_scheme`
    拿到句柄后立刻预热，所以冷启动第一次按 `` ` `` 的代价是「这一击无候选」，最多往后
    推一击，而不是冻结数秒。
  - 找不到拼音表时反查不可用，`` ` `` 回到标点语义；方案选择本身不受影响。
  - `hime_model_status` 的 `online` 在形码整句会话与带模型的 全拼会话下都为真，
    面板据此显示模型是否参与解码。
- CLI：`cargo run -p hime-cli -- --pinyin [py.hdict]` 进全拼模式，自动载入
  全拼 Moran 资产（`fixed.hdict`、独立置顶文件 `pins_pinyin.json`、`data/shuangpin/`），状态行报条目数、
  载入耗时与来源（`index` / `parsed table`），找到 `.hng` 就打开整句解码并打印实际
  路径；`cargo run -p hime-cli -- --shuangpin [方案目录]`（`-d`，默认
  `data/schemes/flypy`）进双拼模式，状态行报方案名、映射路径与共享全拼表来源，
  `:dpdisplay` 切换编码区显示原始按键还是转换后的全拼；`cargo run -p hime-cli -- build-index [py.hdict]` 编译索引（§8.1）；形码 /
  形码整句模式下自动装上反查，直接逐键验证 `` ` `` + 拼音。这两种模式在启动时就把拼音
  表读好（终端没有按键 deadline，脚本里的第一个 `` ` `` 必须能出候选），读表耗时由
  `hime-core` 打一行 stderr。
- 打包：`build.sh` 原样复制 `data/schemes` 到 `Resources/schemes`，随后对包内的
  `schemes/pinyin/py.hdict` 跑一次 `hime-cli build-index`，让 `py.hidx` 随包发布。
  索引是由表派生的构建产物，不入库。

### 8.5 魔然拼音体系：全拼（`type = 0`）与双拼（`pinyin::doublepin` + `shuangpin`）

全拼与双拼方案统一由 `shuangpin` 魔然音形引擎驱动，共享 `data/schemes/pinyin/py.hdict` 与 `data/shuangpin/`（打包到 `Resources/shuangpin/`，用户可在 `~/.config/hime/shuangpin/` 下放同名 `.txt`/`.hdict` 覆盖）。各方案目录下放 `metadata.toml`（全拼 `type = 0`、双拼 `type = 1` + `shuangpin.toml`）及各自适配的固定简快码表 `fixed.hdict`。随包的 `pinyin`（全拼）、`flypy`（小鹤双拼）与 `zrmpy`（自然码双拼）均开箱具备魔然（Moran）风格的完整音形体验。

- **全拼与双拼的关键差异与统一语义**：
  - **辅码触发**：双拼直接在双拼码后接 1–2 位自然码辅码（`YYX` / `YYXX`）；全拼音节不定长，改为**仅由反引号 `` ` `` 引导**（如 `hao`n`、`hao`nz`、`ni`rehao`nzma`、`hao`n/`），纯小写全拼串保持零误触整句 + 简拼 + 全拼高速解码。
  - **固定简快码**：`data/schemes/pinyin/fixed.hdict`（66,311 条，由自然码 `fixed.hdict` 做 `v/i/u → z/c/s` 映射并剔除全拼音节及合法音节前缀防冲突）让全拼同样支持 `d→的 ⚡️`、`wtgt→维特根斯坦 ⚡️` 等简快码与动词注入/固词切换（`Ctrl+X`）。
  - **独立置顶文件**：全拼置顶持久化在 `~/.config/hime/shuangpin/pins_pinyin.json`（`quanpin_pins_path()`），与双拼 `pins.json` 隔离以免 `hc` 与 `火车` 简拼串位，共用 `english_user.json`。
  - **组字期 `Shift+大写` 与空闲大写**：空闲态按 `Shift+A` 等支持 `S`/`U`/`N` 与英文混输（若刚上屏的 `last_char` 为大写字母如 `P`，则后续 `Shift+R` 透传以便连续输入 `PR`）；组字期按 `Shift+大写` 若当前已处于英文缓冲或拼写探针命中 `english.hdict`（如 `iPhone`、`macOS`）则继续英文，否则首选中文上屏并附带该大写字母。
  - **显示与光标**：全拼 `preedit` 保持原始全拼按键，`code_line` 显示带辅码/切分的音节（如 `ni[re] hao[nz] ma`）；`Tab` / `Shift+Tab` 按音节边界步进，`Ctrl+L` 轮换全拼切分（如 `xian` ↔ `xi'an`）或偷取/归还辅码。
- **映射配置与飞键/模糊音**（双拼 `shuangpin.toml` + 双方共有模糊音）：双拼除 `[initials]`、`[finals]`、`[syllables]` 三段外，支持可选 `[flykeys]` 段（自然码内置 `qo = "qx"`、`xo = "xq"`、`wk = "wz"`，受 `shuangpin_flykeys` 控制）。`DoublePinyin` 预建反向编码表（供反查展示当前方案的双拼码）并支持 8 组模糊音（`shuangpin_fuzzy`：`z↔zh`、`c↔ch`、`s↔sh`、`n↔l`、`h↔f`、`in↔ing`、`en↔eng`、`an↔ang`，全拼下在带辅码/`'`/模糊音时启用 `expand_fuzzy_syllable`）。`shuangpin_golden` 黄金测试持续覆盖 413 个全拼音节的双向精确性。
- **三种可切换模式**（`Config.shuangpin_mode`）：
  - **混输模式（`hybrid`，默认）**（`shuangpin::hybrid`）：双拼全句字节词图同时接受 `YY`、`YYX`、`YYXX`（若 `XX` 为合法双拼音节则降权让位于二字词）、`YYXXo`（`preedit` 显示 `YYXX°`）/ `YYXX/` / `YYX/` 与 `ppXX` 偏旁直输；全拼同时接受全拼、简拼、`<音节>` + `` `a ``/`` `aa ``/`<音节>`aa/` 与 `//` 造词。均叠加固定简码表（`⚡️`）、动词（默认，4 码长词/单字注入次选）与固词（`Ctrl+X` 切换）、单字与词级出简让全（IJRQ）及词辅筛选（`shuangpin_word_filter`）。整句由 `NgramModel` + `UserNgram` + `Delta4` + `CacheLm` 联合打分。
  - **辅筛模式（`aux_filter`）**（`shuangpin::fushai`）：按纯双拼/纯全拼解码，将末尾辅码（双拼末 1–2 键，全拼 `` `a `` / `` `aa ``）动态作为首字/末字/首尾交叉辅码筛选当前段首词或单字（支持 `shuangpin_aux_position`、`shuangpin_sentence_priority`、`shuangpin_char_priority` 与 `shuangpin_aux_priority` 首选下沉 `▾`）；选词时剥离尾部辅码并确认前缀词，退格可无损还原。
  - **纯拼音 / 纯双拼模式（`pure`）**：关闭辅助码与固定简码，保留纯音节整句、渐进选词、快捷键与扩展工具。
- **渐进确认与组字快捷键**（`shuangpin::composer`，`Session::process_key_with_modifiers`）：
  - **逐词确认与退格反确认**：选中前缀词后进入 `confirmed` 确认段并继续解码剩余编码；光标位于段首按 `Backspace` 撤回上一段确认并还原其原码与被剥离尾辅。
  - **光标跳音节**：组字态 `Tab` / `Shift+Tab` 按焦点候选的音节边界循环移动插入光标（以 `|` 标示），支持回退到句中任意音节补插辅码。
  - **切分轮换与偷辅码**：`Ctrl+L` 在已确认段末尾带辅码时从上一段偷取/归还辅码，否则对当前输入轮换强制 `'` 切分（双拼 `4↔2'2`、`2'3↔3'2`、`4o→2'3`、`2'2'2↔3'3`、`2'2'3→2'3'2→3'2'2`；全拼轮换多音节边界）；`Ctrl+O` 专职偷取/归还辅码。
  - **置顶与 `//` 灵活造词**（双拼 `~/.config/hime/shuangpin/pins.json`、全拼 `~/.config/hime/shuangpin/pins_pinyin.json`，每码最多 8 条）：组字态 `Ctrl+T` 置顶/取消置顶（`📌`），`Ctrl+-` / `Ctrl+=` 调整置顶顺位；输入 `编码A//编码B` 显示 `〔加词 | 编码A〕`，上屏时自动把简体原词置顶到 `编码A`。
  - **智能分号与可选空闲快符**：组字态按 `;` 触发智能次选（首页自动跳过 Emoji 候选）；空闲态默认保持标准中文标点 `；`，开启 `shuangpin_quick_symbols` 后支持 `;a`–`;z` / `;;` 快符与 `;d` 重复上次上屏。
  - **实时滤镜切换（组字态生效，空闲态透传宿主；经 FFI 同步回引擎与面板）**：`Ctrl+I` 拆分提示、`Ctrl+.` 声调拼音、`Ctrl+U` Unicode、`Ctrl+S` 简繁转换（输出繁体但保持简体学习与词频）、`Ctrl+Q` Emoji 联想、`Ctrl+X` 动/固词切换、`Ctrl+Shift+G` 增广字集、`Ctrl+K` 删除用户英文词或中文动态用户词（重置内置词调频）。开启 `shuangpin_shorthands` 后还支持 `Shift+B/L/Y/V/Q` 略码展开。
- **反查与内置工具**（`shuangpin::special`）：
  - **反查**：`` ` `` 引导两分（ZRLF）反查（`` ` `` + Space 上屏字面 `` ` ``），`olf…` 两分反查、`obh…` 五笔画反查、以及通配符反查（双拼 `` hk` `` / `` hk`z `` / `` ``nz ``、全拼 `` hao` `` / `` hao`n` `` / `` hao``z `` / `` ``nz ``），结果自动按当前方案标注双拼或全拼与自然码辅码（如 `ln[mm]`、`hao[nz]`）。
  - **日期/时间/农历/节气/历法查询**：`orq`/`odate`、`osj`/`ouj`/`otime`、`oxq`/`oweek`、`oww`/`ovu`、`onl`/`ocdate`、`ojq`、`ors`、`oepoch` 与 `NYYYY[MM[DD]]`（内置 1899–2100 农历表与 24 节气）。
  - **数字金额 / Unicode / 符号颜文字 / 英文混输**：`S123.45` 中文大小写与财务金额、`U9b54` Unicode 码位直输、`/` 引导 248 组符号与颜文字（`/orz`、`/xl`、`/tab` 等，`/` + Space 上屏 `/`）；`shuangpin_english` 支持英文混输、大小写自适应（Capitalizer）、`/` 转空格与 `/add` 造词（持久化到 `~/.config/hime/shuangpin/english_user.json`）。
- **编码区显示**（`Config.shuangpin_preedit_pinyin`）：默认 `false` 时 `preedit` 为原键、`code_line` 为焦点候选的双拼分节（如 `ni hc`、`jwlk°`）；`true` 时显示转换后的全拼分节（如 `ni hao`）。
- **验证**：`hime-core` 的黄金测试、`shuangpin::*` 单元套件、`session::tests::moran_*` / `moran_quanpin_*` 交互测试与 `hime-ffi/tests/abi_shuangpin.rs`、`hime-ffi/tests/abi_quanpin.rs` 覆盖全拼、小鹤与自然码三方案、混输/辅筛/纯模式、反查、独立置顶与 FFI 修饰键同步。

### 8.6 神经重排评估（结论：不引入，`bert-base-chinese`）

在 `pinyin::decoder` 的 beam 上再加一个中文语言模型做整句重排，曾作为候选改进
评估过。结论是**不实现**：可用空间小于测量噪声，收益不抵一次按键的延迟与一个
百兆级随包模型。数据留在本节，避免以后重复投入。

- **语料**（`docs/test_sentences_50k.txt`，49984 条可用）：每句经 jieba 分词定多音字、
  pypinyin 转成连写全拼，就是 `PinyinTranslator` 收到的同形输入。全集基线
  top-1 = 46.64%（95% CI ±0.44 pp），top-10 = 49.56%。
- **失败构成**：真值在候选里但名次靠后 = 2.92 pp；真值根本没进候选 = 50.44 pp。
  缺的真值句逐字都能在词表单字行里拼出（100%），所以缺口在**搜索**，不在词表也不在
  排序。**任何**重排器的绝对上限因此是 +2.92 pp。
- **搜索侧也不是被截断卡住**：beam 32→128→512、span 候选 8→64、fetch 64→256 全部
  跑过，top-1 不变（46.64%），放宽后最高只到 46.94%。关掉按上下文合并（`prune`）只多
  +0.57 pp。说明瓶颈在音节切分与词跨度的组合本身，单点重排动不了。
- **重排实测**（`bert-base-chinese` fp32，8.1 ms/次前向）：
  - 逐字伪似然整句打分：50.50% → 28.25%（字间差异被摊薄，信号淹没在噪声里）；
  - 单字差异受限选项二选一（真值两侧都可见，即最有利情形）：50.50% → 47.50%，
    翻转 85 次里修好 5、打坏 17；
  - 加置信门控后最好 **+0.75 pp**（400 句）、**+0.42 pp**（5000 句），样本噪声
    ±1.38 pp，不显著；int8 量化版再低一档（+0.25 pp），且会把「市场处于较弱势」
    的方向判反。
- **合并点内联**：在 `prune` 的上下文碰撞处调模型，全集平均每个句末状态 **136 次**
  碰撞，按 8.1 ms/次计约 1.1 s/按键，超出交互预算两个数量级；预先按词上下文筛掉
  无歧义碰撞能降一档，但收益上限仍是上面那 2.92 pp。
- **为什么不用现成的 SystemOne / Jev 决策模型**：Hugging Face 上该家族（Nexus
  SmallDecision、pngwn system-one-qwen3.5-4b-scorer、bekko-system-one、
  jugnu-1.0-decision-model、system-one-mini）全部标 `language: en`，词表是英文
  BPE；`chinese decision model`、`中文 决策模型`、`zh system one`、`chinese jev`
  四个检索均无结果。中文输入进去不可用，自训又超出「不引入」的判断。
- **推理框架**：`sonos/tract` 0.23 可直接加载这三个 ONNX 并给出与 onnxruntime
  一致的排序（`uer/chinese_roberta_L-4_H-256` 8.8M / 4.0 ms，`bert-base-chinese`
  fp32 25.5 ms、int8 22.3 ms，M3 Max）。若将来改主意，框架选型不必重做，但要先
  解决搜索缺口，而不是加排序器。
- **换模型后的复核**（§7.1 的全量语料重训版，`hime-cli eval --all`）：基线
  top-1 = 50.75%、top-10 = 53.50%，即重排器的绝对上限从 +2.77 pp 变成 +2.75 pp。
  新模型把整句整体抬高，可**排名侧**能拿的空间一点没变——缺的还是搜索。本节结论
  维持不变。上面那组 46.64% / 49.56% 是当年那版只吃 4 GiB 语料的模型测的，
  在同一条 `eval --all` 口径下复测为 46.64% / 49.41%。

## 9. 打字统计（`typing`、数据指标与键盘用指）

统计记录引擎真正交给宿主的内容，供首选项「高级 → 数据指标」「高级 → 键盘用指」
两页展示。计数、汇总与持久化全部在 `hime-core::typing`，外壳只渲染
`hime_typing_stats` 的 JSON。

### 9.1 计数口径

- **字数**：每个上屏字符计 1——`commit_text` 里的字符（候选、标点、原码、整句
  片段一视同仁），加上引擎放行给宿主的可打印 ASCII（`handled: false` 的空闲
  英文、数字与符号）。标点、字母、数字都算；只用于组字的编码键不算。
  `replace_text` 的原地纠正不重复计数。
- **击键**：每次送进引擎并被处理的按键计 1。外壳直接放行的键（Command 组合等）
  不经过引擎，不计。热力图按每次按键记录，与上屏字数各走各的。
- **首选率**：只在选词时计数，`preferred / selections` 的百分比。空格提交、数字
  选中、二选/三选、唯一候选自动上屏、顶码上屏与标点上屏都算一次选择；焦点在
  索引 0 时该次选择计入 `preferred`。
- **单次输入**：一个会话内连续的一段打字。两次按键间隔超过 30 秒
  （`RUN_IDLE_GAP`）或会话结束（切应用、切方案、退出）就收束；每段按键间隔最多
  按 2 秒（`KEY_GAP_CAP`）计入耗时，思考停顿不会稀释速度。
- **速度样本**：只有上屏字数**超过 15**（`RUN_MIN_CHARS`，严格大于）的段才并入
  速度、击键、码长的平均；不足 15 字的输入仍计入每日字数与首选率，只是不作为
  速度样本。

### 9.2 指标

- 速度 = 样本总字数 / 样本总耗时 × 60（字/分）。
- 击键 = 样本总按键 / 样本总耗时（次/秒）。
- 码长 = 样本总按键 / 样本总字数（键/字）。
- 历史总字数与今日、本周、本月、今年字数：按本地日历切分。今日取当天；本周从
  周一累计到今日；本月、今年按 `YYYY-MM`、`YYYY` 前缀从每日计数求和。跨天、跨周、
  跨月、跨年不需要迁移状态。
- 活动点阵：最近 371 天（53 周 × 7 天）的每日字数，周一在上的周列排布；分档阈值
  取非零日字数的 20/40/60/80 百分位，随用户输入量自适应。

### 9.3 键盘统计（按方案）

- 每次按键同时写入整体直方图和**当前方案**的直方图（方案文件夹名即键）。切换
  方案只切换写入目标，旧方案的分布原样保留；面板可用下拉在已记录方案间切换
  查看。
- 键名归一：字母折小写；上档符号归到物理键（`!`→`1`、`:`→`;`、`?`→`/` 等）；
  空格、回车、退格、Tab、Esc 与四个方向键用固定名。同一物理键只有一根柱子。
- 左右手与用指：一张内建的 ANSI Mac 键盘映射把主键区（字母、数字、标点、空格）
  分到八根手指加拇指（`Finger`，稳定 id 如 `l_pinky`、`r_index`）；方向键、功能键
  等主键区外的键计入热力图，但不进入左右手与手指分布。
- 键法（左右手均衡）：`100 - |左 - 右| / (左 + 右) × 100`（%），100% 表示左右
  完全相等；拇指单列，不计入左右。
- 用指分布：每根手指的按键数及其占已归指按键总数的百分比，顺序固定为左小指 →
  右小指。

### 9.4 持久化

- 一条 JSON 镜像：`<数据目录>/statistics/typing.json`（`paths::typing_stats_path`，
  目录由 `ensure_statistics_dir` 按需创建）。字段：`version`、`daily`
  （`YYYY-MM-DD` → 计数器）、`overall`（同形计数器）、`schemes`（方案文件夹 →
  键名 → 次数）。计数器含 `chars`、`keys`、`selections`、`preferred`、`runs`、
  `run_chars`、`run_keys`、`run_millis`。
- 打字过程中每 15 秒最多落盘一次（临时文件 + rename）；会话销毁、切换方案、引擎
  被替换与首选项窗口关闭、应用退出时显式 `flush`。读盘失败时记录诊断并在内存中
  继续；内容无法解析时把原文件改名为 `typing.json.bad-<秒>`，版本不符时改名为
  `typing.json.v<版本>`，随后从空统计开始，不阻塞输入。
- 统计文件缺失或没有数据目录时各接口照常返回零值，输入法不受影响。

### 9.5 接入

- FFI（§6）：`hime_typing_stats` 返回整份报告（`path`/`exists`/`file_bytes`/
  `modified_secs`/`active_scheme`/`error`/`first_day`、`chars`、`speed`、
  `first_choice`、`keyboard`、`keyboards`、`days`）；`hime_typing_ensure_dir`
  建目录并返回文件路径；`hime_typing_save` 立即落盘。
- 会话（§3）：`Session` 持有 `RunMeter` 与 `Arc<TypingStats>`；`process_key`
  返回响应后按响应记账，空闲超时或 `end_run` 收束当前段；切换方案前先收束旧
  会话的段。
- 外壳：`PreferencesModel` 在统计页可见时每秒拉一次 `hime_typing_stats`，窗口
  关闭与应用退出时调 `hime_typing_save`。

## 10. 跟打（`practice`）

跟打引擎在 `hime-core::practice`，与输入法会话互不共享状态：它只读码表、只写自己的
记录文件。窗口（见 SPEC_MACOS §6）把按键与输入框全文转过来，引擎回一份快照。

### 10.1 文章整理

`prepare(title, text, options)` 把一段文字整理成可练习的段落：

- CRLF / CR 统一为 LF；首尾空白行丢弃。
- 首行长度 2–30 字、后面紧跟空行、且不以句读结尾时作标题；否则标题取 `title`
  参数，再否则为「自由练习」。
- 空行是段落边界，非空行顺次拼接，因此硬换行不会变成要敲的回车。
- 超过 300 字的段落在后半段最后一个句读处再切（没有句读则硬切），上限 120 段，
  超出记 `truncated`。
- `replace_spaces`：空格只保留在拉丁字母或数字旁边，汉字之间、标点两侧的空格一律
  去掉——这是从网页复制时常带的排版空格。
- `replace_symbols`：段落含汉字时把半角标点映射为中文标点（复用 `punct::map` 的
  配对规则），全拉丁段落保持原样。
- `paragraph_size`：指定每段目标字数（覆盖默认分段长度），用于发文与书籍自定义
  分段。
- `shuffle`：打乱字序，空格留在原位，词与词仍分得开；`shuffle_all` 先在全文范围
  内打乱字序再按段切分。

### 10.2 理想编码

`ideal_codes(text, dict, max_code)` 在码表上做最短路径，`max_code` 是方案的声明码长（0 表示不声明）：

- 汉字（含扩展与兼容区）、标点与符号都走码表；纯 ASCII 的连续文字直接键入，逐字
  算 1 键。
- 词长上限 8 个字，候选词只要含一个非 ASCII 字符即可，因此码表把标点连写收在一条
  编码下时（`……`、`——`、`：“`），整段标点走这条快捷打法。
- 同一个词有多种打法时只取最短的那条：先比编码长度，同长按字节序，与码表的排列
  一致。这条最短编码用于文章提示和理想键数；侧边提示另列该词的全部打法。
- 一个词的代价是这条最短编码的长度加选重键：候选位次 1 不要键，2–9 位加 1 键，
  更后加 2 键。位次由 `Dictionary::rank_of` 按码表排名给出。
- 方案声明 `max_code` 且为形码（`type = 2`）时，不足 `max_code` 的编码要多按一枚空格
  才能上屏：再敲字母只会把编码加长、奔向更长的词，必须先用空格定住首选，理想键数加 1，
  画出的编码并在末尾补 `_` 代表这枚空格（琉璃 `max_code = 4` 下 `pms` 画成 `pms_`）。
  打满 `max_code` 的首选不补空格，该编码下另有别的候选也不补——连打时下一词的第一个键
  会把候选顶出来；位次 2 以后的候选用选重键直接上屏，同样不补空格。`max_code = 0`（全拼、
  双拼、形码整句）不补。补空格后的串随分段与提示的 `display` 字段给出，`code` 仍是
  码表原码，外层按 `display` 逐字画码。
- 码表不认识的汉字按 8 键计，高于任何真实编码，避免最短路径倒向「查不到」。
- 码表没有列出的标点按它的一个输入键计（`。` 的 `.`、`“` 的 `"`），文章同样显示
  这枚键；没有单一按键的符号（如 `—`）照常按 1 键计，只是画不出键位提示。
- 同代价时取更长的词，于是「你好」优先整词而不是两个字各打一遍；同代价同长度时
  码表里的编码优先于逐键直打，标点因此能显示码表里的快捷编码。
- 结果给出总键数（理想码长 = 总键数 ÷ 字数）与逐段编码，逐段编码同时用于排版和
  提示：提示列出光标之后五个有字词编码的词，带各自位次与全部打法，逐字直打的
  标点键不占提示的位置。

### 10.3 会话

`PracticeSession` 持有当前文章、段号、输入、计时与全部计数：

- 状态 `empty → ready → running ⇄ paused → finished`。第一次按键或第一次文字变化
  开始计时；暂停把已用时间累进 `elapsed`，继续从下一段活跃时间接着算。
- 一次编辑（`sync_text`）用前后缀比对求出删除与插入：插入超过一个非空白字符记
  一次「打词」并累计词字数；任何删除记一次「回改」；某位曾经打错就永久记入错字。
- 只有与目标逐字相等才结束本段，此时停表、写记录、并入当天统计并保存文章进度。
  打错一个字不会停止计时，红字与错字计数承担提示。
- 每段的位置一旦打错就记住（`ever_wrong`），改对后今日错字数不回退——这是「错字」
  一列的口径。
- 重打（`retry`）清空本段输入与计数、`generation` 加一，外壳据此清空输入框；换段、
  跳段、乱序同样重置并加一。
- 按下的键由外壳单独转发（`press_key`）：累计总键数、每键直方图、左右手、退格、
  回车、选重（输入法组字时的数字键）。键直方图按 `typing::key_name` 归一，与键盘
  热力图同一口径。

指标（`metrics`）：

| 指标 | 口径 |
| --- | --- |
| 速度 | (已打字数 − 曾打错字数) ÷ 分钟 |
| 击键 | 键数 ÷ 秒 |
| 码长 | 键数 ÷ 已打字数 |
| 理想码长 | 理想键数 ÷ 段字数 |
| 键准 | (键数 − 退格) ÷ 键数 |
| 打词率 | 打词字数 ÷ 已打字数 |

### 10.4 练习类型与指标

- 内置单字练习：嵌入 `data/practice/single_front_500.txt`、`single_middle_500.txt`、
  `single_end_500.txt`（各 500 字），对应「常用单字前500 10字乱序」「常用单字中500
  10字乱序」「常用单字后500 10字乱序」，按 10 字一段切分并乱序。
- 随机文章：嵌入 `data/practice/articles.jsonl`（125 篇），通过 `builtin_text`
  随机抽取并载入。
- 字母、大小写字母、数字、字母数字：本地生成 10 段各 50 字，不依赖文章。
- 书籍跟打：支持将纯文本书籍上传至 `<数据目录>/articles`（`paths::articles_dir` /
  `ensure_articles_dir`），通过 `books` / `upload_book` / `update_book` / `delete_book`
  / `start_book` 维护书籍列表及每本书的每段字数、开始段数、分段模式与乱序设置。
- 跟打指标（`Criteria` / `CriteriaAction`）：支持设置目标速度、击键、键准与
  达标次数，以及未达标时的动作（乱序 / 重打 / 不处理）；通过 `set_criteria` 配置。
- 成绩记录（`Record`）包含 `pause_ms`、`equiv_per_key` 与 `label`；完成段落时响应通过
  `finished_record` 返回该条刚结束的记录。
- 练习段不进入「继续发文」，避免临时练习挤掉真正的文章进度。

### 10.5 存储

`<数据目录>/statistics/practice.json`（`paths::practice_path`），字段包含
`records`、`daily`、`progress`、`criteria`、`next_id` 等；书籍文件存放于
`<数据目录>/articles`。写入用临时文件加 rename；读盘失败或版本不符时把原文件
改名为 `practice.json.bad-<秒>` / `practice.json.v<版本>`，再从空记录开始。

### 10.6 接入

- FFI（§6）：`hime_practice(json)` 是唯一入口，`hime_practice_save()` 立即落盘。
  宿主进程首次调用时通过 `PracticeStore::load_with_articles(practice_path(), articles_dir())`
  载入存储与书籍目录，与输入法引擎的字典、会话无关。
- 外壳：见 SPEC_MACOS §6。

## 11. 整句测评（`eval`）

整句测评量一个方案的整句解码有多准，用来比较 n-gram 模型与整句码表。引擎在
`hime-core::eval`，语料在 `data/corpus/sentences.jsonl`，入口有三个：CLI
`hime-cli eval`、FFI `hime_eval_status` / `hime_eval_run` / `hime_eval_export`、
首选项「整句测评」页。

### 11.1 语料与读法

每行一个 JSON 对象：`{"text":"句子","pinyin":["zai","guang",…]}`。`text` 是应当上屏
的句子，`pinyin` 是逐字的人工读法，多音字已按词定好（调整 → `tiao zheng`）。

语料由 `scripts/build_eval_corpus.py` 从 `docs/test_sentences_50k.txt` 生成：jieba
分词定多音字、pypinyin 出音，再逐条校验「字数 = 音节数、每个音节都在音节总表里」，
不合格的行丢弃并计数（50k 源句丢弃 16 行，全量 49984 行入库），绝不猜读法。生成用
固定种子（20261202）并排序输出，重跑一次得到逐字节相同的文件。

含读法而非只含句子，是因为读法一旦由引擎自己猜，测的就是「引擎能不能猜对自己的
输入」，而不是解码质量。全量 49984 行随包分发；`--corpus` 可换成自备文件，源句留在
`docs/test_sentences_50k.txt` 供重建。

### 11.2 编码：每套方案按自己的码表推导按键

测评必须让方案收到「一个真人会按的按键序列」，否则测到的是编码器的错误。两种方案
的规则分别是：

- **全拼**（`type = 0`）：按键就是逐音节连写（`zai guang xian …`），无分隔符。
- **形码整句**（`type = 3`）：`jianma` 规则，与参考 `SentenceEval.encode` 及
  `tests/sentence_decode.rs` 一致——先建「词 → 最短可用码」表（多字词要求该码的
  第一候选就是该词；单字可用任意名次，因为整句解码的 `allow_duplicate_single`
  不需要选字；码长 ≥ 2），再把句子从左到右**最长匹配**取码。
- **单键出字方案**（`type = 3` 且 `auto_commit = true`、`auto_commit_length = 1`）：
  例外取 1 键码。这类码表把一码当单键字用（`的` = `e`），会话在下一键到来前就把
  该字提交，所以真人按的确实是 1 键。测评相应地允许 1 键码，解码时也放行流中的
  1 键边（`SentenceDecoder::decode_with_delta4_policy`）；否则短键门槛会把整条码串
  判成不可解码。其余 `type = 3` 方案仍按 ≥ 2 键。
- **双拼**（`type = 1`）与词表形码（`type = 2`）不参与：双拼的按键还原成全拼，测全拼
  方案即可；词表形码没有整句阶段。`Evaluator::load` 对这两类返回 `NotSentence`。

三条规则都由测试钉住：`eval_encoding.rs` 断言普通方案编码不使用 1 键码、单键出字
方案使用 1 键码、单字次选码可编码，且编码能解回原句。

### 11.3 打分口径

- **首选率** `top1`：期望句子在候选列表第 1 位。**前五** `top5`、**进候选**
  `top_any` 同理。候选上限 `EVAL_CANDIDATES = 10`，比窗口一页大，避免用窗口大小
  截断排名。
- **不可编码** `unencodable`：方案码表里没有任何可用码能拼出该句（多字词没有
  首选码，或单字完全没有码；单键出字方案的一码算可用码，其余方案要求 ≥2 键）。计入
  失败并单列前 20 例——「拼不出」与「排第二」是两种不同的缺陷，不能混成一个数字。
  单字次选码不算「拼不出」：整句解码的 `allow_duplicate_single` 会直接生成它，
  不需要选字。
- **键/字** `mean_keys_per_char`：可编码句子的按键总数 / 字数，用来比较码表的经济性。
- **键均当量** `mean_equiv_per_key`：可编码句子连续按键的键对速度当量均值，用的就是
  跟打器（SPEC_MACOS §6）那张 `data/equivalence.txt` 与同一套口径：表外键断开连续段，
  表内但没有价目的键对跳过并继续连下去。一句的编码是一段连续按键（跨词照算），句与句
  之间断开，所以不会有键对跨在两句上；平均把全部键对合并计算，不再按句子二次平均。
  键/字 只数按键多少，这个数量的是手指代价：两套表 键/字 接近时，它能分出哪套更费手。
  没有任何可计价键对时该字段为 `null`（CLI 打「—」，面板显示「—」）。
- 分母是语料总行数，不是成功编码的行数：跳过难句只会让数字变好看。
- **并行**：语料超过 64 行时按 CPU 数切块并行（上限 16 线程），每块自带连续下标，
  合并后按语料顺序还原，所以单线程与多线程得到逐字节相同的报告。全量 49984 行在
  M3 Max 上四个方案共约 87 秒（简码整句 6.3 秒，全拼 70.4 秒）。
- **当前基线**（`hime-cli eval --all`，模型为 §7.1 的全量语料重训版）：

  | 方案 | top-1 | top-5 | top-10 | 键/字 | 键均当量 | 不可编码 |
  | --- | --- | --- | --- | --- | --- | --- |
  | `tiger_sentence` | 98.96% | 99.99% | 100.00% | 2.309 | 1.328 | 0 |
  | `liuli_v1_sentence` | 98.94% | 99.99% | 100.00% | 2.255 | 1.322 | 0 |
  | `liuli_v2_sentence` | 98.95% | 99.98% | 100.00% | 2.222 | 1.324 | 0 |
  | `pinyin` | 50.75% | 53.50% | 53.50% | 3.001 | 1.290 | 0 |

  四个方案都没有不可编码句。旧编码器只认单字的首选码，把整句解码本来能直接生成的
  单字次选码（如 `呛` 的 `pgj`，表内首选是 `啥`）误判成不可编码，`liuli_v1` 的 59
  句与 `liuli_v2` 的 2225 句因此被整句记成失败；修正后它们进入排名，多数就是首选
  （`liuli_v1` 那 59 句里 57 句首选、2 句第二），`liuli_v1` 首选率 98.82% → 98.94%。

### 11.4 不使用用户模型

`Evaluator` 只接受模型路径与码表路径，不读 `<数据目录>/userNgram/user.hng`，也不看
方案的 `user_ngram` 开关；全拼走 `PinyinTranslator::with_model`（不带 `.with_user_ngram`），
形码整句走 `SentenceDecoder::decode`（不带 user）。于是同一份文件在两台机器上给出同一
个分数，换模型前后的差值才是模型的贡献。

### 11.5 接入

- **CLI**：`hime-cli eval --all`，或 `--scheme <dir>` 指定方案；`--corpus`、`--model`、
  `--pinyin-table` 指定文件；`--limit` 限句数；`--verbose` 打失败样例；
  `--export-misses DIR` 按 §11.6 把每个方案的错句写成 `<DIR>/<scheme>-misses.tsv`
  （DIR 不存在则创建）。
- **FFI**（§6）：`hime_eval_status` 列语料、模型与可测评方案；`hime_eval_run(json)` 跑
  一个方案并返回 JSON；`hime_eval_export(json)` 按 §11.6 把错句写到调用方给的路径。
  整语料解码需要数秒，必须从后台线程调用，不能放在按键路径上。
  方案根目录按「应用 bundle 的 `Resources/schemes` → 仓库 `data/schemes` → 用户
  `<数据目录>/schemes`」顺序扫描并按文件夹名去重，所以打包后即使用户目录为空也能
  看到随包方案。
- **外壳**：首选项「高级 → 整句测评」逐个方案串行跑（并发只会让每个都变慢），每跑完
  一个填一行；结果留在内存，换模型后可清空重测。全量测评在后台线程执行并显示进度
  指示，不阻塞面板。每张记分卡在「句子 / 无法编码」之下显示**错句**数与「导出错句…」
  按钮：NSSavePanel 选目标路径（默认「下载」目录，文件名带方案与日期），引擎写文件，
  导出成功后该行给出可点开的文件链接。
- **打包**：`build.sh` 把 `data/corpus/sentences.jsonl` 复制到
  `Contents/Resources/corpus/`，`hime_eval_*` 从可执行文件旁解析，因此在
  `Hime.app` 内运行时不需要仓库。

### 11.6 错句导出（TSV）

只看首选率找不到该改哪句，`EvalReport::misses_tsv` 把「首选非正确」的句子连同它的
编码一起导出，供表格软件逐句核对。四列，顺序即表头：

| 列 | 内容 |
| --- | --- |
| 原句 | 应当上屏的句子 |
| 编码串 | 该方案实际收到的按键（§11.2 推出来的那一串） |
| 实际首选 | 真正排在第 1 位的候选 |
| 正确候选实际排位 | 期望句子在候选列表里的位次，`0` 表示不在候选内（超出 `EVAL_CANDIDATES`） |

- 只列已编码而首选非正确的句子，行数 = `EvalReport::miss_count` = 已编码句数 − `top1`。
  **不可编码的句子不出行**：它们没有编码串也没有首选可写，多少句仍由 `unencodable`
  计数（§11.3）——「拼不出」与「排第二」是两种缺陷，导出的表只讲后者。
- 行序保持语料序，与 `data/corpus/sentences.jsonl` 逐行对得上；要看最严重的失败就按
  第四列排序。字段里的制表符与换行（码表里可能存着空白）一律换成空格，行不会被撑开。
- 文件以 UTF-8 BOM 开头并带表头行：目标是表格软件，不声明编码的 UTF-8 在 Excel 里
  是乱码。
- `hime_eval_export` 会复用本进程上一次按同一模型与同一 `limit` 测出的行（
  `hime_eval_run` 跑完即记下），于是导出的内容与面板上的首选率同源，也不必为一次
  保存再解一遍整语料（全量全拼约 70 秒）；模型或 `limit` 变了就重测再写。

## 12. 免切换输入与 BYOK 多语言协作（`switchless`）

免切换输入（Route B）面向需要在代码、终端、创意软件与多语言对话之间高频切换的用户，实现在 `crates/hime-core::switchless` 与 `Session` 中，零异步运行时（无 Tokio），通过 `hime-ffi` 的单一 JSON 分发入口 `hime_switchless_dispatch` 跨语言暴露（macOS C-ABI 与 Android UTF-16 JNI 共用）。

### 12.1 交互模型：纯 ASCII 直通 + 光标旁实时解码预览

- **不破坏现有方案**：免切换模式作为开关叠加在用户当前选中的任意 Hime 方案（形码整句、双拼整句、全拼整句、形码词表）之上，无需放弃本地编码习惯。
- **零侵入直通**：`SwitchlessSettings.enabled = true` 时，`Session::process_key_with_modifiers` 对所有普通按键始终返回 `handled: false`、`preedit: ""`、`commit_text: null`，让字符以纯 ASCII 落入宿主、不挂 Marked Text、不吞单键快捷键；同时在 `Session` 内部维护有界 **Shadow Buffer**（上限 `512` 字节，遇 `Enter`/`Tab`/`Esc`/方向键/`Ctrl`/`Cmd`/`Alt` 或焦点变化清零）。
- **实时混合分段预览（`EngineResponse.switchless`）**：每次按键都在本地同步运行混合分段器与当前方案解码器（形码整句 `SentenceEngine`、双拼 `HybridEngine`/`FushaiEngine` + `DoublePinyin`、全拼 `PinyinTranslator`、形码 `Dictionary`），结合 `english.hdict` 与高频英文/技术词表区分五类片段（`decoded` / `latin` / `protected` / `punctuation` / `unmatched`）。空码或拼写错误即时标为 `unmatched` 提醒用户回改；同时暴露最多 `page_size` 条可选本地候选。

### 12.2 智能分流路由（`RoutingMode`）

- **`smart_auto`（默认）**：
  - 纯形码 / 双拼 / 全拼高置信句段（含受保护 URL/路径/代码块）判定为 `local`（**0 ms 离线原地替换**，不发网络请求、不耗 API 额度）；
  - 含英文混输、多语言拉丁转写或 `unmatched` 拼写异常时判定为 `byok`；
  - 纯英文且未启用非中文外语时判定为 `passthrough`；
  - 未配置 BYOK 时自动优雅回退至本地混合预览并附提示；用户也可通过独立强制 AI 快捷键跳过本地分流。
- **`always_byok`** / **`local_only`**：分别强制一律走 BYOK 或严格离线仅走本地。

### 12.3 本地隐私脱敏与保护段（`switchless::mask`）

发往任意 BYOK 端点的文本与上下文（默认回溯光标前 ≤ 100 字符）先经本地纯同步扫描器替换为确定性占位符 `⟪P0⟫`、`⟪P1⟫`…，收到响应后再在本地无损还原：

- **结构保护段（始终保护）**：反引号行内代码 `` `...` ``、URL（`https://` / `http://` / `ftp://` / `ssh://` / `git@`）、文件路径（`~/` / `./` / `../` / `/abs/path` / `C:\...`）、`@handle`。
- **隐私敏感段（`privacy_masking = true` 时脱敏）**：API Key / Token（`sk-`、`AIza`、`ghp_`、`xoxb-`、`AKIA`、`Bearer …`、JWT `eyJ…`）、通过 Luhn 校验的 13–19 位银行卡号、邮箱地址。

### 12.4 BYOK 双协议、多语言与动作栏

- **无云端托管**：仅直连用户自配的端点与 API Key（支持云端 OpenAI / DeepSeek / OpenRouter / Gemini 兼容接口，以及本地 Ollama / LM Studio / `mlx-serve` / `llama-server`），配置以 `0600` 权限原子保存至 `<数据目录>/switchless/settings.json`。
- **双协议支持（`ByokProtocol`）**：
  - `openai_chat`（默认）：标准 `/v1/chat/completions`，包含三大精细校准的提示词体系：
    1. **转换（Convert）**（`temperature = 0.0`、动态 `max_tokens`）：采用模块化多语言 IME 提示词（英文保留基础设施 + 7 条共享不变量 + 按启用语言动态加载的规则块，中文含整句逻辑、双向平翘舌/前后鼻音模糊音、`v/u:→ü`、相邻键误触修正、双语同形词按句法位判断与少样本示例），通过只读 `<hime_context>` + `<hime_target>` XML 信封传入上下文、当前宿主应用名/Bundle ID 与形码/双拼 `local_ime_decode` / `shuangpin_pinyin_hint`；
    2. **润色（Polish）**（`temperature = 0.15`、动态 `max_tokens`）：要求模型按 `<<<ALT>>>` 分隔输出 4 档不同风格改写（`1 校对` / `2 精简` / `3 专业` / `4 委婉`），并附带会话内纯内存近期表达样本 `<voice>` 以对齐用户自身语感，前端呈现 4 档点选/数字键选择（小模型忽略分隔符时自动优雅降级为单条直替）；
    3. **解释（Explain）**（`temperature = 0.15`、`max_tokens = 1536`）：以主语言同事口吻直切要害给出 2–5 行纯文本解释（外语/混输解释自然含义与地道用法、术语/代码/报错直白说明影响、隐喻/梗点破实意、问句直接作答，无废话开场白），悬浮只读展示并支持复制，绝不覆盖原文。
  - `unimetype_short_v3`：零 System Prompt 的 `unimetype-convert-short-v3` 紧凑格式（`temperature = 0.0`），直接对接开源本地转写小模型 `UnimeType/Transliteration`（0.8B / 2B / 4B / 9B）。
- **多语言、本地快捷面板与动作**：支持 15 种目标语言/模式（同时激活 1–3 种，默认 `zh-Hans` + `ja`），始终保留英文与代码；支持 **Convert（原地转换）**、**Polish（4 档原地润色）**、**Explain（悬浮解释）**、**0ms 本地快捷标点/表情面板**、**Revert（一键撤销还原原始 ASCII 并恢复 Shadow Buffer）**，以及响应清洗（剥离 `<think>…</think>`、误回显 XML 标签与误加代码块/引号）。

### 12.5 FFI 分发契约（`hime_switchless_dispatch`）

单一 JSON-tagged RPC 入口（§6 / `hime.h` / `NativeEngine.switchlessDispatch`），支持 `op`：`get_settings`（含 `quick_punctuation` 与 `quick_emojis`）、`set_settings`、`set_enabled`、`preview`、`reset`、`pick_candidate`、`pick_polish_option`、`prepare_convert`、`prepare_polish`、`prepare_explain`、`complete_remote`、`cancel_remote`、`revert`、`resolve_urls`。Rust 生成 `ByokHttpRequest` 后由平台壳层异步执行 HTTP，再将响应原文交回 `complete_remote` 完成清洗、反脱敏、4 档润色暂存/解释输出或学习记账。
