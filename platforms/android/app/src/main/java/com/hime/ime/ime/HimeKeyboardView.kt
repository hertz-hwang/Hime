package com.hime.ime.ime

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.Looper
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.widget.PopupWindow
import android.widget.TextView

/**
 * Low-latency, stateless Canvas soft keyboard view.
 *
 * Handles touch tracking, rapid alternating-thumb multi-touch, floating key
 * preview popups, long-press secondary keys, and continuous Backspace repeat.
 * Emits only `KeyAction` events to `HimeInputMethodService`.
 */
class HimeKeyboardView(context: Context) : View(context) {
    interface Listener {
        fun onKeyAction(action: KeyAction)
    }

    private data class KeyBox(
        val spec: KeySpec,
        val rect: RectF,
    )

    var listener: Listener? = null

    private var rows: List<List<KeySpec>> = emptyList()
    private val keyBoxes = ArrayList<KeyBox>(48)

    private var darkMode: Boolean = false
    private var rowHeightDp: Float = 50f
    private var hapticEnabled: Boolean = true
    private var previewEnabled: Boolean = true

    private var activePointerId: Int = MotionEvent.INVALID_POINTER_ID
    private var pressedBox: KeyBox? = null
    private var longPressTriggered: Boolean = false

    private val handler = Handler(Looper.getMainLooper())
    private val longPressRunnable = Runnable {
        val box = pressedBox ?: return@Runnable
        if (box.spec.repeatable) {
            longPressTriggered = true
            fireAction(box.spec.action, haptic = false)
            handler.postDelayed(repeatRunnable, REPEAT_INTERVAL_MS)
        } else if (box.spec.longPressAction != null) {
            longPressTriggered = true
            dismissPreview()
            fireAction(box.spec.longPressAction, haptic = true)
        }
    }
    private val repeatRunnable: Runnable = object : Runnable {
        override fun run() {
            val box = pressedBox ?: return
            if (!box.spec.repeatable) return
            fireAction(box.spec.action, haptic = false)
            handler.postDelayed(this, REPEAT_INTERVAL_MS)
        }
    }

    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val keyShadowPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val keyFillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.DEFAULT
    }
    private val hintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.RIGHT
        typeface = Typeface.MONOSPACE
    }

    private val previewText = TextView(context).apply {
        gravity = Gravity.CENTER
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 24f)
        typeface = Typeface.DEFAULT_BOLD
    }
    private val previewPopup = PopupWindow(
        previewText,
        dp(52f).toInt(),
        dp(58f).toInt(),
        false,
    ).apply {
        isTouchable = false
        elevation = dp(6f)
    }

    fun updateLayout(
        newRows: List<List<KeySpec>>,
        isDark: Boolean,
        rowHeightDp: Float,
        hapticEnabled: Boolean,
        previewEnabled: Boolean,
    ) {
        val heightChanged = this.rows.size != newRows.size || this.rowHeightDp != rowHeightDp
        this.rows = newRows
        this.darkMode = isDark
        this.rowHeightDp = rowHeightDp
        this.hapticEnabled = hapticEnabled
        this.previewEnabled = previewEnabled
        cancelActiveTouch()
        if (heightChanged) {
            requestLayout()
        } else {
            rebuildBoxes(width, height)
            invalidate()
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val w = MeasureSpec.getSize(widthMeasureSpec)
        val count = rows.size.coerceAtLeast(4)
        val rowPx = dp(rowHeightDp)
        val gapPx = dp(ROW_GAP_DP)
        val padV = dp(PADDING_V_DP) * 2
        val desiredH = (count * rowPx + (count - 1) * gapPx + padV).toInt()
        setMeasuredDimension(w, desiredH)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        rebuildBoxes(w, h)
    }

    private fun rebuildBoxes(w: Int, h: Int) {
        keyBoxes.clear()
        if (w <= 0 || h <= 0 || rows.isEmpty()) return

        val padH = dp(PADDING_H_DP)
        val padV = dp(PADDING_V_DP)
        val colGap = dp(COL_GAP_DP)
        val rowGap = dp(ROW_GAP_DP)
        val rowCount = rows.size
        val rowH = ((h - padV * 2 - rowGap * (rowCount - 1)) / rowCount).coerceAtLeast(dp(34f))

        // Standard 10-column unit width lets 9-key row 2 (A-L) stay naturally centered.
        val usableW = (w - padH * 2).coerceAtLeast(1f)
        val unitTenWidth = (usableW - colGap * 9) / 10f

        rows.forEachIndexed { rowIdx, row ->
            if (row.isEmpty()) return@forEachIndexed
            val top = padV + rowIdx * (rowH + rowGap)
            val bottom = top + rowH
            val totalWeight = row.sumOf { it.weight.toDouble() }.toFloat()

            // Center the 9-letter middle QWERTY row cleanly.
            val isNineLetterRow = row.size == 9 && totalWeight in 8.9f..9.1f
            val rowTotalW = if (isNineLetterRow) {
                9 * unitTenWidth + 8 * colGap
            } else {
                usableW
            }
            var x = padH + (usableW - rowTotalW) / 2f
            val availableForKeys = (rowTotalW - colGap * (row.size - 1)).coerceAtLeast(1f)

            for (spec in row) {
                val keyW = availableForKeys * (spec.weight / totalWeight)
                keyBoxes.add(KeyBox(spec, RectF(x, top, x + keyW, bottom)))
                x += keyW + colGap
            }
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val bgColor = if (darkMode) 0xFF141919.toInt() else 0xFFE3E9E8.toInt()
        val normalFill = if (darkMode) 0xFF283030.toInt() else 0xFFFFFFFF.toInt()
        val normalPressed = if (darkMode) 0xFF3A4747.toInt() else 0xFFD9E6E4.toInt()
        val funcFill = if (darkMode) 0xFF1E2525.toInt() else 0xFFCED8D7.toInt()
        val funcPressed = if (darkMode) 0xFF2F3A3A.toInt() else 0xFFB8C7C5.toInt()
        val accentFill = if (darkMode) 0xFF128C82.toInt() else 0xFF0E8078.toInt()
        val accentPressed = if (darkMode) 0xFF17A99A.toInt() else 0xFF0B6861.toInt()
        val shadowColor = if (darkMode) 0x55000000 else 0x26000000

        val textPrimary = if (darkMode) 0xFFF1F5F5.toInt() else 0xFF15201F.toInt()
        val textMuted = if (darkMode) 0xFF8EA1A0.toInt() else 0xFF5D706E.toInt()
        val textOnAccent = 0xFFFFFFFF.toInt()

        bgPaint.color = bgColor
        canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), bgPaint)

        val radius = dp(7f)
        val shadowOffset = dp(1.2f)
        keyShadowPaint.color = shadowColor

        for (box in keyBoxes) {
            val isPressed = box === pressedBox
            val r = box.rect

            // Subtle bottom shadow
            canvas.drawRoundRect(
                r.left,
                r.top + shadowOffset,
                r.right,
                r.bottom + shadowOffset,
                radius,
                radius,
                keyShadowPaint,
            )

            keyFillPaint.color = when (box.spec.style) {
                KeyStyle.ACCENT -> if (isPressed) accentPressed else accentFill
                KeyStyle.FUNCTION -> if (isPressed) funcPressed else funcFill
                KeyStyle.NORMAL, KeyStyle.SPACE -> if (isPressed) normalPressed else normalFill
            }
            canvas.drawRoundRect(r, radius, radius, keyFillPaint)

            // Corner hint (Shuangpin final or long-press secondary char)
            val hint = box.spec.hint
            if (!hint.isNullOrEmpty() && box.spec.style == KeyStyle.NORMAL) {
                hintPaint.color = textMuted
                hintPaint.textSize = sp(9.5f)
                canvas.drawText(
                    hint,
                    r.right - dp(4f),
                    r.top + dp(11.5f),
                    hintPaint,
                )
            }

            // Primary key label
            val label = box.spec.label
            labelPaint.color = when (box.spec.style) {
                KeyStyle.ACCENT -> textOnAccent
                else -> textPrimary
            }
            labelPaint.textSize = when {
                box.spec.style == KeyStyle.SPACE -> sp(14f)
                label.length == 1 -> sp(20f)
                label.length == 2 -> sp(14.5f)
                else -> sp(13f)
            }
            labelPaint.typeface = if (box.spec.style == KeyStyle.ACCENT) {
                Typeface.DEFAULT_BOLD
            } else {
                Typeface.DEFAULT
            }

            val fm = labelPaint.fontMetrics
            val centerY = r.centerY() - (fm.ascent + fm.descent) / 2f +
                if (!hint.isNullOrEmpty() && box.spec.style == KeyStyle.NORMAL) dp(2.5f) else 0f
            canvas.drawText(label, r.centerX(), centerY, labelPaint)
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                val id = event.getPointerId(0)
                startKeyPress(id, event.x, event.y)
                return true
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                // Fast two-thumb typing: commit the previous key immediately on 2nd finger down!
                commitCurrentKeyIfPending()
                val idx = event.actionIndex
                startKeyPress(event.getPointerId(idx), event.getX(idx), event.getY(idx))
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                val idx = event.findPointerIndex(activePointerId)
                if (idx >= 0 && !longPressTriggered) {
                    val moved = findKey(event.getX(idx), event.getY(idx))
                    if (moved != null && moved !== pressedBox) {
                        handler.removeCallbacks(longPressRunnable)
                        handler.removeCallbacks(repeatRunnable)
                        pressedBox = moved
                        scheduleLongPress(moved)
                        showPreviewFor(moved)
                        invalidate()
                    }
                }
                return true
            }
            MotionEvent.ACTION_POINTER_UP -> {
                val idx = event.actionIndex
                if (event.getPointerId(idx) == activePointerId) {
                    finishKeyPress()
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                finishKeyPress()
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                cancelActiveTouch()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    private fun startKeyPress(pointerId: Int, x: Float, y: Float) {
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        activePointerId = pointerId
        longPressTriggered = false
        val box = findKey(x, y)
        pressedBox = box
        if (box != null) {
            scheduleLongPress(box)
            showPreviewFor(box)
        } else {
            dismissPreview()
        }
        invalidate()
    }

    private fun commitCurrentKeyIfPending() {
        val box = pressedBox ?: return
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        if (!longPressTriggered) {
            fireAction(box.spec.action, haptic = true)
        }
        pressedBox = null
        activePointerId = MotionEvent.INVALID_POINTER_ID
        longPressTriggered = false
        dismissPreview()
    }

    private fun finishKeyPress() {
        commitCurrentKeyIfPending()
        invalidate()
    }

    private fun cancelActiveTouch() {
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        pressedBox = null
        activePointerId = MotionEvent.INVALID_POINTER_ID
        longPressTriggered = false
        dismissPreview()
        invalidate()
    }

    private fun scheduleLongPress(box: KeyBox) {
        if (box.spec.repeatable) {
            handler.postDelayed(longPressRunnable, REPEAT_INITIAL_DELAY_MS)
        } else if (box.spec.longPressAction != null) {
            handler.postDelayed(longPressRunnable, LONG_PRESS_DELAY_MS)
        }
    }

    private fun fireAction(action: KeyAction, haptic: Boolean) {
        if (haptic && hapticEnabled) {
            performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        }
        listener?.onKeyAction(action)
    }

    private fun showPreviewFor(box: KeyBox) {
        if (!previewEnabled || box.spec.style != KeyStyle.NORMAL || !isAttachedToWindow) {
            dismissPreview()
            return
        }
        val bg = GradientDrawable().apply {
            cornerRadius = dp(10f)
            setColor(if (darkMode) 0xFF344242.toInt() else 0xFFFFFFFF.toInt())
            setStroke(dp(1f).toInt(), if (darkMode) 0xFF17A99A.toInt() else 0xFF0E8078.toInt())
        }
        previewText.background = bg
        previewText.setTextColor(if (darkMode) 0xFFFFFFFF.toInt() else 0xFF0E8078.toInt())
        previewText.text = box.spec.label

        val loc = IntArray(2)
        getLocationInWindow(loc)
        val popupW = previewPopup.width
        val popupH = previewPopup.height
        val x = (loc[0] + box.rect.centerX() - popupW / 2f).toInt()
            .coerceIn(0, (width - popupW).coerceAtLeast(0))
        val y = (loc[1] + box.rect.top - popupH - dp(6f)).toInt()

        if (previewPopup.isShowing) {
            previewPopup.update(x, y, popupW, popupH)
        } else {
            runCatching {
                previewPopup.showAtLocation(this, Gravity.NO_GRAVITY, x, y)
            }
        }
    }

    private fun dismissPreview() {
        if (previewPopup.isShowing) {
            runCatching { previewPopup.dismiss() }
        }
    }

    override fun onDetachedFromWindow() {
        cancelActiveTouch()
        super.onDetachedFromWindow()
    }

    private fun findKey(x: Float, y: Float): KeyBox? {
        for (box in keyBoxes) {
            if (box.rect.contains(x, y)) return box
        }
        // Nearest key fallback inside inter-key gaps so rapid taps never drop.
        var best: KeyBox? = null
        var bestDist = Float.MAX_VALUE
        for (box in keyBoxes) {
            val dx = (x - box.rect.centerX())
            val dy = (y - box.rect.centerY())
            val dist = dx * dx + dy * dy
            if (dist < bestDist) {
                bestDist = dist
                best = box
            }
        }
        return best
    }

    private fun dp(value: Float): Float = value * resources.displayMetrics.density
    private fun sp(value: Float): Float =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value, resources.displayMetrics)

    companion object {
        private const val PADDING_H_DP = 4f
        private const val PADDING_V_DP = 6f
        private const val COL_GAP_DP = 4.5f
        private const val ROW_GAP_DP = 7f
        private const val LONG_PRESS_DELAY_MS = 340L
        private const val REPEAT_INITIAL_DELAY_MS = 380L
        private const val REPEAT_INTERVAL_MS = 55L
    }
}
