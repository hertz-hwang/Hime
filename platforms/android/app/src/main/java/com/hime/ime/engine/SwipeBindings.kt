package com.hime.ime.engine

import org.json.JSONObject

/**
 * Per-key vertical flick (swipe up / swipe down) symbol binding on the main
 * QWERTY keyboard.
 *
 * Empty strings disable the corresponding swipe direction on that key.
 * Pure-ASCII strings (e.g. `";"`, `"/"`, `"//"`, `"("`) are fed character by
 * character to the Rust engine so Chinese punctuation mapping, Moran `;` quick
 * symbols / smart semicolon, and `//` panacea word creation work seamlessly.
 * Non-ASCII strings (e.g. `"——"`, `"《》"`, `"「」"`) commit directly.
 */
data class KeySwipeBinding(
    val up: String = "",
    val down: String = "",
)

object SwipeBindings {
    /** Main keyboard customizable keys grouped by visual QWERTY rows. */
    val MAIN_KEY_ROWS: List<List<String>> = listOf(
        listOf("q", "w", "e", "r", "t", "y", "u", "i", "o", "p"),
        listOf("a", "s", "d", "f", "g", "h", "j", "k", "l"),
        listOf("z", "x", "c", "v", "b", "n", "m"),
        listOf(",", "."),
    )

    val ALL_CUSTOMIZABLE_KEYS: Set<String> = MAIN_KEY_ROWS.flatten().toSet()

    /**
     * Quick-insert presets displayed in the Settings swipe-symbol customizer.
     */
    val PRESET_SYMBOLS: List<String> = listOf(
        ";", "/", "//", "'", "\"", "`",
        "?", "!", ":", "-", "_", "=",
        "(", ")", "[", "]", "{", "}",
        "<", ">", "\\", "~", "@", "#",
        "……", "——", "·", "「」", "【】", "《》",
    )

    /**
     * Moran quick-symbol clickable helper chips shown in the candidate strip
     * while Rust is waiting for the second key after an idle `;` (`; 〔快符〕`).
     * Clicking a chip replays its ASCII key straight to Rust (zero typing state).
     */
    val QUICK_SYMBOL_ITEMS: List<Pair<Char, String>> = listOf(
        'w' to "？",
        'a' to "！",
        'f' to "“",
        'g' to "”",
        'e' to "（",
        'r' to "）",
        'n' to "《",
        'm' to "》",
        's' to "……",
        'k' to "——",
        'v' to "【",
        'b' to "】",
        'q' to "：“",
        'z' to "。”",
        'x' to "？”",
        'c' to "！”",
        'h' to "‘",
        'j' to "’",
        'u' to "『",
        'i' to "』",
        'y' to "·",
        't' to "~",
        'l' to "%",
        'd' to "重复",
        ';' to "；",
    )

    /**
     * Ergonomic default swipe-up / swipe-down symbols for the 28 main keys:
     * - Row 1 up: `1`..`0`; down: Shift+digit symbols `~ @ # $ % ^ & * ( )`
     * - `;` (quick symbol / smart 2nd) on `,` up, `l` up, and `b` up
     * - `/` on `.` up, `m` up, and `c` up
     * - `//` (panacea flexible word-creation) on `.` down, `m` down, and `v` up
     */
    val DEFAULTS: Map<String, KeySwipeBinding> = linkedMapOf(
        "q" to KeySwipeBinding(up = "1", down = "~"),
        "w" to KeySwipeBinding(up = "2", down = "@"),
        "e" to KeySwipeBinding(up = "3", down = "#"),
        "r" to KeySwipeBinding(up = "4", down = "$"),
        "t" to KeySwipeBinding(up = "5", down = "%"),
        "y" to KeySwipeBinding(up = "6", down = "^"),
        "u" to KeySwipeBinding(up = "7", down = "&"),
        "i" to KeySwipeBinding(up = "8", down = "*"),
        "o" to KeySwipeBinding(up = "9", down = "("),
        "p" to KeySwipeBinding(up = "0", down = ")"),

        "a" to KeySwipeBinding(up = "!", down = "`"),
        "s" to KeySwipeBinding(up = "-", down = "——"),
        "d" to KeySwipeBinding(up = "+", down = "\\"),
        "f" to KeySwipeBinding(up = "=", down = "\""),
        "g" to KeySwipeBinding(up = "_", down = "'"),
        "h" to KeySwipeBinding(up = "[", down = "{"),
        "j" to KeySwipeBinding(up = "]", down = "}"),
        "k" to KeySwipeBinding(up = ":", down = "<"),
        "l" to KeySwipeBinding(up = ";", down = ">"),

        "z" to KeySwipeBinding(up = "|", down = "·"),
        "x" to KeySwipeBinding(up = "\\", down = "“"),
        "c" to KeySwipeBinding(up = "/", down = "”"),
        "v" to KeySwipeBinding(up = "//", down = "…"),
        "b" to KeySwipeBinding(up = ";", down = "￥"),
        "n" to KeySwipeBinding(up = "?", down = "《》"),
        "m" to KeySwipeBinding(up = "/", down = "//"),

        "," to KeySwipeBinding(up = ";", down = "'"),
        "." to KeySwipeBinding(up = "/", down = "//"),
    )

    fun defaultFor(keyId: String): KeySwipeBinding =
        DEFAULTS[keyId] ?: KeySwipeBinding()

    fun resolve(keyId: String, overrides: Map<String, KeySwipeBinding>): KeySwipeBinding =
        overrides[keyId] ?: defaultFor(keyId)

    /** Return how many keys have custom bindings differing from [DEFAULTS]. */
    fun customizedCount(overrides: Map<String, KeySwipeBinding>): Int =
        overrides.count { (k, v) -> k in ALL_CUSTOMIZABLE_KEYS && v != defaultFor(k) }

    /**
     * Format a swipe symbol for keycap/preview display.
     * Keeps `;`, `'`, `/`, `//` recognizable for Shuangpin special modes while
     * mirroring Hime's `punct.rs` full-width glyphs in Chinese punctuation mode.
     */
    fun displayHint(symbol: String, chinesePunct: Boolean): String {
        if (symbol.isEmpty()) return ""
        if (!chinesePunct) return symbol
        return when (symbol) {
            "!" -> "！"
            "$" -> "￥"
            "(" -> "（"
            ")" -> "）"
            ":" -> "："
            "<" -> "《"
            ">" -> "》"
            "?" -> "？"
            "[" -> "【"
            "]" -> "】"
            "\\" -> "、"
            "^" -> "……"
            "{" -> "「"
            "}" -> "」"
            "\"" -> "“”"
            else -> symbol
        }
    }

    /** True when every character in [text] is printable ASCII (`32..126`). */
    fun isPrintableAsciiSequence(text: String): Boolean =
        text.isNotEmpty() && text.all { it.code in 32..126 }

    fun toJson(overrides: Map<String, KeySwipeBinding>): String {
        val root = JSONObject()
        for ((key, binding) in overrides) {
            if (key !in ALL_CUSTOMIZABLE_KEYS) continue
            if (binding == defaultFor(key)) continue
            val obj = JSONObject()
            obj.put("up", binding.up)
            obj.put("down", binding.down)
            root.put(key, obj)
        }
        return root.toString()
    }

    fun fromJson(json: String?): Map<String, KeySwipeBinding> {
        if (json.isNullOrBlank()) return emptyMap()
        return runCatching {
            val root = JSONObject(json)
            val result = LinkedHashMap<String, KeySwipeBinding>()
            val keys = root.keys()
            while (keys.hasNext()) {
                val k = keys.next()
                if (k !in ALL_CUSTOMIZABLE_KEYS) continue
                val obj = root.optJSONObject(k) ?: continue
                val binding = KeySwipeBinding(
                    up = obj.optString("up", ""),
                    down = obj.optString("down", ""),
                )
                if (binding != defaultFor(k)) {
                    result[k] = binding
                }
            }
            result
        }.getOrDefault(emptyMap())
    }
}
