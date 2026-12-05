# 整句性能 Phase 1 归因与基线冻结

- 日期：2026-12-06
- 对应计划：`plans/2026-12-06-sentence-performance.md`（Phase 0 可观测性 + Phase 1 L1 重构）
- 机器：MacBook（M3 Max, darwin 27.2.0），`cargo build --release`
- 冻结 commit：`e567c74`（`feat[hime-core]: 全拼重码罚项对齐 §8.2.3 的 ln(ordinal)`）

## 1. 冻结资产

| 资产 | SHA-256（前 16 位） | 字节 |
|---|---|---|
| `data/schemes/pinyin/py.hdict` | `75833cc2b2d6a89d` | 992,524 行 |
| `data/schemes/pinyin/py.hidx` | `689f6cf0dc9876ab` | — |
| `data/corpus/sentences.jsonl` | `adc14f8354fa2082` | 49,984 行 |
| `~/.config/hime/sentence-ngram.hng` | `865ba7713cba7132` | 527.1 MB（HFNGMF v1, order 3, vocab 20003） |

`.hng` 头部：`vocab=20003 hot_limit=1024 tri_ctx=7,618,013`，训练语料 CES
`corpus/out/train` 90.9 亿汉字、11.0 亿句。留出集 trigram PPL 实测 58.8（与
`docs/hfngmf-bench-2026-11-11.md` 口径一致），说明模型本身健康。

## 2. 全量基线（`hime-cli eval --scheme pinyin`，49,984 句）

| 版本 | top1 | top5 | top10 | 墙钟 | keys/char |
|---|---|---|---|---|---|
| SPEC §11 旧基线（HEAD `5054f78` 前） | 50.75% | 53.50% | — | 70.4 s | 3.001 |
| 本轮 Phase 1（冻结 commit） | **56.32%** | **68.64%** | **68.64%** | **15.3 s** | 3.001 |

- 加速 4.6×（70.4 → 15.3 s），已越过 Gate G1 的「≤ 25 s」；
- 精度 +5.57 pp，但距 Gate G1 的 72% 仍差 ~15.7 pp。

## 3. 误差归因（`oracle@K` vs top1）

工具：`cargo run --release -p hime-core --example oracle -- <n> <K>`。

| 集合 | top1 | oracle@2 | oracle@5 | oracle@20 | 池内缺失 |
|---|---|---|---|---|---|
| 2,000 句（窄束，默认） | 59.35% | 69.15% | 72.95% | 73.40% | 26.6% |
| 4,000 句（窄束，默认） | 59.98% | — | — | — | 26.7% |

**结论**：剩余失分分两层。

1. **池内缺失（约 27%）**：正确整句不在解码器前 10 条候选里。布尔可达性 DP
   （`examples/reach.rs`）证明 100% 的 gold 路径在词图里**可达**——缺失纯由搜索剪枝
   造成（束宽/历史多样性/前驱上限），而非缺词或缺音节。把束宽/前驱放宽可把
   oracle@20 提到 ~85%，但真验证（`examples/isolate.rs`：整句 `--limit 50000`
   在无束宽搜索下出现）与搜索宽度扫描（beam 16→1024、preds 3→64、fetch 64→512）
   显示 **top-1 对搜索宽度几乎不敏感**（±0.5 pp）：扩池只抬 oracle，不抬 top-1。
2. **池内排序（约 13%）**：gold 在池内但排第 2–5。误差「共同前缀」直方图沿句子
   均匀分布（`examples/w2.rs`），不是句末坍缩；字符混淆高度集中于同音实词/虚词
   （`examples/eps.rs` 前 40：她>他 46、得>的 36、一>以 35、它>他 34、时>是 26、
   的>得 25、再>在 21、打>大 16、又>有 16…），**这是字级 3-gram 结构性看不见的信息**。

## 4. 外部 LM 重排的净收益（离线验证）

在 4k/12k 开发集上，对解码器 top-10 候选做「L1 分 + α · KenLM 4-gram logp」重排
（CES `corpus/out/lm/ces4g.bin`，按**单字空格**打分，口径与 `.hng` 不同）：

| α | 4k 集 top1 | 12k 集 top1 |
|---|---|---|
| 0（L1 基线） | 59.98% | 57.55% |
| 2 | 62.52% | 60.12% |
| **3** | **62.75%** | **60.32%** |
| 6 | 62.45% | 59.74% |

- 训练语料是关键：同引擎下 `ces4g`（18.2 亿 tok）+2.8 pp，`mid.bin`（6.6 亿 tok）
  +1.2 pp，`pilot.bin`（1.8 亿 tok）−0.8 pp；
- 词级 unigram 先验（jieba 词典）重排**无效甚至有害**（−3 pp）：jieba 切分与
  gold 切分不一致，噪声盖过信号；
- 把候选池由 10 扩到平均 120（宽束）后，池内 oracle 73% → 81%，4-gram 重排
  top1 到 63.7%（+3.7 pp）。

**结论**：外部强 LM 的第一层收益约 +3 pp 且性价比可接受；但受限于**候选池本身只有
约 10 条**（`decode_over` 按末两字历史合并后非常少），收益天花板在 ~64%，单靠
L1 表面特征 + 字级 n-gram 无法抵达 72%。

## 5. 后续杠杆（按 ROI）

1. **扩池（Phase 1 item 3，A\* K-best）**：把「每词边挂最高分前驱」改成真前向
   Viterbi + 后向 K-best，使池从 ~10 涨到 ~30–120 而 top-1 不退化（已用
   `PREDECESSORS = BEAM_WIDTH` 近似验证：池 10.4→30–39，oracle 73→80%）。
   这是 Phase 2 词级/4-gram LM 与任何 L2 重排的前提。
2. **词级 LM（Phase 2 item 2）**：字级 3-gram 对「同音实词/虚词」无分辨力，而
   CES 4-gram 离线就能 +2.8~3.7 pp。落地需要纯 Rust 4-gram（计划红线禁 C++ 运行时），
   或把 CES 4-gram 剪成 IME 词图所需的高频上下文子集（mmap 只读）。
3. **双拼端到端**：统一字节词图后，flypy / zrmpy 用 golden 双拼码回放
   3,000 句得 top1 **59.80%** / top5 **73.13%**，与全拼同口径持平——Phase 1
   「双拼不低于全拼基线」已达标（`examples/sp.rs`）。

## 6. 复现命令

```bash
cargo run --release -p hime-cli -- eval --scheme pinyin            # 全量 5 万句
cargo run --release -p hime-cli -- eval --scheme pinyin --limit 500 --verbose
cargo run --release -p hime-core --example oracle  -- 2000 20      # oracle@K
cargo run --release -p hime-core --example eps     -- 4000          # 字符混淆表
cargo run --release -p hime-core --example w2      -- 3000          # 共同前缀直方图
cargo run --release -p hime-core --example sp      -- 3000 flypy    # 双拼端到端
cargo test -p hime-core && cargo test -p hime-ffi
```

> 注：`crates/hime-core/examples/*.rs` 为一次性诊断工具（可达性 DP、oracle、混淆表、
> 候选转储、双拼回放），不入库；需要复现时按上表重建（命令已在报告中给出）。
