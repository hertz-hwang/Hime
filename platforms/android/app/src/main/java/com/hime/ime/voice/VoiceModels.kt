package com.hime.ime.voice

import org.json.JSONArray
import org.json.JSONObject

/**
 * Pure JSON data mirrors for `crates/hime-voice` (`NativeEngine.voice*`).
 * Zero external serialization dependencies; uses Android's built-in `org.json`.
 */

data class VoiceModelChoice(
    val model: String = "",
    val language: String = "zh",
) {
    fun toJson(): JSONObject = JSONObject()
        .put("model", model)
        .put("language", language)

    companion object {
        fun fromJson(obj: JSONObject?): VoiceModelChoice = if (obj == null) {
            VoiceModelChoice()
        } else {
            VoiceModelChoice(
                model = obj.optString("model", ""),
                language = obj.optString("language", "zh"),
            )
        }
    }
}

data class VoiceOpenAiEndpoint(
    val id: String = "",
    val name: String = "",
    val baseUrl: String = "http://127.0.0.1:11234/v1",
    val apiKey: String = "",
    val model: String = "",
    val timeoutSeconds: Long = 60L,
    val sendPrompt: Boolean = true,
    val sendLanguage: Boolean = true,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("id", id)
        .put("name", name)
        .put("base_url", baseUrl)
        .put("api_key", apiKey)
        .put("model", model)
        .put("timeout_seconds", timeoutSeconds)
        .put("send_prompt", sendPrompt)
        .put("send_language", sendLanguage)

    companion object {
        fun fromJson(obj: JSONObject): VoiceOpenAiEndpoint = VoiceOpenAiEndpoint(
            id = obj.optString("id", ""),
            name = obj.optString("name", ""),
            baseUrl = obj.optString("base_url", ""),
            apiKey = obj.optString("api_key", ""),
            model = obj.optString("model", ""),
            timeoutSeconds = obj.optLong("timeout_seconds", 60L),
            sendPrompt = obj.optBoolean("send_prompt", true),
            sendLanguage = obj.optBoolean("send_language", true),
        )
    }
}

data class VoiceVocabularyEntry(
    val term: String,
    val soundsLike: List<String> = emptyList(),
) {
    fun toJson(): JSONObject = JSONObject()
        .put("term", term)
        .put("sounds_like", JSONArray(soundsLike))

    companion object {
        fun fromJson(obj: JSONObject): VoiceVocabularyEntry = VoiceVocabularyEntry(
            term = obj.optString("term", ""),
            soundsLike = obj.optJSONArray("sounds_like").toStringList(),
        )
    }
}

data class VoiceTextReplacement(
    val matchedPhrase: String,
    val output: String,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("matched_phrase", matchedPhrase)
        .put("output", output)

    companion object {
        fun fromJson(obj: JSONObject): VoiceTextReplacement = VoiceTextReplacement(
            matchedPhrase = obj.optString("matched_phrase", ""),
            output = obj.optString("output", ""),
        )
    }
}

data class VoiceRewriteSettings(
    val enabled: Boolean = false,
    val endpoint: String = "http://127.0.0.1:11434/v1/chat/completions",
    val apiKey: String = "",
    val model: String = "",
    val prompt: String = "将语音转写整理为自然、准确、无口癖的书面表达，保持原意不变，不要添加任何解释或引号。",
    val deadlineSeconds: Long = 20L,
    val skipUnderWords: Int = 0,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("enabled", enabled)
        .put("endpoint", endpoint)
        .put("api_key", apiKey)
        .put("model", model)
        .put("prompt", prompt)
        .put("deadline_seconds", deadlineSeconds)
        .put("skip_under_words", skipUnderWords)

    companion object {
        fun fromJson(obj: JSONObject?): VoiceRewriteSettings = if (obj == null) {
            VoiceRewriteSettings()
        } else {
            VoiceRewriteSettings(
                enabled = obj.optBoolean("enabled", false),
                endpoint = obj.optString("endpoint", "http://127.0.0.1:11434/v1/chat/completions"),
                apiKey = obj.optString("api_key", ""),
                model = obj.optString("model", ""),
                prompt = obj.optString(
                    "prompt",
                    "将语音转写整理为自然、准确、无口癖的书面表达，保持原意不变，不要添加任何解释或引号。",
                ),
                deadlineSeconds = obj.optLong("deadline_seconds", 20L),
                skipUnderWords = obj.optInt("skip_under_words", 0),
            )
        }
    }
}

data class VoiceDictationMode(
    val id: String = "global",
    val name: String = "全局默认",
    val applications: List<String> = emptyList(),
    val browserHosts: List<String> = emptyList(),
    val replacements: List<VoiceTextReplacement> = emptyList(),
    val transformations: List<String> = emptyList(),
    val vocabulary: List<VoiceVocabularyEntry> = emptyList(),
    val speech: VoiceModelChoice? = null,
    val rewrite: VoiceRewriteSettings = VoiceRewriteSettings(),
) {
    fun toJson(): JSONObject = JSONObject()
        .put("id", id)
        .put("name", name)
        .put("applications", JSONArray(applications))
        .put("browser_hosts", JSONArray(browserHosts))
        .put("replacements", JSONArray().apply { replacements.forEach { put(it.toJson()) } })
        .put("transformations", JSONArray(transformations))
        .put("vocabulary", JSONArray().apply { vocabulary.forEach { put(it.toJson()) } })
        .apply { if (speech != null) put("speech", speech.toJson()) }
        .put("rewrite", rewrite.toJson())

    companion object {
        fun fromJson(obj: JSONObject?): VoiceDictationMode = if (obj == null) {
            VoiceDictationMode()
        } else {
            val reps = mutableListOf<VoiceTextReplacement>()
            obj.optJSONArray("replacements")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { reps.add(VoiceTextReplacement.fromJson(it)) }
                }
            }
            val vocabs = mutableListOf<VoiceVocabularyEntry>()
            obj.optJSONArray("vocabulary")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { vocabs.add(VoiceVocabularyEntry.fromJson(it)) }
                }
            }
            VoiceDictationMode(
                id = obj.optString("id", "global"),
                name = obj.optString("name", "全局默认"),
                applications = obj.optJSONArray("applications").toStringList(),
                browserHosts = obj.optJSONArray("browser_hosts").toStringList(),
                replacements = reps,
                transformations = obj.optJSONArray("transformations").toStringList(),
                vocabulary = vocabs,
                speech = obj.optJSONObject("speech")?.let { VoiceModelChoice.fromJson(it) },
                rewrite = VoiceRewriteSettings.fromJson(obj.optJSONObject("rewrite")),
            )
        }
    }
}

/**
 * Wrapper around the complete `VoiceSettings` JSON returned by Rust.
 * Preserves all desktop-specific fields intact in `rawJson` when saving updates from Android.
 */
data class VoiceSettings(
    val rawJson: JSONObject = JSONObject(),
    val enabled: Boolean = true,
    val selection: VoiceModelChoice = VoiceModelChoice(),
    val openaiAsrModels: List<VoiceOpenAiEndpoint> = emptyList(),
    val chineseScript: String = "simplified",
    val cjkSpacing: Boolean = true,
    val recordingAudioBehavior: String = "duck",
    val soundEffects: Boolean = true,
    val soundEffectVolume: Float = 0.7f,
    val soundTheme: String = "signature",
    val hudProcessingStyle: String = "flow",
    val liveTextPreview: Boolean = true,
    val vocabulary: List<VoiceVocabularyEntry> = emptyList(),
    val vocabularyBoost: String = "normal",
    val removeFillerWords: Boolean = true,
    val spokenFormatting: Boolean = false,
    val spokenSymbols: Boolean = false,
    val dictationStyle: String = "none",
    val defaultMode: VoiceDictationMode = VoiceDictationMode(),
    val historyRetention: String = "week",
    val keepRecordings: Boolean = false,
    val typingWpm: Int = 45,
) {
    fun toJson(): JSONObject {
        val out = JSONObject(rawJson.toString())
        out.put("enabled", enabled)
        out.put("selection", selection.toJson())
        out.put("openai_asr_models", JSONArray().apply { openaiAsrModels.forEach { put(it.toJson()) } })
        out.put("chinese_script", chineseScript)
        out.put("cjk_spacing", cjkSpacing)
        out.put("recording_audio_behavior", recordingAudioBehavior)
        out.put("sound_effects", soundEffects)
        out.put("sound_effect_volume", soundEffectVolume.toDouble())
        out.put("sound_theme", soundTheme)
        out.put("hud_processing_style", hudProcessingStyle)
        out.put("live_text_preview", liveTextPreview)
        out.put("vocabulary", JSONArray().apply { vocabulary.forEach { put(it.toJson()) } })
        out.put("vocabulary_boost", vocabularyBoost)
        out.put("remove_filler_words", removeFillerWords)
        out.put("spoken_formatting", spokenFormatting)
        out.put("spoken_symbols", spokenSymbols)
        out.put("dictation_style", dictationStyle)
        val proc = out.optJSONObject("processing") ?: JSONObject()
        proc.put("default_mode", defaultMode.toJson())
        if (!proc.has("modes")) proc.put("modes", JSONArray())
        out.put("processing", proc)
        out.put("history_retention", historyRetention)
        out.put("keep_recordings", keepRecordings)
        out.put("typing_wpm", typingWpm)
        return out
    }

    companion object {
        fun fromJson(obj: JSONObject?): VoiceSettings {
            if (obj == null) return VoiceSettings()
            val endpoints = mutableListOf<VoiceOpenAiEndpoint>()
            obj.optJSONArray("openai_asr_models")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { endpoints.add(VoiceOpenAiEndpoint.fromJson(it)) }
                }
            }
            val vocabs = mutableListOf<VoiceVocabularyEntry>()
            obj.optJSONArray("vocabulary")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { vocabs.add(VoiceVocabularyEntry.fromJson(it)) }
                }
            }
            val proc = obj.optJSONObject("processing")
            return VoiceSettings(
                rawJson = JSONObject(obj.toString()),
                enabled = obj.optBoolean("enabled", true),
                selection = VoiceModelChoice.fromJson(obj.optJSONObject("selection")),
                openaiAsrModels = endpoints,
                chineseScript = obj.optString("chinese_script", "simplified"),
                cjkSpacing = obj.optBoolean("cjk_spacing", true),
                recordingAudioBehavior = obj.optString("recording_audio_behavior", "duck"),
                soundEffects = obj.optBoolean("sound_effects", true),
                soundEffectVolume = obj.optDouble("sound_effect_volume", 0.7).toFloat(),
                soundTheme = obj.optString("sound_theme", "signature"),
                hudProcessingStyle = obj.optString("hud_processing_style", "flow"),
                liveTextPreview = obj.optBoolean("live_text_preview", true),
                vocabulary = vocabs,
                vocabularyBoost = obj.optString("vocabulary_boost", "normal"),
                removeFillerWords = obj.optBoolean("remove_filler_words", true),
                spokenFormatting = obj.optBoolean("spoken_formatting", false),
                spokenSymbols = obj.optBoolean("spoken_symbols", false),
                dictationStyle = obj.optString("dictation_style", "none"),
                defaultMode = VoiceDictationMode.fromJson(proc?.optJSONObject("default_mode")),
                historyRetention = obj.optString("history_retention", "week"),
                keepRecordings = obj.optBoolean("keep_recordings", false),
                typingWpm = obj.optInt("typing_wpm", 45),
            )
        }
    }
}

data class VoiceLanguageOption(
    val code: String,
    val label: String,
)

data class VoiceModelStatusEntry(
    val id: String,
    val name: String,
    val summary: String,
    val architecture: String,
    val fileName: String,
    val downloadUrl: String,
    val sha256: String,
    val expectedBytes: Long,
    val installed: Boolean,
    val installedBytes: Long?,
    val localPath: String,
    val isCustom: Boolean,
    val isSystem: Boolean,
    val isRemote: Boolean,
    val apiBaseUrl: String,
    val apiModel: String,
    val streams: Boolean,
    val supportsAuto: Boolean,
    val languages: List<String>,
    val badge: String?,
) {
    val isUsable: Boolean
        get() = installed || isSystem || isRemote

    val badgeLabel: String?
        get() = when (badge) {
            "recommended" -> "推荐"
            "fastest" -> "最快"
            "most_accurate" -> "最准"
            "vocabulary" -> "词表增强"
            else -> null
        }

    companion object {
        fun fromJson(obj: JSONObject): VoiceModelStatusEntry = VoiceModelStatusEntry(
            id = obj.optString("id", ""),
            name = obj.optString("name", ""),
            summary = obj.optString("summary", ""),
            architecture = obj.optString("architecture", ""),
            fileName = obj.optString("file_name", ""),
            downloadUrl = obj.optString("download_url", ""),
            sha256 = obj.optString("sha256", ""),
            expectedBytes = obj.optLong("expected_bytes", 0L),
            installed = obj.optBoolean("installed", false),
            installedBytes = if (obj.isNull("installed_bytes")) null else obj.optLong("installed_bytes", 0L),
            localPath = obj.optString("local_path", ""),
            isCustom = obj.optBoolean("is_custom", false),
            isSystem = obj.optBoolean("is_system", false),
            isRemote = obj.optBoolean("is_remote", false),
            apiBaseUrl = obj.optString("api_base_url", ""),
            apiModel = obj.optString("api_model", ""),
            streams = obj.optBoolean("streams", false),
            supportsAuto = obj.optBoolean("supports_auto", false),
            languages = obj.optJSONArray("languages").toStringList(),
            badge = obj.optString("badge", "").takeIf { it.isNotEmpty() && !obj.isNull("badge") },
        )
    }
}

data class VoiceModelsSnapshot(
    val modelsDir: String = "",
    val modelscopeBaseUrl: String = "https://www.modelscope.cn",
    val vadInstalled: Boolean = false,
    val vadPath: String = "",
    val vadDownloadUrl: String = "",
    val vadSha256: String = "",
    val vadExpectedBytes: Long = 0L,
    val activeModel: String = "",
    val activeLanguage: String = "zh",
    val languages: List<VoiceLanguageOption> = defaultLanguages(),
    val models: List<VoiceModelStatusEntry> = emptyList(),
) {
    companion object {
        fun defaultLanguages(): List<VoiceLanguageOption> = listOf(
            VoiceLanguageOption("zh", "中文 (普通话)"),
            VoiceLanguageOption("auto", "自动检测 (Auto)"),
            VoiceLanguageOption("en", "英语 (English)"),
            VoiceLanguageOption("yue", "粤语 (Cantonese)"),
            VoiceLanguageOption("ja", "日语 (日本語)"),
            VoiceLanguageOption("ko", "韩语 (한국어)"),
        )

        fun fromJson(obj: JSONObject?): VoiceModelsSnapshot {
            if (obj == null) return VoiceModelsSnapshot()
            val langs = mutableListOf<VoiceLanguageOption>()
            obj.optJSONArray("languages")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let {
                        langs.add(VoiceLanguageOption(it.optString("code"), it.optString("label")))
                    }
                }
            }
            val list = mutableListOf<VoiceModelStatusEntry>()
            obj.optJSONArray("models")?.let { arr ->
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { list.add(VoiceModelStatusEntry.fromJson(it)) }
                }
            }
            return VoiceModelsSnapshot(
                modelsDir = obj.optString("models_dir", ""),
                modelscopeBaseUrl = obj.optString("modelscope_base_url", "https://www.modelscope.cn"),
                vadInstalled = obj.optBoolean("vad_installed", false),
                vadPath = obj.optString("vad_path", ""),
                vadDownloadUrl = obj.optString("vad_download_url", ""),
                vadSha256 = obj.optString("vad_sha256", ""),
                vadExpectedBytes = obj.optLong("vad_expected_bytes", 0L),
                activeModel = obj.optString("active_model", ""),
                activeLanguage = obj.optString("active_language", "zh"),
                languages = langs.ifEmpty { defaultLanguages() },
                models = list,
            )
        }
    }
}

data class VoiceOpenAIRequestPlan(
    val id: String,
    val displayName: String,
    val transcriptionsUrl: String,
    val modelsUrl: String,
    val apiKey: String,
    val model: String,
    val language: String,
    val languageHint: String?,
    val prompt: String?,
    val timeoutSeconds: Long,
) {
    companion object {
        fun fromJson(obj: JSONObject): VoiceOpenAIRequestPlan = VoiceOpenAIRequestPlan(
            id = obj.optString("id", ""),
            displayName = obj.optString("display_name", ""),
            transcriptionsUrl = obj.optString("transcriptions_url", ""),
            modelsUrl = obj.optString("models_url", ""),
            apiKey = obj.optString("api_key", ""),
            model = obj.optString("model", ""),
            language = obj.optString("language", "zh"),
            languageHint = obj.optString("language_hint", "")
                .takeIf { it.isNotEmpty() && !obj.isNull("language_hint") },
            prompt = obj.optString("prompt", "")
                .takeIf { it.isNotEmpty() && !obj.isNull("prompt") },
            timeoutSeconds = obj.optLong("timeout_seconds", 60L),
        )
    }
}

data class VoiceDictationOutcome(
    val ok: Boolean,
    val speechDetected: Boolean,
    val rawText: String,
    val finalText: String,
    val insertText: String,
    val modeName: String,
    val modelName: String,
    val language: String,
    val audioMs: Long,
    val inferenceMs: Long,
    val totalMs: Long,
    val error: String?,
) {
    companion object {
        fun fromJson(obj: JSONObject?): VoiceDictationOutcome? {
            if (obj == null) return null
            return VoiceDictationOutcome(
                ok = obj.optBoolean("ok", false),
                speechDetected = obj.optBoolean("speech_detected", false),
                rawText = obj.optString("raw_text", ""),
                finalText = obj.optString("final_text", ""),
                insertText = obj.optString("insert_text", ""),
                modeName = obj.optString("mode_name", ""),
                modelName = obj.optString("model_name", ""),
                language = obj.optString("language", ""),
                audioMs = obj.optLong("audio_ms", 0L),
                inferenceMs = obj.optLong("inference_ms", 0L),
                totalMs = obj.optLong("total_ms", 0L),
                error = obj.optString("error", "").takeIf { it.isNotEmpty() && !obj.isNull("error") },
            )
        }
    }
}

data class VoiceHistoryEntry(
    val id: Long,
    val timestampMs: Long,
    val kind: String,
    val rawText: String,
    val finalText: String,
    val application: String?,
    val modeName: String?,
    val audioMs: Long,
    val inferenceMs: Long,
    val recordingBytes: Long,
    val model: String?,
    val language: String?,
) {
    companion object {
        fun fromJson(obj: JSONObject): VoiceHistoryEntry = VoiceHistoryEntry(
            id = obj.optLong("id", 0L),
            timestampMs = obj.optLong("timestamp_ms", 0L),
            kind = obj.optString("kind", "dictation"),
            rawText = obj.optString("raw_text", ""),
            finalText = obj.optString("final_text", ""),
            application = obj.optString("application", "")
                .takeIf { it.isNotEmpty() && !obj.isNull("application") },
            modeName = obj.optString("mode_name", "")
                .takeIf { it.isNotEmpty() && !obj.isNull("mode_name") },
            audioMs = obj.optLong("audio_ms", 0L),
            inferenceMs = obj.optLong("inference_ms", 0L),
            recordingBytes = obj.optLong("recording_bytes", 0L),
            model = obj.optString("model", "").takeIf { it.isNotEmpty() && !obj.isNull("model") },
            language = obj.optString("language", "").takeIf { it.isNotEmpty() && !obj.isNull("language") },
        )
    }
}

data class VoiceHistoryStats(
    val totalDictations: Long = 0L,
    val totalWords: Long = 0L,
    val totalChars: Long = 0L,
    val totalAudioMs: Long = 0L,
    val estimatedTimeSavedSecs: Long = 0L,
    val retainedEntries: Int = 0,
    val recordingsBytes: Long = 0L,
) {
    companion object {
        fun fromJson(obj: JSONObject?): VoiceHistoryStats = if (obj == null) {
            VoiceHistoryStats()
        } else {
            VoiceHistoryStats(
                totalDictations = obj.optLong("total_dictations", 0L),
                totalWords = obj.optLong("total_words", 0L),
                totalChars = obj.optLong("total_chars", 0L),
                totalAudioMs = obj.optLong("total_audio_ms", 0L),
                estimatedTimeSavedSecs = obj.optLong("estimated_time_saved_secs", 0L),
                retainedEntries = obj.optInt("retained_entries", 0),
                recordingsBytes = obj.optLong("recordings_bytes", 0L),
            )
        }
    }
}

data class VoiceHudFrame(
    val phase: String,
    val visible: Boolean,
    val cols: Int,
    val rows: Int,
    val brightness: FloatArray,
    val freshness: FloatArray,
    val glowAlpha: Float,
) {
    companion object {
        fun fromJson(raw: String?): VoiceHudFrame? {
            if (raw.isNullOrBlank()) return null
            val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return null
            val cols = obj.optInt("cols", 43)
            val rows = obj.optInt("rows", 9)
            val bArr = obj.optJSONArray("brightness")
            val fArr = obj.optJSONArray("freshness")
            val b = FloatArray(bArr?.length() ?: 0) { i -> (bArr?.optDouble(i, 0.0) ?: 0.0).toFloat() }
            val f = FloatArray(fArr?.length() ?: 0) { i -> (fArr?.optDouble(i, 0.0) ?: 0.0).toFloat() }
            return VoiceHudFrame(
                phase = obj.optString("phase", "hidden"),
                visible = obj.optBoolean("visible", false),
                cols = cols,
                rows = rows,
                brightness = b,
                freshness = f,
                glowAlpha = obj.optDouble("glow_alpha", 0.0).toFloat(),
            )
        }
    }
}

sealed interface VoiceLiveStatus {
    data object Idle : VoiceLiveStatus
    data class Recording(
        val holding: Boolean,
        val cancelArmed: Boolean = false,
        val lockArmed: Boolean = false,
    ) : VoiceLiveStatus
    data object Transcribing : VoiceLiveStatus
    data class Error(val message: String) : VoiceLiveStatus
    data object NeedsPermission : VoiceLiveStatus
    data object NeedsModel : VoiceLiveStatus
}

data class VoiceDownloadState(
    val isDownloading: Boolean = false,
    val isVerifying: Boolean = false,
    val targetModelId: String? = null,
    val currentModelId: String? = null,
    val currentModelName: String = "",
    val bytesWritten: Long = 0L,
    val bytesExpected: Long = 0L,
    val bytesPerSecond: Long = 0L,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
) {
    val progress: Float
        get() = if (bytesExpected <= 0L) 0f else (bytesWritten.toFloat() / bytesExpected.toFloat()).coerceIn(0f, 1f)
}

data class VoiceUiState(
    val ready: Boolean = false,
    val micPermissionGranted: Boolean = false,
    val settings: VoiceSettings = VoiceSettings(),
    val models: VoiceModelsSnapshot = VoiceModelsSnapshot(),
    val download: VoiceDownloadState = VoiceDownloadState(),
    val history: List<VoiceHistoryEntry> = emptyList(),
    val stats: VoiceHistoryStats = VoiceHistoryStats(),
    val liveStatus: VoiceLiveStatus = VoiceLiveStatus.Idle,
    val liveMeterDbfs: Float = -120f,
    val liveTranscript: String = "",
    val activeModelLabel: String = "",
    val notice: String? = null,
    val playingHistoryId: Long? = null,
) {
    /**
     * Currently active voice model ONLY when it is actually usable (downloaded locally,
     * configured as an OpenAI API endpoint, or explicitly chosen Android system speech).
     */
    val activeUsableModel: VoiceModelStatusEntry?
        get() {
            val id = settings.selection.model
            if (id.isBlank()) return null
            return models.models.firstOrNull { it.id == id && it.isUsable }
        }
}

private fun JSONArray?.toStringList(): List<String> {
    if (this == null) return emptyList()
    val out = ArrayList<String>(length())
    for (i in 0 until length()) {
        val s = optString(i, "")
        if (s.isNotEmpty()) out.add(s)
    }
    return out
}
