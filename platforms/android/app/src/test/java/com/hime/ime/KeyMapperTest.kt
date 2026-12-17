package com.hime.ime

import com.hime.ime.engine.KeyMapper
import com.hime.ime.engine.NativeEngine
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class KeyMapperTest {
    @Test
    fun mapsSpecialAndNavigationKeys() {
        assertEquals(
            NativeEngine.KEY_BACKSPACE,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_DEL, 0, 0, 0)?.keyCode,
        )
        assertEquals(
            NativeEngine.KEY_ENTER,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_ENTER, 0, '\n'.code, '\n'.code)?.keyCode,
        )
        assertEquals(
            NativeEngine.KEY_ESCAPE,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_ESCAPE, 0, 0, 0)?.keyCode,
        )
        assertEquals(
            NativeEngine.KEY_SPACE,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_SPACE, 0, ' '.code, ' '.code)?.keyCode,
        )
        assertEquals(
            NativeEngine.KEY_ARROW_LEFT,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_DPAD_LEFT, 0, 0, 0)?.keyCode,
        )
        assertEquals(
            NativeEngine.KEY_ARROW_DOWN,
            KeyMapper.mapHardwareKey(KeyMapper.ANDROID_KEYCODE_DPAD_DOWN, 0, 0, 0)?.keyCode,
        )
    }

    @Test
    fun mapsShiftAndControlChordsLikeMacOsShell() {
        // Shift + letter -> uppercase A-Z with MOD_SHIFT
        val shiftS = KeyMapper.mapHardwareKey(
            androidKeyCode = 47,
            metaState = KeyMapper.ANDROID_META_SHIFT_ON,
            unicodeChar = 'S'.code,
            unshiftedUnicodeChar = 's'.code,
        )
        assertEquals('S'.code, shiftS?.keyCode)
        assertEquals(NativeEngine.MOD_SHIFT, shiftS?.modifiers)

        // Ctrl + Shift + G -> 'g' with MOD_CTRL | MOD_SHIFT (Moran inflexible toggle)
        val ctrlShiftG = KeyMapper.mapHardwareKey(
            androidKeyCode = 35,
            metaState = KeyMapper.ANDROID_META_CTRL_ON or KeyMapper.ANDROID_META_SHIFT_ON,
            unicodeChar = 0,
            unshiftedUnicodeChar = 'g'.code,
        )
        assertEquals('g'.code, ctrlShiftG?.keyCode)
        assertEquals(NativeEngine.MOD_CTRL or NativeEngine.MOD_SHIFT, ctrlShiftG?.modifiers)

        // Shifted punctuation forwards final ASCII symbol without MOD_SHIFT
        val question = KeyMapper.mapHardwareKey(
            androidKeyCode = 76,
            metaState = KeyMapper.ANDROID_META_SHIFT_ON,
            unicodeChar = '?'.code,
            unshiftedUnicodeChar = '/'.code,
        )
        assertEquals('?'.code, question?.keyCode)
        assertEquals(0, question?.modifiers)

        // Meta / Alt chords and Caps Lock bypass the engine
        assertNull(KeyMapper.mapHardwareKey(29, KeyMapper.ANDROID_META_META_ON, 'a'.code, 'a'.code))
        assertNull(KeyMapper.mapHardwareKey(29, KeyMapper.ANDROID_META_ALT_ON, 'a'.code, 'a'.code))
        assertNull(KeyMapper.mapHardwareKey(29, KeyMapper.ANDROID_META_CAPS_LOCK_ON, 'A'.code, 'a'.code))
    }

    @Test
    fun mapsCandidateDigitsAndSoftAscii() {
        assertEquals('1'.code, KeyMapper.candidateDigitKey(0))
        assertEquals('9'.code, KeyMapper.candidateDigitKey(8))
        assertNull(KeyMapper.candidateDigitKey(-1))
        assertNull(KeyMapper.candidateDigitKey(9))

        val softUpper = KeyMapper.mapSoftAscii('a', shifted = true)
        assertEquals('A'.code, softUpper?.keyCode)
        assertEquals(NativeEngine.MOD_SHIFT, softUpper?.modifiers)
    }
}
