package com.hime.ime.ui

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
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.hime.ime.switchless.SwitchlessManager

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun SwitchlessSettingsDialog(onDismiss: () -> Unit) {
    val state by SwitchlessManager.state.collectAsState()
    val s = state.settings
    var showApiKey by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        SwitchlessManager.reloadSettings()
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("免切换输入与 BYOK") },
                    navigationIcon = {
                        TextButton(onClick = onDismiss) { Text("返回") }
                    },
                )
            },
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding)
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                SectionCard("免切换行为") {
                    SwitchSettingRow(
                        title = "启用免切换输入（ASCII 直通 + 实时预览）",
                        subtitle = "敲击字母直接进入输入框，顶栏实时显示形码/双拼/全拼预览，点「转换」或按实体键盘 Caps Lock 一键原地替换。",
                        checked = s.enabled,
                        onCheckedChange = { SwitchlessManager.setEnabled(it) },
                    )
                    SwitchSettingRow(
                        title = "顶栏实时解码预览",
                        subtitle = "输入过程中实时预览本地解码，打错码立即高亮提示并支持点选候选。",
                        checked = s.showLivePreview,
                        enabled = s.enabled,
                        onCheckedChange = { v -> SwitchlessManager.updateSettings { it.copy(showLivePreview = v) } },
                    )
                    SwitchSettingRow(
                        title = "中文句段智能标点",
                        subtitle = "将中文句段中的标点自动转为全角，保留数字、网址与英文内的半角标点。",
                        checked = s.smartPunctuation,
                        enabled = s.enabled,
                        onCheckedChange = { v -> SwitchlessManager.updateSettings { it.copy(smartPunctuation = v) } },
                    )
                    SwitchSettingRow(
                        title = "中英文/数字自动空格",
                        subtitle = "转换结果自动在汉字与英文/数字间补半角空格。",
                        checked = s.autoSpace,
                        enabled = s.enabled,
                        onCheckedChange = { v -> SwitchlessManager.updateSettings { it.copy(autoSpace = v) } },
                    )
                    SwitchSettingRow(
                        title = "实体键盘双击 Caps Lock 打开动作栏",
                        subtitle = "连按两次 Caps Lock 唤起 1 AI 转换 · 2 润色 · 3 撤销；长按顶栏「转换」也可随时打开。",
                        checked = s.doubleTapMenu,
                        enabled = s.enabled,
                        onCheckedChange = { v -> SwitchlessManager.updateSettings { it.copy(doubleTapMenu = v) } },
                    )
                }

                SectionCard("分流策略与多语言") {
                    Text(
                        "单按转换分流",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        listOf(
                            "smart_auto" to "智能分流（推荐）",
                            "always_byok" to "始终走 BYOK",
                            "local_only" to "仅本地 0ms",
                        ).forEach { (id, label) ->
                            FilterChip(
                                selected = s.routingMode == id,
                                onClick = { SwitchlessManager.updateSettings { it.copy(routingMode = id) } },
                                label = { Text(label) },
                            )
                        }
                    }
                    Text(
                        "智能分流：纯形码/双拼/全拼高置信句段 0ms 本地秒转；检测到英文混输、多语言或拼写异常时自动走 BYOK。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )

                    HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

                    Text(
                        "目标语言（最多 3 种，英文/代码始终原样保留）",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        state.languages.forEach { lang ->
                            val selected = s.targetLanguages.contains(lang.id)
                            FilterChip(
                                selected = selected,
                                onClick = {
                                    SwitchlessManager.updateSettings { cur ->
                                        val list = cur.targetLanguages.toMutableList()
                                        if (list.contains(lang.id)) {
                                            if (list.size > 1) list.remove(lang.id)
                                        } else {
                                            if (list.size >= 3) list.removeAt(0)
                                            list.add(lang.id)
                                        }
                                        cur.copy(targetLanguages = list)
                                    }
                                },
                                label = { Text(lang.name) },
                            )
                        }
                    }
                }

                SectionCard("BYOK 自定义模型（密钥仅存本机）") {
                    if (state.presets.isNotEmpty()) {
                        Text("快捷预设", style = MaterialTheme.typography.bodySmall)
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            state.presets.forEach { preset ->
                                OutlinedButton(
                                    onClick = {
                                        SwitchlessManager.updateSettings { cur ->
                                            cur.copy(
                                                endpoint = preset.endpoint,
                                                model = preset.model,
                                                protocol = preset.protocol,
                                            )
                                        }
                                    },
                                ) {
                                    Text(preset.label)
                                }
                            }
                        }
                    }

                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        listOf(
                            "openai_chat" to "OpenAI 兼容 Chat",
                            "unimetype_short_v3" to "UnimeType short-v3",
                        ).forEach { (id, label) ->
                            FilterChip(
                                selected = s.protocol == id,
                                onClick = { SwitchlessManager.updateSettings { it.copy(protocol = id) } },
                                label = { Text(label) },
                            )
                        }
                    }

                    OutlinedTextField(
                        value = s.endpoint,
                        onValueChange = { v -> SwitchlessManager.updateSettings { it.copy(endpoint = v) } },
                        label = { Text("API 地址（云端或局域网 Ollama / mlx-serve）") },
                        placeholder = { Text("https://api.openai.com/v1") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (state.chatUrlPreview.isNotBlank()) {
                        Text(
                            text = "请求端点：${state.chatUrlPreview}",
                            style = MaterialTheme.typography.labelSmall,
                            fontFamily = FontFamily.Monospace,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }

                    OutlinedTextField(
                        value = s.apiKey,
                        onValueChange = { v -> SwitchlessManager.updateSettings { it.copy(apiKey = v) } },
                        label = { Text("API Key（本地模型可留空）") },
                        singleLine = true,
                        visualTransformation = if (showApiKey) VisualTransformation.None else PasswordVisualTransformation(),
                        trailingIcon = {
                            TextButton(onClick = { showApiKey = !showApiKey }) {
                                Text(if (showApiKey) "隐藏" else "显示")
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )

                    OutlinedTextField(
                        value = s.model,
                        onValueChange = { v -> SwitchlessManager.updateSettings { it.copy(model = v) } },
                        label = { Text("模型名称") },
                        placeholder = { Text("gpt-4o-mini / deepseek-chat / qwen2.5:3b") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Button(
                            enabled = !state.probingModels && s.endpoint.isNotBlank(),
                            onClick = { SwitchlessManager.probeModels(s.endpoint, s.apiKey) },
                        ) {
                            Text(if (state.probingModels) "探测中…" else "测试连接 / 拉取模型")
                        }
                    }

                    state.probeMessage?.let { msg ->
                        Text(
                            text = msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (state.probeIsError) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                        )
                    }

                    if (state.discoveredModels.isNotEmpty()) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            state.discoveredModels.take(12).forEach { modelId ->
                                FilterChip(
                                    selected = s.model == modelId,
                                    onClick = { SwitchlessManager.updateSettings { it.copy(model = modelId) } },
                                    label = { Text(modelId) },
                                )
                            }
                        }
                    }

                    HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

                    SwitchSettingRow(
                        title = "发送前本地隐私脱敏",
                        subtitle = "自动将 API Key、JWT、卡号、邮箱、URL、路径与行内代码替换为占位符，返回后本地还原。",
                        checked = s.privacyMasking,
                        onCheckedChange = { v -> SwitchlessManager.updateSettings { it.copy(privacyMasking = v) } },
                    )

                    SliderSettingRow(
                        title = "上下文参考长度（字符）",
                        subtitle = "随转换请求发送的光标前上文字数，0 表示不发送上文。",
                        value = s.contextChars,
                        range = 0..300,
                        enabled = true,
                        onValueChangeFinished = { v -> SwitchlessManager.updateSettings { it.copy(contextChars = v) } },
                    )

                    SliderSettingRow(
                        title = "请求超时（秒）",
                        subtitle = "BYOK 接口等待上限。",
                        value = s.timeoutSeconds,
                        range = 3..60,
                        enabled = true,
                        onValueChangeFinished = { v -> SwitchlessManager.updateSettings { it.copy(timeoutSeconds = v) } },
                    )

                    OutlinedTextField(
                        value = s.polishPrompt,
                        onValueChange = { v -> SwitchlessManager.updateSettings { it.copy(polishPrompt = v) } },
                        label = { Text("润色风格偏好（可选）") },
                        placeholder = { Text("例如：简洁自然、保留代码术语") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                Spacer(modifier = Modifier.height(12.dp))
            }
        }
    }
}
