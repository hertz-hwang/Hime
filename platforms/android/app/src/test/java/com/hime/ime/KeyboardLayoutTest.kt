package com.hime.ime

import com.hime.ime.engine.CodeType
import com.hime.ime.ime.KeyAction
import com.hime.ime.ime.KeyboardLayoutBuilder
import com.hime.ime.ime.KeyboardPage
import com.hime.ime.ime.ShiftState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class KeyboardLayoutTest {
    @Test
    fun chineseQwertyContainsAll26LettersAndFlypyHints() {
        val rows = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.CHINESE_QWERTY,
            shiftState = ShiftState.OFF,
            showNumberRow = true,
            showShuangpinHints = true,
            activeSchemeDir = "flypy",
            activeSchemeName = "小鹤双拼",
            activeCodeType = CodeType.SHUANGPIN,
            chinesePunct = true,
            enterLabel = "发送",
        )
        assertEquals(5, rows.size)

        val letters = rows.flatten()
            .mapNotNull { (it.action as? KeyAction.Ascii)?.ch }
            .filter { it in 'a'..'z' }
            .toSet()
        assertEquals(('a'..'z').toSet(), letters)

        val qKey = rows[1].first()
        assertEquals("q", qKey.label)
        assertEquals("iu", qKey.hint)

        val zrmRows = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.CHINESE_QWERTY,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = true,
            activeSchemeDir = "zrmpy",
            activeSchemeName = "自然码双拼",
            activeCodeType = CodeType.SHUANGPIN,
            chinesePunct = true,
            enterLabel = "换行",
        )
        assertEquals(4, zrmRows.size)
        val wKey = zrmRows[0][1]
        assertEquals("ia", wKey.hint)
    }

    @Test
    fun symbolAndNumericLayoutsProvideExpectedActions() {
        val sym1 = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.SYMBOLS_1,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = false,
            activeSchemeDir = null,
            activeSchemeName = "全拼",
            activeCodeType = CodeType.QUANPIN,
            chinesePunct = true,
            enterLabel = "完成",
        )
        assertEquals(4, sym1.size)
        assertTrue(sym1.flatten().any { it.action is KeyAction.SwitchPage })

        val num = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.NUMERIC,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = false,
            activeSchemeDir = null,
            activeSchemeName = "全拼",
            activeCodeType = CodeType.QUANPIN,
            chinesePunct = false,
            enterLabel = "完成",
        )
        val digits = num.flatten()
            .mapNotNull { (it.action as? KeyAction.Ascii)?.ch }
            .filter { it in '0'..'9' }
            .toSet()
        assertEquals(('0'..'9').toSet(), digits)
    }
}
