package com.hime.ime.engine

import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/**
 * Streaming HTTPS downloader for ModelScope LFS model files.
 *
 * Keeps zero external networking dependencies: uses standard `HttpURLConnection`
 * with explicit multi-hop redirect handling (required across Android API levels
 * when ModelScope redirects `www.modelscope.cn` -> `cdn-lfs-cn-1.modelscope.cn`),
 * streaming SHA-256 verification against server digest headers, and cooperative
 * coroutine cancellation.
 */
object ModelDownloader {
    private const val MAX_REDIRECTS = 5
    private const val CONNECT_TIMEOUT_MS = 30_000
    private const val READ_TIMEOUT_MS = 60_000
    private const val BUFFER_BYTES = 64 * 1024
    private const val PROGRESS_INTERVAL_MS = 180L

    data class DownloadOutcome(
        val bytesWritten: Long,
        val sha256Hex: String,
    )

    suspend fun downloadToFile(
        urlString: String,
        destFile: File,
        expectedFallbackBytes: Long,
        expectedCatalogSha256: String? = null,
        onProgress: (written: Long, expected: Long, bytesPerSec: Long) -> Unit,
        onVerifying: () -> Unit,
    ): DownloadOutcome {
        val connection = openFollowingRedirects(urlString)
        try {
            val code = connection.responseCode
            if (code !in 200..299) {
                throw IOException("HTTP $code")
            }

            val contentLength = connection.contentLengthLong
            val expectedBytes = if (contentLength > 0L) contentLength else expectedFallbackBytes
            val catalogSha = expectedCatalogSha256?.trim()?.lowercase()?.takeIf { isHexSha256(it) }
            val expectedSha256 = extractServerSha256(connection) ?: catalogSha

            val digest = MessageDigest.getInstance("SHA-256")
            destFile.parentFile?.mkdirs()
            if (destFile.exists()) destFile.delete()

            var written = 0L
            var lastSampleTime = System.nanoTime()
            var lastSampleBytes = 0L
            val buf = ByteArray(BUFFER_BYTES)

            try {
                connection.inputStream.use { input ->
                    FileOutputStream(destFile).use { output ->
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val n = input.read(buf)
                            if (n < 0) break
                            if (n == 0) continue
                            output.write(buf, 0, n)
                            digest.update(buf, 0, n)
                            written += n

                            val now = System.nanoTime()
                            val elapsedMs = (now - lastSampleTime) / 1_000_000L
                            if (elapsedMs >= PROGRESS_INTERVAL_MS) {
                                val delta = (written - lastSampleBytes).coerceAtLeast(0L)
                                val speed = if (elapsedMs > 0L) delta * 1000L / elapsedMs else 0L
                                lastSampleTime = now
                                lastSampleBytes = written
                                onProgress(written, maxOf(expectedBytes, written), speed)
                            }
                        }
                        output.fd.sync()
                    }
                }
            } catch (t: Throwable) {
                destFile.delete()
                throw t
            }

            onProgress(written, maxOf(expectedBytes, written), 0L)
            onVerifying()

            if (contentLength > 0L && written != contentLength) {
                destFile.delete()
                throw IOException("文件下载不完整（收到 $written 字节，期望 $contentLength 字节）")
            }

            val actualSha256 = digest.digest().joinToString("") { "%02x".format(it) }
            if (expectedSha256 != null && actualSha256 != expectedSha256) {
                destFile.delete()
                throw IOException("SHA-256 校验失败，请重试")
            }

            return DownloadOutcome(bytesWritten = written, sha256Hex = actualSha256)
        } finally {
            connection.disconnect()
        }
    }

    private suspend fun openFollowingRedirects(startUrl: String): HttpURLConnection {
        var current = URL(startUrl)
        repeat(MAX_REDIRECTS + 1) {
            currentCoroutineContext().ensureActive()
            val conn = (current.openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = CONNECT_TIMEOUT_MS
                readTimeout = READ_TIMEOUT_MS
                requestMethod = "GET"
                setRequestProperty("User-Agent", "Hime-Android/0.2.0")
                setRequestProperty("Accept", "*/*")
            }
            val code = conn.responseCode
            if (code in setOf(301, 302, 303, 307, 308)) {
                val location = conn.getHeaderField("Location")
                conn.disconnect()
                if (location.isNullOrBlank()) {
                    throw IOException("重定向缺少 Location 头 (HTTP $code)")
                }
                current = URL(current, location)
                return@repeat
            }
            return conn
        }
        throw IOException("重定向次数过多")
    }

    internal fun extractServerSha256(headers: Map<String, List<String>>): String? {
        var hashFunc: String? = null
        var hashVal: String? = null
        var linkedEtag: String? = null
        for ((key, values) in headers) {
            val k = key?.lowercase() ?: continue
            val v = values.firstOrNull()?.trim() ?: continue
            when (k) {
                "x-oss-hash-func" -> hashFunc = v.lowercase()
                "x-oss-hash-value" -> hashVal = v.lowercase()
                "x-linked-etag" -> linkedEtag = v.trim('"').lowercase()
            }
        }
        if (hashFunc == "sha-256" && hashVal != null && isHexSha256(hashVal)) {
            return hashVal
        }
        if (linkedEtag != null && isHexSha256(linkedEtag)) {
            return linkedEtag
        }
        return null
    }

    private fun extractServerSha256(conn: HttpURLConnection): String? {
        val normalized = linkedMapOf<String, List<String>>()
        for ((k, v) in conn.headerFields) {
            if (k != null && v != null) normalized[k] = v
        }
        return extractServerSha256(normalized)
    }

    internal fun isHexSha256(value: String): Boolean =
        value.length == 64 && value.all { it in '0'..'9' || it in 'a'..'f' }
}
