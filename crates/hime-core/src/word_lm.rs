//! HFNGMF v2 word-level n-gram model (`.hwng`) reader, zero-dictionary Viterbi
//! DAG word segmenter, and process-wide loader cache.
//!
//! A character trigram ([`crate::ngram`]) sees two characters of history and a
//! char 4-gram delta ([`crate::delta4`]) sees three. A word-level 2-gram or
//! 3-gram sees one to two full *words* (4–8+ characters) of lexical context,
//! capturing cross-word collocations and multi-character phrase boundaries that
//! character models miss.
//!
//! Format: HFNGMF v2 (`HFNGMF02`, `unit_kind = 1`, `id_width = 4`,
//! `order = 2 | 3`) with:
//! - O(1) zero-copy mmap UTF-8 word → `u32` ID open-addressing hash table
//!   (FNV-1a + Murmur3 finalizer);
//! - pre-interpolated log-space backoff (`tri_hit ? lp3 : bow3 + (bi_hit ? lp2 : bow2 + uni_lp)`)
//!   with 4 KB per-order `f32[256]` LUTs and zero `f64::ln()` in the hot loop;
//! - built-in zero-external-dictionary Viterbi unigram-DAG segmenter over the
//!   model's own vocabulary and `uni_logp` table, so any candidate string (from
//!   全拼, 双拼, or 形码整句) can be segmented and scored identically to how
//!   the model was trained, without loading any extra dictionary file.
//!
//! `Mmap` is `Send + Sync`, so a [`WordNgramModel`] behind an `Arc` serves
//! every session thread safely (AGENTS.md §1).

use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use memmap2::Mmap;
use serde::Serialize;

use crate::ngram::{
    bf16_to_f64, ALIGN, HEADER_SIZE, MAGIC_V2, V2_SECT_COUNT, V2_S_BI_INDEX, V2_S_BI_ROWS_COLD,
    V2_S_BI_ROWS_HOT, V2_S_HOT_TRI, V2_S_META, V2_S_QUANT_LUTS, V2_S_TRI_DIR, V2_S_TRI_KEYS,
    V2_S_TRI_RECS, V2_S_TRI_ROWS_COLD, V2_S_TRI_ROWS_HOT, V2_S_UNI_LOGP, V2_S_VOCAB_DATA,
    V2_S_VOCAB_LOOKUP, V2_UNIT_CHAR, V2_UNIT_WORD,
};

/// Reserved word-model vocabulary IDs.
pub const ID_UNK: u32 = 0;
pub const ID_BOS: u32 = 1;
pub const ID_EOS: u32 = 2;

/// Maximum word length (in Unicode scalar values) considered by the built-in
/// Viterbi DAG segmenter. Covers standard Chinese words, 4-char idioms, and
/// long compound phrases while keeping segmentation strictly O(L).
const MAX_SEG_WORD_CHARS: usize = 8;

/// Default fusion weights calibrated empirically on Hime's 50k sentence & stream
/// dev/test benchmarks (`order == 3` word trigram vs `order == 2` word bigram).
///
/// - For 3-gram `.hwng` in 全拼/双拼: hybrid in-beam `(0.45, +1.2)` + finalist
///   Viterbi rerank `(0.30, +0.5)` lifts unseen top-1 by +1.42 pp, top-5 by
///   +0.86 pp, and cuts CER by 0.22 pp.
/// - For standalone finalist rerank (形码整句 / Moran Hybrid): `(0.50, +0.5)`
///   for 3-gram, `(0.25, +0.8)` for 2-gram.
/// - For 2-gram `.hwng`: skips in-beam (`0.0, 0.0`) and applies lightweight
///   finalist rerank `(0.25, +0.8)` at virtually zero latency cost.
pub const TRI_BEAM_BETA: f64 = 0.45;
pub const TRI_BEAM_WORD_PENALTY: f64 = 1.2;
pub const TRI_HYBRID_RERANK_BETA: f64 = 0.30;
pub const TRI_HYBRID_RERANK_WORD_PENALTY: f64 = 0.5;
pub const TRI_STANDALONE_BETA: f64 = 0.50;
pub const TRI_STANDALONE_WORD_PENALTY: f64 = 0.5;
pub const BI_RERANK_BETA: f64 = 0.25;
pub const BI_RERANK_WORD_PENALTY: f64 = 0.8;

/// Why a `.hwng` word model was rejected at load time.
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    /// Too short or magic is not `HFNGMF02`.
    NotHwng,
    /// A header field contradicted the HFNGMF v2 word spec or file length.
    BadHeader(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "io error: {e}"),
            LoadError::NotHwng => write!(f, "not an HFNGMF v2 word (.hwng) model"),
            LoadError::BadHeader(why) => write!(f, "invalid .hwng header: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<std::io::Error> for LoadError {
    fn from(e: std::io::Error) -> Self {
        LoadError::Io(e)
    }
}

/// Exact 64-bit hash (FNV-1a + Murmur3 finalizer) matching `hng-forge`'s word
/// lookup table builder.
#[inline]
pub(crate) fn fast_hash64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    h
}

/// A loaded zero-copy HFNGMF v2 word-level n-gram model (`.hwng`).
#[derive(Debug)]
pub struct WordNgramModel {
    data: Mmap,
    order: u8,
    quant_bits: u8,
    vocab: usize,
    hot: usize,
    bi_ctx: usize,
    tri_ctx_cold: usize,
    tri_ctx_hot: usize,
    word_hash_slots: usize,
    sect: [usize; V2_SECT_COUNT],
    arena_base: usize,
    arena_len: usize,
    file_bytes: u64,
    meta: String,
    build_id: String,
    bi_lp_lut: [f32; 256],
    bi_bow_lut: [f32; 256],
    tri_lp_lut: [f32; 256],
    tri_bow_lut: [f32; 256],
}

impl WordNgramModel {
    /// Open and map a `.hwng` file, validating its HFNGMF v2 word header (O(1)).
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let file = File::open(path.as_ref())?;
        // SAFETY: read-only mapping kept alive for the model's lifetime.
        let data = unsafe { Mmap::map(&file) }.map_err(LoadError::Io)?;
        Self::from_mmap(data)
    }

    fn from_mmap(data: Mmap) -> Result<Self, LoadError> {
        let file_size = data.len();
        if file_size < HEADER_SIZE || &data[0..8] != MAGIC_V2 {
            return Err(LoadError::NotHwng);
        }
        let u32_at = |off: usize| -> u32 { u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        let u64_at = |off: usize| -> u64 { u64::from_le_bytes(data[off..off + 8].try_into().unwrap()) };
        let f32_at = |off: usize| -> f32 { f32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        let bad = |why: String| Err(LoadError::BadHeader(why));

        if u32_at(8) != 2 {
            return bad(format!("version {}", u32_at(8)));
        }
        if u32_at(12) as usize != HEADER_SIZE {
            return bad("header_size".into());
        }
        let declared_size = u64_at(16);
        if declared_size as usize != file_size {
            return bad(format!("file_size declared {declared_size} != actual {file_size}"));
        }
        if u32_at(24) != ALIGN as u32 {
            return bad("align".into());
        }
        let unit_kind = data[28];
        if unit_kind == V2_UNIT_CHAR {
            return bad("this is a character-level HFNGMF v2 (.hng2) model, not a word model".into());
        }
        if unit_kind != V2_UNIT_WORD {
            return bad(format!("unit_kind {unit_kind}"));
        }
        let order = data[29];
        if order != 2 && order != 3 {
            return bad(format!("order {order}"));
        }
        let id_width = data[30];
        if id_width != 4 {
            return bad(format!("word model id_width {id_width} (expected 4)"));
        }
        let quant_bits = data[31];
        if quant_bits != 8 && quant_bits != 16 {
            return bad(format!("quant_bits {quant_bits}"));
        }
        let vocab = u32_at(36) as usize;
        let hot = u32_at(40) as usize;
        let bi_ctx = u32_at(44) as usize;
        let tri_ctx_cold = u32_at(48) as usize;
        let tri_ctx_hot = u32_at(52) as usize;
        let word_hash_slots = u32_at(56) as usize;

        if vocab < 3 {
            return bad(format!("vocab {vocab}"));
        }
        if hot > vocab.min(4096) {
            return bad(format!("hot_limit {hot}"));
        }
        if word_hash_slots == 0 || !word_hash_slots.is_power_of_two() || word_hash_slots < vocab {
            return bad(format!("word_hash_slots {word_hash_slots} invalid for vocab {vocab}"));
        }

        let mut sect = [0usize; V2_SECT_COUNT];
        for (i, slot) in sect.iter_mut().enumerate() {
            *slot = u64_at(64 + 8 * i) as usize;
        }
        let mut end = [0usize; V2_SECT_COUNT];
        for i in 0..V2_SECT_COUNT {
            end[i] = if i + 1 < V2_SECT_COUNT { sect[i + 1] } else { file_size };
            if sect[i] < HEADER_SIZE || sect[i] % ALIGN != 0 || sect[i] > end[i] || end[i] > file_size {
                return bad(format!("section {i} start {} end {}", sect[i], end[i]));
            }
        }

        let check_len = |s: usize, want: usize| -> Result<(), LoadError> {
            let got = end[s] - sect[s];
            if !(want..want + ALIGN).contains(&got) {
                return Err(LoadError::BadHeader(format!(
                    "section {s} length {got} inconsistent (need {want})"
                )));
            }
            Ok(())
        };

        check_len(
            V2_S_VOCAB_LOOKUP,
            word_hash_slots.checked_mul(8).ok_or_else(|| LoadError::BadHeader("hash slots overflow".into()))?,
        )?;
        let offsets_bytes = (vocab + 1) * 4;
        let vocab_data_len = end[V2_S_VOCAB_DATA] - sect[V2_S_VOCAB_DATA];
        if vocab_data_len < offsets_bytes {
            return bad(format!("vocab_data too short ({vocab_data_len} < {offsets_bytes})"));
        }
        let arena_base = sect[V2_S_VOCAB_DATA] + offsets_bytes;
        let arena_len = vocab_data_len - offsets_bytes;
        let declared_arena_end = u32_at(sect[V2_S_VOCAB_DATA] + vocab * 4) as usize;
        if declared_arena_end > arena_len {
            return bad(format!("vocab arena end {declared_arena_end} exceeds section ({arena_len})"));
        }

        check_len(V2_S_QUANT_LUTS, 4 * 256 * 4)?;
        check_len(V2_S_UNI_LOGP, vocab * 4)?;
        check_len(V2_S_BI_INDEX, vocab * 4)?;
        if order >= 3 {
            check_len(V2_S_TRI_DIR, (vocab + 1) * 4)?;
            check_len(V2_S_HOT_TRI, hot * hot * 4)?;
            check_len(V2_S_TRI_KEYS, tri_ctx_cold * 4)?;
            check_len(V2_S_TRI_RECS, tri_ctx_cold * 4)?;
            let dir_end = u32_at(sect[V2_S_TRI_DIR] + vocab * 4) as usize;
            if dir_end != tri_ctx_cold {
                return bad(format!("tri_dir[vocab] {dir_end} != tri_ctx_cold {tri_ctx_cold}"));
            }
        }
        let meta_len = u64_at(176) as usize;
        check_len(V2_S_META, meta_len)?;

        let meta = if meta_len > 0 {
            String::from_utf8_lossy(&data[sect[V2_S_META]..sect[V2_S_META] + meta_len])
                .trim_end()
                .to_string()
        } else {
            String::new()
        };
        let bid_end = data[224..240].iter().position(|&b| b == 0).unwrap_or(16);
        let build_id = String::from_utf8_lossy(&data[224..224 + bid_end]).to_string();

        let mut bi_lp_lut = [0.0f32; 256];
        let mut bi_bow_lut = [0.0f32; 256];
        let mut tri_lp_lut = [0.0f32; 256];
        let mut tri_bow_lut = [0.0f32; 256];
        let lb = sect[V2_S_QUANT_LUTS];
        for i in 0..256 {
            bi_lp_lut[i] = f32_at(lb + i * 4);
            bi_bow_lut[i] = f32_at(lb + (256 + i) * 4);
            tri_lp_lut[i] = f32_at(lb + (512 + i) * 4);
            tri_bow_lut[i] = f32_at(lb + (768 + i) * 4);
        }

        Ok(Self {
            data,
            order,
            quant_bits,
            vocab,
            hot,
            bi_ctx,
            tri_ctx_cold,
            tri_ctx_hot,
            word_hash_slots,
            sect,
            arena_base,
            arena_len,
            file_bytes: declared_size,
            meta,
            build_id,
            bi_lp_lut,
            bi_bow_lut,
            tri_lp_lut,
            tri_bow_lut,
        })
    }

    #[inline]
    fn u16(&self, off: usize) -> u16 {
        u16::from_le_bytes(self.data[off..off + 2].try_into().unwrap())
    }
    #[inline]
    fn u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.data[off..off + 4].try_into().unwrap())
    }
    #[inline]
    fn f32(&self, off: usize) -> f32 {
        f32::from_le_bytes(self.data[off..off + 4].try_into().unwrap())
    }

    /// Borrow the UTF-8 string of vocabulary ID `id` directly from mmap (zero allocation).
    #[inline]
    #[must_use]
    pub fn word_str(&self, id: u32) -> Option<&str> {
        if (id as usize) >= self.vocab {
            return None;
        }
        let base = self.sect[V2_S_VOCAB_DATA];
        let s = self.u32(base + (id as usize) * 4) as usize;
        let e = self.u32(base + (id as usize + 1) * 4) as usize;
        if s <= e && e <= self.arena_len {
            std::str::from_utf8(&self.data[self.arena_base + s..self.arena_base + e]).ok()
        } else {
            None
        }
    }

    /// O(1) zero-allocation hash lookup of `word` → vocabulary ID.
    #[inline]
    #[must_use]
    pub fn word_id(&self, word: &str) -> Option<u32> {
        let h = fast_hash64(word.as_bytes());
        let tag = (h >> 32) as u32;
        let mask = self.word_hash_slots - 1;
        let table = self.sect[V2_S_VOCAB_LOOKUP];
        let mut pos = (h as usize) & mask;
        loop {
            let off = table + pos * 8;
            let id_p1 = self.u32(off + 4);
            if id_p1 == 0 {
                return None;
            }
            if self.u32(off) == tag {
                let id = id_p1 - 1;
                if self.word_str(id) == Some(word) {
                    return Some(id);
                }
            }
            pos = (pos + 1) & mask;
        }
    }

    /// Natural-log unigram probability `ln P1(id)`.
    #[inline]
    #[must_use]
    pub fn uni_logp_id(&self, id: u32) -> f64 {
        let idx = if (id as usize) < self.vocab { id as usize } else { 0 };
        self.f32(self.sect[V2_S_UNI_LOGP] + idx * 4) as f64
    }

    #[inline]
    fn decode_row_header(&self, base: usize, bow_lut: &[f32; 256]) -> (usize, f64, usize) {
        let b0 = self.data[base];
        let (n, bow_at) = if (b0 & 0x80) == 0 {
            (b0 as usize, base + 1)
        } else if (b0 & 0xC0) == 0x80 {
            let n = (((b0 & 0x3F) as usize) << 8) | (self.data[base + 1] as usize);
            (n, base + 2)
        } else {
            let n = self.u32(base + 1) as usize;
            (n, base + 5)
        };
        if self.quant_bits == 8 {
            let bow = bow_lut[self.data[bow_at] as usize] as f64;
            (n, bow, bow_at + 1)
        } else {
            let bow = bf16_to_f64(self.u16(bow_at));
            (n, bow, bow_at + 2)
        }
    }

    #[inline]
    fn find_succ(&self, ids_base: usize, n: usize, target: u32) -> Option<usize> {
        if n <= 16 {
            for i in 0..n {
                let v = self.u32(ids_base + i * 4);
                if v == target {
                    return Some(i);
                }
                if v > target {
                    return None;
                }
            }
            None
        } else {
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) >> 1;
                if self.u32(ids_base + mid * 4) < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            (lo < n && self.u32(ids_base + lo * 4) == target).then_some(lo)
        }
    }

    #[inline]
    fn query_row(
        &self,
        refs: u32,
        hot_base: usize,
        cold_base: usize,
        target: u32,
        lp_lut: &[f32; 256],
        bow_lut: &[f32; 256],
    ) -> Result<f64, f64> {
        if refs == 0 {
            return Err(0.0);
        }
        let is_hot = (refs & 0x8000_0000) != 0;
        let off = ((refs & 0x7FFF_FFFF) - 1) as usize;
        let base = (if is_hot { hot_base } else { cold_base }) + off;
        let (n, bow, ids_base) = self.decode_row_header(base, bow_lut);
        let Some(idx) = self.find_succ(ids_base, n, target) else {
            return Err(bow);
        };
        let codes_base = ids_base + n * 4;
        let lp = if self.quant_bits == 8 {
            lp_lut[self.data[codes_base + idx] as usize] as f64
        } else {
            bf16_to_f64(self.u16(codes_base + idx * 2))
        };
        Ok(lp)
    }

    #[inline]
    fn trigram_refs(&self, a: u32, b: u32) -> u32 {
        if self.order < 3 {
            return 0;
        }
        let (ai, bi) = (a as usize, b as usize);
        if ai < self.hot && bi < self.hot {
            return self.u32(self.sect[V2_S_HOT_TRI] + (bi * self.hot + ai) * 4);
        }
        let lo = self.u32(self.sect[V2_S_TRI_DIR] + bi * 4) as usize;
        let hi = self.u32(self.sect[V2_S_TRI_DIR] + (bi + 1) * 4) as usize;
        if lo == hi {
            return 0;
        }
        let keys = self.sect[V2_S_TRI_KEYS];
        let klow = self.u32(keys + lo * 4);
        let khigh = self.u32(keys + (hi - 1) * 4);
        if a < klow || a > khigh {
            return 0;
        }
        if a == klow {
            return self.u32(self.sect[V2_S_TRI_RECS] + lo * 4);
        }
        if a == khigh {
            return self.u32(self.sect[V2_S_TRI_RECS] + (hi - 1) * 4);
        }
        let (mut l, mut r) = (lo + 1, hi - 1);
        while l < r {
            let m = l + ((r - l) >> 1);
            if self.u32(keys + m * 4) < a {
                l = m + 1;
            } else {
                r = m;
            }
        }
        if l < hi && self.u32(keys + l * 4) == a {
            self.u32(self.sect[V2_S_TRI_RECS] + l * 4)
        } else {
            0
        }
    }

    /// Log-space backoff lookup `ln P(target | prev2, prev1)` by vocabulary IDs.
    #[inline]
    #[must_use]
    pub fn logp_ids(&self, prev2: Option<u32>, prev1: Option<u32>, target: u32) -> f64 {
        let mut bow3 = 0.0f64;
        if self.order >= 3 {
            if let (Some(a), Some(b)) = (prev2, prev1) {
                let refs = self.trigram_refs(a, b);
                match self.query_row(
                    refs,
                    self.sect[V2_S_TRI_ROWS_HOT],
                    self.sect[V2_S_TRI_ROWS_COLD],
                    target,
                    &self.tri_lp_lut,
                    &self.tri_bow_lut,
                ) {
                    Ok(lp3) => return lp3,
                    Err(bow) => bow3 = bow,
                }
            }
        }

        let mut bow2 = 0.0f64;
        if let Some(b) = prev1 {
            if (b as usize) < self.vocab {
                let refs = self.u32(self.sect[V2_S_BI_INDEX] + (b as usize) * 4);
                match self.query_row(
                    refs,
                    self.sect[V2_S_BI_ROWS_HOT],
                    self.sect[V2_S_BI_ROWS_COLD],
                    target,
                    &self.bi_lp_lut,
                    &self.bi_bow_lut,
                ) {
                    Ok(lp2) => return bow3 + lp2,
                    Err(bow) => bow2 = bow,
                }
            }
        }

        bow3 + bow2 + self.uni_logp_id(target)
    }

    /// Log-space backoff lookup by UTF-8 word strings.
    #[inline]
    #[must_use]
    pub fn logp_words(&self, prev2: Option<&str>, prev1: Option<&str>, target: &str) -> f64 {
        let p2 = prev2.and_then(|w| self.word_id(w));
        let p1 = prev1.and_then(|w| self.word_id(w));
        let t = self.word_id(target).unwrap_or(ID_UNK);
        self.logp_ids(p2, p1, t)
    }

    /// Segment `text` into vocabulary IDs using exact Viterbi unigram-DAG DP
    /// over this model's own vocabulary and `uni_logp` table (zero external
    /// dictionary required).
    #[must_use]
    pub fn segment_ids(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        self.segment_ids_into(text, &mut out);
        out
    }

    /// Segment `text` into vocabulary IDs, appending into `out` (reusable buffer).
    pub fn segment_ids_into(&self, text: &str, out: &mut Vec<u32>) {
        out.clear();
        if text.is_empty() {
            return;
        }
        // Collect UTF-8 byte offsets of each character boundary.
        let mut bounds_stack = [0usize; 129];
        let mut bounds_heap: Vec<usize> = Vec::new();
        let n_chars;
        let bounds: &[usize] = {
            let mut k = 0usize;
            let mut spilled = false;
            for (b, _) in text.char_indices() {
                if !spilled {
                    if k < 128 {
                        bounds_stack[k] = b;
                    } else {
                        bounds_heap.reserve(text.len());
                        bounds_heap.extend_from_slice(&bounds_stack[..k]);
                        bounds_heap.push(b);
                        spilled = true;
                    }
                } else {
                    bounds_heap.push(b);
                }
                k += 1;
            }
            n_chars = k;
            if !spilled {
                bounds_stack[k] = text.len();
                &bounds_stack[..=k]
            } else {
                bounds_heap.push(text.len());
                &bounds_heap[..]
            }
        };

        if n_chars == 0 {
            return;
        }
        if n_chars == 1 {
            out.push(self.word_id(text).unwrap_or(ID_UNK));
            return;
        }

        let mut dp = vec![f64::NEG_INFINITY; n_chars + 1];
        let mut prev_pos = vec![0usize; n_chars + 1];
        let mut chosen_id = vec![ID_UNK; n_chars + 1];
        dp[0] = 0.0;

        for i in 0..n_chars {
            let base_score = dp[i];
            if !base_score.is_finite() {
                continue;
            }
            // Length 1 (always available, falling back to ID_UNK).
            let s1 = &text[bounds[i]..bounds[i + 1]];
            let id1 = self.word_id(s1).unwrap_or(ID_UNK);
            let sc1 = base_score + self.uni_logp_id(id1);
            if sc1 > dp[i + 1] {
                dp[i + 1] = sc1;
                prev_pos[i + 1] = i;
                chosen_id[i + 1] = id1;
            }

            // Multi-character words up to MAX_SEG_WORD_CHARS.
            let max_len = MAX_SEG_WORD_CHARS.min(n_chars - i);
            for len in 2..=max_len {
                let sub = &text[bounds[i]..bounds[i + len]];
                if let Some(id) = self.word_id(sub) {
                    let sc = base_score + self.uni_logp_id(id);
                    if sc > dp[i + len] {
                        dp[i + len] = sc;
                        prev_pos[i + len] = i;
                        chosen_id[i + len] = id;
                    }
                }
            }
        }

        let mut cur = n_chars;
        while cur > 0 {
            out.push(chosen_id[cur]);
            cur = prev_pos[cur];
        }
        out.reverse();
    }

    /// Score a pre-segmented sequence of word IDs under the word n-gram model,
    /// including the EOS transition. Returns `(seq_logp_nat, word_count)`.
    #[inline]
    #[must_use]
    pub fn score_ids_raw(
        &self,
        ids: &[u32],
        ctx_w2: Option<u32>,
        ctx_w1: Option<u32>,
    ) -> (f64, usize) {
        if ids.is_empty() {
            return (0.0, 0);
        }
        let mut p2 = ctx_w2.or(Some(ID_BOS));
        let mut p1 = ctx_w1.or(Some(ID_BOS));
        let mut total = 0.0f64;
        for &wid in ids {
            total += self.logp_ids(p2, p1, wid);
            p2 = p1;
            p1 = Some(wid);
        }
        total += self.logp_ids(p2, p1, ID_EOS);
        (total, ids.len())
    }

    /// Segment `text` with this model's built-in Viterbi DAG segmenter and
    /// compute `(seq_logp_nat_with_eos, word_count)`.
    #[must_use]
    pub fn score_text_raw(&self, text: &str, context: &str) -> (f64, usize) {
        if text.is_empty() {
            return (0.0, 0);
        }
        let (ctx_w2, ctx_w1) = self.context_word_tail(context);
        let ids = self.segment_ids(text);
        self.score_ids_raw(&ids, ctx_w2, ctx_w1)
    }

    /// Extract the trailing 1–2 word IDs from committed left context `context`.
    #[inline]
    pub fn context_word_tail(&self, context: &str) -> (Option<u32>, Option<u32>) {
        if context.is_empty() {
            return (Some(ID_BOS), Some(ID_BOS));
        }
        let ids = self.segment_ids(context);
        match ids.as_slice() {
            [] => (Some(ID_BOS), Some(ID_BOS)),
            [w1] => (Some(ID_BOS), Some(*w1)),
            [.., w2, w1] => (Some(*w2), Some(*w1)),
        }
    }

    /// Calibrated `(beta, word_penalty)` for in-beam transitions in 全拼/双拼.
    /// Returns `(0.0, 0.0)` for 2-gram models so they use fast rerank-only.
    #[inline]
    #[must_use]
    pub fn pinyin_beam_weights(&self) -> (f64, f64) {
        if self.order >= 3 {
            (TRI_BEAM_BETA, TRI_BEAM_WORD_PENALTY)
        } else {
            (0.0, 0.0)
        }
    }

    /// Calibrated `(beta, word_penalty)` for post-beam finalist Viterbi rerank
    /// in 全拼/双拼 (paired with [`Self::pinyin_beam_weights`]).
    #[inline]
    #[must_use]
    pub fn pinyin_rerank_weights(&self) -> (f64, f64) {
        if self.order >= 3 {
            (TRI_HYBRID_RERANK_BETA, TRI_HYBRID_RERANK_WORD_PENALTY)
        } else {
            (BI_RERANK_BETA, BI_RERANK_WORD_PENALTY)
        }
    }

    /// Calibrated `(beta, word_penalty)` for standalone finalist rerank
    /// (形码整句 [`crate::sentence::SentenceDecoder`] and Moran
    /// [`crate::shuangpin::HybridEngine`]).
    #[inline]
    #[must_use]
    pub fn standalone_rerank_weights(&self) -> (f64, f64) {
        if self.order >= 3 {
            (TRI_STANDALONE_BETA, TRI_STANDALONE_WORD_PENALTY)
        } else {
            (BI_RERANK_BETA, BI_RERANK_WORD_PENALTY)
        }
    }

    /// Calibrated additive rerank score for `text` (at sentence start) in
    /// natural-log units compatible with Hime's decoders.
    #[inline]
    #[must_use]
    pub fn score(&self, text: &str) -> f64 {
        let (beta, pen) = self.standalone_rerank_weights();
        self.score_with_weights(text, "", beta, pen)
    }

    /// Calibrated additive rerank score for `text` after left `context`.
    #[inline]
    #[must_use]
    pub fn score_with_context(&self, text: &str, context: &str) -> f64 {
        let (beta, pen) = self.standalone_rerank_weights();
        self.score_with_weights(text, context, beta, pen)
    }

    /// Parameterized rerank score: `beta * seq_logp + word_penalty * n_words`.
    #[inline]
    #[must_use]
    pub fn score_with_weights(
        &self,
        text: &str,
        context: &str,
        beta: f64,
        word_penalty: f64,
    ) -> f64 {
        if beta == 0.0 && word_penalty == 0.0 {
            return 0.0;
        }
        let (seq_lp, n_words) = self.score_text_raw(text, context);
        beta * seq_lp + word_penalty * (n_words as f64)
    }

    /// Calibrated additive rerank score over a caller-supplied word slice
    /// (e.g. a pinyin lattice path's own word edges), falling back to built-in
    /// sub-segmentation for any multi-char edge not directly in the word vocab.
    #[must_use]
    pub fn score_words_with_weights(
        &self,
        words: &[&str],
        context: &str,
        beta: f64,
        word_penalty: f64,
    ) -> f64 {
        if (beta == 0.0 && word_penalty == 0.0) || words.is_empty() {
            return 0.0;
        }
        let (ctx_w2, ctx_w1) = self.context_word_tail(context);
        let mut ids = Vec::with_capacity(words.len() + 2);
        let mut scratch = Vec::new();
        for &w in words {
            if let Some(id) = self.word_id(w) {
                ids.push(id);
            } else if w.chars().count() > 1 {
                self.segment_ids_into(w, &mut scratch);
                ids.extend_from_slice(&scratch);
            } else {
                ids.push(ID_UNK);
            }
        }
        let (seq_lp, n_words) = self.score_ids_raw(&ids, ctx_w2, ctx_w1);
        beta * seq_lp + word_penalty * (n_words as f64)
    }

    // ---- diagnostics ----

    #[must_use]
    pub fn order(&self) -> u8 {
        self.order
    }
    #[must_use]
    pub fn vocab(&self) -> usize {
        self.vocab
    }
    #[must_use]
    pub fn hot_limit(&self) -> usize {
        self.hot
    }
    #[must_use]
    pub fn quant_bits(&self) -> u8 {
        self.quant_bits
    }
    #[must_use]
    pub fn bi_rows(&self) -> usize {
        self.bi_ctx
    }
    #[must_use]
    pub fn tri_rows(&self) -> usize {
        self.tri_ctx_hot + self.tri_ctx_cold
    }
    #[must_use]
    pub fn file_bytes(&self) -> u64 {
        self.file_bytes
    }
    #[must_use]
    pub fn meta(&self) -> &str {
        &self.meta
    }
    #[must_use]
    pub fn build_id(&self) -> &str {
        &self.build_id
    }

    #[must_use]
    pub fn info(&self) -> WordLmInfo {
        let (beta, _) = self.standalone_rerank_weights();
        WordLmInfo {
            format: "HFNGMF v2 (word)".to_string(),
            order: self.order,
            vocab: self.vocab,
            hot_limit: self.hot,
            bi_rows: self.bi_ctx,
            tri_rows: self.tri_ctx_hot + self.tri_ctx_cold,
            quant_bits: self.quant_bits,
            bytes: self.file_bytes,
            beta,
            build_id: self.build_id.clone(),
        }
    }
}

/// Diagnostics snapshot for the word-level `.hwng` model.
#[derive(Debug, Clone, Serialize)]
pub struct WordLmInfo {
    pub format: String,
    pub order: u8,
    pub vocab: usize,
    pub hot_limit: usize,
    pub bi_rows: usize,
    pub tri_rows: usize,
    pub quant_bits: u8,
    pub bytes: u64,
    pub beta: f64,
    pub build_id: String,
}

/// Whether the word-level model is enabled. `HIME_WORD_LM` set to `none`, `0`,
/// or `off` disables it cleanly (bit-identical baseline); a path value directs
/// discovery to that `.hwng` file.
#[must_use]
pub fn enabled() -> bool {
    !matches!(
        std::env::var("HIME_WORD_LM").as_deref(),
        Ok("none") | Ok("0") | Ok("off")
    )
}

/// Resolve the `.hwng` path without mapping it (for status/diagnostics UI).
#[must_use]
pub fn resolve_path() -> Option<PathBuf> {
    find_word_lm_path()
}

struct CachedWordLm {
    path: PathBuf,
    model: Arc<WordNgramModel>,
}

static SHARED: std::sync::Mutex<Option<CachedWordLm>> = std::sync::Mutex::new(None);

/// The currently mapped word-level model in this process, if any (never triggers I/O).
#[must_use]
pub fn loaded() -> Option<Arc<WordNgramModel>> {
    SHARED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|cached| Arc::clone(&cached.model))
}

/// Drop the cached `.hwng` mapping so the next [`shared`] call re-discovers and
/// maps the file on disk (called after offline import or model removal).
pub fn reset_cache() {
    *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Locate the word-level `.hwng` model next to the char model or in the data
/// folder, mirroring [`crate::delta4::find_delta4_path`].
#[must_use]
pub fn find_word_lm_path() -> Option<PathBuf> {
    if !enabled() {
        return None;
    }
    if let Some(path) = std::env::var_os("HIME_WORD_LM") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    if let Some(override_path) = crate::ngram::model_override() {
        if let Some(dir) = override_path.parent() {
            let path = dir.join(crate::paths::WORD_LM_FILE_NAME);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    if let Some(path) = crate::paths::word_lm_path() {
        if path.is_file() {
            return Some(path);
        }
    }
    let repo = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/word-ngram.hwng"
    ));
    if repo.is_file() {
        return Some(repo);
    }
    let relative = PathBuf::from("data/word-ngram.hwng");
    relative.is_file().then_some(relative)
}

/// Auto-load and cache the discovered `.hwng` word model. Returns `None` when
/// disabled, missing, or invalid.
#[must_use]
pub fn shared() -> Option<Arc<WordNgramModel>> {
    if !enabled() {
        reset_cache();
        return None;
    }
    let Some(path) = find_word_lm_path() else {
        reset_cache();
        return None;
    };
    {
        let guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            if cached.path == path {
                return Some(Arc::clone(&cached.model));
            }
        }
    }
    let mapped = WordNgramModel::load(&path).ok().map(Arc::new)?;
    let mut guard = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(CachedWordLm { path, model: Arc::clone(&mapped) });
    Some(mapped)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn align64(n: usize) -> usize {
        (n + 63) & !63
    }

    /// Build a minimal valid HFNGMF v2 word model (`.hwng`) in memory.
    pub(crate) fn synthetic_hwng(order: u8) -> Vec<u8> {
        let words = [
            "<unk>", "<bos>", "<eos>", "今天", "天气", "很好", "今", "天", "气", "很", "好", "单位",
            "家里", "佳丽",
        ];
        let vocab = words.len();
        let hot = 8usize;

        let mut offsets = Vec::with_capacity(vocab + 1);
        let mut arena = Vec::new();
        for w in words {
            offsets.push(arena.len() as u32);
            arena.extend_from_slice(w.as_bytes());
        }
        offsets.push(arena.len() as u32);
        let mut vocab_data = Vec::with_capacity((vocab + 1) * 4 + arena.len());
        for off in offsets {
            vocab_data.extend_from_slice(&off.to_le_bytes());
        }
        vocab_data.extend_from_slice(&arena);

        let slots = (vocab * 2).next_power_of_two().max(16);
        let mask = slots - 1;
        let mut htab = vec![(0u32, 0u32); slots];
        for (id, w) in words.iter().enumerate() {
            let h = fast_hash64(w.as_bytes());
            let tag = (h >> 32) as u32;
            let mut pos = (h as usize) & mask;
            while htab[pos].1 != 0 {
                pos = (pos + 1) & mask;
            }
            htab[pos] = (tag, (id as u32) + 1);
        }
        let mut vocab_lookup = Vec::with_capacity(slots * 8);
        for (tag, id_p1) in htab {
            vocab_lookup.extend_from_slice(&tag.to_le_bytes());
            vocab_lookup.extend_from_slice(&id_p1.to_le_bytes());
        }

        // Linear LUT: code q -> -q * 12.0 / 255.0.
        let mut luts = Vec::with_capacity(4 * 256 * 4);
        for _ in 0..4 {
            for q in 0..256 {
                let v = -(q as f32) * (12.0 / 255.0);
                luts.extend_from_slice(&v.to_le_bytes());
            }
        }

        // Unigrams: multi-char words much higher than split chars so Viterbi prefers real words.
        let uni_lp: [f32; 14] = [
            -18.0, // 0 <unk>
            -5.0,  // 1 <bos>
            -2.0,  // 2 <eos>
            -4.0,  // 3 今天
            -4.2,  // 4 天气
            -4.1,  // 5 很好
            -6.0,  // 6 今
            -5.8,  // 7 天
            -6.2,  // 8 气
            -5.5,  // 9 很
            -5.4,  // 10 好
            -4.5,  // 11 单位
            -5.0,  // 12 家里
            -9.0,  // 13 佳丽
        ];
        let mut uni_bytes = Vec::with_capacity(vocab * 4);
        for v in uni_lp {
            uni_bytes.extend_from_slice(&v.to_le_bytes());
        }

        // Bigram rows:
        // - prev1 = 1 (BOS, hot): [3 (今天) -> q=20, 11 (单位) -> q=30], bow q=15
        // - prev1 = 3 (今天, hot): [4 (天气) -> q=10], bow q=12
        // - prev1 = 11 (单位, cold): [12 (家里) -> q=15, 13 (佳丽) -> q=120], bow q=20
        let mut bi_rows_hot = Vec::new();
        let ref_bos = (bi_rows_hot.len() as u32 + 1) | 0x8000_0000;
        bi_rows_hot.push(2u8);
        bi_rows_hot.push(15u8);
        bi_rows_hot.extend_from_slice(&3u32.to_le_bytes());
        bi_rows_hot.extend_from_slice(&11u32.to_le_bytes());
        bi_rows_hot.push(20u8);
        bi_rows_hot.push(30u8);

        let ref_jintian = (bi_rows_hot.len() as u32 + 1) | 0x8000_0000;
        bi_rows_hot.push(1u8);
        bi_rows_hot.push(12u8);
        bi_rows_hot.extend_from_slice(&4u32.to_le_bytes());
        bi_rows_hot.push(10u8);

        let mut bi_rows_cold = Vec::new();
        let ref_danwei = bi_rows_cold.len() as u32 + 1;
        bi_rows_cold.push(2u8);
        bi_rows_cold.push(20u8);
        bi_rows_cold.extend_from_slice(&12u32.to_le_bytes());
        bi_rows_cold.extend_from_slice(&13u32.to_le_bytes());
        bi_rows_cold.push(15u8);
        bi_rows_cold.push(120u8);

        let mut bi_index = vec![0u32; vocab];
        bi_index[1] = ref_bos;
        bi_index[3] = ref_jintian;
        bi_index[11] = ref_danwei;

        // Trigram rows (when order == 3):
        // - hot context (3=今天, 4=天气): [5 (很好) -> q=5], bow q=10
        // - cold context (11=单位, 12=家里): [2 (EOS) -> q=8], bow q=10
        let mut hot_tri = if order >= 3 { vec![0u32; hot * hot] } else { Vec::new() };
        let mut tri_dir = if order >= 3 { vec![0u32; vocab + 1] } else { Vec::new() };
        let mut tri_keys = Vec::new();
        let mut tri_recs = Vec::new();
        let mut tri_rows_hot = Vec::new();
        let mut tri_rows_cold = Vec::new();
        let mut tri_ctx_hot = 0u32;
        if order >= 3 {
            let ref_tri_hot = (tri_rows_hot.len() as u32 + 1) | 0x8000_0000;
            tri_rows_hot.push(1u8);
            tri_rows_hot.push(10u8);
            tri_rows_hot.extend_from_slice(&5u32.to_le_bytes());
            tri_rows_hot.push(5u8);
            hot_tri[4 * hot + 3] = ref_tri_hot;
            tri_ctx_hot = 1;

            let ref_tri_cold = tri_rows_cold.len() as u32 + 1;
            tri_rows_cold.push(1u8);
            tri_rows_cold.push(10u8);
            tri_rows_cold.extend_from_slice(&2u32.to_le_bytes());
            tri_rows_cold.push(8u8);
            tri_keys.extend_from_slice(&11u32.to_le_bytes());
            tri_recs.push(ref_tri_cold);
            for b in 13..=vocab {
                tri_dir[b] = 1;
            }
        }

        let meta = br#"{"format":"HFNGMF v2","unit":"word"}"#;
        let raw_lens = [
            vocab_lookup.len(),
            vocab_data.len(),
            luts.len(),
            uni_bytes.len(),
            bi_index.len() * 4,
            tri_dir.len() * 4,
            hot_tri.len() * 4,
            bi_rows_hot.len(),
            tri_rows_hot.len(),
            bi_rows_cold.len(),
            tri_keys.len(),
            tri_recs.len() * 4,
            tri_rows_cold.len(),
            meta.len(),
        ];
        let mut sect = [0usize; V2_SECT_COUNT];
        let mut cur = HEADER_SIZE;
        for i in 0..V2_SECT_COUNT {
            sect[i] = cur;
            cur = align64(cur + raw_lens[i]);
        }
        let mut img = vec![0u8; cur];
        img[0..8].copy_from_slice(MAGIC_V2);
        img[8..12].copy_from_slice(&2u32.to_le_bytes());
        img[12..16].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
        img[16..24].copy_from_slice(&(cur as u64).to_le_bytes());
        img[24..28].copy_from_slice(&(ALIGN as u32).to_le_bytes());
        img[28] = V2_UNIT_WORD;
        img[29] = order;
        img[30] = 4;
        img[31] = 8;
        img[32..36].copy_from_slice(&2u32.to_le_bytes());
        img[36..40].copy_from_slice(&(vocab as u32).to_le_bytes());
        img[40..44].copy_from_slice(&(hot as u32).to_le_bytes());
        img[44..48].copy_from_slice(&3u32.to_le_bytes()); // bi_ctx
        img[48..52].copy_from_slice(&(tri_recs.len() as u32).to_le_bytes());
        img[52..56].copy_from_slice(&tri_ctx_hot.to_le_bytes());
        img[56..60].copy_from_slice(&(slots as u32).to_le_bytes());
        for (i, &off) in sect.iter().enumerate() {
            img[64 + 8 * i..72 + 8 * i].copy_from_slice(&(off as u64).to_le_bytes());
        }
        img[176..184].copy_from_slice(&(meta.len() as u64).to_le_bytes());
        img[224..233].copy_from_slice(b"hng_forge");

        let copy = |buf: &mut [u8], s: usize, src: &[u8]| {
            buf[sect[s]..sect[s] + src.len()].copy_from_slice(src);
        };
        copy(&mut img, V2_S_VOCAB_LOOKUP, &vocab_lookup);
        copy(&mut img, V2_S_VOCAB_DATA, &vocab_data);
        copy(&mut img, V2_S_QUANT_LUTS, &luts);
        copy(&mut img, V2_S_UNI_LOGP, &uni_bytes);
        for (i, v) in bi_index.iter().enumerate() {
            img[sect[V2_S_BI_INDEX] + i * 4..sect[V2_S_BI_INDEX] + (i + 1) * 4]
                .copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in tri_dir.iter().enumerate() {
            img[sect[V2_S_TRI_DIR] + i * 4..sect[V2_S_TRI_DIR] + (i + 1) * 4]
                .copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in hot_tri.iter().enumerate() {
            img[sect[V2_S_HOT_TRI] + i * 4..sect[V2_S_HOT_TRI] + (i + 1) * 4]
                .copy_from_slice(&v.to_le_bytes());
        }
        copy(&mut img, V2_S_BI_ROWS_HOT, &bi_rows_hot);
        copy(&mut img, V2_S_TRI_ROWS_HOT, &tri_rows_hot);
        copy(&mut img, V2_S_BI_ROWS_COLD, &bi_rows_cold);
        copy(&mut img, V2_S_TRI_KEYS, &tri_keys);
        for (i, v) in tri_recs.iter().enumerate() {
            img[sect[V2_S_TRI_RECS] + i * 4..sect[V2_S_TRI_RECS] + (i + 1) * 4]
                .copy_from_slice(&v.to_le_bytes());
        }
        copy(&mut img, V2_S_TRI_ROWS_COLD, &tri_rows_cold);
        copy(&mut img, V2_S_META, meta);
        img
    }

    fn load_temp(bytes: &[u8], tag: &str) -> Result<WordNgramModel, LoadError> {
        let path = std::env::temp_dir().join(format!(
            "hime-word-lm-{}-{tag}.hwng",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        let res = WordNgramModel::load(&path);
        let _ = std::fs::remove_file(&path);
        res
    }

    #[test]
    fn loads_word_3gram_segments_and_scores_collocations() {
        let model = load_temp(&synthetic_hwng(3), "tri").expect("word 3-gram loads");
        let lut = |q: u8| -(q as f32 * (12.0 / 255.0)) as f64;

        assert_eq!(model.order(), 3);
        assert_eq!(model.vocab(), 14);
        assert_eq!(model.bi_rows(), 3);
        assert_eq!(model.tri_rows(), 2);
        assert_eq!(model.word_id("今天"), Some(3));
        assert_eq!(model.word_str(3), Some("今天"));
        assert_eq!(model.word_id("不存在的词"), None);

        // Built-in Viterbi segmenter prefers multi-char words over individual chars.
        let seg = model.segment_ids("今天天气很好");
        assert_eq!(seg, vec![3, 4, 5]);

        // Hot trigram hit: P("很好" | "今天", "天气") -> q=5.
        let lp = model.logp_words(Some("今天"), Some("天气"), "很好");
        assert!((lp - lut(5)).abs() < 1e-6, "got {lp}");

        // Cold trigram hit: P(EOS | "单位", "家里") -> q=8.
        let lp_eos = model.logp_ids(Some(11), Some(12), ID_EOS);
        assert!((lp_eos - lut(8)).abs() < 1e-6, "got {lp_eos}");

        // Word-level disambiguation: "单位家里" clearly beats "单位佳丽".
        let s_good = model.score("单位家里");
        let s_bad = model.score("单位佳丽");
        assert!(
            s_good > s_bad,
            "word model must prefer 单位家里 ({s_good}) over 单位佳丽 ({s_bad})"
        );
    }

    #[test]
    fn loads_word_2gram_model() {
        let model = load_temp(&synthetic_hwng(2), "bi").expect("word 2-gram loads");
        assert_eq!(model.order(), 2);
        assert_eq!(model.tri_rows(), 0);
        assert!(model.score("单位家里") > model.score("单位佳丽"));
    }

    #[test]
    fn rejects_char_hng2_image() {
        let mut bytes = synthetic_hwng(3);
        bytes[28] = V2_UNIT_CHAR;
        let err = load_temp(&bytes, "char-wrong").unwrap_err();
        assert!(matches!(err, LoadError::BadHeader(ref m) if m.contains("character-level")));
    }
}
