package com.hime.ime

import com.hime.ime.engine.EngineResponse
import com.hime.ime.engine.SwitchlessRouteDecision
import com.hime.ime.engine.SwitchlessSegmentKind
import com.hime.ime.switchless.SwitchlessApplyOutcome
import com.hime.ime.switchless.SwitchlessPrepareOutcome
import com.hime.ime.switchless.SwitchlessRevertOutcome
import com.hime.ime.switchless.SwitchlessSettings
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SwitchlessAndroidTest {
    @Test
    fun parseEngineResponseWithSwitchlessPreviewSegments() {
        val json = """
            {
              "handled": false,
              "commit_text": null,
              "replace_text": null,
              "preedit": "",
              "code_line": "",
              "code_in_window": false,
              "candidates": [],
              "focus": 0,
              "page": 0,
              "page_count": 0,
              "switchless": {
                "active": true,
                "raw_draft": "nihao Rust",
                "raw_utf16_len": 10,
                "preview_text": "你好 Rust",
                "segments": [
                  {"raw": "nihao", "display": "你好", "kind": "decoded"},
                  {"raw": " ", "display": " ", "kind": "punctuation"},
                  {"raw": "Rust", "display": "Rust", "kind": "latin"}
                ],
                "candidates": [
                  {"text": "你好 Rust", "comment": "", "code": "", "spans": []}
                ],
                "route": "byok",
                "route_reason": "AI 混输",
                "has_unmatched": false,
                "can_revert": true,
                "scheme_label": "全拼"
              }
            }
        """.trimIndent()

        val resp = EngineResponse.fromJson(json)!!
        assertFalse(resp.handled)
        assertFalse(resp.isIdlePassthrough)
        val sl = resp.switchless
        assertNotNull(sl)
        assertTrue(sl!!.active)
        assertEquals("nihao Rust", sl.rawDraft)
        assertEquals("你好 Rust", sl.previewText)
        assertEquals(SwitchlessRouteDecision.BYOK, sl.route)
        assertEquals(3, sl.segments.size)
        assertEquals(SwitchlessSegmentKind.DECODED, sl.segments[0].kind)
        assertEquals(SwitchlessSegmentKind.LATIN, sl.segments[2].kind)
        assertTrue(sl.canRevert)
    }

    @Test
    fun switchlessSettingsAndOutcomesRoundTripCleanly() {
        val original = SwitchlessSettings(
            enabled = true,
            showLivePreview = true,
            triggerKey = "caps_lock",
            forceAiKey = "option_return",
            doubleTapMenu = true,
            doubleTapWindowMs = 240,
            routingMode = "smart_auto",
            protocol = "unimetype_short_v3",
            endpoint = "http://127.0.0.1:1234/v1",
            apiKey = "sk-local-test",
            model = "unimetype-transliteration-4b",
            timeoutSeconds = 20,
            targetLanguages = listOf("zh-Hans", "ja", "fr"),
            contextChars = 120,
            privacyMasking = true,
            smartPunctuation = true,
            autoSpace = true,
            polishPrompt = "concise",
        )
        val roundTrip = SwitchlessSettings.fromJsonObject(original.toJsonObject())
        assertEquals(original, roundTrip)

        val byokOutcome = SwitchlessPrepareOutcome.fromJsonObject(
            JSONObject(
                """
                {
                  "mode": "byok",
                  "request_id": 7,
                  "action": "convert",
                  "replace_utf16_len": 10,
                  "expected_original": "nihao Rust",
                  "from_selection": false,
                  "http": {
                    "url": "http://127.0.0.1:1234/v1/chat/completions",
                    "method": "POST",
                    "headers": [["Content-Type", "application/json"]],
                    "body": "{}",
                    "timeout_seconds": 15
                  }
                }
                """.trimIndent()
            )
        )!!
        assertEquals("byok", byokOutcome.mode)
        assertEquals(7L, byokOutcome.requestId)
        assertEquals("http://127.0.0.1:1234/v1/chat/completions", byokOutcome.http?.url)

        val applied = SwitchlessApplyOutcome.fromJsonObject(
            JSONObject("""{"replace_utf16_len":5,"expected_original":"nihao","commit_text":"你好","from_selection":false,"can_revert":true}""")
        )!!
        assertEquals("你好", applied.commitText)

        val rev = SwitchlessRevertOutcome.fromJsonObject(
            JSONObject("""{"replace_utf16_len":2,"expected_committed":"你好","restore_text":"nihao","can_revert":false}""")
        )!!
        assertEquals("nihao", rev.restoreText)
    }
}
