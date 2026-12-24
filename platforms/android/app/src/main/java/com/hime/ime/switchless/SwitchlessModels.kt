package com.hime.ime.switchless

import com.hime.ime.engine.SwitchlessPreview
import org.json.JSONArray
import org.json.JSONObject

data class SwitchlessSettings(
    val enabled: Boolean = false,
    val showLivePreview: Boolean = true,
    val triggerKey: String = "caps_lock",
    val forceAiKey: String = "option_return",
    val doubleTapMenu: Boolean = true,
    val doubleTapWindowMs: Int = 220,
    val routingMode: String = "smart_auto",
    val protocol: String = "openai_chat",
    val endpoint: String = "",
    val apiKey: String = "",
    val model: String = "",
    val timeoutSeconds: Int = 15,
    val targetLanguages: List<String> = listOf("zh-Hans", "ja"),
    val contextChars: Int = 100,
    val privacyMasking: Boolean = true,
    val smartPunctuation: Boolean = true,
    val autoSpace: Boolean = true,
    val polishPrompt: String = "",
) {
    val hasByokConfigured: Boolean
        get() = endpoint.isNotBlank() && model.isNotBlank()

    fun toJsonObject(): JSONObject = JSONObject().apply {
        put("enabled", enabled)
        put("show_live_preview", showLivePreview)
        put("trigger_key", triggerKey)
        put("force_ai_key", forceAiKey)
        put("double_tap_menu", doubleTapMenu)
        put("double_tap_window_ms", doubleTapWindowMs)
        put("routing_mode", routingMode)
        put("protocol", protocol)
        put("endpoint", endpoint)
        put("api_key", apiKey)
        put("model", model)
        put("timeout_seconds", timeoutSeconds)
        put("target_languages", JSONArray(targetLanguages))
        put("context_chars", contextChars)
        put("privacy_masking", privacyMasking)
        put("smart_punctuation", smartPunctuation)
        put("auto_space", autoSpace)
        put("polish_prompt", polishPrompt)
    }

    companion object {
        fun fromJsonObject(obj: JSONObject?): SwitchlessSettings {
            if (obj == null) return SwitchlessSettings()
            val langsArr = obj.optJSONArray("target_languages")
            val langs = if (langsArr != null && langsArr.length() > 0) {
                ArrayList<String>(langsArr.length()).also { list ->
                    for (i in 0 until langsArr.length()) {
                        langsArr.optString(i, "").takeIf { it.isNotBlank() }?.let(list::add)
                    }
                }
            } else {
                listOf("zh-Hans", "ja")
            }
            return SwitchlessSettings(
                enabled = obj.optBoolean("enabled", false),
                showLivePreview = obj.optBoolean("show_live_preview", true),
                triggerKey = obj.optString("trigger_key", "caps_lock"),
                forceAiKey = obj.optString("force_ai_key", "option_return"),
                doubleTapMenu = obj.optBoolean("double_tap_menu", true),
                doubleTapWindowMs = obj.optInt("double_tap_window_ms", 220),
                routingMode = obj.optString("routing_mode", "smart_auto"),
                protocol = obj.optString("protocol", "openai_chat"),
                endpoint = obj.optString("endpoint", ""),
                apiKey = obj.optString("api_key", ""),
                model = obj.optString("model", ""),
                timeoutSeconds = obj.optInt("timeout_seconds", 15),
                targetLanguages = langs,
                contextChars = obj.optInt("context_chars", 100),
                privacyMasking = obj.optBoolean("privacy_masking", true),
                smartPunctuation = obj.optBoolean("smart_punctuation", true),
                autoSpace = obj.optBoolean("auto_space", true),
                polishPrompt = obj.optString("polish_prompt", ""),
            )
        }
    }
}

data class SwitchlessLanguageSpec(
    val id: String,
    val name: String,
    val nativeName: String,
    val inputHint: String,
    val shortV3Mode: String,
) {
    companion object {
        fun fromJsonArray(arr: JSONArray?): List<SwitchlessLanguageSpec> {
            if (arr == null) return emptyList()
            val out = ArrayList<SwitchlessLanguageSpec>(arr.length())
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                out.add(
                    SwitchlessLanguageSpec(
                        id = o.optString("id", ""),
                        name = o.optString("name", ""),
                        nativeName = o.optString("native_name", ""),
                        inputHint = o.optString("input_hint", ""),
                        shortV3Mode = o.optString("short_v3_mode", ""),
                    )
                )
            }
            return out
        }
    }
}

data class SwitchlessPreset(
    val id: String,
    val label: String,
    val endpoint: String,
    val model: String,
    val protocol: String,
    val requiresKey: Boolean,
) {
    companion object {
        fun fromJsonArray(arr: JSONArray?): List<SwitchlessPreset> {
            if (arr == null) return emptyList()
            val out = ArrayList<SwitchlessPreset>(arr.length())
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                out.add(
                    SwitchlessPreset(
                        id = o.optString("id", ""),
                        label = o.optString("label", ""),
                        endpoint = o.optString("endpoint", ""),
                        model = o.optString("model", ""),
                        protocol = o.optString("protocol", "openai_chat"),
                        requiresKey = o.optBoolean("requires_key", true),
                    )
                )
            }
            return out
        }
    }
}

data class SwitchlessHttpRequest(
    val url: String,
    val method: String,
    val headers: List<Pair<String, String>>,
    val body: String,
    val timeoutSeconds: Int,
) {
    companion object {
        fun fromJsonObject(obj: JSONObject?): SwitchlessHttpRequest? {
            if (obj == null) return null
            val url = obj.optString("url", "")
            if (url.isBlank()) return null
            val headersArr = obj.optJSONArray("headers")
            val headers = ArrayList<Pair<String, String>>()
            if (headersArr != null) {
                for (i in 0 until headersArr.length()) {
                    val pair = headersArr.optJSONArray(i) ?: continue
                    if (pair.length() >= 2) {
                        headers.add(pair.optString(0, "") to pair.optString(1, ""))
                    }
                }
            }
            return SwitchlessHttpRequest(
                url = url,
                method = obj.optString("method", "POST"),
                headers = headers,
                body = obj.optString("body", ""),
                timeoutSeconds = obj.optInt("timeout_seconds", 15),
            )
        }
    }
}

data class SwitchlessPrepareOutcome(
    val mode: String,
    val reason: String? = null,
    val requestId: Long = 0L,
    val action: String = "convert",
    val replaceUtf16Len: Int = 0,
    val expectedOriginal: String = "",
    val commitText: String = "",
    val fromSelection: Boolean = false,
    val canRevert: Boolean = false,
    val notice: String? = null,
    val http: SwitchlessHttpRequest? = null,
) {
    companion object {
        fun fromJsonObject(obj: JSONObject?): SwitchlessPrepareOutcome? {
            if (obj == null) return null
            val mode = obj.optString("mode", "")
            if (mode.isBlank()) return null
            return SwitchlessPrepareOutcome(
                mode = mode,
                reason = obj.optString("reason", "").takeIf { it.isNotEmpty() && !obj.isNull("reason") },
                requestId = obj.optLong("request_id", 0L),
                action = obj.optString("action", "convert"),
                replaceUtf16Len = obj.optInt("replace_utf16_len", 0),
                expectedOriginal = obj.optString("expected_original", ""),
                commitText = obj.optString("commit_text", ""),
                fromSelection = obj.optBoolean("from_selection", false),
                canRevert = obj.optBoolean("can_revert", false),
                notice = obj.optString("notice", "").takeIf { it.isNotEmpty() && !obj.isNull("notice") },
                http = SwitchlessHttpRequest.fromJsonObject(obj.optJSONObject("http")),
            )
        }
    }
}

data class SwitchlessPolishOption(
    val slot: Int,
    val label: String,
    val text: String,
) {
    companion object {
        fun fromJsonArray(arr: JSONArray?): List<SwitchlessPolishOption> {
            if (arr == null) return emptyList()
            val out = ArrayList<SwitchlessPolishOption>(arr.length())
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                out.add(
                    SwitchlessPolishOption(
                        slot = o.optInt("slot", i + 1),
                        label = o.optString("label", "润色"),
                        text = o.optString("text", ""),
                    )
                )
            }
            return out
        }
    }
}

data class SwitchlessApplyOutcome(
    val action: String = "convert",
    val replaceUtf16Len: Int,
    val expectedOriginal: String,
    val commitText: String,
    val fromSelection: Boolean,
    val canRevert: Boolean,
    val polishOptions: List<SwitchlessPolishOption> = emptyList(),
    val explanation: String? = null,
) {
    companion object {
        fun fromJsonObject(obj: JSONObject?): SwitchlessApplyOutcome? {
            if (obj == null) return null
            return SwitchlessApplyOutcome(
                action = obj.optString("action", "convert"),
                replaceUtf16Len = obj.optInt("replace_utf16_len", 0),
                expectedOriginal = obj.optString("expected_original", ""),
                commitText = obj.optString("commit_text", ""),
                fromSelection = obj.optBoolean("from_selection", false),
                canRevert = obj.optBoolean("can_revert", false),
                polishOptions = SwitchlessPolishOption.fromJsonArray(obj.optJSONArray("polish_options")),
                explanation = obj.optString("explanation", "").takeIf { it.isNotEmpty() && !obj.isNull("explanation") },
            )
        }
    }
}

data class SwitchlessRevertOutcome(
    val replaceUtf16Len: Int,
    val expectedCommitted: String,
    val restoreText: String,
    val canRevert: Boolean,
) {
    companion object {
        fun fromJsonObject(obj: JSONObject?): SwitchlessRevertOutcome? {
            if (obj == null) return null
            return SwitchlessRevertOutcome(
                replaceUtf16Len = obj.optInt("replace_utf16_len", 0),
                expectedCommitted = obj.optString("expected_committed", ""),
                restoreText = obj.optString("restore_text", ""),
                canRevert = obj.optBoolean("can_revert", false),
            )
        }
    }
}

data class SwitchlessUiState(
    val settings: SwitchlessSettings = SwitchlessSettings(),
    val languages: List<SwitchlessLanguageSpec> = emptyList(),
    val presets: List<SwitchlessPreset> = emptyList(),
    val chatUrlPreview: String = "",
    val modelsUrlPreview: String = "",
    val busyTitle: String? = null,
    val noticeMessage: String? = null,
    val noticeIsError: Boolean = false,
    val actionMenuOpen: Boolean = false,
    val polishOptions: List<SwitchlessPolishOption> = emptyList(),
    val explanationText: String? = null,
    val lastPreview: SwitchlessPreview = SwitchlessPreview.EMPTY,
    val probingModels: Boolean = false,
    val discoveredModels: List<String> = emptyList(),
    val probeMessage: String? = null,
    val probeIsError: Boolean = false,
)
