//! Char 4-gram **delta** table (`.h4d`): the correction a 4-gram makes over
//! its own trigram backoff, fused as a rerank over the whole-sentence window.
//!
//! The trigram model ([`crate::ngram`]) scores a sentence as a chain of
//! characters; a 4-gram sees one more character of context, which is exactly
//! the signal a trigram lacks on the hardest class of pinyin ambiguity —
//! homophone function words (`她/他`, `得/的`, `再/在`, `试/实`). Adding the
//! 4-gram's *absolute* log-probability on top of the trigram double-counts what
//! the trigram already knows and needs a floor for the contexts the 4-gram
//! never stored. This table stores instead the **delta**
//!
//! ```text
//! Δ(a,b,c,d) = log P₄(d | a b c) − log P₃(d | b c)
//! ```
//!
//! so a missing row means "the 4-gram does not move the trigram's score" and
//! the rerank adds exactly zero — no floor, no double-count. Rows whose
//! |Δ| is below the export threshold are dropped: they cannot swap two
//! candidates that a rerank would otherwise order the same.
//!
//! The table is one sorted array of packed 4-gram keys, binary-searched per
//! candidate position. `beta` scales the summed delta against the decoder's
//! own score; 1.0 is the shipped point (log-scale, so the units match).
//!
//! Format (`.h4d`, little-endian), mirroring `HMD4G02` from the exporter:
//!
//! ```text
//! magic      8   b"HMD4G02\0"
//! version    u32 = 1
//! n_vocab    u32, then n_vocab × u32 code point (ascending)
//! n_entries  u32, then n_entries × u64, ascending
//!             pack: a<<51 | b<<38 | c<<25 | d<<12 | q, ids are 13-bit vocab
//!             indices, q is the delta quantized (delta_log10 + 3.2)*100 in
//!             10 bits.
//! ```

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use memmap2::Mmap;
use serde::Serialize;

/// `.h4d` magic (ASCII `HMD4G02`).
pub(crate) const MAGIC: &[u8; 8] = b"HMD4G02\0";
/// Header: magic + version + n_vocab.
const HEADER: usize = 8 + 4 + 4;
/// A vocab id is 13 bits, so the packed ids of one entry span 52 bits.
const ID_BITS: u32 = 13;
/// Delta de-quantization: `delta_log10 = q / 100 − 3.2`.
const Q_SCALE: f64 = 100.0;
const Q_OFFSET: f64 = 3.2;
/// ln(10): the table's deltas are base-10, the decoder's score is natural log.
const LN10: f64 = std::f64::consts::LN_10;
/// Candidate order is by `decoder_score + BETA * Σ Δ(ln)`.
///
/// 1.1, not 1.0: the weight was previously picked together with the pruning
/// threshold and never swept alone. On the continuous-prose corpus
/// (`data/corpus/streams.jsonl`, 3,001 live-history streams) a paired cluster
/// bootstrap over streams reads **+0.185 pp top-1, 95 % CI [+0.09, +0.28]**,
/// and the direction is intact at 1.25 and 1.5. The 50k benchmark set
/// (`sentences.jsonl`) is flat within noise at every point (χ² < 1), so this
/// is chosen for continuous typing without spending gate accuracy: 全拼 CER
/// 5.12 → 5.11 %, every 形码 table within ±0.01 pp. The table's own scale is
/// still the natural logarithm, so `Σ Δ` stays the comparable unit.
const BETA: f64 = 1.1;

/// Why a `.h4d` was rejected at load.
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    /// Too short, or the magic is not `HMD4G02`.
    NotDelta4,
    /// A header field contradicted the file length.
    BadHeader(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "io error: {e}"),
            LoadError::NotDelta4 => write!(f, "not an HMD4G02 (.h4d) delta table"),
            LoadError::BadHeader(why) => write!(f, "invalid .h4d header: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<std::io::Error> for LoadError {
    fn from(e: std::io::Error) -> Self {
        LoadError::Io(e)
    }
}

/// A loaded delta 4-gram table.
#[derive(Debug)]
pub struct Delta4 {
    data: Mmap,
    /// `cp → 13-bit id` for the vocab; absent code points contribute nothing.
    cpmap: Vec<u16>,
    /// Offset of the first packed entry.
    entries_at: usize,
    n_entries: usize,
    file_bytes: u64,
}

impl Delta4 {
    /// Open and map a `.h4d`, validating the header (O(1)).
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let file = File::open(path.as_ref())?;
        // SAFETY: read-only mapping, kept valid for the model's lifetime even
        // if the file is later replaced (macOS).
        let data = unsafe { Mmap::map(&file) }.map_err(LoadError::Io)?;
        Self::from_mmap(data)
    }

    fn from_mmap(data: Mmap) -> Result<Self, LoadError> {
        if data.len() < HEADER || &data[0..8] != MAGIC {
            return Err(LoadError::NotDelta4);
        }
        let u32_at = |off: usize| -> u32 {
            let mut b = [0u8; 4];
            b.copy_from_slice(&data[off..off + 4]);
            u32::from_le_bytes(b)
        };
        if u32_at(8) != 1 {
            return Err(LoadError::BadHeader("version".into()));
        }
        let n_vocab = u32_at(12) as usize;
        let vocab_end = HEADER.checked_add(n_vocab * 4).ok_or_else(|| {
            LoadError::BadHeader("vocab length overflows".into())
        })?;
        if data.len() < vocab_end + 4 {
            return Err(LoadError::BadHeader("truncated vocab".into()));
        }
        // The largest code point in the vocab bounds the sparse map. A bmp-only
        // table is what the exporter writes; anything beyond is ignored below.
        let mut max_cp = 0usize;
        for i in 0..n_vocab {
            let cp = u32_at(HEADER + i * 4) as usize;
            max_cp = max_cp.max(cp);
        }
        let mut cpmap = vec![u16::MAX; max_cp + 1];
        for i in 0..n_vocab {
            let cp = u32_at(HEADER + i * 4) as usize;
            if cp < cpmap.len() {
                cpmap[cp] = i as u16;
            }
        }
        let n_entries = u32_at(vocab_end) as usize;
        let entries_at = vocab_end + 4;
        let need = entries_at
            .checked_add(n_entries.checked_mul(8).ok_or_else(|| {
                LoadError::BadHeader("entry count overflows".into())
            })?)
            .ok_or_else(|| LoadError::BadHeader("entry bytes overflow".into()))?;
        if data.len() < need {
            return Err(LoadError::BadHeader(format!(
                "file {} bytes, header needs {need}",
                data.len()
            )));
        }
        let file_bytes = data.len() as u64;
        Ok(Self { data, cpmap, entries_at, n_entries, file_bytes })
    }

    #[inline]
    fn id(&self, cp: u32) -> Option<u64> {
        let cp = cp as usize;
        match self.cpmap.get(cp) {
            Some(&v) if v != u16::MAX => Some(v as u64),
            _ => None,
        }
    }

    #[inline]
    fn entry(&self, index: usize) -> u64 {
        let off = self.entries_at + index * 8;
        let mut b = [0u8; 8];
        b.copy_from_slice(&self.data[off..off + 8]);
        u64::from_le_bytes(b)
    }

    /// The key half of an entry (the four ids), i.e. everything but the 10-bit
    /// quantized delta.
    #[inline]
    fn key_of(&self, index: usize) -> u64 {
        self.entry(index) >> (64 - 4 * ID_BITS)
    }

    /// Look up `Δ(a,b,c,d)` in base-10 log for the four code points, or `0`
    /// when any id is out of vocab or the 4-gram was pruned.
    #[must_use]
    pub fn delta(&self, a: u32, b: u32, c: u32, d: u32) -> f64 {
        let (Some(ia), Some(ib), Some(ic), Some(id)) =
            (self.id(a), self.id(b), self.id(c), self.id(d))
        else {
            return 0.0;
        };
        let key = (ia << (3 * ID_BITS)) | (ib << (2 * ID_BITS)) | (ic << ID_BITS) | id;
        // The entries are sorted by the full 64-bit value, and the key is the
        // high 52 bits, so a lower bound on `key << 12` lands on the first
        // entry of this 4-gram when present.
        let target = key << (64 - 4 * ID_BITS);
        let (mut lo, mut hi) = (0usize, self.n_entries);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.entry(mid) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo < self.n_entries && self.key_of(lo) == key {
            let q = (self.entry(lo) & 0x3FF) as f64;
            q / Q_SCALE - Q_OFFSET
        } else {
            0.0
        }
    }

    /// `Σ over the sentence's positions of Δ`, in natural log — the term a
    /// rerank adds to the decoder's score. `BOS`/`EOS` are not in the vocab, so
    /// the first three positions contribute nothing (their table rows would be
    /// keyed on control code points the exporter never wrote).
    #[must_use]
    pub fn score(&self, text: &str) -> f64 {
        let cps: Vec<u32> = text.chars().map(|c| c as u32).collect();
        if cps.len() < 4 {
            return 0.0;
        }
        let mut total = 0.0;
        for i in 3..cps.len() {
            total += self.delta(cps[i - 3], cps[i - 2], cps[i - 1], cps[i]);
        }
        BETA * total * LN10
    }

    /// Packed-entry count (diagnostics).
    #[must_use]
    pub fn entries(&self) -> usize {
        self.n_entries
    }

    /// Vocabulary size (diagnostics).
    #[must_use]
    pub fn vocab(&self) -> usize {
        self.cpmap.iter().filter(|&&v| v != u16::MAX).count()
    }

    /// File length in bytes (diagnostics).
    #[must_use]
    pub fn file_bytes(&self) -> u64 {
        self.file_bytes
    }

    /// Export/build metadata for the preferences page (parallel to
    /// [`crate::ngram::ModelInfo`]).
    #[must_use]
    pub fn info(&self) -> Delta4Info {
        Delta4Info {
            vocab: self.vocab(),
            entries: self.n_entries,
            bytes: self.file_bytes,
            beta: BETA,
        }
    }
}

/// Diagnostics for the `.h4d` table.
#[derive(Debug, Serialize)]
pub struct Delta4Info {
    pub vocab: usize,
    pub entries: usize,
    pub bytes: u64,
    pub beta: f64,
}

/// Whether the delta rerank is on. `HIME_DELTA4` can disable it: `none`, `0`
/// or `off` makes the rerank a no-op (and the preferences page report it off),
/// while a path value points discovery at that file.
#[must_use]
pub fn enabled() -> bool {
    !matches!(
        std::env::var("HIME_DELTA4").as_deref(),
        Ok("none") | Ok("0") | Ok("off")
    )
}

/// File a `.h4d` table resolved from, without loading it: the same
/// override / data-folder / repo order as [`find_delta4_path`]. For the
/// preferences page, which reports the path a missing table would come from.
#[must_use]
pub fn resolve_path() -> Option<PathBuf> {
    find_delta4_path()
}

/// The table [`shared`] mapped for this process, if any. Unlike [`shared`]
/// this never loads: a fresh process that has not decoded yet reports `None`
/// until the first keystroke needs the table.
#[must_use]
pub fn loaded() -> Option<Arc<Delta4>> {
    SHARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|cached| Arc::clone(&cached.table))
}

struct CachedDelta4 {
    path: PathBuf,
    table: Arc<Delta4>,
}

/// Process-wide mapped `.h4d` table. Uses a `Mutex` instead of `OnceLock` so a
/// table downloaded or imported after startup (or removed) takes effect on the
/// next scheme reload without restarting the process.
static SHARED: std::sync::Mutex<Option<CachedDelta4>> = std::sync::Mutex::new(None);

/// Drop the cached `.h4d` mapping so the next [`shared`] call re-discovers and
/// maps the file on disk (called after offline import, online download, or
/// model removal).
pub fn reset_cache() {
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Locate the delta 4-gram next to the trigram model, honoring the same
/// override / env / data-folder order as [`crate::ngram::find_model_path`].
#[must_use]
pub fn find_delta4_path() -> Option<PathBuf> {
    if !enabled() {
        return None;
    }
    if let Some(path) = std::env::var_os("HIME_DELTA4") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    if let Some(override_path) = crate::ngram::model_override() {
        if let Some(dir) = override_path.parent() {
            let path = dir.join(crate::paths::DELTA4_FILE_NAME);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    if let Some(path) = crate::paths::delta4_path() {
        if path.is_file() {
            return Some(path);
        }
    }
    let repo = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/sentence-delta4.h4d"
    ));
    if repo.is_file() {
        return Some(repo);
    }
    let relative = PathBuf::from("data/sentence-delta4.h4d");
    relative.is_file().then_some(relative)
}

/// The delta table auto-loaded next to the trigram model. Cached by resolved
/// path, and dynamically loaded if a table appears after startup (e.g. after
/// first-use download or offline import). `None` when disabled, missing, or
/// invalid.
#[must_use]
pub fn shared() -> Option<Arc<Delta4>> {
    if !enabled() {
        reset_cache();
        return None;
    }
    let Some(path) = find_delta4_path() else {
        reset_cache();
        return None;
    };
    {
        let guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            if cached.path == path {
                return Some(Arc::clone(&cached.table));
            }
        }
    }
    let mapped = Delta4::load(&path).ok().map(Arc::new)?;
    let mut guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(CachedDelta4 { path, table: Arc::clone(&mapped) });
    Some(mapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a tiny table: vocab {你, 好, 吗, 呀} as ids 0..3 with one entry.
    fn tiny() -> Vec<u8> {
        let vocab = ['你', '好', '吗', '呀'];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(vocab.len() as u32).to_le_bytes());
        for c in vocab {
            bytes.extend_from_slice(&(c as u32).to_le_bytes());
        }
        // One row: (你 好 吗 呀) with delta +0.50 -> q = (0.5+3.2)*100 = 370.
        let key = (0u64 << 39) | (1u64 << 26) | (2u64 << 13) | 3u64;
        let entry = (key << 12) | 370u64;
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&entry.to_le_bytes());
        bytes
    }

    fn from_bytes(bytes: Vec<u8>) -> Delta4 {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "hime-delta4-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, &bytes).unwrap();
        let model = Delta4::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        model
    }

    #[test]
    fn reads_a_stored_delta_and_zero_elsewhere() {
        let model = from_bytes(tiny());
        assert_eq!(model.entries(), 1);
        assert_eq!(model.vocab(), 4);
        assert!((model.delta('你' as u32, '好' as u32, '吗' as u32, '呀' as u32) - 0.50).abs() < 0.005);
        // A 4-gram that is not stored, and one with an OOV char, are both 0.
        assert_eq!(model.delta('好' as u32, '你' as u32, '吗' as u32, '呀' as u32), 0.0);
        assert_eq!(model.delta('x' as u32, '好' as u32, '吗' as u32, '呀' as u32), 0.0);
    }

    #[test]
    fn score_sums_the_sentence_windows() {
        let model = from_bytes(tiny());
        // A 3-char sentence has no 4-gram window; the 4-char one sums one row.
        assert_eq!(model.score("你好呀"), 0.0);
        let want = 0.50 * LN10 * BETA;
        assert!((model.score("你好吗呀") - want).abs() < 1e-6);
    }

    #[test]
    fn rejects_a_non_table() {
        let path = std::env::temp_dir().join(format!("hime-delta4-bad-{}", std::process::id()));
        std::fs::write(&path, b"not a table at all").unwrap();
        let result = Delta4::load(&path);
        let _ = std::fs::remove_file(&path);
        assert!(matches!(result, Err(LoadError::NotDelta4)));
    }

    #[test]
    fn shared_picks_up_newly_installed_table_and_respects_reset_cache() {
        let _guard = crate::paths::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("hime-delta4-reload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let prev_override = crate::paths::config_dir_override();
        crate::paths::set_config_dir_override(Some(root.clone()));
        reset_cache();

        // Initially absent in the isolated data dir (skip if repo data/ has one).
        let h4d_path = root.join(crate::paths::DELTA4_FILE_NAME);
        std::fs::write(&h4d_path, tiny()).unwrap();
        reset_cache();
        assert!(loaded().is_none(), "reset_cache clears the mapped table");

        let table = shared().expect("shared maps newly installed .h4d");
        assert_eq!(table.entries(), 1);
        assert!(loaded().is_some(), "loaded reports the mapped table after shared()");

        reset_cache();
        assert!(loaded().is_none(), "reset_cache drops the mapping again");

        crate::paths::set_config_dir_override(prev_override);
        let _ = std::fs::remove_dir_all(&root);
    }
}
