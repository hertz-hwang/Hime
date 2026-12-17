package com.hime.ime

import com.hime.ime.engine.KeySwipeBinding
import com.hime.ime.engine.SwipeBindings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SwipeBindingsTest {
    @Test
    fun defaultsCoverAll28MainKeysWithQuickSymbolAndPanaceaShortcuts() {
        assertEquals(28, SwipeBindings.ALL_CUSTOMIZABLE_KEYS.size)
        for (key in SwipeBindings.ALL_CUSTOMIZABLE_KEYS) {
            val binding = SwipeBindings.defaultFor(key)
            assertTrue("key '$key' should have at least one default swipe symbol",
                binding.up.isNotEmpty() || binding.down.isNotEmpty())
        }

        // Ergonomic `;` quick-symbol / smart-semicolon & `//` panacea defaults
        assertEquals(";", SwipeBindings.defaultFor(",").up)
        assertEquals(";", SwipeBindings.defaultFor("l").up)
        assertEquals("/", SwipeBindings.defaultFor(".").up)
        assertEquals("//", SwipeBindings.defaultFor(".").down)
        assertEquals("/", SwipeBindings.defaultFor("m").up)
        assertEquals("//", SwipeBindings.defaultFor("m").down)
    }

    @Test
    fun jsonRoundTripPersistsOnlyOverridesAndDropsDefaultsOrUnknownKeys() {
        val overrides = mapOf(
            "q" to KeySwipeBinding(up = "1", down = "~"), // identical to default -> omitted
            "a" to KeySwipeBinding(up = "「」", down = "//"),
            "." to KeySwipeBinding(up = ";", down = ""),
            "invalid_key" to KeySwipeBinding(up = "x", down = "y"),
        )
        val json = SwipeBindings.toJson(overrides)
        val restored = SwipeBindings.fromJson(json)

        assertEquals(2, restored.size)
        assertEquals(2, SwipeBindings.customizedCount(restored))
        assertEquals(KeySwipeBinding(up = "「」", down = "//"), SwipeBindings.resolve("a", restored))
        assertEquals(KeySwipeBinding(up = ";", down = ""), SwipeBindings.resolve(".", restored))
        assertEquals(SwipeBindings.defaultFor("q"), SwipeBindings.resolve("q", restored))
    }

    @Test
    fun displayHintAndAsciiSequenceClassificationMatchEngineRules() {
        assertEquals("（", SwipeBindings.displayHint("(", chinesePunct = true))
        assertEquals("(", SwipeBindings.displayHint("(", chinesePunct = false))
        assertEquals(";", SwipeBindings.displayHint(";", chinesePunct = true))
        assertEquals("//", SwipeBindings.displayHint("//", chinesePunct = true))
        assertEquals("、", SwipeBindings.displayHint("\\", chinesePunct = true))

        assertTrue(SwipeBindings.isPrintableAsciiSequence("//"))
        assertTrue(SwipeBindings.isPrintableAsciiSequence(";"))
        assertFalse(SwipeBindings.isPrintableAsciiSequence("——"))
        assertFalse(SwipeBindings.isPrintableAsciiSequence("「」"))
        assertFalse(SwipeBindings.isPrintableAsciiSequence(""))
    }
}
