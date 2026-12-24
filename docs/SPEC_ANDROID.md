# Android InputMethodService (Kotlin) 宿主层规格书

## 1. 目录结构 (`platforms/android/`)

- `build.sh`：一键交叉编译 Rust `libhime_ffi.so`（始终 `--release` + `llvm-strip`，默认 `arm64-v8a` + `x86_64`，可通过 `HIME_ANDROID_ABIS` 指定）、同步内置方案与双拼资产、运行单元测试并打包 Debug / Release APK（支持 `--release`、`--debug-sign`、`--install`、`--skip-tests`）。
- `settings.gradle.kts` / `build.gradle.kts` / `gradle.properties` / `gradlew`：Gradle 8.10.2 + AGP 8.7.3 + Kotlin 2.0.21 工程配置（`minSdk 26` / `compileSdk 35` / `targetSdk 35`）。
- `app/src/main/AndroidManifest.xml` 与 `res/xml/method.xml`：注册 `HimeApplication`、启动页 `MainActivity` 与系统输入法服务 `HimeInputMethodService`（`zh_CN` 键盘子类型、`settingsActivity` 指向 `MainActivity`），声明 `INTERNET`、`ACCESS_NETWORK_STATE` 与 `RECORD_AUDIO` 权限（仅在魔搭模型下载、自定义 OpenAI API 语音转写与语音听写时使用），并通过 `res/xml/network_security_config.xml` 允许访问用户配置的本地/局域网 HTTP 语音推理服务（如 `mlx-serve`）。
- `app/src/main/res/drawable/` 与 `mipmap-anydpi-v26/`：与 macOS 一致的微笑 H 矢量自适应图标（`#17A99A` → `#0E8078` 渐变底 + 白色标记）。
- `engine/`（引擎桥接与配置持久化，不含任何打字状态）：
  - `NativeEngine.kt`：纯 JNI 声明与 `SPEC §2.1` 键码/修饰键常量，加载 `libhime_ffi.so`。
  - `EngineModels.kt`：`EngineResponse`、`EngineCandidate`、`DiffSpan`、`EngineConfig`、`SchemeInfo`、`ModelStatus`、`ModelsStatus`、`ModelImportReport`、`RerankStatus`、`ModelDownloadState`、`UserNgramStatus`、`UserNgramQueryResult`、`TypingStatsSnapshot` 的零外部依赖 JSON 镜像。
  - `KeyMapper.kt`：Android 实体键盘 `KeyEvent` 与软键盘字符到 Hime `(keyCode, modifiers)` 的纯函数映射。
  - `PreferencesStore.kt`：`SharedPreferences` 持久化（方案 ID、引擎配置回放、自定义模型路径、首次模型引导关闭状态及纯壳层键盘外观与自定义上下划符号偏好）。
  - `SwipeBindings.kt`：主键盘 28 个键位（26 字母 + `,` + `.`）的默认/自定义上下划符号映射、JSON 持久化编解码与魔然 `;` 快符静态速查表。
  - `ModelDownloader.kt`：零第三方依赖的 `HttpURLConnection` 流式 HTTPS 下载器（显式处理魔搭社区 302 跨域重定向至 LFS CDN、边下边算 SHA-256 并核对服务端摘要头、支持协程即时取消与临时文件清理）。
  - `HimeEngineManager.kt`：进程级引擎引导器（首次/升级解压 `assets/` 到 `filesDir/bundled/`、调用 `hime_set_data_dir` / `hime_set_bundled_dir`、合并扫描内置与用户方案、后台一次性构建 `py.hidx`、魔搭模型在线下载、SAF 多文件离线导入 `.hng`/`.h4d`、模型移除、配置与统计刷新）。
- `ime/`（无状态输入法壳层与自绘键盘）：
  - `HimeInputMethodService.kt`：继承 `InputMethodService`，独占与 `InputConnection` 的交互；所有按键经 `NativeEngine.processKey` 交 Rust，按返回的 `EngineResponse` 批量更新 `commitText` / `setComposingText` 与候选栏。
  - `CandidateStripView.kt`：空闲态与组字态**严格统一固定高度（56dp）**的顶部条；空闲态提供可横滑快捷工具栏（设置、方案切换、双拼 `; 快符`、反查 `` ` ``、中/英标点切换）与右侧收起键；组字态提供编码行（双拼自动展示 `//造词` 快捷胶囊）、翻页控件、差异标色候选条，以及 `; 〔快符〕` 待机态下的可点选快符条。
  - `KeyboardLayout.kt`：26 键中文（含小鹤/自然码双拼韵母提示与可自定义上下划符号）、26 键英文、符号两页与数字小键盘的纯数据布局。
  - `KeyboardOverlayView.kt`：同窗口零 IPC 的 60/90/120Hz Canvas 悬浮动画层（替代 `PopupWindow`），绘制按键/上下划变形气泡、空格光标定位 HUD、退格滑动逐字/逐码删除撤销丝滑飘带与上划动作提示。
  - `TextEditHelper.kt`：基于 `BreakIterator` 的 Unicode 字素簇切分、删至行首提取与宿主撤销删除栈纯函数工具。
  - `HimeKeyboardView.kt`：低延迟 Canvas 自绘触控键盘（按下即刻触发 `KEYBOARD_PRESS` 触感反馈消除抬手延迟、双拇指连打、主键盘上下划符号、空格键左右划丝滑光标定位、**长按空格触发语音输入（按住说话松手转写、上滑取消、右滑锁定免提）**、删除键左/右/上划手势、退格连发与浅/深色自适应）。
  - `VoicePanelView.kt`：同窗口等高语音听写面板（按住空格期间透传触控保证松手与滑势不断裂），内嵌 60/90/120Hz Canvas 驱动的 43×9 Rust 声波点阵、实时流式字幕、取消/锁定/完成控制与麦克风权限引导。
- `voice/`（本地离线 + OpenAI API + 系统语音运行时）：
  - `VoiceModels.kt`：`crates/hime-voice` 全部 JSON 结构的零依赖镜像。
  - `VoiceAudioCapture.kt`：16 kHz 单声道 `AudioRecord` 实时采音、RMS/Peak dBFS 电平计量、媒体音频焦点压低/暂停及 Rust 程序化 8 套提示音效播放。
  - `VoiceOpenAIASR.kt`：OpenAI 兼容 `/v1/audio/transcriptions` 与 `/v1/models` 客户端（含 16 kHz WAV 编码、静音门限、multipart 上传、Bearer 鉴权与可选 LLM 润色）。
  - `VoiceAndroidSpeech.kt`：Android 系统 `SpeechRecognizer` 免下载兜底桥接。
  - `VoiceManager.kt`：进程级语音协调器，复用 `ModelDownloader` 实现仅限 `https://*.modelscope.cn` 的魔搭社区语音模型下载（自动配套 Silero VAD v6.2 与流式 SHA-256 校验）、SAF 导入本地 GGUF、语音历史管理、回放与换模型重新转写。
- `ui/`（Jetpack Compose + Material 3 伴生设置应用）：
  - `HimeTheme.kt`：基于 Hime 青绿色系的 Material 3 浅/深色主题。
  - `MainActivity.kt`：五标签导航壳层（首页 / 设置 / 双拼 / 语音 / 高级）、错误提示横幅与首次使用缺模型引导弹窗（`ModelOnboardingDialog`），支持从键盘直达「语音」标签并拉起系统麦克风授权。
  - `VoiceScreen.kt`：语音工作台（麦克风权限引导、魔搭社区 10 款本地模型下载与管理、自定义 OpenAI API 编辑器含 `mlx-serve (11234)` 预设与 `/v1/models` 自动拉取、自定义词表与替换规则、「试一试」实时预览、历史记录搜索/回放/换模型重转写与听写统计）。
  - `HomeScreen.kt`：系统启用与切换状态实时检测、缺模型/下载进度引导卡、内置打字测试框、引擎与 `.hng`/`.h4d`/`.hidx` 状态卡。
  - `SettingsScreen.kt` & `SwipeBindingsEditorDialog.kt`：方案码表切换、编码规则（遵循 `type = 3` 置灰词码长约束）、标点与自动空格、候选数与键盘外观设置，以及可视化主键盘上下划符号自定义编辑器。
  - `ShuangpinScreen.kt`：完整魔然风格双拼配置（混输/辅筛/纯双拼、飞键、8 组模糊音、音形简码、辅筛与全套滤镜提示）。
  - `AdvancedScreen.kt`：魔搭社区整句模型管理（`sentence-ngram.hng` 与 `sentence-delta4.h4d` 状态、在线一键下载与实时进度/取消、SAF 多文件离线导入、移除）、打字数据指标、用户自学习模型 (`user.hng`) 检索/删除/保存/清空。

## 2. 跨语言边界与移动端专项设计

1. **胖内核、无状态壳层（AGENTS.md §1）**
   - `crates/hime-ffi` 新增 `cdylib` 产物，在 `#[cfg(target_os = "android")]` 下直接导出 `Java_com_hime_ime_engine_NativeEngine_*` JNI 入口（零 CMake / 零外部 Rust JNI crate 依赖），所有方法仅为现有 `hime_*` C ABI 的薄转发。
   - Kotlin 壳层不维护任何编码缓冲、候选窗口、页码、焦点或标点配对态；点选候选回灌数字键 `49 + index`，点选翻页回灌 `-`（45）/ `=`（61），焦点转移或结束输入通过向 Rust 发送 `KEY_ENTER`（13）收口。

2. **UTF-16 JNI 字符串安全传递**
   - Android ART 的 `NewStringUTF` / `GetStringUTFChars` 使用 Modified UTF-8，遇到 4 字节 UTF-8（如 Emoji `😀`、CJK 扩展区 B–H `𠀀`）会触发 ART 致命崩溃。
   - `crates/hime-ffi/src/android_jni.rs` 统一采用 JNI 1.2+ 冻结的 UTF-16 接口（`NewString` / `GetStringLength` / `GetStringRegion`，并经 NDK 27 `<jni.h>` `_Static_assert` 验证槽位索引），完整兼容全部 Unicode 标量。

3. **线程安全目录配置与资产布局**
   - Android 进程无可读写的 `$HOME`，且多线程 ART 环境下调用 `setenv` 存在未定义行为。
   - `hime-core::paths` 新增线程安全的进程级覆盖 `set_config_dir_override` / `set_bundled_dir_override`（经 `hime_set_data_dir` / `hime_set_bundled_dir` 暴露）：
     - 用户数据目录：`<filesDir>/hime/`（存放用户方案 `schemes/`、导入的 `sentence-ngram.hng`、`userNgram/user.hng`、`statistics/typing.json`、`shuangpin/pins.json` 等）。
     - 内置资源目录：`<filesDir>/bundled/`（首次启动或版本升级时从 APK `assets/` 解压 `schemes/` 与 `shuangpin/`）。用户目录自定义方案亦自动回退查找内置 `pinyin` 与 `shuangpin/` 资产。

4. **轻量 APK、端侧 `.hidx` 构建与首次使用模型获取**
   - 全拼预编译索引 `py.hidx` 体积约 116 MB，不打进 APK；APK 仅随包携带 11 MB 压缩 `py.hdict` 及其他方案/双拼资产（总资产约 20 MB）。
   - 首次启动后，`HimeEngineManager` 在后台 IO 线程调用 `hime_ensure_pinyin_index`（`PinyinLexicon::ensure_index`）原子生成 `py.hidx`；此后每次冷启动直接 `mmap` 映射，毫秒级就绪且低堆内存占用。
   - **首次使用模型引导**：引导完成后若 `NativeEngine.modelsStatus()` 检测到 `<filesDir>/hime/` 缺少 `sentence-ngram.hng` 或 `sentence-delta4.h4d` 且用户未关闭首次引导，`MainActivity` 自动弹出 `ModelOnboardingDialog`，支持：
     1. **在线下载全部模型**：在应用级 IO 协程（切换标签或旋屏不中断）经 `ModelDownloader` 从魔搭社区（`https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram`）流式下载至 `<filesDir>/hime/` 临时文件，校验长度与服务端 SHA-256 后经 `NativeEngine.importModel(move_file = true)` 校验二进制格式头并原子落盘，完成后自动重载当前方案（3-gram 整句与 4-gram 重排立即生效）；
     2. **离线导入模型**：通过 `ActivityResultContracts.OpenMultipleDocuments` 一次选择一个或多个本地 `.hng` / `.h4d` 文件，写入暂存后交 Rust 校验识别并原子落盘。
   - 输入法服务进程（`HimeInputMethodService`）本身绝不发起网络请求；所有网络访问仅在设置应用内由用户显式触发。

## 3. 输入法生命周期与按键路由

- **光标上下文同步**：每次空闲态按键前与 `onStartInput` / `onUpdateSelection` 时通过 `InputConnection.getTextBeforeCursor(2, 0)` 提取光标前最近 Unicode 码位并同步至 `NativeEngine.setContextChar`，确保 `auto_space`（中英/数字自动空格）与 `english_punct_after_alnum`（如 `12:30`）在跨应用、移动光标与切换中英文后保持准确。
- **编辑器适配**：`onStartInput` 按 `EditorInfo.inputType` 自动在数字/电话框切数字键盘、在密码/URL/邮箱框默认切英文直通，并按 `imeOptions` 更新回车键动作标签（搜索/发送/前往/下一项/完成/换行）。
- **实体键盘支持**：`onKeyDown` 通过 `KeyMapper.mapHardwareKey` 完整映射方向键、翻页键、Shift+字母与 `Ctrl+*` 组合键（魔然双拼实时快捷键全部可用，空闲态透传宿主）；`Shift+Space` 快速切换中/英模式。
- **渲染防闪烁与统一高度**：`renderResponse` 使用 `InputConnection.beginBatchEdit()` / `endBatchEdit()` 原子提交 `commitText` 与 `setComposingText`；`CandidateStripView` 通过 `STRIP_HEIGHT_DP = 56` 在空闲态与组字态锁定一致高度，杜绝开始输入/上屏时的键盘高度跳动。
- **低延迟触感与移动端手势**：
  - 按键触感在 `ACTION_DOWN` / `ACTION_POINTER_DOWN` 瞬间调用 `KEYBOARD_PRESS`（API 27+），配合同窗口 `KeyboardOverlayView` 消除 `PopupWindow` 窗口 IPC，杜绝抬手触感延迟。
  - **空格左右划与长按语音**：按下空格在触发长按前左右滑动超过 `10dp` 平滑过渡为光标定位轨道滑块（支持边缘续滑）；按住空格稳停达到设定长按时长（默认 `450 ms`，可在「语音」或「设置 → 键盘手势」按 `200–1000 ms` 自由调节）震动进入语音听写态并展开等高声波点阵面板——松手自动转写并直接 `commitText` 上屏、按住上滑超过 `44dp` 松手取消、按住右滑超过 `64dp` 松手锁定免提继续说话；空闲工具栏亦提供「🎤 语音」免提入口（长按直达语音设置）。原长按空格切换输入法已保留在 `中/En` 键长按与系统导航栏地球图标上。
  - **退格手势**：preedit 无编码时左划按字素簇逐字删除、右划逐字撤销删除（含贴近右边缘续滑）、上划从光标删至行首；preedit 有编码时左划发送 `KEY_BACKSPACE` 逐编码删除（触底钳位不误删正文）、右划发送 `KEY_UNDO_DELETE`（`0x21B6`）交 Rust 逐编码撤销删除、上划发送 `KEY_ESCAPE` 直接清空编码。
  - **主键盘上下划与双拼 `;` / `//` 提效**：26 键与 `,` / `.` 全部支持上下划输入符号并可在设置中可视化自定义；默认将 `;` 置于 `,` / `l` 上划、`/` 置于 `.` / `m` 上划、`//` 置于 `.` / `m` 下划，并配合空闲工具栏 `; 快符`、快符点选条及组字编码行 `//造词` 按钮。
  - **免切换输入与 BYOK（`switchless/` + `SwitchlessScreen.kt`）**：通过 `NativeEngine.switchlessDispatch`（UTF-16 JNI）复用 Rust 全套免切换引擎。空闲工具栏提供「✨ 免切」开关（长按直达免切换与 BYOK 配置页）；开启后软/硬键盘普通按键直接写入纯 ASCII（密码与数字框自动豁免）并同步至 Rust Shadow Buffer，`CandidateStripView` 在严格保持 `56dp` 固定高度内展示色标实时解码预览、路由徽标、可点选候选、`转换`（长按或 `⋯` 展开 `1 转换 · 2 润色 · 3 解释 · 撤销` 动作条）、4 档润色版本选择条、只读解释横幅（支持一键复制）与 `取消` 控制；实体键盘同步支持 `Caps Lock` 单/双击、`1..4` 快捷选择与 `Alt + Enter` 强制 AI 转换；替换经 `InputConnection.beginBatchEdit` + `deleteSurroundingText` + `commitText` 原子完成。

## 4. 构建与验证

环境要求：JDK 17、Android SDK（API 35 + Build-Tools 35.0.0）、Android NDK（27+）以及 Rust Android 目标（`rustup target add aarch64-linux-android x86_64-linux-android`）。

```bash
# 编译 arm64-v8a + x86_64 原生库、运行 Kotlin 单元测试并构建 Debug APK
platforms/android/build.sh

# 仅构建单 ABI（加快本地迭代）
HIME_ANDROID_ABIS=arm64-v8a platforms/android/build.sh

# 构建并直接通过 adb 安装到真机/模拟器（Debug 包）
platforms/android/build.sh --install

# 构建经过 R8 混淆压缩、关闭 debuggable 的本地可安装 Release 优化包
platforms/android/build.sh --release --debug-sign --install
```

安装后打开「嗨输入法」应用，按首页两步引导在系统设置中启用并切换即可使用。首次打开若检测到数据目录缺少整句语言模型，应用会自动提示从魔搭社区在线下载全部模型（`sentence-ngram.hng` + `sentence-delta4.h4d`）或通过系统文件选择器离线导入本地模型文件；此后也可随时在「首页」引导卡或「高级 → 整句语言模型」管理模型。
