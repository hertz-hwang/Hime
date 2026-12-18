package com.hime.ime

import com.hime.ime.engine.CodeType
import com.hime.ime.engine.DiffKind
import com.hime.ime.engine.EngineConfig
import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.FuzzyPinyinConfig
import com.hime.ime.engine.ModelDownloadState
import com.hime.ime.engine.ModelDownloader
import com.hime.ime.engine.ModelImportReport
import com.hime.ime.engine.ModelStatus
import com.hime.ime.engine.ModelsStatus
import com.hime.ime.engine.RerankStatus
import com.hime.ime.engine.SchemeInfo
import com.hime.ime.engine.TypingStatsSnapshot
import com.hime.ime.engine.UserNgramQueryResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class EngineModelsTest {
    @Test
    fun parseEngineResponseWithDiffSpansAndEmoji() {
        val json = """
            {
              "handled": true,
              "commit_text": null,
              "replace_text": null,
              "preedit": "wjxvgk",
              "code_line": "wj xv gk",
              "code_in_window": false,
              "candidates": [
                {
                  "text": "我想去😀",
                  "comment": "~d",
                  "code": "wj xv gk",
                  "spans": [
                    {"text": "我想", "kind": "equal"},
                    {"text": "去", "kind": "modified"},
                    {"text": "😀", "kind": "inserted"}
                  ]
                },
                {
                  "text": "我去",
                  "comment": "",
                  "code": "wj gk",
                  "spans": [
                    {"text": "我", "kind": "equal"},
                    {"text": "去", "kind": "deleted"}
                  ]
                }
              ],
              "focus": 1,
              "page": 2,
              "page_count": 4
            }
        """.trimIndent()

        val resp = EngineResponse.fromJson(json)!!
        assertTrue(resp.handled)
        assertNull(resp.commitText)
        assertEquals("wjxvgk", resp.preedit)
        assertEquals("wj xv gk", resp.codeLine)
        assertTrue(resp.isComposing)
        assertEquals(2, resp.candidates.size)
        assertEquals("我想去😀", resp.candidates[0].text)
        assertEquals("~d", resp.candidates[0].comment)
        assertEquals(DiffKind.MODIFIED, resp.candidates[0].spans[1].kind)
        assertEquals(DiffKind.INSERTED, resp.candidates[0].spans[2].kind)
        assertEquals(DiffKind.DELETED, resp.candidates[1].spans[1].kind)
        assertEquals(1, resp.focus)
        assertEquals(2, resp.page)
        assertEquals(4, resp.pageCount)
    }

    @Test
    fun engineConfigRoundTripsAllMoranShuangpinFields() {
        val original = EngineConfig(
            pageSize = 7,
            maxCodeLen = 4,
            codeType = CodeType.SHUANGPIN.code,
            autoCommit = true,
            autoCommitLength = 4,
            commitNextCode = 5,
            asciiPunct = 1,
            userNgram = true,
            englishPunctAfterAlnum = true,
            semicolonQuoteSelect = true,
            showCodeInWindow = true,
            verticalCandidates = false,
            shuangpinPreeditPinyin = true,
            autoSpace = true,
            shuangpinMode = "aux_filter",
            shuangpinFlykeys = false,
            shuangpinFuzzy = FuzzyPinyinConfig(zZh = true, nL = true, anAng = true),
            shuangpinInflexible = true,
            shuangpinInjectFixedWords = false,
            shuangpinInjectFixedChars = true,
            shuangpinInjectPrioritize = "char",
            shuangpinIjrq = false,
            shuangpinIjrqWord = true,
            shuangpinWordFilter = true,
            shuangpinAuxPosition = "first",
            shuangpinAuxPriority = false,
            shuangpinSentencePriority = false,
            shuangpinCharPriority = true,
            shuangpinAuxHint = true,
            shuangpinQuickCodeHint = true,
            shuangpinQuickSymbols = true,
            shuangpinEnglish = false,
            shuangpinEmoji = true,
            shuangpinTraditional = true,
            shuangpinExtendedCharset = true,
            shuangpinChaifen = true,
            shuangpinPinyinHint = true,
            shuangpinUnicodeHint = true,
            shuangpinShorthands = true,
            shuangpinPinEnable = false,
            shuangpinSmartSemicolon = false,
        )

        val parsed = EngineConfig.fromJson(original.toJson())
        assertEquals(original, parsed)
    }

    @Test
    fun parseSchemeListAndDiagnosticsSnapshots() {
        val schemesJson = """
            [
              {"dir":"flypy","path":"/data/bundled/schemes/flypy","name":"小鹤双拼","describe":"魔然双拼","author":"Hime","type":1,"user_ngram":true},
              {"dir":"liuli_v1_sentence","path":"/data/bundled/schemes/liuli_v1_sentence","name":"琉璃整句","describe":"整句","author":"Hime","type":3,"user_ngram":true}
            ]
        """.trimIndent()
        val schemes = SchemeInfo.parseList(schemesJson)
        assertEquals(2, schemes.size)
        assertEquals(CodeType.SHUANGPIN, schemes[0].codeType)
        assertEquals(CodeType.XINGMA_SENTENCE, schemes[1].codeType)
        assertTrue(schemes[0].userNgram)

        val modelJson = """
            {
              "online": true,
              "override_path": null,
              "default_path": "/files/hime/sentence-ngram.hng",
              "path": "/files/hime/sentence-ngram.hng",
              "error": null,
              "modified_secs": 1700000000,
              "info": {
                "format": "HFNGMF", "header_version": 1, "order": 3,
                "vocab": 12000, "hot_limit": 2048, "bi_rows": 80000,
                "tri_rows": 200000, "code_bits": 8, "code_range_oct": 24,
                "file_bytes": 15728640, "build_id": "v1", "meta": "{}"
              }
            }
        """.trimIndent()
        val ms = ModelStatus.fromJson(modelJson)
        assertTrue(ms.online)
        assertEquals(12000, ms.info?.vocab)

        val statsJson = """
            {
              "active_scheme": "flypy",
              "exists": true,
              "chars": {"total": 1200, "today": 85, "week": 400, "month": 900, "year": 1200},
              "speed": {"runs": 5, "chars_per_min": 92.5, "keys_per_sec": 3.4, "code_length": 2.2},
              "first_choice": {"selections": 100, "preferred": 94, "rate": 94.0}
            }
        """.trimIndent()
        val stats = TypingStatsSnapshot.fromJson(statsJson)
        assertEquals(85L, stats.todayChars)
        assertEquals(94.0, stats.firstChoiceRate, 0.001)

        val queryJson = """
            {
              "scope": "bigram",
              "total": 1,
              "entries": [
                {"scope": "bigram", "key": "你\t好", "prev2": "", "prev": "你", "text": "好", "count": 12, "total": 20}
              ]
            }
        """.trimIndent()
        val query = UserNgramQueryResult.fromJson(queryJson)
        assertEquals(1, query.total)
        assertEquals("你", query.entries[0].contextLabel)
        assertFalse(EngineResponse.EMPTY.isComposing)
    }

    @Test
    fun parseModelsCatalogImportReportRerankAndServerHashHeaders() {
        val modelsJson = """
            {
              "repo_url": "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram",
              "data_dir": "/data/user/0/com.hime.ime/files/hime",
              "all_installed": false,
              "core_installed": false,
              "any_installed": false,
              "any_missing": true,
              "missing_count": 3,
              "total_bytes": 434772792,
              "missing_bytes": 434772792,
              "assets": [
                {
                  "id": "sentence_ngram",
                  "name": "字级 3-gram 整句模型",
                  "file_name": "sentence-ngram.hng2",
                  "description": "char 3-gram v2",
                  "download_url": "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-ngram.hng2",
                  "expected_bytes": 232763648,
                  "sha256": "3a56beeb44a5ae5e257c539723851c723204b43400638a321234216fc597e00a",
                  "required": true,
                  "target_path": "/data/user/0/com.hime.ime/files/hime/sentence-ngram.hng2",
                  "installed_path": null,
                  "in_data_dir": false,
                  "installed": false,
                  "file_bytes": null,
                  "error": null
                },
                {
                  "id": "sentence_delta4",
                  "name": "字符 4-gram 重排增量表",
                  "file_name": "sentence-delta4.h4d",
                  "description": "4-gram",
                  "download_url": "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-delta4.h4d",
                  "expected_bytes": 89181240,
                  "sha256": "51b467fc76065a3dbe820447d7b55f5336adc389ec642f32c7948ebf0951a46f",
                  "required": false,
                  "target_path": "/data/user/0/com.hime.ime/files/hime/sentence-delta4.h4d",
                  "installed_path": null,
                  "in_data_dir": false,
                  "installed": false,
                  "file_bytes": null,
                  "error": null
                },
                {
                  "id": "word_ngram",
                  "name": "词级 3-gram 语言模型",
                  "file_name": "word-ngram.hwng",
                  "description": "word 3-gram v2",
                  "download_url": "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/word-ngram.hwng",
                  "expected_bytes": 112827904,
                  "sha256": "33c445f31005f82b070431b05c08f043c25e115499876d71843ba71d7a49a694",
                  "required": false,
                  "target_path": "/data/user/0/com.hime.ime/files/hime/word-ngram.hwng",
                  "installed_path": null,
                  "in_data_dir": false,
                  "installed": false,
                  "file_bytes": null,
                  "error": null
                }
              ]
            }
        """.trimIndent()
        val models = ModelsStatus.fromJson(modelsJson)
        assertTrue(models.anyMissing)
        assertFalse(models.allInstalled)
        assertEquals(3, models.missingCount)
        assertEquals(3, models.assets.size)
        assertEquals("sentence-ngram.hng2", models.assets[0].fileName)
        assertEquals(89181240L, models.assets[1].expectedBytes)
        assertEquals("word-ngram.hwng", models.assets[2].fileName)
        assertEquals(112827904L, models.assets[2].expectedBytes)

        val importJson = """
            {
              "ok": true,
              "error": null,
              "imported": [
                {"id": "word_ngram", "file_name": "word-ngram.hwng", "target_path": "/files/hime/word-ngram.hwng", "file_bytes": 112827904}
              ]
            }
        """.trimIndent()
        val report = ModelImportReport.fromJson(importJson)
        assertTrue(report.ok)
        assertEquals(1, report.imported.size)
        assertEquals("word-ngram.hwng", report.imported[0].fileName)

        val rerankJson = """
            {
              "delta4":{"enabled":true,"path":"/files/hime/sentence-delta4.h4d","loaded":true,"error":null,"info":{"vocab":8000,"entries":12345,"bytes":89181240,"beta":1.1}},
              "word_lm":{"enabled":true,"path":"/files/hime/word-ngram.hwng","loaded":false,"error":null,"info":{"format":"HFNGMF v2","order":3,"vocab":200003,"hot_limit":4096,"bi_rows":120000,"tri_rows":500000,"quant_bits":8,"bytes":112827904,"beta":0.3,"build_id":"hng_forge"}}
            }
        """.trimIndent()
        val rerank = RerankStatus.fromJson(rerankJson)
        assertTrue(rerank.delta4.loaded)
        assertEquals(12345, rerank.delta4.info?.entries)
        assertTrue(rerank.wordLm.enabled)
        assertFalse(rerank.wordLm.loaded)
        assertEquals(200003, rerank.wordLm.info?.vocab)
        assertEquals(3, rerank.wordLm.info?.order)

        val dl = ModelDownloadState(
            isDownloading = true,
            completedBytesBaseline = 100L,
            currentBytesWritten = 150L,
            totalBytesExpected = 500L,
        )
        assertEquals(0.5f, dl.overallProgress, 0.001f)

        val sha = ModelDownloader.extractServerSha256(
            mapOf(
                "x-oss-hash-func" to listOf("SHA-256"),
                "x-oss-hash-value" to listOf("33C445F31005F82B070431B05C08F043C25E115499876D71843BA71D7A49A694"),
            )
        )
        assertEquals("33c445f31005f82b070431b05c08f043c25e115499876d71843ba71d7a49a694", sha)
    }
}
