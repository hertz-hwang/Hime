package com.hime.ime.ui

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.text.format.Formatter
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.ShellPreferences
import com.hime.ime.voice.VoiceHistoryEntry
import com.hime.ime.voice.VoiceManager
import com.hime.ime.voice.VoiceModelStatusEntry
import com.hime.ime.voice.VoiceOpenAIASR
import com.hime.ime.voice.VoiceOpenAiEndpoint
import com.hime.ime.voice.VoiceTextReplacement
import com.hime.ime.voice.VoiceUiState
import com.hime.ime.voice.VoiceVocabularyEntry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.roundToInt

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun VoiceScreen(
    requestMicPermissionTrigger: Int = 0,
) {
    val context = LocalContext.current
    val voiceState by VoiceManager.state.collectAsState()
    var subTab by rememberSaveable { mutableIntStateOf(0) }
    var editingEndpoint by remember { mutableStateOf<VoiceOpenAiEndpoint?>(null) }
    var showingEndpointDialog by remember { mutableStateOf(false) }
    var statusBanner by remember { mutableStateOf<String?>(null) }

    val micPermLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        VoiceManager.refreshPermissionStatus(context)
        statusBanner = if (granted) {
            "麦克风权限已开启，现在可在键盘上长按空格语音输入"
        } else {
            "未授予麦克风权限，请在系统应用设置中手动允许"
        }
    }

    val importGgufLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) {
            VoiceManager.importLocalGguf(context, uri) { _, msg ->
                statusBanner = msg
            }
        }
    }

    LaunchedEffect(requestMicPermissionTrigger) {
        if (requestMicPermissionTrigger > 0 && !voiceState.micPermissionGranted) {
            micPermLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // Sub-navigation segmented buttons
        val subTitles = listOf("模型与设置", "词表与处理", "历史记录")
        SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
            subTitles.forEachIndexed { idx, label ->
                SegmentedButton(
                    selected = subTab == idx,
                    onClick = { subTab = idx },
                    shape = SegmentedButtonDefaults.itemShape(index = idx, count = subTitles.size),
                    label = { Text(label) },
                )
            }
        }

        if (!statusBanner.isNullOrBlank()) {
            Surface(
                color = MaterialTheme.colorScheme.secondaryContainer,
                shape = MaterialTheme.shapes.medium,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                ) {
                    Text(
                        text = statusBanner!!,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { statusBanner = null }) {
                        Text("关闭")
                    }
                }
            }
        }

        when (subTab) {
            0 -> VoiceModelsAndGeneralTab(
                state = voiceState,
                onRequestMicPermission = { micPermLauncher.launch(Manifest.permission.RECORD_AUDIO) },
                onAddOpenAi = {
                    editingEndpoint = null
                    showingEndpointDialog = true
                },
                onEditOpenAi = { ep ->
                    editingEndpoint = ep
                    showingEndpointDialog = true
                },
                onImportGguf = { importGgufLauncher.launch(arrayOf("*/*")) },
            )
            1 -> VoiceVocabularyAndProcessingTab(state = voiceState)
            else -> VoiceHistoryTab(
                state = voiceState,
                onBanner = { statusBanner = it },
            )
        }
    }

    if (showingEndpointDialog) {
        OpenAiEndpointEditorDialog(
            initial = editingEndpoint,
            onDismiss = { showingEndpointDialog = false },
            onSaved = { msg ->
                showingEndpointDialog = false
                statusBanner = msg
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VoiceModelsAndGeneralTab(
    state: VoiceUiState,
    onRequestMicPermission: () -> Unit,
    onAddOpenAi: () -> Unit,
    onEditOpenAi: (VoiceOpenAiEndpoint) -> Unit,
    onImportGguf: () -> Unit,
) {
    val context = LocalContext.current
    val engineState by HimeEngineManager.state.collectAsState()
    val spaceLongPressMs = engineState.shellPrefs.spaceVoiceLongPressMs
    val settings = state.settings
    val dl = state.download
    val activeEntry = state.activeUsableModel
    val recommendedDownload = state.models.models.firstOrNull {
        !it.installed && !it.isSystem && !it.isRemote && it.badge == "recommended"
    } ?: state.models.models.firstOrNull { !it.installed && !it.isSystem && !it.isRemote }

    LazyColumn(
        verticalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier.fillMaxSize(),
    ) {
        // 1. Permission & Spacebar Gesture Guide
        item {
            Card(
                colors = CardDefaults.cardColors(
                    containerColor = if (state.micPermissionGranted) {
                        MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f)
                    } else {
                        MaterialTheme.colorScheme.errorContainer
                    },
                ),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Outlined.Mic,
                            contentDescription = null,
                            tint = if (state.micPermissionGranted) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.error
                            },
                        )
                        Text(
                            text = if (state.micPermissionGranted) "长按空格即可语音输入" else "需要授予麦克风权限",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                    Text(
                        text = "在键盘上按住空格满 $spaceLongPressMs ms 开始说话，松手自动转写上屏；按住上滑取消，右滑锁定免提。短按仍正常输入空格，左右滑动仍可定位光标。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (!state.micPermissionGranted) {
                        Button(onClick = onRequestMicPermission) {
                            Text("授予麦克风权限")
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                text = "空格长按触发时长",
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.Medium,
                                modifier = Modifier.weight(1f),
                            )
                            Text(
                                text = "$spaceLongPressMs ms",
                                style = MaterialTheme.typography.labelLarge,
                                fontFamily = FontFamily.Monospace,
                                color = MaterialTheme.colorScheme.primary,
                            )
                        }
                        Slider(
                            value = spaceLongPressMs.toFloat(),
                            onValueChange = { raw ->
                                val snapped = ShellPreferences.clampSpaceVoiceLongPressMs(raw.roundToInt())
                                if (snapped != spaceLongPressMs) {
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
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            listOf(
                                300 to "较快 300ms",
                                450 to "标准 450ms",
                                650 to "防误触 650ms",
                                850 to "较慢 850ms",
                            ).forEach { (ms, label) ->
                                FilterChip(
                                    selected = spaceLongPressMs == ms,
                                    onClick = {
                                        HimeEngineManager.updateShellPreferences {
                                            it.copy(spaceVoiceLongPressMs = ms)
                                        }
                                    },
                                    label = { Text(label) },
                                )
                            }
                        }
                    }
                }
            }
        }

        // 2. Active Model Summary + Quick Actions
        item {
            Card {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "当前语音模型",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = activeEntry?.name ?: "尚未下载本地语音模型",
                        style = MaterialTheme.typography.bodyLarge,
                        fontWeight = FontWeight.Medium,
                        color = if (activeEntry != null) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.error
                        },
                    )
                    Text(
                        text = when {
                            activeEntry == null -> "首次使用本地暂无离线模型，请点击下方「魔搭下载」获取离线语音模型，或添加自定义 OpenAI API / 选用系统语音识别。"
                            activeEntry.isRemote -> "OpenAI API · ${activeEntry.apiModel} · ${activeEntry.apiBaseUrl.ifBlank { activeEntry.localPath }}"
                            activeEntry.isSystem -> "Android 系统内置识别，免下载即开即用"
                            else -> "已安装本地模型 · ${Formatter.formatFileSize(context, activeEntry.installedBytes ?: activeEntry.expectedBytes)}"
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        if (activeEntry == null && recommendedDownload != null) {
                            Button(
                                onClick = { VoiceManager.downloadModel(recommendedDownload) },
                                enabled = !dl.isDownloading,
                            ) {
                                Text(if (dl.isDownloading) "正在下载…" else "魔搭下载推荐模型")
                            }
                            OutlinedButton(onClick = onAddOpenAi) {
                                Icon(Icons.Outlined.Add, contentDescription = null)
                                Spacer(Modifier.width(4.dp))
                                Text("添加 OpenAI API")
                            }
                        } else {
                            Button(onClick = onAddOpenAi) {
                                Icon(Icons.Outlined.Add, contentDescription = null)
                                Spacer(Modifier.width(4.dp))
                                Text("添加 OpenAI API")
                            }
                        }
                        OutlinedButton(onClick = onImportGguf) {
                            Text("导入本地 GGUF")
                        }
                        OutlinedButton(
                            onClick = {
                                runCatching {
                                    context.startActivity(
                                        Intent(Intent.ACTION_VIEW, Uri.parse(state.models.modelscopeBaseUrl)),
                                    )
                                }
                            },
                        ) {
                            Text("魔搭社区源")
                        }
                    }
                }
            }
        }

        // 3. Download Progress Banner
        if (dl.isDownloading || !dl.statusMessage.isNullOrBlank() || !dl.errorMessage.isNullOrBlank()) {
            item {
                Card(
                    colors = CardDefaults.cardColors(
                        containerColor = if (dl.errorMessage != null) {
                            MaterialTheme.colorScheme.errorContainer
                        } else {
                            MaterialTheme.colorScheme.secondaryContainer
                        },
                    ),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = dl.errorMessage ?: dl.statusMessage ?: "正在从魔搭社区下载…",
                            style = MaterialTheme.typography.bodySmall,
                            fontWeight = FontWeight.Medium,
                        )
                        if (dl.isDownloading) {
                            if (dl.isVerifying) {
                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                            } else {
                                LinearProgressIndicator(
                                    progress = { dl.progress },
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                val speed = Formatter.formatFileSize(context, dl.bytesPerSecond)
                                Text(
                                    text = "${(dl.progress * 100).toInt()}% · $speed/s",
                                    style = MaterialTheme.typography.labelSmall,
                                    fontFamily = FontFamily.Monospace,
                                )
                            }
                            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                                TextButton(onClick = { VoiceManager.cancelDownload() }) {
                                    Text("取消下载")
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Language & Script Settings
        item {
            Card {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Text("识别语言与排版", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)

                    VoiceDropdownRow(
                        title = "听写语言",
                        currentLabel = state.models.languages.firstOrNull { it.code == settings.selection.language }?.label
                            ?: settings.selection.language,
                        options = state.models.languages.map { it.code to it.label },
                        onSelected = { code -> VoiceManager.selectModel(settings.selection.model, language = code) },
                    )

                    VoiceDropdownRow(
                        title = "中文字体标准",
                        currentLabel = when (settings.chineseScript) {
                            "traditional_tw" -> "台湾正体（繁體）"
                            "traditional_hk" -> "香港繁体（繁體）"
                            else -> "中国大陆简体"
                        },
                        options = listOf(
                            "simplified" to "中国大陆简体",
                            "traditional_tw" to "台湾正体（繁體）",
                            "traditional_hk" to "香港繁体（繁體）",
                        ),
                        onSelected = { sc -> VoiceManager.updateSettings { it.copy(chineseScript = sc) } },
                    )

                    VoiceToggleRow(
                        title = "中英文 / 数字间自动加空格",
                        checked = settings.cjkSpacing,
                        onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(cjkSpacing = v) } },
                    )
                    VoiceToggleRow(
                        title = "实时预览流式识别文字",
                        checked = settings.liveTextPreview,
                        onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(liveTextPreview = v) } },
                    )
                    VoiceToggleRow(
                        title = "提示音效",
                        checked = settings.soundEffects,
                        onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(soundEffects = v) } },
                    )
                    if (settings.soundEffects) {
                        val soundThemes = listOf(
                            "signature" to "经典招牌",
                            "classic" to "传统双音",
                            "click" to "清脆点击",
                            "soft" to "柔和微风",
                            "wood" to "温润木鱼",
                            "analog" to "模拟合成",
                            "thock" to "机械闷响",
                            "rise_and_fall" to "升降音阶",
                        )
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                VoiceDropdownRow(
                                    title = "音效主题",
                                    currentLabel = soundThemes.firstOrNull { it.first == settings.soundTheme }?.second
                                        ?: settings.soundTheme,
                                    options = soundThemes,
                                    onSelected = { id ->
                                        VoiceManager.updateSettings { it.copy(soundTheme = id) }
                                        VoiceManager.previewSound(id, "start")
                                    },
                                )
                            }
                            TextButton(onClick = { VoiceManager.previewSound(settings.soundTheme, "done") }) {
                                Text("试听")
                            }
                        }
                    }

                    VoiceDropdownRow(
                        title = "转写等待动画",
                        currentLabel = when (settings.hudProcessingStyle) {
                            "sweep" -> "横向扫描 (Sweep)"
                            "pulse" -> "中心脉冲 (Pulse)"
                            else -> "流动波浪 (Flow)"
                        },
                        options = listOf(
                            "flow" to "流动波浪 (Flow)",
                            "sweep" to "横向扫描 (Sweep)",
                            "pulse" to "中心脉冲 (Pulse)",
                        ),
                        onSelected = { st -> VoiceManager.updateSettings { it.copy(hudProcessingStyle = st) } },
                    )

                    VoiceToggleRow(
                        title = "保留语音录音文件（供回放与换模型重转写）",
                        checked = settings.keepRecordings,
                        onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(keepRecordings = v) } },
                    )
                }
            }
        }

        // 5. All Models List (OpenAI API + ModelScope Built-ins + System Speech + Imported GGUF)
        item {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    text = "可用语音模型（内置模型仅从魔搭社区下载）",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
            }
        }

        items(state.models.models, key = { it.id }) { entry ->
            VoiceModelCard(
                entry = entry,
                isActive = entry.id == settings.selection.model && entry.isUsable,
                isBusyDownloading = dl.isDownloading,
                isThisDownloading = dl.isDownloading && (dl.targetModelId == entry.id || dl.currentModelId == entry.id),
                onSelect = { VoiceManager.selectModel(entry.id) },
                onDownload = { VoiceManager.downloadModel(entry) },
                onEditOpenAi = {
                    settings.openaiAsrModels.firstOrNull { it.id == entry.id }?.let(onEditOpenAi)
                },
                onRemove = { VoiceManager.removeModel(entry.id) },
            )
        }

        item { Spacer(Modifier.height(16.dp)) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VoiceModelCard(
    entry: VoiceModelStatusEntry,
    isActive: Boolean,
    isBusyDownloading: Boolean,
    isThisDownloading: Boolean,
    onSelect: () -> Unit,
    onDownload: () -> Unit,
    onEditOpenAi: () -> Unit,
    onRemove: () -> Unit,
) {
    val context = LocalContext.current
    Card(
        colors = CardDefaults.cardColors(
            containerColor = if (isActive) {
                MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
            } else {
                MaterialTheme.colorScheme.surface
            },
        ),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = entry.name,
                    style = MaterialTheme.typography.bodyLarge,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                if (isActive) {
                    Icon(
                        imageVector = Icons.Outlined.CheckCircle,
                        contentDescription = "当前使用",
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            }

            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (entry.isRemote) {
                    BadgeChip("OpenAI API")
                } else if (entry.isSystem) {
                    BadgeChip("系统免下载")
                } else {
                    BadgeChip("魔搭社区 · ${Formatter.formatFileSize(context, entry.expectedBytes)}")
                }
                entry.badgeLabel?.let { BadgeChip(it) }
                if (entry.streams) BadgeChip("实时流式")
            }

            Text(
                text = entry.summary,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (entry.isRemote) {
                    IconButton(onClick = onEditOpenAi) {
                        Icon(Icons.Outlined.Edit, contentDescription = "编辑")
                    }
                }
                if ((entry.installed || entry.isRemote) && !entry.isSystem) {
                    IconButton(onClick = onRemove) {
                        Icon(Icons.Outlined.Delete, contentDescription = "删除")
                    }
                }
                Spacer(Modifier.width(4.dp))
                when {
                    isThisDownloading -> {
                        OutlinedButton(onClick = {}, enabled = false) {
                            Text("下载中…")
                        }
                    }
                    isActive && entry.isUsable -> Text(
                        text = "当前使用",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.primary,
                        fontWeight = FontWeight.SemiBold,
                    )
                    entry.isUsable -> {
                        Button(onClick = onSelect) { Text("选用") }
                    }
                    else -> {
                        OutlinedButton(onClick = onDownload, enabled = !isBusyDownloading) {
                            Text("魔搭下载")
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BadgeChip(label: String) {
    Surface(
        color = MaterialTheme.colorScheme.secondaryContainer,
        shape = MaterialTheme.shapes.small,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSecondaryContainer,
            modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
        )
    }
}

@Composable
private fun VoiceVocabularyAndProcessingTab(state: VoiceUiState) {
    val settings = state.settings
    var newTerm by remember { mutableStateOf("") }
    var newAliases by remember { mutableStateOf("") }
    var newMatch by remember { mutableStateOf("") }
    var newReplace by remember { mutableStateOf("") }
    var previewInput by remember { mutableStateOf("嗯，今天用 Hime 语音输入测试一下。") }
    var previewOutput by remember { mutableStateOf("") }

    LaunchedEffect(previewInput, settings) {
        VoiceManager.processTextPreview(previewInput) { previewOutput = it }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Built-in text cleanup toggles
        Card {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("文本整理", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                VoiceToggleRow(
                    title = "自动去除停顿口癖词（um / uh / 那个）",
                    checked = settings.removeFillerWords,
                    onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(removeFillerWords = v) } },
                )
                VoiceToggleRow(
                    title = "口语格式化（换行 / 新段落）",
                    checked = settings.spokenFormatting,
                    onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(spokenFormatting = v) } },
                )
                VoiceToggleRow(
                    title = "口语符号（逗号 / 句号 / 问号等）",
                    checked = settings.spokenSymbols,
                    onCheckedChange = { v -> VoiceManager.updateSettings { it.copy(spokenSymbols = v) } },
                )
            }
        }

        // Custom Vocabulary
        Card {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("自定义词表（${settings.vocabulary.size} 条）", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                settings.vocabulary.forEachIndexed { idx, entry ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(entry.term, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                            if (entry.soundsLike.isNotEmpty()) {
                                Text(
                                    text = "近音：${entry.soundsLike.joinToString("、")}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        IconButton(onClick = {
                            VoiceManager.updateSettings { s ->
                                s.copy(vocabulary = s.vocabulary.filterIndexed { i, _ -> i != idx })
                            }
                        }) {
                            Icon(Icons.Outlined.Delete, contentDescription = "删除词条")
                        }
                    }
                    HorizontalDivider()
                }

                OutlinedTextField(
                    value = newTerm,
                    onValueChange = { newTerm = it },
                    label = { Text("标准词汇（如 Hime / Qwen3-ASR）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = newAliases,
                    onValueChange = { newAliases = it },
                    label = { Text("容易误听的词（可选，逗号分隔）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        val term = newTerm.trim()
                        if (term.isEmpty()) return@Button
                        val aliases = newAliases.split(",", "，").map { it.trim() }.filter { it.isNotEmpty() }
                        VoiceManager.updateSettings { s ->
                            s.copy(vocabulary = s.vocabulary + VoiceVocabularyEntry(term, aliases))
                        }
                        newTerm = ""
                        newAliases = ""
                    },
                    enabled = newTerm.isNotBlank(),
                ) {
                    Text("添加到词表")
                }
            }
        }

        // Word Replacements
        Card {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val reps = settings.defaultMode.replacements
                Text("词组替换（${reps.size} 条）", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                reps.forEachIndexed { idx, r ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = "${r.matchedPhrase} → ${r.output.ifEmpty { "（删除）" }}",
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = {
                            VoiceManager.updateSettings { s ->
                                s.copy(
                                    defaultMode = s.defaultMode.copy(
                                        replacements = s.defaultMode.replacements.filterIndexed { i, _ -> i != idx },
                                    ),
                                )
                            }
                        }) {
                            Icon(Icons.Outlined.Delete, contentDescription = "删除替换")
                        }
                    }
                    HorizontalDivider()
                }
                OutlinedTextField(
                    value = newMatch,
                    onValueChange = { newMatch = it },
                    label = { Text("识别词组（如 hi me）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = newReplace,
                    onValueChange = { newReplace = it },
                    label = { Text("替换为（留空表示删除）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        val m = newMatch.trim()
                        if (m.isEmpty()) return@Button
                        VoiceManager.updateSettings { s ->
                            s.copy(
                                defaultMode = s.defaultMode.copy(
                                    replacements = s.defaultMode.replacements + VoiceTextReplacement(m, newReplace),
                                ),
                            )
                        }
                        newMatch = ""
                        newReplace = ""
                    },
                    enabled = newMatch.isNotBlank(),
                ) {
                    Text("添加替换规则")
                }
            }
        }

        // Live preview box
        Card {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("试一试（实时后处理预览）", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                OutlinedTextField(
                    value = previewInput,
                    onValueChange = { previewInput = it },
                    label = { Text("模拟原始识别文本") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Surface(
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    shape = MaterialTheme.shapes.small,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = previewOutput.ifEmpty { "（空）" },
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.padding(10.dp),
                    )
                }
            }
        }

        Spacer(Modifier.height(16.dp))
    }
}

@Composable
private fun VoiceHistoryTab(
    state: VoiceUiState,
    onBanner: (String) -> Unit,
) {
    val context = LocalContext.current
    var query by remember { mutableStateOf("") }
    var retranscribeTarget by remember { mutableStateOf<VoiceHistoryEntry?>(null) }
    val dateFmt = remember { SimpleDateFormat("MM-dd HH:mm", Locale.getDefault()) }

    val availableModelsForRetranscribe = remember(state.models.models) {
        state.models.models.filter { (it.installed || it.isRemote) && !it.isSystem }
    }

    Column(
        modifier = Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // Usage statistics card
        Card {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                StatColumn("听写次数", "${state.stats.totalDictations}")
                StatColumn("累计字数", "${state.stats.totalChars}")
                val mins = state.stats.estimatedTimeSavedSecs / 60L
                StatColumn("预计节省", if (mins > 0) "${mins} 分钟" else "${state.stats.estimatedTimeSavedSecs} 秒")
            }
        }

        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = query,
                onValueChange = {
                    query = it
                    VoiceManager.queryHistory(it)
                },
                label = { Text("搜索语音历史…") },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            if (state.history.isNotEmpty()) {
                OutlinedButton(onClick = { VoiceManager.clearHistory() }) {
                    Text("清空")
                }
            }
        }

        if (state.history.isEmpty()) {
            BoxEmptyHint("暂无语音听写记录，长按空格说一句话试试吧")
        } else {
            LazyColumn(
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxSize(),
            ) {
                items(state.history, key = { it.id }) { entry ->
                    Card {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(12.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(
                                    text = "${dateFmt.format(Date(entry.timestampMs))} · ${entry.model ?: "语音"}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(onClick = {
                                    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                                    cm?.setPrimaryClip(ClipData.newPlainText("Hime Voice", entry.finalText))
                                    onBanner("已复制到剪贴板")
                                }) {
                                    Icon(Icons.Outlined.ContentCopy, contentDescription = "复制")
                                }
                                if (entry.recordingBytes > 0L) {
                                    val isPlaying = state.playingHistoryId == entry.id
                                    IconButton(onClick = { VoiceManager.togglePlayHistoryRecording(entry.id) }) {
                                        Icon(
                                            imageVector = if (isPlaying) Icons.Outlined.Stop else Icons.Outlined.PlayArrow,
                                            contentDescription = if (isPlaying) "停止播放" else "回放",
                                        )
                                    }
                                    if (availableModelsForRetranscribe.isNotEmpty()) {
                                        IconButton(onClick = { retranscribeTarget = entry }) {
                                            Icon(Icons.Outlined.Refresh, contentDescription = "换模型重转写")
                                        }
                                    }
                                }
                                IconButton(onClick = { VoiceManager.deleteHistoryEntry(entry.id) }) {
                                    Icon(Icons.Outlined.Delete, contentDescription = "删除")
                                }
                            }

                            Text(entry.finalText, style = MaterialTheme.typography.bodyMedium)

                            if (entry.rawText.isNotEmpty() && entry.rawText != entry.finalText) {
                                Text(
                                    text = "原文：${entry.rawText}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
                item { Spacer(Modifier.height(16.dp)) }
            }
        }
    }

    retranscribeTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { retranscribeTarget = null },
            title = { Text("选择模型重新转写") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    availableModelsForRetranscribe.forEach { m ->
                        OutlinedButton(
                            onClick = {
                                val lang = target.language ?: state.settings.selection.language
                                retranscribeTarget = null
                                onBanner("正在使用 ${m.name} 重新转写…")
                                VoiceManager.retranscribeHistoryEntry(target.id, m.id, lang) { ok, err ->
                                    onBanner(if (ok) "已使用 ${m.name} 更新转写结果" else (err ?: "重新转写失败"))
                                }
                            },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(m.name)
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { retranscribeTarget = null }) { Text("关闭") }
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OpenAiEndpointEditorDialog(
    initial: VoiceOpenAiEndpoint?,
    onDismiss: () -> Unit,
    onSaved: (String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val ep = initial ?: VoiceOpenAiEndpoint()
    var name by remember { mutableStateOf(ep.name) }
    var baseUrl by remember { mutableStateOf(ep.baseUrl) }
    var apiKey by remember { mutableStateOf(ep.apiKey) }
    var model by remember { mutableStateOf(ep.model) }
    var sendPrompt by remember { mutableStateOf(ep.sendPrompt) }
    var sendLanguage by remember { mutableStateOf(ep.sendLanguage) }
    var probing by remember { mutableStateOf(false) }
    var discoveredModels by remember { mutableStateOf<List<String>>(emptyList()) }
    var probeMsg by remember { mutableStateOf<String?>(null) }
    var probeError by remember { mutableStateOf(false) }

    val resolvedPost = remember(baseUrl) { VoiceOpenAIASR.resolveTranscriptionsUrl(baseUrl) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (ep.id.isEmpty()) "添加 OpenAI API 语音模型" else "编辑 OpenAI API 语音模型") },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("快捷预设", style = MaterialTheme.typography.labelMedium)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    AssistChip(
                        onClick = {
                            baseUrl = "http://127.0.0.1:11234/v1"
                            model = "mlx-community/Qwen3-ASR-1.7B-8bit"
                            if (name.isBlank()) name = "MLX Qwen3-ASR 1.7B"
                            apiKey = ""
                        },
                        label = { Text("mlx-serve (11234)") },
                    )
                    AssistChip(
                        onClick = {
                            baseUrl = "https://api.openai.com/v1"
                            model = "gpt-4o-transcribe"
                            name = "OpenAI gpt-4o-transcribe"
                        },
                        label = { Text("OpenAI") },
                    )
                    AssistChip(
                        onClick = {
                            baseUrl = "https://api.groq.com/openai/v1"
                            model = "whisper-large-v3-turbo"
                            name = "Groq Whisper"
                        },
                        label = { Text("Groq") },
                    )
                    AssistChip(
                        onClick = {
                            baseUrl = "https://api.siliconflow.cn/v1"
                            model = "FunAudioLLM/SenseVoiceSmall"
                            name = "SiliconFlow"
                        },
                        label = { Text("SiliconFlow") },
                    )
                }

                OutlinedTextField(
                    value = baseUrl,
                    onValueChange = { baseUrl = it },
                    label = { Text("接口地址 (如 http://192.168.x.x:11234/v1)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (resolvedPost.isNotEmpty()) {
                    Text(
                        text = "POST $resolvedPost",
                        style = MaterialTheme.typography.labelSmall,
                        fontFamily = FontFamily.Monospace,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }

                OutlinedTextField(
                    value = model,
                    onValueChange = { model = it },
                    label = { Text("模型名称（如 mlx-community/Qwen3-ASR-1.7B-8bit）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = {
                            probing = true
                            probeMsg = null
                            probeError = false
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    VoiceOpenAIASR.fetchModels(baseUrl, apiKey)
                                }
                                probing = false
                                res.onFailure { err ->
                                    probeError = true
                                    probeMsg = err.message ?: "连接失败"
                                }.onSuccess { p ->
                                    discoveredModels = p.models
                                    probeError = false
                                    if (model.isBlank() && p.models.isNotEmpty()) {
                                        model = p.models.first()
                                    }
                                    probeMsg = if (p.modelsEndpointMissing) {
                                        "服务可达（${p.latencyMs} ms），未提供 /models 接口，可直接保存试录"
                                    } else {
                                        "连接成功（${p.latencyMs} ms），发现 ${p.models.size} 个模型"
                                    }
                                }
                            }
                        },
                        enabled = !probing && baseUrl.isNotBlank(),
                    ) {
                        Text(if (probing) "探测中…" else "测试并拉取模型")
                    }
                }

                if (discoveredModels.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        discoveredModels.forEach { m ->
                            FilterChip(
                                selected = model == m,
                                onClick = { model = m },
                                label = { Text(m) },
                            )
                        }
                    }
                }

                if (!probeMsg.isNullOrBlank()) {
                    Text(
                        text = probeMsg!!,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (probeError) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                    )
                }

                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("显示名称（可选）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                OutlinedTextField(
                    value = apiKey,
                    onValueChange = { apiKey = it },
                    label = { Text("API Key（本地服务可留空）") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.fillMaxWidth(),
                )

                VoiceToggleRow(
                    title = "传递词表提示 (prompt)",
                    checked = sendPrompt,
                    onCheckedChange = { sendPrompt = it },
                )
                VoiceToggleRow(
                    title = "传递语言提示 (language)",
                    checked = sendLanguage,
                    onCheckedChange = { sendLanguage = it },
                )
            }
        },
        confirmButton = {
            Button(
                onClick = {
                    val saved = VoiceOpenAiEndpoint(
                        id = ep.id,
                        name = name.trim(),
                        baseUrl = baseUrl.trim(),
                        apiKey = apiKey.trim(),
                        model = model.trim(),
                        timeoutSeconds = ep.timeoutSeconds,
                        sendPrompt = sendPrompt,
                        sendLanguage = sendLanguage,
                    )
                    VoiceManager.saveOpenAiModel(saved, selectImmediately = true) { err ->
                        if (err != null) {
                            probeError = true
                            probeMsg = err
                        } else {
                            onSaved("已保存并选用 OpenAI API 模型：${saved.name.ifBlank { saved.model }}")
                        }
                    }
                },
                enabled = baseUrl.isNotBlank() && model.isNotBlank(),
            ) {
                Text("保存并选用")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

@Composable
private fun VoiceToggleRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.weight(1f),
        )
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun VoiceDropdownRow(
    title: String,
    currentLabel: String,
    options: List<Pair<String, String>>,
    onSelected: (String) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(title, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        OutlinedButton(onClick = { expanded = true }) {
            Text(currentLabel)
            DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                options.forEach { (value, label) ->
                    DropdownMenuItem(
                        text = { Text(label) },
                        onClick = {
                            expanded = false
                            onSelected(value)
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun StatColumn(label: String, value: String) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Text(value, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun BoxEmptyHint(text: String) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 36.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = Icons.Outlined.GraphicEq,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
