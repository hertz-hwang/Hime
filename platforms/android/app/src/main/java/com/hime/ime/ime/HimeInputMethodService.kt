package com.hime.ime.ime

import android.content.Intent
import android.content.res.Configuration
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import com.hime.ime.engine.CodeType
import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.KeyMapper
import com.hime.ime.engine.KeyboardThemeMode
import com.hime.ime.engine.NativeEngine
import com.hime.ime.ui.MainActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * Stateless Android `InputMethodService` shell for Hime (AGENTS.md §1).
 *
 * All typing state (encoding, candidate list, focus, pagination, punctuation
 * pairing, smart spacing, Shuangpin/Sentence decoding) lives 100% in Rust
 * (`crates/hime-core`). This service forwards soft/hardware keys to
 * `NativeEngine.processKey` and blindly renders the returned `EngineResponse`.
 */
class HimeInputMethodService : InputMethodService(),
    HimeKeyboardView.Listener,
    CandidateStripView.Listener {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var sessionId: Long = 0L
    private var snapshot: EngineSnapshot = EngineSnapshot()
    private var lastResponse: EngineResponse = EngineResponse.EMPTY
    private var applyingResponse: Boolean = false

    // Pure UI layout state (never typing state)
    private var currentPage: KeyboardPage = KeyboardPage.CHINESE_QWERTY
    private var isEnglishMode: Boolean = false
    private var shiftState: ShiftState = ShiftState.OFF
    private var expandedCandidates: Boolean = false
    private var currentEnterAction: Int = EditorInfo.IME_ACTION_NONE
    private var currentEnterLabel: String = "换行"

    private var rootContainer: LinearLayout? = null
    private var candidateStrip: CandidateStripView? = null
    private var bodyDeck: FrameLayout? = null
    private var keyboardView: HimeKeyboardView? = null
    private var expandedOverlay: LinearLayout? = null
    private var expandedGrid: GridLayout? = null

    override fun onCreate() {
        super.onCreate()
        HimeEngineManager.initialize(this)
        serviceScope.launch {
            HimeEngineManager.state.collectLatest { newState ->
                snapshot = newState
                if (newState.ready && sessionId == 0L) {
                    sessionId = NativeEngine.createSession()
                }
                refreshKeyboardChrome()
            }
        }
    }

    override fun onDestroy() {
        serviceScope.cancel()
        if (sessionId != 0L) {
            NativeEngine.destroySession(sessionId)
            sessionId = 0L
        }
        HimeEngineManager.flushPersistenceAsync()
        super.onDestroy()
    }

    override fun onCreateInputView(): View {
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
        }

        val strip = CandidateStripView(this).apply {
            listener = this@HimeInputMethodService
        }
        val deck = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
        }
        val kb = HimeKeyboardView(this).apply {
            listener = this@HimeInputMethodService
        }

        val grid = GridLayout(this).apply {
            columnCount = 3
            useDefaultMargins = true
            setPadding(dp(8), dp(8), dp(8), dp(8))
        }
        val scroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f,
            )
            addView(grid)
        }
        val pagingFooter = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(dp(12), dp(6), dp(12), dp(8))
            addView(makeFooterButton("上一页") { onPageUp() })
            addView(makeFooterButton("下一页") { onPageDown() })
            addView(makeFooterButton("返回键盘") { onToggleExpandCandidates(false) })
        }
        val overlay = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            addView(scroll)
            addView(pagingFooter)
        }

        deck.addView(kb)
        deck.addView(overlay, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT,
            FrameLayout.LayoutParams.MATCH_PARENT,
        ))

        root.addView(strip)
        root.addView(deck)

        // Android 15+ (API 35) edge-to-edge IME windows draw the 48dp system
        // IME nav bar (collapse chevron + globe switcher) over the bottom of
        // the input area; reserve at least 48dp on API 35+ so the bottom row
        // sits cleanly above system controls.
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val navInsets = insets.getInsets(
                WindowInsetsCompat.Type.navigationBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val bottomPad = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) {
                maxOf(navInsets.bottom, dp(48))
            } else {
                navInsets.bottom
            }
            view.setPadding(navInsets.left, 0, navInsets.right, bottomPad)
            insets
        }

        rootContainer = root
        candidateStrip = strip
        bodyDeck = deck
        keyboardView = kb
        expandedOverlay = overlay
        expandedGrid = grid

        refreshKeyboardChrome()
        ViewCompat.requestApplyInsets(root)
        return root
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (!restarting) {
            endCompositionThroughEngine()
        }
        configureForEditor(attribute)
        syncContextCharFromHost()
        refreshKeyboardChrome()
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        configureForEditor(info)
        syncContextCharFromHost()
        refreshKeyboardChrome()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        endCompositionThroughEngine()
        expandedCandidates = false
        candidateStrip?.render(EngineResponse.EMPTY)
        HimeEngineManager.flushPersistenceAsync()
        super.onFinishInputView(finishingInput)
    }

    override fun onFinishInput() {
        endCompositionThroughEngine()
        if (sessionId != 0L) {
            NativeEngine.setContextChar(sessionId, 0)
        }
        lastResponse = EngineResponse.EMPTY
        expandedCandidates = false
        candidateStrip?.render(EngineResponse.EMPTY)
        super.onFinishInput()
    }

    override fun onUpdateSelection(
        oldSelStart: Int,
        oldSelEnd: Int,
        newSelStart: Int,
        newSelEnd: Int,
        candidatesStart: Int,
        candidatesEnd: Int,
    ) {
        super.onUpdateSelection(
            oldSelStart,
            oldSelEnd,
            newSelStart,
            newSelEnd,
            candidatesStart,
            candidatesEnd,
        )
        if (applyingResponse) return
        val movedOutsideComposition = candidatesStart == -1 && candidatesEnd == -1 &&
            (oldSelStart != newSelStart || oldSelEnd != newSelEnd)
        if (movedOutsideComposition) {
            if (lastResponse.isComposing) {
                // User tapped elsewhere in the text box: end composition cleanly through Rust.
                endCompositionThroughEngine()
            }
            syncContextCharFromHost()
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        refreshKeyboardChrome()
    }

    override fun onEvaluateInputViewShown(): Boolean {
        val superShown = super.onEvaluateInputViewShown()
        return superShown || lastResponse.isComposing
    }

    // ---- Hardware Keyboard Support ----

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        // Shift + Space toggles Chinese/English on physical keyboards.
        if (keyCode == KeyEvent.KEYCODE_SPACE && event.isShiftPressed && !event.isCtrlPressed && !event.isAltPressed) {
            toggleLanguageMode()
            return true
        }
        if (keyCode == KeyEvent.KEYCODE_CAPS_LOCK) {
            endCompositionThroughEngine()
            return super.onKeyDown(keyCode, event)
        }

        if (isEnglishMode || !ensureSessionReady()) {
            val ch = event.unicodeChar
            if (sessionId != 0L && ch in 32..126) {
                NativeEngine.setContextChar(sessionId, ch)
            }
            return super.onKeyDown(keyCode, event)
        }

        val unshifted = event.getUnicodeChar(0)
        val mapped = KeyMapper.mapHardwareKey(
            androidKeyCode = keyCode,
            metaState = event.metaState,
            unicodeChar = event.unicodeChar,
            unshiftedUnicodeChar = unshifted,
        )
        if (mapped == null) {
            flushPendingPunct()
            if (sessionId != 0L) {
                val ch = event.unicodeChar
                NativeEngine.setContextChar(sessionId, if (ch in 32..126) ch else 0)
            }
            return super.onKeyDown(keyCode, event)
        }

        syncContextCharFromHost()
        val resp = sendKeyToEngine(mapped.keyCode, mapped.modifiers) ?: return super.onKeyDown(keyCode, event)
        if (resp.handled) {
            if ((mapped.modifiers and NativeEngine.MOD_CTRL) != 0) {
                HimeEngineManager.refreshConfigFromEngine()
            }
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    // ---- Soft Keyboard Actions ----

    override fun onKeyAction(action: KeyAction) {
        when (action) {
            is KeyAction.Shift -> handleShiftPress()
            is KeyAction.ToggleLanguage -> toggleLanguageMode()
            is KeyAction.SwitchPage -> {
                if (action.page == KeyboardPage.CHINESE_QWERTY) {
                    currentPage = if (isEnglishMode) KeyboardPage.ENGLISH_QWERTY else KeyboardPage.CHINESE_QWERTY
                } else {
                    currentPage = action.page
                }
                refreshKeyboardChrome()
            }
            is KeyAction.SwitchIme -> {
                endCompositionThroughEngine()
                val imm = getSystemService(INPUT_METHOD_SERVICE) as? InputMethodManager
                imm?.showInputMethodPicker()
            }
            is KeyAction.ReverseLookup -> {
                isEnglishMode = false
                currentPage = KeyboardPage.CHINESE_QWERTY
                refreshKeyboardChrome()
                dispatchEngineOrFallback(NativeEngine.KEY_BACKTICK, 0) {
                    commitDirectText("`")
                }
            }
            is KeyAction.DirectText -> {
                endCompositionThroughEngine()
                commitDirectText(action.text)
            }
            is KeyAction.Backspace -> handleBackspace()
            is KeyAction.Space -> handleSpace()
            is KeyAction.Enter -> handleEnter()
            is KeyAction.Ascii -> handleSoftAscii(action.ch)
        }
    }

    private fun handleShiftPress() {
        shiftState = when (shiftState) {
            ShiftState.OFF -> ShiftState.ONCE
            ShiftState.ONCE -> ShiftState.LOCKED
            ShiftState.LOCKED -> ShiftState.OFF
        }
        refreshKeyboardChrome()
    }

    private fun toggleLanguageMode() {
        endCompositionThroughEngine()
        isEnglishMode = !isEnglishMode
        shiftState = ShiftState.OFF
        currentPage = if (isEnglishMode) KeyboardPage.ENGLISH_QWERTY else KeyboardPage.CHINESE_QWERTY
        syncContextCharFromHost()
        refreshKeyboardChrome()
    }

    private fun handleSoftAscii(ch: Char) {
        val shifted = shiftState != ShiftState.OFF
        if (shiftState == ShiftState.ONCE) {
            shiftState = ShiftState.OFF
            refreshKeyboardChrome()
        }

        // English mode or Numeric keypad commits ASCII directly and keeps Rust's context char updated.
        if (isEnglishMode || currentPage == KeyboardPage.NUMERIC) {
            val out = if (shifted && ch in 'a'..'z') ch.uppercaseChar() else ch
            commitDirectText(out.toString())
            return
        }

        val mapped = KeyMapper.mapSoftAscii(ch, shifted) ?: return
        dispatchEngineOrFallback(mapped.keyCode, mapped.modifiers) {
            val out = if (mapped.keyCode in 32..126) mapped.keyCode.toChar().toString() else ""
            if (out.isNotEmpty()) commitDirectText(out)
        }
    }

    private fun handleBackspace() {
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_BACKSPACE, 0)
            if (resp != null && resp.handled) return
        }
        val ic = currentInputConnection ?: return
        val selected = ic.getSelectedText(0)
        if (!selected.isNullOrEmpty()) {
            ic.commitText("", 1)
        } else {
            ic.deleteSurroundingText(1, 0)
        }
        syncContextCharFromHost()
    }

    private fun handleSpace() {
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_SPACE, 0)
            if (resp != null && resp.handled) return
        }
        flushPendingPunct()
        commitDirectText(" ")
    }

    private fun handleEnter() {
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_ENTER, 0)
            if (resp != null && resp.handled) return
        }
        flushPendingPunct()
        val ic = currentInputConnection ?: return
        if (currentEnterAction != EditorInfo.IME_ACTION_NONE &&
            currentEnterAction != EditorInfo.IME_ACTION_UNSPECIFIED &&
            !isMultilineEditor(currentInputEditorInfo)
        ) {
            ic.performEditorAction(currentEnterAction)
        } else {
            ic.commitText("\n", 1)
        }
        if (sessionId != 0L) {
            NativeEngine.setContextChar(sessionId, 0)
        }
    }

    // ---- Candidate Strip Callbacks ----

    override fun onSelectCandidate(index: Int) {
        val digit = KeyMapper.candidateDigitKey(index) ?: return
        sendKeyToEngine(digit, 0)
    }

    override fun onPageUp() {
        sendKeyToEngine(NativeEngine.KEY_PAGE_UP, 0)
    }

    override fun onPageDown() {
        sendKeyToEngine(NativeEngine.KEY_PAGE_DOWN, 0)
    }

    override fun onOpenSettings() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        startActivity(intent)
    }

    override fun onSwitchScheme(dir: String) {
        endCompositionThroughEngine()
        HimeEngineManager.selectScheme(dir)
    }

    override fun onToggleChinesePunct() {
        HimeEngineManager.updateConfig { cfg ->
            cfg.copy(asciiPunct = if (cfg.isChinesePunct) 0 else 1)
        }
    }

    override fun onTriggerReverseLookup() {
        onKeyAction(KeyAction.ReverseLookup)
    }

    override fun onHideKeyboard() {
        requestHideSelf(0)
    }

    override fun onToggleExpandCandidates(expanded: Boolean) {
        expandedCandidates = expanded && lastResponse.candidates.isNotEmpty()
        updateExpandedOverlay()
    }

    // ---- Rust Engine Interaction & Stateless Rendering ----

    private fun ensureSessionReady(): Boolean {
        if (sessionId != 0L) return true
        if (!snapshot.ready) return false
        sessionId = NativeEngine.createSession()
        return sessionId != 0L
    }

    private fun dispatchEngineOrFallback(keyCode: Int, modifiers: Int, fallback: () -> Unit) {
        if (!ensureSessionReady()) {
            fallback()
            return
        }
        syncContextCharFromHost()
        val resp = sendKeyToEngine(keyCode, modifiers)
        if (resp == null || !resp.handled) {
            fallback()
        }
    }

    private fun sendKeyToEngine(keyCode: Int, modifiers: Int): EngineResponse? {
        if (!ensureSessionReady()) return null
        val json = NativeEngine.processKey(sessionId, keyCode, modifiers) ?: return null
        val response = EngineResponse.fromJson(json) ?: return null
        renderResponse(response)
        return response
    }

    private fun endCompositionThroughEngine() {
        if (sessionId == 0L || !lastResponse.isComposing) return
        sendKeyToEngine(NativeEngine.KEY_ENTER, 0)
    }

    private fun flushPendingPunct() {
        if (sessionId == 0L) return
        val json = NativeEngine.processKey(sessionId, NativeEngine.KEY_FLUSH_PENDING_PUNCT, 0) ?: return
        val response = EngineResponse.fromJson(json) ?: return
        if (!response.commitText.isNullOrEmpty()) {
            renderResponse(response)
        }
    }

    private fun renderResponse(response: EngineResponse) {
        if (response.isIdlePassthrough) return
        val ic = currentInputConnection
        val prevComposing = lastResponse.isComposing
        lastResponse = response

        if (ic != null) {
            applyingResponse = true
            try {
                ic.beginBatchEdit()
                val commit = response.commitText
                if (!commit.isNullOrEmpty()) {
                    ic.commitText(commit, 1)
                }
                val display = response.codeLine.ifEmpty { response.preedit }
                if (display.isNotEmpty()) {
                    if (response.codeInWindow) {
                        // Code shown only in candidate strip; clear any prior inline marked text.
                        if (prevComposing && commit.isNullOrEmpty()) {
                            ic.setComposingText("", 1)
                            ic.finishComposingText()
                        }
                    } else {
                        ic.setComposingText(display, 1)
                    }
                } else if (commit.isNullOrEmpty() && prevComposing) {
                    // Composition was cleared (Backspace to empty / Escape / dropped pending punct).
                    ic.setComposingText("", 1)
                    ic.finishComposingText()
                }
                ic.endBatchEdit()
            } finally {
                applyingResponse = false
            }
        }

        if (!response.isComposing) {
            expandedCandidates = false
        }
        if (prevComposing != response.isComposing) {
            updateInputViewShown()
        }
        candidateStrip?.render(response)
        updateExpandedOverlay()
    }

    private fun commitDirectText(text: String) {
        val ic = currentInputConnection ?: return
        applyingResponse = true
        try {
            ic.commitText(text, 1)
        } finally {
            applyingResponse = false
        }
        if (sessionId != 0L && text.isNotEmpty()) {
            val cp = Character.codePointBefore(text, text.length)
            NativeEngine.setContextChar(sessionId, cp)
        }
    }

    private fun syncContextCharFromHost() {
        if (sessionId == 0L || lastResponse.isComposing) return
        val ic = currentInputConnection ?: return
        val before = ic.getTextBeforeCursor(2, 0)
        if (before.isNullOrEmpty()) {
            NativeEngine.setContextChar(sessionId, 0)
        } else {
            val cp = Character.codePointBefore(before, before.length)
            NativeEngine.setContextChar(sessionId, cp)
        }
    }

    // ---- Editor Inspection & Chrome Updates ----

    private fun configureForEditor(info: EditorInfo?) {
        val inputType = info?.inputType ?: InputType.TYPE_CLASS_TEXT
        val klass = inputType and InputType.TYPE_MASK_CLASS
        val variation = inputType and InputType.TYPE_MASK_VARIATION

        when (klass) {
            InputType.TYPE_CLASS_NUMBER,
            InputType.TYPE_CLASS_PHONE,
            InputType.TYPE_CLASS_DATETIME -> {
                isEnglishMode = true
                currentPage = KeyboardPage.NUMERIC
            }
            else -> {
                val forceEnglish = variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_URI ||
                    variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS
                isEnglishMode = forceEnglish
                currentPage = if (forceEnglish) KeyboardPage.ENGLISH_QWERTY else KeyboardPage.CHINESE_QWERTY
            }
        }
        shiftState = ShiftState.OFF

        val imeOptions = info?.imeOptions ?: EditorInfo.IME_ACTION_NONE
        val noEnterAction = (imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0
        currentEnterAction = if (noEnterAction) {
            EditorInfo.IME_ACTION_NONE
        } else {
            imeOptions and EditorInfo.IME_MASK_ACTION
        }
        currentEnterLabel = when (currentEnterAction) {
            EditorInfo.IME_ACTION_SEARCH -> "搜索"
            EditorInfo.IME_ACTION_SEND -> "发送"
            EditorInfo.IME_ACTION_GO -> "前往"
            EditorInfo.IME_ACTION_NEXT -> "下一项"
            EditorInfo.IME_ACTION_DONE -> "完成"
            else -> "换行"
        }
    }

    private fun isMultilineEditor(info: EditorInfo?): Boolean {
        val flags = (info?.inputType ?: 0) and InputType.TYPE_MASK_FLAGS
        return (flags and InputType.TYPE_TEXT_FLAG_MULTI_LINE) != 0
    }

    private fun resolveDarkMode(): Boolean = when (snapshot.shellPrefs.themeMode) {
        KeyboardThemeMode.DARK -> true
        KeyboardThemeMode.LIGHT -> false
        KeyboardThemeMode.SYSTEM -> {
            val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            night == Configuration.UI_MODE_NIGHT_YES
        }
    }

    private fun refreshKeyboardChrome() {
        val isDark = resolveDarkMode()
        val scheme = snapshot.activeScheme
        val cfg = snapshot.config
        val prefs = snapshot.shellPrefs

        val keyboardBg = if (isDark) 0xFF141919.toInt() else 0xFFE3E9E8.toInt()
        rootContainer?.setBackgroundColor(keyboardBg)
        window?.window?.let { win ->
            WindowCompat.getInsetsController(win, win.decorView).isAppearanceLightNavigationBars = !isDark
        }

        candidateStrip?.apply {
            applyTheme(isDark)
            updateMeta(
                schemes = snapshot.schemes,
                activeScheme = scheme,
                chinesePunct = cfg.isChinesePunct,
                statusMessage = if (snapshot.loading) "初始化中…" else snapshot.error,
            )
            render(lastResponse)
        }

        val rows = KeyboardLayoutBuilder.buildRows(
            page = currentPage,
            shiftState = shiftState,
            showNumberRow = prefs.showNumberRow,
            showShuangpinHints = prefs.showShuangpinHints,
            activeSchemeDir = scheme?.dir,
            activeSchemeName = scheme?.name ?: "嗨输入法",
            activeCodeType = scheme?.codeType ?: CodeType.XINGMA,
            chinesePunct = cfg.isChinesePunct,
            enterLabel = currentEnterLabel,
        )
        keyboardView?.updateLayout(
            newRows = rows,
            isDark = isDark,
            rowHeightDp = prefs.heightPreset.rowHeightDp,
            hapticEnabled = prefs.hapticFeedback,
            previewEnabled = prefs.keyPreviewPopup,
        )
        updateExpandedOverlay()
    }

    private fun updateExpandedOverlay() {
        val overlay = expandedOverlay ?: return
        val grid = expandedGrid ?: return
        val kb = keyboardView ?: return
        if (!expandedCandidates || lastResponse.candidates.isEmpty()) {
            overlay.visibility = View.GONE
            kb.visibility = View.VISIBLE
            candidateStrip?.resetExpanded()
            return
        }
        val isDark = resolveDarkMode()
        overlay.setBackgroundColor(if (isDark) 0xFF141919.toInt() else 0xFFE3E9E8.toInt())
        grid.removeAllViews()

        val cardFill = if (isDark) 0xFF232C2C.toInt() else 0xFFFFFFFF.toInt()
        val accentBorder = if (isDark) 0xFF17A99A.toInt() else 0xFF0E8078.toInt()
        val primaryText = if (isDark) 0xFFF1F5F5.toInt() else 0xFF15201F.toInt()
        val secondaryText = if (isDark) 0xFF90A4AE.toInt() else 0xFF5C6F6D.toInt()

        lastResponse.candidates.forEachIndexed { idx, candidate ->
            val focused = idx == lastResponse.focus
            val cell = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                setPadding(dp(8), dp(10), dp(8), dp(10))
                background = GradientDrawable().apply {
                    cornerRadius = dp(10).toFloat()
                    setColor(cardFill)
                    if (focused) setStroke(dp(1), accentBorder)
                }
                layoutParams = GridLayout.LayoutParams().apply {
                    width = 0
                    height = GridLayout.LayoutParams.WRAP_CONTENT
                    columnSpec = GridLayout.spec(GridLayout.UNDEFINED, 1f)
                }
                setOnClickListener { onSelectCandidate(idx) }
            }
            cell.addView(TextView(this).apply {
                text = "${idx + 1}. ${candidate.text}"
                setTextColor(primaryText)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
                gravity = Gravity.CENTER
            })
            if (candidate.comment.isNotEmpty()) {
                cell.addView(TextView(this).apply {
                    text = candidate.comment
                    setTextColor(secondaryText)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 11f)
                    gravity = Gravity.CENTER
                })
            }
            grid.addView(cell)
        }

        kb.visibility = View.INVISIBLE
        overlay.visibility = View.VISIBLE
    }

    private fun makeFooterButton(label: String, onClick: () -> Unit): TextView =
        TextView(this).apply {
            text = label
            setTextColor(0xFF0E8078.toInt())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(dp(16), dp(8), dp(16), dp(8))
            setOnClickListener { onClick() }
        }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
}
