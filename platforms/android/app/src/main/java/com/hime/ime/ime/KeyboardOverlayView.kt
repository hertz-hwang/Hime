package com.hime.ime.ime

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.SystemClock
import android.util.TypedValue
import android.view.View
import kotlin.math.abs
import kotlin.math.exp

/**
 * Zero-IPC, refresh-rate-independent (60/90/120Hz) Canvas overlay drawn inside
 * the same IME window on top of `CandidateStripView` and `HimeKeyboardView`.
 *
 * Replaces Android's `PopupWindow` (which performs synchronous WindowManager
 * Binder IPC and allocates drawables on every key down) and renders:
 * 1. Floating key-press preview bubbles (morphing smoothly for Up/Down flicks)
 * 2. Silky Spacebar cursor-glide HUD with directional pulse & step counter
 * 3. Silky Backspace swipe delete/undo animated token ribbon & swipe-up badge
 */
class KeyboardOverlayView(context: Context) : View(context) {
    enum class FlickDir { NONE, UP, DOWN }

    private var darkMode: Boolean = false
    private var lastFrameMs: Long = 0L
    private var animating: Boolean = false

    // ---- 1. Key / Flick Preview Bubble ----
    private var bubbleVisible: Boolean = false
    private var bubbleAlpha: Float = 0f
    private var bubbleScale: Float = 0.86f
    private var bubbleX: Float = 0f
    private var bubbleTargetX: Float = 0f
    private var bubbleBottomY: Float = 0f
    private var bubbleLabel: String = ""
    private var bubbleFlickDir: FlickDir = FlickDir.NONE

    // ---- 2. Spacebar Cursor Glide HUD ----
    private var spaceHudVisible: Boolean = false
    private var spaceHudAlpha: Float = 0f
    private var spaceHudX: Float = 0f
    private var spaceHudTargetX: Float = 0f
    private var spaceHudBottomY: Float = 0f
    private var spaceHudSteps: Int = 0
    private var spaceHudLeftPulse: Float = 0f
    private var spaceHudRightPulse: Float = 0f

    // ---- 3. Backspace Swipe Delete / Undo Ribbon ----
    private var bsRibbonVisible: Boolean = false
    private var bsRibbonAlpha: Float = 0f
    private var bsRibbonX: Float = 0f
    private var bsRibbonTargetX: Float = 0f
    private var bsRibbonBottomY: Float = 0f
    private var bsRibbonIsUndo: Boolean = false
    private var bsRibbonIsPreedit: Boolean = false
    private var bsRibbonSlidePx: Float = 0f
    private val bsTokens = ArrayDeque<String>(14)
    private var bsLastRestored: String = ""

    // ---- 4. Backspace Swipe-Up Action Pill ----
    private var bsUpVisible: Boolean = false
    private var bsUpAlpha: Float = 0f
    private var bsUpX: Float = 0f
    private var bsUpBottomY: Float = 0f
    private var bsUpLabel: String = ""
    private var bsUpArmed: Boolean = false

    // Reusable Paints & RectF (zero allocations in onDraw)
    private val shadowPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
    }
    private val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
    }
    private val subTextPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
    }
    private val rect = RectF()

    init {
        isClickable = false
        isFocusable = false
    }

    fun applyTheme(isDark: Boolean) {
        if (darkMode == isDark) return
        darkMode = isDark
        invalidate()
    }

    // ---- Public update APIs (coordinates in overlay space) ----

    fun showKeyBubble(
        centerX: Float,
        anchorTopY: Float,
        label: String,
        flickDir: FlickDir,
    ) {
        val wasHidden = !bubbleVisible && bubbleAlpha < 0.05f
        bubbleVisible = true
        bubbleTargetX = centerX
        if (wasHidden) {
            bubbleX = centerX
            bubbleScale = 0.86f
        }
        bubbleBottomY = anchorTopY - dp(6f)
        bubbleLabel = label
        bubbleFlickDir = flickDir
        ensureAnimating()
    }

    fun hideKeyBubble() {
        if (!bubbleVisible) return
        bubbleVisible = false
        ensureAnimating()
    }

    fun showSpaceHud(centerX: Float, anchorTopY: Float) {
        val wasHidden = !spaceHudVisible && spaceHudAlpha < 0.05f
        spaceHudVisible = true
        spaceHudTargetX = centerX
        if (wasHidden) {
            spaceHudX = centerX
            spaceHudSteps = 0
            spaceHudLeftPulse = 0f
            spaceHudRightPulse = 0f
        }
        spaceHudBottomY = anchorTopY - dp(10f)
        ensureAnimating()
    }

    fun updateSpaceHud(fingerX: Float, stepDelta: Int) {
        spaceHudVisible = true
        spaceHudTargetX = fingerX
        if (stepDelta < 0) {
            spaceHudSteps += stepDelta
            spaceHudLeftPulse = 1f
        } else if (stepDelta > 0) {
            spaceHudSteps += stepDelta
            spaceHudRightPulse = 1f
        }
        ensureAnimating()
    }

    fun hideSpaceHud() {
        if (!spaceHudVisible) return
        spaceHudVisible = false
        ensureAnimating()
    }

    fun startBackspaceRibbon(
        anchorX: Float,
        anchorTopY: Float,
        isPreedit: Boolean,
        initialIsUndo: Boolean = false,
    ) {
        bsRibbonVisible = true
        bsRibbonX = anchorX
        bsRibbonTargetX = anchorX
        bsRibbonBottomY = anchorTopY - dp(12f)
        bsRibbonIsPreedit = isPreedit
        bsRibbonIsUndo = initialIsUndo
        bsRibbonSlidePx = 0f
        bsTokens.clear()
        bsLastRestored = ""
        ensureAnimating()
    }

    fun updateBackspaceRibbon(
        fingerX: Float,
        isUndo: Boolean,
        token: String?,
    ) {
        bsRibbonVisible = true
        bsRibbonTargetX = fingerX
        bsRibbonIsUndo = isUndo
        if (!token.isNullOrEmpty()) {
            if (isUndo) {
                bsLastRestored = token
                if (bsTokens.isNotEmpty()) {
                    bsTokens.removeLast()
                }
                bsRibbonSlidePx = -dp(14f)
            } else {
                if (bsTokens.size >= 10) bsTokens.removeFirst()
                bsTokens.addLast(token)
                bsLastRestored = ""
                bsRibbonSlidePx = dp(14f)
            }
        }
        ensureAnimating()
    }

    fun hideBackspaceRibbon() {
        if (!bsRibbonVisible) return
        bsRibbonVisible = false
        ensureAnimating()
    }

    fun showBackspaceUpPill(centerX: Float, anchorTopY: Float, label: String, armed: Boolean) {
        bsUpVisible = true
        bsUpX = centerX
        bsUpBottomY = anchorTopY - dp(10f)
        bsUpLabel = label
        bsUpArmed = armed
        ensureAnimating()
    }

    fun hideBackspaceUpPill() {
        if (!bsUpVisible) return
        bsUpVisible = false
        ensureAnimating()
    }

    fun clearAllImmediate() {
        bubbleVisible = false
        bubbleAlpha = 0f
        spaceHudVisible = false
        spaceHudAlpha = 0f
        bsRibbonVisible = false
        bsRibbonAlpha = 0f
        bsUpVisible = false
        bsUpAlpha = 0f
        bsTokens.clear()
        animating = false
        invalidate()
    }

    // ---- Frame Animation & Rendering ----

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

        // 1. Update & draw Key Preview Bubble
        val targetBubbleAlpha = if (bubbleVisible) 1f else 0f
        val targetBubbleScale = if (bubbleVisible) 1f else 0.90f
        val bubbleRate = if (bubbleVisible) 34f else 22f
        bubbleAlpha = damp(bubbleAlpha, targetBubbleAlpha, bubbleRate, dt)
        bubbleScale = damp(bubbleScale, targetBubbleScale, 28f, dt)
        bubbleX = damp(bubbleX, bubbleTargetX, 34f, dt)
        if (bubbleAlpha > 0.01f) {
            drawKeyBubble(canvas)
            if (abs(bubbleAlpha - targetBubbleAlpha) > 0.008f ||
                abs(bubbleScale - targetBubbleScale) > 0.004f ||
                abs(bubbleX - bubbleTargetX) > 0.5f
            ) {
                needsMoreFrames = true
            }
        } else {
            bubbleAlpha = 0f
        }

        // 2. Update & draw Spacebar Cursor HUD
        val targetSpaceAlpha = if (spaceHudVisible) 1f else 0f
        spaceHudAlpha = damp(spaceHudAlpha, targetSpaceAlpha, if (spaceHudVisible) 24f else 16f, dt)
        spaceHudX = damp(spaceHudX, spaceHudTargetX, 22f, dt)
        spaceHudLeftPulse = damp(spaceHudLeftPulse, 0f, 12f, dt)
        spaceHudRightPulse = damp(spaceHudRightPulse, 0f, 12f, dt)
        if (spaceHudAlpha > 0.01f) {
            drawSpaceHud(canvas)
            if (abs(spaceHudAlpha - targetSpaceAlpha) > 0.008f ||
                abs(spaceHudX - spaceHudTargetX) > 0.5f ||
                spaceHudLeftPulse > 0.01f ||
                spaceHudRightPulse > 0.01f
            ) {
                needsMoreFrames = true
            }
        } else {
            spaceHudAlpha = 0f
        }

        // 3. Update & draw Backspace Swipe Ribbon
        val targetBsAlpha = if (bsRibbonVisible) 1f else 0f
        bsRibbonAlpha = damp(bsRibbonAlpha, targetBsAlpha, if (bsRibbonVisible) 24f else 14f, dt)
        bsRibbonX = damp(bsRibbonX, bsRibbonTargetX, 20f, dt)
        bsRibbonSlidePx = damp(bsRibbonSlidePx, 0f, 18f, dt)
        if (bsRibbonAlpha > 0.01f) {
            drawBackspaceRibbon(canvas)
            if (abs(bsRibbonAlpha - targetBsAlpha) > 0.008f ||
                abs(bsRibbonX - bsRibbonTargetX) > 0.5f ||
                abs(bsRibbonSlidePx) > 0.4f
            ) {
                needsMoreFrames = true
            }
        } else {
            bsRibbonAlpha = 0f
        }

        // 4. Update & draw Backspace Swipe-Up Badge
        val targetUpAlpha = if (bsUpVisible) 1f else 0f
        bsUpAlpha = damp(bsUpAlpha, targetUpAlpha, 26f, dt)
        if (bsUpAlpha > 0.01f) {
            drawBackspaceUpPill(canvas)
            if (abs(bsUpAlpha - targetUpAlpha) > 0.008f) {
                needsMoreFrames = true
            }
        } else {
            bsUpAlpha = 0f
        }

        animating = needsMoreFrames
        if (needsMoreFrames) {
            postInvalidateOnAnimation()
        }
    }

    private fun drawKeyBubble(canvas: Canvas) {
        val isFlick = bubbleFlickDir != FlickDir.NONE
        val bubbleW = if (bubbleLabel.length >= 2) dp(60f) else dp(52f)
        val bubbleH = dp(56f)
        val pad = dp(6f)
        val cx = bubbleX.coerceIn(pad + bubbleW / 2f, (width - pad - bubbleW / 2f).coerceAtLeast(pad + bubbleW / 2f))
        val bottom = bubbleBottomY.coerceAtLeast(bubbleH + dp(4f))
        val top = bottom - bubbleH
        val cy = (top + bottom) / 2f

        val alphaInt = (bubbleAlpha * 255f).toInt().coerceIn(0, 255)
        val accent = if (darkMode) 0xFF17A99A.toInt() else 0xFF0E8078.toInt()
        val fill = when {
            isFlick -> accent
            darkMode -> 0xFF344242.toInt()
            else -> 0xFFFFFFFF.toInt()
        }
        val fg = when {
            isFlick -> 0xFFFFFFFF.toInt()
            darkMode -> 0xFFFFFFFF.toInt()
            else -> accent
        }

        canvas.save()
        canvas.scale(bubbleScale, bubbleScale, cx, bottom)

        rect.set(cx - bubbleW / 2f, top, cx + bubbleW / 2f, bottom)
        val radius = dp(11f)

        shadowPaint.color = withAlpha(0x38000000, alphaInt)
        canvas.drawRoundRect(
            rect.left,
            rect.top + dp(2.5f),
            rect.right,
            rect.bottom + dp(2.5f),
            radius,
            radius,
            shadowPaint,
        )

        fillPaint.color = withAlpha(fill, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, fillPaint)

        strokePaint.strokeWidth = dp(1.2f)
        strokePaint.color = withAlpha(accent, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, strokePaint)

        if (isFlick) {
            subTextPaint.color = withAlpha(0xDDFFFFFF.toInt(), alphaInt)
            subTextPaint.textSize = sp(10f)
            subTextPaint.typeface = Typeface.DEFAULT_BOLD
            val arrow = if (bubbleFlickDir == FlickDir.UP) "↑" else "↓"
            canvas.drawText(arrow, cx, top + dp(13f), subTextPaint)
        }

        textPaint.color = withAlpha(fg, alphaInt)
        textPaint.typeface = Typeface.DEFAULT_BOLD
        textPaint.textSize = when {
            bubbleLabel.length >= 3 -> sp(16f)
            bubbleLabel.length == 2 -> sp(20f)
            else -> sp(24f)
        }
        val fm = textPaint.fontMetrics
        val textY = cy - (fm.ascent + fm.descent) / 2f + if (isFlick) dp(4f) else 0f
        canvas.drawText(bubbleLabel, cx, textY, textPaint)

        canvas.restore()
    }

    private fun drawSpaceHud(canvas: Canvas) {
        val alphaInt = (spaceHudAlpha * 255f).toInt().coerceIn(0, 255)
        val stepText = when {
            spaceHudSteps < 0 -> "← ${-spaceHudSteps}"
            spaceHudSteps > 0 -> "${spaceHudSteps} →"
            else -> "光标定位"
        }
        textPaint.typeface = Typeface.DEFAULT_BOLD
        textPaint.textSize = sp(13.5f)
        val labelW = textPaint.measureText(stepText)
        val pillW = (labelW + dp(56f)).coerceAtLeast(dp(116f))
        val pillH = dp(34f)
        val margin = dp(12f)
        val cx = spaceHudX.coerceIn(margin + pillW / 2f, (width - margin - pillW / 2f).coerceAtLeast(margin + pillW / 2f))
        val bottom = spaceHudBottomY.coerceAtLeast(pillH + dp(4f))
        val top = bottom - pillH
        val cy = (top + bottom) / 2f

        val bg = if (darkMode) 0xFF1F2B2B.toInt() else 0xFFFFFFFF.toInt()
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val fg = if (darkMode) 0xFFF1F5F5.toInt() else 0xFF15201F.toInt()
        val muted = if (darkMode) 0xFF7B9492.toInt() else 0xFF6B807E.toInt()

        rect.set(cx - pillW / 2f, top, cx + pillW / 2f, bottom)
        val radius = pillH / 2f

        shadowPaint.color = withAlpha(0x30000000, alphaInt)
        canvas.drawRoundRect(rect.left, rect.top + dp(2f), rect.right, rect.bottom + dp(2f), radius, radius, shadowPaint)

        fillPaint.color = withAlpha(bg, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, fillPaint)

        strokePaint.strokeWidth = dp(1.2f)
        strokePaint.color = withAlpha(accent, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, strokePaint)

        // Left chevron with directional pulse
        subTextPaint.typeface = Typeface.DEFAULT_BOLD
        subTextPaint.textSize = sp(16f + spaceHudLeftPulse * 3f)
        subTextPaint.color = withAlpha(if (spaceHudLeftPulse > 0.1f) accent else muted, alphaInt)
        val cfm = subTextPaint.fontMetrics
        val chevronY = cy - (cfm.ascent + cfm.descent) / 2f
        canvas.drawText("‹", rect.left + dp(16f) - spaceHudLeftPulse * dp(3f), chevronY, subTextPaint)

        // Right chevron with directional pulse
        subTextPaint.textSize = sp(16f + spaceHudRightPulse * 3f)
        subTextPaint.color = withAlpha(if (spaceHudRightPulse > 0.1f) accent else muted, alphaInt)
        canvas.drawText("›", rect.right - dp(16f) + spaceHudRightPulse * dp(3f), chevronY, subTextPaint)

        // Center text
        textPaint.color = withAlpha(fg, alphaInt)
        val fm = textPaint.fontMetrics
        canvas.drawText(stepText, cx, cy - (fm.ascent + fm.descent) / 2f, textPaint)
    }

    private fun drawBackspaceRibbon(canvas: Canvas) {
        val alphaInt = (bsRibbonAlpha * 255f).toInt().coerceIn(0, 255)
        val modePrefix = when {
            bsRibbonIsUndo && bsRibbonIsPreedit -> "恢复编码 →"
            bsRibbonIsUndo -> "撤销删除 →"
            bsRibbonIsPreedit -> "← 逐码删除"
            else -> "← 逐字删除"
        }
        val previewContent = if (bsRibbonIsUndo) {
            bsLastRestored
        } else {
            // Show deleted characters in visual reading order (left-to-right of deleted chunk)
            bsTokens.reversed().joinToString("")
        }
        val fullText = if (previewContent.isNotEmpty()) {
            "$modePrefix · $previewContent"
        } else {
            modePrefix
        }

        textPaint.typeface = Typeface.DEFAULT_BOLD
        textPaint.textSize = sp(13.5f)
        val maxW = (width - dp(24f)).coerceAtLeast(dp(120f))
        val textW = textPaint.measureText(fullText).coerceAtMost(maxW - dp(28f))
        val pillW = (textW + dp(28f)).coerceIn(dp(110f), maxW)
        val pillH = dp(36f)
        val margin = dp(12f)
        val cx = bsRibbonX.coerceIn(margin + pillW / 2f, (width - margin - pillW / 2f).coerceAtLeast(margin + pillW / 2f))
        val bottom = bsRibbonBottomY.coerceAtLeast(pillH + dp(4f))
        val top = bottom - pillH
        val cy = (top + bottom) / 2f

        val tint = if (bsRibbonIsUndo) {
            if (darkMode) 0xFF17A99A.toInt() else 0xFF0E8078.toInt()
        } else {
            if (darkMode) 0xFFE06C5A.toInt() else 0xFFD14B3A.toInt()
        }
        val bg = if (darkMode) 0xFF202929.toInt() else 0xFFFFFFFF.toInt()
        val fg = if (darkMode) 0xFFF2F6F6.toInt() else 0xFF182221.toInt()

        rect.set(cx - pillW / 2f, top, cx + pillW / 2f, bottom)
        val radius = pillH / 2f

        shadowPaint.color = withAlpha(0x32000000, alphaInt)
        canvas.drawRoundRect(rect.left, rect.top + dp(2f), rect.right, rect.bottom + dp(2f), radius, radius, shadowPaint)

        fillPaint.color = withAlpha(bg, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, fillPaint)

        strokePaint.strokeWidth = dp(1.4f)
        strokePaint.color = withAlpha(tint, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, strokePaint)

        canvas.save()
        canvas.clipRect(rect.left + dp(10f), rect.top, rect.right - dp(10f), rect.bottom)
        textPaint.color = withAlpha(fg, alphaInt)
        val fm = textPaint.fontMetrics
        canvas.drawText(fullText, cx + bsRibbonSlidePx, cy - (fm.ascent + fm.descent) / 2f, textPaint)
        canvas.restore()
    }

    private fun drawBackspaceUpPill(canvas: Canvas) {
        val alphaInt = (bsUpAlpha * 255f).toInt().coerceIn(0, 255)
        val label = "↑ $bsUpLabel"
        textPaint.typeface = Typeface.DEFAULT_BOLD
        textPaint.textSize = sp(13.5f)
        val pillW = (textPaint.measureText(label) + dp(28f)).coerceAtLeast(dp(96f))
        val pillH = dp(34f)
        val margin = dp(10f)
        val cx = bsUpX.coerceIn(margin + pillW / 2f, (width - margin - pillW / 2f).coerceAtLeast(margin + pillW / 2f))
        val bottom = bsUpBottomY.coerceAtLeast(pillH + dp(4f))
        val top = bottom - pillH
        val cy = (top + bottom) / 2f

        val armedBg = if (darkMode) 0xFFD9534F.toInt() else 0xFFCC3F35.toInt()
        val idleBg = if (darkMode) 0xFF283232.toInt() else 0xFFFFFFFF.toInt()
        val fill = if (bsUpArmed) armedBg else idleBg
        val fg = if (bsUpArmed) 0xFFFFFFFF.toInt() else if (darkMode) 0xFFDCE4E4.toInt() else 0xFF253230.toInt()

        rect.set(cx - pillW / 2f, top, cx + pillW / 2f, bottom)
        val radius = pillH / 2f

        shadowPaint.color = withAlpha(0x30000000, alphaInt)
        canvas.drawRoundRect(rect.left, rect.top + dp(2f), rect.right, rect.bottom + dp(2f), radius, radius, shadowPaint)

        fillPaint.color = withAlpha(fill, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, fillPaint)

        strokePaint.strokeWidth = dp(1.2f)
        strokePaint.color = withAlpha(armedBg, alphaInt)
        canvas.drawRoundRect(rect, radius, radius, strokePaint)

        textPaint.color = withAlpha(fg, alphaInt)
        val fm = textPaint.fontMetrics
        canvas.drawText(label, cx, cy - (fm.ascent + fm.descent) / 2f, textPaint)
    }

    private fun damp(current: Float, target: Float, lambda: Float, dt: Float): Float {
        val factor = 1f - exp(-lambda * dt)
        return current + (target - current) * factor
    }

    private fun withAlpha(color: Int, alpha: Int): Int {
        val baseAlpha = (color ushr 24) and 0xFF
        val combined = (baseAlpha * alpha / 255).coerceIn(0, 255)
        return (color and 0x00FFFFFF) or (combined shl 24)
    }

    private fun dp(value: Float): Float = value * resources.displayMetrics.density
    private fun sp(value: Float): Float =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value, resources.displayMetrics)
}
