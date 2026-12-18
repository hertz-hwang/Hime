package com.hime.ime.ui

import android.content.Context
import android.content.Intent
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.format.Formatter
import android.view.inputmethod.InputMethodManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.RadioButtonUnchecked
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.PinyinIndexState

@Composable
fun HomeScreen(snapshot: EngineSnapshot) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    var imeEnabled by remember { mutableStateOf(isHimeEnabled(context)) }
    var imeSelected by remember { mutableStateOf(isHimeSelected(context)) }
    var testText by remember { mutableStateOf("") }

    val modelImportLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            HimeEngineManager.importModelsFromUris(context, uris)
        }
    }

    DisposableEffect(lifecycleOwner, context) {
        fun refreshImeState() {
            imeEnabled = isHimeEnabled(context)
            imeSelected = isHimeSelected(context)
        }
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) refreshImeState()
        }
        val settingsObserver = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                refreshImeState()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        val resolver = context.contentResolver
        resolver.registerContentObserver(
            Settings.Secure.getUriFor(Settings.Secure.DEFAULT_INPUT_METHOD),
            false,
            settingsObserver,
        )
        resolver.registerContentObserver(
            Settings.Secure.getUriFor(Settings.Secure.ENABLED_INPUT_METHODS),
            false,
            settingsObserver,
        )
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            resolver.unregisterContentObserver(settingsObserver)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // Brand hero card
        Card(
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(modifier = Modifier.padding(18.dp)) {
                Text(
                    text = "嗨输入法 · Hime",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
                Spacer(Modifier.height(4.dp))
                Text(
                    text = "本地同步 Rust 核心驱动，离线整句解码、魔然双拼与形码方案，完全保护输入隐私。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.85f),
                )
            }
        }

        // Two-step IME activation checklist
        Card(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "快速启用",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                SetupStepRow(
                    done = imeEnabled,
                    title = "第 1 步：在系统设置中启用「嗨输入法」",
                    subtitle = if (imeEnabled) "已在系统输入法列表中启用" else "前往系统键盘设置勾选嗨输入法",
                    buttonLabel = if (imeEnabled) "去查看" else "去启用",
                    onClick = {
                        context.startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
                    },
                )
                SetupStepRow(
                    done = imeSelected,
                    title = "第 2 步：切换为「嗨输入法」",
                    subtitle = if (imeSelected) "当前默认输入法已是嗨输入法" else "弹出输入法选择器并选中嗨输入法",
                    buttonLabel = if (imeSelected) "重新选择" else "去切换",
                    onClick = {
                        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                        imm?.showInputMethodPicker()
                    },
                )
            }
        }

        // Model setup / active download banner when missing models or transferring
        val models = snapshot.modelsStatus
        val dl = snapshot.modelDownload
        if (snapshot.ready && (models.anyMissing || dl.isBusy)) {
            Card(modifier = Modifier.fillMaxWidth()) {
                Column(
                    modifier = Modifier.padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            Icons.Outlined.CloudDownload,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = if (dl.isBusy) "正在获取整句模型" else "整句语言模型尚未完整安装",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                    if (dl.isDownloading) {
                        Text(
                            text = dl.statusMessage ?: "正在下载…",
                            style = MaterialTheme.typography.bodySmall,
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
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        OutlinedButton(onClick = { HimeEngineManager.cancelModelDownload() }) {
                            Text("取消下载")
                        }
                    } else if (dl.isImporting) {
                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                        Text(
                            text = dl.statusMessage ?: "正在导入模型…",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    } else {
                        Text(
                            text = "缺少 ${models.missingCount} 个模型文件（共约 ${Formatter.formatFileSize(context, models.missingBytes)}）。可在线从魔搭社区一键下载，或离线导入本地 .hng / .h4d 文件。",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (!dl.errorMessage.isNullOrBlank()) {
                            Text(
                                text = dl.errorMessage,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Button(onClick = { HimeEngineManager.downloadMissingModels() }) {
                                Text(if (models.anyInstalled) "下载缺失模型" else "在线下载全部")
                            }
                            OutlinedButton(onClick = { modelImportLauncher.launch(arrayOf("*/*")) }) {
                                Text("离线导入")
                            }
                        }
                    }
                }
            }
        }

        // Sandbox typing area
        Card(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            Icons.Outlined.Keyboard,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "打字测试区",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                    }
                    if (testText.isNotEmpty()) {
                        OutlinedButton(onClick = { testText = "" }) {
                            Text("清空")
                        }
                    }
                }
                OutlinedTextField(
                    value = testText,
                    onValueChange = { testText = it },
                    placeholder = { Text("点此唤起嗨输入法，试试小鹤双拼、全拼、琉璃形码或中英自动空格…") },
                    minLines = 3,
                    maxLines = 5,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        // Engine status card
        Card(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "引擎状态",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.SemiBold,
                    )
                    FilledTonalButton(
                        onClick = { HimeEngineManager.reload() },
                        enabled = !snapshot.loading,
                    ) {
                        Icon(Icons.Outlined.Refresh, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(if (snapshot.loading) "载入中…" else "重新载入")
                    }
                }
                StatusKeyValue(
                    "运行状态",
                    when {
                        snapshot.loading -> "初始化中…"
                        snapshot.ready -> "已就绪"
                        else -> "未就绪"
                    },
                )
                StatusKeyValue(
                    "当前方案",
                    snapshot.activeScheme?.let { "${it.name} (${it.codeType.label})" } ?: "—",
                )
                StatusKeyValue(
                    "字级整句模型 (.hng2/.hng)",
                    if (snapshot.modelStatus.online) "onAir（已启用）" else "offLine（未加载）",
                )
                StatusKeyValue(
                    "4-gram 重排 (.h4d)",
                    when {
                        snapshot.rerankStatus.delta4.loaded -> "已加载"
                        snapshot.modelsStatus.assets.any { it.id == "sentence_delta4" && it.installed } -> "已安装（待首次整句解码）"
                        else -> "未安装"
                    },
                )
                StatusKeyValue(
                    "词级模型 (.hwng)",
                    when {
                        !snapshot.rerankStatus.wordLm.enabled -> "已禁用"
                        snapshot.rerankStatus.wordLm.loaded -> "已加载"
                        snapshot.rerankStatus.wordLm.info != null ||
                            snapshot.modelsStatus.assets.any { it.id == "word_ngram" && it.installed } -> "已安装（待首次整句解码）"
                        else -> "未安装"
                    },
                )
                StatusKeyValue(
                    "拼音 mmap 索引",
                    when (snapshot.pinyinIndexState) {
                        PinyinIndexState.READY -> "已就绪 (.hidx)"
                        PinyinIndexState.BUILDING -> "后台首次构建中…"
                        PinyinIndexState.FAILED -> "构建失败（将回退解析）"
                        PinyinIndexState.IDLE -> "待检查"
                    },
                )
                if (snapshot.dataDirPath.isNotEmpty()) {
                    Text(
                        text = "数据目录：${snapshot.dataDirPath}",
                        style = MaterialTheme.typography.bodySmall,
                        fontFamily = FontFamily.Monospace,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun SetupStepRow(
    done: Boolean,
    title: String,
    subtitle: String,
    buttonLabel: String,
    onClick: () -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Icon(
            imageVector = if (done) Icons.Outlined.CheckCircle else Icons.Outlined.RadioButtonUnchecked,
            contentDescription = null,
            tint = if (done) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(22.dp),
        )
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            Text(
                subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Spacer(Modifier.width(8.dp))
        if (done) {
            OutlinedButton(onClick = onClick) { Text(buttonLabel) }
        } else {
            Button(onClick = onClick) { Text(buttonLabel) }
        }
    }
}

@Composable
internal fun StatusKeyValue(label: String, value: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
    }
}

private fun isHimeEnabled(context: Context): Boolean {
    val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager ?: return false
    return imm.enabledInputMethodList.any { it.packageName == context.packageName }
}

private fun isHimeSelected(context: Context): Boolean {
    val current = Settings.Secure.getString(context.contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
    return current?.startsWith("${context.packageName}/") == true
}
