package com.hime.ime.engine

import org.json.JSONArray
import org.json.JSONObject

/** Mirror of `hime_core::DiffKind` (SPEC §2.2). */
enum class DiffKind {
    EQUAL,
    MODIFIED,
    DELETED,
    INSERTED;

    companion object {
        fun fromJson(raw: String?): DiffKind = when (raw) {
            "modified" -> MODIFIED
            "deleted" -> DELETED
            "inserted" -> INSERTED
            else -> EQUAL
        }
    }
}

data class DiffSpan(
    val text: String,
    val kind: DiffKind,
)

data class EngineCandidate(
    val text: String,
    val comment: String = "",
    val code: String = "",
    val spans: List<DiffSpan> = emptyList(),
)

enum class SwitchlessSegmentKind {
    DECODED,
    LATIN,
    PROTECTED,
    PUNCTUATION,
    UNMATCHED;

    companion object {
        fun fromJson(raw: String?): SwitchlessSegmentKind = when (raw) {
            "decoded" -> DECODED
            "latin" -> LATIN
            "protected" -> PROTECTED
            "punctuation" -> PUNCTUATION
            "unmatched" -> UNMATCHED
            else -> LATIN
        }
    }
}

data class SwitchlessPreviewSegment(
    val raw: String,
    val display: String,
    val kind: SwitchlessSegmentKind,
)

enum class SwitchlessRouteDecision {
    LOCAL,
    BYOK,
    PASSTHROUGH;

    companion object {
        fun fromJson(raw: String?): SwitchlessRouteDecision = when (raw) {
            "local" -> LOCAL
            "byok" -> BYOK
            else -> PASSTHROUGH
        }
    }
}

data class SwitchlessPreview(
    val active: Boolean = false,
    val rawDraft: String = "",
    val rawUtf16Len: Int = 0,
    val previewText: String = "",
    val segments: List<SwitchlessPreviewSegment> = emptyList(),
    val candidates: List<EngineCandidate> = emptyList(),
    val route: SwitchlessRouteDecision = SwitchlessRouteDecision.PASSTHROUGH,
    val routeReason: String = "",
    val hasUnmatched: Boolean = false,
    val canRevert: Boolean = false,
    val schemeLabel: String = "",
) {
    companion object {
        val EMPTY = SwitchlessPreview()

        fun fromJsonObject(obj: JSONObject?): SwitchlessPreview? {
            if (obj == null) return null
            val segArr = obj.optJSONArray("segments")
            val segments = if (segArr != null && segArr.length() > 0) {
                ArrayList<SwitchlessPreviewSegment>(segArr.length()).also { list ->
                    for (i in 0 until segArr.length()) {
                        val s = segArr.optJSONObject(i) ?: continue
                        list.add(
                            SwitchlessPreviewSegment(
                                raw = s.optString("raw", ""),
                                display = s.optString("display", ""),
                                kind = SwitchlessSegmentKind.fromJson(s.optString("kind", "")),
                            )
                        )
                    }
                }
            } else {
                emptyList()
            }
            val candArr = obj.optJSONArray("candidates")
            val candidates = if (candArr != null && candArr.length() > 0) {
                ArrayList<EngineCandidate>(candArr.length()).also { list ->
                    for (i in 0 until candArr.length()) {
                        val c = candArr.optJSONObject(i) ?: continue
                        val spanArr = c.optJSONArray("spans")
                        val spans = if (spanArr != null && spanArr.length() > 0) {
                            ArrayList<DiffSpan>(spanArr.length()).also { sList ->
                                for (j in 0 until spanArr.length()) {
                                    val sp = spanArr.optJSONObject(j) ?: continue
                                    sList.add(
                                        DiffSpan(
                                            text = sp.optString("text", ""),
                                            kind = DiffKind.fromJson(sp.optString("kind", "equal")),
                                        )
                                    )
                                }
                            }
                        } else {
                            emptyList()
                        }
                        list.add(
                            EngineCandidate(
                                text = c.optString("text", ""),
                                comment = c.optString("comment", ""),
                                code = c.optString("code", ""),
                                spans = spans,
                            )
                        )
                    }
                }
            } else {
                emptyList()
            }
            return SwitchlessPreview(
                active = obj.optBoolean("active", false),
                rawDraft = obj.optString("raw_draft", ""),
                rawUtf16Len = obj.optInt("raw_utf16_len", 0),
                previewText = obj.optString("preview_text", ""),
                segments = segments,
                candidates = candidates,
                route = SwitchlessRouteDecision.fromJson(obj.optString("route", "")),
                routeReason = obj.optString("route_reason", ""),
                hasUnmatched = obj.optBoolean("has_unmatched", false),
                canRevert = obj.optBoolean("can_revert", false),
                schemeLabel = obj.optString("scheme_label", ""),
            )
        }
    }
}

/** Mirror of `hime_core::EngineResponse` (SPEC §2.2). */
data class EngineResponse(
    val handled: Boolean = false,
    val commitText: String? = null,
    val replaceText: String? = null,
    val preedit: String = "",
    val codeLine: String = "",
    val codeInWindow: Boolean = false,
    val candidates: List<EngineCandidate> = emptyList(),
    val focus: Int = 0,
    val page: Int = 0,
    val pageCount: Int = 0,
    val switchless: SwitchlessPreview? = null,
) {
    val isComposing: Boolean
        get() = preedit.isNotEmpty() || codeLine.isNotEmpty() || candidates.isNotEmpty()

    val isIdlePassthrough: Boolean
        get() = !handled && commitText == null && preedit.isEmpty() && codeLine.isEmpty() && switchless == null

    companion object {
        val EMPTY = EngineResponse()

        fun fromJson(json: String?): EngineResponse? {
            if (json.isNullOrBlank()) return null
            return runCatching {
                val obj = JSONObject(json)
                val candArr = obj.optJSONArray("candidates") ?: JSONArray()
                val candidates = ArrayList<EngineCandidate>(candArr.length())
                for (i in 0 until candArr.length()) {
                    val c = candArr.getJSONObject(i)
                    val spanArr = c.optJSONArray("spans")
                    val spans = if (spanArr != null && spanArr.length() > 0) {
                        ArrayList<DiffSpan>(spanArr.length()).also { list ->
                            for (j in 0 until spanArr.length()) {
                                val s = spanArr.getJSONObject(j)
                                list.add(
                                    DiffSpan(
                                        text = s.optString("text", ""),
                                        kind = DiffKind.fromJson(s.optString("kind", "equal")),
                                    )
                                )
                            }
                        }
                    } else {
                        emptyList()
                    }
                    candidates.add(
                        EngineCandidate(
                            text = c.optString("text", ""),
                            comment = c.optString("comment", ""),
                            code = c.optString("code", ""),
                            spans = spans,
                        )
                    )
                }
                EngineResponse(
                    handled = obj.optBoolean("handled", false),
                    commitText = obj.optNullableString("commit_text"),
                    replaceText = obj.optNullableString("replace_text"),
                    preedit = obj.optString("preedit", ""),
                    codeLine = obj.optString("code_line", ""),
                    codeInWindow = obj.optBoolean("code_in_window", false),
                    candidates = candidates,
                    focus = obj.optInt("focus", 0),
                    page = obj.optInt("page", 0),
                    pageCount = obj.optInt("page_count", 0),
                    switchless = SwitchlessPreview.fromJsonObject(obj.optJSONObject("switchless")),
                )
            }.getOrNull()
        }
    }
}

enum class CodeType(val code: Int, val label: String) {
    QUANPIN(0, "全拼"),
    SHUANGPIN(1, "双拼"),
    XINGMA(2, "形码"),
    XINGMA_SENTENCE(3, "形码整句");

    companion object {
        fun fromCode(code: Int): CodeType = when (code) {
            0 -> QUANPIN
            1 -> SHUANGPIN
            2 -> XINGMA
            else -> XINGMA_SENTENCE
        }
    }
}

data class FuzzyPinyinConfig(
    val zZh: Boolean = false,
    val cCh: Boolean = false,
    val sSh: Boolean = false,
    val nL: Boolean = false,
    val hF: Boolean = false,
    val inIng: Boolean = false,
    val enEng: Boolean = false,
    val anAng: Boolean = false,
) {
    fun toJsonObject(): JSONObject = JSONObject().apply {
        put("z_zh", zZh)
        put("c_ch", cCh)
        put("s_sh", sSh)
        put("n_l", nL)
        put("h_f", hF)
        put("in_ing", inIng)
        put("en_eng", enEng)
        put("an_ang", anAng)
    }

    companion object {
        fun fromJsonObject(obj: JSONObject?): FuzzyPinyinConfig {
            if (obj == null) return FuzzyPinyinConfig()
            return FuzzyPinyinConfig(
                zZh = obj.optBoolean("z_zh", false),
                cCh = obj.optBoolean("c_ch", false),
                sSh = obj.optBoolean("s_sh", false),
                nL = obj.optBoolean("n_l", false),
                hF = obj.optBoolean("h_f", false),
                inIng = obj.optBoolean("in_ing", false),
                enEng = obj.optBoolean("en_eng", false),
                anAng = obj.optBoolean("an_ang", false),
            )
        }
    }
}

/** Mirror of `hime_core::Config` (SPEC §2.3). */
data class EngineConfig(
    val pageSize: Int = 5,
    val maxCodeLen: Int = 4,
    val codeType: Int = CodeType.XINGMA.code,
    val autoCommit: Boolean = false,
    val autoCommitLength: Int = 4,
    val commitNextCode: Int = 0,
    val asciiPunct: Int = 1,
    val userNgram: Boolean = false,
    val englishPunctAfterAlnum: Boolean = true,
    val semicolonQuoteSelect: Boolean = false,
    val showCodeInWindow: Boolean = false,
    val verticalCandidates: Boolean = false,
    val shuangpinPreeditPinyin: Boolean = false,
    val autoSpace: Boolean = true,
    // Moran Shuangpin settings
    val shuangpinMode: String = "hybrid",
    val shuangpinFlykeys: Boolean = true,
    val shuangpinFuzzy: FuzzyPinyinConfig = FuzzyPinyinConfig(),
    val shuangpinInflexible: Boolean = false,
    val shuangpinInjectFixedWords: Boolean = true,
    val shuangpinInjectFixedChars: Boolean = false,
    val shuangpinInjectPrioritize: String = "any",
    val shuangpinIjrq: Boolean = true,
    val shuangpinIjrqWord: Boolean = false,
    val shuangpinWordFilter: Boolean = false,
    val shuangpinAuxPosition: String = "any",
    val shuangpinAuxPriority: Boolean = true,
    val shuangpinSentencePriority: Boolean = true,
    val shuangpinCharPriority: Boolean = false,
    val shuangpinAuxHint: Boolean = false,
    val shuangpinQuickCodeHint: Boolean = false,
    val shuangpinQuickSymbols: Boolean = false,
    val shuangpinEnglish: Boolean = true,
    val shuangpinEmoji: Boolean = false,
    val shuangpinTraditional: Boolean = false,
    val shuangpinExtendedCharset: Boolean = false,
    val shuangpinChaifen: Boolean = false,
    val shuangpinPinyinHint: Boolean = false,
    val shuangpinUnicodeHint: Boolean = false,
    val shuangpinShorthands: Boolean = false,
    val shuangpinPinEnable: Boolean = true,
    val shuangpinSmartSemicolon: Boolean = true,
) {
    val resolvedCodeType: CodeType get() = CodeType.fromCode(codeType)
    val isChinesePunct: Boolean get() = asciiPunct != 0

    fun toJson(): String = JSONObject().apply {
        put("page_size", pageSize.coerceIn(1, 9))
        put("max_code_len", maxCodeLen.coerceIn(1, 32))
        put("code_type", codeType)
        put("auto_commit", autoCommit)
        put("auto_commit_length", autoCommitLength.coerceIn(1, 32))
        put("commit_next_code", commitNextCode.coerceIn(0, 32))
        put("ascii_punct", if (asciiPunct != 0) 1 else 0)
        put("user_ngram", userNgram)
        put("english_punct_after_alnum", englishPunctAfterAlnum)
        put("semicolon_quote_select", semicolonQuoteSelect)
        put("show_code_in_window", showCodeInWindow)
        put("vertical_candidates", verticalCandidates)
        put("shuangpin_preedit_pinyin", shuangpinPreeditPinyin)
        put("auto_space", autoSpace)
        put("shuangpin_mode", shuangpinMode)
        put("shuangpin_flykeys", shuangpinFlykeys)
        put("shuangpin_fuzzy", shuangpinFuzzy.toJsonObject())
        put("shuangpin_inflexible", shuangpinInflexible)
        put("shuangpin_inject_fixed_words", shuangpinInjectFixedWords)
        put("shuangpin_inject_fixed_chars", shuangpinInjectFixedChars)
        put("shuangpin_inject_prioritize", shuangpinInjectPrioritize)
        put("shuangpin_ijrq", shuangpinIjrq)
        put("shuangpin_ijrq_word", shuangpinIjrqWord)
        put("shuangpin_word_filter", shuangpinWordFilter)
        put("shuangpin_aux_position", shuangpinAuxPosition)
        put("shuangpin_aux_priority", shuangpinAuxPriority)
        put("shuangpin_sentence_priority", shuangpinSentencePriority)
        put("shuangpin_char_priority", shuangpinCharPriority)
        put("shuangpin_aux_hint", shuangpinAuxHint)
        put("shuangpin_quick_code_hint", shuangpinQuickCodeHint)
        put("shuangpin_quick_symbols", shuangpinQuickSymbols)
        put("shuangpin_english", shuangpinEnglish)
        put("shuangpin_emoji", shuangpinEmoji)
        put("shuangpin_traditional", shuangpinTraditional)
        put("shuangpin_extended_charset", shuangpinExtendedCharset)
        put("shuangpin_chaifen", shuangpinChaifen)
        put("shuangpin_pinyin_hint", shuangpinPinyinHint)
        put("shuangpin_unicode_hint", shuangpinUnicodeHint)
        put("shuangpin_shorthands", shuangpinShorthands)
        put("shuangpin_pin_enable", shuangpinPinEnable)
        put("shuangpin_smart_semicolon", shuangpinSmartSemicolon)
    }.toString()

    companion object {
        fun fromJson(json: String?): EngineConfig? {
            if (json.isNullOrBlank()) return null
            return runCatching {
                val obj = JSONObject(json)
                EngineConfig(
                    pageSize = obj.optInt("page_size", 5),
                    maxCodeLen = obj.optInt("max_code_len", 4),
                    codeType = obj.optInt("code_type", CodeType.XINGMA.code),
                    autoCommit = obj.optBoolean("auto_commit", false),
                    autoCommitLength = obj.optInt("auto_commit_length", 4),
                    commitNextCode = obj.optInt("commit_next_code", 0),
                    asciiPunct = obj.optInt("ascii_punct", 0),
                    userNgram = obj.optBoolean("user_ngram", false),
                    englishPunctAfterAlnum = obj.optBoolean("english_punct_after_alnum", false),
                    semicolonQuoteSelect = obj.optBoolean("semicolon_quote_select", false),
                    showCodeInWindow = obj.optBoolean("show_code_in_window", false),
                    verticalCandidates = obj.optBoolean("vertical_candidates", false),
                    shuangpinPreeditPinyin = obj.optBoolean("shuangpin_preedit_pinyin", false),
                    autoSpace = obj.optBoolean("auto_space", true),
                    shuangpinMode = obj.optString("shuangpin_mode", "hybrid"),
                    shuangpinFlykeys = obj.optBoolean("shuangpin_flykeys", true),
                    shuangpinFuzzy = FuzzyPinyinConfig.fromJsonObject(obj.optJSONObject("shuangpin_fuzzy")),
                    shuangpinInflexible = obj.optBoolean("shuangpin_inflexible", false),
                    shuangpinInjectFixedWords = obj.optBoolean("shuangpin_inject_fixed_words", true),
                    shuangpinInjectFixedChars = obj.optBoolean("shuangpin_inject_fixed_chars", false),
                    shuangpinInjectPrioritize = obj.optString("shuangpin_inject_prioritize", "any"),
                    shuangpinIjrq = obj.optBoolean("shuangpin_ijrq", true),
                    shuangpinIjrqWord = obj.optBoolean("shuangpin_ijrq_word", false),
                    shuangpinWordFilter = obj.optBoolean("shuangpin_word_filter", false),
                    shuangpinAuxPosition = obj.optString("shuangpin_aux_position", "any"),
                    shuangpinAuxPriority = obj.optBoolean("shuangpin_aux_priority", true),
                    shuangpinSentencePriority = obj.optBoolean("shuangpin_sentence_priority", true),
                    shuangpinCharPriority = obj.optBoolean("shuangpin_char_priority", false),
                    shuangpinAuxHint = obj.optBoolean("shuangpin_aux_hint", false),
                    shuangpinQuickCodeHint = obj.optBoolean("shuangpin_quick_code_hint", false),
                    shuangpinQuickSymbols = obj.optBoolean("shuangpin_quick_symbols", false),
                    shuangpinEnglish = obj.optBoolean("shuangpin_english", true),
                    shuangpinEmoji = obj.optBoolean("shuangpin_emoji", false),
                    shuangpinTraditional = obj.optBoolean("shuangpin_traditional", false),
                    shuangpinExtendedCharset = obj.optBoolean("shuangpin_extended_charset", false),
                    shuangpinChaifen = obj.optBoolean("shuangpin_chaifen", false),
                    shuangpinPinyinHint = obj.optBoolean("shuangpin_pinyin_hint", false),
                    shuangpinUnicodeHint = obj.optBoolean("shuangpin_unicode_hint", false),
                    shuangpinShorthands = obj.optBoolean("shuangpin_shorthands", false),
                    shuangpinPinEnable = obj.optBoolean("shuangpin_pin_enable", true),
                    shuangpinSmartSemicolon = obj.optBoolean("shuangpin_smart_semicolon", true),
                )
            }.getOrNull()
        }
    }
}

/** Mirror of one entry from `hime_scan_schemes` (SPEC §6). */
data class SchemeInfo(
    val dir: String,
    val path: String,
    val name: String,
    val describe: String,
    val author: String,
    val codeType: CodeType,
    val userNgram: Boolean,
) {
    companion object {
        fun parseList(json: String?): List<SchemeInfo> {
            if (json.isNullOrBlank()) return emptyList()
            return runCatching {
                val arr = JSONArray(json)
                ArrayList<SchemeInfo>(arr.length()).also { out ->
                    for (i in 0 until arr.length()) {
                        val o = arr.getJSONObject(i)
                        val dir = o.optString("dir", "")
                        val path = o.optString("path", "")
                        if (dir.isNotEmpty() && path.isNotEmpty()) {
                            out.add(
                                SchemeInfo(
                                    dir = dir,
                                    path = path,
                                    name = o.optString("name", dir).ifBlank { dir },
                                    describe = o.optString("describe", ""),
                                    author = o.optString("author", ""),
                                    codeType = CodeType.fromCode(o.optInt("type", 2)),
                                    userNgram = o.optBoolean("user_ngram", false),
                                )
                            )
                        }
                    }
                }
            }.getOrDefault(emptyList())
        }
    }
}

data class NgramModelInfo(
    val format: String,
    val headerVersion: Int,
    val order: Int,
    val vocab: Int,
    val hotLimit: Int,
    val biRows: Int,
    val triRows: Int,
    val codeBits: Int,
    val codeRangeOct: Int,
    val fileBytes: Long,
    val buildId: String,
    val meta: String,
)

data class ModelStatus(
    val online: Boolean = false,
    val overridePath: String? = null,
    val defaultPath: String? = null,
    val path: String? = null,
    val error: String? = null,
    val modifiedSecs: Long? = null,
    val info: NgramModelInfo? = null,
) {
    companion object {
        fun fromJson(json: String?): ModelStatus {
            if (json.isNullOrBlank()) return ModelStatus()
            return runCatching {
                val o = JSONObject(json)
                val infoObj = o.optJSONObject("info")
                val info = infoObj?.let {
                    NgramModelInfo(
                        format = it.optString("format", ""),
                        headerVersion = it.optInt("header_version", 0),
                        order = it.optInt("order", 0),
                        vocab = it.optInt("vocab", 0),
                        hotLimit = it.optInt("hot_limit", 0),
                        biRows = it.optInt("bi_rows", 0),
                        triRows = it.optInt("tri_rows", 0),
                        codeBits = it.optInt("code_bits", 0),
                        codeRangeOct = it.optInt("code_range_oct", 0),
                        fileBytes = it.optLong("file_bytes", 0L),
                        buildId = it.optString("build_id", ""),
                        meta = it.optString("meta", ""),
                    )
                }
                ModelStatus(
                    online = o.optBoolean("online", false),
                    overridePath = o.optNullableString("override_path"),
                    defaultPath = o.optNullableString("default_path"),
                    path = o.optNullableString("path"),
                    error = o.optNullableString("error"),
                    modifiedSecs = if (o.isNull("modified_secs")) null else o.optLong("modified_secs"),
                    info = info,
                )
            }.getOrDefault(ModelStatus())
        }
    }
}

/** Mirror of `hime_core::models::ModelAssetStatus`. */
data class ModelAssetStatus(
    val id: String,
    val name: String,
    val fileName: String,
    val description: String,
    val downloadUrl: String,
    val expectedBytes: Long,
    val sha256: String,
    val required: Boolean,
    val targetPath: String? = null,
    val installedPath: String? = null,
    val inDataDir: Boolean = false,
    val installed: Boolean = false,
    val fileBytes: Long? = null,
    val error: String? = null,
)

/** Mirror of `hime_core::models::ModelsStatus` (`hime_models_status`). */
data class ModelsStatus(
    val repoUrl: String = "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram",
    val dataDir: String? = null,
    val allInstalled: Boolean = false,
    val coreInstalled: Boolean = false,
    val anyInstalled: Boolean = false,
    val anyMissing: Boolean = false,
    val missingCount: Int = 0,
    val totalBytes: Long = 0L,
    val missingBytes: Long = 0L,
    val assets: List<ModelAssetStatus> = emptyList(),
) {
    companion object {
        fun fromJson(json: String?): ModelsStatus {
            if (json.isNullOrBlank()) return ModelsStatus()
            return runCatching {
                val o = JSONObject(json)
                val arr = o.optJSONArray("assets") ?: JSONArray()
                val assets = ArrayList<ModelAssetStatus>(arr.length())
                for (i in 0 until arr.length()) {
                    val a = arr.getJSONObject(i)
                    assets.add(
                        ModelAssetStatus(
                            id = a.optString("id", ""),
                            name = a.optString("name", ""),
                            fileName = a.optString("file_name", ""),
                            description = a.optString("description", ""),
                            downloadUrl = a.optString("download_url", ""),
                            expectedBytes = a.optLong("expected_bytes", 0L),
                            sha256 = a.optString("sha256", ""),
                            required = a.optBoolean("required", false),
                            targetPath = a.optNullableString("target_path"),
                            installedPath = a.optNullableString("installed_path"),
                            inDataDir = a.optBoolean("in_data_dir", false),
                            installed = a.optBoolean("installed", false),
                            fileBytes = if (a.isNull("file_bytes")) null else a.optLong("file_bytes"),
                            error = a.optNullableString("error"),
                        )
                    )
                }
                ModelsStatus(
                    repoUrl = o.optString("repo_url", "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram"),
                    dataDir = o.optNullableString("data_dir"),
                    allInstalled = o.optBoolean("all_installed", false),
                    coreInstalled = o.optBoolean("core_installed", false),
                    anyInstalled = o.optBoolean("any_installed", false),
                    anyMissing = o.optBoolean("any_missing", false),
                    missingCount = o.optInt("missing_count", 0),
                    totalBytes = o.optLong("total_bytes", 0L),
                    missingBytes = o.optLong("missing_bytes", 0L),
                    assets = assets,
                )
            }.getOrDefault(ModelsStatus())
        }
    }
}

data class ImportedModelItem(
    val id: String,
    val fileName: String,
    val targetPath: String,
    val fileBytes: Long,
)

data class ModelImportReport(
    val ok: Boolean = false,
    val error: String? = null,
    val imported: List<ImportedModelItem> = emptyList(),
) {
    companion object {
        fun fromJson(json: String?): ModelImportReport {
            if (json.isNullOrBlank()) return ModelImportReport(ok = false, error = "引擎未返回导入结果")
            return runCatching {
                val o = JSONObject(json)
                val arr = o.optJSONArray("imported") ?: JSONArray()
                val items = ArrayList<ImportedModelItem>(arr.length())
                for (i in 0 until arr.length()) {
                    val item = arr.getJSONObject(i)
                    items.add(
                        ImportedModelItem(
                            id = item.optString("id", ""),
                            fileName = item.optString("file_name", ""),
                            targetPath = item.optString("target_path", ""),
                            fileBytes = item.optLong("file_bytes", 0L),
                        )
                    )
                }
                ModelImportReport(
                    ok = o.optBoolean("ok", false),
                    error = o.optNullableString("error"),
                    imported = items,
                )
            }.getOrDefault(ModelImportReport(ok = false, error = "无法解析导入结果"))
        }
    }
}

data class Delta4Info(
    val vocab: Int = 0,
    val entries: Int = 0,
    val bytes: Long = 0L,
    val beta: Double = 0.0,
)

data class Delta4Status(
    val enabled: Boolean = true,
    val path: String? = null,
    val loaded: Boolean = false,
    val error: String? = null,
    val info: Delta4Info? = null,
)

data class WordLmInfo(
    val format: String = "",
    val order: Int = 0,
    val vocab: Int = 0,
    val hotLimit: Int = 0,
    val biRows: Int = 0,
    val triRows: Int = 0,
    val quantBits: Int = 0,
    val bytes: Long = 0L,
    val beta: Double = 0.0,
    val buildId: String = "",
)

data class WordLmStatus(
    val enabled: Boolean = true,
    val path: String? = null,
    val loaded: Boolean = false,
    val error: String? = null,
    val info: WordLmInfo? = null,
)

data class RerankStatus(
    val delta4: Delta4Status = Delta4Status(),
    val wordLm: WordLmStatus = WordLmStatus(),
) {
    companion object {
        fun fromJson(json: String?): RerankStatus {
            if (json.isNullOrBlank()) return RerankStatus()
            return runCatching {
                val o = JSONObject(json)
                val d = o.optJSONObject("delta4")
                val infoObj = d?.optJSONObject("info")
                val info = infoObj?.let {
                    Delta4Info(
                        vocab = it.optInt("vocab", 0),
                        entries = it.optInt("entries", 0),
                        bytes = it.optLong("bytes", 0L),
                        beta = it.optDouble("beta", 0.0),
                    )
                }
                val w = o.optJSONObject("word_lm")
                val wInfoObj = w?.optJSONObject("info")
                val wInfo = wInfoObj?.let {
                    WordLmInfo(
                        format = it.optString("format", ""),
                        order = it.optInt("order", 0),
                        vocab = it.optInt("vocab", 0),
                        hotLimit = it.optInt("hot_limit", 0),
                        biRows = it.optInt("bi_rows", 0),
                        triRows = it.optInt("tri_rows", 0),
                        quantBits = it.optInt("quant_bits", 0),
                        bytes = it.optLong("bytes", 0L),
                        beta = it.optDouble("beta", 0.0),
                        buildId = it.optString("build_id", ""),
                    )
                }
                RerankStatus(
                    delta4 = Delta4Status(
                        enabled = d?.optBoolean("enabled", true) ?: true,
                        path = d?.optNullableString("path"),
                        loaded = d?.optBoolean("loaded", false) ?: false,
                        error = d?.optNullableString("error"),
                        info = info,
                    ),
                    wordLm = WordLmStatus(
                        enabled = w?.optBoolean("enabled", true) ?: true,
                        path = w?.optNullableString("path"),
                        loaded = w?.optBoolean("loaded", false) ?: false,
                        error = w?.optNullableString("error"),
                        info = wInfo,
                    ),
                )
            }.getOrDefault(RerankStatus())
        }
    }
}

/** UI-facing transfer state for online ModelScope downloads and offline SAF imports. */
data class ModelDownloadState(
    val isDownloading: Boolean = false,
    val isImporting: Boolean = false,
    val isVerifying: Boolean = false,
    val currentAssetId: String? = null,
    val currentFileName: String = "",
    val completedCount: Int = 0,
    val totalCount: Int = 0,
    val currentBytesWritten: Long = 0L,
    val currentBytesExpected: Long = 0L,
    val completedBytesBaseline: Long = 0L,
    val totalBytesExpected: Long = 0L,
    val bytesPerSecond: Long = 0L,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
) {
    val isBusy: Boolean get() = isDownloading || isImporting

    val overallProgress: Float
        get() {
            val total = totalBytesExpected.coerceAtLeast(1L)
            val current = currentBytesWritten.coerceAtLeast(0L)
            return ((completedBytesBaseline + current).toDouble() / total.toDouble())
                .toFloat()
                .coerceIn(0f, 1f)
        }
}

data class UserNgramInfo(
    val format: String = "",
    val storage: String = "",
    val path: String = "",
    val exists: Boolean = false,
    val fileBytes: Long = 0L,
    val unigrams: Int = 0,
    val bigrams: Int = 0,
    val trigrams: Int = 0,
    val vocab: Int = 0,
    val unigramTotal: Long = 0L,
    val error: String? = null,
) {
    companion object {
        fun fromJsonObject(o: JSONObject?): UserNgramInfo? {
            if (o == null) return null
            return UserNgramInfo(
                format = o.optString("format", ""),
                storage = o.optString("storage", ""),
                path = o.optString("path", ""),
                exists = o.optBoolean("exists", false),
                fileBytes = o.optLong("file_bytes", 0L),
                unigrams = o.optInt("unigrams", 0),
                bigrams = o.optInt("bigrams", 0),
                trigrams = o.optInt("trigrams", 0),
                vocab = o.optInt("vocab", 0),
                unigramTotal = o.optLong("unigram_total", 0L),
                error = o.optNullableString("error"),
            )
        }
    }
}

data class UserNgramStatus(
    val active: Boolean = false,
    val path: String? = null,
    val folder: String? = null,
    val info: UserNgramInfo? = null,
) {
    companion object {
        fun fromJson(json: String?): UserNgramStatus {
            if (json.isNullOrBlank()) return UserNgramStatus()
            return runCatching {
                val o = JSONObject(json)
                UserNgramStatus(
                    active = o.optBoolean("active", false),
                    path = o.optNullableString("path"),
                    folder = o.optNullableString("folder"),
                    info = UserNgramInfo.fromJsonObject(o.optJSONObject("info")),
                )
            }.getOrDefault(UserNgramStatus())
        }
    }
}

data class UserNgramEntry(
    val scope: String,
    val key: String,
    val prev2: String,
    val prev: String,
    val text: String,
    val count: Long,
    val total: Long,
) {
    val contextLabel: String
        get() = when (scope) {
            "trigram" -> "$prev2 · $prev"
            "bigram" -> prev
            else -> "—"
        }
}

data class UserNgramQueryResult(
    val scope: String = "char",
    val total: Int = 0,
    val entries: List<UserNgramEntry> = emptyList(),
    val info: UserNgramInfo? = null,
) {
    companion object {
        fun fromJson(json: String?): UserNgramQueryResult {
            if (json.isNullOrBlank()) return UserNgramQueryResult()
            return runCatching {
                val o = JSONObject(json)
                val arr = o.optJSONArray("entries") ?: JSONArray()
                val entries = ArrayList<UserNgramEntry>(arr.length())
                for (i in 0 until arr.length()) {
                    val e = arr.getJSONObject(i)
                    entries.add(
                        UserNgramEntry(
                            scope = e.optString("scope", "char"),
                            key = e.optString("key", ""),
                            prev2 = e.optString("prev2", ""),
                            prev = e.optString("prev", ""),
                            text = e.optString("text", ""),
                            count = e.optLong("count", 0L),
                            total = e.optLong("total", 0L),
                        )
                    )
                }
                UserNgramQueryResult(
                    scope = o.optString("scope", "char"),
                    total = o.optInt("total", entries.size),
                    entries = entries,
                    info = UserNgramInfo.fromJsonObject(o.optJSONObject("info")),
                )
            }.getOrDefault(UserNgramQueryResult())
        }
    }
}

data class TypingStatsSnapshot(
    val activeScheme: String = "",
    val path: String = "",
    val exists: Boolean = false,
    val fileBytes: Long = 0L,
    val totalChars: Long = 0L,
    val todayChars: Long = 0L,
    val weekChars: Long = 0L,
    val monthChars: Long = 0L,
    val yearChars: Long = 0L,
    val runs: Long = 0L,
    val charsPerMin: Double = 0.0,
    val keysPerSec: Double = 0.0,
    val codeLength: Double = 0.0,
    val selections: Long = 0L,
    val preferred: Long = 0L,
    val firstChoiceRate: Double = 0.0,
    val error: String? = null,
) {
    companion object {
        fun fromJson(json: String?): TypingStatsSnapshot {
            if (json.isNullOrBlank()) return TypingStatsSnapshot()
            return runCatching {
                val o = JSONObject(json)
                val chars = o.optJSONObject("chars")
                val speed = o.optJSONObject("speed")
                val fc = o.optJSONObject("first_choice")
                TypingStatsSnapshot(
                    activeScheme = o.optString("active_scheme", ""),
                    path = o.optString("path", ""),
                    exists = o.optBoolean("exists", false),
                    fileBytes = o.optLong("file_bytes", 0L),
                    totalChars = chars?.optLong("total", 0L) ?: 0L,
                    todayChars = chars?.optLong("today", 0L) ?: 0L,
                    weekChars = chars?.optLong("week", 0L) ?: 0L,
                    monthChars = chars?.optLong("month", 0L) ?: 0L,
                    yearChars = chars?.optLong("year", 0L) ?: 0L,
                    runs = speed?.optLong("runs", 0L) ?: 0L,
                    charsPerMin = speed?.optDouble("chars_per_min", 0.0) ?: 0.0,
                    keysPerSec = speed?.optDouble("keys_per_sec", 0.0) ?: 0.0,
                    codeLength = speed?.optDouble("code_length", 0.0) ?: 0.0,
                    selections = fc?.optLong("selections", 0L) ?: 0L,
                    preferred = fc?.optLong("preferred", 0L) ?: 0L,
                    firstChoiceRate = fc?.optDouble("rate", 0.0) ?: 0.0,
                    error = o.optNullableString("error"),
                )
            }.getOrDefault(TypingStatsSnapshot())
        }
    }
}

private fun JSONObject.optNullableString(key: String): String? =
    if (isNull(key)) null else optString(key).takeIf { it.isNotEmpty() }
