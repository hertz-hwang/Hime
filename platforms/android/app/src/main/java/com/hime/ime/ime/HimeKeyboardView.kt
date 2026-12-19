package com.hime.ime.ime

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Typeface
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.TypedValue
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import kotlin.math.abs
import kotlin.math.exp

/**
 * Low-latency, stateless Canvas soft keyboard view.
 *
 * Key engineering choices:
 * - Haptic feedback fires immediately on `ACTION_DOWN` / `ACTION_POINTER_DOWN`
 *   using `KEYBOARD_PRESS` (API 27+) before visual updates, eliminating the
 *   finger-dwell delay of `ACTION_UP` haptics.
 * - Floating key previews, flick indicators, Spacebar cursor HUD, and Backspace
 *   delete/undo ribbons are rendered by a same-window zero-IPC
 *   `KeyboardOverlayView` instead of `PopupWindow`.
 * - Refresh-rate-independent exponential damping drives silky 60/90/120Hz
 *   trackpad & swipe visuals on the Canvas.
 */
class HimeKeyboardView(context: Context) : View(context) {
    interface Listener {
        fun onKeyAction(action: KeyAction)
        fun onSpaceCursorStart()
        fun onSpaceCursorStep(direction: Int)
        fun onSpaceCursorEnd()

        /** Long-pressing the Spacebar initiates hold-to-talk voice dictation. */
        fun onSpaceVoiceStart()
        fun onSpaceVoiceUpdate(cancelArmed: Boolean, lockArmed: Boolean)
        fun onSpaceVoiceEnd(cancelled: Boolean, locked: Boolean)

        /**
         * Called when horizontal Backspace swipe begins.
         * Returns `true` if preedit has active encoding (preedit delete/undo mode),
         * `false` if preedit is empty (host-text char delete/undo mode).
         */
        fun onBackspaceSwipeHorizontalStart(): Boolean

        /**
         * Step one horizontal Backspace gesture unit:
         * `direction < 0` = delete (left), `direction > 0` = undo delete (right).
         * Returns the affected token/character for animation, or `null` at boundary.
         */
        fun onBackspaceSwipeStep(direction: Int): String?
        fun onBackspaceSwipeHorizontalEnd()

        /** Called when Backspace swipe-up is released past the arm threshold. */
        fun onBackspaceSwipeUp()
    }

    private enum class GestureMode {
        NONE,
        NORMAL_KEY,
        FLICK_UP,
        FLICK_DOWN,
        SPACE_CURSOR,
        SPACE_VOICE,
        BACKSPACE_HORIZONTAL,
        BACKSPACE_UP,
    }

    private data class KeyBox(
        val spec: KeySpec,
        val rect: RectF,
    )

    var listener: Listener? = null
    var overlayView: KeyboardOverlayView? = null
    var isComposingProvider: () -> Boolean = { false }

    private var rows: List<List<KeySpec>> = emptyList()
    private val keyBoxes = ArrayList<KeyBox>(48)

    private var darkMode: Boolean = false
    private var rowHeightDp: Float = 50f
    private var hapticEnabled: Boolean = true
    private var previewEnabled: Boolean = true
    private var spaceVoiceLongPressDelayMs: Long = DEFAULT_SPACE_VOICE_LONG_PRESS_MS

    private var activePointerId: Int = MotionEvent.INVALID_POINTER_ID
    private var originBox: KeyBox? = null
    private var pressedBox: KeyBox? = null
    private var gestureMode: GestureMode = GestureMode.NONE
    private var downX: Float = 0f
    private var downY: Float = 0f
    private var lastMoveX: Float = 0f
    private var longPressTriggered: Boolean = false

    // Spacebar cursor glide state & silky Canvas animation variables
    private var cursorStepAnchorX: Float = 0f
    private var spaceTrackTarget: Float = 0f
    private var spaceTrackProgress: Float = 0f
    private var spaceThumbX: Float = 0f
    private var spaceThumbTargetX: Float = 0f
    private var spaceLeftPulse: Float = 0f
    private var spaceRightPulse: Float = 0f
    private var spaceEdgeDir: Int = 0
    private var spaceVoiceCancelArmed: Boolean = false
    private var spaceVoiceLockArmed: Boolean = false

    // Backspace swipe state & silky Canvas animation variables
    private var backspaceAnchorX: Float = 0f
    private var backspaceSwipeIsPreedit: Boolean = false
    private var backspaceUpArmed: Boolean = false
    private var backspaceTrackTarget: Float = 0f
    private var backspaceTrackProgress: Float = 0f
    private var backspaceDirVisual: Float = 0f
    private var backspaceEdgeDir: Int = 0

    // Frame animation clock
    private var lastFrameMs: Long = 0L
    private var animating: Boolean = false

    private val handler = Handler(Looper.getMainLooper())
    private val longPressRunnable = Runnable {
        if (gestureMode != GestureMode.NORMAL_KEY) return@Runnable
        val box = pressedBox ?: return@Runnable
        if (box.spec.repeatable) {
            longPressTriggered = true
            triggerTickHaptic()
            listener?.onKeyAction(box.spec.action)
            handler.postDelayed(repeatRunnable, REPEAT_INTERVAL_MS)
        } else if (box.spec.action == KeyAction.Space && box.spec.longPressAction == KeyAction.StartVoice) {
            gestureMode = GestureMode.SPACE_VOICE
            longPressTriggered = true
            spaceVoiceCancelArmed = false
            spaceVoiceLockArmed = false
            overlayView?.hideKeyBubble()
            triggerLongPressHaptic()
            listener?.onSpaceVoiceStart()
            invalidate()
        } else if (box.spec.longPressAction != null) {
            longPressTriggered = true
            overlayView?.hideKeyBubble()
            triggerLongPressHaptic()
            listener?.onKeyAction(box.spec.longPressAction)
        }
    }
    private val repeatRunnable: Runnable = object : Runnable {
        override fun run() {
            if (gestureMode != GestureMode.NORMAL_KEY) return
            val box = pressedBox ?: return
            if (!box.spec.repeatable) return
            listener?.onKeyAction(box.spec.action)
            handler.postDelayed(this, REPEAT_INTERVAL_MS)
        }
    }
    private val edgeGlideRunnable: Runnable = object : Runnable {
        override fun run() {
            when (gestureMode) {
                GestureMode.SPACE_CURSOR -> {
                    if (spaceEdgeDir != 0) {
                        performSpaceCursorStep(spaceEdgeDir, lastMoveX)
                        handler.postDelayed(this, SPACE_EDGE_GLIDE_INTERVAL_MS)
                    }
                }
                GestureMode.BACKSPACE_HORIZONTAL -> {
                    if (backspaceEdgeDir != 0) {
                        val moved = performBackspaceStep(backspaceEdgeDir, lastMoveX)
                        if (moved) {
                            val delay = if (backspaceEdgeDir > 0) {
                                BACKSPACE_UNDO_EDGE_INTERVAL_MS
                            } else {
                                BACKSPACE_DEL_EDGE_INTERVAL_MS
                            }
                            handler.postDelayed(this, delay)
                        } else {
                            backspaceEdgeDir = 0
                        }
                    }
                }
                else -> {
                    spaceEdgeDir = 0
                    backspaceEdgeDir = 0
                }
            }
        }
    }

    // Reusable Paints & RectF (zero allocations in onDraw)
    private val bgPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val keyShadowPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val keyFillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val scrimPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val thumbPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = Typeface.DEFAULT
    }
    private val hintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.MONOSPACE
    }
    private val swipeHintPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.DEFAULT
    }
    private val scratchRect = RectF()
    private val textBounds = Rect()
    private val overlayOffset = FloatArray(2)

    fun updateLayout(
        newRows: List<List<KeySpec>>,
        isDark: Boolean,
        rowHeightDp: Float,
        hapticEnabled: Boolean,
        previewEnabled: Boolean,
        spaceVoiceLongPressDelayMs: Long = DEFAULT_SPACE_VOICE_LONG_PRESS_MS,
    ) {
        val heightChanged = this.rows.size != newRows.size || this.rowHeightDp != rowHeightDp
        val structureChanged = heightChanged || this.rows != newRows
        this.rows = newRows
        this.darkMode = isDark
        this.rowHeightDp = rowHeightDp
        this.hapticEnabled = hapticEnabled
        this.previewEnabled = previewEnabled
        this.spaceVoiceLongPressDelayMs = clampSpaceVoiceLongPressMs(spaceVoiceLongPressDelayMs)
        overlayView?.applyTheme(isDark)

        val inContinuousSwipe = gestureMode == GestureMode.SPACE_CURSOR ||
            gestureMode == GestureMode.SPACE_VOICE ||
            gestureMode == GestureMode.BACKSPACE_HORIZONTAL
        if (structureChanged && !inContinuousSwipe) {
            cancelActiveTouch()
        }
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

    private fun ensureAnimating() {
        if (!animating) {
            animating = true
            lastFrameMs = SystemClock.uptimeMillis()
        }
        postInvalidateOnAnimation()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val now = SystemClock.uptimeMillis()
        val dt = if (lastFrameMs == 0L) 0.016f else ((now - lastFrameMs).coerceIn(1L, 48L) / 1000f)
        lastFrameMs = now

        var needsMoreFrames = false

        // Step Spacebar cursor-trackpad animation
        spaceTrackProgress = damp(spaceTrackProgress, spaceTrackTarget, 18f, dt)
        if (spaceTrackTarget == 0f) {
            val spaceBox = keyBoxes.firstOrNull { it.spec.style == KeyStyle.SPACE }
            if (spaceBox != null) {
                spaceThumbTargetX = spaceBox.rect.centerX()
            }
        }
        spaceThumbX = damp(spaceThumbX, spaceThumbTargetX, 26f, dt)
        spaceLeftPulse = damp(spaceLeftPulse, 0f, 11f, dt)
        spaceRightPulse = damp(spaceRightPulse, 0f, 11f, dt)
        if (abs(spaceTrackProgress - spaceTrackTarget) > 0.005f ||
            abs(spaceThumbX - spaceThumbTargetX) > 0.5f ||
            spaceLeftPulse > 0.01f ||
            spaceRightPulse > 0.01f
        ) {
            needsMoreFrames = true
        } else {
            spaceTrackProgress = spaceTrackTarget
        }

        // Step Backspace swipe animation
        backspaceTrackProgress = damp(backspaceTrackProgress, backspaceTrackTarget, 18f, dt)
        backspaceDirVisual = damp(backspaceDirVisual, 0f, 8f, dt)
        if (abs(backspaceTrackProgress - backspaceTrackTarget) > 0.005f ||
            abs(backspaceDirVisual) > 0.01f
        ) {
            needsMoreFrames = true
        } else {
            backspaceTrackProgress = backspaceTrackTarget
        }

        val bgColor = if (darkMode) 0xFF141919.toInt() else 0xFFE3E9E8.toInt()
        val normalFill = if (darkMode) 0xFF283030.toInt() else 0xFFFFFFFF.toInt()
        val normalPressed = if (darkMode) 0xFF3A4747.toInt() else 0xFFD9E6E4.toInt()
        val funcFill = if (darkMode) 0xFF1E2525.toInt() else 0xFFCED8D7.toInt()
        val funcPressed = if (darkMode) 0xFF2F3A3A.toInt() else 0xFFB8C7C5.toInt()
        val accentFill = if (darkMode) 0xFF128C82.toInt() else 0xFF0E8078.toInt()
        val accentPressed = if (darkMode) 0xFF17A99A.toInt() else 0xFF0B6861.toInt()
        val coralFill = if (darkMode) 0xFFD9534F.toInt() else 0xFFCC3F35.toInt()
        val shadowColor = if (darkMode) 0x55000000 else 0x26000000

        val textPrimary = if (darkMode) 0xFFF1F5F5.toInt() else 0xFF15201F.toInt()
        val textMuted = if (darkMode) 0xFF8EA1A0.toInt() else 0xFF5D706E.toInt()
        val spHintColor = if (darkMode) 0xFF4FD1C3.toInt() else 0xFF0F766E.toInt()
        val textOnAccent = 0xFFFFFFFF.toInt()

        bgPaint.color = bgColor
        canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), bgPaint)

        val radius = dp(7f)
        val shadowOffset = dp(1.2f)
        keyShadowPaint.color = shadowColor

        for (box in keyBoxes) {
            val isPressed = box === pressedBox || (box === originBox &&
                (gestureMode == GestureMode.FLICK_UP || gestureMode == GestureMode.FLICK_DOWN))
            val isFlickUp = box === originBox && gestureMode == GestureMode.FLICK_UP
            val isFlickDown = box === originBox && gestureMode == GestureMode.FLICK_DOWN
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

            // Determine keycap fill color (with smooth blend for Spacebar & Backspace gestures)
            val baseFill = when (box.spec.style) {
                KeyStyle.ACCENT -> if (isPressed) accentPressed else accentFill
                KeyStyle.FUNCTION -> if (isPressed) funcPressed else funcFill
                KeyStyle.NORMAL, KeyStyle.SPACE -> if (isPressed) normalPressed else normalFill
            }

            keyFillPaint.color = when {
                box.spec.style == KeyStyle.SPACE && spaceTrackProgress > 0.005f -> {
                    val trackFill = if (darkMode) 0xFF1B3A38.toInt() else 0xFFD3ECE9.toInt()
                    blendColor(baseFill, trackFill, spaceTrackProgress)
                }
                box.spec.action == KeyAction.Backspace && backspaceTrackProgress > 0.005f -> {
                    val targetTint = if (backspaceDirVisual > 0.05f) accentFill else coralFill
                    blendColor(baseFill, targetTint, backspaceTrackProgress * 0.72f)
                }
                box.spec.action == KeyAction.Backspace && gestureMode == GestureMode.BACKSPACE_UP && backspaceUpArmed -> {
                    coralFill
                }
                else -> baseFill
            }
            canvas.drawRoundRect(r, radius, radius, keyFillPaint)

            // Special silky animated rendering for Spacebar trackpad mode
            if (box.spec.style == KeyStyle.SPACE && spaceTrackProgress > 0.005f) {
                drawSpaceTrackpadOverlay(canvas, r, accentFill, textPrimary, textMuted, radius)
                continue
            }

            // Special silky animated rendering for Backspace swipe mode
            if (box.spec.action == KeyAction.Backspace && backspaceTrackProgress > 0.005f) {
                drawBackspaceSwipeKey(canvas, r, textOnAccent, textPrimary)
                continue
            }

            val spHint = box.spec.hint
            val upLabel = box.spec.swipeUpLabel
            val downLabel = box.spec.swipeDownLabel

            if (box.spec.style == KeyStyle.NORMAL) {
                // Top-left (or top-center when no Shuangpin hint) Up-swipe symbol hint
                if (!upLabel.isNullOrEmpty()) {
                    val hasSp = !spHint.isNullOrEmpty()
                    swipeHintPaint.textSize = if (hasSp) sp(8.2f) else sp(9.2f)
                    swipeHintPaint.textScaleX = if (hasSp && (upLabel.length > 1 || upLabel[0].code > 127)) {
                        0.82f
                    } else {
                        1f
                    }
                    swipeHintPaint.typeface = if (isFlickUp) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                    swipeHintPaint.color = if (isFlickUp) accentFill else textMuted
                    if (hasSp) {
                        swipeHintPaint.textAlign = Paint.Align.LEFT
                        canvas.drawText(upLabel, r.left + dp(2.8f), r.top + dp(10f), swipeHintPaint)
                    } else {
                        swipeHintPaint.textAlign = Paint.Align.CENTER
                        canvas.drawText(upLabel, r.centerX(), r.top + dp(10.5f), swipeHintPaint)
                    }
                    swipeHintPaint.textScaleX = 1f
                }

                // Top-right Shuangpin final/initial hint (or legacy corner hint)
                if (!spHint.isNullOrEmpty()) {
                    hintPaint.textAlign = Paint.Align.RIGHT
                    hintPaint.color = if (!upLabel.isNullOrEmpty() || !downLabel.isNullOrEmpty()) {
                        spHintColor
                    } else {
                        textMuted
                    }
                    hintPaint.textSize = sp(8.2f)
                    hintPaint.textScaleX = if (spHint.length >= 4) 0.84f else 0.94f
                    canvas.drawText(spHint, r.right - dp(2.4f), r.top + dp(10f), hintPaint)
                    hintPaint.textScaleX = 1f
                }

                // Bottom-center Down-swipe symbol hint
                if (!downLabel.isNullOrEmpty()) {
                    swipeHintPaint.textAlign = Paint.Align.CENTER
                    swipeHintPaint.textSize = sp(8.3f)
                    swipeHintPaint.typeface = if (isFlickDown) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                    swipeHintPaint.color = if (isFlickDown) accentFill else withAlpha(textMuted, 210)
                    canvas.drawText(downLabel, r.centerX(), r.bottom - dp(3f), swipeHintPaint)
                }
            }

            // Primary key label
            val label = box.spec.label
            val baseTextColor = when {
                box.spec.style == KeyStyle.ACCENT -> textOnAccent
                box.spec.action == KeyAction.Backspace &&
                    gestureMode == GestureMode.BACKSPACE_UP && backspaceUpArmed -> textOnAccent
                else -> textPrimary
            }
            labelPaint.color = if (isFlickUp || isFlickDown) {
                withAlpha(baseTextColor, 110)
            } else {
                baseTextColor
            }
            val hasBothVertHints = box.spec.style == KeyStyle.NORMAL &&
                (!upLabel.isNullOrEmpty() || !spHint.isNullOrEmpty()) &&
                !downLabel.isNullOrEmpty()
            labelPaint.textSize = when {
                box.spec.style == KeyStyle.SPACE -> sp(14f)
                label.length == 1 -> if (hasBothVertHints) sp(18.5f) else sp(20f)
                label.length == 2 -> sp(14.5f)
                else -> sp(13f)
            }
            labelPaint.typeface = if (box.spec.style == KeyStyle.ACCENT) {
                Typeface.DEFAULT_BOLD
            } else {
                Typeface.DEFAULT
            }

            val fm = labelPaint.fontMetrics
            val yOffset = when {
                hasBothVertHints -> dp(0.5f)
                (!spHint.isNullOrEmpty() || !upLabel.isNullOrEmpty()) && box.spec.style == KeyStyle.NORMAL -> dp(2.5f)
                else -> 0f
            }
            if (label == "，" || label == "。") {
                // Full-width CJK comma/period glyphs place ink on the left side of the em-box;
                // center using visual ink bounds so they sit squarely inside the keycap.
                labelPaint.getTextBounds(label, 0, label.length, textBounds)
                labelPaint.textAlign = Paint.Align.LEFT
                canvas.drawText(
                    label,
                    r.centerX() - textBounds.exactCenterX(),
                    r.centerY() - textBounds.exactCenterY() + yOffset,
                    labelPaint,
                )
                labelPaint.textAlign = Paint.Align.CENTER
            } else {
                val centerY = r.centerY() - (fm.ascent + fm.descent) / 2f + yOffset
                canvas.drawText(label, r.centerX(), centerY, labelPaint)
            }

            // Subtle microphone hint on the Spacebar indicating long-press voice input
            if (box.spec.style == KeyStyle.SPACE && box.spec.longPressAction == KeyAction.StartVoice) {
                drawSpaceMicHint(canvas, r, textMuted)
            }

            // Gently dim non-space keys while gliding cursor on the spacebar
            if (spaceTrackProgress > 0.01f && box.spec.style != KeyStyle.SPACE) {
                scrimPaint.color = withAlpha(
                    if (darkMode) 0xFF000000.toInt() else 0xFFE3E9E8.toInt(),
                    (spaceTrackProgress * 72f).toInt(),
                )
                canvas.drawRoundRect(r, radius, radius, scrimPaint)
            }
        }

        animating = needsMoreFrames
        if (needsMoreFrames) {
            postInvalidateOnAnimation()
        }
    }

    private fun drawSpaceTrackpadOverlay(
        canvas: Canvas,
        r: RectF,
        accentColor: Int,
        textPrimary: Int,
        textMuted: Int,
        radius: Float,
    ) {
        val p = spaceTrackProgress
        val cy = r.centerY()

        // Smooth sliding capsule thumb following finger X inside the spacebar rail
        val thumbW = (r.width() * 0.24f).coerceIn(dp(34f), dp(52f))
        val thumbH = (r.height() - dp(8f)).coerceAtLeast(dp(18f))
        val minCx = r.left + dp(6f) + thumbW / 2f
        val maxCx = r.right - dp(6f) - thumbW / 2f
        val clampedX = if (maxCx >= minCx) spaceThumbX.coerceIn(minCx, maxCx) else r.centerX()

        scratchRect.set(
            clampedX - thumbW / 2f,
            cy - thumbH / 2f,
            clampedX + thumbW / 2f,
            cy + thumbH / 2f,
        )
        thumbPaint.color = withAlpha(accentColor, (p * 235f).toInt())
        canvas.drawRoundRect(scratchRect, radius, radius, thumbPaint)

        // Subtle vertical grip bars inside the gliding thumb
        val gripPaintColor = withAlpha(0xFFFFFFFF.toInt(), (p * 210f).toInt())
        thumbPaint.color = gripPaintColor
        val barH = thumbH * 0.36f
        val barW = dp(1.8f)
        for (offset in floatArrayOf(-dp(4.5f), 0f, dp(4.5f))) {
            canvas.drawRoundRect(
                clampedX + offset - barW / 2f,
                cy - barH / 2f,
                clampedX + offset + barW / 2f,
                cy + barH / 2f,
                barW,
                barW,
                thumbPaint,
            )
        }

        // Left & right directional chevrons pulsing on cursor steps
        labelPaint.typeface = Typeface.DEFAULT_BOLD
        labelPaint.textSize = sp(16f + spaceLeftPulse * 3f)
        labelPaint.color = withAlpha(
            if (spaceLeftPulse > 0.1f) accentColor else textMuted,
            (p * 235f).toInt(),
        )
        val fm = labelPaint.fontMetrics
        val chevronY = cy - (fm.ascent + fm.descent) / 2f
        canvas.drawText("‹", r.left + dp(14f) - spaceLeftPulse * dp(3f), chevronY, labelPaint)

        labelPaint.textSize = sp(16f + spaceRightPulse * 3f)
        labelPaint.color = withAlpha(
            if (spaceRightPulse > 0.1f) accentColor else textMuted,
            (p * 235f).toInt(),
        )
        canvas.drawText("›", r.right - dp(14f) + spaceRightPulse * dp(3f), chevronY, labelPaint)

        // Cross-fade original spacebar label out cleanly
        if (p < 0.85f) {
            labelPaint.typeface = Typeface.DEFAULT
            labelPaint.textSize = sp(14f)
            labelPaint.color = withAlpha(textPrimary, ((1f - p / 0.85f) * 255f).toInt())
            val lfm = labelPaint.fontMetrics
            canvas.drawText(
                keyBoxes.firstOrNull { it.spec.style == KeyStyle.SPACE }?.spec?.label ?: "",
                r.centerX(),
                cy - (lfm.ascent + lfm.descent) / 2f,
                labelPaint,
            )
        }
    }

    private fun drawBackspaceSwipeKey(
        canvas: Canvas,
        r: RectF,
        textOnAccent: Int,
        textPrimary: Int,
    ) {
        val p = backspaceTrackProgress
        val fg = blendColor(textPrimary, textOnAccent, p)
        labelPaint.color = fg
        labelPaint.typeface = Typeface.DEFAULT_BOLD
        labelPaint.textSize = sp(16f)
        val fm = labelPaint.fontMetrics
        val cy = r.centerY() - (fm.ascent + fm.descent) / 2f
        val text = when {
            backspaceDirVisual > 0.15f -> "⌫ ›"
            backspaceDirVisual < -0.15f -> "‹ ⌫"
            else -> "‹ ⌫ ›"
        }
        canvas.drawText(text, r.centerX() + backspaceDirVisual * dp(3f), cy, labelPaint)
    }

    // ---- Touch & Gesture Handling ----

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                val id = event.getPointerId(0)
                startKeyPress(id, event.x, event.y)
                return true
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                // While dragging Spacebar cursor, holding Spacebar voice, or Backspace swipe, ignore stray 2nd touches.
                if (gestureMode == GestureMode.SPACE_CURSOR ||
                    gestureMode == GestureMode.SPACE_VOICE ||
                    gestureMode == GestureMode.BACKSPACE_HORIZONTAL ||
                    gestureMode == GestureMode.BACKSPACE_UP
                ) {
                    return true
                }
                // Fast two-thumb typing: commit the previous key (or flick!) immediately on 2nd finger down!
                commitCurrentKeyIfPending()
                val idx = event.actionIndex
                startKeyPress(event.getPointerId(idx), event.getX(idx), event.getY(idx))
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                val idx = event.findPointerIndex(activePointerId)
                if (idx >= 0) {
                    handlePointerMove(event.getX(idx), event.getY(idx))
                }
                return true
            }
            MotionEvent.ACTION_POINTER_UP -> {
                val idx = event.actionIndex
                if (event.getPointerId(idx) == activePointerId) {
                    finishKeyPress(cancelled = false)
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                finishKeyPress(cancelled = false)
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                finishKeyPress(cancelled = true)
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    private fun startKeyPress(pointerId: Int, x: Float, y: Float) {
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        handler.removeCallbacks(edgeGlideRunnable)
        spaceEdgeDir = 0
        backspaceEdgeDir = 0

        activePointerId = pointerId
        downX = x
        downY = y
        lastMoveX = x
        longPressTriggered = false
        backspaceUpArmed = false

        val box = findKey(x, y)
        originBox = box
        pressedBox = box
        gestureMode = if (box != null) GestureMode.NORMAL_KEY else GestureMode.NONE

        if (box != null) {
            // Fire haptic feedback IMMEDIATELY on finger touchdown (zero dwell lag!).
            triggerKeyDownHaptic()
            scheduleLongPress(box)
            showKeyPreviewFor(box, KeyboardOverlayView.FlickDir.NONE)
        } else {
            overlayView?.hideKeyBubble()
        }
        invalidate()
    }

    private fun handlePointerMove(x: Float, y: Float) {
        lastMoveX = x
        val origin = originBox ?: return
        val dx = x - downX
        val dy = y - downY

        // 1. Spacebar: hold-to-talk voice gestures OR horizontal cursor glide
        if (origin.spec.action == KeyAction.Space) {
            if (gestureMode == GestureMode.SPACE_VOICE) {
                val nowCancel = dy <= -dp(SPACE_VOICE_CANCEL_DP)
                val nowLock = !nowCancel && dx >= dp(SPACE_VOICE_LOCK_DP)
                if (nowCancel != spaceVoiceCancelArmed || nowLock != spaceVoiceLockArmed) {
                    spaceVoiceCancelArmed = nowCancel
                    spaceVoiceLockArmed = nowLock
                    triggerTickHaptic()
                    listener?.onSpaceVoiceUpdate(nowCancel, nowLock)
                }
                return
            }
            if (gestureMode == GestureMode.NORMAL_KEY && !longPressTriggered) {
                val slop = dp(SPACE_SWIPE_SLOP_DP)
                if (abs(dx) >= slop && abs(dx) > abs(dy) * 1.1f) {
                    gestureMode = GestureMode.SPACE_CURSOR
                    handler.removeCallbacks(longPressRunnable)
                    overlayView?.hideKeyBubble()
                    spaceTrackTarget = 1f
                    spaceThumbX = origin.rect.centerX()
                    spaceThumbTargetX = x
                    cursorStepAnchorX = x
                    listener?.onSpaceCursorStart()
                    showOverlaySpaceHud(origin, x)
                    // Trigger the 1st cursor step immediately on crossing slop!
                    performSpaceCursorStep(if (dx < 0) -1 else 1, x)
                    ensureAnimating()
                    return
                }
            }
            if (gestureMode == GestureMode.SPACE_CURSOR) {
                spaceThumbTargetX = x
                val stepPx = dp(SPACE_STEP_DP)
                var delta = x - cursorStepAnchorX
                while (delta <= -stepPx) {
                    cursorStepAnchorX -= stepPx
                    delta += stepPx
                    performSpaceCursorStep(-1, x)
                }
                while (delta >= stepPx) {
                    cursorStepAnchorX += stepPx
                    delta -= stepPx
                    performSpaceCursorStep(+1, x)
                }
                updateOverlaySpaceHudPosition(x)
                updateSpaceEdgeGlide(x)
                ensureAnimating()
            }
            return
        }

        // 2. Backspace swipe left (delete), right (undo), up (clear preedit / delete to line start)
        if (origin.spec.action == KeyAction.Backspace) {
            if (gestureMode == GestureMode.NORMAL_KEY && !longPressTriggered) {
                val upSlop = dp(BACKSPACE_UP_SLOP_DP)
                val leftSlop = dp(BACKSPACE_LEFT_SLOP_DP)
                val rightSlop = dp(BACKSPACE_RIGHT_SLOP_DP)
                if (dy <= -upSlop && -dy > abs(dx) * 1.25f) {
                    gestureMode = GestureMode.BACKSPACE_UP
                    handler.removeCallbacks(longPressRunnable)
                    handler.removeCallbacks(repeatRunnable)
                    val armed = -dy >= dp(BACKSPACE_UP_ARM_DP)
                    backspaceUpArmed = armed
                    if (armed) triggerTickHaptic()
                    updateOverlayBackspaceUp(origin, armed)
                    invalidate()
                    return
                }
                if ((dx <= -leftSlop || dx >= rightSlop) && abs(dx) >= abs(dy) * 1.05f) {
                    gestureMode = GestureMode.BACKSPACE_HORIZONTAL
                    handler.removeCallbacks(longPressRunnable)
                    handler.removeCallbacks(repeatRunnable)
                    backspaceSwipeIsPreedit = listener?.onBackspaceSwipeHorizontalStart() ?: false
                    backspaceAnchorX = x
                    backspaceTrackTarget = 1f
                    val initialDir = if (dx < 0) -1 else 1
                    backspaceDirVisual = initialDir.toFloat()
                    startOverlayBackspaceRibbon(origin, backspaceSwipeIsPreedit, initialDir > 0)
                    // Immediate 1st step on crossing slop!
                    performBackspaceStep(initialDir, x)
                    ensureAnimating()
                    return
                }
            } else if (gestureMode == GestureMode.BACKSPACE_UP) {
                val nowArmed = -dy >= dp(BACKSPACE_UP_ARM_DP)
                if (nowArmed != backspaceUpArmed) {
                    backspaceUpArmed = nowArmed
                    if (nowArmed) triggerTickHaptic()
                    updateOverlayBackspaceUp(origin, nowArmed)
                    invalidate()
                }
                return
            } else if (gestureMode == GestureMode.BACKSPACE_HORIZONTAL) {
                val leftStepPx = dp(BACKSPACE_LEFT_STEP_DP)
                val rightStepPx = dp(BACKSPACE_RIGHT_STEP_DP)
                var delta = x - backspaceAnchorX
                while (delta <= -leftStepPx) {
                    backspaceAnchorX -= leftStepPx
                    delta += leftStepPx
                    performBackspaceStep(-1, x)
                }
                while (delta >= rightStepPx) {
                    backspaceAnchorX += rightStepPx
                    delta -= rightStepPx
                    performBackspaceStep(+1, x)
                }
                updateOverlayBackspacePosition(x)
                updateBackspaceEdgeGlide(x)
                ensureAnimating()
                return
            }
            return
        }

        // 3. Main keyboard Up/Down flick symbols
        if (longPressTriggered) return
        val hasUp = origin.spec.swipeUpAction != null
        val hasDown = origin.spec.swipeDownAction != null
        if (hasUp || hasDown) {
            val triggerPx = dp(FLICK_TRIGGER_DP)
            val returnPx = dp(FLICK_RETURN_DP)
            when (gestureMode) {
                GestureMode.NORMAL_KEY -> {
                    if (hasUp && dy <= -triggerPx && -dy >= abs(dx) * 0.85f) {
                        gestureMode = GestureMode.FLICK_UP
                        pressedBox = origin
                        handler.removeCallbacks(longPressRunnable)
                        triggerTickHaptic()
                        showKeyPreviewFor(origin, KeyboardOverlayView.FlickDir.UP)
                        invalidate()
                        return
                    }
                    if (hasDown && dy >= triggerPx && dy >= abs(dx) * 0.85f) {
                        gestureMode = GestureMode.FLICK_DOWN
                        pressedBox = origin
                        handler.removeCallbacks(longPressRunnable)
                        triggerTickHaptic()
                        showKeyPreviewFor(origin, KeyboardOverlayView.FlickDir.DOWN)
                        invalidate()
                        return
                    }
                    // Allow sliding horizontally to a neighboring key only on clear horizontal drift
                    if (abs(dx) > origin.rect.width() * 0.72f && abs(dx) > abs(dy) * 1.4f) {
                        val moved = findKey(x, y)
                        if (moved != null && moved !== pressedBox) {
                            handler.removeCallbacks(longPressRunnable)
                            handler.removeCallbacks(repeatRunnable)
                            originBox = moved
                            pressedBox = moved
                            downX = x
                            downY = y
                            scheduleLongPress(moved)
                            showKeyPreviewFor(moved, KeyboardOverlayView.FlickDir.NONE)
                            invalidate()
                        }
                    }
                    return
                }
                GestureMode.FLICK_UP -> {
                    if (dy > -returnPx) {
                        gestureMode = GestureMode.NORMAL_KEY
                        showKeyPreviewFor(origin, KeyboardOverlayView.FlickDir.NONE)
                        invalidate()
                    }
                    return
                }
                GestureMode.FLICK_DOWN -> {
                    if (dy < returnPx) {
                        gestureMode = GestureMode.NORMAL_KEY
                        showKeyPreviewFor(origin, KeyboardOverlayView.FlickDir.NONE)
                        invalidate()
                    }
                    return
                }
                else -> return
            }
        }

        // 4. Fallback for other keys (Symbol/Numeric pages)
        if (gestureMode == GestureMode.NORMAL_KEY) {
            val moved = findKey(x, y)
            if (moved != null && moved !== pressedBox) {
                handler.removeCallbacks(longPressRunnable)
                handler.removeCallbacks(repeatRunnable)
                pressedBox = moved
                scheduleLongPress(moved)
                showKeyPreviewFor(moved, KeyboardOverlayView.FlickDir.NONE)
                invalidate()
            }
        }
    }

    private fun performSpaceCursorStep(direction: Int, fingerX: Float) {
        listener?.onSpaceCursorStep(direction)
        triggerTickHaptic()
        if (direction < 0) spaceLeftPulse = 1f else spaceRightPulse = 1f
        computeOverlayOffset()
        overlayView?.updateSpaceHud(overlayOffset[0] + fingerX, direction)
    }

    private fun performBackspaceStep(direction: Int, fingerX: Float): Boolean {
        val token = listener?.onBackspaceSwipeStep(direction)
        val isUndo = direction > 0
        computeOverlayOffset()
        if (token != null) {
            triggerTickHaptic()
            backspaceDirVisual = if (isUndo) 1f else -1f
            overlayView?.updateBackspaceRibbon(overlayOffset[0] + fingerX, isUndo, token)
            return true
        }
        overlayView?.updateBackspaceRibbon(overlayOffset[0] + fingerX, isUndo, null)
        return false
    }

    private fun updateSpaceEdgeGlide(x: Float) {
        val edgeZone = dp(EDGE_GLIDE_ZONE_DP)
        val desired = when {
            x <= edgeZone && x < downX - dp(10f) -> -1
            x >= width - edgeZone && x > downX + dp(10f) -> +1
            else -> 0
        }
        if (desired != spaceEdgeDir) {
            spaceEdgeDir = desired
            handler.removeCallbacks(edgeGlideRunnable)
            if (desired != 0) {
                handler.postDelayed(edgeGlideRunnable, SPACE_EDGE_GLIDE_INTERVAL_MS)
            }
        }
    }

    private fun updateBackspaceEdgeGlide(x: Float) {
        val edgeZone = dp(EDGE_GLIDE_ZONE_DP)
        val desired = when {
            x <= edgeZone && x < downX - dp(14f) -> -1
            x >= width - edgeZone && x > downX + dp(8f) -> +1
            else -> 0
        }
        if (desired != backspaceEdgeDir) {
            backspaceEdgeDir = desired
            handler.removeCallbacks(edgeGlideRunnable)
            if (desired != 0) {
                val delay = if (desired > 0) {
                    BACKSPACE_UNDO_EDGE_INTERVAL_MS
                } else {
                    BACKSPACE_DEL_EDGE_INTERVAL_MS
                }
                handler.postDelayed(edgeGlideRunnable, delay)
            }
        }
    }

    private fun commitCurrentKeyIfPending() {
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        handler.removeCallbacks(edgeGlideRunnable)
        spaceEdgeDir = 0
        backspaceEdgeDir = 0

        val mode = gestureMode
        val origin = originBox
        val box = pressedBox

        when (mode) {
            GestureMode.FLICK_UP -> {
                val action = origin?.spec?.swipeUpAction ?: origin?.spec?.action
                if (action != null) listener?.onKeyAction(action)
            }
            GestureMode.FLICK_DOWN -> {
                val action = origin?.spec?.swipeDownAction ?: origin?.spec?.action
                if (action != null) listener?.onKeyAction(action)
            }
            GestureMode.NORMAL_KEY -> {
                if (!longPressTriggered && box != null) {
                    listener?.onKeyAction(box.spec.action)
                }
            }
            GestureMode.SPACE_CURSOR -> {
                listener?.onSpaceCursorEnd()
                spaceTrackTarget = 0f
                overlayView?.hideSpaceHud()
                ensureAnimating()
            }
            GestureMode.SPACE_VOICE -> {
                val cancelled = spaceVoiceCancelArmed
                val locked = !cancelled && spaceVoiceLockArmed
                spaceVoiceCancelArmed = false
                spaceVoiceLockArmed = false
                listener?.onSpaceVoiceEnd(cancelled = cancelled, locked = locked)
            }
            GestureMode.BACKSPACE_HORIZONTAL -> {
                listener?.onBackspaceSwipeHorizontalEnd()
                backspaceTrackTarget = 0f
                overlayView?.hideBackspaceRibbon()
                ensureAnimating()
            }
            GestureMode.BACKSPACE_UP -> {
                if (backspaceUpArmed) {
                    triggerKeyDownHaptic()
                    listener?.onBackspaceSwipeUp()
                }
                overlayView?.hideBackspaceUpPill()
            }
            GestureMode.NONE -> {}
        }

        originBox = null
        pressedBox = null
        gestureMode = GestureMode.NONE
        activePointerId = MotionEvent.INVALID_POINTER_ID
        longPressTriggered = false
        backspaceUpArmed = false
        overlayView?.hideKeyBubble()
    }

    private fun finishKeyPress(cancelled: Boolean) {
        if (cancelled) {
            cancelActiveTouch()
        } else {
            commitCurrentKeyIfPending()
            invalidate()
        }
    }

    private fun cancelActiveTouch() {
        handler.removeCallbacks(longPressRunnable)
        handler.removeCallbacks(repeatRunnable)
        handler.removeCallbacks(edgeGlideRunnable)
        spaceEdgeDir = 0
        backspaceEdgeDir = 0

        if (gestureMode == GestureMode.SPACE_CURSOR) {
            listener?.onSpaceCursorEnd()
            spaceTrackTarget = 0f
            overlayView?.hideSpaceHud()
            ensureAnimating()
        } else if (gestureMode == GestureMode.SPACE_VOICE) {
            spaceVoiceCancelArmed = false
            spaceVoiceLockArmed = false
            listener?.onSpaceVoiceEnd(cancelled = true, locked = false)
        } else if (gestureMode == GestureMode.BACKSPACE_HORIZONTAL) {
            listener?.onBackspaceSwipeHorizontalEnd()
            backspaceTrackTarget = 0f
            overlayView?.hideBackspaceRibbon()
            ensureAnimating()
        } else if (gestureMode == GestureMode.BACKSPACE_UP) {
            overlayView?.hideBackspaceUpPill()
        }

        originBox = null
        pressedBox = null
        gestureMode = GestureMode.NONE
        activePointerId = MotionEvent.INVALID_POINTER_ID
        longPressTriggered = false
        backspaceUpArmed = false
        overlayView?.hideKeyBubble()
        invalidate()
    }

    private fun scheduleLongPress(box: KeyBox) {
        val delay = resolveLongPressDelayMs(box.spec, spaceVoiceLongPressDelayMs) ?: return
        handler.postDelayed(longPressRunnable, delay)
    }

    // ---- Zero-IPC Overlay Bridge ----

    private fun computeOverlayOffset() {
        val ov = overlayView
        if (ov == null) {
            overlayOffset[0] = 0f
            overlayOffset[1] = 0f
            return
        }
        val ovParent = ov.parent
        var ox = 0f
        var oy = 0f
        var v: View? = this
        while (v != null && v !== ovParent) {
            ox += v.left
            oy += v.top
            v = v.parent as? View
        }
        overlayOffset[0] = ox
        overlayOffset[1] = oy
    }

    private fun showKeyPreviewFor(box: KeyBox, flickDir: KeyboardOverlayView.FlickDir) {
        val ov = overlayView ?: return
        val allowBubble = previewEnabled || flickDir != KeyboardOverlayView.FlickDir.NONE
        if (!allowBubble || box.spec.style != KeyStyle.NORMAL) {
            ov.hideKeyBubble()
            return
        }
        val label = when (flickDir) {
            KeyboardOverlayView.FlickDir.UP ->
                box.spec.swipeUpLabel
                    ?: (box.spec.swipeUpAction as? KeyAction.SwipeSymbol)?.text
                    ?: box.spec.label
            KeyboardOverlayView.FlickDir.DOWN ->
                box.spec.swipeDownLabel
                    ?: (box.spec.swipeDownAction as? KeyAction.SwipeSymbol)?.text
                    ?: box.spec.label
            KeyboardOverlayView.FlickDir.NONE -> box.spec.label
        }
        computeOverlayOffset()
        ov.showKeyBubble(
            centerX = overlayOffset[0] + box.rect.centerX(),
            anchorTopY = overlayOffset[1] + box.rect.top,
            label = label,
            flickDir = flickDir,
        )
    }

    private fun showOverlaySpaceHud(spaceBox: KeyBox, fingerX: Float) {
        computeOverlayOffset()
        overlayView?.showSpaceHud(
            centerX = overlayOffset[0] + fingerX,
            anchorTopY = overlayOffset[1] + spaceBox.rect.top,
        )
    }

    private fun updateOverlaySpaceHudPosition(fingerX: Float) {
        computeOverlayOffset()
        overlayView?.updateSpaceHud(overlayOffset[0] + fingerX, 0)
    }

    private fun startOverlayBackspaceRibbon(bsBox: KeyBox, isPreedit: Boolean, initialIsUndo: Boolean) {
        computeOverlayOffset()
        overlayView?.startBackspaceRibbon(
            anchorX = overlayOffset[0] + bsBox.rect.centerX(),
            anchorTopY = overlayOffset[1] + bsBox.rect.top,
            isPreedit = isPreedit,
            initialIsUndo = initialIsUndo,
        )
    }

    private fun updateOverlayBackspacePosition(fingerX: Float) {
        computeOverlayOffset()
        overlayView?.updateBackspaceRibbon(overlayOffset[0] + fingerX, backspaceDirVisual > 0f, null)
    }

    private fun updateOverlayBackspaceUp(bsBox: KeyBox, armed: Boolean) {
        computeOverlayOffset()
        val label = if (isComposingProvider()) "清空编码" else "删至行首"
        overlayView?.showBackspaceUpPill(
            centerX = overlayOffset[0] + bsBox.rect.centerX(),
            anchorTopY = overlayOffset[1] + bsBox.rect.top,
            label = label,
            armed = armed,
        )
    }

    // ---- Low-Latency Haptic Feedback ----

    private fun triggerKeyDownHaptic() {
        if (!hapticEnabled) return
        val constant = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            HapticFeedbackConstants.KEYBOARD_PRESS
        } else {
            HapticFeedbackConstants.KEYBOARD_TAP
        }
        performHapticFeedback(constant)
    }

    private fun triggerTickHaptic() {
        if (!hapticEnabled) return
        val constant = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            HapticFeedbackConstants.TEXT_HANDLE_MOVE
        } else {
            HapticFeedbackConstants.CLOCK_TICK
        }
        performHapticFeedback(constant)
    }

    private fun triggerLongPressHaptic() {
        if (!hapticEnabled) return
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
    }

    override fun onDetachedFromWindow() {
        cancelActiveTouch()
        overlayView?.clearAllImmediate()
        super.onDetachedFromWindow()
    }

    private fun drawSpaceMicHint(canvas: Canvas, r: RectF, color: Int) {
        val cx = r.right - dp(14f)
        val cy = r.centerY()
        val micColor = withAlpha(color, 175)
        thumbPaint.color = micColor
        thumbPaint.style = Paint.Style.FILL
        val capW = dp(4.2f)
        val capH = dp(7.4f)
        scratchRect.set(cx - capW / 2f, cy - dp(5.2f), cx + capW / 2f, cy - dp(5.2f) + capH)
        canvas.drawRoundRect(scratchRect, capW / 2f, capW / 2f, thumbPaint)

        thumbPaint.style = Paint.Style.STROKE
        thumbPaint.strokeWidth = dp(1.25f)
        thumbPaint.strokeCap = Paint.Cap.ROUND
        val arcR = dp(4.4f)
        scratchRect.set(cx - arcR, cy - dp(2.4f), cx + arcR, cy + dp(3.6f))
        canvas.drawArc(scratchRect, 0f, 180f, false, thumbPaint)
        canvas.drawLine(cx, cy + dp(3.6f), cx, cy + dp(5.8f), thumbPaint)
        canvas.drawLine(cx - dp(2.3f), cy + dp(5.8f), cx + dp(2.3f), cy + dp(5.8f), thumbPaint)
        thumbPaint.style = Paint.Style.FILL
    }

    private fun findKey(x: Float, y: Float): KeyBox? {
        for (box in keyBoxes) {
            if (box.rect.contains(x, y)) return box
        }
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

    private fun damp(current: Float, target: Float, lambda: Float, dt: Float): Float {
        val factor = 1f - exp(-lambda * dt)
        return current + (target - current) * factor
    }

    private fun blendColor(from: Int, to: Int, ratio: Float): Int {
        val t = ratio.coerceIn(0f, 1f)
        val inv = 1f - t
        val a = (((from ushr 24) and 0xFF) * inv + ((to ushr 24) and 0xFF) * t).toInt()
        val r = (((from ushr 16) and 0xFF) * inv + ((to ushr 16) and 0xFF) * t).toInt()
        val g = (((from ushr 8) and 0xFF) * inv + ((to ushr 8) and 0xFF) * t).toInt()
        val b = ((from and 0xFF) * inv + (to and 0xFF) * t).toInt()
        return (a shl 24) or (r shl 16) or (g shl 8) or b
    }

    private fun withAlpha(color: Int, alpha: Int): Int {
        val baseAlpha = (color ushr 24) and 0xFF
        val combined = (baseAlpha * alpha / 255).coerceIn(0, 255)
        return (color and 0x00FFFFFF) or (combined shl 24)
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
        const val MIN_SPACE_VOICE_LONG_PRESS_MS = 200L
        const val MAX_SPACE_VOICE_LONG_PRESS_MS = 1000L
        const val DEFAULT_SPACE_VOICE_LONG_PRESS_MS = 450L
        private const val SPACE_VOICE_CANCEL_DP = 44f
        private const val SPACE_VOICE_LOCK_DP = 64f
        private const val REPEAT_INITIAL_DELAY_MS = 380L
        private const val REPEAT_INTERVAL_MS = 55L

        internal fun clampSpaceVoiceLongPressMs(rawMs: Long): Long =
            rawMs.coerceIn(MIN_SPACE_VOICE_LONG_PRESS_MS, MAX_SPACE_VOICE_LONG_PRESS_MS)

        internal fun resolveLongPressDelayMs(spec: KeySpec, spaceVoiceLongPressMs: Long): Long? = when {
            spec.repeatable -> REPEAT_INITIAL_DELAY_MS
            spec.action == KeyAction.Space && spec.longPressAction == KeyAction.StartVoice ->
                clampSpaceVoiceLongPressMs(spaceVoiceLongPressMs)
            spec.longPressAction != null -> LONG_PRESS_DELAY_MS
            else -> null
        }

        private const val FLICK_TRIGGER_DP = 18f
        private const val FLICK_RETURN_DP = 10f

        private const val SPACE_SWIPE_SLOP_DP = 10f
        private const val SPACE_STEP_DP = 12f
        private const val SPACE_EDGE_GLIDE_INTERVAL_MS = 95L

        private const val BACKSPACE_LEFT_SLOP_DP = 14f
        private const val BACKSPACE_RIGHT_SLOP_DP = 10f
        private const val BACKSPACE_LEFT_STEP_DP = 18f
        private const val BACKSPACE_RIGHT_STEP_DP = 14f
        private const val BACKSPACE_UP_SLOP_DP = 16f
        private const val BACKSPACE_UP_ARM_DP = 28f
        private const val BACKSPACE_DEL_EDGE_INTERVAL_MS = 85L
        private const val BACKSPACE_UNDO_EDGE_INTERVAL_MS = 110L

        private const val EDGE_GLIDE_ZONE_DP = 8f
    }
}
