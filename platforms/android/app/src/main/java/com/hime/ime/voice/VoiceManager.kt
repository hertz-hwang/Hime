package com.hime.ime.voice

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.MediaPlayer
import android.net.Uri
import android.provider.OpenableColumns
import androidx.core.content.ContextCompat
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.ModelDownloader
import com.hime.ime.engine.NativeEngine
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.net.URL
import java.util.UUID

/**
 * Process-wide Android voice dictation manager shared by `HimeInputMethodService`
 * and the Compose `VoiceScreen` in `MainActivity`.
 *
 * All settings, ModelScope catalog URLs, text post-processing, history & audio
 * archive, procedural sound synthesis, and 240 Hz WaveMatrix HUD physics live
 * in Rust (`crates/hime-voice` via `NativeEngine.voice*`).
 */
object VoiceManager {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _state = MutableStateFlow(VoiceUiState())
    val state: StateFlow<VoiceUiState> = _state.asStateFlow()

    private lateinit var appContext: Context
    private var audioCapture: VoiceAudioCapture? = null
    private var androidSpeech: VoiceAndroidSpeech? = null
    private val soundPlayer = VoiceSoundPlayer()

    @Volatile
    private var initialized = false

    @Volatile
    private var downloadJob: Job? = null

    @Volatile
    private var transcribeJob: Job? = null

    @Volatile
    private var activeCommitCallback: ((String) -> Unit)? = null

    @Volatile
    private var activeModeBackend: ActiveBackend = ActiveBackend.LOCAL_GGUF

    @Volatile
    private var activeOpenAiModelId: String = ""

    @Volatile
    private var activeAppName: String? = null

    @Volatile
    private var activeRawMode: Boolean = false

    @Volatile
    private var usingLiveStreaming: Boolean = false

    @Volatile
    private var recordingStartedMs: Long = 0L

    private val streamLock = Any()
    private val streamBuffer = ArrayList<Float>(4096)
    @Volatile
    private var streamInFlight = false

    @Volatile
    private var historyPlayer: MediaPlayer? = null

    private enum class ActiveBackend {
        LOCAL_GGUF,
        OPENAI_API,
        ANDROID_SPEECH,
    }

    fun initialize(context: Context) {
        val app = context.applicationContext
        appContext = app
        if (audioCapture == null) audioCapture = VoiceAudioCapture(app)
        if (androidSpeech == null) androidSpeech = VoiceAndroidSpeech(app)

        // Ensure data dir is configured before lazily opening Rust VoiceHost.
        HimeEngineManager.initialize(app)
        refreshPermissionStatus(app)

        if (initialized) {
            scope.launch { refreshAllInternal() }
            return
        }
        initialized = true
        scope.launch {
            // Wait briefly for HimeEngineManager's data dir bootstrap if still running.
            var attempts = 0
            while (!HimeEngineManager.state.value.ready && attempts < 40) {
                delay(50L)
                attempts++
            }
            if (!NativeEngine.ensureLoaded()) return@launch
            refreshAllInternal()
        }
    }

    fun refreshPermissionStatus(context: Context = appContext) {
        val granted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        _state.update { it.copy(micPermissionGranted = granted) }
        if (granted && _state.value.liveStatus == VoiceLiveStatus.NeedsPermission) {
            _state.update { it.copy(liveStatus = VoiceLiveStatus.Idle) }
        }
    }

    fun refreshAll() {
        scope.launch { refreshAllInternal() }
    }

    fun clearNotice() {
        _state.update { it.copy(notice = null) }
    }

    private fun refreshAllInternal() {
        if (!NativeEngine.ensureLoaded()) return
        val settingsObj = dispatchJson(JSONObject().put("op", "get_settings"))
            ?.takeIf { it.optBoolean("ok", false) }
            ?.optJSONObject("settings")
        val settings = VoiceSettings.fromJson(settingsObj)

        val modelsObj = dispatchJson(
            JSONObject()
                .put("op", "list_models")
                .put("language", settings.selection.language),
        )?.takeIf { it.optBoolean("ok", false) }
            ?.optJSONObject("models")
        val models = VoiceModelsSnapshot.fromJson(modelsObj)

        val historyResp = dispatchJson(
            JSONObject()
                .put("op", "history_query")
                .put("query", "")
                .put("limit", 120),
        )
        val entries = parseHistoryEntries(historyResp)

        val statsObj = dispatchJson(JSONObject().put("op", "history_stats"))
            ?.takeIf { it.optBoolean("ok", false) }
            ?.optJSONObject("stats")
        val stats = VoiceHistoryStats.fromJson(statsObj)

        val activeUsable = models.models.firstOrNull {
            it.id == settings.selection.model && it.isUsable
        }
        val activeLabel = activeUsable?.name ?: ""

        _state.update {
            val nextLive = if (activeUsable != null && it.liveStatus == VoiceLiveStatus.NeedsModel) {
                VoiceLiveStatus.Idle
            } else {
                it.liveStatus
            }
            it.copy(
                ready = true,
                settings = settings,
                models = models,
                history = entries,
                stats = stats,
                liveStatus = nextLive,
                activeModelLabel = activeLabel,
            )
        }
    }

    // ---- Settings & Models ----

    fun updateSettings(transform: (VoiceSettings) -> VoiceSettings) {
        val next = transform(_state.value.settings)
        _state.update { it.copy(settings = next) }
        scope.launch {
            val resp = dispatchJson(
                JSONObject()
                    .put("op", "set_settings")
                    .put("settings", next.toJson()),
            )
            if (resp != null && resp.optBoolean("ok", false)) {
                val saved = VoiceSettings.fromJson(resp.optJSONObject("settings"))
                _state.update { it.copy(settings = saved) }
            }
            refreshAllInternal()
        }
    }

    fun selectModel(modelId: String, language: String? = null) {
        updateSettings { s ->
            s.copy(
                selection = s.selection.copy(
                    model = modelId,
                    language = language ?: s.selection.language,
                ),
            )
        }
    }

    fun saveOpenAiModel(
        endpoint: VoiceOpenAiEndpoint,
        selectImmediately: Boolean,
        onDone: (String?) -> Unit,
    ) {
        scope.launch {
            val resp = dispatchJson(
                JSONObject()
                    .put("op", "upsert_openai_model")
                    .put("select", selectImmediately)
                    .put("endpoint", endpoint.toJson()),
            )
            if (resp == null || !resp.optBoolean("ok", false)) {
                val err = resp?.optString("error", "保存 OpenAI API 模型失败") ?: "引擎未就绪"
                withContext(Dispatchers.Main) { onDone(err) }
                return@launch
            }
            refreshAllInternal()
            withContext(Dispatchers.Main) { onDone(null) }
        }
    }

    fun removeModel(modelId: String) {
        scope.launch {
            dispatchJson(JSONObject().put("op", "remove_model").put("id", modelId))
            refreshAllInternal()
        }
    }

    fun previewSound(theme: String, cue: String) {
        scope.launch {
            soundPlayer.play(theme, cue, _state.value.settings.soundEffectVolume, enabled = true)
        }
    }

    fun processTextPreview(input: String, onResult: (String) -> Unit) {
        scope.launch {
            val lang = _state.value.settings.selection.language
            val resp = dispatchJson(
                JSONObject()
                    .put("op", "process_text")
                    .put("text", input)
                    .put("language", lang)
                    .put("raw", false),
            )
            val finalText = resp?.optJSONObject("result")?.optString("final_text", input) ?: input
            withContext(Dispatchers.Main) { onResult(finalText) }
        }
    }

    // ---- ModelScope-only Download & Local GGUF Import ----

    fun isAllowedModelScopeUrl(urlString: String): Boolean {
        val url = runCatching { URL(urlString) }.getOrNull() ?: return false
        if (!url.protocol.equals("https", ignoreCase = true)) return false
        val host = url.host.lowercase()
        return host == "modelscope.cn" || host.endsWith(".modelscope.cn")
    }

    fun downloadModel(entry: VoiceModelStatusEntry) {
        if (_state.value.download.isDownloading) return
        if (!isAllowedModelScopeUrl(entry.downloadUrl)) {
            _state.update {
                it.copy(
                    download = VoiceDownloadState(
                        errorMessage = "下载地址无效（仅允许从魔搭社区 modelscope.cn 下载）",
                    ),
                )
            }
            return
        }

        val snap = _state.value.models

        downloadJob?.cancel()
        downloadJob = scope.launch {
            data class JobItem(
                val id: String,
                val name: String,
                val url: String,
                val destPath: String,
                val sha256: String,
                val expectedBytes: Long,
            )

            val queue = mutableListOf<JobItem>()
            if (!snap.vadInstalled && snap.vadDownloadUrl.isNotEmpty() && isAllowedModelScopeUrl(snap.vadDownloadUrl)) {
                queue.add(
                    JobItem(
                        id = "silero_vad_v6_2",
                        name = "Silero VAD v6.2（静音过滤）",
                        url = snap.vadDownloadUrl,
                        destPath = snap.vadPath,
                        sha256 = snap.vadSha256,
                        expectedBytes = snap.vadExpectedBytes,
                    ),
                )
            }
            queue.add(
                JobItem(
                    id = entry.id,
                    name = entry.name,
                    url = entry.downloadUrl,
                    destPath = entry.localPath,
                    sha256 = entry.sha256,
                    expectedBytes = entry.expectedBytes,
                ),
            )

            try {
                for (item in queue) {
                    val dest = File(item.destPath)
                    val tmp = File(dest.parentFile, ".${dest.name}.download")
                    _state.update {
                        it.copy(
                            download = VoiceDownloadState(
                                isDownloading = true,
                                targetModelId = entry.id,
                                currentModelId = item.id,
                                currentModelName = item.name,
                                bytesExpected = item.expectedBytes,
                                statusMessage = "正在从魔搭社区下载 ${item.name}…",
                            ),
                        )
                    }

                    ModelDownloader.downloadToFile(
                        urlString = item.url,
                        destFile = tmp,
                        expectedFallbackBytes = item.expectedBytes,
                        expectedCatalogSha256 = item.sha256,
                        onProgress = { written, expected, speed ->
                            _state.update { st ->
                                st.copy(
                                    download = st.download.copy(
                                        bytesWritten = written,
                                        bytesExpected = expected,
                                        bytesPerSecond = speed,
                                    ),
                                )
                            }
                        },
                        onVerifying = {
                            _state.update { st ->
                                st.copy(
                                    download = st.download.copy(
                                        isVerifying = true,
                                        statusMessage = "正在校验 ${item.name} 完整性…",
                                    ),
                                )
                            }
                        },
                    )

                    if (dest.exists()) dest.delete()
                    if (!tmp.renameTo(dest)) {
                        tmp.copyTo(dest, overwrite = true)
                        tmp.delete()
                    }
                    dispatchJson(JSONObject().put("op", "verify_model").put("id", item.id))
                }

                // Activate the model ONLY after download & SHA-256 verification succeed.
                val nextSettings = _state.value.settings.let { s ->
                    s.copy(selection = s.selection.copy(model = entry.id))
                }
                dispatchJson(
                    JSONObject()
                        .put("op", "set_settings")
                        .put("settings", nextSettings.toJson()),
                )

                refreshAllInternal()
                _state.update {
                    it.copy(
                        download = VoiceDownloadState(
                            statusMessage = "${entry.name} 已从魔搭社区下载并启用",
                        ),
                    )
                }
            } catch (_: CancellationException) {
                _state.update {
                    it.copy(download = VoiceDownloadState(statusMessage = "已取消下载"))
                }
            } catch (t: Throwable) {
                _state.update {
                    it.copy(
                        download = VoiceDownloadState(
                            errorMessage = "魔搭社区下载失败：${t.message ?: t.javaClass.simpleName}",
                        ),
                    )
                }
            }
        }
    }

    fun cancelDownload() {
        downloadJob?.cancel()
        downloadJob = null
    }

    fun importLocalGguf(context: Context, uri: Uri, onDone: (Boolean, String) -> Unit) {
        scope.launch {
            try {
                val modelsDir = File(_state.value.models.modelsDir.ifEmpty {
                    File(context.filesDir, "hime/voice/models").absolutePath
                })
                modelsDir.mkdirs()
                val fileName = resolveDisplayName(context, uri) ?: "custom-${UUID.randomUUID()}.gguf"
                val safeName = fileName.replace(Regex("[^A-Za-z0-9._-]"), "_")
                val dest = File(modelsDir, safeName)
                context.contentResolver.openInputStream(uri)?.use { input ->
                    FileOutputStream(dest).use { output -> input.copyTo(output) }
                } ?: error("无法读取所选文件")

                val resp = dispatchJson(
                    JSONObject()
                        .put("op", "register_custom_model")
                        .put("path", dest.absolutePath),
                )
                if (resp != null && resp.optBoolean("ok", false)) {
                    val importedId = resp.optJSONObject("model")?.optString("id", "").orEmpty()
                    if (importedId.isNotEmpty()) {
                        val nextSettings = _state.value.settings.let { s ->
                            s.copy(selection = s.selection.copy(model = importedId))
                        }
                        dispatchJson(
                            JSONObject()
                                .put("op", "set_settings")
                                .put("settings", nextSettings.toJson()),
                        )
                    }
                    refreshAllInternal()
                    withContext(Dispatchers.Main) { onDone(true, "已导入并启用本地模型：$safeName") }
                } else {
                    dest.delete()
                    val errMsg = resp?.optString("error", "无效的 GGUF 模型文件") ?: "导入失败"
                    withContext(Dispatchers.Main) { onDone(false, errMsg) }
                }
            } catch (t: Throwable) {
                val errMsg = "导入失败：${t.message ?: t.javaClass.simpleName}"
                withContext(Dispatchers.Main) { onDone(false, errMsg) }
            }
        }
    }

    // ---- Dictation Lifecycle (triggered by Long-Press Spacebar or Toolbar Mic) ----

    fun startDictation(
        holding: Boolean,
        rawMode: Boolean = false,
        appName: String? = null,
        onCommitText: (String) -> Unit,
    ) {
        val current = _state.value.liveStatus
        if (current is VoiceLiveStatus.Recording || current is VoiceLiveStatus.Transcribing) {
            return
        }

        if (::appContext.isInitialized) {
            refreshPermissionStatus(appContext)
        }
        if (!_state.value.micPermissionGranted) {
            _state.update {
                it.copy(
                    liveStatus = VoiceLiveStatus.NeedsPermission,
                    notice = "需要麦克风权限才能使用语音输入",
                )
            }
            return
        }

        activeCommitCallback = onCommitText
        activeAppName = appName
        activeRawMode = rawMode
        usingLiveStreaming = false

        val settings = _state.value.settings
        val models = _state.value.models.models
        val selectedId = settings.selection.model
        val selectedEntry = models.firstOrNull { it.id == selectedId }
        val openAiConfigured = settings.openaiAsrModels.firstOrNull { it.id == selectedId }

        val backend: ActiveBackend = when {
            openAiConfigured != null -> {
                activeOpenAiModelId = openAiConfigured.id
                ActiveBackend.OPENAI_API
            }
            selectedId == "android_speech" || selectedId == "apple_speech" -> {
                if (androidSpeech?.isAvailable() == true) {
                    ActiveBackend.ANDROID_SPEECH
                } else {
                    reportError("当前设备未提供 Android 系统语音识别服务，请从魔搭社区下载离线模型或配置 OpenAI API")
                    return
                }
            }
            selectedEntry != null && selectedEntry.installed && !selectedEntry.isSystem && !selectedEntry.isRemote -> {
                ActiveBackend.LOCAL_GGUF
            }
            else -> {
                _state.update {
                    it.copy(
                        liveStatus = VoiceLiveStatus.NeedsModel,
                        activeModelLabel = "未下载语音模型",
                        notice = "首次使用请先从魔搭社区下载离线语音模型",
                    )
                }
                return
            }
        }

        activeModeBackend = backend
        recordingStartedMs = System.currentTimeMillis()
        synchronized(streamLock) {
            streamBuffer.clear()
            streamInFlight = false
        }

        val activeLabel = when (backend) {
            ActiveBackend.OPENAI_API -> openAiConfigured?.name?.ifBlank { openAiConfigured.model } ?: "OpenAI API"
            ActiveBackend.ANDROID_SPEECH -> "Android 系统语音识别"
            ActiveBackend.LOCAL_GGUF -> selectedEntry?.name ?: selectedId
        }

        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Recording(holding = holding),
                liveTranscript = "",
                liveMeterDbfs = -60f,
                activeModelLabel = activeLabel,
                notice = null,
            )
        }

        sendHudEvent(
            JSONObject()
                .put("event", "start")
                .put("holding", holding),
        )
        scope.launch {
            soundPlayer.play(settings.soundTheme, "start", settings.soundEffectVolume, settings.soundEffects)
        }

        if (backend == ActiveBackend.ANDROID_SPEECH) {
            val lang = settings.selection.language
            androidSpeech?.start(
                languageCode = lang,
                onPartial = { partial ->
                    _state.update { it.copy(liveTranscript = partial) }
                },
                onMeterDbfs = { dbfs ->
                    _state.update { it.copy(liveMeterDbfs = dbfs) }
                },
                onResult = { res, inferenceMs ->
                    handleAndroidSpeechCompleted(res, inferenceMs, lang)
                },
            )
            return
        }

        if (backend == ActiveBackend.LOCAL_GGUF) {
            scope.launch {
                val ctx = JSONObject().apply {
                    if (!appName.isNullOrBlank()) put("app_name", appName)
                }
                val resp = dispatchJson(JSONObject().put("op", "stream_begin").put("context", ctx))
                usingLiveStreaming = resp?.optBoolean("streaming", false) == true
            }
        }

        val cap = audioCapture ?: return
        val started = cap.start(
            audioBehavior = settings.recordingAudioBehavior,
            onMeterDbfs = { dbfs ->
                _state.update { it.copy(liveMeterDbfs = dbfs) }
            },
            onChunk = { chunk ->
                if (usingLiveStreaming && backend == ActiveBackend.LOCAL_GGUF) {
                    feedStreamingChunk(chunk)
                }
            },
        )
        started.onFailure { err ->
            reportError(err.message ?: "麦克风启动失败")
        }
    }

    fun updateHoldGesture(cancelArmed: Boolean, lockArmed: Boolean) {
        _state.update { st ->
            val cur = st.liveStatus
            if (cur is VoiceLiveStatus.Recording && cur.holding) {
                st.copy(liveStatus = cur.copy(cancelArmed = cancelArmed, lockArmed = lockArmed))
            } else {
                st
            }
        }
    }

    fun lockHandsFree() {
        val cur = _state.value.liveStatus
        if (cur !is VoiceLiveStatus.Recording) return
        _state.update {
            it.copy(liveStatus = VoiceLiveStatus.Recording(holding = false))
        }
        sendHudEvent(JSONObject().put("event", "holding").put("holding", false))
    }

    fun cancelDictation() {
        val cur = _state.value.liveStatus
        if (cur !is VoiceLiveStatus.Recording && cur !is VoiceLiveStatus.Transcribing) {
            if (cur is VoiceLiveStatus.NeedsPermission ||
                cur is VoiceLiveStatus.NeedsModel ||
                cur is VoiceLiveStatus.Error
            ) {
                _state.update { it.copy(liveStatus = VoiceLiveStatus.Idle, notice = null) }
            }
            return
        }
        transcribeJob?.cancel()
        transcribeJob = null
        audioCapture?.cancel()
        androidSpeech?.cancel()
        VoiceOpenAIASR.cancelActive()
        usingLiveStreaming = false

        scope.launch {
            dispatchJson(JSONObject().put("op", "cancel_inflight"))
            dispatchJson(JSONObject().put("op", "stream_cancel"))
            val s = _state.value.settings
            soundPlayer.play(s.soundTheme, "cancel", s.soundEffectVolume, s.soundEffects)
        }
        sendHudEvent(JSONObject().put("event", "cancel"))
        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Idle,
                liveTranscript = "",
                liveMeterDbfs = -120f,
                notice = null,
            )
        }
    }

    fun finishDictation() {
        val cur = _state.value.liveStatus
        if (cur !is VoiceLiveStatus.Recording) return

        val backend = activeModeBackend
        val settings = _state.value.settings
        val appName = activeAppName
        val rawMode = activeRawMode
        val openAiId = activeOpenAiModelId

        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Transcribing,
                liveMeterDbfs = -120f,
            )
        }
        sendHudEvent(JSONObject().put("event", "processing"))
        scope.launch {
            soundPlayer.play(settings.soundTheme, "stop", settings.soundEffectVolume, settings.soundEffects)
        }

        if (backend == ActiveBackend.ANDROID_SPEECH) {
            androidSpeech?.finishListening()
            return
        }

        transcribeJob?.cancel()
        transcribeJob = scope.launch {
            val samples = audioCapture?.stopAndDrain(releaseTailMs = 160L) ?: FloatArray(0)
            if (samples.isEmpty()) {
                returnToIdleCancelled()
                return@launch
            }

            val ctx = JSONObject().apply {
                if (!appName.isNullOrBlank()) put("app_name", appName)
            }

            if (backend == ActiveBackend.OPENAI_API) {
                val encoded = VoiceOpenAIASR.encodeWav16kMono(samples, VoiceAudioCapture.SAMPLE_RATE)
                if (encoded.isSilence) {
                    returnToIdleCancelled()
                    return@launch
                }
                val prep = dispatchJson(
                    JSONObject()
                        .put("op", "prepare_openai_request")
                        .put("model", openAiId)
                        .put("context", ctx),
                )
                if (prep == null || !prep.optBoolean("ok", false)) {
                    reportError(prep?.optString("error", "OpenAI API 配置无效") ?: "准备请求失败")
                    return@launch
                }
                val plan = VoiceOpenAIRequestPlan.fromJson(prep.getJSONObject("request"))
                var tempWav: File? = null
                if (settings.keepRecordings && ::appContext.isInitialized) {
                    val f = File(appContext.cacheDir, "hime-voice-${UUID.randomUUID()}.wav")
                    runCatching { f.writeBytes(encoded.wavBytes) }.onSuccess { tempWav = f }
                }

                val res = VoiceOpenAIASR.transcribe(encoded.wavBytes, plan)
                res.onFailure { err ->
                    tempWav?.delete()
                    if (_state.value.liveStatus == VoiceLiveStatus.Transcribing) {
                        reportError(err.message ?: "OpenAI API 转写失败")
                    }
                }.onSuccess { transcript ->
                    val effLang = transcript.detectedLanguage ?: plan.language
                    val finalizeReq = JSONObject()
                        .put("op", "finalize_external_transcript")
                        .put("text", transcript.text)
                        .put("language", effLang)
                        .put("model_name", plan.displayName)
                        .put("audio_ms", encoded.audioMs)
                        .put("inference_ms", transcript.inferenceMs)
                        .put("raw", rawMode)
                        .put("context", ctx)
                        .put("delete_wav_after", true)
                    if (tempWav != null) finalizeReq.put("wav_path", tempWav!!.absolutePath)
                    val outObj = dispatchJson(finalizeReq)?.optJSONObject("outcome")
                    val outcome = VoiceDictationOutcome.fromJson(outObj)
                    deliverOutcome(outcome, rawMode)
                }
            } else {
                val opts = JSONObject()
                    .put("context", ctx)
                    .put("raw", rawMode)
                    .toString()
                val rawOut = NativeEngine.voiceTranscribePcm(samples, VoiceAudioCapture.SAMPLE_RATE, opts)
                val outcome = rawOut?.let {
                    runCatching { VoiceDictationOutcome.fromJson(JSONObject(it)) }.getOrNull()
                }
                deliverOutcome(outcome, rawMode)
            }
        }
    }

    private fun handleAndroidSpeechCompleted(
        result: Result<String>,
        inferenceMs: Long,
        language: String,
    ) {
        if (_state.value.liveStatus == VoiceLiveStatus.Idle) return
        val audioMs = (System.currentTimeMillis() - recordingStartedMs).coerceAtLeast(0L)
        val rawMode = activeRawMode
        val appName = activeAppName

        result.onFailure { err ->
            reportError(err.message ?: "系统语音识别失败")
        }.onSuccess { text ->
            if (text.isBlank()) {
                returnToIdleCancelled()
                return@onSuccess
            }
            scope.launch {
                val ctx = JSONObject().apply {
                    if (!appName.isNullOrBlank()) put("app_name", appName)
                }
                val resp = dispatchJson(
                    JSONObject()
                        .put("op", "finalize_external_transcript")
                        .put("text", text)
                        .put("language", language)
                        .put("model_name", "Android 系统语音识别")
                        .put("audio_ms", audioMs)
                        .put("inference_ms", inferenceMs)
                        .put("raw", rawMode)
                        .put("context", ctx),
                )
                val outcome = VoiceDictationOutcome.fromJson(resp?.optJSONObject("outcome"))
                deliverOutcome(outcome, rawMode)
            }
        }
    }

    private fun deliverOutcome(outcome: VoiceDictationOutcome?, rawMode: Boolean) {
        if (_state.value.liveStatus == VoiceLiveStatus.Idle) {
            return
        }
        if (outcome == null) {
            reportError("语音转写引擎未返回结果")
            return
        }
        if (!outcome.ok) {
            reportError(outcome.error ?: "语音转写失败")
            return
        }
        if (!outcome.speechDetected || outcome.insertText.isBlank()) {
            returnToIdleCancelled()
            return
        }

        val settings = _state.value.settings
        val rewrite = settings.defaultMode.rewrite
        var toInsert = outcome.insertText
        if (!rawMode && rewrite.enabled && rewrite.endpoint.isNotBlank() && rewrite.model.isNotBlank()) {
            val rewritten = VoiceOpenAIASR.runRewrite(outcome.finalText, rewrite)
            if (!rewritten.isNullOrBlank()) {
                toInsert = rewritten
            }
        }

        val cb = activeCommitCallback
        sendHudEvent(JSONObject().put("event", "done"))
        soundPlayer.play(settings.soundTheme, "done", settings.soundEffectVolume, settings.soundEffects)
        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Idle,
                liveTranscript = "",
                liveMeterDbfs = -120f,
                notice = null,
            )
        }
        cb?.invoke(toInsert)
        refreshAllInternal()
    }

    private fun returnToIdleCancelled() {
        sendHudEvent(JSONObject().put("event", "cancel"))
        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Idle,
                liveTranscript = "",
                liveMeterDbfs = -120f,
            )
        }
    }

    private fun reportError(message: String) {
        sendHudEvent(JSONObject().put("event", "failed"))
        val settings = _state.value.settings
        scope.launch {
            soundPlayer.play(settings.soundTheme, "error", settings.soundEffectVolume, settings.soundEffects)
        }
        _state.update {
            it.copy(
                liveStatus = VoiceLiveStatus.Error(message),
                liveMeterDbfs = -120f,
                notice = message,
            )
        }
        scope.launch {
            delay(2_600L)
            _state.update { st ->
                if (st.liveStatus is VoiceLiveStatus.Error) {
                    st.copy(liveStatus = VoiceLiveStatus.Idle)
                } else {
                    st
                }
            }
        }
    }

    private fun feedStreamingChunk(chunk: FloatArray) {
        synchronized(streamLock) {
            for (v in chunk) streamBuffer.add(v)
            if (streamInFlight || streamBuffer.size < 3_840) return // ~240ms at 16 kHz
            val batch = FloatArray(streamBuffer.size) { i -> streamBuffer[i] }
            streamBuffer.clear()
            streamInFlight = true
            scope.launch {
                try {
                    val raw = NativeEngine.voiceStreamFeed(batch, VoiceAudioCapture.SAMPLE_RATE)
                    val full = raw?.let {
                        runCatching { JSONObject(it).optString("full", "") }.getOrDefault("")
                    }.orEmpty()
                    if (full.isNotEmpty() && _state.value.settings.liveTextPreview) {
                        _state.update { it.copy(liveTranscript = full) }
                    }
                } finally {
                    streamInFlight = false
                }
            }
        }
    }

    // ---- History Operations ----

    fun queryHistory(query: String) {
        scope.launch {
            val resp = dispatchJson(
                JSONObject()
                    .put("op", "history_query")
                    .put("query", query)
                    .put("limit", 120),
            )
            _state.update { it.copy(history = parseHistoryEntries(resp)) }
        }
    }

    fun deleteHistoryEntry(id: Long) {
        scope.launch {
            dispatchJson(JSONObject().put("op", "history_delete").put("id", id))
            refreshAllInternal()
        }
    }

    fun clearHistory() {
        scope.launch {
            dispatchJson(JSONObject().put("op", "history_clear"))
            refreshAllInternal()
        }
    }

    fun togglePlayHistoryRecording(id: Long) {
        if (_state.value.playingHistoryId == id) {
            runCatching { historyPlayer?.stop(); historyPlayer?.release() }
            historyPlayer = null
            _state.update { it.copy(playingHistoryId = null) }
            return
        }
        runCatching { historyPlayer?.stop(); historyPlayer?.release() }
        historyPlayer = null
        scope.launch {
            val resp = dispatchJson(JSONObject().put("op", "history_recording_path").put("id", id))
            val path = resp?.takeIf { it.optBoolean("exists", false) }?.optString("path", "") ?: ""
            if (path.isEmpty() || !File(path).isFile) return@launch
            runCatching {
                val mp = MediaPlayer().apply {
                    setDataSource(path)
                    setOnCompletionListener { p ->
                        runCatching { p.release() }
                        if (historyPlayer === p) {
                            historyPlayer = null
                            _state.update { it.copy(playingHistoryId = null) }
                        }
                    }
                    prepare()
                    start()
                }
                historyPlayer = mp
                _state.update { it.copy(playingHistoryId = id) }
            }
        }
    }

    fun retranscribeHistoryEntry(
        id: Long,
        modelId: String,
        language: String,
        onDone: (Boolean, String?) -> Unit,
    ) {
        scope.launch {
            val isRemote = _state.value.settings.openaiAsrModels.any { it.id == modelId }
            if (isRemote) {
                val pathResp = dispatchJson(JSONObject().put("op", "history_recording_path").put("id", id))
                val path = pathResp?.takeIf { it.optBoolean("exists", false) }?.optString("path", "") ?: ""
                if (path.isEmpty() || !File(path).isFile) {
                    withContext(Dispatchers.Main) { onDone(false, "该条历史记录未保存录音文件，无法重新转写") }
                    return@launch
                }
                val wavBytes = runCatching { File(path).readBytes() }.getOrElse {
                    withContext(Dispatchers.Main) { onDone(false, "读取录音文件失败") }
                    return@launch
                }
                val prep = dispatchJson(
                    JSONObject()
                        .put("op", "prepare_openai_request")
                        .put("model", modelId)
                        .put("language", language),
                )
                if (prep == null || !prep.optBoolean("ok", false)) {
                    val err = prep?.optString("error", "OpenAI API 配置无效")
                    withContext(Dispatchers.Main) { onDone(false, err) }
                    return@launch
                }
                val plan = VoiceOpenAIRequestPlan.fromJson(prep.getJSONObject("request"))
                val res = VoiceOpenAIASR.transcribe(wavBytes, plan)
                res.onFailure { err ->
                    withContext(Dispatchers.Main) { onDone(false, err.message ?: "重新转写失败") }
                }.onSuccess { tr ->
                    val apply = dispatchJson(
                        JSONObject()
                            .put("op", "apply_external_retranscription")
                            .put("id", id)
                            .put("text", tr.text)
                            .put("model_name", plan.displayName)
                            .put("language", tr.detectedLanguage ?: language)
                            .put("inference_ms", tr.inferenceMs),
                    )
                    refreshAllInternal()
                    val ok = apply?.optBoolean("ok", false) == true
                    val err = if (ok) null else apply?.optString("error", "保存重转写结果失败")
                    withContext(Dispatchers.Main) { onDone(ok, err) }
                }
                return@launch
            }

            val resp = dispatchJson(
                JSONObject()
                    .put("op", "retranscribe_entry")
                    .put("id", id)
                    .put("model", modelId)
                    .put("language", language),
            )
            refreshAllInternal()
            val ok = resp?.optBoolean("ok", false) == true
            val err = if (ok) null else resp?.optString("error", "重新转写失败")
            withContext(Dispatchers.Main) { onDone(ok, err) }
        }
    }

    // ---- HUD Stepping (Lock-Isolated in Rust) ----

    fun sendHudEvent(event: JSONObject) {
        if (!NativeEngine.ensureLoaded()) return
        NativeEngine.voiceHudEvent(event.toString())
    }

    fun stepHud(dtSeconds: Float): VoiceHudFrame? {
        if (!NativeEngine.ensureLoaded()) return null
        val live = _state.value.liveStatus
        val hasMeter = live is VoiceLiveStatus.Recording
        val dbfs = if (hasMeter) _state.value.liveMeterDbfs else -120f
        val raw = NativeEngine.voiceHudStep(dtSeconds, dbfs, hasMeter)
        return VoiceHudFrame.fromJson(raw)
    }

    // ---- Helpers ----

    private fun dispatchJson(payload: JSONObject): JSONObject? {
        if (!NativeEngine.ensureLoaded()) return null
        val raw = NativeEngine.voiceDispatch(payload.toString()) ?: return null
        return runCatching { JSONObject(raw) }.getOrNull()
    }

    private fun parseHistoryEntries(resp: JSONObject?): List<VoiceHistoryEntry> {
        val arr: JSONArray = resp?.optJSONArray("entries") ?: return emptyList()
        val out = ArrayList<VoiceHistoryEntry>(arr.length())
        for (i in 0 until arr.length()) {
            arr.optJSONObject(i)?.let { out.add(VoiceHistoryEntry.fromJson(it)) }
        }
        return out
    }

    private fun resolveDisplayName(context: Context, uri: Uri): String? {
        runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) return c.getString(idx)
                }
            }
        }
        return uri.lastPathSegment?.substringAfterLast('/')
    }
}
