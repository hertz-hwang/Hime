package com.hime.ime.engine

import android.content.Context
import android.content.SharedPreferences

enum class KeyboardThemeMode(val key: String, val label: String) {
    SYSTEM("system", "跟随系统"),
    LIGHT("light", "浅色"),
    DARK("dark", "深色");

    companion object {
        fun fromKey(key: String?): KeyboardThemeMode =
            entries.firstOrNull { it.key == key } ?: SYSTEM
    }
}

enum class KeyboardHeightPreset(val key: String, val label: String, val rowHeightDp: Float) {
    COMPACT("compact", "紧凑", 44f),
    NORMAL("normal", "标准", 50f),
    TALL("tall", "宽大", 56f);

    companion object {
        fun fromKey(key: String?): KeyboardHeightPreset =
            entries.firstOrNull { it.key == key } ?: NORMAL
    }
}

data class ShellPreferences(
    val themeMode: KeyboardThemeMode = KeyboardThemeMode.SYSTEM,
    val heightPreset: KeyboardHeightPreset = KeyboardHeightPreset.NORMAL,
    val showNumberRow: Boolean = true,
    val showShuangpinHints: Boolean = true,
    val hapticFeedback: Boolean = true,
    val keyPreviewPopup: Boolean = true,
    val swipeSymbolsEnabled: Boolean = true,
    val showSwipeHints: Boolean = true,
    val spaceVoiceLongPressMs: Int = DEFAULT_SPACE_VOICE_LONG_PRESS_MS,
    val customSwipeBindings: Map<String, KeySwipeBinding> = emptyMap(),
) {
    companion object {
        const val MIN_SPACE_VOICE_LONG_PRESS_MS = 200
        const val MAX_SPACE_VOICE_LONG_PRESS_MS = 1000
        const val DEFAULT_SPACE_VOICE_LONG_PRESS_MS = 450
        const val STEP_SPACE_VOICE_LONG_PRESS_MS = 50

        fun clampSpaceVoiceLongPressMs(rawMs: Int): Int {
            val clamped = rawMs.coerceIn(MIN_SPACE_VOICE_LONG_PRESS_MS, MAX_SPACE_VOICE_LONG_PRESS_MS)
            val steps = ((clamped - MIN_SPACE_VOICE_LONG_PRESS_MS) + STEP_SPACE_VOICE_LONG_PRESS_MS / 2) /
                STEP_SPACE_VOICE_LONG_PRESS_MS
            return (MIN_SPACE_VOICE_LONG_PRESS_MS + steps * STEP_SPACE_VOICE_LONG_PRESS_MS)
                .coerceIn(MIN_SPACE_VOICE_LONG_PRESS_MS, MAX_SPACE_VOICE_LONG_PRESS_MS)
        }
    }
}

class PreferencesStore(context: Context) {
    private val prefs: SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    var selectedSchemeDir: String?
        get() = prefs.getString(KEY_SCHEME_DIR, null)
        set(value) = prefs.edit().putString(KEY_SCHEME_DIR, value).apply()

    var savedConfigJson: String?
        get() = prefs.getString(KEY_ENGINE_CONFIG, null)
        set(value) = prefs.edit().putString(KEY_ENGINE_CONFIG, value).apply()

    var customModelPath: String?
        get() = prefs.getString(KEY_MODEL_PATH, null)
        set(value) = prefs.edit().putString(KEY_MODEL_PATH, value).apply()

    var extractedAssetsStamp: String?
        get() = prefs.getString(KEY_ASSETS_STAMP, null)
        set(value) = prefs.edit().putString(KEY_ASSETS_STAMP, value).apply()

    var modelOnboardingDismissed: Boolean
        get() = prefs.getBoolean(KEY_MODEL_ONBOARDING_DISMISSED, false)
        set(value) = prefs.edit().putBoolean(KEY_MODEL_ONBOARDING_DISMISSED, value).apply()

    fun readShellPreferences(): ShellPreferences = ShellPreferences(
        themeMode = KeyboardThemeMode.fromKey(prefs.getString(KEY_THEME_MODE, null)),
        heightPreset = KeyboardHeightPreset.fromKey(prefs.getString(KEY_HEIGHT_PRESET, null)),
        showNumberRow = prefs.getBoolean(KEY_SHOW_NUMBER_ROW, true),
        showShuangpinHints = prefs.getBoolean(KEY_SHOW_SP_HINTS, true),
        hapticFeedback = prefs.getBoolean(KEY_HAPTIC, true),
        keyPreviewPopup = prefs.getBoolean(KEY_PREVIEW_POPUP, true),
        swipeSymbolsEnabled = prefs.getBoolean(KEY_SWIPE_SYMBOLS_ENABLED, true),
        showSwipeHints = prefs.getBoolean(KEY_SHOW_SWIPE_HINTS, true),
        spaceVoiceLongPressMs = ShellPreferences.clampSpaceVoiceLongPressMs(
            prefs.getInt(KEY_SPACE_VOICE_LONG_PRESS_MS, ShellPreferences.DEFAULT_SPACE_VOICE_LONG_PRESS_MS),
        ),
        customSwipeBindings = SwipeBindings.fromJson(prefs.getString(KEY_CUSTOM_SWIPE_BINDINGS, null)),
    )

    fun writeShellPreferences(value: ShellPreferences) {
        prefs.edit()
            .putString(KEY_THEME_MODE, value.themeMode.key)
            .putString(KEY_HEIGHT_PRESET, value.heightPreset.key)
            .putBoolean(KEY_SHOW_NUMBER_ROW, value.showNumberRow)
            .putBoolean(KEY_SHOW_SP_HINTS, value.showShuangpinHints)
            .putBoolean(KEY_HAPTIC, value.hapticFeedback)
            .putBoolean(KEY_PREVIEW_POPUP, value.keyPreviewPopup)
            .putBoolean(KEY_SWIPE_SYMBOLS_ENABLED, value.swipeSymbolsEnabled)
            .putBoolean(KEY_SHOW_SWIPE_HINTS, value.showSwipeHints)
            .putInt(
                KEY_SPACE_VOICE_LONG_PRESS_MS,
                ShellPreferences.clampSpaceVoiceLongPressMs(value.spaceVoiceLongPressMs),
            )
            .putString(KEY_CUSTOM_SWIPE_BINDINGS, SwipeBindings.toJson(value.customSwipeBindings))
            .apply()
    }

    companion object {
        private const val PREFS_NAME = "hime_preferences"
        private const val KEY_SCHEME_DIR = "selected_scheme_dir"
        private const val KEY_ENGINE_CONFIG = "engine_config_json"
        private const val KEY_MODEL_PATH = "custom_model_path"
        private const val KEY_ASSETS_STAMP = "extracted_assets_stamp"
        private const val KEY_MODEL_ONBOARDING_DISMISSED = "model_onboarding_dismissed"
        private const val KEY_THEME_MODE = "shell_theme_mode"
        private const val KEY_HEIGHT_PRESET = "shell_height_preset"
        private const val KEY_SHOW_NUMBER_ROW = "shell_show_number_row"
        private const val KEY_SHOW_SP_HINTS = "shell_show_sp_hints"
        private const val KEY_HAPTIC = "shell_haptic_feedback"
        private const val KEY_PREVIEW_POPUP = "shell_key_preview_popup"
        private const val KEY_SWIPE_SYMBOLS_ENABLED = "shell_swipe_symbols_enabled"
        private const val KEY_SHOW_SWIPE_HINTS = "shell_show_swipe_hints"
        private const val KEY_SPACE_VOICE_LONG_PRESS_MS = "shell_space_voice_long_press_ms"
        private const val KEY_CUSTOM_SWIPE_BINDINGS = "shell_custom_swipe_bindings"
    }
}
