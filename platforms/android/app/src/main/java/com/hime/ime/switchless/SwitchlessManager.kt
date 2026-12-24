package com.hime.ime.switchless

import com.hime.ime.engine.NativeEngine
import com.hime.ime.engine.SwitchlessPreview
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * Process-wide Android Switchless & BYOK coordinator.
 *
 * Holds zero typing state: every draft, route decision, privacy mask, and
 * Revert record lives inside Rust (`crates/hime-core::switchless`). This object
 * only syncs settings, executes async BYOK HTTP calls, and relays outcomes to
 * `HimeInputMethodService` and `SwitchlessScreen`.
 */
object SwitchlessManager {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _state = MutableStateFlow(SwitchlessUiState())
    val state: StateFlow<SwitchlessUiState> = _state.asStateFlow()

    @Volatile
    private var activeJob: Job? = null

    @Volatile
    private var noticeJob: Job? = null

    @Volatile
    private var activeSessionId: Long = 0L

    @Volatile
    private var activeRequestId: Long = 0L

    fun reloadSettings() {
        if (!NativeEngine.ensureLoaded()) return
        scope.launch {
            val raw = NativeEngine.switchlessDispatch(JSONObject().put("op", "get_settings").toString())
            applySettingsJson(raw)
        }
    }

    fun updateSettings(mutate: (SwitchlessSettings) -> SwitchlessSettings) {
        if (!NativeEngine.ensureLoaded()) return
        val next = mutate(_state.value.settings)
        _state.value = _state.value.copy(settings = next)
        scope.launch {
            val req = JSONObject()
                .put("op", "set_settings")
                .put("settings", next.toJsonObject())
                .toString()
            val raw = NativeEngine.switchlessDispatch(req)
            applySettingsJson(raw)
        }
    }

    fun setEnabled(enabled: Boolean) {
        if (!NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(
            settings = _state.value.settings.copy(enabled = enabled),
            actionMenuOpen = false,
            lastPreview = if (enabled) _state.value.lastPreview else SwitchlessPreview.EMPTY,
        )
        scope.launch {
            val req = JSONObject()
                .put("op", "set_enabled")
                .put("enabled", enabled)
                .toString()
            val raw = NativeEngine.switchlessDispatch(req)
            applySettingsJson(raw)
        }
    }

    fun onPreviewUpdated(preview: SwitchlessPreview?) {
        _state.value = _state.value.copy(
            lastPreview = preview ?: SwitchlessPreview.EMPTY,
            actionMenuOpen = false,
            polishOptions = emptyList(),
            explanationText = null,
        )
    }

    fun setActionMenuOpen(open: Boolean) {
        _state.value = _state.value.copy(
            actionMenuOpen = open,
            polishOptions = emptyList(),
            explanationText = null,
        )
    }

    fun clearTransientOverlays() {
        _state.value = _state.value.copy(
            actionMenuOpen = false,
            polishOptions = emptyList(),
            explanationText = null,
            noticeMessage = null,
        )
    }

    fun resetDraft(sessionId: Long, keepRevert: Boolean = true) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) {
            _state.value = _state.value.copy(lastPreview = SwitchlessPreview.EMPTY, actionMenuOpen = false)
            return
        }
        val raw = NativeEngine.switchlessDispatch(
            JSONObject()
                .put("op", "reset")
                .put("session_id", sessionId)
                .put("keep_revert", keepRevert)
                .toString(),
        )
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() }
        val preview = SwitchlessPreview.fromJsonObject(obj?.optJSONObject("preview")) ?: SwitchlessPreview.EMPTY
        _state.value = _state.value.copy(lastPreview = preview, actionMenuOpen = false)
    }

    fun pickCandidate(
        sessionId: Long,
        index: Int,
        onApply: (SwitchlessApplyOutcome) -> Unit,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        val raw = NativeEngine.switchlessDispatch(
            JSONObject()
                .put("op", "pick_candidate")
                .put("session_id", sessionId)
                .put("index", index)
                .toString(),
        )
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
        if (!obj.optBoolean("ok", false)) return
        val applied = SwitchlessApplyOutcome.fromJsonObject(obj.optJSONObject("applied")) ?: return
        val preview = SwitchlessPreview.fromJsonObject(obj.optJSONObject("preview")) ?: SwitchlessPreview.EMPTY
        _state.value = _state.value.copy(lastPreview = preview, actionMenuOpen = false)
        onApply(applied)
    }

    fun pickPolishOption(
        sessionId: Long,
        index: Int,
        onApply: (SwitchlessApplyOutcome) -> Unit,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        val raw = NativeEngine.switchlessDispatch(
            JSONObject()
                .put("op", "pick_polish_option")
                .put("session_id", sessionId)
                .put("index", index)
                .toString(),
        )
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
        if (!obj.optBoolean("ok", false)) return
        val applied = SwitchlessApplyOutcome.fromJsonObject(obj.optJSONObject("applied")) ?: return
        val preview = SwitchlessPreview.fromJsonObject(obj.optJSONObject("preview")) ?: SwitchlessPreview.EMPTY
        _state.value = _state.value.copy(
            lastPreview = preview,
            actionMenuOpen = false,
            polishOptions = emptyList(),
        )
        onApply(applied)
    }

    fun triggerConvert(
        sessionId: Long,
        forceAi: Boolean,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?,
        appName: String? = null,
        bundleId: String? = null,
        onApply: (SwitchlessApplyOutcome) -> Unit,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(
            actionMenuOpen = false,
            polishOptions = emptyList(),
            explanationText = null,
        )
        val req = JSONObject()
            .put("op", "prepare_convert")
            .put("session_id", sessionId)
            .put("force_ai", forceAi)
        if (!selectedText.isNullOrEmpty()) req.put("selected_text", selectedText)
        if (!contextBefore.isNullOrEmpty()) req.put("context_before", contextBefore)
        if (!hostBefore.isNullOrEmpty()) req.put("host_before", hostBefore)
        if (!appName.isNullOrEmpty()) req.put("app_name", appName)
        if (!bundleId.isNullOrEmpty()) req.put("bundle_id", bundleId)

        val raw = NativeEngine.switchlessDispatch(req.toString())
        handlePrepareResponse(sessionId, raw, onApply)
    }

    fun triggerPolish(
        sessionId: Long,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?,
        onApply: (SwitchlessApplyOutcome) -> Unit,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(
            actionMenuOpen = false,
            polishOptions = emptyList(),
            explanationText = null,
        )
        val req = JSONObject()
            .put("op", "prepare_polish")
            .put("session_id", sessionId)
        if (!selectedText.isNullOrEmpty()) req.put("selected_text", selectedText)
        if (!contextBefore.isNullOrEmpty()) req.put("context_before", contextBefore)
        if (!hostBefore.isNullOrEmpty()) req.put("host_before", hostBefore)

        val raw = NativeEngine.switchlessDispatch(req.toString())
        handlePrepareResponse(sessionId, raw, onApply)
    }

    fun triggerExplain(
        sessionId: Long,
        selectedText: String?,
        contextBefore: String?,
        hostBefore: String?,
        appName: String? = null,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(
            actionMenuOpen = false,
            polishOptions = emptyList(),
            explanationText = null,
        )
        val req = JSONObject()
            .put("op", "prepare_explain")
            .put("session_id", sessionId)
        if (!selectedText.isNullOrEmpty()) req.put("selected_text", selectedText)
        if (!contextBefore.isNullOrEmpty()) req.put("context_before", contextBefore)
        if (!hostBefore.isNullOrEmpty()) req.put("host_before", hostBefore)
        if (!appName.isNullOrEmpty()) req.put("app_name", appName)

        val raw = NativeEngine.switchlessDispatch(req.toString())
        handlePrepareResponse(sessionId, raw) { _ -> }
    }

    fun triggerRevert(
        sessionId: Long,
        onRestore: (SwitchlessRevertOutcome) -> Unit,
    ) {
        if (sessionId == 0L || !NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(actionMenuOpen = false)
        val raw = NativeEngine.switchlessDispatch(
            JSONObject()
                .put("op", "revert")
                .put("session_id", sessionId)
                .toString(),
        )
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() }
        if (obj == null || !obj.optBoolean("ok", false)) {
            showNotice(obj?.optString("error", "没有可撤销的转换记录") ?: "没有可撤销的转换记录", isError = false)
            return
        }
        val rev = SwitchlessRevertOutcome.fromJsonObject(obj.optJSONObject("reverted")) ?: return
        val preview = SwitchlessPreview.fromJsonObject(obj.optJSONObject("preview")) ?: SwitchlessPreview.EMPTY
        _state.value = _state.value.copy(lastPreview = preview)
        onRestore(rev)
        if (!preview.active) {
            showNotice("已撤销还原原文", isError = false)
        }
    }

    fun cancelInFlight(sessionId: Long) {
        activeJob?.cancel()
        activeJob = null
        val sid = if (sessionId != 0L) sessionId else activeSessionId
        val reqId = activeRequestId
        activeSessionId = 0L
        activeRequestId = 0L
        if (sid != 0L && NativeEngine.ensureLoaded()) {
            val req = JSONObject().put("op", "cancel_remote").put("session_id", sid)
            if (reqId != 0L) req.put("request_id", reqId)
            NativeEngine.switchlessDispatch(req.toString())
        }
        _state.value = _state.value.copy(
            busyTitle = null,
            polishOptions = emptyList(),
            explanationText = null,
            noticeMessage = null,
        )
    }

    fun probeModels(endpoint: String, apiKey: String) {
        if (!NativeEngine.ensureLoaded()) return
        _state.value = _state.value.copy(probingModels = true, probeMessage = null)
        scope.launch {
            val urlsRaw = NativeEngine.switchlessDispatch(
                JSONObject()
                    .put("op", "resolve_urls")
                    .put("endpoint", endpoint)
                    .toString(),
            )
            val modelsUrl = urlsRaw?.let { runCatching { JSONObject(it).optString("models_url", "") }.getOrNull() }.orEmpty()
            val result = SwitchlessByokClient.probeModels(modelsUrl, apiKey)
            result.fold(
                onSuccess = { res ->
                    val msg = if (res.modelsEndpointMissing) {
                        "连接正常（${res.latencyMs} ms），该服务未提供 /models，请手动填写模型名。"
                    } else {
                        "连接成功（${res.latencyMs} ms），发现 ${res.models.size} 个模型。"
                    }
                    _state.value = _state.value.copy(
                        probingModels = false,
                        discoveredModels = res.models,
                        probeMessage = msg,
                        probeIsError = false,
                    )
                },
                onFailure = { err ->
                    _state.value = _state.value.copy(
                        probingModels = false,
                        probeMessage = err.message ?: "连接失败",
                        probeIsError = true,
                    )
                },
            )
        }
    }

    private fun handlePrepareResponse(
        sessionId: Long,
        raw: String?,
        onApply: (SwitchlessApplyOutcome) -> Unit,
    ) {
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() }
        if (obj == null || !obj.optBoolean("ok", false)) {
            showNotice(obj?.optString("error", "转换失败") ?: "转换失败", isError = true)
            return
        }
        val outcome = SwitchlessPrepareOutcome.fromJsonObject(obj.optJSONObject("outcome")) ?: return
        val preview = SwitchlessPreview.fromJsonObject(obj.optJSONObject("preview")) ?: SwitchlessPreview.EMPTY

        when (outcome.mode) {
            "noop" -> {
                _state.value = _state.value.copy(lastPreview = preview)
                outcome.reason?.let { showNotice(it, isError = false) }
            }
            "local" -> {
                _state.value = _state.value.copy(lastPreview = preview)
                onApply(
                    SwitchlessApplyOutcome(
                        replaceUtf16Len = outcome.replaceUtf16Len,
                        expectedOriginal = outcome.expectedOriginal,
                        commitText = outcome.commitText,
                        fromSelection = outcome.fromSelection,
                        canRevert = outcome.canRevert,
                    )
                )
                outcome.notice?.let { showNotice(it, isError = false) }
            }
            "byok" -> {
                val http = outcome.http ?: return
                val reqId = outcome.requestId
                val busyLabel = when (outcome.action) {
                    "polish" -> "AI 润色中…"
                    "explain" -> "AI 解释中…"
                    else -> "AI 转换中…"
                }
                activeJob?.cancel()
                activeSessionId = sessionId
                activeRequestId = reqId
                _state.value = _state.value.copy(busyTitle = busyLabel, noticeMessage = null)

                activeJob = scope.launch {
                    try {
                        val res = SwitchlessByokClient.execute(http)
                        if (activeSessionId != sessionId || activeRequestId != reqId) return@launch
                        res.fold(
                            onSuccess = { body ->
                                val doneRaw = NativeEngine.switchlessDispatch(
                                    JSONObject()
                                        .put("op", "complete_remote")
                                        .put("session_id", sessionId)
                                        .put("request_id", reqId)
                                        .put("raw_response", body)
                                        .toString(),
                                )
                                val doneObj = doneRaw?.let { runCatching { JSONObject(it) }.getOrNull() }
                                val applied = SwitchlessApplyOutcome.fromJsonObject(doneObj?.optJSONObject("applied"))
                                val nextPreview = SwitchlessPreview.fromJsonObject(doneObj?.optJSONObject("preview"))
                                    ?: SwitchlessPreview.EMPTY
                                activeSessionId = 0L
                                activeRequestId = 0L
                                if (doneObj?.optBoolean("ok", false) == true && applied != null) {
                                    when {
                                        applied.action == "explain" && !applied.explanation.isNullOrBlank() -> {
                                            _state.value = _state.value.copy(
                                                busyTitle = null,
                                                lastPreview = nextPreview,
                                                explanationText = applied.explanation,
                                            )
                                        }
                                        applied.polishOptions.size > 1 -> {
                                            _state.value = _state.value.copy(
                                                busyTitle = null,
                                                lastPreview = nextPreview,
                                                polishOptions = applied.polishOptions,
                                            )
                                        }
                                        else -> {
                                            _state.value = _state.value.copy(
                                                busyTitle = null,
                                                lastPreview = nextPreview,
                                                polishOptions = emptyList(),
                                                explanationText = null,
                                            )
                                            withContext(Dispatchers.Main) { onApply(applied) }
                                        }
                                    }
                                } else {
                                    _state.value = _state.value.copy(busyTitle = null, lastPreview = nextPreview)
                                    showNotice(
                                        doneObj?.optString("error", "解析转换结果失败") ?: "解析转换结果失败",
                                        isError = true,
                                    )
                                }
                            },
                            onFailure = { err ->
                                activeSessionId = 0L
                                activeRequestId = 0L
                                _state.value = _state.value.copy(
            busyTitle = null,
            polishOptions = emptyList(),
            explanationText = null,
            noticeMessage = null,
        )
                                showNotice(err.message ?: "请求失败", isError = true)
                            },
                        )
                    } catch (_: CancellationException) {
                        _state.value = _state.value.copy(
            busyTitle = null,
            polishOptions = emptyList(),
            explanationText = null,
            noticeMessage = null,
        )
                    }
                }
            }
        }
    }

    private fun showNotice(message: String, isError: Boolean, durationMs: Long = 2600L) {
        noticeJob?.cancel()
        _state.value = _state.value.copy(noticeMessage = message, noticeIsError = isError)
        noticeJob = scope.launch {
            delay(durationMs)
            if (_state.value.noticeMessage == message) {
                _state.value = _state.value.copy(noticeMessage = null)
            }
        }
    }

    private fun applySettingsJson(raw: String?) {
        val obj = raw?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
        if (!obj.optBoolean("ok", false)) return
        val settings = SwitchlessSettings.fromJsonObject(obj.optJSONObject("settings"))
        val langs = SwitchlessLanguageSpec.fromJsonArray(obj.optJSONArray("languages"))
        val presets = SwitchlessPreset.fromJsonArray(obj.optJSONArray("presets"))
        val cur = _state.value
        _state.value = cur.copy(
            settings = settings,
            languages = if (langs.isNotEmpty()) langs else cur.languages,
            presets = if (presets.isNotEmpty()) presets else cur.presets,
            chatUrlPreview = obj.optString("chat_url", cur.chatUrlPreview),
            modelsUrlPreview = obj.optString("models_url", cur.modelsUrlPreview),
        )
    }
}
