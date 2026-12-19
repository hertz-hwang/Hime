package com.hime.ime.ime

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RadialGradient
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.SystemClock
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import com.hime.ime.voice.VoiceHudFrame
import com.hime.ime.voice.VoiceLiveStatus
import com.hime.ime.voice.VoiceManager
import com.hime.ime.voice.VoiceUiState
import kotlin.math.min

/**
 * In-keyboard voice dictation overlay driven by Rust's 240 Hz WaveMatrix HUD
 * simulator (`NativeEngine.voiceHudStep`).
 *
 * Touch pass-through rule: while the user is actively holding Spacebar
 * (`holding == true`), [onTouchEvent] returns `false` so `HimeKeyboardView`
 * beneath keeps receiving `ACTION_MOVE` (slide up to cancel / right to lock)
 * and `ACTION_UP` (release to transcribe). As soon as recording is locked
 * hands-free, transcribing, or requesting mic permission, this panel consumes
 * touches so the user can tap 「取消」「完成」「前往开启权限」 directly.
 */
class VoicePanelView(context: Context) : LinearLayout(context) {
    interface Listener {
        fun onVoiceFinish()
        fun onVoiceCancel()
        fun onVoiceLock()
        fun onVoiceOpenSettings()
        fun onVoiceRequestPermission()
    }

    var listener: Listener? = null

    private var darkMode: Boolean = false
    private var passThroughTouch: Boolean = false

    private val topBar = LinearLayout(context)
    private val modelBadge = TextView(context)
    private val settingsBtn = TextView(context)

    private val waveCanvas = VoiceWaveMatrixCanvasView(context)
    private val transcriptView = TextView(context)
    private val hintView = TextView(context)

    private val actionsRow = LinearLayout(context)
    private val cancelBtn = TextView(context)
    private val primaryBtn = TextView(context)

    init {
        orientation = VERTICAL
        gravity = Gravity.CENTER_HORIZONTAL
        setPadding(dp(14), dp(10), dp(14), dp(12))
        visibility = GONE

        topBar.orientation = HORIZONTAL
        topBar.gravity = Gravity.CENTER_VERTICAL
        topBar.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)

        modelBadge.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
        modelBadge.includeFontPadding = false
        modelBadge.setPadding(dp(9), dp(3), dp(9), dp(3))
        modelBadge.maxLines = 1
        modelBadge.ellipsize = TextUtils.TruncateAt.END
        modelBadge.layoutParams = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT)

        val spacer = View(context).apply {
            layoutParams = LayoutParams(0, 1, 1f)
        }

        settingsBtn.text = "语音设置"
        settingsBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        settingsBtn.includeFontPadding = false
        settingsBtn.setPadding(dp(8), dp(4), dp(8), dp(4))
        settingsBtn.setOnClickListener { listener?.onVoiceOpenSettings() }

        topBar.addView(modelBadge)
        topBar.addView(spacer)
        topBar.addView(settingsBtn)

        waveCanvas.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, 0, 1f).apply {
            topMargin = dp(6)
            bottomMargin = dp(4)
        }

        transcriptView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        transcriptView.gravity = Gravity.CENTER
        transcriptView.maxLines = 2
        transcriptView.ellipsize = TextUtils.TruncateAt.START
        transcriptView.visibility = GONE
        transcriptView.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply {
            bottomMargin = dp(4)
        }

        hintView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        hintView.gravity = Gravity.CENTER
        hintView.maxLines = 2
        hintView.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT).apply {
            bottomMargin = dp(8)
        }

        actionsRow.orientation = HORIZONTAL
        actionsRow.gravity = Gravity.CENTER
        actionsRow.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)

        cancelBtn.text = "取消"
        cancelBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
        cancelBtn.typeface = Typeface.DEFAULT_BOLD
        cancelBtn.gravity = Gravity.CENTER
        cancelBtn.setPadding(dp(22), dp(8), dp(22), dp(8))
        cancelBtn.layoutParams = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT).apply {
            marginEnd = dp(12)
        }
        cancelBtn.setOnClickListener { listener?.onVoiceCancel() }

        primaryBtn.text = "完成"
        primaryBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13.5f)
        primaryBtn.typeface = Typeface.DEFAULT_BOLD
        primaryBtn.gravity = Gravity.CENTER
        primaryBtn.setPadding(dp(26), dp(8), dp(26), dp(8))
        primaryBtn.layoutParams = LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT)

        actionsRow.addView(cancelBtn)
        actionsRow.addView(primaryBtn)

        addView(topBar)
        addView(waveCanvas)
        addView(transcriptView)
        addView(hintView)
        addView(actionsRow)

        applyTheme(false)
    }

    override fun onInterceptTouchEvent(ev: MotionEvent?): Boolean {
        return if (passThroughTouch) false else super.onInterceptTouchEvent(ev)
    }

    override fun onTouchEvent(event: MotionEvent?): Boolean {
        return if (passThroughTouch) false else true
    }

    fun applyTheme(isDark: Boolean) {
        darkMode = isDark
        val bg = if (isDark) 0xF5141919.toInt() else 0xF5E7EEED.toInt()
        val fg = if (isDark) 0xFFF1F5F5.toInt() else 0xFF15201F.toInt()
        val muted = if (isDark) 0xFF93A8A6.toInt() else 0xFF566B69.toInt()
        val accent = if (isDark) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val badgeBg = if (isDark) 0xFF222D2D.toInt() else 0xFFFFFFFF.toInt()

        setBackgroundColor(bg)
        modelBadge.setTextColor(accent)
        modelBadge.background = GradientDrawable().apply {
            cornerRadius = dp(12).toFloat()
            setColor(badgeBg)
        }
        settingsBtn.setTextColor(muted)
        transcriptView.setTextColor(fg)
        hintView.setTextColor(muted)
        cancelBtn.setTextColor(fg)
        cancelBtn.background = GradientDrawable().apply {
            cornerRadius = dp(18).toFloat()
            setColor(badgeBg)
        }
        primaryBtn.setTextColor(Color.WHITE)
        primaryBtn.background = GradientDrawable().apply {
            cornerRadius = dp(18).toFloat()
            setColor(accent)
        }
        waveCanvas.setDarkMode(isDark)
    }

    fun render(state: VoiceUiState) {
        val status = state.liveStatus
        val shouldShow = status !is VoiceLiveStatus.Idle
        if (!shouldShow) {
            passThroughTouch = false
            waveCanvas.setRunning(false)
            visibility = GONE
            return
        }

        visibility = VISIBLE
        modelBadge.text = when (status) {
            is VoiceLiveStatus.NeedsModel -> "未下载语音模型"
            is VoiceLiveStatus.NeedsPermission -> "需要麦克风权限"
            else -> state.activeModelLabel.ifBlank { "语音输入" }
        }

        val muted = if (darkMode) 0xFF93A8A6.toInt() else 0xFF566B69.toInt()
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val coral = if (darkMode) 0xFFF87171.toInt() else 0xFFD93829.toInt()

        val partial = state.liveTranscript.trim()
        if (partial.isNotEmpty() && state.settings.liveTextPreview) {
            transcriptView.visibility = VISIBLE
            transcriptView.text = partial
        } else {
            transcriptView.visibility = GONE
        }

        when (status) {
            is VoiceLiveStatus.Recording -> {
                passThroughTouch = status.holding
                waveCanvas.visibility = VISIBLE
                waveCanvas.setAlertTint(status.cancelArmed)
                waveCanvas.setRunning(true)
                settingsBtn.visibility = if (status.holding) INVISIBLE else VISIBLE

                if (status.holding) {
                    actionsRow.visibility = GONE
                    when {
                        status.cancelArmed -> {
                            hintView.text = "松手取消本次语音输入"
                            hintView.setTextColor(coral)
                        }
                        status.lockArmed -> {
                            hintView.text = "松手锁定免提继续说话"
                            hintView.setTextColor(accent)
                        }
                        else -> {
                            hintView.text = "正在聆听 · 松手转写 · 上滑取消 · 右滑锁定"
                            hintView.setTextColor(muted)
                        }
                    }
                } else {
                    hintView.text = "免提录音中 · 说完请点击「完成」"
                    hintView.setTextColor(accent)
                    actionsRow.visibility = VISIBLE
                    cancelBtn.visibility = VISIBLE
                    cancelBtn.text = "取消"
                    primaryBtn.visibility = VISIBLE
                    primaryBtn.text = "完成"
                    primaryBtn.setOnClickListener { listener?.onVoiceFinish() }
                }
            }

            is VoiceLiveStatus.Transcribing -> {
                passThroughTouch = false
                waveCanvas.visibility = VISIBLE
                waveCanvas.setAlertTint(false)
                waveCanvas.setRunning(true)
                settingsBtn.visibility = INVISIBLE
                hintView.text = "正在转写语音…"
                hintView.setTextColor(accent)
                actionsRow.visibility = VISIBLE
                cancelBtn.visibility = VISIBLE
                cancelBtn.text = "取消转写"
                primaryBtn.visibility = GONE
            }

            is VoiceLiveStatus.NeedsPermission -> {
                passThroughTouch = false
                waveCanvas.visibility = GONE
                waveCanvas.setRunning(false)
                settingsBtn.visibility = VISIBLE
                hintView.text = "需要麦克风权限才能使用长按空格语音输入"
                hintView.setTextColor(coral)
                actionsRow.visibility = VISIBLE
                cancelBtn.visibility = VISIBLE
                cancelBtn.text = "返回键盘"
                primaryBtn.visibility = VISIBLE
                primaryBtn.text = "授予麦克风权限"
                primaryBtn.setOnClickListener { listener?.onVoiceRequestPermission() }
            }

            is VoiceLiveStatus.NeedsModel -> {
                passThroughTouch = false
                waveCanvas.visibility = GONE
                waveCanvas.setRunning(false)
                settingsBtn.visibility = VISIBLE
                hintView.text = "首次使用请先从魔搭社区下载离线语音模型，或在语音设置中添加 OpenAI API / 选用系统语音"
                hintView.setTextColor(muted)
                actionsRow.visibility = VISIBLE
                cancelBtn.visibility = VISIBLE
                cancelBtn.text = "返回键盘"
                primaryBtn.visibility = VISIBLE
                primaryBtn.text = "去下载模型"
                primaryBtn.setOnClickListener { listener?.onVoiceOpenSettings() }
            }

            is VoiceLiveStatus.Error -> {
                passThroughTouch = false
                waveCanvas.visibility = VISIBLE
                waveCanvas.setAlertTint(true)
                waveCanvas.setRunning(true)
                settingsBtn.visibility = VISIBLE
                hintView.text = status.message
                hintView.setTextColor(coral)
                actionsRow.visibility = VISIBLE
                cancelBtn.visibility = VISIBLE
                cancelBtn.text = "返回键盘"
                primaryBtn.visibility = VISIBLE
                primaryBtn.text = "语音设置"
                primaryBtn.setOnClickListener { listener?.onVoiceOpenSettings() }
            }

            VoiceLiveStatus.Idle -> {}
        }
    }

    override fun onDetachedFromWindow() {
        waveCanvas.setRunning(false)
        super.onDetachedFromWindow()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}

/**
 * High-refresh-rate (60/90/120Hz) Canvas rendering the 43×9 WaveMatrix dots
 * stepped directly by Rust (`VoiceManager.stepHud`).
 */
private class VoiceWaveMatrixCanvasView(context: Context) : View(context) {
    private var darkMode: Boolean = false
    private var alertTint: Boolean = false
    private var running: Boolean = false
    private var lastFrameMs: Long = 0L
    private var lastFrame: VoiceHudFrame? = null

    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val glowPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val capsuleRect = RectF()

    fun setDarkMode(dark: Boolean) {
        darkMode = dark
        invalidate()
    }

    fun setAlertTint(alert: Boolean) {
        if (alertTint != alert) {
            alertTint = alert
            invalidate()
        }
    }

    fun setRunning(active: Boolean) {
        if (running == active) return
        running = active
        lastFrameMs = SystemClock.uptimeMillis()
        if (active) {
            postInvalidateOnAnimation()
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val now = SystemClock.uptimeMillis()
        val dt = if (lastFrameMs == 0L) 0.016f else ((now - lastFrameMs).coerceIn(1L, 50L) / 1000f)
        lastFrameMs = now

        val frame = if (running) VoiceManager.stepHud(dt) ?: lastFrame else lastFrame
        lastFrame = frame

        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 4f || h <= 4f) return

        val density = resources.displayMetrics.density
        val capW = min(w - 16f * density, 260f * density)
        val capH = min(h - 8f * density, 62f * density).coerceAtLeast(36f * density)
        val left = (w - capW) / 2f
        val top = (h - capH) / 2f
        capsuleRect.set(left, top, left + capW, top + capH)
        val corner = capH / 2f

        pillPaint.color = if (darkMode) 0xFF0E1414.toInt() else 0xFF162120.toInt()
        canvas.drawRoundRect(capsuleRect, corner, corner, pillPaint)

        borderPaint.strokeWidth = 1f * density
        borderPaint.color = when {
            alertTint -> 0xAAEF4444.toInt()
            frame?.phase == "processing" -> 0x8838BDF8.toInt()
            else -> 0x552CC5B4.toInt()
        }
        canvas.drawRoundRect(capsuleRect, corner, corner, borderPaint)

        // Subtle inner radial glow matching phase
        val glowAlpha = ((frame?.glowAlpha ?: 0.35f) * 95f).toInt().coerceIn(20, 120)
        val glowColor = when {
            alertTint -> Color.argb(glowAlpha, 239, 68, 68)
            frame?.phase == "processing" -> Color.argb(glowAlpha, 56, 189, 248)
            else -> Color.argb(glowAlpha, 44, 197, 180)
        }
        glowPaint.shader = RadialGradient(
            capsuleRect.centerX(),
            capsuleRect.centerY(),
            capW * 0.45f,
            glowColor,
            Color.TRANSPARENT,
            Shader.TileMode.CLAMP,
        )
        canvas.drawRoundRect(capsuleRect, corner, corner, glowPaint)

        // Draw 43×9 WaveMatrix dots
        val cols = (frame?.cols ?: 43).coerceAtLeast(1)
        val rows = (frame?.rows ?: 9).coerceAtLeast(1)
        val padX = 16f * density
        val padY = 9f * density
        val innerW = (capW - padX * 2f).coerceAtLeast(1f)
        val innerH = (capH - padY * 2f).coerceAtLeast(1f)
        val stepX = innerW / cols
        val stepY = innerH / rows
        val dotRadius = (min(stepX, stepY) * 0.34f).coerceIn(1.2f * density, 2.8f * density)

        val brightness = frame?.brightness
        val freshness = frame?.freshness
        val isProcessing = frame?.phase == "processing"

        for (row in 0 until rows) {
            val cy = top + padY + (row + 0.5f) * stepY
            for (col in 0 until cols) {
                val idx = row * cols + col
                val b = if (brightness != null && idx < brightness.size) brightness[idx].coerceIn(0f, 1f) else 0.08f
                val f = if (freshness != null && idx < freshness.size) freshness[idx].coerceIn(0f, 1f) else 0f
                val cx = left + padX + (col + 0.5f) * stepX
                val alpha = (26f + b * 229f).toInt().coerceIn(20, 255)
                dotPaint.color = when {
                    alertTint -> Color.argb(alpha, 248, (113 + f * 60).toInt().coerceAtMost(255), 113)
                    isProcessing -> Color.argb(
                        alpha,
                        (110 + f * 130).toInt().coerceAtMost(255),
                        (210 + f * 45).toInt().coerceAtMost(255),
                        255,
                    )
                    else -> Color.argb(
                        alpha,
                        (220 + f * 35).toInt().coerceAtMost(255),
                        (185 + f * 65).toInt().coerceAtMost(255),
                        (120 + f * 120).toInt().coerceAtMost(255),
                    )
                }
                val r = dotRadius * (0.72f + b * 0.45f)
                canvas.drawCircle(cx, cy, r, dotPaint)
            }
        }

        if (running) {
            postInvalidateOnAnimation()
        }
    }
}
