package com.hime.ime.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.hime.ime.engine.CodeType
import com.hime.ime.engine.EngineSnapshot
import com.hime.ime.engine.HimeEngineManager

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ShuangpinScreen(snapshot: EngineSnapshot) {
    val cfg = snapshot.config
    val isShuangpin = cfg.resolvedCodeType == CodeType.SHUANGPIN
    val isPinyinFamily = cfg.resolvedCodeType == CodeType.QUANPIN || isShuangpin

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (!isPinyinFamily) {
            Text(
                text = "提示：当前方案不是全拼或双拼，以下配置仍会持久化保存，切换到全拼或小鹤/自然码双拼时自动生效。",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        SectionCard("魔然模式") {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf(
                    "hybrid" to "魔然混输",
                    "aux_filter" to "辅筛模式",
                    "pure" to "纯拼音",
                ).forEach { (key, label) ->
                    FilterChip(
                        selected = cfg.shuangpinMode == key,
                        onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinMode = key) } },
                        label = { Text(label) },
                    )
                }
            }
            SwitchSettingRow(
                title = "双拼编码区显示全拼",
                subtitle = "开启后将双拼按键实时转为全拼展示（仅双拼方案生效）",
                checked = cfg.shuangpinPreeditPinyin,
                enabled = isShuangpin,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinPreeditPinyin = v) } },
            )
            SwitchSettingRow(
                title = "启用飞键",
                subtitle = "自然码等双拼方案支持舒适键对替代（如 qo→qx，仅双拼生效）",
                checked = cfg.shuangpinFlykeys,
                enabled = isShuangpin,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinFlykeys = v) } },
            )
        }

        SectionCard("模糊音（8 组）") {
            val f = cfg.shuangpinFuzzy
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = f.zZh,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(zZh = !f.zZh)) } },
                    label = { Text("z / zh") },
                )
                FilterChip(
                    selected = f.cCh,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(cCh = !f.cCh)) } },
                    label = { Text("c / ch") },
                )
                FilterChip(
                    selected = f.sSh,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(sSh = !f.sSh)) } },
                    label = { Text("s / sh") },
                )
                FilterChip(
                    selected = f.nL,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(nL = !f.nL)) } },
                    label = { Text("n / l") },
                )
                FilterChip(
                    selected = f.hF,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(hF = !f.hF)) } },
                    label = { Text("h / f") },
                )
                FilterChip(
                    selected = f.inIng,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(inIng = !f.inIng)) } },
                    label = { Text("in / ing") },
                )
                FilterChip(
                    selected = f.enEng,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(enEng = !f.enEng)) } },
                    label = { Text("en / eng") },
                )
                FilterChip(
                    selected = f.anAng,
                    onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinFuzzy = it.shuangpinFuzzy.copy(anAng = !f.anAng)) } },
                    label = { Text("an / ang") },
                )
            }
        }

        SectionCard("音形与简码") {
            SwitchSettingRow(
                title = "固词模式（4 码固词）",
                subtitle = "关闭为动词模式，开启后四码锁定固定二字词",
                checked = cfg.shuangpinInflexible,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinInflexible = v) } },
            )
            SwitchSettingRow(
                title = "四码注入固定长词",
                subtitle = "在次选位注入固定三字及以上词组",
                checked = cfg.shuangpinInjectFixedWords,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinInjectFixedWords = v) } },
            )
            SwitchSettingRow(
                title = "四码注入固定单字",
                subtitle = "在次选位注入固定单字简码",
                checked = cfg.shuangpinInjectFixedChars,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinInjectFixedChars = v) } },
            )
            Text("注入优先级", style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("any" to "不限", "char" to "单字优先", "word" to "词组优先").forEach { (key, label) ->
                    FilterChip(
                        selected = cfg.shuangpinInjectPrioritize == key,
                        onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinInjectPrioritize = key) } },
                        label = { Text(label) },
                    )
                }
            }
            SwitchSettingRow(
                title = "单字出简让全",
                subtitle = "有更短简码的单字在全码时后移让位",
                checked = cfg.shuangpinIjrq,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinIjrq = v) } },
            )
            SwitchSettingRow(
                title = "词级出简让全",
                subtitle = "加辅助码后若首词不变则下沉让位",
                checked = cfg.shuangpinIjrqWord,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinIjrqWord = v) } },
            )
            SwitchSettingRow(
                title = "词辅筛选（5/7 码）",
                subtitle = "在混输模式支持 5/7 码词级辅助筛选",
                checked = cfg.shuangpinWordFilter,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinWordFilter = v) } },
            )
        }

        SectionCard("辅筛设置") {
            Text("辅码作用位置", style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("any" to "任意字", "first" to "首字", "last" to "末字").forEach { (key, label) ->
                    FilterChip(
                        selected = cfg.shuangpinAuxPosition == key,
                        onClick = { HimeEngineManager.updateConfig { it.copy(shuangpinAuxPosition = key) } },
                        label = { Text(label) },
                    )
                }
            }
            SwitchSettingRow(
                title = "辅码首选下沉",
                subtitle = "输入辅码后将原首选下沉标记",
                checked = cfg.shuangpinAuxPriority,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinAuxPriority = v) } },
            )
            SwitchSettingRow(
                title = "长句优先",
                subtitle = "奇数长码优先展示整句减少候选抖动",
                checked = cfg.shuangpinSentencePriority,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinSentencePriority = v) } },
            )
            SwitchSettingRow(
                title = "四码单字优先",
                subtitle = "辅筛模式下四码优先单字而非二字词",
                checked = cfg.shuangpinCharPriority,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinCharPriority = v) } },
            )
        }

        SectionCard("交互增强与滤镜提示") {
            SwitchSettingRow(
                title = "智能分号次选",
                subtitle = "全拼/双拼组字时 ; 自动跳过 Emoji 选次选，单候选时直接提交",
                checked = cfg.shuangpinSmartSemicolon,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinSmartSemicolon = v) } },
            )
            SwitchSettingRow(
                title = "空闲分号快符",
                subtitle = "空闲态输入 ;a–;z 快速输出符号，;d 重复上次上屏",
                checked = cfg.shuangpinQuickSymbols,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinQuickSymbols = v) } },
            )
            SwitchSettingRow(
                title = "英文混输与 /add 加词",
                subtitle = "支持中文输入流内混输英文单词",
                checked = cfg.shuangpinEnglish,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinEnglish = v) } },
            )
            SwitchSettingRow(
                title = "Emoji 建议",
                subtitle = "候选词附带 Emoji 表情推荐",
                checked = cfg.shuangpinEmoji,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinEmoji = v) } },
            )
            SwitchSettingRow(
                title = "繁体输出",
                subtitle = "简转繁输出（用户学习仍记录简体词频）",
                checked = cfg.shuangpinTraditional,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinTraditional = v) } },
            )
            SwitchSettingRow(
                title = "增广字集",
                subtitle = "展示生僻字与 CJK 扩展区字符",
                checked = cfg.shuangpinExtendedCharset,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinExtendedCharset = v) } },
            )
            SwitchSettingRow(
                title = "候选置顶与 // 造词",
                subtitle = "支持候选持久置顶与万能造词",
                checked = cfg.shuangpinPinEnable,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinPinEnable = v) } },
            )
            SwitchSettingRow(
                title = "显示辅码提示",
                subtitle = "在候选注记中标注自然码辅码",
                checked = cfg.shuangpinAuxHint,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinAuxHint = v) } },
            )
            SwitchSettingRow(
                title = "显示简码提示",
                subtitle = "提示存在更短简快码（⚡）",
                checked = cfg.shuangpinQuickCodeHint,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinQuickCodeHint = v) } },
            )
            SwitchSettingRow(
                title = "显示字根拆分提示",
                subtitle = "在候选注记中展示汉字拆分结构",
                checked = cfg.shuangpinChaifen,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinChaifen = v) } },
            )
            SwitchSettingRow(
                title = "显示带调拼音提示",
                subtitle = "在候选注记中展示声调拼音读音",
                checked = cfg.shuangpinPinyinHint,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinPinyinHint = v) } },
            )
            SwitchSettingRow(
                title = "显示 Unicode 码位",
                subtitle = "在候选注记中标注字符 Unicode 编码",
                checked = cfg.shuangpinUnicodeHint,
                onCheckedChange = { v -> HimeEngineManager.updateConfig { it.copy(shuangpinUnicodeHint = v) } },
            )
        }
    }
}
