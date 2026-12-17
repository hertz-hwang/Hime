package com.hime.ime.ime

import java.text.BreakIterator

/**
 * Pure JVM text-editing utilities for host-editor Backspace gestures
 * (grapheme-safe single-character deletion, undo-delete stack, and
 * delete-to-line-start).
 *
 * Kept free of Android framework dependencies so every Unicode edge case
 * (CJK, Emoji surrogate pairs, ZWJ clusters, multiline text) is directly
 * unit-testable on the JVM.
 */
object TextEditHelper {
    /**
     * Return the last user-perceived character (grapheme cluster) of [text],
     * or `""` if [text] is empty. Correctly handles UTF-16 surrogate pairs,
     * combining marks, flags, and ZWJ emoji sequences.
     */
    fun lastGrapheme(text: CharSequence): String {
        if (text.isEmpty()) return ""
        val s = text.toString()
        val bi = BreakIterator.getCharacterInstance()
        bi.setText(s)
        val end = bi.last()
        val start = bi.previous()
        if (start == BreakIterator.DONE || start < 0 || start >= end) {
            return s.substring(s.length - 1)
        }
        return s.substring(start, end)
    }

    /** Split [text] into user-perceived grapheme clusters in left-to-right order. */
    fun splitGraphemes(text: CharSequence): List<String> {
        if (text.isEmpty()) return emptyList()
        val s = text.toString()
        val bi = BreakIterator.getCharacterInstance()
        bi.setText(s)
        val out = ArrayList<String>(s.length)
        var start = bi.first()
        var end = bi.next()
        while (end != BreakIterator.DONE) {
            if (end > start) {
                out.add(s.substring(start, end))
            }
            start = end
            end = bi.next()
        }
        return out
    }

    /**
     * Extract the text on the current line strictly before the cursor
     * (everything after the last `'\n'`). Returns `""` if the cursor is already
     * at the beginning of a line (empty or immediately following `'\n'`).
     */
    fun extractLinePrefixBeforeCursor(textBeforeCursor: CharSequence): String {
        if (textBeforeCursor.isEmpty()) return ""
        val nl = textBeforeCursor.lastIndexOf('\n')
        if (nl == textBeforeCursor.length - 1) return ""
        return if (nl < 0) {
            textBeforeCursor.toString()
        } else {
            textBeforeCursor.subSequence(nl + 1, textBeforeCursor.length).toString()
        }
    }

    /**
     * Compute a concise visual token describing one preedit Backspace or
     * Undo-Delete step for the smooth gesture overlay pill (pure display helper).
     */
    fun computePreeditStepToken(before: String, after: String): String {
        if (before == after) return ""
        if (before.length > after.length && before.startsWith(after)) {
            return before.substring(after.length)
        }
        if (after.length > before.length && after.startsWith(before)) {
            return after.substring(before.length)
        }
        return if (after.isNotEmpty()) lastGrapheme(after) else lastGrapheme(before)
    }
}

/**
 * Bounded LIFO stack of host-editor characters deleted via Backspace swipe so
 * right-swiping Backspace while preedit is empty restores characters one by one
 * in exact original left-to-right order.
 *
 * This tracks editor-side undo text only, never IME typing/preedit state.
 */
class HostDeleteUndoStack(private val maxEntries: Int = 200) {
    private val stack = ArrayDeque<String>(32)

    val size: Int get() = stack.size
    val isEmpty: Boolean get() = stack.isEmpty()

    fun pushDeleted(grapheme: String) {
        if (grapheme.isEmpty()) return
        if (stack.size >= maxEntries) {
            stack.removeFirst()
        }
        stack.addLast(grapheme)
    }

    /**
     * Push a multi-character deleted prefix (e.g. from delete-to-line-start or
     * deleting a selection) so popping restores graphemes left-to-right.
     */
    fun pushDeletedRun(text: CharSequence) {
        val graphemes = TextEditHelper.splitGraphemes(text)
        for (i in graphemes.lastIndex downTo 0) {
            pushDeleted(graphemes[i])
        }
    }

    fun popForUndo(): String? = stack.removeLastOrNull()

    fun clear() {
        stack.clear()
    }
}
