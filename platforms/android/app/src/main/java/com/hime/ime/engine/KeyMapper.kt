package com.hime.ime.engine

/**
 * Pure translation from Android hardware / soft key inputs into Hime virtual
 * key codes and modifier masks (docs/SPEC.md §2.1).
 *
 * Kept free of `android.view.KeyEvent` instance methods so it can be thoroughly
 * tested on the local JVM.
 */
data class MappedKey(
    val keyCode: Int,
    val modifiers: Int = 0,
)

object KeyMapper {
    // Standard Android KeyEvent.KEYCODE_* values (stable API level 1+ constants).
    const val ANDROID_KEYCODE_DEL = 67
    const val ANDROID_KEYCODE_TAB = 61
    const val ANDROID_KEYCODE_ENTER = 66
    const val ANDROID_KEYCODE_NUMPAD_ENTER = 160
    const val ANDROID_KEYCODE_ESCAPE = 111
    const val ANDROID_KEYCODE_SPACE = 62
    const val ANDROID_KEYCODE_DPAD_UP = 19
    const val ANDROID_KEYCODE_DPAD_DOWN = 20
    const val ANDROID_KEYCODE_DPAD_LEFT = 21
    const val ANDROID_KEYCODE_DPAD_RIGHT = 22
    const val ANDROID_KEYCODE_CAPS_LOCK = 115

    // Standard Android KeyEvent.META_* masks.
    const val ANDROID_META_ALT_ON = 0x02
    const val ANDROID_META_SHIFT_ON = 0x01
    const val ANDROID_META_CTRL_ON = 0x1000
    const val ANDROID_META_META_ON = 0x10000
    const val ANDROID_META_CAPS_LOCK_ON = 0x100000

    fun toHimeModifiers(metaState: Int): Int {
        var mods = 0
        if ((metaState and ANDROID_META_SHIFT_ON) != 0) mods = mods or NativeEngine.MOD_SHIFT
        if ((metaState and ANDROID_META_CTRL_ON) != 0) mods = mods or NativeEngine.MOD_CTRL
        if ((metaState and ANDROID_META_ALT_ON) != 0) mods = mods or NativeEngine.MOD_ALT
        if ((metaState and ANDROID_META_META_ON) != 0) mods = mods or NativeEngine.MOD_SUPER
        return mods
    }

    /**
     * Map a hardware keystroke to a Hime `(keyCode, modifiers)` pair, or `null`
     * if the key should be bypassed straight to the host (e.g. Meta/Alt chords
     * or non-printable function keys).
     */
    fun mapHardwareKey(
        androidKeyCode: Int,
        metaState: Int,
        unicodeChar: Int,
        unshiftedUnicodeChar: Int,
    ): MappedKey? {
        val isMeta = (metaState and ANDROID_META_META_ON) != 0
        val isAlt = (metaState and ANDROID_META_ALT_ON) != 0
        val isCtrl = (metaState and ANDROID_META_CTRL_ON) != 0
        val isShift = (metaState and ANDROID_META_SHIFT_ON) != 0
        val isCapsLock = (metaState and ANDROID_META_CAPS_LOCK_ON) != 0

        // System/app shortcuts (Meta/Alt) never enter the engine.
        if (isMeta || isAlt) return null

        // Control shortcuts (e.g. Moran Shuangpin Ctrl+L/O/T/-/=/I/./U/S/Q/X/K/Shift+G):
        // forward unshifted ASCII + MOD_CTRL (+ optional MOD_SHIFT) so Rust decides
        // whether to consume while composing or return handled=false when idle.
        if (isCtrl) {
            val base = normalizeAsciiControlBase(unshiftedUnicodeChar) ?: return null
            var mods = NativeEngine.MOD_CTRL
            if (isShift) mods = mods or NativeEngine.MOD_SHIFT
            return MappedKey(base, mods)
        }

        // Caps Lock held on: let the host handle uppercase direct input.
        if (isCapsLock) return null

        when (androidKeyCode) {
            ANDROID_KEYCODE_DEL -> return MappedKey(NativeEngine.KEY_BACKSPACE)
            ANDROID_KEYCODE_TAB -> {
                val mods = if (isShift) NativeEngine.MOD_SHIFT else 0
                return MappedKey(NativeEngine.KEY_TAB, mods)
            }
            ANDROID_KEYCODE_ENTER, ANDROID_KEYCODE_NUMPAD_ENTER ->
                return MappedKey(NativeEngine.KEY_ENTER)
            ANDROID_KEYCODE_ESCAPE -> return MappedKey(NativeEngine.KEY_ESCAPE)
            ANDROID_KEYCODE_SPACE -> return MappedKey(NativeEngine.KEY_SPACE)
            ANDROID_KEYCODE_DPAD_LEFT -> return MappedKey(NativeEngine.KEY_ARROW_LEFT)
            ANDROID_KEYCODE_DPAD_RIGHT -> return MappedKey(NativeEngine.KEY_ARROW_RIGHT)
            ANDROID_KEYCODE_DPAD_UP -> return MappedKey(NativeEngine.KEY_ARROW_UP)
            ANDROID_KEYCODE_DPAD_DOWN -> return MappedKey(NativeEngine.KEY_ARROW_DOWN)
        }

        // Shift + letter forwards uppercase A-Z with MOD_SHIFT (matches macOS shell).
        val unshiftedIsLetter = unshiftedUnicodeChar in 'a'.code..'z'.code ||
            unshiftedUnicodeChar in 'A'.code..'Z'.code
        if (isShift && unshiftedIsLetter) {
            val upper = if (unicodeChar in 'A'.code..'Z'.code) {
                unicodeChar
            } else if (unshiftedUnicodeChar in 'a'.code..'z'.code) {
                unshiftedUnicodeChar - 32
            } else {
                unshiftedUnicodeChar
            }
            return MappedKey(upper, NativeEngine.MOD_SHIFT)
        }

        // Unshifted letters fold to lowercase a-z.
        if (unshiftedUnicodeChar in 'a'.code..'z'.code) {
            return MappedKey(unshiftedUnicodeChar, 0)
        }
        if (unshiftedUnicodeChar in 'A'.code..'Z'.code) {
            return MappedKey(unshiftedUnicodeChar + 32, 0)
        }

        // Other printable ASCII (digits 48..57 and punctuation 33..126) forward
        // their final character code so shifted symbols (?, !, :, ", …) arrive intact.
        if (unicodeChar in 33..126) {
            return MappedKey(unicodeChar, 0)
        }

        return null
    }

    /** Map a candidate index `0..8` tapped in the UI to digit key `'1'..'9'`. */
    fun candidateDigitKey(index: Int): Int? =
        if (index in 0..8) '1'.code + index else null

    /** Map a soft-keyboard ASCII character (optionally shifted) to a Hime key. */
    fun mapSoftAscii(ch: Char, shifted: Boolean = false): MappedKey? {
        val code = ch.code
        if (code in 'a'.code..'z'.code && shifted) {
            return MappedKey(code - 32, NativeEngine.MOD_SHIFT)
        }
        if (code in 'A'.code..'Z'.code) {
            return MappedKey(code, NativeEngine.MOD_SHIFT)
        }
        if (code in 32..126) {
            return MappedKey(code, 0)
        }
        return null
    }

    private fun normalizeAsciiControlBase(unshiftedUnicodeChar: Int): Int? = when (unshiftedUnicodeChar) {
        in 'A'.code..'Z'.code -> unshiftedUnicodeChar + 32
        in 33..126 -> unshiftedUnicodeChar
        else -> null
    }
}
