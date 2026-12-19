package com.hime.ime.voice

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer

/**
 * Android system `SpeechRecognizer` bridge for the zero-download `"android_speech"`
 * fallback model. Must be invoked on the main thread (handled internally).
 */
class VoiceAndroidSpeech(private val context: Context) {
    private val mainHandler = Handler(Looper.getMainLooper())
    private var recognizer: SpeechRecognizer? = null
    private var latestPartial: String = ""
    private var finished: Boolean = false
    private var startedMs: Long = 0L

    fun isAvailable(): Boolean = runCatching {
        SpeechRecognizer.isRecognitionAvailable(context)
    }.getOrDefault(false)

    fun start(
        languageCode: String,
        onPartial: (String) -> Unit,
        onMeterDbfs: (Float) -> Unit,
        onResult: (Result<String>, Long) -> Unit,
    ) {
        mainHandler.post {
            destroyInternal()
            if (!isAvailable()) {
                onResult(
                    Result.failure(IllegalStateException("当前系统未安装语音识别服务，请下载魔搭本地模型或配置 OpenAI API")),
                    0L,
                )
                return@post
            }

            latestPartial = ""
            finished = false
            startedMs = System.currentTimeMillis()

            val sr = SpeechRecognizer.createSpeechRecognizer(context)
            recognizer = sr
            sr.setRecognitionListener(object : RecognitionListener {
                override fun onReadyForSpeech(params: Bundle?) {}
                override fun onBeginningOfSpeech() {}
                override fun onRmsChanged(rmsdB: Float) {
                    // Android reports approx -2..10 dB relative scale; map onto -52..-6 dBFS.
                    val mapped = (-44f + rmsdB * 3.8f).coerceIn(-65f, -4f)
                    onMeterDbfs(mapped)
                }

                override fun onBufferReceived(buffer: ByteArray?) {}
                override fun onEndOfSpeech() {}

                override fun onError(error: Int) {
                    if (finished) return
                    finished = true
                    val elapsed = (System.currentTimeMillis() - startedMs).coerceAtLeast(0L)
                    val fallback = latestPartial.trim()
                    destroyInternal()
                    if (fallback.isNotEmpty() && (error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT ||
                            error == SpeechRecognizer.ERROR_NO_MATCH)
                    ) {
                        onResult(Result.success(fallback), elapsed)
                    } else if (error == SpeechRecognizer.ERROR_NO_MATCH || error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT) {
                        onResult(Result.success(""), elapsed)
                    } else {
                        onResult(Result.failure(IllegalStateException(errorMessage(error))), elapsed)
                    }
                }

                override fun onResults(results: Bundle?) {
                    if (finished) return
                    finished = true
                    val elapsed = (System.currentTimeMillis() - startedMs).coerceAtLeast(0L)
                    val text = results
                        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                        ?.firstOrNull()
                        ?.trim()
                        .orEmpty()
                        .ifEmpty { latestPartial.trim() }
                    destroyInternal()
                    onResult(Result.success(text), elapsed)
                }

                override fun onPartialResults(partialResults: Bundle?) {
                    val text = partialResults
                        ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                        ?.firstOrNull()
                        ?.trim()
                        .orEmpty()
                    if (text.isNotEmpty()) {
                        latestPartial = text
                        onPartial(text)
                    }
                }

                override fun onEvent(eventType: Int, params: Bundle?) {}
            })

            val locale = mapLanguageToLocale(languageCode)
            val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
                if (locale != null) {
                    putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale)
                    putExtra(RecognizerIntent.EXTRA_LANGUAGE_PREFERENCE, locale)
                }
            }
            runCatching { sr.startListening(intent) }.onFailure { t ->
                finished = true
                destroyInternal()
                onResult(Result.failure(IllegalStateException("启动系统语音识别失败：${t.message}")), 0L)
            }
        }
    }

    fun finishListening() {
        mainHandler.post {
            runCatching { recognizer?.stopListening() }
        }
    }

    fun cancel() {
        mainHandler.post {
            finished = true
            destroyInternal()
        }
    }

    private fun destroyInternal() {
        runCatching { recognizer?.cancel() }
        runCatching { recognizer?.destroy() }
        recognizer = null
    }

    private fun mapLanguageToLocale(code: String): String? = when (code) {
        "auto", "" -> null
        "zh" -> "zh-CN"
        "yue" -> "yue-Hant-HK"
        "en" -> "en-US"
        "ja" -> "ja-JP"
        "ko" -> "ko-KR"
        "fr" -> "fr-FR"
        "de" -> "de-DE"
        "es" -> "es-ES"
        else -> code
    }

    private fun errorMessage(code: Int): String = when (code) {
        SpeechRecognizer.ERROR_AUDIO -> "麦克风采音异常"
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "未授予麦克风权限"
        SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "系统语音识别需要联网或下载系统离线语音包"
        SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "系统语音识别正忙，请稍后重试"
        else -> "系统语音识别失败（错误码 $code）"
    }
}
