package com.hime.ime

import com.hime.ime.engine.ShellPreferences
import com.hime.ime.ime.HimeKeyboardView
import com.hime.ime.ime.KeyAction
import com.hime.ime.ime.KeySpec
import com.hime.ime.ime.KeyStyle
import com.hime.ime.voice.VoiceHudFrame
import com.hime.ime.voice.VoiceManager
import com.hime.ime.voice.VoiceModelChoice
import com.hime.ime.voice.VoiceModelsSnapshot
import com.hime.ime.voice.VoiceOpenAIASR
import com.hime.ime.voice.VoiceOpenAiEndpoint
import com.hime.ime.voice.VoiceSettings
import com.hime.ime.voice.VoiceUiState
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.sin

class VoiceAndroidTest {
    @Test
    fun openAiUrlNormalizationHandlesBareHostAndV1AndFullPath() {
        assertEquals(
            "http://127.0.0.1:11234/v1/audio/transcriptions",
            VoiceOpenAIASR.resolveTranscriptionsUrl("127.0.0.1:11234"),
        )
        assertEquals(
            "http://192.168.1.50:11234/v1/audio/transcriptions",
            VoiceOpenAIASR.resolveTranscriptionsUrl("http://192.168.1.50:11234/v1/"),
        )
        assertEquals(
            "http://127.0.0.1:11234/v1/audio/transcriptions",
            VoiceOpenAIASR.resolveTranscriptionsUrl("http://127.0.0.1:11234/v1/audio/transcriptions"),
        )
        assertEquals(
            "https://api.groq.com/openai/v1/audio/transcriptions",
            VoiceOpenAIASR.resolveTranscriptionsUrl("https://api.groq.com/openai/v1"),
        )
        assertEquals(
            "http://127.0.0.1:11234/v1/models",
            VoiceOpenAIASR.resolveModelsUrl("http://127.0.0.1:11234/v1/audio/transcriptions"),
        )
    }

    @Test
    fun wavEncoderEnforcesSilenceGateAndValidRiffHeader() {
        val silent = FloatArray(16_000) { 0f }
        val encSilent = VoiceOpenAIASR.encodeWav16kMono(silent, 16_000)
        assertTrue(encSilent.isSilence)

        val tone = FloatArray(16_000) { i ->
            (0.25 * sin(2.0 * PI * 440.0 * i / 16_000.0)).toFloat()
        }
        val encTone = VoiceOpenAIASR.encodeWav16kMono(tone, 16_000)
        assertFalse(encTone.isSilence)
        assertEquals(1000L, encTone.audioMs)
        assertEquals(44 + 16_000 * 2, encTone.wavBytes.size)
        assertEquals("RIFF", String(encTone.wavBytes, 0, 4, Charsets.US_ASCII))
        assertEquals("WAVE", String(encTone.wavBytes, 8, 4, Charsets.US_ASCII))
    }

    @Test
    fun openAiParsersHandleJsonModelsAndFastApiDetailErrors() {
        val parsed = VoiceOpenAIASR.parseTranscriptionResponse(
            """{"text":"你好世界","language":"zh"}""",
        )
        assertNotNull(parsed)
        assertEquals("你好世界", parsed!!.first)
        assertEquals("zh", parsed.second)

        val models = VoiceOpenAIASR.parseModelsList(
            """{"object":"list","data":[{"id":"mlx-community/Qwen3-ASR-1.7B-8bit"}]}""",
        )
        assertEquals(listOf("mlx-community/Qwen3-ASR-1.7B-8bit"), models)

        assertEquals(
            "model not loaded",
            VoiceOpenAIASR.extractErrorMessage("""{"detail":"model not loaded"}"""),
        )
        assertEquals(
            "invalid api key",
            VoiceOpenAIASR.extractErrorMessage("""{"error":{"message":"invalid api key"}}"""),
        )
    }

    @Test
    fun modelScopeUrlAllowlistRejectsNonModelScopeHosts() {
        assertTrue(
            VoiceManager.isAllowedModelScopeUrl(
                "https://www.modelscope.cn/models/Brynnhhj/Qwen3-ASR-0.6B-gguf/resolve/master/Qwen3-ASR-0.6B-Q8_0.gguf",
            ),
        )
        assertTrue(
            VoiceManager.isAllowedModelScopeUrl(
                "https://cdn-lfs-cn-1.modelscope.cn/some/file.gguf",
            ),
        )
        assertFalse(VoiceManager.isAllowedModelScopeUrl("http://www.modelscope.cn/models/a/b"))
        assertFalse(VoiceManager.isAllowedModelScopeUrl("https://example.com/model.gguf"))
    }

    @Test
    fun voiceSettingsAndModelsJsonRoundtrip() {
        val settings = VoiceSettings(
            chineseScript = "traditional_tw",
            openaiAsrModels = listOf(
                VoiceOpenAiEndpoint(
                    id = "openai:mlx-qwen3",
                    name = "MLX Qwen3-ASR 1.7B",
                    baseUrl = "http://127.0.0.1:11234/v1",
                    model = "mlx-community/Qwen3-ASR-1.7B-8bit",
                ),
            ),
        )
        val roundtripped = VoiceSettings.fromJson(settings.toJson())
        assertEquals("traditional_tw", roundtripped.chineseScript)
        assertEquals(1, roundtripped.openaiAsrModels.size)
        assertEquals("mlx-community/Qwen3-ASR-1.7B-8bit", roundtripped.openaiAsrModels[0].model)

        val snap = VoiceModelsSnapshot.fromJson(
            JSONObject(
                """{"models_dir":"/data/voice/models","modelscope_base_url":"https://www.modelscope.cn","vad_installed":true,"models":[{"id":"qwen3_asr_0_6b","name":"Qwen3-ASR 0.6B","summary":"test","architecture":"qwen3_asr","file_name":"Qwen3-ASR-0.6B-Q8_0.gguf","download_url":"https://www.modelscope.cn/models/Brynnhhj/Qwen3-ASR-0.6B-gguf/resolve/master/Qwen3-ASR-0.6B-Q8_0.gguf","sha256":"abc","expected_bytes":850423456,"installed":false,"local_path":"/p","is_custom":false,"is_system":false,"is_remote":false,"streams":false,"supports_auto":true,"languages":["zh"]}]}""",
            ),
        )
        assertEquals("https://www.modelscope.cn", snap.modelscopeBaseUrl)
        assertEquals(1, snap.models.size)
        assertEquals("qwen3_asr_0_6b", snap.models[0].id)

        val frame = VoiceHudFrame.fromJson(
            """{"phase":"recording","visible":true,"cols":43,"rows":9,"brightness":[0.5,0.8],"freshness":[0.2,0.9],"glow_alpha":0.7}""",
        )
        assertNotNull(frame)
        assertEquals("recording", frame!!.phase)
        assertEquals(2, frame.brightness.size)
    }

    @Test
    fun uninstalledLocalModelIsNeverReportedAsActiveUsableModel() {
        val fresh = VoiceUiState()
        assertEquals("", fresh.settings.selection.model)
        assertNull(fresh.activeUsableModel)

        val snapNotInstalled = VoiceModelsSnapshot.fromJson(
            JSONObject(
                """{"models_dir":"/data/voice/models","modelscope_base_url":"https://www.modelscope.cn","vad_installed":false,"models":[{"id":"qwen3_asr_0_6b","name":"Qwen3-ASR 0.6B","summary":"test","architecture":"qwen3_asr","file_name":"Qwen3-ASR-0.6B-Q8_0.gguf","download_url":"https://www.modelscope.cn/models/Brynnhhj/Qwen3-ASR-0.6B-gguf/resolve/master/Qwen3-ASR-0.6B-Q8_0.gguf","sha256":"abc","expected_bytes":850423456,"installed":false,"local_path":"/p","is_custom":false,"is_system":false,"is_remote":false,"streams":false,"supports_auto":true,"languages":["zh"]}]}""",
            ),
        )
        val staleChoice = VoiceUiState(
            settings = VoiceSettings(selection = VoiceModelChoice(model = "qwen3_asr_0_6b", language = "zh")),
            models = snapNotInstalled,
        )
        assertFalse(snapNotInstalled.models[0].isUsable)
        assertNull(staleChoice.activeUsableModel)

        val snapInstalled = VoiceModelsSnapshot.fromJson(
            JSONObject(
                """{"models_dir":"/data/voice/models","modelscope_base_url":"https://www.modelscope.cn","vad_installed":true,"models":[{"id":"qwen3_asr_0_6b","name":"Qwen3-ASR 0.6B","summary":"test","architecture":"qwen3_asr","file_name":"Qwen3-ASR-0.6B-Q8_0.gguf","download_url":"https://www.modelscope.cn/models/Brynnhhj/Qwen3-ASR-0.6B-gguf/resolve/master/Qwen3-ASR-0.6B-Q8_0.gguf","sha256":"abc","expected_bytes":850423456,"installed":true,"local_path":"/p","is_custom":false,"is_system":false,"is_remote":false,"streams":false,"supports_auto":true,"languages":["zh"]}]}""",
            ),
        )
        val activeChoice = staleChoice.copy(models = snapInstalled)
        assertTrue(snapInstalled.models[0].isUsable)
        assertEquals("qwen3_asr_0_6b", activeChoice.activeUsableModel?.id)
    }

    @Test
    fun spacebarVoiceUsesConfiguredLongPressDelayAndNeverTriggersImmediately() {
        val spaceSpec = KeySpec(
            label = "嗨输入法",
            action = KeyAction.Space,
            weight = 4.2f,
            style = KeyStyle.SPACE,
            longPressAction = KeyAction.StartVoice,
        )
        val backspaceSpec = KeySpec(
            label = "⌫",
            action = KeyAction.Backspace,
            weight = 1.5f,
            style = KeyStyle.FUNCTION,
            repeatable = true,
        )
        val langSpec = KeySpec(
            label = "中/En",
            action = KeyAction.ToggleLanguage,
            weight = 1.4f,
            style = KeyStyle.FUNCTION,
            longPressAction = KeyAction.SwitchIme,
        )
        val plainLetterSpec = KeySpec(label = "a", action = KeyAction.Ascii('a'))

        // Default Spacebar long-press delay is 450 ms (strictly delayed, never immediate 0 ms).
        assertEquals(450L, HimeKeyboardView.resolveLongPressDelayMs(spaceSpec, 450L))
        // Custom user-configured duration is honored and clamped within [200, 1000] ms.
        assertEquals(650L, HimeKeyboardView.resolveLongPressDelayMs(spaceSpec, 650L))
        assertEquals(200L, HimeKeyboardView.resolveLongPressDelayMs(spaceSpec, 0L))
        assertEquals(1000L, HimeKeyboardView.resolveLongPressDelayMs(spaceSpec, 2500L))
        // Non-voice keys keep their independent delays.
        assertEquals(380L, HimeKeyboardView.resolveLongPressDelayMs(backspaceSpec, 800L))
        assertEquals(340L, HimeKeyboardView.resolveLongPressDelayMs(langSpec, 800L))
        assertNull(HimeKeyboardView.resolveLongPressDelayMs(plainLetterSpec, 800L))

        // ShellPreferences clamping snaps to 50 ms steps within [200, 1000] ms.
        assertEquals(450, ShellPreferences().spaceVoiceLongPressMs)
        assertEquals(200, ShellPreferences.clampSpaceVoiceLongPressMs(50))
        assertEquals(650, ShellPreferences.clampSpaceVoiceLongPressMs(640))
        assertEquals(1000, ShellPreferences.clampSpaceVoiceLongPressMs(1500))
    }
}
