package com.hime.ime.ime

import com.hime.ime.engine.CodeType

enum class KeyboardPage {
    CHINESE_QWERTY,
    ENGLISH_QWERTY,
    SYMBOLS_1,
    SYMBOLS_2,
    NUMERIC,
}

enum class ShiftState {
    OFF,
    ONCE,
    LOCKED,
}

sealed interface KeyAction {
    data class Ascii(val ch: Char) : KeyAction
    data class DirectText(val text: String) : KeyAction
    data object Backspace : KeyAction
    data object Space : KeyAction
    data object Enter : KeyAction
    data object Shift : KeyAction
    data object ToggleLanguage : KeyAction
    data class SwitchPage(val page: KeyboardPage) : KeyAction
    data object SwitchIme : KeyAction
    data object ReverseLookup : KeyAction
}

enum class KeyStyle {
    NORMAL,
    FUNCTION,
    ACCENT,
    SPACE,
}

data class KeySpec(
    val label: String,
    val action: KeyAction,
    val weight: Float = 1f,
    val style: KeyStyle = KeyStyle.NORMAL,
    val hint: String? = null,
    val longPressAction: KeyAction? = null,
    val repeatable: Boolean = false,
)

object KeyboardLayoutBuilder {
    /** 小鹤双拼 final/initial hints matching `data/schemes/flypy/shuangpin.toml`. */
    val FLYPY_HINTS: Map<Char, String> = mapOf(
        'q' to "iu", 'w' to "ei", 'e' to "e", 'r' to "uan", 't' to "ue",
        'y' to "un", 'u' to "sh", 'i' to "ch", 'o' to "uo", 'p' to "ie",
        'a' to "a", 's' to "ong", 'd' to "ai", 'f' to "en", 'g' to "eng",
        'h' to "ang", 'j' to "an", 'k' to "ing", 'l' to "iang",
        'z' to "ou", 'x' to "ia", 'c' to "ao", 'v' to "zh", 'b' to "in",
        'n' to "iao", 'm' to "ian",
    )

    /** 自然码双拼 final/initial hints matching `data/schemes/zrmpy/shuangpin.toml`. */
    val ZRMPY_HINTS: Map<Char, String> = mapOf(
        'q' to "iu", 'w' to "ia", 'e' to "e", 'r' to "uan", 't' to "ue",
        'y' to "ing", 'u' to "sh", 'i' to "ch", 'o' to "uo", 'p' to "un",
        'a' to "a", 's' to "ong", 'd' to "iang", 'f' to "en", 'g' to "eng",
        'h' to "ang", 'j' to "an", 'k' to "ao", 'l' to "ai",
        'z' to "ei", 'x' to "ie", 'c' to "iao", 'v' to "zh", 'b' to "ou",
        'n' to "in", 'm' to "ian",
    )

    private val LONG_PRESS_MAP: Map<Char, Char> = mapOf(
        'q' to '1', 'w' to '2', 'e' to '3', 'r' to '4', 't' to '5',
        'y' to '6', 'u' to '7', 'i' to '8', 'o' to '9', 'p' to '0',
        'a' to '@', 's' to '#', 'd' to '$', 'f' to '%', 'g' to '&',
        'h' to '-', 'j' to '+', 'k' to '(', 'l' to ')',
        'z' to '*', 'x' to '"', 'c' to '\'', 'v' to ':', 'b' to ';',
        'n' to '!', 'm' to '?',
    )

    fun buildRows(
        page: KeyboardPage,
        shiftState: ShiftState,
        showNumberRow: Boolean,
        showShuangpinHints: Boolean,
        activeSchemeDir: String?,
        activeSchemeName: String,
        activeCodeType: CodeType,
        chinesePunct: Boolean,
        enterLabel: String,
    ): List<List<KeySpec>> = when (page) {
        KeyboardPage.CHINESE_QWERTY -> buildQwertyRows(
            chinese = true,
            shiftState = shiftState,
            showNumberRow = showNumberRow,
            showShuangpinHints = showShuangpinHints,
            activeSchemeDir = activeSchemeDir,
            spaceLabel = activeSchemeName.ifBlank { "嗨" },
            activeCodeType = activeCodeType,
            chinesePunct = chinesePunct,
            enterLabel = enterLabel,
        )
        KeyboardPage.ENGLISH_QWERTY -> buildQwertyRows(
            chinese = false,
            shiftState = shiftState,
            showNumberRow = showNumberRow,
            showShuangpinHints = false,
            activeSchemeDir = null,
            spaceLabel = "English",
            activeCodeType = activeCodeType,
            chinesePunct = false,
            enterLabel = enterLabel,
        )
        KeyboardPage.SYMBOLS_1 -> buildSymbols1Rows(chinesePunct, enterLabel)
        KeyboardPage.SYMBOLS_2 -> buildSymbols2Rows(enterLabel)
        KeyboardPage.NUMERIC -> buildNumericRows(enterLabel)
    }

    private fun buildQwertyRows(
        chinese: Boolean,
        shiftState: ShiftState,
        showNumberRow: Boolean,
        showShuangpinHints: Boolean,
        activeSchemeDir: String?,
        spaceLabel: String,
        activeCodeType: CodeType,
        chinesePunct: Boolean,
        enterLabel: String,
    ): List<List<KeySpec>> {
        val rows = ArrayList<List<KeySpec>>(5)
        if (showNumberRow) {
            rows.add(
                listOf('1', '2', '3', '4', '5', '6', '7', '8', '9', '0').map { d ->
                    KeySpec(label = d.toString(), action = KeyAction.Ascii(d), weight = 1f)
                }
            )
        }

        val spHints = if (chinese && showShuangpinHints && activeCodeType == CodeType.SHUANGPIN) {
            when (activeSchemeDir) {
                "flypy" -> FLYPY_HINTS
                "zrmpy" -> ZRMPY_HINTS
                else -> null
            }
        } else {
            null
        }

        val upper = shiftState != ShiftState.OFF
        fun letterKey(ch: Char): KeySpec {
            val display = if (upper) ch.uppercaseChar().toString() else ch.toString()
            val lp = LONG_PRESS_MAP[ch]
            val hint = spHints?.get(ch) ?: lp?.toString()
            return KeySpec(
                label = display,
                action = KeyAction.Ascii(ch),
                weight = 1f,
                hint = hint,
                longPressAction = lp?.let { KeyAction.Ascii(it) },
            )
        }

        rows.add("qwertyuiop".map(::letterKey))
        rows.add("asdfghjkl".map(::letterKey))

        val shiftLabel = when (shiftState) {
            ShiftState.OFF -> "⇧"
            ShiftState.ONCE -> "⬆"
            ShiftState.LOCKED -> "⇪"
        }
        val row3 = ArrayList<KeySpec>(9)
        row3.add(
            KeySpec(
                label = shiftLabel,
                action = KeyAction.Shift,
                weight = 1.45f,
                style = if (shiftState == ShiftState.OFF) KeyStyle.FUNCTION else KeyStyle.ACCENT,
            )
        )
        "zxcvbnm".forEach { row3.add(letterKey(it)) }
        row3.add(
            KeySpec(
                label = "⌫",
                action = KeyAction.Backspace,
                weight = 1.45f,
                style = KeyStyle.FUNCTION,
                repeatable = true,
            )
        )
        rows.add(row3)

        val commaLabel = if (chinese && chinesePunct) "，" else ","
        val periodLabel = if (chinese && chinesePunct) "。" else "."
        val commaLong = if (chinese) KeyAction.Ascii(';') else KeyAction.Ascii('?')
        val periodLong = if (chinese) KeyAction.Ascii('\'') else KeyAction.Ascii('!')

        val row4 = listOf(
            KeySpec(
                label = "?123",
                action = KeyAction.SwitchPage(KeyboardPage.SYMBOLS_1),
                weight = 1.4f,
                style = KeyStyle.FUNCTION,
                longPressAction = KeyAction.SwitchPage(KeyboardPage.NUMERIC),
            ),
            KeySpec(
                label = if (chinese) "中/En" else "En/中",
                action = KeyAction.ToggleLanguage,
                weight = 1.3f,
                style = KeyStyle.FUNCTION,
                longPressAction = KeyAction.SwitchIme,
            ),
            KeySpec(
                label = commaLabel,
                action = KeyAction.Ascii(','),
                weight = 0.95f,
                hint = if (chinese) ";" else "?",
                longPressAction = commaLong,
            ),
            KeySpec(
                label = spaceLabel,
                action = KeyAction.Space,
                weight = 3.7f,
                style = KeyStyle.SPACE,
                longPressAction = KeyAction.SwitchIme,
            ),
            KeySpec(
                label = periodLabel,
                action = KeyAction.Ascii('.'),
                weight = 0.95f,
                hint = if (chinese) "'" else "!",
                longPressAction = periodLong,
            ),
            KeySpec(
                label = enterLabel,
                action = KeyAction.Enter,
                weight = 1.7f,
                style = KeyStyle.ACCENT,
            ),
        )
        rows.add(row4)
        return rows
    }

    private fun buildSymbols1Rows(chinesePunct: Boolean, enterLabel: String): List<List<KeySpec>> {
        fun sym(ch: Char, cnLabel: String? = null): KeySpec = KeySpec(
            label = if (chinesePunct && cnLabel != null) cnLabel else ch.toString(),
            action = KeyAction.Ascii(ch),
            weight = 1f,
        )

        return listOf(
            listOf('1', '2', '3', '4', '5', '6', '7', '8', '9', '0').map { sym(it) },
            listOf(
                sym('@'), sym('#'), sym('$', "￥"), sym('%'), sym('&'),
                sym('-'), sym('+'), sym('(', "（"), sym(')', "）"), sym('/'),
            ),
            listOf(
                KeySpec("=\\<", KeyAction.SwitchPage(KeyboardPage.SYMBOLS_2), 1.45f, KeyStyle.FUNCTION),
                sym('*'), sym('"', "“”"), sym('\'', "‘’"), sym(':', "："),
                sym(';', "；"), sym('!', "！"), sym('?', "？"),
                KeySpec("⌫", KeyAction.Backspace, 1.45f, KeyStyle.FUNCTION, repeatable = true),
            ),
            listOf(
                KeySpec("返回", KeyAction.SwitchPage(KeyboardPage.CHINESE_QWERTY), 1.5f, KeyStyle.FUNCTION),
                KeySpec("123", KeyAction.SwitchPage(KeyboardPage.NUMERIC), 1.15f, KeyStyle.FUNCTION),
                sym(',', "，"),
                KeySpec("空格", KeyAction.Space, 3.6f, KeyStyle.SPACE),
                sym('.', "。"),
                KeySpec(enterLabel, KeyAction.Enter, 1.75f, KeyStyle.ACCENT),
            ),
        )
    }

    private fun buildSymbols2Rows(enterLabel: String): List<List<KeySpec>> {
        fun ascii(ch: Char, label: String = ch.toString()) =
            KeySpec(label = label, action = KeyAction.Ascii(ch), weight = 1f)
        fun direct(text: String) =
            KeySpec(label = text, action = KeyAction.DirectText(text), weight = 1f)

        return listOf(
            listOf(
                ascii('~'), ascii('`'), ascii('|'), direct("·"), direct("—"),
                ascii('^', "……"), direct("《"), direct("》"), ascii('[', "【"), ascii(']', "】"),
            ),
            listOf(
                ascii('{', "「"), ascii('}', "」"), ascii('<'), ascii('>'), ascii('='),
                ascii('_'), ascii('\\', "、"), direct("￥"), direct("€"), direct("°"),
            ),
            listOf(
                KeySpec("?123", KeyAction.SwitchPage(KeyboardPage.SYMBOLS_1), 1.45f, KeyStyle.FUNCTION),
                direct("…"), direct("§"), direct("©"), direct("®"), direct("™"),
                direct("✓"), direct("✕"),
                KeySpec("⌫", KeyAction.Backspace, 1.45f, KeyStyle.FUNCTION, repeatable = true),
            ),
            listOf(
                KeySpec("返回", KeyAction.SwitchPage(KeyboardPage.CHINESE_QWERTY), 1.5f, KeyStyle.FUNCTION),
                KeySpec("反查", KeyAction.ReverseLookup, 1.25f, KeyStyle.FUNCTION),
                ascii(','),
                KeySpec("空格", KeyAction.Space, 3.5f, KeyStyle.SPACE),
                ascii('.'),
                KeySpec(enterLabel, KeyAction.Enter, 1.75f, KeyStyle.ACCENT),
            ),
        )
    }

    private fun buildNumericRows(enterLabel: String): List<List<KeySpec>> {
        fun num(ch: Char) = KeySpec(ch.toString(), KeyAction.Ascii(ch), 1f)
        return listOf(
            listOf(KeySpec("+", KeyAction.Ascii('+'), 0.9f, KeyStyle.FUNCTION), num('1'), num('2'), num('3'), KeySpec("⌫", KeyAction.Backspace, 1.1f, KeyStyle.FUNCTION, repeatable = true)),
            listOf(KeySpec("-", KeyAction.Ascii('-'), 0.9f, KeyStyle.FUNCTION), num('4'), num('5'), num('6'), KeySpec("空格", KeyAction.Space, 1.1f, KeyStyle.FUNCTION)),
            listOf(KeySpec("*", KeyAction.Ascii('*'), 0.9f, KeyStyle.FUNCTION), num('7'), num('8'), num('9'), KeySpec(".", KeyAction.Ascii('.'), 1.1f, KeyStyle.FUNCTION)),
            listOf(
                KeySpec("返回", KeyAction.SwitchPage(KeyboardPage.CHINESE_QWERTY), 0.9f, KeyStyle.FUNCTION),
                KeySpec(",", KeyAction.Ascii(','), 1f, KeyStyle.FUNCTION),
                num('0'),
                KeySpec("=", KeyAction.Ascii('='), 1f, KeyStyle.FUNCTION),
                KeySpec(enterLabel, KeyAction.Enter, 1.1f, KeyStyle.ACCENT),
            ),
        )
    }
}
