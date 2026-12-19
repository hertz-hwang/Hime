package com.hime.ime

import com.hime.ime.engine.CodeType
import com.hime.ime.engine.KeySwipeBinding
import com.hime.ime.ime.CandidateStripView
import com.hime.ime.ime.KeyAction
import com.hime.ime.ime.KeyboardLayoutBuilder
import com.hime.ime.ime.KeyboardPage
import com.hime.ime.ime.ShiftState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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

    @Test
    fun mainQwertyAppliesDefaultAndCustomSwipeBindings() {
        val custom = mapOf(
            "a" to KeySwipeBinding(up = "「", down = "」"),
            "." to KeySwipeBinding(up = ";", down = "//"),
        )
        val rows = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.CHINESE_QWERTY,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = true,
            activeSchemeDir = "flypy",
            activeSchemeName = "小鹤双拼",
            activeCodeType = CodeType.SHUANGPIN,
            chinesePunct = true,
            enterLabel = "换行",
            swipeSymbolsEnabled = true,
            showSwipeHints = true,
            customSwipeBindings = custom,
        )
        val byId = rows.flatten().filter { it.keyId != null }.associateBy { it.keyId!! }
        assertEquals(KeyAction.SwipeSymbol("「"), byId["a"]?.swipeUpAction)
        assertEquals(KeyAction.SwipeSymbol("」"), byId["a"]?.swipeDownAction)
        assertEquals(KeyAction.SwipeSymbol(";"), byId["."]?.swipeUpAction)
        assertEquals(KeyAction.SwipeSymbol("//"), byId["."]?.swipeDownAction)
        // Uncustomized key keeps default (l up -> `;`, `,` up -> `;`)
        assertEquals(KeyAction.SwipeSymbol(";"), byId["l"]?.swipeUpAction)
        assertEquals(KeyAction.SwipeSymbol(";"), byId[","]?.swipeUpAction)

        // When swipe symbols are disabled, swipe actions are null.
        val disabled = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.CHINESE_QWERTY,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = false,
            activeSchemeDir = null,
            activeSchemeName = "全拼",
            activeCodeType = CodeType.QUANPIN,
            chinesePunct = true,
            enterLabel = "换行",
            swipeSymbolsEnabled = false,
        )
        assertNull(disabled.flatten().first { it.keyId == "a" }.swipeUpAction)
        assertNull(disabled.flatten().first { it.keyId == "a" }.swipeDownAction)
    }

    @Test
    fun candidateStripHeightMatchesSumOfComposingRows() {
        assertEquals(
            CandidateStripView.STRIP_HEIGHT_DP,
            CandidateStripView.CODE_ROW_HEIGHT_DP + CandidateStripView.CANDIDATE_ROW_HEIGHT_DP,
        )
    }

    @Test
    fun spacebarLongPressTriggersVoiceWhileLangKeySwitchesIme() {
        for (page in listOf(
            KeyboardPage.CHINESE_QWERTY,
            KeyboardPage.ENGLISH_QWERTY,
            KeyboardPage.SYMBOLS_1,
            KeyboardPage.SYMBOLS_2,
        )) {
            val rows = KeyboardLayoutBuilder.buildRows(
                page = page,
                shiftState = ShiftState.OFF,
                showNumberRow = false,
                showShuangpinHints = false,
                activeSchemeDir = null,
                activeSchemeName = "全拼",
                activeCodeType = CodeType.QUANPIN,
                chinesePunct = true,
                enterLabel = "发送",
            )
            val spaceKey = rows.flatten().first { it.action == KeyAction.Space }
            assertEquals(KeyAction.StartVoice, spaceKey.longPressAction)
        }

        val cnRows = KeyboardLayoutBuilder.buildRows(
            page = KeyboardPage.CHINESE_QWERTY,
            shiftState = ShiftState.OFF,
            showNumberRow = false,
            showShuangpinHints = false,
            activeSchemeDir = null,
            activeSchemeName = "全拼",
            activeCodeType = CodeType.QUANPIN,
            chinesePunct = true,
            enterLabel = "发送",
        )
        val langKey = cnRows.flatten().first { it.action == KeyAction.ToggleLanguage }
        assertEquals(KeyAction.SwitchIme, langKey.longPressAction)
    }
}
