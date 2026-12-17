package com.hime.ime

import com.hime.ime.ime.HostDeleteUndoStack
import com.hime.ime.ime.TextEditHelper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TextEditHelperTest {
    @Test
    fun lastGraphemeHandlesAsciiCjkSurrogatesAndEmoji() {
        assertEquals("", TextEditHelper.lastGrapheme(""))
        assertEquals("a", TextEditHelper.lastGrapheme("helloa"))
        assertEquals("好", TextEditHelper.lastGrapheme("你好"))
        // 4-byte UTF-8 / UTF-16 surrogate pair emoji
        assertEquals("😀", TextEditHelper.lastGrapheme("hi😀"))
        // CJK Extension B surrogate pair (`𠀀`, U+20000)
        assertEquals("\uD840\uDC00", TextEditHelper.lastGrapheme("字\uD840\uDC00"))
    }

    @Test
    fun extractLinePrefixBeforeCursorStopsAtLastNewline() {
        assertEquals("", TextEditHelper.extractLinePrefixBeforeCursor(""))
        assertEquals("你好世界", TextEditHelper.extractLinePrefixBeforeCursor("你好世界"))
        assertEquals("第二行", TextEditHelper.extractLinePrefixBeforeCursor("第一行\n第二行"))
        // Cursor already at start of a line (right after '\n') must not delete prior line
        assertEquals("", TextEditHelper.extractLinePrefixBeforeCursor("第一行\n"))
        assertEquals("abc", TextEditHelper.extractLinePrefixBeforeCursor("line1\n\nabc"))
    }

    @Test
    fun hostDeleteUndoStackRestoresSingleDeletesAndLineDeletesInOrder() {
        val stack = HostDeleteUndoStack(maxEntries = 10)
        // Deleting "世界" from "你好世界" right-to-left:
        stack.pushDeleted("界")
        stack.pushDeleted("世")
        // Undoing restores "世" then "界" (exact original left-to-right order!)
        assertEquals("世", stack.popForUndo())
        assertEquals("界", stack.popForUndo())
        assertNull(stack.popForUndo())

        // Deleting an entire line prefix "你好😀" at once:
        stack.pushDeletedRun("你好😀")
        assertEquals("你", stack.popForUndo())
        assertEquals("好", stack.popForUndo())
        assertEquals("😀", stack.popForUndo())
        assertTrue(stack.isEmpty)
    }

    @Test
    fun computePreeditStepTokenExtractsRemovedOrRestoredCode() {
        assertEquals("k", TextEditHelper.computePreeditStepToken("nihk", "nih"))
        assertEquals("k", TextEditHelper.computePreeditStepToken("nih", "nihk"))
        assertEquals("/", TextEditHelper.computePreeditStepToken("ab//", "ab/"))
        assertEquals("", TextEditHelper.computePreeditStepToken("ab", "ab"))
    }
}
