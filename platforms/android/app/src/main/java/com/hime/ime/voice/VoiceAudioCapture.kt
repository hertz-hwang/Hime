package com.hime.ime.voice

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.os.Build
import android.os.Process
import com.hime.ime.engine.NativeEngine
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.sqrt

/**
 * Low-latency 16 kHz mono PCM microphone capture via `AudioRecord`, audio focus
 * management (duck / pause media during recording), and procedural sound-theme
 * playback driven by Rust-synthesized WAV files (`sound_wav_file`).
 */
class VoiceAudioCapture(private val context: Context) {
    companion object {
        const val SAMPLE_RATE = 16_000
        private const val MAX_SAMPLES = SAMPLE_RATE * 300 // 5 minutes safety cap
        private const val CHUNK_SAMPLES = 400 // 25 ms chunks (~40 Hz meter updates)
    }

    private val recording = AtomicBoolean(false)
    private var captureThread: Thread? = null
    private val sampleLock = Any()
    private var sampleBuffer = FloatArray(SAMPLE_RATE * 10)
    private var sampleCount = 0

    private val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
    private var focusRequest: AudioFocusRequest? = null

    @SuppressLint("MissingPermission")
    fun start(
        audioBehavior: String,
        onMeterDbfs: (Float) -> Unit,
        onChunk: (FloatArray) -> Unit,
    ): Result<Unit> {
        if (recording.get()) return Result.success(Unit)

        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            return Result.failure(IllegalStateException("设备不支持 16 kHz 单声道录音"))
        }

        val bufBytes = maxOf(minBuf * 2, CHUNK_SAMPLES * 2 * 4)
        val record = createAudioRecord(bufBytes)
            ?: return Result.failure(IllegalStateException("无法初始化麦克风录音，请检查麦克风权限或是否被其他应用占用"))

        engageAudioFocus(audioBehavior)
        synchronized(sampleLock) {
            if (sampleBuffer.size < SAMPLE_RATE * 10) {
                sampleBuffer = FloatArray(SAMPLE_RATE * 10)
            }
            sampleCount = 0
        }

        recording.set(true)
        try {
            record.startRecording()
        } catch (t: Throwable) {
            recording.set(false)
            runCatching { record.release() }
            releaseAudioFocus()
            return Result.failure(IllegalStateException("启动录音失败：${t.message ?: t.javaClass.simpleName}"))
        }

        val thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            val shortBuf = ShortArray(CHUNK_SAMPLES)
            try {
                while (recording.get()) {
                    val n = record.read(shortBuf, 0, shortBuf.size)
                    if (n <= 0) continue

                    val floats = FloatArray(n)
                    var mean = 0.0
                    for (i in 0 until n) {
                        val f = shortBuf[i] / 32768.0f
                        floats[i] = f
                        mean += f
                    }
                    mean /= n.toDouble()

                    var sumSq = 0.0
                    var peak = 0.0
                    for (i in 0 until n) {
                        val c = floats[i] - mean
                        val a = abs(c)
                        if (a > peak) peak = a
                        sumSq += c * c
                    }
                    val rms = sqrt(sumSq / n.toDouble())
                    val rmsDbfs = if (rms > 1e-6) (20.0 * log10(rms)).toFloat() else -120f
                    val peakDbfs = if (peak > 1e-6) (20.0 * log10(peak)).toFloat() else -120f
                    val meter = (rmsDbfs * 0.72f + peakDbfs * 0.28f).coerceIn(-120f, 0f)

                    appendSamples(floats)
                    onMeterDbfs(meter)
                    onChunk(floats)
                }
            } finally {
                runCatching { record.stop() }
                runCatching { record.release() }
                releaseAudioFocus()
            }
        }, "HimeVoiceCapture")
        captureThread = thread
        thread.start()
        return Result.success(Unit)
    }

    /** Stop recording after a short tail so final syllables aren't clipped, returning PCM samples. */
    fun stopAndDrain(releaseTailMs: Long = 160L): FloatArray {
        if (!recording.get()) {
            return drainSamples()
        }
        if (releaseTailMs > 0L) {
            runCatching { Thread.sleep(releaseTailMs) }
        }
        recording.set(false)
        runCatching { captureThread?.join(600L) }
        captureThread = null
        releaseAudioFocus()
        return drainSamples()
    }

    fun cancel() {
        recording.set(false)
        runCatching { captureThread?.join(400L) }
        captureThread = null
        synchronized(sampleLock) { sampleCount = 0 }
        releaseAudioFocus()
    }

    @SuppressLint("MissingPermission")
    private fun createAudioRecord(bufBytes: Int): AudioRecord? {
        val sources = intArrayOf(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            MediaRecorder.AudioSource.MIC,
        )
        for (src in sources) {
            val rec = runCatching {
                AudioRecord(
                    src,
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    bufBytes,
                )
            }.getOrNull()
            if (rec != null && rec.state == AudioRecord.STATE_INITIALIZED) {
                return rec
            }
            runCatching { rec?.release() }
        }
        return null
    }

    private fun appendSamples(chunk: FloatArray) {
        synchronized(sampleLock) {
            val needed = sampleCount + chunk.size
            if (needed > MAX_SAMPLES) {
                val room = (MAX_SAMPLES - sampleCount).coerceAtLeast(0)
                if (room > 0) {
                    ensureCapacityLocked(sampleCount + room)
                    System.arraycopy(chunk, 0, sampleBuffer, sampleCount, room)
                    sampleCount += room
                }
                return
            }
            ensureCapacityLocked(needed)
            System.arraycopy(chunk, 0, sampleBuffer, sampleCount, chunk.size)
            sampleCount = needed
        }
    }

    private fun ensureCapacityLocked(needed: Int) {
        if (needed <= sampleBuffer.size) return
        var next = sampleBuffer.size.coerceAtLeast(SAMPLE_RATE * 10)
        while (next < needed) next *= 2
        sampleBuffer = sampleBuffer.copyOf(next.coerceAtMost(MAX_SAMPLES))
    }

    private fun drainSamples(): FloatArray = synchronized(sampleLock) {
        val out = sampleBuffer.copyOf(sampleCount)
        sampleCount = 0
        out
    }

    private fun engageAudioFocus(behavior: String) {
        val am = audioManager ?: return
        if (behavior == "do_nothing") return
        val focusGain = when (behavior) {
            "pause_media", "mute" -> AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE
            else -> AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val req = AudioFocusRequest.Builder(focusGain)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                        .build()
                )
                .build()
            focusRequest = req
            runCatching { am.requestAudioFocus(req) }
        } else {
            @Suppress("DEPRECATION")
            runCatching { am.requestAudioFocus(null, AudioManager.STREAM_MUSIC, focusGain) }
        }
    }

    private fun releaseAudioFocus() {
        val am = audioManager ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            focusRequest?.let { runCatching { am.abandonAudioFocusRequest(it) } }
            focusRequest = null
        } else {
            @Suppress("DEPRECATION")
            runCatching { am.abandonAudioFocus(null) }
        }
    }
}

/** Plays Rust-synthesized procedural feedback sound themes (`start`/`stop`/`cancel`/`done`/`error`). */
class VoiceSoundPlayer {
    @Volatile
    private var activePlayer: MediaPlayer? = null

    fun play(theme: String, cue: String, volume: Float, enabled: Boolean) {
        if (!enabled || volume <= 0.01f) return
        if (!NativeEngine.ensureLoaded()) return
        val req = JSONObject()
            .put("op", "sound_wav_file")
            .put("theme", theme)
            .put("cue", cue)
            .toString()
        val raw = NativeEngine.voiceDispatch(req) ?: return
        val path = runCatching {
            val obj = JSONObject(raw)
            if (obj.optBoolean("ok", false)) obj.optString("path", "") else ""
        }.getOrDefault("")
        if (path.isEmpty() || !File(path).isFile) return

        runCatching {
            activePlayer?.release()
            val v = volume.coerceIn(0f, 1f)
            val player = MediaPlayer().apply {
                setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build()
                )
                setDataSource(path)
                setVolume(v, v)
                setOnCompletionListener { mp ->
                    runCatching { mp.release() }
                    if (activePlayer === mp) activePlayer = null
                }
                setOnErrorListener { mp, _, _ ->
                    runCatching { mp.release() }
                    if (activePlayer === mp) activePlayer = null
                    true
                }
                prepare()
                start()
            }
            activePlayer = player
        }
    }
}
