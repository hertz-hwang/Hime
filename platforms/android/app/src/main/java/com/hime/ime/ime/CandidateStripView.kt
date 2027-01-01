package com.hime.ime.ime

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.Spannable
import android.text.SpannableStringBuilder
import android.text.TextUtils
import android.text.style.ForegroundColorSpan
import android.text.style.UnderlineSpan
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
import com.hime.ime.engine.SwitchlessPreview
import com.hime.ime.engine.SwitchlessRouteDecision
import com.hime.ime.engine.SwitchlessSegmentKind
import com.hime.ime.switchless.SwitchlessUiState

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
        // Switchless mode callbacks
        fun onToggleSwitchless()
        fun onOpenSwitchlessSettings()
        fun onSwitchlessConvert(forceAi: Boolean)
        fun onSwitchlessPolish()
        fun onSwitchlessExplain()
        fun onSwitchlessRevert()
        fun onSwitchlessCancel()
        fun onSwitchlessToggleMenu(open: Boolean)
        fun onSwitchlessPickCandidate(index: Int)
        fun onSwitchlessPickPolishOption(index: Int)
        fun onSwitchlessCopyExplanation(text: String)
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
    private var switchlessState: SwitchlessUiState = SwitchlessUiState()

    private val idleBar = LinearLayout(context)
    private val toolbarScroll = HorizontalScrollView(context)
    private val toolbarRow = LinearLayout(context)
    private val hideBtn = TextView(context)

    private val switchlessContainer = LinearLayout(context)
    private val switchlessTopRow = LinearLayout(context)
    private val switchlessPreviewText = TextView(context)
    private val switchlessBadgeText = TextView(context)
    private val switchlessBottomRow = LinearLayout(context)
    private val switchlessCandScroll = HorizontalScrollView(context)
    private val switchlessCandRow = LinearLayout(context)
    private val switchlessPrimaryBtn = TextView(context)
    private val switchlessMoreBtn = TextView(context)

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

        // Switchless preview & action strip (exact same 56dp unified height: 20dp + 36dp)
        switchlessContainer.orientation = LinearLayout.VERTICAL
        switchlessContainer.visibility = GONE
        switchlessContainer.layoutParams =
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)

        switchlessTopRow.orientation = LinearLayout.HORIZONTAL
        switchlessTopRow.gravity = Gravity.CENTER_VERTICAL
        switchlessTopRow.setPadding(dp(10), 0, dp(8), 0)
        switchlessTopRow.layoutParams =
            LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(CODE_ROW_HEIGHT_DP))

        switchlessPreviewText.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
        switchlessPreviewText.includeFontPadding = false
        switchlessPreviewText.maxLines = 1
        switchlessPreviewText.ellipsize = TextUtils.TruncateAt.START
        switchlessPreviewText.layoutParams = LinearLayout.LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f)

        switchlessBadgeText.setTextSize(TypedValue.COMPLEX_UNIT_SP, 10f)
        switchlessBadgeText.includeFontPadding = false
        switchlessBadgeText.setPadding(dp(6), dp(1), dp(6), dp(1))
        switchlessBadgeText.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.WRAP_CONTENT,
            LayoutParams.WRAP_CONTENT,
        ).apply { marginStart = dp(6) }

        switchlessTopRow.addView(switchlessPreviewText)
        switchlessTopRow.addView(switchlessBadgeText)

        switchlessBottomRow.orientation = LinearLayout.HORIZONTAL
        switchlessBottomRow.gravity = Gravity.CENTER_VERTICAL
        switchlessBottomRow.setPadding(dp(6), 0, dp(6), 0)
        switchlessBottomRow.layoutParams =
            LinearLayout.LayoutParams(LayoutParams.MATCH_PARENT, dp(CANDIDATE_ROW_HEIGHT_DP))

        switchlessCandScroll.isHorizontalScrollBarEnabled = false
        switchlessCandScroll.layoutParams =
            LinearLayout.LayoutParams(0, LayoutParams.MATCH_PARENT, 1f)
        switchlessCandRow.orientation = LinearLayout.HORIZONTAL
        switchlessCandRow.gravity = Gravity.CENTER_VERTICAL
        switchlessCandScroll.addView(
            switchlessCandRow,
            LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.MATCH_PARENT),
        )

        switchlessPrimaryBtn.text = "转换"
        switchlessPrimaryBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        switchlessPrimaryBtn.typeface = Typeface.DEFAULT_BOLD
        switchlessPrimaryBtn.includeFontPadding = false
        switchlessPrimaryBtn.gravity = Gravity.CENTER
        switchlessPrimaryBtn.setPadding(dp(11), 0, dp(11), 0)
        switchlessPrimaryBtn.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.WRAP_CONTENT,
            dp(28),
        ).apply { marginStart = dp(4) }

        switchlessMoreBtn.text = "⋯"
        switchlessMoreBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        switchlessMoreBtn.includeFontPadding = false
        switchlessMoreBtn.gravity = Gravity.CENTER
        switchlessMoreBtn.setPadding(dp(9), 0, dp(9), 0)
        switchlessMoreBtn.layoutParams = LinearLayout.LayoutParams(
            LayoutParams.WRAP_CONTENT,
            dp(28),
        ).apply { marginStart = dp(4) }

        switchlessBottomRow.addView(switchlessCandScroll)
        switchlessBottomRow.addView(switchlessPrimaryBtn)
        switchlessBottomRow.addView(switchlessMoreBtn)

        switchlessContainer.addView(switchlessTopRow)
        switchlessContainer.addView(switchlessBottomRow)
        addView(switchlessContainer)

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

    fun updateSwitchlessState(state: SwitchlessUiState) {
        switchlessState = state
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
        if (switchlessState.settings.enabled) {
            val preview = response.switchless ?: switchlessState.lastPreview
            val showOverlay = switchlessState.busyTitle != null ||
                switchlessState.actionMenuOpen ||
                switchlessState.polishOptions.isNotEmpty() ||
                switchlessState.explanationText != null ||
                switchlessState.noticeMessage != null ||
                preview.active
            composingContainer.visibility = GONE
            if (showOverlay) {
                resetExpanded()
                idleBar.visibility = GONE
                switchlessContainer.visibility = VISIBLE
                renderSwitchlessOverlay(preview)
            } else {
                switchlessContainer.visibility = GONE
                idleBar.visibility = VISIBLE
            }
            return
        }

        switchlessContainer.visibility = GONE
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
        val showPanaceaShortcut = (activeScheme?.codeType == CodeType.QUANPIN ||
            activeScheme?.codeType == CodeType.SHUANGPIN) &&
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

        val slEnabled = switchlessState.settings.enabled
        val slLabel = if (slEnabled) "✨ 免切 ✓" else "✨ 免切"
        val slPill = pill(slLabel, if (slEnabled) accent else fg) {
            listener?.onToggleSwitchless()
        }
        slPill.setOnLongClickListener {
            listener?.onOpenSwitchlessSettings()
            true
        }
        toolbarRow.addView(slPill)

        if (slEnabled) {
            toolbarRow.addView(pill("转换", accent) { listener?.onSwitchlessConvert(false) })
            toolbarRow.addView(pill("润色", fg) { listener?.onSwitchlessPolish() })
            if (switchlessState.lastPreview.canRevert) {
                toolbarRow.addView(pill("↩ 撤销", 0xFFD97706.toInt()) { listener?.onSwitchlessRevert() })
            }
        }

        val voicePill = pill("🎤 语音", accent) { listener?.onTriggerVoice() }
        voicePill.setOnLongClickListener {
            listener?.onOpenVoiceSettings()
            true
        }
        toolbarRow.addView(voicePill)

        val schemeName = activeScheme?.name ?: statusMessage ?: "加载中…"
        toolbarRow.addView(pill("$schemeName ▾") { anchor -> showSchemePopup(anchor) })

        if (activeScheme?.codeType == CodeType.QUANPIN ||
            activeScheme?.codeType == CodeType.SHUANGPIN
        ) {
            toolbarRow.addView(pill("; 快符", accent) { listener?.onTriggerQuickSymbol() })
        }

        if (activeScheme != null) {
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

    private fun renderSwitchlessOverlay(preview: SwitchlessPreview) {
        val primaryColor = if (darkMode) 0xFFECEFF1.toInt() else 0xFF15201F.toInt()
        val secondaryColor = if (darkMode) 0xFF90A4AE.toInt() else 0xFF5C6F6D.toInt()
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val indigo = if (darkMode) 0xFF818CF8.toInt() else 0xFF4F46E5.toInt()
        val warn = if (darkMode) 0xFFF59E0B.toInt() else 0xFFD97706.toInt()
        val chipBg = if (darkMode) 0xFF222B2B.toInt() else 0xFFFFFFFF.toInt()
        val primaryBtnBg = if (darkMode) 0xFF17A99A.toInt() else 0xFF0E8078.toInt()

        switchlessCandRow.removeAllViews()
        switchlessCandScroll.scrollTo(0, 0)

        fun actionChip(label: String, tint: Int, onClick: () -> Unit): TextView =
            TextView(context).apply {
                text = label
                setTextColor(tint)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                includeFontPadding = false
                gravity = Gravity.CENTER
                setPadding(dp(10), 0, dp(10), 0)
                background = GradientDrawable().apply {
                    cornerRadius = dp(12).toFloat()
                    setColor(chipBg)
                }
                layoutParams = LinearLayout.LayoutParams(
                    LayoutParams.WRAP_CONTENT,
                    dp(28),
                ).apply { marginEnd = dp(5) }
                setOnClickListener { onClick() }
            }

        // 1. Busy BYOK request state
        val busy = switchlessState.busyTitle
        if (busy != null) {
            switchlessPreviewText.text = busy
            switchlessPreviewText.setTextColor(indigo)
            switchlessBadgeText.visibility = GONE
            switchlessCandRow.addView(TextView(context).apply {
                text = preview.rawDraft.ifEmpty { "等待 BYOK 模型响应…" }
                setTextColor(secondaryColor)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
            })
            switchlessPrimaryBtn.text = "取消"
            switchlessPrimaryBtn.setTextColor(0xFFFFFFFF.toInt())
            switchlessPrimaryBtn.background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(warn)
            }
            switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessCancel() }
            switchlessMoreBtn.visibility = GONE
            return
        }

        // 2. 4-slot Polish Picker (`1 校对 · 2 精简 · 3 专业 · 4 委婉`)
        if (switchlessState.polishOptions.isNotEmpty()) {
            switchlessPreviewText.text = "选择润色版本（点选应用）"
            switchlessPreviewText.setTextColor(accent)
            switchlessBadgeText.visibility = GONE
            switchlessState.polishOptions.forEachIndexed { idx, opt ->
                val snippet = opt.text.replace('\n', ' ').let { if (it.length > 14) it.take(14) + "…" else it }
                switchlessCandRow.addView(
                    actionChip("${opt.slot} ${opt.label}: $snippet", if (idx == 0) accent else primaryColor) {
                        listener?.onSwitchlessPickPolishOption(idx)
                    }
                )
            }
            switchlessPrimaryBtn.text = "取消"
            switchlessPrimaryBtn.setTextColor(primaryColor)
            switchlessPrimaryBtn.background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(chipBg)
            }
            switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessCancel() }
            switchlessMoreBtn.visibility = GONE
            return
        }

        // 2b. Display-only Explain Banner
        val explanation = switchlessState.explanationText
        if (explanation != null) {
            switchlessPreviewText.text = explanation.replace('\n', ' ')
            switchlessPreviewText.setTextColor(primaryColor)
            switchlessBadgeText.visibility = VISIBLE
            switchlessBadgeText.text = "解释"
            switchlessBadgeText.setTextColor(accent)
            switchlessBadgeText.background = GradientDrawable().apply {
                cornerRadius = dp(8).toFloat()
                setColor((accent and 0x00FFFFFF) or 0x22000000)
            }
            switchlessCandRow.addView(actionChip("复制解释", accent) { listener?.onSwitchlessCopyExplanation(explanation) })
            switchlessPrimaryBtn.text = "关闭"
            switchlessPrimaryBtn.setTextColor(primaryColor)
            switchlessPrimaryBtn.background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(chipBg)
            }
            switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessCancel() }
            switchlessMoreBtn.visibility = GONE
            return
        }

        // 2c. Action menu (`1 转换 · 2 润色 · 3 解释 · 撤销`)
        if (switchlessState.actionMenuOpen) {
            switchlessPreviewText.text = "免切换动作栏 · ${preview.schemeLabel}"
            switchlessPreviewText.setTextColor(accent)
            switchlessBadgeText.visibility = GONE
            switchlessCandRow.addView(actionChip("1 转换", indigo) { listener?.onSwitchlessConvert(true) })
            switchlessCandRow.addView(actionChip("2 润色", accent) { listener?.onSwitchlessPolish() })
            switchlessCandRow.addView(actionChip("3 解释", primaryColor) { listener?.onSwitchlessExplain() })
            if (preview.canRevert) {
                switchlessCandRow.addView(actionChip("↩ 撤销", warn) { listener?.onSwitchlessRevert() })
            }
            switchlessPrimaryBtn.text = "关闭"
            switchlessPrimaryBtn.setTextColor(primaryColor)
            switchlessPrimaryBtn.background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(chipBg)
            }
            switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessToggleMenu(false) }
            switchlessMoreBtn.visibility = GONE
            return
        }

        // 3. Transient notice/error banner (when no active draft preview)
        val notice = switchlessState.noticeMessage
        if (notice != null && !preview.active) {
            switchlessPreviewText.text = notice
            switchlessPreviewText.setTextColor(if (switchlessState.noticeIsError) warn else accent)
            switchlessBadgeText.visibility = GONE
            if (preview.canRevert) {
                switchlessCandRow.addView(actionChip("↩ 撤销还原", warn) { listener?.onSwitchlessRevert() })
            }
            switchlessPrimaryBtn.text = "知道了"
            switchlessPrimaryBtn.setTextColor(primaryColor)
            switchlessPrimaryBtn.background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(chipBg)
            }
            switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessCancel() }
            switchlessMoreBtn.visibility = GONE
            return
        }

        // 4. Live non-intrusive decoded preview
        switchlessPreviewText.text = formatSwitchlessSegments(preview, primaryColor, secondaryColor, accent, warn)
        val badgeColor = when {
            preview.hasUnmatched -> warn
            preview.route == SwitchlessRouteDecision.LOCAL -> accent
            preview.route == SwitchlessRouteDecision.BYOK -> indigo
            else -> secondaryColor
        }
        switchlessBadgeText.visibility = VISIBLE
        switchlessBadgeText.text = preview.routeReason.ifEmpty { preview.schemeLabel }
        switchlessBadgeText.setTextColor(badgeColor)
        switchlessBadgeText.background = GradientDrawable().apply {
            cornerRadius = dp(8).toFloat()
            setColor((badgeColor and 0x00FFFFFF) or 0x22000000)
        }

        if (preview.candidates.isNotEmpty()) {
            preview.candidates.take(5).forEachIndexed { idx, cand ->
                val chip = TextView(context).apply {
                    text = "${idx + 1} ${cand.text}"
                    setTextColor(if (idx == 0) accent else primaryColor)
                    typeface = if (idx == 0) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                    includeFontPadding = false
                    gravity = Gravity.CENTER_VERTICAL
                    maxLines = 1
                    setPadding(dp(8), 0, dp(8), 0)
                    background = GradientDrawable().apply {
                        cornerRadius = dp(9).toFloat()
                        setColor(if (idx == 0) ((accent and 0x00FFFFFF) or 0x24000000) else Color.TRANSPARENT)
                    }
                    layoutParams = LinearLayout.LayoutParams(
                        LayoutParams.WRAP_CONTENT,
                        dp(28),
                    ).apply { marginEnd = dp(4) }
                    setOnClickListener { listener?.onSwitchlessPickCandidate(idx) }
                }
                switchlessCandRow.addView(chip)
            }
        } else {
            switchlessCandRow.addView(TextView(context).apply {
                text = preview.rawDraft
                typeface = Typeface.MONOSPACE
                setTextColor(secondaryColor)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
                maxLines = 1
            })
        }

        switchlessPrimaryBtn.text = if (preview.route == SwitchlessRouteDecision.BYOK) "AI 转换" else "转换"
        switchlessPrimaryBtn.setTextColor(0xFFFFFFFF.toInt())
        switchlessPrimaryBtn.background = GradientDrawable().apply {
            cornerRadius = dp(12).toFloat()
            setColor(if (preview.route == SwitchlessRouteDecision.BYOK) indigo else primaryBtnBg)
        }
        switchlessPrimaryBtn.setOnClickListener { listener?.onSwitchlessConvert(false) }
        switchlessPrimaryBtn.setOnLongClickListener {
            listener?.onSwitchlessToggleMenu(true)
            true
        }

        switchlessMoreBtn.visibility = VISIBLE
        switchlessMoreBtn.setTextColor(primaryColor)
        switchlessMoreBtn.background = GradientDrawable().apply {
            cornerRadius = dp(12).toFloat()
            setColor(chipBg)
        }
        switchlessMoreBtn.setOnClickListener { listener?.onSwitchlessToggleMenu(true) }
    }

    private fun formatSwitchlessSegments(
        preview: SwitchlessPreview,
        primaryColor: Int,
        secondaryColor: Int,
        accentColor: Int,
        warnColor: Int,
    ): CharSequence {
        if (preview.segments.isEmpty()) return preview.previewText
        val sb = SpannableStringBuilder()
        val latinColor = if (darkMode) 0xFF38BDF8.toInt() else 0xFF0284C7.toInt()
        for (seg in preview.segments) {
            val start = sb.length
            sb.append(seg.display)
            val color = when (seg.kind) {
                SwitchlessSegmentKind.DECODED -> primaryColor
                SwitchlessSegmentKind.LATIN -> latinColor
                SwitchlessSegmentKind.PROTECTED -> accentColor
                SwitchlessSegmentKind.PUNCTUATION -> secondaryColor
                SwitchlessSegmentKind.UNMATCHED -> warnColor
            }
            sb.setSpan(ForegroundColorSpan(color), start, sb.length, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
            if (seg.kind == SwitchlessSegmentKind.UNMATCHED) {
                sb.setSpan(UnderlineSpan(), start, sb.length, Spannable.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
        }
        return sb
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    companion object {
        /** Unified strip height for BOTH idle (empty preedit) and composing states. */
        const val STRIP_HEIGHT_DP = 56
        const val CODE_ROW_HEIGHT_DP = 20
        const val CANDIDATE_ROW_HEIGHT_DP = 36
    }
}
