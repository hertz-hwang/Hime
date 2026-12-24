package com.hime.ime.switchless

import com.hime.ime.voice.VoiceOpenAIASR
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * Zero-dependency `HttpURLConnection` executor for Rust-planned Switchless BYOK
 * requests (OpenAI-compatible `/v1/chat/completions` & UnimeType `short-v3`).
 */
object SwitchlessByokClient {
    data class ModelsProbeResult(
        val models: List<String>,
        val latencyMs: Long,
        val statusCode: Int,
        val modelsEndpointMissing: Boolean,
    )

    fun execute(plan: SwitchlessHttpRequest): Result<String> {
        val conn = runCatching { URL(plan.url).openConnection() as HttpURLConnection }
            .getOrElse { return Result.failure(IOException("API 地址无效：${plan.url}", it)) }
        return try {
            val timeoutMs = plan.timeoutSeconds.coerceIn(3, 60) * 1000
            conn.requestMethod = plan.method
            conn.connectTimeout = minOf(timeoutMs, 10_000)
            conn.readTimeout = timeoutMs
            conn.useCaches = false
            conn.doOutput = true
            for ((name, value) in plan.headers) {
                if (name.isNotBlank()) {
                    conn.setRequestProperty(name, value)
                }
            }
            val bytes = plan.body.toByteArray(Charsets.UTF_8)
            conn.outputStream.use { it.write(bytes) }

            val status = conn.responseCode
            val stream = if (status in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (status !in 200..299) {
                val msg = VoiceOpenAIASR.extractErrorMessage(body) ?: "HTTP $status"
                return Result.failure(IOException("API 错误 (HTTP $status)：$msg"))
            }
            if (body.isBlank()) {
                return Result.failure(IOException("API 返回了空响应"))
            }
            Result.success(body)
        } catch (t: Throwable) {
            Result.failure(IOException("无法连接 API：${t.message ?: t.javaClass.simpleName}", t))
        } finally {
            conn.disconnect()
        }
    }

    fun probeModels(modelsUrl: String, apiKey: String): Result<ModelsProbeResult> {
        if (modelsUrl.isBlank()) {
            return Result.failure(IOException("请先填写 API 地址"))
        }
        val conn = runCatching { URL(modelsUrl).openConnection() as HttpURLConnection }
            .getOrElse { return Result.failure(IOException("API 地址无效：$modelsUrl", it)) }
        val started = System.nanoTime()
        return try {
            conn.requestMethod = "GET"
            conn.connectTimeout = 8_000
            conn.readTimeout = 10_000
            conn.useCaches = false
            conn.setRequestProperty("Accept", "application/json")
            val key = apiKey.trim()
            if (key.isNotEmpty()) {
                conn.setRequestProperty("Authorization", "Bearer $key")
            }
            val status = conn.responseCode
            val elapsedMs = ((System.nanoTime() - started) / 1_000_000L).coerceAtLeast(1L)
            if (status == 404 || status == 405) {
                return Result.success(
                    ModelsProbeResult(
                        models = emptyList(),
                        latencyMs = elapsedMs,
                        statusCode = status,
                        modelsEndpointMissing = true,
                    )
                )
            }
            val stream = if (status in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (status !in 200..299) {
                val msg = VoiceOpenAIASR.extractErrorMessage(body) ?: "HTTP $status"
                return Result.failure(IOException("API 错误 (HTTP $status)：$msg"))
            }
            Result.success(
                ModelsProbeResult(
                    models = VoiceOpenAIASR.parseModelsList(body),
                    latencyMs = elapsedMs,
                    statusCode = status,
                    modelsEndpointMissing = false,
                )
            )
        } catch (t: Throwable) {
            Result.failure(IOException("无法连接 API：${t.message ?: t.javaClass.simpleName}", t))
        } finally {
            conn.disconnect()
        }
    }
}
