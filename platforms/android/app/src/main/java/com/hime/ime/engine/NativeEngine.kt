package com.hime.ime.engine

/**
 * Direct JNI bridge to `crates/hime-ffi` (`libhime_ffi.so`).
 *
 * Every method is a stateless pass-through to the corresponding C ABI function
 * in `crates/hime-ffi/hime.h`. All typing state and lexicon logic live in Rust.
 */
object NativeEngine {
    // Virtual key codes (docs/SPEC.md §2.1)
    const val KEY_FLUSH_PENDING_PUNCT = 0
    const val KEY_BACKSPACE = 8
    const val KEY_TAB = 9
    const val KEY_ENTER = 13
    const val KEY_ESCAPE = 27
    const val KEY_SPACE = 32
    const val KEY_PAGE_UP = 45    // '-'
    const val KEY_PAGE_DOWN = 61  // '='
    const val KEY_BACKTICK = 96   // '`'
    const val KEY_ARROW_LEFT = 0x2190
    const val KEY_ARROW_UP = 0x2191
    const val KEY_ARROW_RIGHT = 0x2192
    const val KEY_ARROW_DOWN = 0x2193
    const val KEY_UNDO_DELETE = 0x21B6

    // Modifier bitmask (docs/SPEC.md §2.1)
    const val MOD_SHIFT = 1
    const val MOD_CTRL = 2
    const val MOD_ALT = 4
    const val MOD_SUPER = 8

    @Volatile
    private var loaded = false

    @Volatile
    private var loadError: Throwable? = null

    fun ensureLoaded(): Boolean {
        if (loaded) return true
        synchronized(this) {
            if (loaded) return true
            return try {
                System.loadLibrary("hime_ffi")
                loaded = true
                loadError = null
                true
            } catch (t: Throwable) {
                loadError = t
                false
            }
        }
    }

    fun lastLoadError(): Throwable? = loadError

    @JvmStatic external fun setDataDir(path: String?): Boolean
    @JvmStatic external fun setBundledDir(path: String?): Boolean
    @JvmStatic external fun ensureDataDir(): Boolean
    @JvmStatic external fun schemesDir(): String?
    @JvmStatic external fun scanSchemes(dir: String): String?
    @JvmStatic external fun selectScheme(schemeDir: String): Boolean
    @JvmStatic external fun ensurePinyinIndex(tablePath: String): Boolean
    @JvmStatic external fun initDict(dictPath: String): Boolean

    @JvmStatic external fun createSession(): Long
    @JvmStatic external fun destroySession(sessionId: Long)
    @JvmStatic external fun processKey(sessionId: Long, keyCode: Int, modifiers: Int): String?
    @JvmStatic external fun setContextChar(sessionId: Long, scalar: Int)

    @JvmStatic external fun getConfig(): String?
    @JvmStatic external fun setConfig(json: String): Boolean

    @JvmStatic external fun setModelPath(path: String?): Boolean
    @JvmStatic external fun modelStatus(): String?
    @JvmStatic external fun modelsStatus(): String?
    @JvmStatic external fun importModel(json: String): String?
    @JvmStatic external fun removeModel(id: String?): String?
    @JvmStatic external fun rerankStatus(): String?

    @JvmStatic external fun userNgramStatus(): String?
    @JvmStatic external fun userNgramQuery(json: String): String?
    @JvmStatic external fun userNgramEdit(json: String): Boolean
    @JvmStatic external fun userNgramEnsureDir(): String?
    @JvmStatic external fun userNgramSave(): Boolean

    @JvmStatic external fun typingStats(): String?
    @JvmStatic external fun typingEnsureDir(): String?
    @JvmStatic external fun typingSave(): Boolean

    // Voice dictation & WaveMatrix HUD (crates/hime-voice)
    @JvmStatic external fun voiceDispatch(requestJson: String): String?
    @JvmStatic external fun voiceTranscribePcm(samples: FloatArray, sampleRate: Int, optionsJson: String?): String?
    @JvmStatic external fun voiceStreamFeed(samples: FloatArray, sampleRate: Int): String?
    @JvmStatic external fun voiceHudEvent(eventJson: String): Boolean
    @JvmStatic external fun voiceHudStep(dtSeconds: Float, meterDbfs: Float, hasMeter: Boolean): String?

    // Switchless input & BYOK orchestration (crates/hime-core::switchless)
    @JvmStatic external fun switchlessDispatch(requestJson: String): String?
}
