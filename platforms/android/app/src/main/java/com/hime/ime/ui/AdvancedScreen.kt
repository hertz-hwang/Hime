package com.hime.ime.ui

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
import com.hime.ime.engine.UserNgramQueryResult
import kotlinx.coroutines.launch
import java.util.Locale

@Composable
fun AdvancedScreen(snapshot: EngineSnapshot) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var importMessage by remember { mutableStateOf<String?>(null) }
    var importing by remember { mutableStateOf(false) }

    var ngramScope by remember { mutableStateOf("char") }
    var ngramFilter by remember { mutableStateOf("") }
    var ngramResult by remember { mutableStateOf(UserNgramQueryResult()) }
    var showClearDialog by remember { mutableStateOf(false) }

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
        contract = ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            importing = true
            importMessage = "正在导入模型文件…"
            val res = runCatching {
                context.contentResolver.openInputStream(uri)?.use { stream ->
                    HimeEngineManager.importModelFromStream(stream).getOrThrow()
                } ?: error("无法读取所选文件")
            }
            importing = false
            importMessage = res.fold(
                onSuccess = { "模型导入成功，已立即生效。" },
                onFailure = { "导入失败：${it.message}" },
            )
            HimeEngineManager.refreshDiagnostics()
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // 1. Whole-sentence n-gram model (.hng)
        SectionCard("整句语言模型 (.hng)") {
            val ms = snapshot.modelStatus
            StatusKeyValue("在线状态", if (ms.online) "onAir（已启用）" else "offLine（离线）")
            ms.info?.let { info ->
                StatusKeyValue("格式", "${info.format} v${info.headerVersion} · ${info.order}-gram")
                StatusKeyValue("词表规模", "${info.vocab} 字（热区 ${info.hotLimit}）")
                StatusKeyValue("上下文行数", "二元 ${info.biRows} / 三元 ${info.triRows}")
                StatusKeyValue("文件大小", Formatter.formatFileSize(context, info.fileBytes))
            }
            if (!ms.path.isNullOrBlank()) {
                Text(
                    text = "模型路径：${ms.path}",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (!ms.error.isNullOrBlank()) {
                Text(
                    text = "诊断：${ms.error}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }
            if (importMessage != null) {
                Text(
                    text = importMessage!!,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button(
                    onClick = { modelPicker.launch(arrayOf("*/*")) },
                    enabled = !importing,
                ) {
                    Text(if (importing) "导入中…" else "导入 .hng 模型")
                }
                if (ms.info != null) {
                    OutlinedButton(
                        onClick = {
                            HimeEngineManager.removeImportedModel()
                            importMessage = "已移除本地模型文件。"
                        },
                        enabled = !importing,
                    ) {
                        Text("移除模型")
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
