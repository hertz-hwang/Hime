package com.hime.ime.ui

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.text.format.Formatter
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.KeyboardThemeMode
import com.hime.ime.voice.VoiceManager

class MainActivity : ComponentActivity() {
    companion object {
        const val EXTRA_OPEN_TAB = "open_tab"
        const val EXTRA_REQUEST_MIC_PERMISSION = "request_mic_permission"
        const val EXTRA_OPEN_SWITCHLESS = "open_switchless"
        const val TAB_SETTINGS = 1
        const val TAB_VOICE = 3
    }

    private var requestedTabState = androidx.compose.runtime.mutableIntStateOf(-1)
    private var micRequestSeqState = androidx.compose.runtime.mutableIntStateOf(0)
    private var switchlessRequestSeqState = androidx.compose.runtime.mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        HimeEngineManager.initialize(this)
        VoiceManager.initialize(this)
        handleLaunchIntent(intent)
        setContent {
            val snapshot by HimeEngineManager.state.collectAsState()
            val darkOverride = when (snapshot.shellPrefs.themeMode) {
                KeyboardThemeMode.DARK -> true
                KeyboardThemeMode.LIGHT -> false
                KeyboardThemeMode.SYSTEM -> androidx.compose.foundation.isSystemInDarkTheme()
            }
            HimeTheme(darkTheme = darkOverride) {
                HimeAppShell(
                    requestedTab = requestedTabState.intValue,
                    micPermissionTrigger = micRequestSeqState.intValue,
                    switchlessTrigger = switchlessRequestSeqState.intValue,
                    onConsumedRequestedTab = { requestedTabState.intValue = -1 },
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleLaunchIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        VoiceManager.refreshPermissionStatus(this)
    }

    private fun handleLaunchIntent(intent: Intent?) {
        if (intent == null) return
        val tab = intent.getIntExtra(EXTRA_OPEN_TAB, -1)
        if (tab in 0..4) {
            requestedTabState.intValue = tab
        }
        if (intent.getBooleanExtra(EXTRA_REQUEST_MIC_PERMISSION, false)) {
            requestedTabState.intValue = TAB_VOICE
            micRequestSeqState.intValue += 1
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_SWITCHLESS, false)) {
            requestedTabState.intValue = TAB_SETTINGS
            switchlessRequestSeqState.intValue += 1
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HimeAppShell(
    requestedTab: Int,
    micPermissionTrigger: Int,
    switchlessTrigger: Int,
    onConsumedRequestedTab: () -> Unit,
) {
    val context = LocalContext.current
    val snapshot by HimeEngineManager.state.collectAsState()
    var selectedTab by rememberSaveable { mutableIntStateOf(0) }

    androidx.compose.runtime.LaunchedEffect(requestedTab) {
        if (requestedTab in 0..4) {
            selectedTab = requestedTab
            onConsumedRequestedTab()
        }
    }

    val onboardingImportLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            HimeEngineManager.importModelsFromUris(context, uris)
        }
    }

    val tabs = listOf(
        Triple("首页", Icons.Outlined.Home, "嗨输入法 · Hime"),
        Triple("设置", Icons.Outlined.Tune, "方案与基本设置"),
        Triple("魔然拼音", Icons.Outlined.Keyboard, "魔然全拼 / 双拼设置"),
        Triple("语音", Icons.Outlined.Mic, "语音输入"),
        Triple("高级", Icons.Outlined.Memory, "模型与数据指标"),
    )

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(tabs[selectedTab].third) },
            )
        },
        bottomBar = {
            NavigationBar {
                tabs.forEachIndexed { index, (label, icon, _) ->
                    NavigationBarItem(
                        selected = selectedTab == index,
                        onClick = { selectedTab = index },
                        icon = { Icon(icon, contentDescription = label) },
                        label = { Text(label) },
                    )
                }
            }
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            if (!snapshot.error.isNullOrBlank()) {
                Surface(
                    color = MaterialTheme.colorScheme.errorContainer,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                    ) {
                        Text(
                            text = snapshot.error!!,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onErrorContainer,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { HimeEngineManager.clearError() }) {
                            Text("知道了")
                        }
                    }
                }
            }

            Box(modifier = Modifier.weight(1f)) {
                when (selectedTab) {
                    0 -> HomeScreen(snapshot)
                    1 -> SettingsScreen(snapshot, openSwitchlessTrigger = switchlessTrigger)
                    2 -> ShuangpinScreen(snapshot)
                    3 -> VoiceScreen(requestMicPermissionTrigger = micPermissionTrigger)
                    else -> AdvancedScreen(snapshot)
                }
            }
        }
    }

    if (snapshot.showModelOnboarding) {
        ModelOnboardingDialog(
            snapshot = snapshot,
            onDownloadAll = { HimeEngineManager.downloadMissingModels() },
            onCancelDownload = { HimeEngineManager.cancelModelDownload() },
            onOfflineImport = { onboardingImportLauncher.launch(arrayOf("*/*")) },
            onOpenModelScope = {
                runCatching {
                    context.startActivity(
                        Intent(Intent.ACTION_VIEW, Uri.parse(snapshot.modelsStatus.repoUrl))
                    )
                }
            },
            onDismiss = { HimeEngineManager.dismissModelOnboarding() },
        )
    }
}

@Composable
private fun ModelOnboardingDialog(
    snapshot: EngineSnapshot,
    onDownloadAll: () -> Unit,
    onCancelDownload: () -> Unit,
    onOfflineImport: () -> Unit,
    onOpenModelScope: () -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val models = snapshot.modelsStatus
    val dl = snapshot.modelDownload
    val allDone = models.allInstalled && !dl.isBusy

    AlertDialog(
        onDismissRequest = { if (!dl.isBusy) onDismiss() },
        title = {
            Text(if (allDone) "整句模型已就绪" else "首次使用：配置整句语言模型")
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = if (allDone) {
                        "全部模型文件已安装到用户数据目录并自动载入引擎，现在可以开始离线整句输入。"
                    } else {
                        "检测到数据目录缺少整句语言模型。可在线从魔搭社区下载全部模型，或离线导入本地 .hng2 / .hng / .hwng / .h4d 文件。"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                )

                models.assets.forEach { asset ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = asset.name,
                                style = MaterialTheme.typography.bodySmall,
                                fontWeight = FontWeight.Medium,
                            )
                            Text(
                                text = asset.fileName,
                                style = MaterialTheme.typography.labelSmall,
                                fontFamily = FontFamily.Monospace,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Text(
                            text = if (asset.installed) {
                                "已安装"
                            } else {
                                Formatter.formatFileSize(context, asset.expectedBytes)
                            },
                            style = MaterialTheme.typography.labelMedium,
                            color = if (asset.installed) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        )
                    }
                    HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
                }

                if (dl.isDownloading) {
                    Text(
                        text = dl.statusMessage ?: "正在下载…",
                        style = MaterialTheme.typography.bodySmall,
                        fontWeight = FontWeight.Medium,
                    )
                    if (dl.isVerifying) {
                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    } else {
                        LinearProgressIndicator(
                            progress = { dl.overallProgress },
                            modifier = Modifier.fillMaxWidth(),
                        )
                        val written = Formatter.formatFileSize(context, dl.currentBytesWritten)
                        val total = Formatter.formatFileSize(
                            context,
                            maxOf(dl.currentBytesExpected, dl.currentBytesWritten),
                        )
                        val speed = if (dl.bytesPerSecond > 0L) {
                            " · ${Formatter.formatFileSize(context, dl.bytesPerSecond)}/s"
                        } else {
                            ""
                        }
                        Text(
                            text = "$written / $total$speed",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                } else if (dl.isImporting) {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    Text(
                        text = dl.statusMessage ?: "正在校验并导入…",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }

                if (!dl.errorMessage.isNullOrBlank()) {
                    Text(
                        text = dl.errorMessage,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                    )
                } else if (!dl.statusMessage.isNullOrBlank() && !dl.isBusy) {
                    Text(
                        text = dl.statusMessage,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }

                if (!allDone && !dl.isBusy) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Spacer(Modifier.height(2.dp))
                        Button(
                            onClick = onDownloadAll,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                "在线下载全部模型（约 ${Formatter.formatFileSize(context, models.missingBytes)}）"
                            )
                        }
                        OutlinedButton(
                            onClick = onOfflineImport,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("离线导入模型 (.hng2 / .hwng / .h4d)")
                        }
                        TextButton(
                            onClick = onOpenModelScope,
                            modifier = Modifier.align(Alignment.End),
                        ) {
                            Text("打开魔搭社区模型页")
                        }
                    }
                }
            }
        },
        confirmButton = {
            when {
                dl.isDownloading -> {
                    TextButton(onClick = onDismiss) { Text("后台下载") }
                }
                allDone -> {
                    Button(onClick = onDismiss) { Text("开始使用") }
                }
                else -> {
                    TextButton(onClick = onDismiss) { Text("暂不配置") }
                }
            }
        },
        dismissButton = {
            if (dl.isDownloading) {
                TextButton(onClick = onCancelDownload) {
                    Text("取消下载", color = MaterialTheme.colorScheme.error)
                }
            }
        },
    )
}
