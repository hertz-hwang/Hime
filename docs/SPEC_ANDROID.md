# Android InputMethodService (Kotlin) 宿主层规格书

## 1. 目录结构 (`platforms/android/`)

- `build.sh`：一键交叉编译 Rust `libhime_ffi.so`（默认 `arm64-v8a` + `x86_64`，可通过 `HIME_ANDROID_ABIS` 指定）、同步内置方案与双拼资产、运行单元测试并打包 Debug / Release APK（支持 `--release`、`--install`、`--skip-tests`）。
- `settings.gradle.kts` / `build.gradle.kts` / `gradle.properties` / `gradlew`：Gradle 8.10.2 + AGP 8.7.3 + Kotlin 2.0.21 工程配置（`minSdk 26` / `compileSdk 35` / `targetSdk 35`）。
- `app/src/main/AndroidManifest.xml` 与 `res/xml/method.xml`：注册 `HimeApplication`、启动页 `MainActivity` 与系统输入法服务 `HimeInputMethodService`（`zh_CN` 键盘子类型、`settingsActivity` 指向 `MainActivity`）。
- `app/src/main/res/drawable/` 与 `mipmap-anydpi-v26/`：与 macOS 一致的微笑 H 矢量自适应图标（`#17A99A` → `#0E8078` 渐变底 + 白色标记）。
- `engine/`（引擎桥接与配置持久化，不含任何打字状态）：
  - `NativeEngine.kt`：纯 JNI 声明与 `SPEC §2.1` 键码/修饰键常量，加载 `libhime_ffi.so`。
  - `EngineModels.kt`：`EngineResponse`、`EngineCandidate`、`DiffSpan`、`EngineConfig`、`SchemeInfo`、`ModelStatus`、`UserNgramStatus`、`UserNgramQueryResult`、`TypingStatsSnapshot` 的零外部依赖 JSON 镜像。
  - `KeyMapper.kt`：Android 实体键盘 `KeyEvent` 与软键盘字符到 Hime `(keyCode, modifiers)` 的纯函数映射。
  - `PreferencesStore.kt`：`SharedPreferences` 持久化（方案 ID、引擎配置回放、自定义模型路径及纯壳层键盘外观偏好）。
  - `HimeEngineManager.kt`：进程级引擎引导器（首次/升级解压 `assets/` 到 `filesDir/bundled/`、调用 `hime_set_data_dir` / `hime_set_bundled_dir`、合并扫描内置与用户方案、后台一次性构建 `py.hidx`、SAF `.hng` 模型导入、配置与统计刷新）。
- `ime/`（无状态输入法壳层与自绘键盘）：
  - `HimeInputMethodService.kt`：继承 `InputMethodService`，独占与 `InputConnection` 的交互；所有按键经 `NativeEngine.processKey` 交 Rust，按返回的 `EngineResponse` 批量更新 `commitText` / `setComposingText` 与候选栏。
  - `CandidateStripView.kt`：空闲态快捷工具栏（设置、方案切换弹窗、反查 `` ` ``、中/英标点切换、收起键盘）与组字态编码行、翻页控件（`‹ n/m ›`）、差异标色候选条及可展开候选网格。
  - `KeyboardLayout.kt`：26 键中文（含小鹤/自然码双拼韵母提示与长按副字符）、26 键英文、符号两页与数字小键盘的纯数据布局。
  - `HimeKeyboardView.kt`：低延迟 Canvas 自绘触控键盘（双拇指连打、气泡预览、长按副字符、退格连发、触感反馈与浅/深色自适应）。
- `ui/`（Jetpack Compose + Material 3 伴生设置应用）：
  - `HimeTheme.kt`：基于 Hime 青绿色系的 Material 3 浅/深色主题。
  - `MainActivity.kt`：四标签导航壳层（首页 / 设置 / 双拼 / 高级）与错误提示横幅。
  - `HomeScreen.kt`：系统启用与切换状态实时检测、内置打字测试框、引擎与 `.hidx` 索引状态卡。
  - `SettingsScreen.kt`：方案码表切换、编码规则（遵循 `type = 3` 置灰词码长约束）、标点与自动空格、候选数与键盘外观设置。
  - `ShuangpinScreen.kt`：完整魔然风格双拼配置（混输/辅筛/纯双拼、飞键、8 组模糊音、音形简码、辅筛与全套滤镜提示）。
  - `AdvancedScreen.kt`：整句 `.hng` 模型状态与 SAF 导入/移除、打字数据指标、用户自学习模型 (`user.hng`) 检索/删除/保存/清空。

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

4. **轻量 APK 与端侧首次构建 `.hidx`**
   - 全拼预编译索引 `py.hidx` 体积约 116 MB，不打进 APK；APK 仅随包携带 11 MB 压缩 `py.hdict` 及其他方案/双拼资产（总资产约 20 MB）。
   - 首次启动后，`HimeEngineManager` 在后台 IO 线程调用 `hime_ensure_pinyin_index`（`PinyinLexicon::ensure_index`）原子生成 `py.hidx`；此后每次冷启动直接 `mmap` 映射，毫秒级就绪且低堆内存占用。

## 3. 输入法生命周期与按键路由

- **光标上下文同步**：每次空闲态按键前与 `onStartInput` / `onUpdateSelection` 时通过 `InputConnection.getTextBeforeCursor(2, 0)` 提取光标前最近 Unicode 码位并同步至 `NativeEngine.setContextChar`，确保 `auto_space`（中英/数字自动空格）与 `english_punct_after_alnum`（如 `12:30`）在跨应用、移动光标与切换中英文后保持准确。
- **编辑器适配**：`onStartInput` 按 `EditorInfo.inputType` 自动在数字/电话框切数字键盘、在密码/URL/邮箱框默认切英文直通，并按 `imeOptions` 更新回车键动作标签（搜索/发送/前往/下一项/完成/换行）。
- **实体键盘支持**：`onKeyDown` 通过 `KeyMapper.mapHardwareKey` 完整映射方向键、翻页键、Shift+字母与 `Ctrl+*` 组合键（魔然双拼实时快捷键全部可用，空闲态透传宿主）；`Shift+Space` 快速切换中/英模式。
- **渲染防闪烁**：`renderResponse` 使用 `InputConnection.beginBatchEdit()` / `endBatchEdit()` 原子提交 `commitText` 与 `setComposingText`，支持顶码连打与暂存半角标点原地替换。

## 4. 构建与验证

环境要求：JDK 17、Android SDK（API 35 + Build-Tools 35.0.0）、Android NDK（27+）以及 Rust Android 目标（`rustup target add aarch64-linux-android x86_64-linux-android`）。

```bash
# 编译 arm64-v8a + x86_64 原生库、运行 Kotlin 单元测试并构建 Debug APK
platforms/android/build.sh

# 仅构建单 ABI（加快本地迭代）
HIME_ANDROID_ABIS=arm64-v8a platforms/android/build.sh

# 构建并直接通过 adb 安装到真机/模拟器
platforms/android/build.sh --install
```

安装后打开「嗨输入法」应用，按首页两步引导在系统设置中启用并切换即可使用；如需启用「琉璃整句」或全拼/双拼整句解码，可在「高级 → 整句语言模型」通过系统文件选择器导入 `.hng` 模型文件。
