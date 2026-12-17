package com.hime.ime.ime

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.Spannable
import android.text.SpannableStringBuilder
import android.text.style.ForegroundColorSpan
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.TextView
import com.hime.ime.engine.CodeType
import com.hime.ime.engine.DiffKind
import com.hime.ime.engine.EngineCandidate
import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.SchemeInfo

/**
 * Stateless candidate bar & idle quick-toolbar view.
 *
 * Displays either:
 * - Idle mode: quick actions (Settings, Scheme picker, Reverse Lookup `` ` ``,
 *   Chinese/English punctuation toggle, Hide keyboard).
 * - Composing mode: segmented `code_line` + pagination (`‹ 1/4 ›`) + horizontal
 *   candidate list with focus highlight, diff-span colors, and engine comments.
 *
 * Zero typing state is stored here; candidate clicks replay digit keys (`1..9`)
 * and page clicks replay `-` / `=` straight to Rust.
 */
class CandidateStripView(context: Context) : LinearLayout(context) {
    interface Listener {
        fun onSelectCandidate(index: Int)
        fun onPageUp()
        fun onPageDown()
        fun onOpenSettings()
        fun onSwitchScheme(dir: String)
        fun onToggleChinesePunct()
        fun onTriggerReverseLookup()
        fun onHideKeyboard()
        fun onToggleExpandCandidates(expanded: Boolean)
    }

    var listener: Listener? = null

    private var darkMode: Boolean = false
    private var expanded: Boolean = false
    private var schemes: List<SchemeInfo> = emptyList()
    private var activeScheme: SchemeInfo? = null
    private var chinesePunct: Boolean = true
    private var statusMessage: String? = null
    private var lastResponse: EngineResponse = EngineResponse.EMPTY

    private val toolbarRow = LinearLayout(context)
    private val composingContainer = LinearLayout(context)
    private val codeRow = LinearLayout(context)
    private val codeText = TextView(context)
    private val pagePrevBtn = TextView(context)
    private val pageLabel = TextView(context)
    private val pageNextBtn = TextView(context)
    private val expandBtn = TextView(context)
    private val candidateScroll = HorizontalScrollView(context)
    private val candidateRow = LinearLayout(context)

    init {
        orientation = VERTICAL
        layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)

        toolbarRow.orientation = HORIZONTAL
        toolbarRow.gravity = Gravity.CENTER_VERTICAL
        toolbarRow.setPadding(dp(8), dp(4), dp(8), dp(4))
        toolbarRow.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, dp(44))

        composingContainer.orientation = VERTICAL
        composingContainer.visibility = GONE
        composingContainer.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.WRAP_CONTENT)

        codeRow.orientation = HORIZONTAL
        codeRow.gravity = Gravity.CENTER_VERTICAL
        codeRow.setPadding(dp(12), dp(3), dp(8), dp(2))
        codeRow.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, dp(24))

        codeText.typeface = Typeface.MONOSPACE
        codeText.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f)
        codeText.maxLines = 1
        codeText.layoutParams = LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f)

        pagePrevBtn.text = "‹"
        pagePrevBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        pagePrevBtn.setPadding(dp(8), 0, dp(8), 0)
        pagePrevBtn.setOnClickListener { listener?.onPageUp() }

        pageLabel.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11.5f)
        pageLabel.typeface = Typeface.MONOSPACE

        pageNextBtn.text = "›"
        pageNextBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        pageNextBtn.setPadding(dp(8), 0, dp(8), 0)
        pageNextBtn.setOnClickListener { listener?.onPageDown() }

        expandBtn.text = "⌄"
        expandBtn.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        expandBtn.setPadding(dp(8), 0, dp(8), 0)
        expandBtn.setOnClickListener {
            expanded = !expanded
            expandBtn.text = if (expanded) "⌃" else "⌄"
            listener?.onToggleExpandCandidates(expanded)
        }

        codeRow.addView(codeText)
        codeRow.addView(pagePrevBtn)
        codeRow.addView(pageLabel)
        codeRow.addView(pageNextBtn)
        codeRow.addView(expandBtn)

        candidateScroll.isHorizontalScrollBarEnabled = false
        candidateScroll.layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, dp(42))
        candidateRow.orientation = HORIZONTAL
        candidateRow.gravity = Gravity.CENTER_VERTICAL
        candidateRow.setPadding(dp(8), dp(2), dp(8), dp(4))
        candidateScroll.addView(candidateRow)

        composingContainer.addView(codeRow)
        composingContainer.addView(candidateScroll)

        addView(toolbarRow)
        addView(composingContainer)

        applyPalette()
        rebuildIdleToolbar()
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
        statusMessage: String?,
    ) {
        this.schemes = schemes
        this.activeScheme = activeScheme
        this.chinesePunct = chinesePunct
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
            toolbarRow.visibility = VISIBLE
            return
        }

        toolbarRow.visibility = GONE
        composingContainer.visibility = VISIBLE

        val displayCode = response.codeLine.ifEmpty { response.preedit }
        codeText.text = displayCode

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

        response.candidates.forEachIndexed { index, candidate ->
            val focused = index == response.focus
            val chip = LinearLayout(context).apply {
                orientation = HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(10), dp(4), dp(10), dp(4))
                layoutParams = LayoutParams(LayoutParams.WRAP_CONTENT, dp(36)).apply {
                    marginEnd = dp(6)
                }
                background = GradientDrawable().apply {
                    cornerRadius = dp(10).toFloat()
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
                typeface = Typeface.MONOSPACE
                setTextColor(if (focused) accentBorder else secondaryColor)
                setPadding(0, 0, dp(4), 0)
            }
            chip.addView(indexView)

            val wordView = TextView(context).apply {
                text = formatCandidateSpans(candidate, primaryColor)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
                typeface = if (focused) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
                maxLines = 1
            }
            chip.addView(wordView)

            if (candidate.comment.isNotEmpty()) {
                val noteView = TextView(context).apply {
                    text = candidate.comment
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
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
        val accent = if (darkMode) 0xFF2CC5B4.toInt() else 0xFF0E8078.toInt()
        val muted = if (darkMode) 0xFF90A4AE.toInt() else 0xFF5C6F6D.toInt()
        setBackgroundColor(bg)
        codeText.setTextColor(accent)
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
                gravity = Gravity.CENTER
                setPadding(dp(10), dp(5), dp(10), dp(5))
                background = GradientDrawable().apply {
                    cornerRadius = dp(14).toFloat()
                    setColor(pillBg)
                }
                layoutParams = LayoutParams(LayoutParams.WRAP_CONTENT, dp(32)).apply {
                    marginEnd = dp(6)
                }
                setOnClickListener(onClick)
            }

        toolbarRow.addView(pill("⚙ 设置", accent) { listener?.onOpenSettings() })

        val schemeName = activeScheme?.name ?: statusMessage ?: "加载中…"
        toolbarRow.addView(pill("$schemeName ▾") { anchor -> showSchemePopup(anchor) })

        val supportsReverse = activeScheme?.codeType != CodeType.QUANPIN
        if (supportsReverse && activeScheme != null) {
            toolbarRow.addView(pill("反查 `") { listener?.onTriggerReverseLookup() })
        }

        toolbarRow.addView(
            pill(if (chinesePunct) "中标点" else "En标点") {
                listener?.onToggleChinesePunct()
            }
        )

        val spacer = View(context).apply {
            layoutParams = LayoutParams(0, 1, 1f)
        }
        toolbarRow.addView(spacer)

        toolbarRow.addView(
            TextView(context).apply {
                text = "⌄"
                setTextColor(fg)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 18f)
                gravity = Gravity.CENTER
                setPadding(dp(10), 0, dp(10), 0)
                setOnClickListener { listener?.onHideKeyboard() }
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
}
