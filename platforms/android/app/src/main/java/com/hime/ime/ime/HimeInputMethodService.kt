package com.hime.ime.ime

import android.content.Intent
import android.content.res.Configuration
import android.graphics.drawable.GradientDrawable
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.SystemClock
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyCharacterMap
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
import com.hime.ime.engine.EngineConfig
import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.KeyMapper
import com.hime.ime.engine.KeyboardThemeMode
import com.hime.ime.engine.NativeEngine
import com.hime.ime.engine.SwipeBindings
import com.hime.ime.switchless.SwitchlessApplyOutcome
import com.hime.ime.switchless.SwitchlessManager
import com.hime.ime.switchless.SwitchlessRevertOutcome
import com.hime.ime.switchless.SwitchlessUiState
import com.hime.ime.ui.MainActivity
import com.hime.ime.voice.VoiceLiveStatus
import com.hime.ime.voice.VoiceManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * Stateless Android `InputMethodService` shell for Hime (AGENTS.md §1).
 *
 * All typing state (encoding, candidate list, focus, pagination, preedit
 * delete-undo, punctuation pairing, smart spacing, Shuangpin/Sentence decoding)
 * lives 100% in Rust (`crates/hime-core`). This service forwards soft/hardware
 * keys and gestures to `NativeEngine.processKey` and blindly renders the
 * returned `EngineResponse`.
 */
class HimeInputMethodService : InputMethodService(),
    HimeKeyboardView.Listener,
    CandidateStripView.Listener,
    VoicePanelView.Listener {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private var sessionId: Long = 0L
    private var snapshot: EngineSnapshot = EngineSnapshot()
    private var lastResponse: EngineResponse = EngineResponse.EMPTY
    private var applyingResponse: Boolean = false
    private var inHostEditGesture: Boolean = false
    private var backspaceSwipePreeditMode: Boolean = false
    private var lastHostUndoEditMs: Long = 0L
    private var switchlessState: SwitchlessUiState = SwitchlessUiState()
    private var isPasswordOrNumericEditor: Boolean = false
    private var lastHardwareCapsTapMs: Long = 0L
    private var pendingCapsTapJob: kotlinx.coroutines.Job? = null

    // Editor-side host text undo buffer (never IME typing/preedit state)
    private val hostUndoStack = HostDeleteUndoStack()

    // Pure UI layout state (never typing state)
    private var currentPage: KeyboardPage = KeyboardPage.CHINESE_QWERTY
    private var isEnglishMode: Boolean = false
    private var shiftState: ShiftState = ShiftState.OFF
    private var expandedCandidates: Boolean = false
    private var currentEnterAction: Int = EditorInfo.IME_ACTION_NONE
    private var currentEnterLabel: String = "换行"

    private var rootFrame: FrameLayout? = null
    private var candidateStrip: CandidateStripView? = null
    private var bodyDeck: FrameLayout? = null
    private var keyboardView: HimeKeyboardView? = null
    private var overlayView: KeyboardOverlayView? = null
    private var expandedOverlay: LinearLayout? = null
    private var expandedGrid: GridLayout? = null
    private var voicePanel: VoicePanelView? = null

    override fun onCreate() {
        super.onCreate()
        HimeEngineManager.initialize(this)
        VoiceManager.initialize(this)
        serviceScope.launch {
            HimeEngineManager.state.collectLatest { newState ->
                snapshot = newState
                if (newState.ready && sessionId == 0L) {
                    sessionId = NativeEngine.createSession()
                }
                refreshKeyboardChrome()
            }
        }
        serviceScope.launch {
            VoiceManager.state.collectLatest { voiceState ->
                voicePanel?.render(voiceState)
            }
        }
        serviceScope.launch {
            SwitchlessManager.state.collectLatest { slState ->
                switchlessState = slState
                candidateStrip?.updateSwitchlessState(slState)
            }
        }
    }

    private val isSwitchlessActive: Boolean
        get() = switchlessState.settings.enabled && !isPasswordOrNumericEditor && currentPage != KeyboardPage.NUMERIC

    override fun onDestroy() {
        VoiceManager.cancelDictation()
        serviceScope.cancel()
        if (sessionId != 0L) {
            NativeEngine.destroySession(sessionId)
            sessionId = 0L
        }
        HimeEngineManager.flushPersistenceAsync()
        super.onDestroy()
    }

    override fun onCreateInputView(): View {
        val contentColumn = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            )
        }

        val strip = CandidateStripView(this).apply {
            listener = this@HimeInputMethodService
        }
        val overlay = KeyboardOverlayView(this)
        val kb = HimeKeyboardView(this).apply {
            listener = this@HimeInputMethodService
            overlayView = overlay
            isComposingProvider = { !isEnglishMode && lastResponse.isComposing }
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
        val expandedPanel = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
            addView(scroll)
            addView(pagingFooter)
        }

        val voiceOverlay = VoicePanelView(this).apply {
            listener = this@HimeInputMethodService
        }

        val deck = PrimarySizedFrameLayout(
            this,
            primary = kb,
            overlays = listOf(expandedPanel, voiceOverlay),
        ).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
            addView(kb)
            addView(expandedPanel)
            addView(voiceOverlay)
        }

        contentColumn.addView(strip)
        contentColumn.addView(deck)

        val frame = PrimarySizedFrameLayout(
            this,
            primary = contentColumn,
            overlays = listOf(overlay),
        ).apply {
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            )
            clipChildren = false
            clipToPadding = false
            addView(contentColumn)
            addView(overlay)
        }

        // Android 15+ (API 35) edge-to-edge IME windows draw the 48dp system
        // IME nav bar (collapse chevron + globe switcher) over the bottom of
        // the input area; reserve at least 48dp on API 35+ so the bottom row
        // sits cleanly above system controls.
        ViewCompat.setOnApplyWindowInsetsListener(frame) { view, insets ->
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

        rootFrame = frame
        candidateStrip = strip
        bodyDeck = deck
        keyboardView = kb
        overlayView = overlay
        expandedOverlay = expandedPanel
        expandedGrid = grid
        voicePanel = voiceOverlay
        voiceOverlay.render(VoiceManager.state.value)

        refreshKeyboardChrome()
        ViewCompat.requestApplyInsets(frame)
        return frame
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (!restarting) {
            endCompositionThroughEngine()
            SwitchlessManager.resetDraft(sessionId, keepRevert = false)
            hostUndoStack.clear()
        }
        configureForEditor(attribute)
        syncContextCharFromHost()
        refreshKeyboardChrome()
    }

    override fun onStartInputView(info: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        VoiceManager.refreshPermissionStatus(this)
        configureForEditor(info)
        syncContextCharFromHost()
        refreshKeyboardChrome()
    }

    override fun onFinishInputView(finishingInput: Boolean) {
        VoiceManager.cancelDictation()
        SwitchlessManager.cancelInFlight(sessionId)
        SwitchlessManager.resetDraft(sessionId, keepRevert = false)
        endCompositionThroughEngine()
        expandedCandidates = false
        overlayView?.clearAllImmediate()
        candidateStrip?.render(EngineResponse.EMPTY)
        HimeEngineManager.flushPersistenceAsync()
        super.onFinishInputView(finishingInput)
    }

    override fun onFinishInput() {
        endCompositionThroughEngine()
        hostUndoStack.clear()
        if (sessionId != 0L) {
            NativeEngine.setContextChar(sessionId, 0)
        }
        lastResponse = EngineResponse.EMPTY
        expandedCandidates = false
        overlayView?.clearAllImmediate()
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
        if (applyingResponse || inHostEditGesture) return
        val movedOutsideComposition = candidatesStart == -1 && candidatesEnd == -1 &&
            (oldSelStart != newSelStart || oldSelEnd != newSelEnd)
        if (movedOutsideComposition) {
            // Ignore asynchronous selection callbacks emitted by our own Backspace / undo edits.
            if (SystemClock.uptimeMillis() - lastHostUndoEditMs > 300L) {
                hostUndoStack.clear()
            }
            if (lastResponse.isComposing) {
                // User tapped elsewhere in the text box: end composition cleanly through Rust.
                endCompositionThroughEngine()
            }
            if (isSwitchlessActive) {
                SwitchlessManager.resetDraft(sessionId, keepRevert = true)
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
        // Switchless mode hardware keyboard support:
        // - Caps Lock single-tap = Smart Convert, double-tap = Action Menu
        // - Alt + Enter = immediate Force-AI Convert
        // - Action Menu keys 1/2/3/Esc and busy Esc cancel
        // - All ordinary keys pass straight through to host while mirroring into Rust Shadow Buffer!
        if (isSwitchlessActive && ensureSessionReady()) {
            if (switchlessState.polishOptions.isNotEmpty()) {
                when (keyCode) {
                    KeyEvent.KEYCODE_ESCAPE -> {
                        onSwitchlessCancel()
                        return true
                    }
                    KeyEvent.KEYCODE_1, KeyEvent.KEYCODE_2, KeyEvent.KEYCODE_3, KeyEvent.KEYCODE_4 -> {
                        val idx = keyCode - KeyEvent.KEYCODE_1
                        if (idx < switchlessState.polishOptions.size) {
                            onSwitchlessPickPolishOption(idx)
                            return true
                        }
                    }
                }
            }
            if (switchlessState.explanationText != null && keyCode == KeyEvent.KEYCODE_ESCAPE) {
                onSwitchlessCancel()
                return true
            }
            if (switchlessState.actionMenuOpen) {
                when (keyCode) {
                    KeyEvent.KEYCODE_ESCAPE -> {
                        onSwitchlessCancel()
                        return true
                    }
                    KeyEvent.KEYCODE_1 -> {
                        onSwitchlessConvert(forceAi = true)
                        return true
                    }
                    KeyEvent.KEYCODE_2 -> {
                        onSwitchlessPolish()
                        return true
                    }
                    KeyEvent.KEYCODE_3 -> {
                        onSwitchlessExplain()
                        return true
                    }
                    KeyEvent.KEYCODE_4 -> {
                        onSwitchlessRevert()
                        return true
                    }
                }
            }
            if (switchlessState.busyTitle != null && keyCode == KeyEvent.KEYCODE_ESCAPE) {
                onSwitchlessCancel()
                return true
            }
            if (keyCode == KeyEvent.KEYCODE_ENTER && event.isAltPressed && !event.isCtrlPressed) {
                onSwitchlessConvert(forceAi = true)
                return true
            }
            if (keyCode == KeyEvent.KEYCODE_CAPS_LOCK) {
                if (event.repeatCount == 0) {
                    if (event.isShiftPressed) {
                        pendingCapsTapJob?.cancel()
                        onSwitchlessConvert(forceAi = true)
                    } else {
                        handleHardwareCapsLockTap()
                    }
                }
                return true
            }
            val unshifted = event.getUnicodeChar(0)
            val mapped = KeyMapper.mapHardwareKey(
                androidKeyCode = keyCode,
                metaState = event.metaState,
                unicodeChar = event.unicodeChar,
                unshiftedUnicodeChar = unshifted,
            )
            if (mapped != null) {
                val json = NativeEngine.processKey(sessionId, mapped.keyCode, mapped.modifiers)
                EngineResponse.fromJson(json)?.let { resp ->
                    SwitchlessManager.onPreviewUpdated(resp.switchless)
                }
            } else {
                SwitchlessManager.resetDraft(sessionId, keepRevert = true)
            }
            return super.onKeyDown(keyCode, event)
        }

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
            is KeyAction.SwipeSymbol -> handleSwipeSymbol(action.text)
            is KeyAction.Backspace -> handleBackspace()
            is KeyAction.Space -> handleSpace()
            is KeyAction.Enter -> handleEnter()
            is KeyAction.Ascii -> handleSoftAscii(action.ch)
            is KeyAction.StartVoice -> onTriggerVoice()
        }
    }

    // ---- Spacebar Long-Press Voice Dictation & VoicePanel Callbacks ----

    override fun onSpaceVoiceStart() {
        startVoiceDictation(holding = true)
    }

    override fun onSpaceVoiceUpdate(cancelArmed: Boolean, lockArmed: Boolean) {
        VoiceManager.updateHoldGesture(cancelArmed = cancelArmed, lockArmed = lockArmed)
    }

    override fun onSpaceVoiceEnd(cancelled: Boolean, locked: Boolean) {
        when {
            cancelled -> VoiceManager.cancelDictation()
            locked -> VoiceManager.lockHandsFree()
            else -> VoiceManager.finishDictation()
        }
    }

    override fun onTriggerVoice() {
        val status = VoiceManager.state.value.liveStatus
        when (status) {
            is VoiceLiveStatus.Recording -> VoiceManager.finishDictation()
            is VoiceLiveStatus.Transcribing -> VoiceManager.cancelDictation()
            else -> startVoiceDictation(holding = false)
        }
    }

    override fun onVoiceFinish() {
        VoiceManager.finishDictation()
    }

    override fun onVoiceCancel() {
        VoiceManager.cancelDictation()
    }

    override fun onVoiceLock() {
        VoiceManager.lockHandsFree()
    }

    override fun onVoiceOpenSettings() {
        onOpenVoiceSettings()
    }

    override fun onVoiceRequestPermission() {
        VoiceManager.cancelDictation()
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            putExtra(MainActivity.EXTRA_OPEN_TAB, MainActivity.TAB_VOICE)
            putExtra(MainActivity.EXTRA_REQUEST_MIC_PERMISSION, true)
        }
        startActivity(intent)
    }

    private fun startVoiceDictation(holding: Boolean) {
        if (!isEnglishMode && lastResponse.isComposing) {
            if (lastResponse.candidates.isNotEmpty()) {
                sendKeyToEngine(NativeEngine.KEY_SPACE, 0)
            } else {
                endCompositionThroughEngine()
            }
        }
        flushPendingPunct()
        expandedCandidates = false
        updateExpandedOverlay()

        val pkg = currentInputEditorInfo?.packageName
        VoiceManager.startDictation(
            holding = holding,
            rawMode = false,
            appName = pkg,
        ) { text ->
            serviceScope.launch {
                commitDirectText(text)
            }
        }
    }

    // ---- Spacebar Cursor Positioning Gestures ----

    override fun onSpaceCursorStart() {
        inHostEditGesture = true
        hostUndoStack.clear()
        if (isSwitchlessActive && sessionId != 0L) {
            SwitchlessManager.resetDraft(sessionId, keepRevert = true)
        }
        if (!isEnglishMode && lastResponse.isComposing) {
            if (lastResponse.candidates.isNotEmpty()) {
                sendKeyToEngine(NativeEngine.KEY_SPACE, 0)
            } else {
                sendKeyToEngine(NativeEngine.KEY_ESCAPE, 0)
            }
        }
        flushPendingPunct()
    }

    override fun onSpaceCursorStep(direction: Int) {
        val ic = currentInputConnection ?: return
        val keyCode = if (direction < 0) KeyEvent.KEYCODE_DPAD_LEFT else KeyEvent.KEYCODE_DPAD_RIGHT
        val now = SystemClock.uptimeMillis()
        val flags = KeyEvent.FLAG_SOFT_KEYBOARD or KeyEvent.FLAG_KEEP_TOUCH_MODE
        applyingResponse = true
        try {
            ic.sendKeyEvent(
                KeyEvent(
                    now,
                    now,
                    KeyEvent.ACTION_DOWN,
                    keyCode,
                    0,
                    0,
                    KeyCharacterMap.VIRTUAL_KEYBOARD,
                    0,
                    flags,
                )
            )
            ic.sendKeyEvent(
                KeyEvent(
                    now,
                    now,
                    KeyEvent.ACTION_UP,
                    keyCode,
                    0,
                    0,
                    KeyCharacterMap.VIRTUAL_KEYBOARD,
                    0,
                    flags,
                )
            )
        } finally {
            applyingResponse = false
        }
    }

    override fun onSpaceCursorEnd() {
        inHostEditGesture = false
        syncContextCharFromHost()
    }

    // ---- Backspace Swipe Gestures (Left Delete / Right Undo / Up Clear or Line-Delete) ----

    override fun onBackspaceSwipeHorizontalStart(): Boolean {
        inHostEditGesture = true
        backspaceSwipePreeditMode = !isEnglishMode && lastResponse.isComposing
        return backspaceSwipePreeditMode
    }

    override fun onBackspaceSwipeStep(direction: Int): String? {
        if (backspaceSwipePreeditMode) {
            if (direction < 0) {
                // Clamp at empty preedit so swiping left never spills into committed host text.
                if (!lastResponse.isComposing) return null
                val before = lastResponse.codeLine.ifEmpty { lastResponse.preedit }
                val resp = sendKeyToEngine(NativeEngine.KEY_BACKSPACE, 0) ?: return null
                if (!resp.handled) return null
                val after = resp.codeLine.ifEmpty { resp.preedit }
                return TextEditHelper.computePreeditStepToken(before, after).ifEmpty { "⌫" }
            } else {
                val before = lastResponse.codeLine.ifEmpty { lastResponse.preedit }
                val resp = sendKeyToEngine(NativeEngine.KEY_UNDO_DELETE, 0) ?: return null
                if (!resp.handled) return null
                val after = resp.codeLine.ifEmpty { resp.preedit }
                return TextEditHelper.computePreeditStepToken(before, after).ifEmpty { after }
            }
        }
        return if (direction < 0) {
            val removed = deleteOneHostGrapheme()
            if (removed != null && isSwitchlessActive && ensureSessionReady()) {
                val json = NativeEngine.processKey(sessionId, NativeEngine.KEY_BACKSPACE, 0)
                EngineResponse.fromJson(json)?.let { SwitchlessManager.onPreviewUpdated(it.switchless) }
            }
            removed
        } else {
            val restored = undoOneHostGrapheme()
            if (restored != null && isSwitchlessActive && sessionId != 0L) {
                SwitchlessManager.resetDraft(sessionId, keepRevert = true)
            }
            restored
        }
    }

    override fun onBackspaceSwipeHorizontalEnd() {
        inHostEditGesture = false
        backspaceSwipePreeditMode = false
        syncContextCharFromHost()
    }

    override fun onBackspaceSwipeUp() {
        if (!isEnglishMode && lastResponse.isComposing) {
            val clearKey = if (lastResponse.codeLine.isEmpty() &&
                lastResponse.candidates.isEmpty() &&
                lastResponse.preedit.length == 1
            ) {
                // Discard staged pending ASCII punctuation without committing.
                NativeEngine.KEY_BACKSPACE
            } else {
                NativeEngine.KEY_ESCAPE
            }
            sendKeyToEngine(clearKey, 0)
            syncContextCharFromHost()
            return
        }
        deleteHostToLineStart()
        if (isSwitchlessActive && sessionId != 0L) {
            SwitchlessManager.resetDraft(sessionId, keepRevert = true)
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

    private fun handleSwipeSymbol(text: String) {
        if (text.isEmpty()) return
        if (SwipeBindings.isPrintableAsciiSequence(text)) {
            for (ch in text) {
                handleSoftAscii(ch, preserveExplicitCase = true)
            }
            return
        }
        if (!isEnglishMode && lastResponse.isComposing) {
            if (lastResponse.candidates.isNotEmpty()) {
                sendKeyToEngine(NativeEngine.KEY_SPACE, 0)
            } else {
                endCompositionThroughEngine()
            }
        }
        flushPendingPunct()
        commitDirectText(text)
    }

    private fun handleSoftAscii(ch: Char, preserveExplicitCase: Boolean = false) {
        val shifted = if (preserveExplicitCase) {
            ch in 'A'..'Z'
        } else {
            val s = shiftState != ShiftState.OFF
            if (shiftState == ShiftState.ONCE) {
                shiftState = ShiftState.OFF
                refreshKeyboardChrome()
            }
            s
        }

        // Route B Switchless mode: commit pure ASCII directly to the editor and
        // mirror the keystroke into Rust's Shadow Buffer for live local preview.
        if (isSwitchlessActive && ensureSessionReady()) {
            val out = if (!preserveExplicitCase && shifted && ch in 'a'..'z') ch.uppercaseChar() else ch
            commitDirectText(out.toString())
            val mods = if (out in 'A'..'Z') NativeEngine.MOD_SHIFT else 0
            val json = NativeEngine.processKey(sessionId, out.code, mods)
            EngineResponse.fromJson(json)?.let { SwitchlessManager.onPreviewUpdated(it.switchless) }
            return
        }

        // English mode or Numeric keypad commits ASCII directly and keeps Rust's context char updated.
        if (isEnglishMode || currentPage == KeyboardPage.NUMERIC) {
            val out = if (!preserveExplicitCase && shifted && ch in 'a'..'z') ch.uppercaseChar() else ch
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
        if (isSwitchlessActive && ensureSessionReady()) {
            deleteOneHostGrapheme()
            val json = NativeEngine.processKey(sessionId, NativeEngine.KEY_BACKSPACE, 0)
            EngineResponse.fromJson(json)?.let { SwitchlessManager.onPreviewUpdated(it.switchless) }
            syncContextCharFromHost()
            return
        }
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_BACKSPACE, 0)
            if (resp != null && resp.handled) return
        }
        deleteOneHostGrapheme()
        syncContextCharFromHost()
    }

    private fun deleteOneHostGrapheme(): String? {
        val ic = currentInputConnection ?: return null
        applyingResponse = true
        lastHostUndoEditMs = SystemClock.uptimeMillis()
        return try {
            val selected = ic.getSelectedText(0)
            if (!selected.isNullOrEmpty()) {
                val text = selected.toString()
                ic.commitText("", 1)
                hostUndoStack.pushDeletedRun(text)
                TextEditHelper.lastGrapheme(text)
            } else {
                val before = ic.getTextBeforeCursor(16, 0)
                if (before.isNullOrEmpty()) return null
                val grapheme = TextEditHelper.lastGrapheme(before)
                if (grapheme.isEmpty()) return null
                ic.deleteSurroundingText(grapheme.length, 0)
                hostUndoStack.pushDeleted(grapheme)
                grapheme
            }
        } finally {
            applyingResponse = false
        }
    }

    private fun undoOneHostGrapheme(): String? {
        val ic = currentInputConnection ?: return null
        val restored = hostUndoStack.popForUndo() ?: return null
        applyingResponse = true
        lastHostUndoEditMs = SystemClock.uptimeMillis()
        try {
            ic.commitText(restored, 1)
        } finally {
            applyingResponse = false
        }
        return restored
    }

    private fun deleteHostToLineStart() {
        val ic = currentInputConnection ?: return
        applyingResponse = true
        lastHostUndoEditMs = SystemClock.uptimeMillis()
        try {
            ic.beginBatchEdit()
            val selected = ic.getSelectedText(0)
            if (!selected.isNullOrEmpty()) {
                ic.commitText("", 1)
                hostUndoStack.pushDeletedRun(selected.toString())
            }
            val removedChunks = ArrayList<String>(2)
            // Bounded loop handles even very long unwrapped lines safely.
            for (i in 0 until 8) {
                val before = ic.getTextBeforeCursor(4096, 0) ?: break
                if (before.isEmpty()) break
                val prefix = TextEditHelper.extractLinePrefixBeforeCursor(before)
                if (prefix.isEmpty()) break
                ic.deleteSurroundingText(prefix.length, 0)
                removedChunks.add(prefix)
                // If we stopped at a newline or hit start of document, we're done.
                if (before.length < 4096 || before.lastIndexOf('\n') >= 0) break
            }
            // Push deleted chunks right-to-left (chunks are already collected right-to-left)
            // so right-swiping Backspace restores characters in exact left-to-right order.
            for (chunk in removedChunks) {
                hostUndoStack.pushDeletedRun(chunk)
            }
            ic.endBatchEdit()
        } finally {
            applyingResponse = false
        }
        syncContextCharFromHost()
    }

    private fun handleSpace() {
        if (isSwitchlessActive && ensureSessionReady()) {
            commitDirectText(" ")
            val json = NativeEngine.processKey(sessionId, NativeEngine.KEY_SPACE, 0)
            EngineResponse.fromJson(json)?.let { SwitchlessManager.onPreviewUpdated(it.switchless) }
            return
        }
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_SPACE, 0)
            if (resp != null && resp.handled) return
        }
        flushPendingPunct()
        commitDirectText(" ")
    }

    private fun handleEnter() {
        if (isSwitchlessActive && sessionId != 0L) {
            SwitchlessManager.resetDraft(sessionId, keepRevert = true)
        }
        if (!isEnglishMode && lastResponse.isComposing) {
            val resp = sendKeyToEngine(NativeEngine.KEY_ENTER, 0)
            if (resp != null && resp.handled) return
        }
        flushPendingPunct()
        hostUndoStack.clear()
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

    override fun onOpenVoiceSettings() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            putExtra(MainActivity.EXTRA_OPEN_TAB, MainActivity.TAB_VOICE)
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

    override fun onTriggerQuickSymbol() {
        isEnglishMode = false
        currentPage = KeyboardPage.CHINESE_QWERTY
        // If user explicitly tapped the `; 快符` toolbar pill while quick symbols or
        // Chinese punctuation were off, enable them synchronously so `; 〔快符〕` activates at once.
        if (ensureSessionReady() &&
            (snapshot.activeScheme?.codeType == CodeType.QUANPIN ||
                snapshot.activeScheme?.codeType == CodeType.SHUANGPIN)
        ) {
            val currentCfg = EngineConfig.fromJson(NativeEngine.getConfig()) ?: snapshot.config
            if (!currentCfg.shuangpinQuickSymbols || !currentCfg.isChinesePunct) {
                val enabledCfg = currentCfg.copy(
                    asciiPunct = 1,
                    shuangpinQuickSymbols = true,
                )
                if (NativeEngine.setConfig(enabledCfg.toJson())) {
                    HimeEngineManager.refreshConfigFromEngine()
                }
            }
        }
        refreshKeyboardChrome()
        dispatchEngineOrFallback(';'.code, 0) {
            commitDirectText("；")
        }
    }

    override fun onTriggerPanacea() {
        if (isEnglishMode || !lastResponse.isComposing) return
        dispatchEngineOrFallback('/'.code, 0) { commitDirectText("/") }
        dispatchEngineOrFallback('/'.code, 0) { commitDirectText("/") }
    }

    override fun onSelectQuickSymbolKey(ch: Char) {
        dispatchEngineOrFallback(ch.code, 0) {
            commitDirectText(ch.toString())
        }
    }

    override fun onHideKeyboard() {
        requestHideSelf(0)
    }

    override fun onToggleExpandCandidates(expanded: Boolean) {
        expandedCandidates = expanded && lastResponse.candidates.isNotEmpty()
        updateExpandedOverlay()
    }

    // ---- Switchless Mode Callbacks & InputConnection In-Place Replace ----

    override fun onToggleSwitchless() {
        endCompositionThroughEngine()
        SwitchlessManager.setEnabled(!switchlessState.settings.enabled)
    }

    override fun onOpenSwitchlessSettings() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            putExtra(MainActivity.EXTRA_OPEN_TAB, MainActivity.TAB_SETTINGS)
            putExtra(MainActivity.EXTRA_OPEN_SWITCHLESS, true)
        }
        startActivity(intent)
    }

    override fun onSwitchlessConvert(forceAi: Boolean) {
        if (!ensureSessionReady()) return
        val probe = probeSwitchlessHostText()
        val pkg = currentInputEditorInfo?.packageName
        SwitchlessManager.triggerConvert(
            sessionId = sessionId,
            forceAi = forceAi,
            selectedText = probe.selectedText,
            contextBefore = probe.contextBefore,
            hostBefore = probe.hostBefore,
            appName = pkg,
            bundleId = pkg,
        ) { applied ->
            applySwitchlessReplacement(applied)
        }
    }

    override fun onSwitchlessPolish() {
        if (!ensureSessionReady()) return
        val probe = probeSwitchlessHostText()
        SwitchlessManager.triggerPolish(
            sessionId = sessionId,
            selectedText = probe.selectedText,
            contextBefore = probe.contextBefore,
            hostBefore = probe.hostBefore,
        ) { applied ->
            applySwitchlessReplacement(applied)
        }
    }

    override fun onSwitchlessExplain() {
        if (!ensureSessionReady()) return
        val probe = probeSwitchlessHostText()
        SwitchlessManager.triggerExplain(
            sessionId = sessionId,
            selectedText = probe.selectedText,
            contextBefore = probe.contextBefore,
            hostBefore = probe.hostBefore,
            appName = currentInputEditorInfo?.packageName,
        )
    }

    override fun onSwitchlessRevert() {
        if (!ensureSessionReady()) return
        SwitchlessManager.triggerRevert(sessionId) { reverted ->
            applySwitchlessRevert(reverted)
        }
    }

    override fun onSwitchlessCancel() {
        SwitchlessManager.cancelInFlight(sessionId)
        SwitchlessManager.clearTransientOverlays()
    }

    override fun onSwitchlessToggleMenu(open: Boolean) {
        SwitchlessManager.setActionMenuOpen(open)
    }

    override fun onSwitchlessPickCandidate(index: Int) {
        if (!ensureSessionReady()) return
        SwitchlessManager.pickCandidate(sessionId, index) { applied ->
            applySwitchlessReplacement(applied)
        }
    }

    override fun onSwitchlessPickPolishOption(index: Int) {
        if (!ensureSessionReady()) return
        SwitchlessManager.pickPolishOption(sessionId, index) { applied ->
            applySwitchlessReplacement(applied)
        }
    }

    override fun onSwitchlessCopyExplanation(text: String) {
        val cm = getSystemService(android.content.Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
        cm?.setPrimaryClip(android.content.ClipData.newPlainText("Hime Explanation", text))
        SwitchlessManager.clearTransientOverlays()
    }

    private fun handleHardwareCapsLockTap() {
        val now = SystemClock.uptimeMillis()
        val windowMs = switchlessState.settings.doubleTapWindowMs.coerceIn(120, 500).toLong()
        if (!switchlessState.settings.doubleTapMenu) {
            onSwitchlessConvert(forceAi = false)
            return
        }
        if (now - lastHardwareCapsTapMs <= windowMs) {
            pendingCapsTapJob?.cancel()
            pendingCapsTapJob = null
            lastHardwareCapsTapMs = 0L
            SwitchlessManager.setActionMenuOpen(!switchlessState.actionMenuOpen)
            return
        }
        lastHardwareCapsTapMs = now
        pendingCapsTapJob?.cancel()
        pendingCapsTapJob = serviceScope.launch {
            kotlinx.coroutines.delay(windowMs)
            lastHardwareCapsTapMs = 0L
            onSwitchlessConvert(forceAi = false)
        }
    }

    private data class SwitchlessHostProbe(
        val selectedText: String?,
        val contextBefore: String?,
        val hostBefore: String?,
    )

    private fun probeSwitchlessHostText(): SwitchlessHostProbe {
        val ic = currentInputConnection ?: return SwitchlessHostProbe(null, null, null)
        val selected = ic.getSelectedText(0)?.toString()?.takeIf { it.isNotEmpty() }
        val before = ic.getTextBeforeCursor(220, 0)?.toString()?.takeIf { it.isNotEmpty() }
        return SwitchlessHostProbe(selectedText = selected, contextBefore = before, hostBefore = before)
    }

    private fun applySwitchlessReplacement(applied: SwitchlessApplyOutcome) {
        val ic = currentInputConnection ?: return
        applyingResponse = true
        hostUndoStack.clear()
        try {
            ic.beginBatchEdit()
            if (applied.fromSelection) {
                ic.commitText(applied.commitText, 1)
            } else {
                val len = applied.replaceUtf16Len
                if (len > 0) {
                    val actual = ic.getTextBeforeCursor(len, 0)?.toString()
                    if (actual == applied.expectedOriginal || actual.isNullOrEmpty()) {
                        ic.deleteSurroundingText(len, 0)
                    } else if (actual.endsWith(applied.expectedOriginal)) {
                        ic.deleteSurroundingText(applied.expectedOriginal.length, 0)
                    } else {
                        ic.deleteSurroundingText(len, 0)
                    }
                }
                ic.commitText(applied.commitText, 1)
            }
            ic.endBatchEdit()
        } finally {
            applyingResponse = false
        }
        syncContextCharFromHost()
    }

    private fun applySwitchlessRevert(reverted: SwitchlessRevertOutcome) {
        val ic = currentInputConnection ?: return
        applyingResponse = true
        try {
            ic.beginBatchEdit()
            if (reverted.replaceUtf16Len > 0) {
                ic.deleteSurroundingText(reverted.replaceUtf16Len, 0)
            }
            ic.commitText(reverted.restoreText, 1)
            ic.endBatchEdit()
        } finally {
            applyingResponse = false
        }
        syncContextCharFromHost()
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

        if (!response.commitText.isNullOrEmpty()) {
            hostUndoStack.clear()
        }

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
        hostUndoStack.clear()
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
                isPasswordOrNumericEditor = true
                isEnglishMode = true
                currentPage = KeyboardPage.NUMERIC
            }
            else -> {
                val isPassword = variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
                val forceEnglish = isPassword ||
                    variation == InputType.TYPE_TEXT_VARIATION_URI ||
                    variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS
                isPasswordOrNumericEditor = isPassword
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
        rootFrame?.setBackgroundColor(keyboardBg)
        overlayView?.applyTheme(isDark)
        window?.window?.let { win ->
            WindowCompat.getInsetsController(win, win.decorView).isAppearanceLightNavigationBars = !isDark
        }

        candidateStrip?.apply {
            applyTheme(isDark)
            updateMeta(
                schemes = snapshot.schemes,
                activeScheme = scheme,
                chinesePunct = cfg.isChinesePunct,
                shuangpinPinEnable = cfg.shuangpinPinEnable,
                statusMessage = if (snapshot.loading) "初始化中…" else snapshot.error,
            )
            updateSwitchlessState(switchlessState)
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
            swipeSymbolsEnabled = prefs.swipeSymbolsEnabled,
            showSwipeHints = prefs.showSwipeHints,
            customSwipeBindings = prefs.customSwipeBindings,
        )
        keyboardView?.updateLayout(
            newRows = rows,
            isDark = isDark,
            rowHeightDp = prefs.heightPreset.rowHeightDp,
            hapticEnabled = prefs.hapticFeedback,
            previewEnabled = prefs.keyPreviewPopup,
            spaceVoiceLongPressDelayMs = prefs.spaceVoiceLongPressMs.toLong(),
        )
        voicePanel?.applyTheme(isDark)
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

    /**
     * A `FrameLayout` whose measured size is determined strictly by [primary],
     * while [overlay] is always measured to match [primary]'s exact inner bounds.
     *
     * Prevents `MATCH_PARENT` overlay children inside an `InputMethodService`
     * `WRAP_CONTENT` root from expanding to the full screen height under
     * `AT_MOST(displayHeight)` measurement.
     */
    private class PrimarySizedFrameLayout(
        context: android.content.Context,
        private val primary: View,
        private val overlays: List<View>,
    ) : FrameLayout(context) {
        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
            measureChildWithMargins(primary, widthMeasureSpec, 0, heightMeasureSpec, 0)
            val totalW = primary.measuredWidth + paddingLeft + paddingRight
            val totalH = primary.measuredHeight + paddingTop + paddingBottom
            val resolvedW = resolveSize(totalW, widthMeasureSpec)
            val resolvedH = resolveSize(totalH, heightMeasureSpec)
            setMeasuredDimension(resolvedW, resolvedH)

            val innerW = (resolvedW - paddingLeft - paddingRight).coerceAtLeast(0)
            val innerH = (resolvedH - paddingTop - paddingBottom).coerceAtLeast(0)
            val wSpec = MeasureSpec.makeMeasureSpec(innerW, MeasureSpec.EXACTLY)
            val hSpec = MeasureSpec.makeMeasureSpec(innerH, MeasureSpec.EXACTLY)
            for (ov in overlays) {
                ov.measure(wSpec, hSpec)
            }
        }
    }
}
