package com.hime.ime.engine

import android.content.Context
import android.content.res.AssetManager
import android.util.Log
import com.hime.ime.BuildConfig
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream

enum class PinyinIndexState {
    IDLE,
    BUILDING,
    READY,
    FAILED,
}

data class EngineSnapshot(
    val ready: Boolean = false,
    val loading: Boolean = true,
    val error: String? = null,
    val schemes: List<SchemeInfo> = emptyList(),
    val activeSchemeDir: String? = null,
    val config: EngineConfig = EngineConfig(),
    val modelStatus: ModelStatus = ModelStatus(),
    val userNgramStatus: UserNgramStatus = UserNgramStatus(),
    val typingStats: TypingStatsSnapshot = TypingStatsSnapshot(),
    val shellPrefs: ShellPreferences = ShellPreferences(),
    val pinyinIndexState: PinyinIndexState = PinyinIndexState.IDLE,
    val dataDirPath: String = "",
) {
    val activeScheme: SchemeInfo?
        get() = schemes.firstOrNull { it.dir == activeSchemeDir }
}

/**
 * Process-wide lifecycle & preferences coordinator between Android shells
 * (`HimeInputMethodService`, `MainActivity`) and the Rust engine (`NativeEngine`).
 *
 * Holds zero typing state: every keystroke and candidate query goes straight
 * from `HimeInputMethodService` to `NativeEngine.processKey(sessionId, ...)`.
 */
object HimeEngineManager {
    private const val TAG = "HimeEngineManager"
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val opMutex = Mutex()

    private lateinit var appContext: Context
    private lateinit var prefsStore: PreferencesStore
    private lateinit var userDataDir: File
    private lateinit var bundledDir: File

    private val _state = MutableStateFlow(EngineSnapshot())
    val state: StateFlow<EngineSnapshot> = _state.asStateFlow()

    @Volatile
    private var bootstrapped = false

    fun initialize(context: Context) {
        if (bootstrapped) return
        synchronized(this) {
            if (bootstrapped) return
            appContext = context.applicationContext
            prefsStore = PreferencesStore(appContext)
            userDataDir = File(appContext.filesDir, "hime")
            bundledDir = File(appContext.filesDir, "bundled")
            _state.value = _state.value.copy(
                shellPrefs = prefsStore.readShellPreferences(),
                dataDirPath = userDataDir.absolutePath,
            )
            bootstrapped = true
        }
        scope.launch { bootstrapInternal() }
    }

    /** Ensure the engine is initialized synchronously (called off main thread or during IME bind). */
    suspend fun awaitReady(): Boolean {
        if (_state.value.ready) return true
        bootstrapInternal()
        return _state.value.ready
    }

    private suspend fun bootstrapInternal() = opMutex.withLock {
        if (_state.value.ready) return
        _state.value = _state.value.copy(loading = true, error = null)

        if (!NativeEngine.ensureLoaded()) {
            val msg = "无法加载 libhime_ffi.so：${NativeEngine.lastLoadError()?.message ?: "未知错误"}"
            Log.e(TAG, msg, NativeEngine.lastLoadError())
            _state.value = _state.value.copy(loading = false, ready = false, error = msg)
            return
        }

        try {
            userDataDir.mkdirs()
            bundledDir.mkdirs()

            extractBundledAssetsIfNeeded()

            NativeEngine.setDataDir(userDataDir.absolutePath)
            NativeEngine.setBundledDir(bundledDir.absolutePath)
            NativeEngine.ensureDataDir()

            // Replay saved custom model path override (if still present).
            val savedModel = prefsStore.customModelPath
            if (!savedModel.isNullOrBlank()) {
                if (!NativeEngine.setModelPath(savedModel)) {
                    prefsStore.customModelPath = null
                }
            }

            val schemes = scanMergedSchemes()
            if (schemes.isEmpty()) {
                _state.value = _state.value.copy(
                    loading = false,
                    ready = false,
                    error = "未找到任何可用输入方案，请重新构建并同步 data/schemes 资产。",
                )
                return
            }

            val preferredOrder = buildSchemeTryOrder(schemes, prefsStore.selectedSchemeDir)
            var chosen: SchemeInfo? = null
            for (scheme in preferredOrder) {
                if (NativeEngine.selectScheme(scheme.path)) {
                    chosen = scheme
                    break
                }
            }

            if (chosen == null) {
                _state.value = _state.value.copy(
                    loading = false,
                    ready = false,
                    schemes = schemes,
                    error = "方案加载失败，请检查内置方案文件或整句模型。",
                )
                return
            }

            // Replay persisted user config overrides on top of the selected scheme defaults.
            val savedCfgJson = prefsStore.savedConfigJson
            if (!savedCfgJson.isNullOrBlank()) {
                val engineDefaults = EngineConfig.fromJson(NativeEngine.getConfig()) ?: EngineConfig()
                val restored = EngineConfig.fromJson(savedCfgJson)
                if (restored != null) {
                    // Always keep scheme-owned read-only fields (`codeType`, `userNgram`) from engine.
                    val merged = restored.copy(
                        codeType = engineDefaults.codeType,
                        userNgram = engineDefaults.userNgram,
                    )
                    NativeEngine.setConfig(merged.toJson())
                }
            } else {
                // First launch mobile-friendly default: Chinese punctuation ON + alnum smart punct ON.
                val initial = (EngineConfig.fromJson(NativeEngine.getConfig()) ?: EngineConfig()).copy(
                    asciiPunct = 1,
                    englishPunctAfterAlnum = true,
                    autoSpace = true,
                )
                NativeEngine.setConfig(initial.toJson())
                prefsStore.savedConfigJson = NativeEngine.getConfig()
            }

            prefsStore.selectedSchemeDir = chosen.dir
            publishSnapshot(schemes = schemes, activeSchemeDir = chosen.dir, ready = true, loading = false)

            // Build `.hidx` mmap index in background once so future launches map in milliseconds.
            schedulePinyinIndexBuild()
        } catch (t: Throwable) {
            Log.e(TAG, "Bootstrap failed", t)
            _state.value = _state.value.copy(
                loading = false,
                ready = false,
                error = "引擎初始化失败：${t.message ?: t.javaClass.simpleName}",
            )
        }
    }

    private fun schedulePinyinIndexBuild() {
        val pyTable = File(bundledDir, "schemes/pinyin/py.hdict")
        if (!pyTable.isFile) return
        val pyIndex = File(bundledDir, "schemes/pinyin/py.hidx")
        if (pyIndex.isFile) {
            _state.value = _state.value.copy(pinyinIndexState = PinyinIndexState.READY)
            return
        }
        scope.launch {
            _state.value = _state.value.copy(pinyinIndexState = PinyinIndexState.BUILDING)
            val ok = NativeEngine.ensurePinyinIndex(pyTable.absolutePath)
            _state.value = _state.value.copy(
                pinyinIndexState = if (ok) PinyinIndexState.READY else PinyinIndexState.FAILED,
            )
        }
    }

    fun selectScheme(dir: String) {
        scope.launch {
            opMutex.withLock {
                val target = _state.value.schemes.firstOrNull { it.dir == dir } ?: return@withLock
                _state.value = _state.value.copy(loading = true, error = null)
                val ok = NativeEngine.selectScheme(target.path)
                if (ok) {
                    prefsStore.selectedSchemeDir = target.dir
                    prefsStore.savedConfigJson = NativeEngine.getConfig()
                    publishSnapshot(
                        schemes = _state.value.schemes,
                        activeSchemeDir = target.dir,
                        ready = true,
                        loading = false,
                    )
                } else {
                    val hint = if (target.codeType == CodeType.XINGMA_SENTENCE) {
                        "「${target.name}」需要整句语言模型 (.hng)，请先在「高级 → 模型」导入模型文件。"
                    } else {
                        "无法切换到方案「${target.name}」。"
                    }
                    _state.value = _state.value.copy(loading = false, error = hint)
                }
            }
        }
    }

    fun updateConfig(transform: (EngineConfig) -> EngineConfig) {
        scope.launch {
            opMutex.withLock {
                if (!_state.value.ready) return@withLock
                val current = EngineConfig.fromJson(NativeEngine.getConfig()) ?: _state.value.config
                val updated = transform(current)
                if (NativeEngine.setConfig(updated.toJson())) {
                    val effectiveJson = NativeEngine.getConfig()
                    prefsStore.savedConfigJson = effectiveJson
                    val effective = EngineConfig.fromJson(effectiveJson) ?: updated
                    _state.value = _state.value.copy(config = effective, error = null)
                }
            }
        }
    }

    fun refreshConfigFromEngine() {
        if (!_state.value.ready) return
        val json = NativeEngine.getConfig() ?: return
        val effective = EngineConfig.fromJson(json) ?: return
        prefsStore.savedConfigJson = json
        _state.value = _state.value.copy(config = effective)
    }

    fun updateShellPreferences(transform: (ShellPreferences) -> ShellPreferences) {
        val updated = transform(_state.value.shellPrefs)
        prefsStore.writeShellPreferences(updated)
        _state.value = _state.value.copy(shellPrefs = updated)
    }

    fun reload() {
        scope.launch {
            opMutex.withLock {
                if (!NativeEngine.ensureLoaded()) return@withLock
                _state.value = _state.value.copy(loading = true, error = null)
                NativeEngine.ensureDataDir()
                val schemes = scanMergedSchemes()
                val currentDir = _state.value.activeSchemeDir ?: prefsStore.selectedSchemeDir
                val tryOrder = buildSchemeTryOrder(schemes, currentDir)
                var chosen: SchemeInfo? = null
                for (scheme in tryOrder) {
                    if (NativeEngine.selectScheme(scheme.path)) {
                        chosen = scheme
                        break
                    }
                }
                if (chosen != null) {
                    prefsStore.selectedSchemeDir = chosen.dir
                    val savedCfg = prefsStore.savedConfigJson?.let(EngineConfig::fromJson)
                    val defaults = EngineConfig.fromJson(NativeEngine.getConfig()) ?: EngineConfig()
                    if (savedCfg != null) {
                        NativeEngine.setConfig(
                            savedCfg.copy(
                                codeType = defaults.codeType,
                                userNgram = defaults.userNgram,
                            ).toJson()
                        )
                    }
                    prefsStore.savedConfigJson = NativeEngine.getConfig()
                    publishSnapshot(schemes = schemes, activeSchemeDir = chosen.dir, ready = true, loading = false)
                } else {
                    _state.value = _state.value.copy(
                        loading = false,
                        schemes = schemes,
                        error = "重新载入失败：未能加载可用方案。",
                    )
                }
            }
        }
    }

    fun refreshDiagnostics() {
        scope.launch {
            if (!NativeEngine.ensureLoaded()) return@launch
            NativeEngine.userNgramEnsureDir()
            NativeEngine.typingEnsureDir()
            _state.value = _state.value.copy(
                modelStatus = ModelStatus.fromJson(NativeEngine.modelStatus()),
                userNgramStatus = UserNgramStatus.fromJson(NativeEngine.userNgramStatus()),
                typingStats = TypingStatsSnapshot.fromJson(NativeEngine.typingStats()),
            )
        }
    }

    /** Copy a user-picked `.hng` model via SAF into `<userDataDir>/sentence-ngram.hng` and reload. */
    suspend fun importModelFromStream(input: InputStream): Result<String> = withContext(Dispatchers.IO) {
        opMutex.withLock {
            runCatching {
                userDataDir.mkdirs()
                val target = File(userDataDir, "sentence-ngram.hng")
                val tmp = File(userDataDir, "sentence-ngram.hng.tmp")
                try {
                    FileOutputStream(tmp).use { out ->
                        input.copyTo(out, bufferSize = 64 * 1024)
                        out.fd.sync()
                    }
                    if (!tmp.renameTo(target)) {
                        tmp.copyTo(target, overwrite = true)
                        tmp.delete()
                    }
                } catch (e: Throwable) {
                    tmp.delete()
                    throw e
                }
                // Clear any stale override so the default path takes effect cleanly.
                NativeEngine.setModelPath(null)
                prefsStore.customModelPath = null
                // Reload active scheme so the engine maps the new model immediately.
                val activeDir = _state.value.activeSchemeDir
                val active = _state.value.schemes.firstOrNull { it.dir == activeDir }
                if (active != null) {
                    NativeEngine.selectScheme(active.path)
                    prefsStore.savedConfigJson?.let { NativeEngine.setConfig(it) }
                }
                val status = ModelStatus.fromJson(NativeEngine.modelStatus())
                _state.value = _state.value.copy(
                    modelStatus = status,
                    error = status.error,
                )
                if (status.info == null) {
                    throw IllegalStateException(status.error ?: "模型校验失败，请确认是有效的 HFNGMF v1 (.hng) 文件。")
                }
                target.absolutePath
            }
        }
    }

    fun removeImportedModel() {
        scope.launch {
            opMutex.withLock {
                val target = File(userDataDir, "sentence-ngram.hng")
                if (target.exists()) target.delete()
                NativeEngine.setModelPath(null)
                prefsStore.customModelPath = null
                val schemes = _state.value.schemes
                val current = schemes.firstOrNull { it.dir == _state.value.activeSchemeDir }
                if (current != null && !NativeEngine.selectScheme(current.path)) {
                    // If current was XingmaSentence, fall back to first non-sentence scheme.
                    val fallback = schemes.firstOrNull { it.codeType != CodeType.XINGMA_SENTENCE }
                    if (fallback != null && NativeEngine.selectScheme(fallback.path)) {
                        prefsStore.selectedSchemeDir = fallback.dir
                        publishSnapshot(schemes, fallback.dir, ready = true, loading = false)
                        return@withLock
                    }
                }
                _state.value = _state.value.copy(
                    modelStatus = ModelStatus.fromJson(NativeEngine.modelStatus()),
                )
            }
        }
    }

    suspend fun queryUserNgram(
        scopeName: String,
        query: String,
        limit: Int = 50,
        offset: Int = 0,
    ): UserNgramQueryResult = withContext(Dispatchers.IO) {
        if (!NativeEngine.ensureLoaded()) return@withContext UserNgramQueryResult()
        val req = JSONObject().apply {
            put("scope", scopeName)
            put("query", query)
            put("limit", limit)
            put("offset", offset)
        }.toString()
        UserNgramQueryResult.fromJson(NativeEngine.userNgramQuery(req))
    }

    suspend fun editUserNgram(
        action: String,
        scopeName: String = "char",
        prev2: String = "",
        prev: String = "",
        text: String = "",
        count: Long = 1L,
    ): Boolean = withContext(Dispatchers.IO) {
        if (!NativeEngine.ensureLoaded()) return@withContext false
        val req = JSONObject().apply {
            put("action", action)
            put("scope", scopeName)
            if (prev2.isNotEmpty()) put("prev2", prev2)
            if (prev.isNotEmpty()) put("prev", prev)
            if (text.isNotEmpty()) put("text", text)
            put("count", count)
        }.toString()
        val ok = NativeEngine.userNgramEdit(req)
        _state.value = _state.value.copy(
            userNgramStatus = UserNgramStatus.fromJson(NativeEngine.userNgramStatus()),
        )
        ok
    }

    fun flushPersistenceAsync() {
        scope.launch {
            if (!NativeEngine.ensureLoaded()) return@launch
            NativeEngine.typingSave()
            NativeEngine.userNgramSave()
        }
    }

    fun clearError() {
        _state.value = _state.value.copy(error = null)
    }

    private fun publishSnapshot(
        schemes: List<SchemeInfo>,
        activeSchemeDir: String?,
        ready: Boolean,
        loading: Boolean,
    ) {
        val cfg = EngineConfig.fromJson(NativeEngine.getConfig()) ?: _state.value.config
        _state.value = _state.value.copy(
            ready = ready,
            loading = loading,
            error = null,
            schemes = schemes,
            activeSchemeDir = activeSchemeDir,
            config = cfg,
            modelStatus = ModelStatus.fromJson(NativeEngine.modelStatus()),
            userNgramStatus = UserNgramStatus.fromJson(NativeEngine.userNgramStatus()),
            typingStats = TypingStatsSnapshot.fromJson(NativeEngine.typingStats()),
        )
    }

    private fun scanMergedSchemes(): List<SchemeInfo> {
        val merged = linkedMapOf<String, SchemeInfo>()
        val bundledSchemesDir = File(bundledDir, "schemes")
        if (bundledSchemesDir.isDirectory) {
            SchemeInfo.parseList(NativeEngine.scanSchemes(bundledSchemesDir.absolutePath))
                .forEach { merged[it.dir] = it }
        }
        val userSchemesPath = NativeEngine.schemesDir()
        if (!userSchemesPath.isNullOrBlank()) {
            SchemeInfo.parseList(NativeEngine.scanSchemes(userSchemesPath))
                .forEach { merged[it.dir] = it }
        }
        return merged.values.sortedBy { it.dir }
    }

    private fun buildSchemeTryOrder(schemes: List<SchemeInfo>, preferredDir: String?): List<SchemeInfo> {
        val ordered = ArrayList<SchemeInfo>(schemes.size)
        if (!preferredDir.isNullOrBlank()) {
            schemes.firstOrNull { it.dir == preferredDir }?.let { ordered.add(it) }
        }
        // Prefer mobile-friendly out-of-the-box schemes when no preference is stored.
        for (fallbackDir in listOf("flypy", "pinyin", "zrmpy", "liuli_v1")) {
            schemes.firstOrNull { it.dir == fallbackDir && it !in ordered }?.let { ordered.add(it) }
        }
        for (scheme in schemes) {
            if (scheme !in ordered) ordered.add(scheme)
        }
        return ordered
    }

    private fun extractBundledAssetsIfNeeded() {
        val expectedStamp = "${BuildConfig.VERSION_CODE}:${BuildConfig.VERSION_NAME}"
        val schemesMarker = File(bundledDir, "schemes/pinyin/metadata.toml")
        if (prefsStore.extractedAssetsStamp == expectedStamp && schemesMarker.isFile) {
            return
        }
        val assets = appContext.assets
        copyAssetTree(assets, "schemes", File(bundledDir, "schemes"))
        copyAssetTree(assets, "shuangpin", File(bundledDir, "shuangpin"))
        prefsStore.extractedAssetsStamp = expectedStamp
    }

    private fun copyAssetTree(assets: AssetManager, assetPath: String, destDir: File) {
        val children = assets.list(assetPath) ?: return
        if (children.isEmpty()) {
            // Leaf file
            destDir.parentFile?.mkdirs()
            assets.open(assetPath).use { input ->
                FileOutputStream(destDir).use { output ->
                    input.copyTo(output, bufferSize = 32 * 1024)
                }
            }
            return
        }
        destDir.mkdirs()
        for (child in children) {
            val childAsset = "$assetPath/$child"
            val childDest = File(destDir, child)
            copyAssetTree(assets, childAsset, childDest)
        }
    }
}
