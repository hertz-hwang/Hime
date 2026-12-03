# Hime 神经重排与置信度校准实施计划

- 日期：2026-12-03
- 状态：草案（待评审；本文件只做计划，不含代码修改）
- 范围：`hime-core`、`hime-ffi`、`hime-cli`、macOS 壳
- 关联文档：`docs/SPEC.md` §7（整句 n-gram）、§7.6（自动上屏）、§7.7（用户模型）、§11（整句测评）；CES `docs/lm-sim-cer-report-2026-11-08.md`

---

## 0. 结论与范围

### 0.1 结论

采用 **L1 n-gram + L2 神经重排/校准** 的混合架构，不替换 n-gram：

- **按键路径**：n-gram 继续做 beam search，保证 p99 延迟和确定性回退。
- **异步路径**：小型字符级 Transformer 对 beam 顶部的 N 条完整候选做重排，并对候选/前缀做置信度校准。
- **运行时**：推理放在 Rust（`hime-core`），不放到 Swift/平台壳；壳只负责按键转发、轮询和渲染。
- **教师模型**：本地 `Qwen3.8-Flash-Next` 只用于离线蒸馏/数据标注，不进入输入法运行时。
- **范围控制**：先做全拼重排（收益空间最大），再做形码整句；先做句子级重排，再做前缀级置信度校准。

### 0.2 本计划不做什么

- 不直接替换 n-gram，不让 Transformer 进入 beam 的每次扩展。
- 不引入 Tokio 或异步运行时；用标准库线程 + 有界队列 + 版本号取消。
- 不让平台壳持有任何候选、输入或校准状态。
- 不改变“码表整条命中不重排”“已提交文本永不修改”的既有契约。
- 不在本轮执行任何代码修改；本文件只定义实施步骤和验收门。

---

## 1. 现状与问题定义

### 1.1 当前基线

Hime 现有整句测评（`hime-cli eval --all`，M3 Max，全量 49 984 句）：

| 方案 | top-1 | top-5 | top-10 | 不可编码 |
|---|---:|---:|---:|---:|
| `tiger_sentence` | 98.96% | 99.99% | 100.00% | 0 |
| `liuli_v1_sentence` | 98.94% | 99.99% | 100.00% | 0 |
| `liuli_v2_sentence` | 98.95% | 99.98% | 100.00% | 0 |
| `pinyin` | **50.75%** | **53.50%** | **53.50%** | 0 |

参考 CES 的 L1 4-gram 实测（不是 Hime 指标，但说明 n-gram 的强度与瓶颈）：

- 18.2 亿 token，留出 PPL 48.42；
- oracle 上文下桶内 top-1 91.89%，桶内残差熵 0.374 bit/字；
- 链式 Viterbi 整句 CER 2.37%（λ=0.75）/ 2.18%（λ=1.0）；
- 桶容 13–24 的位置占 41.3%，贡献 56.1% 的错误。

结论：n-gram 已经把局部可预测性吃掉大半；神经模型的增益要落在“排序”和“校准”上，而不是重新发明解码。

### 1.2 全拼 top-10 = 53.5% 先做归因

`pinyin` 的 top-5 与 top-10 完全相同，有一个直接原因：`PinyinTranslator::sentences` 只取 `SENTENCE_HEAD = 5` 条整句候选，整句候选永远进不了第 6–10 位。除此之外，还要区分三种损失：

1. **覆盖损失**：正确句根本不在宽 beam 的候选池里（词表缺词、`SPAN_CANDIDATES=8` 截断、`BEAM_WIDTH=32` 截断、简拼展开不足、`SENTENCE_HEAD=5` 截断）。
2. **排序损失**：正确句在池里，但 n-gram 排名在 top-10 之外。
3. **编码/测评损失**：输入读法或码表本身无法生成正确句（当前 `unencodable = 0`，此项初步排除，但仍需逐句核对）。

因此 W0 的 audit 必须把 `SENTENCE_HEAD`、`BEAM_WIDTH`、`SPAN_CANDIDATES` 三者分开归因，不能只调一个常量。

**审计方法**：

- 对每条测评句，保留当前 `top-10` 作为基线；
- 用更大的 `limit`（例如 100/1000）和更宽的 beam/span 重跑，计算 `oracle@k`；
- 按句长、音节数、简拼比例、生僻字、词表 rank 分桶；
- 同时记录“正确候选首次出现的位置”和“该位置与 top-1 的分数差”。

**判定**：

- 若 `oracle@100` 仍接近 53.5%，主要矛盾是覆盖，不是排序；此时神经重排无法解决问题，应先扩 beam/span、补词表、修简拼展开。
- 若 `oracle@100` 明显高于 53.5%（例如 ≥80%），排序空间存在，神经重排值得做。

### 1.3 为什么不是“先神经 LM 重排，再 beam search”

神经模型在 beam 扩展内部逐位置打分，会把每键的计算量放大到“位置数 × 候选数 × 前向次数”，在 CPU 上很难守住 p99 < 5 ms。v1 采用：

```text
n-gram beam（宽一点，保留 top-N） → 完整候选 → 神经重排 → 展示 top-5
```

如果后续确实需要“神经引导 beam”，只作为独立实验（离线/高端设备），不作为默认路径。

### 1.4 延迟与架构约束

- 按键路径目标：p99 < 5 ms/键（n-gram 部分）。
- 神经重排目标：异步，单次 top-30 重排 p99 ≤ 20 ms；超时直接放弃，保留 n-gram 结果。
- 神经模型不阻塞 `hime_process_key`；不持有全局锁做推理。
- 所有状态留在 Rust；壳只轮询“是否有新响应”。

---

## 2. 目标架构

### 2.1 数据流

```text
按键
  │
  ▼
Session（hime-core）
  │  1. 更新 input_buffer
  │  2. n-gram beam（L1）→ 候选池 top-N + 现有排名
  │  3. 生成 EngineResponse v0（立即返回给壳）
  │  4. 生成 RerankRequest{revision, context, candidates, features}
  ▼
NeuralWorker（hime-core，独立线程）
  │  5. 小 Transformer / 重排头打分
  │  6. 温度/等渗校准
  │  7. 写回 RerankResult{revision, order, confidence}
  ▼
Session 结果槽（按 revision 覆盖，旧结果丢弃）
  │
  ▼
壳定时轮询 hime_poll_session(session_id)
  │  8. 有新 revision → 拿 EngineResponse v1 重新渲染
  │  9. 无新结果 → 保持当前 UI
  ▼
用户继续按键 / 选词 / 上屏
```

### 2.2 组件职责

| 组件 | 职责 | 不做什么 |
|---|---|---|
| `hime-core::ngram` | L1 快速 beam、候选池、基础分数 | 不加载神经模型 |
| `hime-core::neural`（新增） | 模型加载、特征、重排、校准、worker | 不解析按键、不持有会话状态 |
| `hime-core::session` | 输入状态、revision、结果槽、自动上屏 | 不直接做推理 |
| `hime-ffi` | 增加模型状态/轮询 API；JSON 过界 | 不持有模型或候选状态 |
| macOS 壳 | 转发按键、定时轮询、渲染 | 不重排、不校准、不缓存候选 |
| `hime-cli` | 离线测评、模型/教师工具入口 | 不作为运行时依赖 |

### 2.3 非目标

- 不把大模型放进按键路径。
- 不做云端推理；教师模型只在开发机离线使用。
- 不改动码表整条命中的排序规则（SPEC §7.3）。
- 不让神经分数单独触发自动上屏；校准必须先通过假提交率验收。

---

## 3. 工作流

### W0：基线冻结与覆盖率审计（第 1 周）

**任务**

1. 冻结基线：
   - Hime n-gram 模型文件、SHA-256、大小；
   - `data/corpus/sentences.jsonl` 的 SHA-256；
   - `hime-cli eval --all` 的完整输出、机器型号、提交号；
   - 记录 p50/p95/p99 按键延迟与 RSS。
2. 全拼覆盖率审计：
   - 不改默认常量，先通过测试/临时 CLI 参数把 `limit` 放大到 100/1000；
   - 分别记录 `SENTENCE_HEAD=5`、`BEAM_WIDTH=32`、`SPAN_CANDIDATES=8` 三处截断的影响；
   - 统计 `oracle@1/5/10/50/100`；
   - 按句长、音节数、简拼、词表 rank 分桶；
   - 抽样 200 条失败句，人工判断是“缺词”“beam 截断”“`SENTENCE_HEAD` 截断”“排序错误”还是“读法/码表问题”。
3. 形码整句覆盖率审计：
   - 同样计算 `oracle@N`；
   - 记录错误集中在哪些桶/码长/词边 rank。
4. 运行时预研：
   - 用 10M/30M 的假模型（或现成小模型）在 `candle`、`tract`、`ort` 三个候选上做最小 benchmark；
   - 记录构建体积、冷启动、top-30 重排 p50/p99、Metal/CPU 回退。
5. 教师能力确认：
   - 已确认 `/v1/models` 提供 `Qwen3.8-Flash-Next`（4-bit，约 75.3 GB 常驻，524 288 上下文，生成约 20 tok/s）；
   - `/v1/completions` 支持 `echo`、`logprobs`、`top_logprobs`；
   - 注意 `max_tokens=0` 会被忽略并继续生成，评分时用 `max_tokens=1`，只取 prompt 部分的 logprobs。

**交付物**

- `plans/reports/` 下的基线报告（或 PR 说明中的表格）；
- 全拼/形码覆盖率审计表；
- 运行时选型备忘录；
- W0 go/no-go 结论。

**Gate G0**

- 全拼 `oracle@100` 相对 top-10 至少 +15 个百分点，否则先修覆盖，不进入神经重排；
- 形码整句 `oracle@N` 应接近 100%（码表覆盖完整），若明显低于 100%，先查 beam/词图；
- 运行时预研中至少一个候选满足：30M 模型 top-30 重排 p99 ≤ 20 ms（M3 Max），且无必须的动态库。

### W1：语料、去污染与蒸馏数据（第 2–4 周）

**输入**

- `/Users/hertz/workspace/CES/corpus/wudao_10m_completion_dataset.part*.json`（约 32 GB，清洗后约 110 亿字符）；
- `/Users/hertz/workspace/CES/corpus/zhihu_*.jsonl`（真人 UGC）；
- `/Users/hertz/workspace/CES/corpus/baiduzhidao_*.jsonl`（GPT-3.5 合成，标注为 synthetic 子集）；
- Hime 现有 `data/corpus/sentences.jsonl` **只作验收集，不参与训练**。

按你的决定，CES 的 R7 留出纪律不套用到 Hime；但 Hime 自己的验收集仍必须去污染，否则 top-1/CER 不可信。

**任务**

1. 统一抽取：
   - 悟道：`prompt + completion` 重建正文；去掉“继续以下文字”等模板前缀的强依赖；
   - 知乎：`问 + 答`；百度知道：`问 + 答`，打 `synthetic` 标签；
   - 清洗 URL、HTML、控制字符、空白归一、超短/超长/拉丁占比过滤。
2. 近重复去重：
   - 文档级 MinHash（5-gram shingle，Jaccard 阈值约 0.8）；
   - 与 `data/corpus/sentences.jsonl` 做精确子串 + 近似去污染；
   - 记录去重率、污染命中数。
3. 字符级切分：
   - 汉字 = 1 token；ASCII 串小写合并；标点独立；数字可选合并；
   - 词表覆盖 Hime 需要的字符集（至少 20k，建议 32k）；
   - 超界字符映射 UNK，并统计 UNK 率。
4. 数据分片：
   - 按文档哈希分 train / valid / calib / test；
   - test 至少包含：Hime 49 984 句、知乎 OOD 子集、聊天/人名/短句子集；
   - calib 单独切出，不能与 test 重叠。
5. 教师蒸馏数据：
   - 从 n-gram beam 中采样 hard examples：n-gram top-1 错误但正确句在 top-N 内的样本；
   - 另采随机样本，避免只学困难分布；
   - 对每个上下文，用教师对候选序列打分，得到 listwise 软标签；
   - 对采样位置，用教师 `top_logprobs` 得到下一字符分布，做 token-level 蒸馏；
   - 记录教师 tokenization 与字符级 token 的对齐规则；多字 token 只保留可对齐的位置或做边缘化。
6. 教师吞吐预算：
   - 教师生成约 20 tok/s，prompt 处理约 100–200 tok/s；
   - 先做 5k–20k 上下文的 pilot，确认单条请求延迟、批量能力、缓存命中；
   - 教师服务常驻约 75 GB，与学生训练同时跑时注意内存/带宽；优先“先标注、后训练”，或降低并发；
   - 所有教师请求带超时、重试、缓存（key = model + prompt + params）；
   - 不在运行时依赖教师服务。

**交付物**

- 数据统计报告：字符数、文档数、去重率、污染命中、UNK 率；
- train/valid/calib/test 清单与哈希；
- 蒸馏数据集（context、候选、教师分数/排名、token 分布）；
- 200 条人工抽检。

**Gate G1**

- 训练/验收去污染通过；
- 字符级 UNK 率 < 0.1%（以 Hime 验收集计）；
- 教师软标签在 100 条人工抽检上与人类判断一致率 ≥ 90%（排序层面）。

### W2：学生模型（第 5–7 周）

**模型规格**

| 规格 | S | M（主目标） | L（上限实验） |
|---|---:|---:|---:|
| 参数量 | ~10M | ~30M | ~100M |
| 层数 | 6 | 12 | 24 |
| d_model | 256 | 384–512 | 768 |
| heads | 4 | 8 | 12 |
| 上下文 | 256 | 512 | 512 |
| 词表 | 32k | 32k | 32k |
| 量化后体积 | ~10–20 MB | ~30–60 MB | ~100–200 MB |

**架构**

- 字符级 decoder-only Transformer：RoPE、RMSNorm、SwiGLU、tied embedding；
- 主输出：下一字符 logits；
- 重排头（可选）：对 `[context; candidate; features]` 做 listwise scoring；
- 校准头（可选）：输出候选正确概率，或先用温度/等渗回归做后处理。

**训练目标**

1. 语言模型交叉熵（主）；
2. 教师 token-level KL（top-k 分布，采样位置）；
3. 候选 listwise 交叉熵 / KL（hard examples + 随机样本）；
4. 可选的校准损失（Brier / NLL），只在 calib 集上拟合后处理。

**训练环境**

- 本地 M3 Max 137 GB，PyTorch MPS 可用；
- 先训 10M 模型跑通数据/评测闭环，再训 30M；
- 100M 只作为上限实验，不进入首版发布；
- 固定种子、配置、数据哈希；保留 checkpoint 和训练日志。

**评测**

- 留出 PPL（同 tokenizer；不与 BPE 模型直接比）；
- 候选集 top-1 / top-5 / MRR；
- 与 n-gram 分数插值：`score = (1-λ)·ngram + λ·neural`，网格搜索 λ；
- 分域：Hime 验收集、知乎、百度知道、聊天/短句/人名；
- 与教师排序的一致率（蒸馏质量）。

**Gate G2**

- 30M 学生在同留出集上 PPL 相对 n-gram ≤ 0.75×；
- 候选集 top-1 相对 n-gram +5 个百分点以上；
- 或：重排后整句 CER 相对下降 ≥15%；
- 若达不到，先检查数据/蒸馏，再考虑 100M；不要直接进入集成。

### W3：Rust 推理运行时（第 8–9 周）

**候选运行时对比**

| 运行时 | 优点 | 风险 |
|---|---|---|
| `candle` | 纯 Rust、Metal/CPU、易嵌入 | 依赖体积、算子覆盖、量化生态 |
| `tract` | 纯 Rust、ONNX、CPU 稳定 | Metal 支持弱、性能一般 |
| `ort` | ONNX Runtime 成熟、CoreML EP | 动态库/构建复杂、跨平台打包 |
| `burn` | 纯 Rust、wgpu | 生态/算子成熟度 |

**任务**

1. 用同一 30M 模型导出 safetensors / ONNX / GGUF，测：
   - 冷启动、首次推理、稳态 top-30 重排 p50/p95/p99；
   - RSS、模型 mmap 行为、线程数、CPU/GPU 占用；
   - int8/int4 量化的精度损失；
   - 静态链接后的二进制增量。
2. 选定运行时并写下决策记录（ADR）。
3. 定义模型文件格式：
   - 头部：magic、版本、模型规格、词表哈希、量化方式、训练数据版本；
   - 权重：mmap 只读；
   - 校验：加载时校验大小/哈希/词表，失败即回退。
4. 实现 `hime-core::neural` 的内部接口（计划阶段只定义签名，不写代码）：
   - `load(path) -> Result<Model, LoadError>`；
   - `score_batch(context, candidates, features) -> Vec<Score>`；
   - `rerank(request) -> RerankResult`；
   - `calibrate(scores, features) -> Probabilities`。
5. 线程模型：
   - 一个专用 worker 线程 + 有界队列；
   - 每个 session 只保留最新 revision，旧请求合并/取消；
   - 不使用 Tokio；用 `std::sync::mpsc` + `Condvar`/`Mutex`；
   - 推理期间不持有 `Engine` 全局锁。

**Gate G3**

- 30M int8 模型 top-30 重排 p99 ≤ 20 ms（M3 Max）；
- RSS 增量 ≤ 150 MB；
- 冷启动 ≤ 300 ms（可异步预热）；
- 模型缺失/损坏/超时时行为与无神经模型完全一致。

### W4：异步引擎与 FFI（第 8–10 周，与 W3 并行）

**Session 侧**

- 增加单调递增 `revision`；
- 每次 `refresh_candidates` 后生成 `RerankRequest` 快照（不可变）；
- 结果槽按 revision 覆盖；旧结果永远不会应用到新输入；
- 自动上屏仍只在按键事件中决策；异步结果只更新候选顺序/置信度，不主动提交。

**FFI 新增（草案）**

```c
bool hime_set_neural_model_path(const char* path);
char* hime_neural_status(void);          /* JSON，调用方 hime_free_string */
char* hime_poll_session(uint64_t sid);   /* 新响应 JSON，或 NULL */
```

`hime_process_key` 的 `EngineResponse` 增加可选字段：

```json
{
  "revision": 42,
  "neural_pending": true,
  "neural_applied": false
}
```

旧壳忽略新字段即可；新壳在组字期间每 50 ms 轮询一次 `hime_poll_session`。

**应用策略（避免 UI 跳动）**

只有同时满足以下条件才应用异步重排：

- revision 与当前输入一致；
- 用户焦点仍在第 1 页、第 0 个候选；
- 用户已空闲 ≥ 50 ms；
- 新结果与旧结果的首选不同，或置信度变化超过阈值；
- 用户没有翻页/移动焦点/退格。

否则只保存结果，等下一次按键或组字结束时使用；绝不把用户正在看的候选突然换掉。

**测试**

- revision 过期结果丢弃；
- 连续快速按键只保留最后一次；
- 模型缺失/崩溃/超时回退；
- 多 session 隔离；
- 壳轮询不改变任何状态（幂等）。

**Gate G4**

- ABI 兼容测试通过；
- 快速连打 100 键，无旧结果覆盖新输入；
- 异步重排不改变提交文本，只改变顺序/置信度；
- p99 轮询开销 < 0.1 ms。

### W5：重排与置信度校准（第 10–11 周）

**重排特征**

- 神经 LM 分数 / 重排头分数；
- n-gram 分数、top1-top2 margin、候选熵；
- beam mass / 路径份额；
- 候选长度、词边数、码长、词表 rank；
- 上下文长度、是否句首、是否专名/数字/英文；
- 用户 n-gram 分数（若启用）。

**重排策略**

1. 先做 **listwise 重排**：对 top-N 完整候选做 softmax，输出新顺序；
2. 与 n-gram 分数插值，λ 在 valid 集上网格搜索；
3. 保留“码表整条命中不重排”的规则；
4. 只对生成候选重排；整条码表命中的候选保持词库序；
5. 若神经分数与 n-gram 冲突过大，按置信度阈值回退到 n-gram。

**置信度校准**

- 标签：候选/前缀是否正确（来自验收集 + 教师伪标签 + 用户选择日志，若未来有授权数据）；
- 方法：温度缩放 / 等渗回归 / 小 MLP，优先可解释、单调；
- 指标：ECE、Brier、NLL、可靠性曲线；
- 自动上屏：在独立 calib 集上标定 τ，报告假提交率、提交延迟、冲刷 CER；
- 硬约束：校准不改变已提交文本；低置信时宁可延迟。

**Gate G5**

- 全拼 top-1 相对 +5 个百分点，或 top-5 +8 个百分点；
- 形码整句 CER 相对 −15%，且 top-1 不下降；
- 自动上屏假提交率 ≤ 0.5%，ECE ≤ 0.05；
- 重排后用户选中第 1 候选的比例不下降。

### W6：打包、灰度与回滚（第 12 周）

**任务**

1. 模型打包：
   - 首版建议**可选模型包**（不随主 bundle 强制分发），避免安装包膨胀；
   - 模型文件放用户数据目录或应用资源目录，按 `find_model_path` 同样的优先级查找；
   - 模型缺失时完全回退 n-gram。
2. 开关：
   - 配置项 `neural_rerank`、`neural_confidence`（默认关闭）；
   - 面板显示模型状态、路径、版本、延迟；
   - CLI `--neural-model`、`--no-neural` 便于 A/B。
3. 灰度：
   - 先 CLI/离线测评；
   - 再开发者自用；
   - 再 opt-in 用户；
   - 最后才考虑默认开启。
4. 回滚：
   - 删除/移走模型文件即回退；
   - 配置开关可关闭；
   - 运行时崩溃隔离在 worker，不影响按键路径。
5. 隐私：
   - 本地推理，不上传用户输入；
   - 教师服务只在开发机使用；
   - 若未来收集用户选择日志，必须显式授权并脱敏。

**Gate G6**

- 安装包增量在可接受范围（建议 ≤ 60 MB 模型 + ≤ 20 MB 二进制）；
- 关闭开关后行为与当前版本逐位一致；
- 连续 2 小时打字无崩溃/无内存增长；
- 回滚演练通过。

---

## 4. 里程碑与验收门

| 阶段 | 时间 | 交付物 | 验收门 |
|---|---|---|---|
| P0 | 第 1 周 | 基线、覆盖率审计、运行时预研、教师 probe | G0：全拼 oracle@100 ≥ top-10 + 15 pp；30M 重排 p99 ≤ 20 ms 的可行路径 |
| P1 | 第 2–4 周 | 语料、去污染、蒸馏数据、10M 学生 | G1：去污染通过；教师排序抽检 ≥ 90% |
| P2 | 第 5–7 周 | 30M 学生、离线重排报告 | G2：PPL ≤ 0.75×；候选 top-1 +5 pp 或 CER −15% |
| P3 | 第 8–10 周 | Rust 运行时、异步 FFI、集成 | G3/G4：p99 ≤ 20 ms、RSS ≤ 150 MB、无旧结果覆盖 |
| P4 | 第 10–11 周 | 校准模型、自动上屏评估 | G5：假提交 ≤ 0.5%、ECE ≤ 0.05 |
| P5 | 第 12 周 | 打包、开关、灰度、回滚 | G6：可回退、无崩溃、包体达标 |

**停止条件**

- G0 覆盖率不达标：停止神经重排，先修 beam/词表/简拼；
- G2 学生打不过 n-gram：停止集成，保留研究结论；
- G3 延迟/内存不达标：降级为离线教师/仅校准，不进入按键路径；
- G5 校准不达标：只做候选重排，不做自动上屏校准。

---

## 5. 风险与缓解

| 风险 | 概率 | 影响 | 缓解 |
|---|---|---|---|
| 全拼瓶颈是候选覆盖，不是排序 | 高 | 神经重排收益接近 0 | W0 先做 oracle@k；先扩 beam/span/词表 |
| 30M 学生打不过成熟 3-gram | 中 | 项目无收益 | 先 10M 跑通；用教师蒸馏/硬样本；必要时 100M 仅离线 |
| 教师 tokenization 与字符级不对齐 | 高 | 蒸馏标签噪声 | 只保留单字 token；多字 token 边缘化；人工抽检 |
| 教师吞吐低（约 20 tok/s） | 高 | 数据规模受限 | 采样 hard examples；缓存；批量；先 5k–20k 上下文 |
| Rust 运行时体积/构建复杂 | 中 | 打包/维护成本 | candle/tract 预研；纯 Rust 优先；模型可选 |
| 异步结果造成 UI 跳动 | 中 | 体验下降 | revision + 焦点/页码/空闲门控；只在新按键时应用 |
| 校准过拟合 | 中 | 假提交率上升 | 独立 calib 集；温度/等渗优先；报告置信区间 |
| 训练语料与 Hime 验收集重叠 | 中 | 指标虚高 | 精确 + 近重复去污染；保留污染报告 |
| 百度知道合成文风主导 | 中 | 域偏移 | 打 synthetic 标签；低权重；单独消融 |
| 模型/教师许可 | 低–中 | 分发风险 | 记录许可证；教师只离线；模型可替换 |

---

## 6. 开放问题

1. 首版先做全拼还是形码整句？建议全拼（收益空间大），形码整句作为第二目标。
2. 模型是随包分发还是可选下载？建议可选，避免主安装包膨胀；离线场景可随包。
3. 置信度校准是否用于全拼？全拼当前不自动上屏，首版只做候选重排；校准先服务形码整句自动上屏。
4. 教师模型许可证是否允许蒸馏产物分发？需要确认。
5. 是否需要为 pinyin 增加“宽 beam 仅异步路径”模式？需要在 W0 测延迟。
6. 是否保留用户 n-gram 与神经分数的混合？建议保留，作为特征/回退。
7. 评测集是否加入真实聊天/人名/短句？当前 `sentences.jsonl` 偏书面；建议补一个小型域内集。

---

## 7. 附录

### 7.1 关键路径

- Hime 验收集：`data/corpus/sentences.jsonl`（49 984 行）
- Hime 源句：`docs/test_sentences_50k.txt`
- Hime n-gram：`~/.config/hime/sentence-ngram.hng` 或 `data/sentence-ngram.hng`（视部署）
- 全拼词表：`data/schemes/pinyin/py.hdict` / `py.hidx`
- CES 训练分片：`/Users/hertz/workspace/CES/corpus/out/train/part*.txt`
- CES 原始语料：`/Users/hertz/workspace/CES/corpus/wudao_*.json`、`zhihu_*.jsonl`、`baiduzhidao_*.jsonl`

### 7.2 基线命令

```bash
cargo run -p hime-cli -- eval --all
cargo run -p hime-cli -- eval --scheme data/schemes/pinyin --verbose
cargo test -p hime-core
```

### 7.3 教师服务 probe 记录

- `GET http://127.0.0.1:11234/v1/models`：
  - `Qwen3.8-Flash-Next`，`loaded: true`，`bytes_resident ≈ 75.3 GB`，`context_length = 524288`，`quantization = 4-bit`，`engines = ["mlx"]`。
- `POST /v1/completions`：
  - 支持 `echo`、`logprobs`、`top_logprobs`；
  - `max_tokens=0` 不会停止生成，评分用 `max_tokens=1`；
  - 示例：`prompt="今天天气真"` 返回 `今天/天气/真/不错` 的 token logprobs 与 top_logprobs。
- 评分协议（计划）：
  1. `prompt = context + candidate`；
  2. `echo=true`、`max_tokens=1`、`temperature=0`、`logprobs=5`；
  3. 只取 candidate 对应 token 的 `token_logprobs` 求和；
  4. 对 token 边界做对齐校验；多字 token 做边缘化或丢弃；
  5. 同一 `(model, prompt, params)` 缓存结果。

### 7.4 指标定义

- **top-1 / top-5 / top-10**：正确整句在候选列表中的位置。
- **oracle@k**：正确整句是否出现在前 k 个候选（用于区分覆盖 vs 排序）。
- **CER**：整句字符错误率；固定切分下只有替代错误。
- **ECE**：置信度校准误差；越低越好。
- **假提交率**：自动上屏后又被判定错误的字符 / 已提交字符。
- **p99**：按键路径或重排路径的 99 分位延迟。

### 7.5 决策记录（待补）

- ADR-001：运行时选型（candle / tract / ort）。
- ADR-002：模型大小（10M / 30M / 100M）。
- ADR-003：模型分发方式（随包 / 可选下载）。
- ADR-004：全拼宽 beam 策略（默认 / 仅异步路径）。
