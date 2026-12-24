package com.hime.ime.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Card
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.hime.ime.engine.CodeType
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.KeyboardHeightPreset
import com.hime.ime.engine.KeyboardThemeMode
import com.hime.ime.engine.ShellPreferences
import com.hime.ime.engine.SwipeBindings
import com.hime.ime.switchless.SwitchlessManager
import kotlin.math.roundToInt

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(
    snapshot: EngineSnapshot,
    openSwitchlessTrigger: Int = 0,
) {
    val cfg = snapshot.config
    val prefs = snapshot.shellPrefs
    val codeType = cfg.resolvedCodeType
    val isSentence = codeType == CodeType.XINGMA_SENTENCE
    val isShuangpin = codeType == CodeType.SHUANGPIN
    val switchlessState by SwitchlessManager.state.collectAsState()
    var showSwipeEditor by remember { mutableStateOf(false) }
    var showSwitchlessDialog by remember { mutableStateOf(false) }

    androidx.compose.runtime.LaunchedEffect(openSwitchlessTrigger) {
        if (openSwitchlessTrigger > 0) {
            showSwitchlessDialog = true
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // 0. Switchless input & BYOK quick card
        SectionCard("免切换输入与 BYOK") {
            val sl = switchlessState.settings
            SwitchSettingRow(
                title = "启用免切换输入（ASCII 直通 + 实时预览）",
                subtitle = if (sl.hasByokConfigured) {
                    "已配置 BYOK (${sl.model}) · 顶栏支持实时预览、智能本地/AI 分流、润色与撤销"
                } else {
                    "纯 ASCII 直通配合顶栏实时预览；可继续配置 BYOK 实现多语言/混输/润色"
                },
                checked = sl.enabled,
                onCheckedChange = { SwitchlessManager.setEnabled(it) },
            )
            OutlinedButton(
                onClick = { showSwitchlessDialog = true },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("配置免切换、多语言与 BYOK API…")
            }
        }

        // 1. Input scheme selection
        SectionCard("方案码表") {
            if (snapshot.schemes.isEmpty()) {
                Text(
                    "暂无可用方案",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                snapshot.schemes.forEachIndexed { idx, scheme ->
                    val selected = scheme.dir == snapshot.activeSchemeDir
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable(enabled = !snapshot.loading) {
                                HimeEngineManager.selectScheme(scheme.dir)
                            }
                            .padding(vertical = 6.dp),
                    ) {
                        RadioButton(
                            selected = selected,
                            onClick = {
                                if (!snapshot.loading) HimeEngineManager.selectScheme(scheme.dir)
                            },
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "${scheme.name}  [${scheme.codeType.label}]",
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                            )
                            val desc = buildString {
                                if (scheme.describe.isNotBlank()) append(scheme.describe)
                                if (scheme.author.isNotBlank()) {
                                    if (isNotEmpty()) append(" · ")
                                    append("作者：${scheme.author}")
                                }
                            }
                            if (desc.isNotEmpty()) {
                                Text(
                                    text = desc,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                    if (idx < snapshot.schemes.lastIndex) {
                        HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
                    }
                }
            }
        }

        // 2. Encoding behavior (mirrors macOS Preferences 编码组)
        SectionCard("编码与上屏") {
            StatusKeyValue("编码类型（只读）", codeType.label)
            StatusKeyValue("用户模型学习（由方案决定）", if (cfg.userNgram) "学习中" else "未启用")
            HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

            SliderSettingRow(
                title = "最大码长",
                subtitle = if (isSentence) "形码整句模式不按词码长截断" else "单条编码允许的最大字母数",
                value = cfg.maxCodeLen,
                range = 1..32,
                enabled = !isSentence,
                onValueChangeFinished = { v -> HimeEngineManager.updateConfig { it.copy(maxCodeLen = v) } },
            )
            SwitchSettingRow(
                title = "自动上屏",
                subtitle = if (isSentence) "整句概率/空码自动上屏" else "码长达标且候选唯一时自动提交",
                checked = cfg.autoCommit,
                onCheckedChange = { checked -> HimeEngineManager.updateConfig { it.copy(autoCommit = checked) } },
            )
            SliderSettingRow(
                title = "自动上屏码长",
                subtitle = "仅在非整句且开启自动上屏时生效",
                value = cfg.autoCommitLength,
                range = 1..32,
                enabled = !isSentence && cfg.autoCommit,
                onValueChangeFinished = { v -> HimeEngineManager.updateConfig { it.copy(autoCommitLength = v) } },
            )
            SliderSettingRow(
                title = "顶屏码长",
                subtitle = "0 为关闭；输入第 N 码时提交前 N-1 码候选",
                value = cfg.commitNextCode,
                range = 0..8,
                enabled = !isSentence,
                onValueChangeFinished = { v ->
                    val normalized = if (v == 1) 0 else v
                    HimeEngineManager.updateConfig { it.copy(commitNextCode = normalized) }
                },
            )
            SwitchSettingRow(
                title = "双拼编码区显示全拼",
                subtitle = "开启后将双拼原码转换为全拼显示（仅双拼方案生效）",
                checked = cfg.shuangpinPreeditPinyin,
                enabled = isShuangpin,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(shuangpinPreeditPinyin = checked) }
                },
            )
        }

        // 3. Punctuation & smart typography
        SectionCard("标点与智能排版") {
            SwitchSettingRow(
                title = "中文标点",
                subtitle = "开启后自动输出全角标点与配对中文引号",
                checked = cfg.isChinesePunct,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(asciiPunct = if (checked) 1 else 0) }
                },
            )
            SwitchSettingRow(
                title = "英文/数字后使用英文标点",
                subtitle = "紧随字母/数字的首个标点暂存半角（如 12:30），连按两次切中文标点",
                checked = cfg.englishPunctAfterAlnum,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(englishPunctAfterAlnum = checked) }
                },
            )
            SwitchSettingRow(
                title = "使用分号 / 引号二三选",
                subtitle = "有候选时 ; 选第 2 项、' 选第 3 项",
                checked = cfg.semicolonQuoteSelect,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(semicolonQuoteSelect = checked) }
                },
            )
            SwitchSettingRow(
                title = "中英文/数字间自动加空格",
                subtitle = "在汉字与半角英文/数字边界自动补半角空格（如「使用 Rust 重写」）",
                checked = cfg.autoSpace,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(autoSpace = checked) }
                },
            )
        }

        // 4. Candidate bar & touch keyboard shell preferences
        SectionCard("候选栏与键盘外观") {
            SliderSettingRow(
                title = "每页候选数量",
                subtitle = "每页候选数及数字选词键 1–N 数量",
                value = cfg.pageSize,
                range = 2..9,
                enabled = true,
                onValueChangeFinished = { v -> HimeEngineManager.updateConfig { it.copy(pageSize = v) } },
            )
            SwitchSettingRow(
                title = "输入码仅在候选栏显示",
                subtitle = "关闭时同时在宿主输入框内嵌显示组字编码",
                checked = cfg.showCodeInWindow,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateConfig { it.copy(showCodeInWindow = checked) }
                },
            )

            Text("键盘主题", style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KeyboardThemeMode.entries.forEach { mode ->
                    FilterChip(
                        selected = prefs.themeMode == mode,
                        onClick = { HimeEngineManager.updateShellPreferences { it.copy(themeMode = mode) } },
                        label = { Text(mode.label) },
                    )
                }
            }

            Spacer(Modifier.height(4.dp))
            Text("键盘高度", style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                KeyboardHeightPreset.entries.forEach { preset ->
                    FilterChip(
                        selected = prefs.heightPreset == preset,
                        onClick = { HimeEngineManager.updateShellPreferences { it.copy(heightPreset = preset) } },
                        label = { Text(preset.label) },
                    )
                }
            }

            SwitchSettingRow(
                title = "顶部独立数字行",
                subtitle = "在 26 键上方显示 1–0 行，方便数字选词与快捷输入",
                checked = prefs.showNumberRow,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(showNumberRow = checked) }
                },
            )
            SwitchSettingRow(
                title = "双拼键位韵母提示",
                subtitle = "在小鹤/自然码双拼下，于键帽右上角显示对应韵母/声母提示",
                checked = prefs.showShuangpinHints,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(showShuangpinHints = checked) }
                },
            )
            SwitchSettingRow(
                title = "按键触感反馈",
                subtitle = "点击键盘时触发轻微震动反馈",
                checked = prefs.hapticFeedback,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(hapticFeedback = checked) }
                },
            )
            SwitchSettingRow(
                title = "按键气泡预览",
                subtitle = "按下字母或符号键时在上方弹出放大气泡",
                checked = prefs.keyPreviewPopup,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(keyPreviewPopup = checked) }
                },
            )
        }

        // 5. Touch gestures & customizable up/down swipe symbols
        SectionCard("键盘手势与上下划符号") {
            Text(
                text = "• 空格长按（${prefs.spaceVoiceLongPressMs} ms）：按住说话，松手转写，上滑取消，右滑锁定免提\n" +
                    "• 空格左右划：丝滑定位光标\n" +
                    "• 退格左/右划：无编码时逐字删除/撤销删除；有编码时逐编码删除/撤销删除\n" +
                    "• 退格上划：无编码时删至行首；有编码时直接清空编码\n" +
                    "• 主键盘上下划：快速输入 ;（快符/次选）、/、//（灵活造词）与常用符号",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = "空格长按触发语音时长",
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    Text(
                        text = "${prefs.spaceVoiceLongPressMs} ms",
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                Slider(
                    value = prefs.spaceVoiceLongPressMs.toFloat(),
                    onValueChange = { raw ->
                        val snapped = ShellPreferences.clampSpaceVoiceLongPressMs(raw.roundToInt())
                        if (snapped != prefs.spaceVoiceLongPressMs) {
                            HimeEngineManager.updateShellPreferences {
                                it.copy(spaceVoiceLongPressMs = snapped)
                            }
                        }
                    },
                    valueRange = ShellPreferences.MIN_SPACE_VOICE_LONG_PRESS_MS.toFloat()..
                        ShellPreferences.MAX_SPACE_VOICE_LONG_PRESS_MS.toFloat(),
                    steps = ((ShellPreferences.MAX_SPACE_VOICE_LONG_PRESS_MS -
                        ShellPreferences.MIN_SPACE_VOICE_LONG_PRESS_MS) /
                        ShellPreferences.STEP_SPACE_VOICE_LONG_PRESS_MS) - 1,
                )
            }
            HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
            SwitchSettingRow(
                title = "启用主键盘上下划输入符号",
                subtitle = "在 26 键与逗号/句号键上划或下划快速输入符号（无需等待长按）",
                checked = prefs.swipeSymbolsEnabled,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(swipeSymbolsEnabled = checked) }
                },
            )
            SwitchSettingRow(
                title = "键帽显示上下划符号提示",
                subtitle = "在按键上方和下方显示对应的上划/下划符号",
                checked = prefs.showSwipeHints,
                enabled = prefs.swipeSymbolsEnabled,
                onCheckedChange = { checked ->
                    HimeEngineManager.updateShellPreferences { it.copy(showSwipeHints = checked) }
                },
            )
            val customCount = SwipeBindings.customizedCount(prefs.customSwipeBindings)
            OutlinedButton(
                onClick = { showSwipeEditor = true },
                enabled = prefs.swipeSymbolsEnabled,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    if (customCount > 0) {
                        "自定义主键盘上下划符号（已自定义 $customCount 键）"
                    } else {
                        "自定义主键盘上下划符号（当前：默认方案）"
                    }
                )
            }
        }
    }

    if (showSwipeEditor) {
        SwipeBindingsEditorDialog(
            overrides = prefs.customSwipeBindings,
            onDismiss = { showSwipeEditor = false },
        )
    }

    if (showSwitchlessDialog) {
        SwitchlessSettingsDialog(
            onDismiss = { showSwitchlessDialog = false },
        )
    }
}

@Composable
internal fun SectionCard(
    title: String,
    content: @Composable () -> Unit,
) {
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.primary,
            )
            content()
        }
    }
}

@Composable
internal fun SwitchSettingRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    enabled: Boolean = true,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.Medium,
                color = if (enabled) MaterialTheme.colorScheme.onSurface
                else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.45f),
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = if (enabled) 1f else 0.5f),
            )
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange, enabled = enabled)
    }
}

@Composable
internal fun SliderSettingRow(
    title: String,
    subtitle: String,
    value: Int,
    range: IntRange,
    enabled: Boolean,
    onValueChangeFinished: (Int) -> Unit,
) {
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.Medium,
                color = if (enabled) MaterialTheme.colorScheme.onSurface
                else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.45f),
            )
            Text(
                text = value.toString(),
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = if (enabled) MaterialTheme.colorScheme.primary
                else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Text(
            text = subtitle,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Slider(
            value = value.toFloat(),
            onValueChange = { onValueChangeFinished(it.roundToInt().coerceIn(range.first, range.last)) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            steps = (range.last - range.first - 1).coerceAtLeast(0),
            enabled = enabled,
        )
    }
}
