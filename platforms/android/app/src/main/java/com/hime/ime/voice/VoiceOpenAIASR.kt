package com.hime.ime.voice

import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.UUID
import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Zero-dependency OpenAI-compatible ASR HTTP client (`/v1/audio/transcriptions`
 * and `/v1/models`) plus optional `/v1/chat/completions` post-rewrite helper.
 *
 * Works with local LAN / loopback servers (such as `mlx-serve`, `mlx-audio`,
 * `vLLM`, `whisper.cpp`) as well as cloud OpenAI-compatible speech APIs.
 */
object VoiceOpenAIASR {
    data class EncodedAudio(
        val wavBytes: ByteArray,
        val audioMs: Long,
        val isSilence: Boolean,
    )

    data class TranscriptResult(
        val text: String,
        val detectedLanguage: String?,
        val inferenceMs: Long,
    )

    data class ModelsProbeResult(
        val models: List<String>,
        val latencyMs: Long,
        val statusCode: Int,
        val modelsEndpointMissing: Boolean,
    )

    @Volatile
    private var activeConnection: HttpURLConnection? = null

    fun cancelActive() {
        runCatching { activeConnection?.disconnect() }
        activeConnection = null
    }

    // ---- URL normalization (mirrors crates/hime-voice/src/settings.rs) ----

    fun normalizedBaseUrl(raw: String): String {
        var s = raw.trim()
        while (s.endsWith("/")) s = s.dropLast(1)
        if (s.isEmpty()) return ""
        return if ("://" in s) s else "http://$s"
    }

    fun resolveTranscriptionsUrl(raw: String): String {
        val base = normalizedBaseUrl(raw)
        if (base.isEmpty()) return ""
        if (base.endsWith("/audio/transcriptions")) return base
        if (base.endsWith("/audio")) return "$base/transcriptions"
        return if (isBareOrigin(base)) "$base/v1/audio/transcriptions" else "$base/audio/transcriptions"
    }

    fun resolveModelsUrl(raw: String): String {
        val base = normalizedBaseUrl(raw)
        if (base.isEmpty()) return ""
        if (base.endsWith("/audio/transcriptions")) {
            return base.removeSuffix("/audio/transcriptions") + "/models"
        }
        if (base.endsWith("/audio")) {
            return base.removeSuffix("/audio") + "/models"
        }
        if (base.endsWith("/models")) return base
        return if (isBareOrigin(base)) "$base/v1/models" else "$base/models"
    }

    private fun isBareOrigin(url: String): Boolean {
        val idx = url.indexOf("://")
        if (idx < 0) return true
        return !url.substring(idx + 3).contains('/')
    }

    // ---- 16 kHz mono 16-bit PCM WAV encoder + silence gate ----

    fun encodeWav16kMono(samples: FloatArray, sampleRate: Int): EncodedAudio {
        if (samples.isEmpty() || sampleRate <= 0) {
            return EncodedAudio(ByteArray(0), 0L, true)
        }
        val targetRate = 16_000
        val resampled = if (sampleRate == targetRate) {
            samples
        } else {
            val ratio = sampleRate.toDouble() / targetRate.toDouble()
            val outLen = maxOf(1, (samples.size / ratio).roundToInt())
            val out = FloatArray(outLen)
            val lastIdx = samples.size - 1
            for (i in 0 until outLen) {
                val srcPos = i * ratio
                val idx = srcPos.toInt()
                out[i] = if (idx >= lastIdx) {
                    samples[lastIdx]
                } else {
                    val frac = (srcPos - idx).toFloat()
                    samples[idx] * (1f - frac) + samples[idx + 1] * frac
                }
            }
            out
        }

        val audioMs = (resampled.size * 1000L) / targetRate
        var mean = 0.0
        for (s in resampled) mean += s
        mean /= resampled.size.toDouble()

        var sumSq = 0.0
        var peak = 0.0
        for (s in resampled) {
            val c = s - mean
            val a = abs(c)
            if (a > peak) peak = a
            sumSq += c * c
        }
        val rms = sqrt(sumSq / resampled.size.toDouble())
        val peakDbfs = if (peak > 1e-9) 20.0 * log10(peak) else -120.0
        val rmsDbfs = if (rms > 1e-9) 20.0 * log10(rms) else -120.0
        val isSilence = audioMs < 120L || (peakDbfs < -50.0 && rmsDbfs < -56.0)

        val dataBytes = resampled.size * 2
        val bb = ByteBuffer.allocate(44 + dataBytes).order(ByteOrder.LITTLE_ENDIAN)
        bb.put("RIFF".toByteArray(Charsets.US_ASCII))
        bb.putInt(36 + dataBytes)
        bb.put("WAVE".toByteArray(Charsets.US_ASCII))
        bb.put("fmt ".toByteArray(Charsets.US_ASCII))
        bb.putInt(16)
        bb.putShort(1) // PCM
        bb.putShort(1) // mono
        bb.putInt(targetRate)
        bb.putInt(targetRate * 2)
        bb.putShort(2)
        bb.putShort(16)
        bb.put("data".toByteArray(Charsets.US_ASCII))
        bb.putInt(dataBytes)
        for (s in resampled) {
            val clamped = s.coerceIn(-1f, 1f)
            bb.putShort((clamped * 32767f).toInt().toShort())
        }
        return EncodedAudio(bb.array(), audioMs, isSilence)
    }

    // ---- POST /v1/audio/transcriptions ----

    fun transcribe(wavBytes: ByteArray, plan: VoiceOpenAIRequestPlan): Result<TranscriptResult> {
        val urlStr = plan.transcriptionsUrl.trim()
        if (urlStr.isEmpty()) {
            return Result.failure(IOException("接口地址无效"))
        }
        val boundary = "HimeVoiceBoundary-${UUID.randomUUID()}"
        val body = ByteArrayOutputStream(wavBytes.size + 1024)
        val out = DataOutputStream(body)

        fun writeField(name: String, value: String) {
            out.writeBytes("--$boundary\r\n")
            out.writeBytes("Content-Disposition: form-data; name=\"$name\"\r\n\r\n")
            out.write(value.toByteArray(Charsets.UTF_8))
            out.writeBytes("\r\n")
        }

        writeField("model", plan.model)
        writeField("response_format", "json")
        if (!plan.languageHint.isNullOrBlank()) {
            writeField("language", plan.languageHint)
        }
        if (!plan.prompt.isNullOrBlank()) {
            writeField("prompt", plan.prompt)
        }
        out.writeBytes("--$boundary\r\n")
        out.writeBytes("Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n")
        out.writeBytes("Content-Type: audio/wav\r\n\r\n")
        out.write(wavBytes)
        out.writeBytes("\r\n--$boundary--\r\n")
        out.flush()
        val payload = body.toByteArray()

        val started = System.nanoTime()
        val conn = runCatching { URL(urlStr).openConnection() as HttpURLConnection }.getOrElse {
            return Result.failure(IOException("接口地址无效：$urlStr"))
        }
        activeConnection = conn
        return try {
            val timeoutMs = (plan.timeoutSeconds.coerceIn(5L, 300L) * 1000L).toInt()
            conn.requestMethod = "POST"
            conn.connectTimeout = minOf(timeoutMs, 15_000)
            conn.readTimeout = timeoutMs
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "multipart/form-data; boundary=$boundary")
            conn.setRequestProperty("Accept", "application/json")
            conn.setRequestProperty("User-Agent", "Hime-Android-Voice/0.2.0")
            val key = plan.apiKey.trim()
            if (key.isNotEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer $key")
            }
            conn.setFixedLengthStreamingMode(payload.size)
            conn.outputStream.use { it.write(payload) }

            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val respText = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            val elapsedMs = ((System.nanoTime() - started) / 1_000_000L).coerceAtLeast(0L)

            if (code !in 200..299) {
                val msg = extractErrorMessage(respText) ?: "HTTP $code"
                return Result.failure(IOException("API 错误 (HTTP $code)：$msg"))
            }
            val parsed = parseTranscriptionResponse(respText)
                ?: return Result.failure(IOException("API 返回了空的转写结果"))
            Result.success(TranscriptResult(parsed.first, parsed.second, elapsedMs))
        } catch (t: Throwable) {
            Result.failure(IOException("无法连接语音 API：${t.message ?: t.javaClass.simpleName}", t))
        } finally {
            if (activeConnection === conn) activeConnection = null
            conn.disconnect()
        }
    }

    // ---- GET /v1/models ----

    fun fetchModels(baseUrl: String, apiKey: String, timeoutMs: Int = 10_000): Result<ModelsProbeResult> {
        val urlStr = resolveModelsUrl(baseUrl)
        if (urlStr.isEmpty()) return Result.failure(IOException("接口地址无效"))
        val started = System.nanoTime()
        val conn = runCatching { URL(urlStr).openConnection() as HttpURLConnection }.getOrElse {
            return Result.failure(IOException("接口地址无效：$baseUrl"))
        }
        return try {
            conn.requestMethod = "GET"
            conn.connectTimeout = timeoutMs
            conn.readTimeout = timeoutMs
            conn.setRequestProperty("Accept", "application/json")
            conn.setRequestProperty("User-Agent", "Hime-Android-Voice/0.2.0")
            val key = apiKey.trim()
            if (key.isNotEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer $key")
            }
            val code = conn.responseCode
            val elapsedMs = ((System.nanoTime() - started) / 1_000_000L).coerceAtLeast(0L)
            if (code == 404 || code == 405) {
                return Result.success(ModelsProbeResult(emptyList(), elapsedMs, code, true))
            }
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val respText = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                val msg = extractErrorMessage(respText) ?: "HTTP $code"
                return Result.failure(IOException("API 错误 (HTTP $code)：$msg"))
            }
            Result.success(ModelsProbeResult(parseModelsList(respText), elapsedMs, code, false))
        } catch (t: Throwable) {
            Result.failure(IOException("无法连接语音 API：${t.message ?: t.javaClass.simpleName}", t))
        } finally {
            conn.disconnect()
        }
    }

    // ---- Optional OpenAI-compatible LLM post-rewrite ----

    fun runRewrite(text: String, config: VoiceRewriteSettings): String? {
        val urlStr = config.endpoint.trim()
        if (!config.enabled || urlStr.isEmpty() || config.model.isBlank()) return null
        val conn = runCatching { URL(urlStr).openConnection() as HttpURLConnection }.getOrNull() ?: return null
        return try {
            val timeoutMs = (config.deadlineSeconds.coerceIn(5L, 120L) * 1000L).toInt()
            conn.requestMethod = "POST"
            conn.connectTimeout = minOf(timeoutMs, 10_000)
            conn.readTimeout = timeoutMs
            conn.doOutput = true
            conn.setRequestProperty("Content-Type", "application/json")
            val key = config.apiKey.trim()
            if (key.isNotEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer $key")
            }
            val body = JSONObject()
                .put("model", config.model)
                .put("temperature", 0.1)
                .put(
                    "messages",
                    JSONArray()
                        .put(JSONObject().put("role", "system").put("content", config.prompt))
                        .put(JSONObject().put("role", "user").put("content", text)),
                )
                .toString()
                .toByteArray(Charsets.UTF_8)
            conn.outputStream.use { it.write(body) }
            if (conn.responseCode !in 200..299) return null
            val raw = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            val obj = JSONObject(raw)
            obj.optJSONArray("choices")
                ?.optJSONObject(0)
                ?.optJSONObject("message")
                ?.optString("content", "")
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
        } catch (_: Throwable) {
            null
        } finally {
            conn.disconnect()
        }
    }

    // ---- Parsers ----

    fun parseTranscriptionResponse(raw: String): Pair<String, String?>? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val json = runCatching { JSONObject(trimmed) }.getOrNull()
        if (json != null) {
            val text = when {
                json.has("text") -> json.optString("text", "")
                json.has("transcription") -> json.optString("transcription", "")
                json.has("result") -> json.optString("result", "")
                else -> ""
            }
            if (text.isNotEmpty()) {
                val lang = json.optString("language", "").trim().takeIf { it.isNotEmpty() && !json.isNull("language") }
                return text to lang
            }
        }
        return trimmed to null
    }

    fun parseModelsList(raw: String): List<String> {
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return emptyList()
        val ids = linkedSetOf<String>()
        obj.optJSONArray("data")?.let { arr ->
            for (i in 0 until arr.length()) {
                arr.optJSONObject(i)?.optString("id", "")?.takeIf { it.isNotEmpty() }?.let(ids::add)
            }
        }
        if (ids.isEmpty()) {
            obj.optJSONArray("models")?.let { arr ->
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i)
                    val id = o?.optString("id", "")?.ifEmpty { o.optString("name", "") }
                        ?: arr.optString(i, "")
                    if (id.isNotEmpty()) ids.add(id)
                }
            }
        }
        return ids.sorted()
    }

    fun extractErrorMessage(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val obj = runCatching { JSONObject(trimmed) }.getOrNull()
        if (obj != null) {
            obj.optJSONObject("error")?.optString("message", "")?.takeIf { it.isNotEmpty() }?.let { return it }
            obj.optString("error", "").takeIf { it.isNotEmpty() && !it.startsWith("{") }?.let { return it }
            obj.optString("detail", "").takeIf { it.isNotEmpty() && !it.startsWith("[") }?.let { return it }
            obj.optJSONArray("detail")?.optJSONObject(0)?.optString("msg", "")?.takeIf { it.isNotEmpty() }?.let { return it }
            obj.optString("message", "").takeIf { it.isNotEmpty() }?.let { return it }
        }
        return trimmed.take(240)
    }
}
