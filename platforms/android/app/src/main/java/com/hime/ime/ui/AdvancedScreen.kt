package com.hime.ime.ui

import android.content.Intent
import android.net.Uri
import android.text.format.Formatter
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.ModelAssetStatus
import com.hime.ime.engine.UserNgramQueryResult
import kotlinx.coroutines.launch
import java.util.Locale

@Composable
fun AdvancedScreen(snapshot: EngineSnapshot) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var ngramScope by remember { mutableStateOf("char") }
    var ngramFilter by remember { mutableStateOf("") }
    var ngramResult by remember { mutableStateOf(UserNgramQueryResult()) }
    var showClearDialog by remember { mutableStateOf(false) }
    var showRemoveModelsDialog by remember { mutableStateOf(false) }
    var pendingRemoveAsset by remember { mutableStateOf<ModelAssetStatus?>(null) }

    fun reloadUserNgram() {
        scope.launch {
            ngramResult = HimeEngineManager.queryUserNgram(ngramScope, ngramFilter, limit = 40, offset = 0)
        }
    }

    LaunchedEffect(Unit) {
        HimeEngineManager.refreshDiagnostics()
        reloadUserNgram()
    }

    val modelPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            HimeEngineManager.importModelsFromUris(context, uris)
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // 1. Whole-sentence models (.hng2/.hng + .h4d + .hwng) — ModelScope online download & offline import
        SectionCard("整句语言模型（魔搭社区）") {
            val ms = snapshot.modelStatus
            val catalog = snapshot.modelsStatus
            val dl = snapshot.modelDownload
            val d4 = snapshot.rerankStatus.delta4
            val wlm = snapshot.rerankStatus.wordLm

            StatusKeyValue("字级模型状态", if (ms.online) "onAir（已启用）" else "offLine（离线）")
            StatusKeyValue(
                "4-gram 重排",
                when {
                    !d4.enabled -> "已禁用"
                    d4.loaded -> "已加载（${d4.info?.entries ?: 0} 条）"
                    catalog.assets.any { it.id == "sentence_delta4" && it.installed } -> "已安装（首次整句解码时映射）"
                    else -> "未安装"
                },
            )
            StatusKeyValue(
                "词级模型 (.hwng)",
                when {
                    !wlm.enabled -> "已禁用"
                    wlm.loaded -> "已加载（${wlm.info?.order ?: 3}-gram · ${wlm.info?.vocab ?: 0} 词）"
                    wlm.info != null -> "已安装（待首次整句解码）"
                    catalog.assets.any { it.id == "word_ngram" && it.installed } -> "已安装（待首次整句解码）"
                    else -> "未安装"
                },
            )

            HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

            catalog.assets.forEach { asset ->
                val isLegacyHng = asset.id == "sentence_ngram" &&
                    asset.installed &&
                    asset.installedPath?.endsWith(".hng") == true
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = asset.name,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            text = "${asset.fileName} · ${asset.description}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (!asset.error.isNullOrBlank()) {
                            Text(
                                text = "校验异常：${asset.error}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                            )
                        }
                    }
                    Spacer(Modifier.width(8.dp))
                    if (dl.isDownloading && dl.currentAssetId == asset.id) {
                        Text(
                            text = if (dl.isVerifying) "校验中" else "下载中",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    } else if (asset.installed) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(horizontalAlignment = Alignment.End) {
                                Text(
                                    text = if (isLegacyHng) "旧版 .hng" else "已安装",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (isLegacyHng) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.primary,
                                )
                                Text(
                                    text = Formatter.formatFileSize(context, asset.fileBytes ?: asset.expectedBytes),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            if (isLegacyHng) {
                                Spacer(Modifier.width(6.dp))
                                FilledTonalButton(
                                    onClick = { HimeEngineManager.downloadModelAsset(asset.id) },
                                    enabled = !dl.isBusy,
                                ) {
                                    Text("更新")
                                }
                            }
                            if (asset.inDataDir && !dl.isBusy) {
                                IconButton(onClick = { pendingRemoveAsset = asset }) {
                                    Icon(
                                        Icons.Outlined.Delete,
                                        contentDescription = "移除 ${asset.name}",
                                        tint = MaterialTheme.colorScheme.error,
                                    )
                                }
                            }
                        }
                    } else {
                        FilledTonalButton(
                            onClick = { HimeEngineManager.downloadModelAsset(asset.id) },
                            enabled = !dl.isBusy,
                        ) {
                            Text("下载")
                        }
                    }
                }
                HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
            }

            ms.info?.let { info ->
                StatusKeyValue("字级模型格式", "${info.format} v${info.headerVersion} · ${info.order}-gram")
                StatusKeyValue("字表规模", "${info.vocab} 字（热区 ${info.hotLimit}）")
                StatusKeyValue("字级上下文", "二元 ${info.biRows} / 三元 ${info.triRows}")
                StatusKeyValue("字级文件大小", Formatter.formatFileSize(context, info.fileBytes))
            }
            wlm.info?.let { wInfo ->
                HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
                StatusKeyValue("词级模型格式", "${wInfo.format} · ${wInfo.order}-gram")
                StatusKeyValue("词表规模", "${wInfo.vocab} 词（热区 ${wInfo.hotLimit}）")
                StatusKeyValue("词级上下文", "二元 ${wInfo.biRows} / 三元 ${wInfo.triRows}")
                StatusKeyValue("词级文件大小", Formatter.formatFileSize(context, wInfo.bytes))
            }
            if (!ms.path.isNullOrBlank()) {
                Text(
                    text = "字级模型路径：${ms.path}",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (!wlm.path.isNullOrBlank()) {
                Text(
                    text = "词级模型路径：${wlm.path}",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (!catalog.dataDir.isNullOrBlank()) {
                Text(
                    text = "数据目录：${catalog.dataDir}",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (dl.isDownloading) {
                Text(
                    text = dl.statusMessage ?: "正在下载模型…",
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
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            } else if (dl.isImporting) {
                LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                Text(
                    text = dl.statusMessage ?: "正在离线导入模型…",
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

            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (dl.isDownloading) {
                    OutlinedButton(onClick = { HimeEngineManager.cancelModelDownload() }) {
                        Text("取消下载")
                    }
                } else {
                    if (catalog.anyMissing) {
                        Button(
                            onClick = { HimeEngineManager.downloadMissingModels() },
                            enabled = !dl.isBusy,
                        ) {
                            Text(if (catalog.anyInstalled) "下载缺失模型" else "在线下载全部模型")
                        }
                    }
                    FilledTonalButton(
                        onClick = { modelPicker.launch(arrayOf("*/*")) },
                        enabled = !dl.isBusy,
                    ) {
                        Text(if (dl.isImporting) "导入中…" else "离线导入 (.hng2/.hwng/.h4d)")
                    }
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                TextButton(
                    onClick = {
                        runCatching {
                            context.startActivity(
                                Intent(Intent.ACTION_VIEW, Uri.parse(catalog.repoUrl))
                            )
                        }
                    },
                ) {
                    Text("魔搭社区仓库")
                }
                if (catalog.anyInstalled && !dl.isBusy) {
                    TextButton(onClick = { showRemoveModelsDialog = true }) {
                        Text("移除已装模型", color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        }

        // 2. Typing statistics
        SectionCard("打字数据指标") {
            val st = snapshot.typingStats
            StatusKeyValue("累计输入", "${st.totalChars} 字")
            StatusKeyValue("今日 / 本周", "${st.todayChars} 字 / ${st.weekChars} 字")
            StatusKeyValue("本月 / 今年", "${st.monthChars} 字 / ${st.yearChars} 字")
            if (st.runs > 0) {
                StatusKeyValue("平均速度", String.format(Locale.US, "%.1f 字/分", st.charsPerMin))
                StatusKeyValue("平均击键 / 码长", String.format(Locale.US, "%.2f 键/秒 · %.2f 键/字", st.keysPerSec, st.codeLength))
            } else {
                StatusKeyValue("平均速度", "—（连续输入超过 15 字后统计）")
            }
            if (st.selections > 0) {
                StatusKeyValue(
                    "首选率",
                    String.format(Locale.US, "%.1f%%（%d / %d）", st.firstChoiceRate, st.preferred, st.selections),
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                FilledTonalButton(onClick = {
                    HimeEngineManager.flushPersistenceAsync()
                    HimeEngineManager.refreshDiagnostics()
                }) {
                    Text("刷新并保存统计")
                }
            }
        }

        // 3. Learned User N-gram Model manager
        SectionCard("用户自学习模型 (user.hng)") {
            val un = snapshot.userNgramStatus
            StatusKeyValue("学习状态", if (un.active) "学习中" else "未启用（由方案元数据决定）")
            un.info?.let { info ->
                StatusKeyValue(
                    "模型规模",
                    "单字 ${info.unigrams} · 二元 ${info.bigrams} · 三元 ${info.trigrams}",
                )
                StatusKeyValue(
                    "文件大小",
                    if (info.exists) Formatter.formatFileSize(context, info.fileBytes) else "尚未创建",
                )
            }

            HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("char" to "单字", "bigram" to "二元", "trigram" to "三元").forEach { (key, label) ->
                    FilterChip(
                        selected = ngramScope == key,
                        onClick = {
                            ngramScope = key
                            reloadUserNgram()
                        },
                        label = { Text(label) },
                    )
                }
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth(),
            ) {
                OutlinedTextField(
                    value = ngramFilter,
                    onValueChange = { ngramFilter = it },
                    placeholder = { Text("按汉字筛选…") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                Spacer(Modifier.width(8.dp))
                FilledTonalButton(onClick = { reloadUserNgram() }) {
                    Text("查询")
                }
            }

            Text(
                text = "命中 ${ngramResult.total} 条（显示前 ${ngramResult.entries.size} 条）",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            if (ngramResult.entries.isEmpty()) {
                Text(
                    text = "暂无匹配的用户学习条目。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                ngramResult.entries.take(25).forEach { entry ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = if (entry.scope == "char") entry.text else "${entry.contextLabel} → ${entry.text}",
                                style = MaterialTheme.typography.bodyMedium,
                                fontWeight = FontWeight.Medium,
                            )
                            Text(
                                text = "次数 ${entry.count} / 语境总量 ${entry.total}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        IconButton(onClick = {
                            scope.launch {
                                HimeEngineManager.editUserNgram(
                                    action = "delete",
                                    scopeName = entry.scope,
                                    prev2 = entry.prev2,
                                    prev = entry.prev,
                                    text = entry.text,
                                )
                                reloadUserNgram()
                            }
                        }) {
                            Icon(
                                Icons.Outlined.Delete,
                                contentDescription = "删除",
                                tint = MaterialTheme.colorScheme.error,
                            )
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)
                }
            }

            Spacer(Modifier.height(4.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                FilledTonalButton(onClick = {
                    HimeEngineManager.flushPersistenceAsync()
                    HimeEngineManager.refreshDiagnostics()
                }) {
                    Text("立即保存")
                }
                OutlinedButton(onClick = { showClearDialog = true }) {
                    Text("清空用户模型")
                }
            }
        }
    }

    pendingRemoveAsset?.let { asset ->
        AlertDialog(
            onDismissRequest = { pendingRemoveAsset = null },
            title = { Text("移除「${asset.name}」？") },
            text = { Text("将删除数据目录中的 ${asset.fileName}（不影响用户自学习模型 user.hng）。移除后仍可随时在线下载或离线导入。") },
            confirmButton = {
                TextButton(onClick = {
                    val id = asset.id
                    pendingRemoveAsset = null
                    HimeEngineManager.removeImportedModel(id)
                }) {
                    Text("移除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingRemoveAsset = null }) { Text("取消") }
            },
        )
    }

    if (showRemoveModelsDialog) {
        AlertDialog(
            onDismissRequest = { showRemoveModelsDialog = false },
            title = { Text("移除本地全部整句模型？") },
            text = { Text("将删除数据目录中的 sentence-ngram.hng2/.hng、sentence-delta4.h4d 与 word-ngram.hwng（不影响用户自学习模型 user.hng）。") },
            confirmButton = {
                TextButton(onClick = {
                    showRemoveModelsDialog = false
                    HimeEngineManager.removeImportedModel("all")
                }) {
                    Text("移除", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { showRemoveModelsDialog = false }) { Text("取消") }
            },
        )
    }

    if (showClearDialog) {
        AlertDialog(
            onDismissRequest = { showClearDialog = false },
            title = { Text("清空用户模型？") },
            text = { Text("此操作会清除本地学到的所有个人单字与词频记录，且无法撤销。") },
            confirmButton = {
                TextButton(onClick = {
                    showClearDialog = false
                    scope.launch {
                        HimeEngineManager.editUserNgram(action = "clear")
                        reloadUserNgram()
                    }
                }) {
                    Text("清空", color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { showClearDialog = false }) { Text("取消") }
            },
        )
    }
}
