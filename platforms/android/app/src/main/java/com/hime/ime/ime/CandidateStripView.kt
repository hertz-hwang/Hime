package com.hime.ime.ime

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.Spannable
import android.text.SpannableStringBuilder
import android.text.TextUtils
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.TextView
import com.hime.ime.engine.CodeType
import com.hime.ime.engine.DiffKind
import com.hime.ime.engine.EngineCandidate
import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.SchemeInfo
import com.hime.ime.engine.SwipeBindings

/**
 * Stateless candidate bar & idle quick-toolbar view with a strictly unified
 * height (`STRIP_HEIGHT_DP = 56`) across idle and composing states so the
 * keyboard never jumps vertically when entering or leaving preedit.
 *
 * Displays either:
 * - Idle mode: scrollable quick actions (Settings, Scheme picker, Shuangpin `;`
 *   quick-symbol trigger, Reverse Lookup `` ` ``, Chinese/English punctuation
 *   toggle) + pinned Hide keyboard button.
 * - Composing mode: segmented `code_line` + Shuangpin `//造词` shortcut +
 *   pagination (`‹ 1/4 ›`) + horizontal candidate list (or clickable Moran
 *   quick-symbol helper chips while `; 〔快符〕` is pending).
 *
 * Zero typing state is stored here; candidate clicks replay digit keys (`1..9`),
 * page clicks replay `-` / `=`, `//造词` replays `'/'`, `'/'`, and quick-symbol
 * clicks replay their ASCII letter straight to Rust.
 */
class CandidateStripView(context: Context) : FrameLayout(context) {
    interface Listener {
        fun onSelectCandidate(index: Int)
        fun onPageUp()
        fun onPageDown()
        fun onOpenSettings()
        fun onOpenVoiceSettings()
        fun onTriggerVoice()
        fun onSwitchScheme(dir: String)
        fun onToggleChinesePunct()
        fun onTriggerReverseLookup()
        fun onTriggerQuickSymbol()
        fun onTriggerPanacea()
        fun onSelectQuickSymbolKey(ch: Char)
        fun onHideKeyboard()
        fun onToggleExpandCandidates(expanded: Boolean)
    }

    var listener: Listener? = null

    private var darkMode: Boolean = false
    private var expanded: Boolean = false
    private var schemes: List<SchemeInfo> = emptyList()
    private var activeScheme: SchemeInfo? = null
    private var chinesePunct: Boolean = true
    private var shuangpinPinEnable: Boolean = true
    private var statusMessage: String? = null
    private var lastResponse: EngineResponse = EngineResponse.EMPTY

    private val idleBar = LinearLayout(context)
    private val toolbarScroll = HorizontalScrollView(context)
    private val toolbarRow = LinearLayout(context)
    private val hideBtn = TextView(context)

    private val composingContainer = LinearLayout(context)
    private val codeRow = LinearLayout(context)
    private val codeText = TextView(context)
    private val panaceaBtn = TextView(context)
    private val pagePrevBtn = TextView(context)
    private val pageLabel = TextView(context)
    private val pageNextBtn = TextView(context)
    private val expandBtn = TextView(context)
    private val candidateScroll = HorizontalScrollView(context)
    private val candidateRow = LinearLayout(context)

    init {
        layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, dp(STRIP_HEIGHT_DP))

        // Idle layer (exact same 56dp height as composing layer)
        idleBar.orientation = LinearLayout.HORIZONTAL
        idleBar.gravity = Gravity.CENTER_VERTICAL
        idleBar.setPadding(dp(8), 0, dp(4), 0)
        idleBar.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)

        toolbarScroll.isHorizontalScrollBarEnabled = false
        toolbarScroll.layoutParams = LinearLayout.LayoutParams(0, LayoutParams.MATCH_PARENT, 1f)
        toolbarRow.orientation = LinearLayout.HORIZONTAL
        toolbarRow.gravity = Gravity.CENTER_VERTICAL
        toolbarScroll.addView(
            toolbarRow,
            LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.MATCH_PARENT),
        )

        hideBtn.text = "⌄"
        hideBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
        hideBtn.gravity = Gravity.CENTER
        hideBtn.setPadding(dp(12), 0, dp(10), 0)
        hideBtn.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.WRAP_CONTENT,
            LayoutParams.MATCH_PARENT,
        )
        hideBtn.setOnClickListener { listener?.onHideKeyboard() }

        idleBar.addView(toolbarScroll)
        idleBar.addView(hideBtn)

        // Composing layer (codeRow 20dp + candidateScroll 36dp = 56dp exact)
        composingContainer.orientation = LinearLayout.VERTICAL
        composingContainer.visibility = GONE
        composingContainer.layoutParams =
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)

        codeRow.orientation = LinearLayout.HORIZONTAL
        codeRow.gravity = Gravity.CENTER_VERTICAL
        codeRow.setPadding(dp(12), 0, dp(6), 0)
        codeRow.layoutParams = LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(CODE_ROW_HEIGHT_DP))

        codeText.typeface = Typeface.MONOSPACE
        codeText.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
        codeText.includeFontPadding = false
        codeText.maxLines = 1
        codeText.ellipsize = TextUtils.TruncateAt.START
        codeText.layoutParams = LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f)

        panaceaBtn.text = "//造词"
        panaceaBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
        panaceaBtn.includeFontPadding = false
        panaceaBtn.gravity = Gravity.CENTER
        panaceaBtn.setPadding(dp(7), dp(2), dp(7), dp(2))
        panaceaBtn.visibility = GONE
        panaceaBtn.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.WRAP_CONTENT,
            LayoutParams.WRAP_CONTENT,
        ).apply {
            marginStart = dp(6)
            marginEnd = dp(4)
        }
        panaceaBtn.setOnClickListener { listener?.onTriggerPanacea() }

        pagePrevBtn.text = "‹"
        pagePrevBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        pagePrevBtn.includeFontPadding = false
        pagePrevBtn.setPadding(dp(7), 0, dp(7), 0)
        pagePrevBtn.setOnClickListener { listener?.onPageUp() }

        pageLabel.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
        pageLabel.includeFontPadding = false
        pageLabel.typeface = Typeface.MONOSPACE

        pageNextBtn.text = "›"
        pageNextBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        pageNextBtn.includeFontPadding = false
        pageNextBtn.setPadding(dp(7), 0, dp(7), 0)
        pageNextBtn.setOnClickListener { listener?.onPageDown() }

        expandBtn.text = "⌄"
        expandBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
        expandBtn.includeFontPadding = false
        expandBtn.setPadding(dp(7), 0, dp(7), 0)
        expandBtn.setOnClickListener {
            expanded = !expanded
            expandBtn.text = if (expanded) "⌃" else "⌄"
            listener?.onToggleExpandCandidates(expanded)
        }

        codeRow.addView(codeText)
        codeRow.addView(panaceaBtn)
        codeRow.addView(pagePrevBtn)
        codeRow.addView(pageLabel)
        codeRow.addView(pageNextBtn)
        codeRow.addView(expandBtn)

        candidateScroll.isHorizontalScrollBarEnabled = false
        candidateScroll.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.MATCH_PARENT,
            dp(CANDIDATE_ROW_HEIGHT_DP),
        )
        candidateRow.orientation = LinearLayout.HORIZONTAL
        candidateRow.gravity = Gravity.CENTER_VERTICAL
        candidateRow.setPadding(dp(8), 0, dp(8), 0)
        candidateScroll.addView(
            candidateRow,
            LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.MATCH_PARENT),
        )

        composingContainer.addView(codeRow)
        composingContainer.addView(candidateScroll)

        addView(idleBar)
        addView(composingContainer)

        applyPalette()
        rebuildIdleToolbar()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val exactHeight = MeasureSpec.makeMeasureSpec(dp(STRIP_HEIGHT_DP), MeasureSpec.EXACTLY)
        super.onMeasure(widthMeasureSpec, exactHeight)
    }

    fun applyTheme(isDark: Boolean) {
        if (darkMode == isDark) return
        darkMode = isDark
        applyPalette()
        rebuildIdleToolbar()
        render(lastResponse)
    }

    fun updateMeta(
        schemes: List<SchemeInfo>,
        activeScheme: SchemeInfo?,
        chinesePunct: Boolean,
        shuangpinPinEnable: Boolean,
        statusMessage: String?,
    ) {
        this.schemes = schemes
        this.activeScheme = activeScheme
        this.chinesePunct = chinesePunct
        this.shuangpinPinEnable = shuangpinPinEnable
        this.statusMessage = statusMessage
        rebuildIdleToolbar()
    }

    fun resetExpanded() {
        if (expanded) {
            expanded = false
            expandBtn.text = "⌄"
        }
    }

    fun render(response: EngineResponse) {
        lastResponse = response
        if (!response.isComposing) {
            resetExpanded()
            composingContainer.visibility = GONE
            idleBar.visibility = VISIBLE
            return
        }

        idleBar.visibility = GONE
        composingContainer.visibility = VISIBLE

        val displayCode = response.codeLine.ifEmpty { response.preedit }
        codeText.text = displayCode

        val isQuickSymbolMode = response.codeLine.contains("〔快符〕") && response.candidates.isEmpty()
        val showPanaceaShortcut = activeScheme?.codeType == CodeType.SHUANGPIN &&
            shuangpinPinEnable &&
            !isQuickSymbolMode &&
            !response.codeLine.contains("〔加词") &&
            !response.preedit.contains("/") &&
            response.preedit.isNotEmpty()
        panaceaBtn.visibility = if (showPanaceaShortcut) VISIBLE else GONE

        val hasPages = response.pageCount > 1
        pagePrevBtn.visibility = if (hasPages) VISIBLE else GONE
        pageLabel.visibility = if (hasPages) VISIBLE else GONE
        pageNextBtn.visibility = if (hasPages) VISIBLE else GONE
        if (hasPages) {
            pageLabel.text = "${response.page}/${response.pageCount}"
            pagePrevBtn.alpha = if (response.page > 1) 1f else 0.35f
            pageNextBtn.alpha = if (response.page < response.pageCount) 1f else 0.35f
        }
        expandBtn.visibility = if (response.candidates.isNotEmpty()) VISIBLE else GONE

        candidateRow.removeAllViews()
        candidateScroll.scrollTo(0, 0)

        val primaryColor = if (darkMode) 0xFFECEFF1.toInt() else 0xFF15201F.toInt()
        val secondaryColor = if (darkMode) 0xFF90A4AE.toInt() else 0xFF5C6F6D.toInt()
        val accentBg = if (darkMode) 0x3317A99A else 0x220E8078
        val accentBorder = if (darkMode) 0xFF17A99A.toInt() else 0xFF0E8078.toInt()
        val quickChipBg = if (darkMode) 0xFF222B2B.toInt() else 0xFFFFFFFF.toInt()

        if (isQuickSymbolMode) {
            for ((keyChar, symLabel) in SwipeBindings.QUICK_SYMBOL_ITEMS) {
                val chip = LinearLayout(context).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(dp(8), 0, dp(8), 0)
                    layoutParams = LinearLayout.LayoutParams(
                        LayoutParams.WRAP_CONTENT,
                        dp(28),
                    ).apply {
                        marginEnd = dp(5)
                    }
                    background = GradientDrawable().apply {
                        cornerRadius = dp(8).toFloat()
                        setColor(quickChipBg)
                    }
                    setOnClickListener { listener?.onSelectQuickSymbolKey(keyChar) }
                }
                chip.addView(TextView(context).apply {
                    text = keyChar.toString()
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
                    includeFontPadding = false
                    typeface = Typeface.MONOSPACE
                    setTextColor(accentBorder)
                    setPadding(0, 0, dp(4), 0)
                })
                chip.addView(TextView(context).apply {
                    text = symLabel
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    includeFontPadding = false
                    setTextColor(primaryColor)
                    maxLines = 1
                })
                candidateRow.addView(chip)
            }
            return
        }

        response.candidates.forEachIndexed { index, candidate ->
            val focused = index == response.focus
            val chip = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(9), 0, dp(9), 0)
                layoutParams = LinearLayout.LayoutParams(
                    LayoutParams.WRAP_CONTENT,
                    dp(31),
                ).apply {
                    marginEnd = dp(5)
                }
                background = GradientDrawable().apply {
                    cornerRadius = dp(9).toFloat()
                    if (focused) {
                        setColor(accentBg)
                        setStroke(dp(1), accentBorder)
                    } else {
                        setColor(Color.TRANSPARENT)
                    }
                }
                setOnClickListener { listener?.onSelectCandidate(index) }
            }

            val indexView = TextView(context).apply {
                text = "${index + 1}"
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
                includeFontPadding = false
                typeface = Typeface.MONOSPACE
                setTextColor(if (focused) accentBorder else secondaryColor)
                setPadding(0, 0, dp(4), 0)
            }
            chip.addView(indexView)

            val wordView = TextView(context).apply {
                text = formatCandidateSpans(candidate, primaryColor)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16.5f)
                includeFontPadding = false
                typeface = if (focused) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                maxLines = 1
            }
            chip.addView(wordView)

            if (candidate.comment.isNotEmpty()) {
                val noteView = TextView(context).apply {
                    text = candidate.comment
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 10.5f)
                    includeFontPadding = false
                    typeface = Typeface.MONOSPACE
                    setTextColor(secondaryColor)
                    setPadding(dp(4), 0, 0, 0)
                    maxLines = 1
                }
                chip.addView(noteView)
            }

            candidateRow.addView(chip)
        }
    }

    private fun formatCandidateSpans(candidate: EngineCandidate, primaryColor: Int): CharSequence {
        if (candidate.spans.isEmpty()) return candidate.text
        val sb = SpannableStringBuilder()
        val modifiedColor = if (darkMode) 0xFFF59E0B.toInt() else 0xFFD97706.toInt()
        val deletedColor = if (darkMode) 0xFFF87171.toInt() else 0xFFDC2626.toInt()
        val insertedColor = if (darkMode) 0xFF34D399.toInt() else 0xFF059669.toInt()

        for (span in candidate.spans) {
            val start = sb.length
            sb.append(span.text)
            val color = when (span.kind) {
                DiffKind.MODIFIED -> modifiedColor
                DiffKind.DELETED -> deletedColor
                DiffKind.INSERTED -> insertedColor
                DiffKind.EQUAL -> primaryColor
            }
            sb.setSpan(
                ForegroundColorSpan(color),
                start,
                sb.length,
                Spannable.SPAN_EXCLUSIVE_EXCLUSIVE,
            )
        }
        return sb
    }

    private fun applyPalette() {
        val bg = if (darkMode) 0xFF171D1D.toInt() else 0xFFEAF0EF.toInt()
        val fg = if (darkMode) 0xFFDDE5E4.toInt() else 0xFF1E2D2B.toInt()
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val muted = if (darkMode) 0xFF90A4AE.toInt() else 0xFF5C6F6D.toInt()
        val pillBg = if (darkMode) 0x3317A99A else 0x220E8078
        setBackgroundColor(bg)
        hideBtn.setTextColor(fg)
        codeText.setTextColor(accent)
        panaceaBtn.setTextColor(accent)
        panaceaBtn.background = GradientDrawable().apply {
            cornerRadius = dp(8).toFloat()
            setColor(pillBg)
            setStroke(dp(1), accent)
        }
        pageLabel.setTextColor(muted)
        pagePrevBtn.setTextColor(accent)
        pageNextBtn.setTextColor(accent)
        expandBtn.setTextColor(muted)
    }

    private fun rebuildIdleToolbar() {
        toolbarRow.removeAllViews()
        val fg = if (darkMode) 0xFFDDE5E4.toInt() else 0xFF1E2D2B.toInt()
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val pillBg = if (darkMode) 0xFF222B2B.toInt() else 0xFFFFFFFF.toInt()

        fun pill(label: String, tint: Int = fg, onClick: (View) -> Unit): TextView =
            TextView(context).apply {
                text = label
                setTextColor(tint)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                includeFontPadding = false
                gravity = Gravity.CENTER
                setPadding(dp(11), 0, dp(11), 0)
                background = GradientDrawable().apply {
                    cornerRadius = dp(16).toFloat()
                    setColor(pillBg)
                }
                layoutParams = LinearLayout.LayoutParams(
                    LayoutParams.WRAP_CONTENT,
                    dp(34),
                ).apply {
                    marginEnd = dp(6)
                }
                setOnClickListener(onClick)
            }

        toolbarRow.addView(pill("⚙ 设置", accent) { listener?.onOpenSettings() })

        val voicePill = pill("🎤 语音", accent) { listener?.onTriggerVoice() }
        voicePill.setOnLongClickListener {
            listener?.onOpenVoiceSettings()
            true
        }
        toolbarRow.addView(voicePill)

        val schemeName = activeScheme?.name ?: statusMessage ?: "加载中…"
        toolbarRow.addView(pill("$schemeName ▾") { anchor -> showSchemePopup(anchor) })

        if (activeScheme?.codeType == CodeType.SHUANGPIN) {
            toolbarRow.addView(pill("; 快符", accent) { listener?.onTriggerQuickSymbol() })
        }

        val supportsReverse = activeScheme?.codeType != CodeType.QUANPIN
        if (supportsReverse && activeScheme != null) {
            toolbarRow.addView(pill("反查 `") { listener?.onTriggerReverseLookup() })
        }

        toolbarRow.addView(
            pill(if (chinesePunct) "中标点" else "En标点") {
                listener?.onToggleChinesePunct()
            }
        )
    }

    private fun showSchemePopup(anchor: View) {
        if (schemes.isEmpty()) return
        val popup = PopupMenu(context, anchor)
        schemes.forEachIndexed { idx, scheme ->
            val mark = if (scheme.dir == activeScheme?.dir) "✓ " else ""
            popup.menu.add(0, idx, idx, "$mark${scheme.name} (${scheme.codeType.label})")
        }
        popup.setOnMenuItemClickListener { item ->
            val picked = schemes.getOrNull(item.itemId) ?: return@setOnMenuItemClickListener false
            listener?.onSwitchScheme(picked.dir)
            true
        }
        popup.show()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    companion object {
        /** Unified strip height for BOTH idle (empty preedit) and composing states. */
        const val STRIP_HEIGHT_DP = 56
        const val CODE_ROW_HEIGHT_DP = 20
        const val CANDIDATE_ROW_HEIGHT_DP = 36
    }
}
