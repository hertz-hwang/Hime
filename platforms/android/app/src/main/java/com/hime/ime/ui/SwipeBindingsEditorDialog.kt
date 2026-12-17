package com.hime.ime.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.hime.ime.engine.HimeEngineManager
import com.hime.ime.engine.KeySwipeBinding
import com.hime.ime.engine.SwipeBindings

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SwipeBindingsEditorDialog(
    overrides: Map<String, KeySwipeBinding>,
    onDismiss: () -> Unit,
) {
    var selectedKey by remember { mutableStateOf(".") }
    var quickTargetUp by remember { mutableStateOf(true) }

    val activeBinding = SwipeBindings.resolve(selectedKey, overrides)
    val defaultBinding = SwipeBindings.defaultFor(selectedKey)
    val isKeyCustomized = activeBinding != defaultBinding
    val totalCustomized = SwipeBindings.customizedCount(overrides)

    fun saveKey(keyId: String, updated: KeySwipeBinding) {
        HimeEngineManager.updateShellPreferences { prefs ->
            val next = LinkedHashMap(prefs.customSwipeBindings)
            if (updated == SwipeBindings.defaultFor(keyId)) {
                next.remove(keyId)
            } else {
                next[keyId] = updated
            }
            prefs.copy(customSwipeBindings = next)
        }
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 20.dp),
            shape = RoundedCornerShape(20.dp),
            tonalElevation = 6.dp,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "自定义上下划符号",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(
                            text = if (totalCustomized > 0) {
                                "点击下方键位编辑 · 已自定义 $totalCustomized 键"
                            } else {
                                "点击下方任意主键盘键位修改上划/下划输出"
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (totalCustomized > 0) {
                            TextButton(
                                onClick = {
                                    HimeEngineManager.updateShellPreferences {
                                        it.copy(customSwipeBindings = emptyMap())
                                    }
                                },
                            ) {
                                Text("重置")
                            }
                        }
                        TextButton(onClick = onDismiss) {
                            Text("完成")
                        }
                    }
                }

                // Interactive mini QWERTY preview (4 rows: q-p, a-l, z-m, , .)
                Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    SwipeBindings.MAIN_KEY_ROWS.forEach { rowKeys ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(
                                if (rowKeys.size <= 2) 10.dp else 3.dp,
                                Alignment.CenterHorizontally,
                            ),
                        ) {
                            rowKeys.forEach { keyId ->
                                val binding = SwipeBindings.resolve(keyId, overrides)
                                val selected = keyId == selectedKey
                                val customized = binding != SwipeBindings.defaultFor(keyId)
                                MiniSwipeKeyTile(
                                    keyId = keyId,
                                    binding = binding,
                                    selected = selected,
                                    customized = customized,
                                    modifier = if (rowKeys.size <= 2) {
                                        Modifier.width(84.dp)
                                    } else {
                                        Modifier.weight(1f)
                                    },
                                    onClick = { selectedKey = keyId },
                                )
                            }
                        }
                    }
                }

                HorizontalDivider(color = MaterialTheme.colorScheme.surfaceVariant)

                // Selected key editor
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = "当前编辑键位：${selectedKey.uppercase()}",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    if (isKeyCustomized) {
                        TextButton(
                            onClick = { saveKey(selectedKey, defaultBinding) },
                        ) {
                            Text("恢复此键默认")
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedTextField(
                        value = activeBinding.up,
                        onValueChange = { raw ->
                            saveKey(selectedKey, activeBinding.copy(up = raw.take(8)))
                        },
                        label = { Text("↑ 上划符号") },
                        placeholder = { Text("留空禁用") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    OutlinedTextField(
                        value = activeBinding.down,
                        onValueChange = { raw ->
                            saveKey(selectedKey, activeBinding.copy(down = raw.take(8)))
                        },
                        label = { Text("↓ 下划符号") },
                        placeholder = { Text("留空禁用") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                }

                Text(
                    text = "提示：ASCII 符号（如 ; / // ' \"）会走内核引擎，可触发快符、智能次选、//造词与中文标点转换；中文或成对符号（如 —— 《》）将直接上屏。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )

                // Quick preset symbol bar
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = "快捷填入：",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    FilterChip(
                        selected = quickTargetUp,
                        onClick = { quickTargetUp = true },
                        label = { Text("填入上划") },
                    )
                    FilterChip(
                        selected = !quickTargetUp,
                        onClick = { quickTargetUp = false },
                        label = { Text("填入下划") },
                    )
                }

                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    AssistChip(
                        onClick = {
                            val next = if (quickTargetUp) {
                                activeBinding.copy(up = "")
                            } else {
                                activeBinding.copy(down = "")
                            }
                            saveKey(selectedKey, next)
                        },
                        label = { Text("清空") },
                    )
                    SwipeBindings.PRESET_SYMBOLS.forEach { sym ->
                        AssistChip(
                            onClick = {
                                val next = if (quickTargetUp) {
                                    activeBinding.copy(up = sym)
                                } else {
                                    activeBinding.copy(down = sym)
                                }
                                saveKey(selectedKey, next)
                            },
                            label = {
                                Text(
                                    text = sym,
                                    fontFamily = FontFamily.Monospace,
                                )
                            },
                        )
                    }
                }

                Spacer(Modifier.height(2.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    Button(onClick = onDismiss) {
                        Text("完成")
                    }
                }
            }
        }
    }
}

@Composable
private fun MiniSwipeKeyTile(
    keyId: String,
    binding: KeySwipeBinding,
    selected: Boolean,
    customized: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val containerColor = when {
        selected -> MaterialTheme.colorScheme.primaryContainer
        customized -> MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.65f)
        else -> MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f)
    }
    val border = when {
        selected -> BorderStroke(1.5.dp, MaterialTheme.colorScheme.primary)
        customized -> BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.55f))
        else -> BorderStroke(0.5.dp, MaterialTheme.colorScheme.outlineVariant)
    }

    Surface(
        modifier = modifier
            .heightIn(min = 48.dp)
            .clickable(onClick = onClick),
        shape = RoundedCornerShape(7.dp),
        color = containerColor,
        border = border,
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 2.dp, vertical = 3.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = binding.up.ifEmpty { "·" },
                fontSize = 8.5.sp,
                lineHeight = 10.sp,
                maxLines = 1,
                overflow = TextOverflow.Clip,
                color = if (binding.up.isNotEmpty()) {
                    MaterialTheme.colorScheme.primary
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)
                },
            )
            Text(
                text = keyId.uppercase(),
                fontSize = 13.sp,
                lineHeight = 15.sp,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
                maxLines = 1,
            )
            Text(
                text = binding.down.ifEmpty { "·" },
                fontSize = 8.5.sp,
                lineHeight = 10.sp,
                maxLines = 1,
                overflow = TextOverflow.Clip,
                color = if (binding.down.isNotEmpty()) {
                    MaterialTheme.colorScheme.onSurfaceVariant
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)
                },
            )
        }
    }
}
