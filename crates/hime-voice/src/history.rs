//! Retained dictation history store, bounded WAV audio archive, transcript
//! version switching, daily usage rollup, and dictation statistics.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::audio::{encode_wav_i16, TARGET_SAMPLE_RATE};
use crate::settings::{atomic_write_owner_only, HistoryRetention};

const MAX_ENTRIES: usize = 10_000;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_TOTAL_TEXT_BYTES: usize = 16 * 1024 * 1024;
const MAX_RECORDINGS_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_SEARCH_RESULTS: usize = 200;

/// Kind of dictation result recorded in history.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    #[default]
    Dictation,
    Raw,
}

/// An earlier transcript version preserved when the user re-transcribes a
/// retained recording with another model.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HistoryVersion {
    pub timestamp_ms: u64,
    pub raw_text: String,
    pub final_text: String,
    pub model: Option<String>,
    pub language: Option<String>,
    pub inference_ms: u64,
}

/// One retained voice dictation record.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: u64,
    pub timestamp_ms: u64,
    pub kind: HistoryKind,
    pub raw_text: String,
    pub final_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode_name: Option<String>,
    #[serde(default)]
    pub processing_ms: u64,
    #[serde(default)]
    pub audio_ms: u64,
    #[serde(default)]
    pub inference_ms: u64,
    #[serde(default)]
    pub total_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub recording_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<HistoryVersion>,
}

impl HistoryEntry {
    fn text_bytes(&self) -> usize {
        self.raw_text.len()
            + self.final_text.len()
            + self
                .versions
                .iter()
                .map(|v| v.raw_text.len() + v.final_text.len())
                .sum::<usize>()
    }
}

/// Daily rollup counts that outlive history retention pruning.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DailyUsage {
    pub date: String,
    pub dictations: u64,
    pub words: u64,
    pub chars: u64,
    pub audio_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppUsageCount {
    pub application: String,
    pub count: u64,
}

/// Summary statistics shown in the Dictation Stats dashboard.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HistoryStats {
    pub total_dictations: u64,
    pub total_words: u64,
    pub total_chars: u64,
    pub total_audio_ms: u64,
    pub estimated_time_saved_secs: u64,
    pub typing_wpm: u32,
    pub retained_entries: usize,
    pub recordings_bytes: u64,
    pub top_apps: Vec<AppUsageCount>,
    pub recent_days: Vec<DailyUsage>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct HistoryImage {
    version: u32,
    next_id: u64,
    entries: Vec<HistoryEntry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct UsageImage {
    days: BTreeMap<String, DailyUsage>,
}

/// Parameters for inserting a newly completed dictation entry.
pub struct NewHistoryEntry {
    pub kind: HistoryKind,
    pub raw_text: String,
    pub final_text: String,
    pub application: Option<String>,
    pub mode_name: Option<String>,
    pub processing_ms: u64,
    pub audio_ms: u64,
    pub inference_ms: u64,
    pub total_ms: u64,
    pub model: Option<String>,
    pub language: Option<String>,
}

/// Owner-only bounded dictation history & recordings store.
pub struct HistoryStore {
    history_path: PathBuf,
    usage_path: PathBuf,
    recordings_dir: PathBuf,
    image: HistoryImage,
    usage: UsageImage,
    /// Most recent successfully inserted text (available for Paste Last even when
    /// history retention is Off).
    last_inserted: Option<String>,
}

impl HistoryStore {
    pub fn load(history_path: PathBuf, usage_path: PathBuf, recordings_dir: PathBuf) -> Self {
        let mut image: HistoryImage = fs::read_to_string(&history_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        if image.next_id == 0 {
            image.next_id = image.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        }
        let usage: UsageImage = fs::read_to_string(&usage_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let last_inserted = image
            .entries
            .first()
            .map(|e| e.final_text.clone())
            .filter(|s| !s.trim().is_empty());

        Self {
            history_path,
            usage_path,
            recordings_dir,
            image,
            usage,
            last_inserted,
        }
    }

    pub fn last_paste_text(&self) -> Option<&str> {
        self.last_inserted
            .as_deref()
            .or_else(|| self.image.entries.first().map(|e| e.final_text.as_str()))
    }

    pub fn recording_path(&self, id: u64) -> PathBuf {
        self.recordings_dir.join(format!("{id}.wav"))
    }

    pub fn entry(&self, id: u64) -> Option<&HistoryEntry> {
        self.image.entries.iter().find(|e| e.id == id)
    }

    /// Record a completed dictation, optionally saving its 16 kHz WAV clip,
    /// updating daily usage totals, enforcing retention/byte caps, and saving.
    pub fn record(
        &mut self,
        input: NewHistoryEntry,
        retention: HistoryRetention,
        keep_audio: bool,
        pcm_16k: Option<&[f32]>,
    ) -> Option<HistoryEntry> {
        let final_text = truncate_utf8(&input.final_text, MAX_TEXT_BYTES);
        let raw_text = truncate_utf8(&input.raw_text, MAX_TEXT_BYTES);
        if final_text.trim().is_empty() {
            return None;
        }
        self.last_inserted = Some(final_text.clone());

        let now_ms = now_unix_ms();
        self.record_usage(&final_text, input.audio_ms, now_ms);

        if retention.is_off() {
            let _ = self.save_usage();
            return None;
        }

        let id = self.image.next_id.max(1);
        self.image.next_id = id + 1;

        let mut recording_bytes = 0u64;
        if keep_audio {
            if let Some(samples) = pcm_16k.filter(|s| !s.is_empty()) {
                let wav = encode_wav_i16(samples, TARGET_SAMPLE_RATE);
                let wav_path = self.recording_path(id);
                if atomic_write_owner_only(&wav_path, &wav).is_ok() {
                    recording_bytes = wav.len() as u64;
                }
            }
        }

        let entry = HistoryEntry {
            id,
            timestamp_ms: now_ms,
            kind: input.kind,
            raw_text,
            final_text,
            application: input.application,
            mode_name: input.mode_name,
            processing_ms: input.processing_ms,
            audio_ms: input.audio_ms,
            inference_ms: input.inference_ms,
            total_ms: input.total_ms,
            recording_bytes,
            model: input.model,
            language: input.language,
            versions: Vec::new(),
        };

        self.image.entries.insert(0, entry.clone());
        self.prune(retention, now_ms);
        let _ = self.save_history();
        let _ = self.save_usage();
        Some(entry)
    }

    /// Replace an entry's active transcript after re-transcribing with another
    /// model, preserving the previous transcript in `entry.versions`.
    pub fn apply_retranscription(
        &mut self,
        id: u64,
        raw_text: String,
        final_text: String,
        model: String,
        language: Option<String>,
        inference_ms: u64,
    ) -> Option<HistoryEntry> {
        let entry = self.image.entries.iter_mut().find(|e| e.id == id)?;
        let prev = HistoryVersion {
            timestamp_ms: entry.timestamp_ms,
            raw_text: entry.raw_text.clone(),
            final_text: entry.final_text.clone(),
            model: entry.model.clone(),
            language: entry.language.clone(),
            inference_ms: entry.inference_ms,
        };
        entry.versions.insert(0, prev);
        if entry.versions.len() > 20 {
            entry.versions.truncate(20);
        }
        entry.raw_text = truncate_utf8(&raw_text, MAX_TEXT_BYTES);
        entry.final_text = truncate_utf8(&final_text, MAX_TEXT_BYTES);
        entry.model = Some(model);
        entry.language = language;
        entry.inference_ms = inference_ms;
        let updated = entry.clone();
        let _ = self.save_history();
        Some(updated)
    }

    /// Swap the active transcript with `versions[version_index]`.
    pub fn restore_version(&mut self, id: u64, version_index: usize) -> Option<HistoryEntry> {
        let entry = self.image.entries.iter_mut().find(|e| e.id == id)?;
        if version_index >= entry.versions.len() {
            return None;
        }
        let chosen = entry.versions.remove(version_index);
        let previous = HistoryVersion {
            timestamp_ms: now_unix_ms(),
            raw_text: std::mem::replace(&mut entry.raw_text, chosen.raw_text),
            final_text: std::mem::replace(&mut entry.final_text, chosen.final_text),
            model: std::mem::replace(&mut entry.model, chosen.model),
            language: std::mem::replace(&mut entry.language, chosen.language),
            inference_ms: std::mem::replace(&mut entry.inference_ms, chosen.inference_ms),
        };
        entry.versions.insert(0, previous);
        let updated = entry.clone();
        let _ = self.save_history();
        Some(updated)
    }

    /// Query retained entries (newest first) filtered by case-insensitive substring.
    pub fn search(&self, query: &str, limit: usize) -> Vec<HistoryEntry> {
        let q = query.trim().to_lowercase();
        let cap = limit.clamp(1, MAX_SEARCH_RESULTS);
        self.image
            .entries
            .iter()
            .filter(|e| {
                if q.is_empty() {
                    return true;
                }
                e.final_text.to_lowercase().contains(&q)
                    || e.raw_text.to_lowercase().contains(&q)
                    || e.application
                        .as_deref()
                        .is_some_and(|a| a.to_lowercase().contains(&q))
                    || e.model
                        .as_deref()
                        .is_some_and(|m| m.to_lowercase().contains(&q))
            })
            .take(cap)
            .cloned()
            .collect()
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.image.entries.len();
        self.image.entries.retain(|e| e.id != id);
        if self.image.entries.len() != before {
            let _ = fs::remove_file(self.recording_path(id));
            let _ = self.save_history();
            return true;
        }
        false
    }

    pub fn clear_all(&mut self) {
        for e in &self.image.entries {
            if e.recording_bytes > 0 {
                let _ = fs::remove_file(self.recording_path(e.id));
            }
        }
        self.image.entries.clear();
        let _ = self.save_history();
    }

    pub fn prune(&mut self, retention: HistoryRetention, now_ms: u64) {
        if let Some(cutoff) = retention.cutoff(now_ms) {
            let mut removed_ids = Vec::new();
            self.image.entries.retain(|e| {
                let keep = e.timestamp_ms >= cutoff;
                if !keep && e.recording_bytes > 0 {
                    removed_ids.push(e.id);
                }
                keep
            });
            for id in removed_ids {
                let _ = fs::remove_file(self.recording_path(id));
            }
        }
        if self.image.entries.len() > MAX_ENTRIES {
            let rec_dir = self.recordings_dir.clone();
            for dropped in self.image.entries.drain(MAX_ENTRIES..) {
                if dropped.recording_bytes > 0 {
                    let _ = fs::remove_file(rec_dir.join(format!("{}.wav", dropped.id)));
                }
            }
        }
        let mut total_text = 0usize;
        let mut keep_count = self.image.entries.len();
        for (idx, e) in self.image.entries.iter().enumerate() {
            total_text += e.text_bytes();
            if total_text > MAX_TOTAL_TEXT_BYTES {
                keep_count = idx;
                break;
            }
        }
        if keep_count < self.image.entries.len() {
            let rec_dir = self.recordings_dir.clone();
            for dropped in self.image.entries.drain(keep_count..) {
                if dropped.recording_bytes > 0 {
                    let _ = fs::remove_file(rec_dir.join(format!("{}.wav", dropped.id)));
                }
            }
        }

        // Enforce 256 MiB audio archive ceiling, evicting oldest audio files first.
        let mut total_audio: u64 = self.image.entries.iter().map(|e| e.recording_bytes).sum();
        if total_audio > MAX_RECORDINGS_BYTES {
            let rec_dir = self.recordings_dir.clone();
            for entry in self.image.entries.iter_mut().rev() {
                if total_audio <= MAX_RECORDINGS_BYTES {
                    break;
                }
                if entry.recording_bytes > 0 {
                    let _ = fs::remove_file(rec_dir.join(format!("{}.wav", entry.id)));
                    total_audio = total_audio.saturating_sub(entry.recording_bytes);
                    entry.recording_bytes = 0;
                }
            }
        }
    }

    pub fn stats(&self, typing_wpm: u32) -> HistoryStats {
        let wpm = typing_wpm.clamp(10, 200);
        let mut total_dictations = 0u64;
        let mut total_words = 0u64;
        let mut total_chars = 0u64;
        let mut total_audio_ms = 0u64;

        for day in self.usage.days.values() {
            total_dictations += day.dictations;
            total_words += day.words;
            total_chars += day.chars;
            total_audio_ms += day.audio_ms;
        }

        // Estimated typing time minus actual speaking time.
        let typing_secs = (total_words as f64 / f64::from(wpm)) * 60.0;
        let speaking_secs = total_audio_ms as f64 / 1000.0;
        let saved_secs = (typing_secs - speaking_secs).max(0.0).round() as u64;

        let mut app_counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut recordings_bytes = 0u64;
        for entry in &self.image.entries {
            recordings_bytes += entry.recording_bytes;
            if let Some(app) = entry.application.as_deref().filter(|s| !s.is_empty()) {
                *app_counts.entry(app.to_owned()).or_insert(0) += 1;
            }
        }
        let mut top_apps: Vec<AppUsageCount> = app_counts
            .into_iter()
            .map(|(application, count)| AppUsageCount { application, count })
            .collect();
        top_apps.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.application.cmp(&b.application)));
        top_apps.truncate(8);

        let recent_days: Vec<DailyUsage> = self
            .usage
            .days
            .values()
            .rev()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        HistoryStats {
            total_dictations,
            total_words,
            total_chars,
            total_audio_ms,
            estimated_time_saved_secs: saved_secs,
            typing_wpm: wpm,
            retained_entries: self.image.entries.len(),
            recordings_bytes,
            top_apps,
            recent_days,
        }
    }

    fn record_usage(&mut self, text: &str, audio_ms: u64, now_ms: u64) {
        let date = format_utc_date(now_ms);
        let words = count_words_and_cjk(text);
        let chars = text.chars().filter(|c| !c.is_whitespace()).count() as u64;
        let day = self
            .usage
            .days
            .entry(date.clone())
            .or_insert_with(|| DailyUsage {
                date,
                ..Default::default()
            });
        day.dictations += 1;
        day.words += words;
        day.chars += chars;
        day.audio_ms += audio_ms;
    }

    fn save_history(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.image)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write_owner_only(&self.history_path, &bytes)
    }

    fn save_usage(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.usage)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write_owner_only(&self.usage_path, &bytes)
    }
}

/// Count English words plus CJK characters (normalized ~1.5 Han chars per WPM unit).
fn count_words_and_cjk(text: &str) -> u64 {
    let mut cjk = 0u64;
    let mut latin_words = 0u64;
    let mut in_latin = false;
    for ch in text.chars() {
        if crate::text::is_han(ch) || crate::text::is_kana(ch) {
            cjk += 1;
            in_latin = false;
        } else if ch.is_alphanumeric() {
            if !in_latin {
                latin_words += 1;
                in_latin = true;
            }
        } else {
            in_latin = false;
        }
    }
    latin_words + cjk
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn format_utc_date(unix_ms: u64) -> String {
    let days = (unix_ms / 86_400_000) as i64;
    // Howard Hinnant civil-from-days algorithm (UTC YYYY-MM-DD).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_record_search_retranscribe_and_delete() {
        let dir = std::env::temp_dir().join(format!("hime-voice-history-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = HistoryStore::load(
            dir.join("history.json"),
            dir.join("usage.json"),
            dir.join("recordings"),
        );

        let entry = store
            .record(
                NewHistoryEntry {
                    kind: HistoryKind::Dictation,
                    raw_text: "um hello hime".into(),
                    final_text: "Hello Hime".into(),
                    application: Some("Notes".into()),
                    mode_name: Some("全局默认".into()),
                    processing_ms: 4,
                    audio_ms: 2500,
                    inference_ms: 140,
                    total_ms: 160,
                    model: Some("Qwen3-ASR 0.6B".into()),
                    language: Some("en".into()),
                },
                HistoryRetention::Week,
                true,
                Some(&[0.1_f32; 1600]),
            )
            .expect("recorded");
        assert!(entry.recording_bytes > 44);
        assert!(store.recording_path(entry.id).is_file());
        assert_eq!(store.last_paste_text(), Some("Hello Hime"));
        assert_eq!(store.search("hime", 10).len(), 1);

        let updated = store
            .apply_retranscription(
                entry.id,
                "hello hime v2".into(),
                "Hello Hime v2".into(),
                "Whisper large-v3-turbo".into(),
                Some("en".into()),
                220,
            )
            .expect("retranscribed");
        assert_eq!(updated.final_text, "Hello Hime v2");
        assert_eq!(updated.versions.len(), 1);
        assert_eq!(updated.versions[0].final_text, "Hello Hime");

        let restored = store.restore_version(entry.id, 0).expect("restored");
        assert_eq!(restored.final_text, "Hello Hime");

        let stats = store.stats(45);
        assert_eq!(stats.total_dictations, 1);
        assert_eq!(stats.retained_entries, 1);

        assert!(store.delete(entry.id));
        assert!(!store.recording_path(entry.id).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
