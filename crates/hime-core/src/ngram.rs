//! HFNGMF v1 (`.hng`) and HFNGMF v2 (`.hng2`) whole-sentence character n-gram
//! model reader (SPEC §7).
//!
//! Supports two zero-copy memory-mapped containers transparently behind one
//! [`NgramModel`] type:
//!
//! - **HFNGMF v1 (`HFNGMF01`, `.hng`)**: three-level linear-probability
//!   interpolation (`P3 = s3 + λ3 · (s2 + λ2 · P1)`, `logp = ln(max(P3, 1e-300))`)
//!   with bf16/8-bit octave quantization matching `verify_hng.py`.
//! - **HFNGMF v2 (`HFNGMF02`, `unit_kind = 0`, `.hng2`)**: pre-interpolated
//!   log-space backoff (`tri_hit ? lp3 : bow3 + (bi_hit ? lp2 : bow2 + uni_lp)`)
//!   with 4 KB per-order `f32[256]` LUTs, inline singleton rows, compact
//!   variable row headers, deduplicated cold trigram buckets, and non-BMP
//!   Unicode support — eliminating `f64::ln()` from the hot loop and answering
//!   trigram hits in a single lookup.
//!
//! `Mmap` is `Send + Sync`, so an `NgramModel` behind an `Arc` serves every
//! session thread (AGENTS.md §1).

use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use memmap2::Mmap;
use serde::Serialize;

/// HFNGMF v1 magic (ASCII `HFNGMF01`).
pub(crate) const MAGIC: &[u8; 8] = b"HFNGMF01";
/// HFNGMF v2 magic (ASCII `HFNGMF02`, shared by `.hng2` char and `.hwng` word).
pub(crate) const MAGIC_V2: &[u8; 8] = b"HFNGMF02";
/// HFNGMF v2 `unit_kind` byte for character-level models (`.hng2`).
pub(crate) const V2_UNIT_CHAR: u8 = 0;
/// HFNGMF v2 `unit_kind` byte for word-level models (`.hwng`).
pub(crate) const V2_UNIT_WORD: u8 = 1;
/// HFNGMF v2 flag bit 0: singleton rows (`n == 1`) packed directly into `u32` refs.
pub(crate) const V2_FLAG_INLINE_SINGLETONS: u32 = 1 << 0;
/// Header is exactly 256 bytes (4 cache lines) in both v1 and v2.
pub(crate) const HEADER_SIZE: usize = 256;
/// Every section start is a multiple of this.
pub(crate) const ALIGN: usize = 64;
/// Reserved id meaning "no id" in `cpmap`.
const INVALID_ID: u16 = 0xFFFF;
/// Reserved ids and code points (spec §4).
const ID_UNK: u16 = 0;
const ID_BOS: u16 = 1;
/// 0x0002 / 0x0003 — the BOS / EOS control code points the decoder feeds `logp`.
pub const CP_BOS: u32 = 0x0002;
pub const CP_EOS: u32 = 0x0003;

/// Number of sections in HFNGMF v1, in the fixed order of spec §2.
const SECT_COUNT: usize = 13;
// HFNGMF v1 section indices.
const S_CPMAP: usize = 0;
const S_UNI: usize = 1;
const S_BI_INDEX: usize = 2;
const S_TRI_DIR: usize = 3;
const S_HOT_TRI: usize = 4;
const S_BI_ROWS_HOT: usize = 5;
const S_TRI_ROWS_HOT: usize = 6;
const S_BI_ROWS_COLD: usize = 7;
const S_TRI_KEYS: usize = 8;
const S_TRI_RECS: usize = 9;
const S_TRI_ROWS_COLD: usize = 10;
const S_META: usize = 11;

/// Number of sections in HFNGMF v2.
pub(crate) const V2_SECT_COUNT: usize = 14;
pub(crate) const V2_S_VOCAB_LOOKUP: usize = 0;
pub(crate) const V2_S_VOCAB_DATA: usize = 1;
pub(crate) const V2_S_QUANT_LUTS: usize = 2;
pub(crate) const V2_S_UNI_LOGP: usize = 3;
pub(crate) const V2_S_BI_INDEX: usize = 4;
pub(crate) const V2_S_TRI_DIR: usize = 5;
pub(crate) const V2_S_HOT_TRI: usize = 6;
pub(crate) const V2_S_BI_ROWS_HOT: usize = 7;
pub(crate) const V2_S_TRI_ROWS_HOT: usize = 8;
pub(crate) const V2_S_BI_ROWS_COLD: usize = 9;
pub(crate) const V2_S_TRI_KEYS: usize = 10;
pub(crate) const V2_S_TRI_RECS: usize = 11;
pub(crate) const V2_S_TRI_ROWS_COLD: usize = 12;
pub(crate) const V2_S_META: usize = 13;

/// Why a file was rejected at load time.
#[derive(Debug)]
pub enum LoadError {
    Io(std::io::Error),
    /// Too short to be a model, or the magic does not match — the file is not
    /// HFNGMF v1 at all (e.g. an old `TCSKNM02` export).
    NotHng,
    /// A header field contradicted the spec or the real file length.
    BadHeader(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Io(e) => write!(f, "io error: {e}"),
            LoadError::NotHng => write!(f, "not an HFNGMF (.hng / .hng2) model"),
            LoadError::BadHeader(why) => write!(f, "invalid HFNGMF header: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<std::io::Error> for LoadError {
    fn from(e: std::io::Error) -> Self {
        LoadError::Io(e)
    }
}

/// bf16 (16-bit) bit pattern → f64, keeping the exact f32 value the pattern
/// encodes. This matches the Python oracle, which widens every bf16-decoded
/// operand to double before any arithmetic.
#[inline]
pub(crate) fn bf16_to_f64(h: u16) -> f64 {
    f32::from_bits((h as u32) << 16) as f64
}

/// Probability → the bf16 bit pattern that encodes it, rounding to nearest and
/// flushing values below the smallest normal bf16 to zero. The writer below
/// uses it; the reader mirrors the same value space.
pub(crate) fn f64_to_bf16(value: f64) -> u16 {
    if !(value > 0.0) {
        return 0;
    }
    let bits = (value as f32).to_bits();
    // Round to nearest even on the low 16 bits (the standard f32 → bf16
    // narrowing), then saturate an all-ones exponent to the largest finite
    // bf16 so an overflow reads back as a big probability rather than inf.
    let mut narrowed = bits >> 16;
    let remainder = bits & 0xFFFF;
    if remainder > 0x8000 || (remainder == 0x8000 && narrowed & 1 == 1) {
        narrowed += 1;
    }
    if narrowed >= 0x7F80 {
        return 0x7F7F;
    }
    narrowed as u16
}

/// A loaded character-level `.hng` (HFNGMF v1) or `.hng2` (HFNGMF v2) model.
/// Owns the memory mapping and decoded quantization lookup tables.
#[derive(Debug)]
pub struct NgramModel {
    inner: NgramModelInner,
}

#[derive(Debug)]
enum NgramModelInner {
    V1(HngV1),
    V2(HngV2Char),
}

#[derive(Debug)]
struct HngV1 {
    data: Mmap,
    /// Header `version` field (the format is gated by [`MAGIC`], so it is 1).
    header_version: u32,
    /// Header `order` byte (always 3, validated at load).
    order: u8,
    vocab: usize,
    hot: usize,
    code_bits: u8,
    /// log2 probability range in octaves; only meaningful when `code_bits == 8`.
    range_oct: u8,
    /// 8-bit code → 2^(-q·range/255); only used when `code_bits == 8`.
    pow2: Vec<f64>,
    /// Absolute section start offsets into `data`.
    sect: [usize; SECT_COUNT],
    /// Physical end of the hot region (tri_rows_hot partition), for validation.
    hot_end: usize,
    /// Counts and build metadata, for diagnostics.
    bi_ctx: usize,
    tri_ctx: usize,
    file_bytes: u64,
    vocab_count: u32,
    meta: String,
    build_id: String,
}

#[derive(Debug)]
struct HngV2Char {
    data: Mmap,
    order: u8,
    quant_bits: u8,
    inline_singletons: bool,
    vocab: usize,
    hot: usize,
    bi_ctx: usize,
    tri_ctx_cold: usize,
    tri_ctx_hot: usize,
    sect: [usize; V2_SECT_COUNT],
    hot_end: usize,
    file_bytes: u64,
    meta: String,
    build_id: String,
    bi_lp_lut: [f32; 256],
    bi_bow_lut: [f32; 256],
    tri_lp_lut: [f32; 256],
    tri_bow_lut: [f32; 256],
}

impl NgramModel {
    /// Open and map a `.hng` (HFNGMF v1) or `.hng2` (HFNGMF v2 char) file,
    /// then validate the header (O(1) checks).
    pub fn load(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let file = File::open(path.as_ref())?;
        // SAFETY: the caller keeps `file` alive only long enough to map; the
        // mapping stays valid even if the file is later edited or removed on
        // macOS, and the model is read-only. This matches the reference reader, which
        // assumes the file is not mutated while loaded.
        let data = unsafe { Mmap::map(&file) }.map_err(LoadError::Io)?;
        Self::from_mmap(data)
    }

    /// Validate and index an already-mapped buffer (split out so a test can map
    /// a synthetic image).
    fn from_mmap(data: Mmap) -> Result<Self, LoadError> {
        if data.len() < HEADER_SIZE {
            return Err(LoadError::NotHng);
        }
        if &data[0..8] == MAGIC {
            Ok(Self { inner: NgramModelInner::V1(HngV1::from_mmap(data)?) })
        } else if &data[0..8] == MAGIC_V2 {
            Ok(Self { inner: NgramModelInner::V2(HngV2Char::from_mmap(data)?) })
        } else {
            Err(LoadError::NotHng)
        }
    }

    /// P1(target): the unigram probability, falling back to the UNK bucket.
    #[inline]
    pub fn unigram(&self, target_cp: u32) -> f64 {
        match &self.inner {
            NgramModelInner::V1(m) => m.unigram(target_cp),
            NgramModelInner::V2(m) => m.unigram(target_cp),
        }
    }

    /// Natural-log unigram probability `ln P1(target)`.
    #[inline]
    pub fn unigram_logp(&self, target_cp: u32) -> f64 {
        match &self.inner {
            NgramModelInner::V1(m) => m.unigram(target_cp).max(1e-300).ln(),
            NgramModelInner::V2(m) => m.unigram_logp(target_cp),
        }
    }

    /// log P(target | prev2, prev1) in natural log.
    #[inline]
    pub fn logp(&self, prev2_cp: u32, prev1_cp: u32, target_cp: u32) -> f64 {
        match &self.inner {
            NgramModelInner::V1(m) => m.logp(prev2_cp, prev1_cp, target_cp),
            NgramModelInner::V2(m) => m.logp(prev2_cp, prev1_cp, target_cp),
        }
    }

    /// Whether the model observed `prev → target` as a bigram.
    pub fn has_observed_bigram(&self, prev_cp: u32, target_cp: u32) -> bool {
        match &self.inner {
            NgramModelInner::V1(m) => m.has_observed_bigram(prev_cp, target_cp),
            NgramModelInner::V2(m) => m.has_observed_bigram(prev_cp, target_cp),
        }
    }

    // ---- diagnostics ----

    /// Container version (`1` for HFNGMF v1 `.hng`, `2` for HFNGMF v2 `.hng2`).
    pub fn format_version(&self) -> u32 {
        match &self.inner {
            NgramModelInner::V1(m) => m.header_version,
            NgramModelInner::V2(_) => 2,
        }
    }
    /// Vocabulary size.
    pub fn vocab(&self) -> usize {
        match &self.inner {
            NgramModelInner::V1(m) => m.vocab,
            NgramModelInner::V2(m) => m.vocab,
        }
    }
    /// Hot-region id bound.
    pub fn hot_limit(&self) -> usize {
        match &self.inner {
            NgramModelInner::V1(m) => m.hot,
            NgramModelInner::V2(m) => m.hot,
        }
    }
    /// Successor code width in bits (8 or 16).
    pub fn code_bits(&self) -> u8 {
        match &self.inner {
            NgramModelInner::V1(m) => m.code_bits,
            NgramModelInner::V2(m) => m.quant_bits,
        }
    }
    /// Bigram context rows.
    pub fn bi_rows(&self) -> usize {
        match &self.inner {
            NgramModelInner::V1(m) => m.bi_ctx,
            NgramModelInner::V2(m) => m.bi_ctx,
        }
    }
    /// Trigram context rows.
    pub fn tri_rows(&self) -> usize {
        match &self.inner {
            NgramModelInner::V1(m) => m.tri_ctx,
            NgramModelInner::V2(m) => m.tri_ctx_hot + m.tri_ctx_cold,
        }
    }
    /// Declared / actual file size in bytes.
    pub fn file_bytes(&self) -> u64 {
        match &self.inner {
            NgramModelInner::V1(m) => m.file_bytes,
            NgramModelInner::V2(m) => m.file_bytes,
        }
    }
    /// Reported `vocab_count` header field.
    pub fn vocab_count(&self) -> u32 {
        match &self.inner {
            NgramModelInner::V1(m) => m.vocab_count,
            NgramModelInner::V2(m) => m.vocab as u32,
        }
    }
    /// The build metadata JSON the model carries (spec §9).
    pub fn meta(&self) -> &str {
        match &self.inner {
            NgramModelInner::V1(m) => &m.meta,
            NgramModelInner::V2(m) => &m.meta,
        }
    }
    /// The build identifier.
    pub fn build_id(&self) -> &str {
        match &self.inner {
            NgramModelInner::V1(m) => &m.build_id,
            NgramModelInner::V2(m) => &m.build_id,
        }
    }
    /// Physical end of the hot region in bytes.
    pub fn hot_end(&self) -> usize {
        match &self.inner {
            NgramModelInner::V1(m) => m.hot_end,
            NgramModelInner::V2(m) => m.hot_end,
        }
    }

    /// Header and build summary for shell display ([`probe_model`],
    /// `hime_model_status` in SPEC §6).
    #[must_use]
    pub fn info(&self) -> ModelInfo {
        match &self.inner {
            NgramModelInner::V1(m) => ModelInfo {
                format: "HFNGMF v1".to_string(),
                header_version: m.header_version,
                order: m.order,
                vocab: m.vocab,
                hot_limit: m.hot,
                bi_rows: m.bi_ctx,
                tri_rows: m.tri_ctx,
                code_bits: m.code_bits,
                code_range_oct: m.range_oct,
                file_bytes: m.file_bytes,
                build_id: m.build_id.clone(),
                meta: m.meta.clone(),
            },
            NgramModelInner::V2(m) => ModelInfo {
                format: "HFNGMF v2".to_string(),
                header_version: 2,
                order: m.order,
                vocab: m.vocab,
                hot_limit: m.hot,
                bi_rows: m.bi_ctx,
                tri_rows: m.tri_ctx_hot + m.tri_ctx_cold,
                code_bits: m.quant_bits,
                code_range_oct: 0,
                file_bytes: m.file_bytes,
                build_id: m.build_id.clone(),
                meta: m.meta.clone(),
            },
        }
    }
}

impl HngV1 {
    fn from_mmap(data: Mmap) -> Result<Self, LoadError> {
        let file_size = data.len();
        if file_size < HEADER_SIZE || &data[0..8] != MAGIC {
            return Err(LoadError::NotHng);
        }

        let u16_at = |off: usize| -> u16 { u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) };
        let u32_at = |off: usize| -> u32 { u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        let u64_at = |off: usize| -> u64 { u64::from_le_bytes(data[off..off + 8].try_into().unwrap()) };
        let bad = |why: String| Err(LoadError::BadHeader(why));

        let header_version = u32_at(8);
        if header_version != 1 {
            return bad("version".into());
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
        let order = data[48];
        if order != 3 {
            return bad("order".into());
        }
        let code_bits = data[49];
        if code_bits != 8 && code_bits != 16 {
            return bad(format!("code_bits {code_bits}"));
        }
        let range_oct = data[51] as usize;
        if code_bits == 8 && !(1..=32).contains(&range_oct) {
            return bad(format!("code_range {range_oct}"));
        }
        let range_oct = data[51];
        let vocab = u32_at(32) as usize;
        let hot = u32_at(36) as usize;
        if !(3..=INVALID_ID as usize).contains(&vocab) {
            return bad(format!("vocab {vocab}"));
        }
        if !(3..=vocab.min(4096)).contains(&hot) {
            return bad(format!("hot_limit {hot}"));
        }
        if u16_at(52) != ID_BOS || u16_at(54) != 2 {
            return bad("bos/eos id".into());
        }

        let mut sect = [0usize; SECT_COUNT];
        for (i, slot) in sect.iter_mut().enumerate() {
            *slot = u64_at(56 + 8 * i) as usize;
        }
        // Section starts: ordered, ≥ header, aligned, within file.
        let mut end = [0usize; SECT_COUNT];
        for i in 0..SECT_COUNT {
            end[i] = if i + 1 < SECT_COUNT { sect[i + 1] } else { file_size };
            if sect[i] < HEADER_SIZE || sect[i] % ALIGN != 0 || sect[i] > end[i] || end[i] > file_size {
                return bad(format!("section {i} start {} end {}", sect[i], end[i]));
            }
        }
        // Fixed-length sections must match the header counts (within a 64-byte pad).
        let bi_ctx = u32_at(40) as usize;
        let tri_ctx = u32_at(44) as usize;
        let meta_len = u64_at(168) as usize;
        let fixed: [(usize, usize); 9] = [
            (S_CPMAP, 0x10000 * 2),
            (S_UNI, vocab * 2),
            (S_BI_INDEX, vocab * 4),
            (S_TRI_DIR, (vocab + 1) * 4),
            (S_HOT_TRI, hot * hot * 4),
            (S_TRI_KEYS, tri_ctx * 2),
            (S_TRI_RECS, tri_ctx * 4),
            (S_META, meta_len),
            (12, vocab * 4),
        ];
        for (s, want) in fixed {
            let got = end[s] - sect[s];
            if !(want..want + ALIGN).contains(&got) {
                return bad(format!("section {s} length {got} inconsistent (need {want})"));
            }
        }
        let hot_end = u64_at(160) as usize;
        if !(sect[S_TRI_ROWS_HOT] <= hot_end && hot_end <= end[S_TRI_ROWS_HOT]) {
            return bad(format!("hot_end {hot_end}"));
        }

        // 8-bit quantization table, computed in f64 like the Python oracle.
        let pow2 = if code_bits == 8 {
            (0..256).map(|q| 2.0f64.powf(-q as f64 * range_oct as f64 / 255.0)).collect()
        } else {
            Vec::new()
        };

        let meta = if end[S_META] > sect[S_META] {
            String::from_utf8_lossy(&data[sect[S_META]..end[S_META]]).trim_end().to_string()
        } else {
            String::new()
        };
        // The learned user model is the same container with counts in the row
        // masses; reading it as a probability model would score nonsense.
        if meta.contains(crate::user_ngram::USER_NGRAM_MARKER) {
            return bad("this is a Hime user n-gram model, not a whole-sentence model".into());
        }
        let build_id_end = data[232..248]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(16);
        let build_id = String::from_utf8_lossy(&data[232..232 + build_id_end]).to_string();

        Ok(HngV1 {
            data,
            header_version,
            order,
            vocab,
            hot,
            code_bits,
            range_oct,
            pow2,
            sect,
            hot_end,
            bi_ctx,
            tri_ctx,
            file_bytes: declared_size,
            vocab_count: vocab as u32,
            meta,
            build_id,
        })
    }

    // ---- small-endian readers over the mapping ----

    #[inline]
    fn u16(&self, off: usize) -> u16 {
        u16::from_le_bytes(self.data[off..off + 2].try_into().unwrap())
    }
    #[inline]
    fn u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.data[off..off + 4].try_into().unwrap())
    }

    // ---- id mapping ----

    /// Code point → vocabulary id; `None` for out-of-BMP or unmapped (`INVALID`).
    #[inline]
    fn id_of(&self, cp: u32) -> Option<u16> {
        if cp >= 0x10000 {
            return None;
        }
        let v = self.u16(self.sect[S_CPMAP] + (cp as usize) * 2);
        if v == INVALID_ID {
            None
        } else {
            Some(v)
        }
    }

    /// Code point → id, falling back to UNK (id 0) for unmapped targets.
    #[inline]
    fn id_or_unk(&self, cp: u32) -> u16 {
        self.id_of(cp).unwrap_or(ID_UNK)
    }

    /// Row regions for bigram vs trigram rows (spec §2): hot/cold base offsets.
    #[inline]
    fn bi_bases(&self) -> (usize, usize) {
        (self.sect[S_BI_ROWS_HOT], self.sect[S_BI_ROWS_COLD])
    }
    #[inline]
    fn tri_bases(&self) -> (usize, usize) {
        (self.sect[S_TRI_ROWS_HOT], self.sect[S_TRI_ROWS_COLD])
    }

    /// Resolve a row reference to its absolute start and successor count. A
    /// reference of `0` or a zero-successor row resolves to `None` ("no row":
    /// the caller reads λ = 1, i.e. a full backoff).
    #[inline]
    fn row_of(&self, refs: u32, hot_base: usize, cold_base: usize) -> Option<(usize, usize)> {
        if refs == 0 {
            return None;
        }
        let off = (refs & 0x7FFF_FFFF) - 1;
        let base = if refs & 0x8000_0000 != 0 { hot_base } else { cold_base } + off as usize;
        let b0 = self.data[base] as usize;
        let n = if b0 & 0x80 != 0 { self.u16(base + 6) as usize } else { b0 & 0x7F };
        if n == 0 {
            None
        } else {
            Some((base, n))
        }
    }

    /// Find `target` among a row's ascending successor ids, returning its index.
    /// Short rows (the common case) use an early-exit linear scan; long rows
    /// (high-frequency bigram heads, up to ~1500 successors) binary search.
    fn succ_find(&self, ids_base: usize, n: usize, target: u16) -> Option<usize> {
        if n <= 16 {
            for i in 0..n {
                let v = self.u16(ids_base + i * 2);
                if v == target {
                    return Some(i);
                }
                if v > target {
                    return None;
                }
            }
            None
        } else {
            let mut low = 0usize;
            let mut high = n;
            while low < high {
                let mid = (low + high) / 2;
                let v = self.u16(ids_base + mid * 2);
                if v < target {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            if low < n && self.u16(ids_base + low * 2) == target {
                Some(low)
            } else {
                None
            }
        }
    }

    /// A row's `(λ, decoded-mass-of-target)`; `(0, 1)` when there is no row.
    /// A present row without the target yields `(0, λ)` so the backoff keeps λ.
    #[inline]
    fn row_lambda_mass(&self, refs: u32, hot_base: usize, cold_base: usize, target: u16) -> (f64, f64) {
        let Some((base, n)) = self.row_of(refs, hot_base, cold_base) else {
            return (1.0, 0.0);
        };
        let lambda = bf16_to_f64(self.u16(base + 2));
        let ids_base = base + 8;
        let Some(idx) = self.succ_find(ids_base, n, target) else {
            return (lambda, 0.0);
        };
        let codes_base = base + 8 + 2 * n;
        let mass = if self.code_bits == 8 {
            let scale = bf16_to_f64(self.u16(base + 4));
            let code = self.data[codes_base + idx] as usize;
            scale * self.pow2[code]
        } else {
            bf16_to_f64(self.u16(codes_base + idx * 2))
        };
        (lambda, mass)
    }

    #[inline]
    fn unigram(&self, target_cp: u32) -> f64 {
        bf16_to_f64(self.u16(self.sect[S_UNI] + (self.id_or_unk(target_cp) as usize) * 2))
    }

    fn unigram_id(&self, id: u16) -> f64 {
        bf16_to_f64(self.u16(self.sect[S_UNI] + (id as usize) * 2))
    }

    /// P2(target | prev) and P3(target | prev2, prev1) together, mirroring
    /// `verify_hng.py::probabilities`. Returns `(p1, p2, p3)`.
    fn probabilities(&self, prev2_cp: u32, prev1_cp: u32, target_cp: u32) -> (f64, f64, f64) {
        let target = self.id_or_unk(target_cp);
        let p1 = self.unigram_id(target);
        let i2 = self.id_of(prev1_cp);
        let i1 = self.id_of(prev2_cp);

        // Bigram: a BOS or unmapped prev has no stored row → λ = 1 → p2 = p1.
        let (lam2, s2) = match i2 {
            None | Some(ID_BOS) => (1.0, 0.0),
            Some(pid) => {
                let refs = self.u32(self.sect[S_BI_INDEX] + (pid as usize) * 4);
                let (hot, cold) = self.bi_bases();
                self.row_lambda_mass(refs, hot, cold, target)
            }
        };
        let p2 = s2 + lam2 * p1;

        // Trigram: unmapped context → no row → p3 = p2.
        let (lam3, s3) = match (i1, i2) {
            (Some(a), Some(b)) => {
                let refs = self.trigram_refs(a, b);
                let (hot, cold) = self.tri_bases();
                self.row_lambda_mass(refs, hot, cold, target)
            }
            _ => (1.0, 0.0),
        };
        let p3 = s3 + lam3 * p2;

        (p1, p2, p3)
    }

    /// Locate the row reference for a trigram context `prev2 = a, prev1 = b`.
    /// Hot×hot uses the dense matrix; otherwise the per-`prev1` bucket with
    /// interpolation search. `0` means the context was never observed.
    fn trigram_refs(&self, a: u16, b: u16) -> u32 {
        let (a, b) = (a as usize, b as usize);
        if a < self.hot && b < self.hot {
            return self.u32(self.sect[S_HOT_TRI] + (b * self.hot + a) * 4);
        }
        let lo = self.u32(self.sect[S_TRI_DIR] + b * 4) as usize;
        let hi = self.u32(self.sect[S_TRI_DIR] + (b + 1) * 4) as usize;
        if lo == hi {
            return 0; // empty bucket: the context cannot exist
        }
        match self.bucket_search(lo, hi, a as u16) {
            Some(pos) => self.u32(self.sect[S_TRI_RECS] + pos * 4),
            None => 0,
        }
    }

    /// Search `tri_keys[lo..hi]` (strictly ascending ids) for `key`. Returns the
    /// index into `tri_keys`/`tri_recs`, or `None`.
    ///
    /// Uses an explicit bounds fast-reject followed by exact binary search.
    /// (An earlier linear-interpolation probe lacked a left-search branch when
    /// the probe overshot in sparse Zipfian buckets, silently dropping ~1.96%
    /// of cold trigram contexts.)
    fn bucket_search(&self, lo: usize, hi: usize, key: u16) -> Option<usize> {
        let keys = self.sect[S_TRI_KEYS];
        let klow = self.u16(keys + lo * 2);
        let khigh = self.u16(keys + (hi - 1) * 2);
        if key < klow || key > khigh {
            return None;
        }
        if key == klow {
            return Some(lo);
        }
        if key == khigh {
            return Some(hi - 1);
        }
        let mut a = lo + 1;
        let mut b = hi - 1;
        while a < b {
            let m = a + ((b - a) >> 1);
            if self.u16(keys + m * 2) < key {
                a = m + 1;
            } else {
                b = m;
            }
        }
        (a < hi && self.u16(keys + a * 2) == key).then_some(a)
    }

    #[inline]
    fn logp(&self, prev2_cp: u32, prev1_cp: u32, target_cp: u32) -> f64 {
        let (_, _, p3) = self.probabilities(prev2_cp, prev1_cp, target_cp);
        p3.max(1e-300).ln()
    }

    fn has_observed_bigram(&self, prev_cp: u32, target_cp: u32) -> bool {
        let Some(pid) = self.id_of(prev_cp) else {
            return false;
        };
        if pid == ID_BOS {
            return false;
        }
        let refs = self.u32(self.sect[S_BI_INDEX] + (pid as usize) * 4);
        let (hot, cold) = self.bi_bases();
        let Some((base, n)) = self.row_of(refs, hot, cold) else {
            return false;
        };
        self.succ_find(base + 8, n, self.id_or_unk(target_cp)).is_some()
    }
}

impl HngV2Char {
    fn from_mmap(data: Mmap) -> Result<Self, LoadError> {
        let file_size = data.len();
        if file_size < HEADER_SIZE || &data[0..8] != MAGIC_V2 {
            return Err(LoadError::NotHng);
        }
        let u32_at = |off: usize| -> u32 { u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        let u64_at = |off: usize| -> u64 { u64::from_le_bytes(data[off..off + 8].try_into().unwrap()) };
        let f32_at = |off: usize| -> f32 { f32::from_le_bytes(data[off..off + 4].try_into().unwrap()) };
        let bad = |why: String| Err(LoadError::BadHeader(why));

        if u32_at(8) != 2 {
            return bad(format!("v2 version {}", u32_at(8)));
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
        if unit_kind == V2_UNIT_WORD {
            return bad("this is a word-level HFNGMF v2 (.hwng) model, not a character model".into());
        }
        if unit_kind != V2_UNIT_CHAR {
            return bad(format!("unit_kind {unit_kind}"));
        }
        let order = data[29];
        if order != 2 && order != 3 {
            return bad(format!("order {order}"));
        }
        let id_width = data[30];
        if id_width != 2 {
            return bad(format!("char model id_width {id_width} (expected 2)"));
        }
        let quant_bits = data[31];
        if quant_bits != 8 && quant_bits != 16 {
            return bad(format!("quant_bits {quant_bits}"));
        }
        let flags = u32_at(32);
        let inline_singletons = (flags & V2_FLAG_INLINE_SINGLETONS) != 0;
        let vocab = u32_at(36) as usize;
        let hot = u32_at(40) as usize;
        let bi_ctx = u32_at(44) as usize;
        let tri_ctx_cold = u32_at(48) as usize;
        let tri_ctx_hot = u32_at(52) as usize;

        if !(3..=INVALID_ID as usize).contains(&vocab) {
            return bad(format!("vocab {vocab}"));
        }
        if hot > vocab.min(4096) {
            return bad(format!("hot_limit {hot}"));
        }

        let mut sect = [0usize; V2_SECT_COUNT];
        for (i, slot) in sect.iter_mut().enumerate() {
            *slot = u64_at(64 + 8 * i) as usize;
        }
        let mut end = [0usize; V2_SECT_COUNT];
        for i in 0..V2_SECT_COUNT {
            end[i] = if i + 1 < V2_SECT_COUNT { sect[i + 1] } else { file_size };
            if sect[i] < HEADER_SIZE || sect[i] % ALIGN != 0 || sect[i] > end[i] || end[i] > file_size {
                return bad(format!("v2 section {i} start {} end {}", sect[i], end[i]));
            }
        }

        let check_len = |s: usize, want: usize| -> Result<(), LoadError> {
            let got = end[s] - sect[s];
            if !(want..want + ALIGN).contains(&got) {
                return Err(LoadError::BadHeader(format!(
                    "v2 section {s} length {got} inconsistent (need {want})"
                )));
            }
            Ok(())
        };

        // vocab_lookup = 64K BMP u16 LUT + u32 non_bmp_len + sorted (u32 cp, u32 id)
        let lookup_len = end[V2_S_VOCAB_LOOKUP] - sect[V2_S_VOCAB_LOOKUP];
        if lookup_len < 0x10000 * 2 + 4 {
            return bad(format!("v2 vocab_lookup too short ({lookup_len})"));
        }
        let non_bmp_len = u32_at(sect[V2_S_VOCAB_LOOKUP] + 0x10000 * 2) as usize;
        let need_lookup = (0x10000usize * 2 + 4)
            .checked_add(non_bmp_len.checked_mul(8).ok_or_else(|| {
                LoadError::BadHeader("non_bmp_len overflow".into())
            })?)
            .ok_or_else(|| LoadError::BadHeader("vocab_lookup overflow".into()))?;
        check_len(V2_S_VOCAB_LOOKUP, need_lookup)?;
        check_len(V2_S_VOCAB_DATA, vocab * 4)?;
        check_len(V2_S_QUANT_LUTS, 4 * 256 * 4)?;
        check_len(V2_S_UNI_LOGP, vocab * 4)?;
        check_len(V2_S_BI_INDEX, vocab * 4)?;
        if order >= 3 {
            check_len(V2_S_TRI_DIR, (vocab + 1) * 4)?;
            check_len(V2_S_HOT_TRI, hot * hot * 4)?;
            check_len(V2_S_TRI_KEYS, tri_ctx_cold * 2)?;
            check_len(V2_S_TRI_RECS, tri_ctx_cold * 4)?;
            let dir_end = u32_at(sect[V2_S_TRI_DIR] + vocab * 4) as usize;
            if dir_end != tri_ctx_cold {
                return bad(format!("v2 tri_dir[vocab] {dir_end} != tri_ctx_cold {tri_ctx_cold}"));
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
        if meta.contains(crate::user_ngram::USER_NGRAM_MARKER) {
            return bad("this is a Hime user n-gram model, not a whole-sentence model".into());
        }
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

        Ok(HngV2Char {
            data,
            order,
            quant_bits,
            inline_singletons,
            vocab,
            hot,
            bi_ctx,
            tri_ctx_cold,
            tri_ctx_hot,
            sect,
            hot_end: end[V2_S_TRI_ROWS_HOT],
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

    #[inline]
    fn char_id(&self, cp: u32) -> Option<u16> {
        let base = self.sect[V2_S_VOCAB_LOOKUP];
        if cp < 0x10000 {
            let v = self.u16(base + (cp as usize) * 2);
            (v != INVALID_ID).then_some(v)
        } else {
            let n = self.u32(base + 0x10000 * 2) as usize;
            let pairs = base + 0x10000 * 2 + 4;
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) >> 1;
                let k = self.u32(pairs + mid * 8);
                if k < cp {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if lo < n && self.u32(pairs + lo * 8) == cp {
                Some(self.u32(pairs + lo * 8 + 4) as u16)
            } else {
                None
            }
        }
    }

    #[inline]
    fn uni_logp_id(&self, id: u16) -> f64 {
        self.f32(self.sect[V2_S_UNI_LOGP] + (id as usize) * 4) as f64
    }

    #[inline]
    fn unigram_logp(&self, target_cp: u32) -> f64 {
        let id = self.char_id(target_cp).unwrap_or(ID_UNK);
        self.uni_logp_id(id)
    }

    #[inline]
    fn unigram(&self, target_cp: u32) -> f64 {
        self.unigram_logp(target_cp).exp()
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
    fn find_succ(&self, ids_base: usize, n: usize, target: u16) -> Option<usize> {
        if n <= 16 {
            for i in 0..n {
                let v = self.u16(ids_base + i * 2);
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
                if self.u16(ids_base + mid * 2) < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            (lo < n && self.u16(ids_base + lo * 2) == target).then_some(lo)
        }
    }

    /// Query one v2 row ref for `target`.
    /// Returns `Ok(logp)` on hit (short-circuit!) or `Err(bow)` on miss.
    #[inline]
    fn query_row(
        &self,
        refs: u32,
        hot_base: usize,
        cold_base: usize,
        target: u16,
        lp_lut: &[f32; 256],
        bow_lut: &[f32; 256],
    ) -> Result<f64, f64> {
        if refs == 0 {
            return Err(0.0);
        }
        if self.inline_singletons && (refs & 0x8000_0000) != 0 {
            let tid = ((refs >> 16) & 0x7FFF) as u16;
            if tid == target {
                let lp_code = ((refs >> 8) & 0xFF) as usize;
                return Ok(lp_lut[lp_code] as f64);
            } else {
                let bow_code = (refs & 0xFF) as usize;
                return Err(bow_lut[bow_code] as f64);
            }
        }
        let (is_hot, off) = if self.inline_singletons {
            ((refs & 0x4000_0000) != 0, ((refs & 0x3FFF_FFFF) - 1) as usize)
        } else {
            ((refs & 0x8000_0000) != 0, ((refs & 0x7FFF_FFFF) - 1) as usize)
        };
        let base = (if is_hot { hot_base } else { cold_base }) + off;
        let (n, bow, ids_base) = self.decode_row_header(base, bow_lut);
        let Some(idx) = self.find_succ(ids_base, n, target) else {
            return Err(bow);
        };
        let codes_base = ids_base + n * 2;
        let lp = if self.quant_bits == 8 {
            lp_lut[self.data[codes_base + idx] as usize] as f64
        } else {
            bf16_to_f64(self.u16(codes_base + idx * 2))
        };
        Ok(lp)
    }

    #[inline]
    fn trigram_refs(&self, a: u16, b: u16) -> u32 {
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
        let klow = self.u16(keys + lo * 2);
        let khigh = self.u16(keys + (hi - 1) * 2);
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
            if self.u16(keys + m * 2) < a {
                l = m + 1;
            } else {
                r = m;
            }
        }
        if l < hi && self.u16(keys + l * 2) == a {
            self.u32(self.sect[V2_S_TRI_RECS] + l * 4)
        } else {
            0
        }
    }

    /// Log-space backoff lookup: on a trigram hit, returns in 1 lookup with
    /// zero `ln()` calls.
    #[inline]
    fn logp(&self, prev2_cp: u32, prev1_cp: u32, target_cp: u32) -> f64 {
        let target = self.char_id(target_cp).unwrap_or(ID_UNK);
        let p2 = self.char_id(prev2_cp);
        let p1 = self.char_id(prev1_cp);

        let mut bow3 = 0.0f64;
        if self.order >= 3 {
            if let (Some(a), Some(b)) = (p2, p1) {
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
        if let Some(b) = p1 {
            if b != ID_BOS {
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

    fn has_observed_bigram(&self, prev_cp: u32, target_cp: u32) -> bool {
        let Some(pid) = self.char_id(prev_cp) else {
            return false;
        };
        if pid == ID_BOS {
            return false;
        }
        let target = self.char_id(target_cp).unwrap_or(ID_UNK);
        let refs = self.u32(self.sect[V2_S_BI_INDEX] + (pid as usize) * 4);
        self.query_row(
            refs,
            self.sect[V2_S_BI_ROWS_HOT],
            self.sect[V2_S_BI_ROWS_COLD],
            target,
            &self.bi_lp_lut,
            &self.bi_bow_lut,
        )
        .is_ok()
    }
}

/// Serializable snapshot of a loaded model's header and build fields, for
/// the preferences 模型 page (SPEC §6 `hime_model_status`).
#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    /// Format name the loader accepted ("HFNGMF v1").
    pub format: String,
    /// Header `version` field.
    pub header_version: u32,
    /// Model order (n); 3 = trigram.
    pub order: u8,
    /// Vocabulary size (ids incl. the reserved ones).
    pub vocab: usize,
    /// Hot-region id bound (dense trigram matrix size is this squared).
    pub hot_limit: usize,
    /// Bigram context rows.
    pub bi_rows: usize,
    /// Trigram context rows.
    pub tri_rows: usize,
    /// Successor code width in bits (8 = quantized, 16 = bf16).
    pub code_bits: u8,
    /// log2 probability range in octaves (8-bit quantization only).
    pub code_range_oct: u8,
    /// File size in bytes (declared and actual, validated equal at load).
    pub file_bytes: u64,
    /// The build identifier the header carries.
    pub build_id: String,
    /// The build metadata JSON the model carries (spec §9).
    pub meta: String,
}

/// Model path explicitly specified by the user (the preferences 模型 page,
/// through `hime_set_model_path`, SPEC §7.5). Process-global.
static MODEL_OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub(crate) fn model_override() -> Option<PathBuf> {
    MODEL_OVERRIDE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Set (`Some`) or clear (`None`) the user-specified model path. The
/// override is authoritative: while it is set, [`find_model_path`] offers no
/// fallback, so a moved or deleted file fails loudly instead of silently
/// selecting another model.
pub fn set_model_override(path: Option<PathBuf>) {
    *MODEL_OVERRIDE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = path;
}

/// Locate the whole-sentence model file. Shared by the engine, the CLI and the
/// tests so they agree on where the model lives. Search order:
///
/// 1. the panel override [`set_model_override`] — authoritative: returned
///    when readable, otherwise nothing is found (no fallback candidates);
/// 2. `HIME_SENTENCE_MODEL` — the explicit override for tests and for a shell
///    that ships its own model;
/// 3. the user data folder `~/.config/hime/sentence-ngram.hng2`, then
///    `sentence-ngram.hng` (macOS; see [`crate::paths`]) — preferring v2 when
///    installed alongside v1;
/// 4. the repository `data/sentence-ngram.hng2`, then `data/sentence-ngram.hng`;
/// 5. `data/sentence-ngram.hng2`, then `data/sentence-ngram.hng` relative to
///    the current directory.
#[must_use]
pub fn find_model_path() -> Option<PathBuf> {
    if let Some(path) = model_override() {
        return path.is_file().then_some(path);
    }
    if let Some(path) = std::env::var_os("HIME_SENTENCE_MODEL") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = crate::paths::model_v2_path() {
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = crate::paths::model_path() {
        if path.is_file() {
            return Some(path);
        }
    }
    for name in [crate::paths::MODEL_V2_FILE_NAME, crate::paths::MODEL_FILE_NAME] {
        let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data")).join(name);
        if repo.is_file() {
            return Some(repo);
        }
    }
    for name in [crate::paths::MODEL_V2_FILE_NAME, crate::paths::MODEL_FILE_NAME] {
        let relative = PathBuf::from("data").join(name);
        if relative.is_file() {
            return Some(relative);
        }
    }
    None
}

/// Everything the preferences 模型 page shows about the model file
/// (`hime_model_status`, SPEC §6). Purely observational: it resolves and
/// validates a file without installing an engine.
#[derive(Debug, Serialize)]
pub struct ModelProbe {
    /// The panel override in effect ([`set_model_override`]), if set.
    pub override_path: Option<String>,
    /// `<data>/sentence-ngram.hng`, when the data folder resolves
    /// ([`crate::paths::model_path`]).
    pub default_path: Option<String>,
    /// The file that was validated: the engine's loaded file when given,
    /// otherwise whatever [`find_model_path`] resolves today.
    pub path: Option<String>,
    /// Why no model is usable: the load failure, or "nothing found".
    pub error: Option<String>,
    /// File modification time as Unix seconds, when the file is stat-able.
    pub modified_secs: Option<i64>,
    /// Header diagnostics; present exactly when the file loaded.
    pub info: Option<ModelInfo>,
}

/// Lexical path normalization for display: `.` segments drop and `..`
/// cancels the preceding named segment. Symlinks stay untouched (unlike
/// `canonicalize`), so an override through a symlink keeps showing the
/// path the user chose.
fn normalized_display(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::path::Component;
    let mut parts: Vec<OsString> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(last)
                    if last != ".."
                        && Path::new(&last).components().next().is_some_and(|c| matches!(c, Component::Normal(_))) =>
                {
                    parts.pop();
                }
                _ => parts.push(OsString::from("..")),
            },
            other => parts.push(other.as_os_str().to_os_string()),
        }
    }
    parts.iter().collect()
}

/// Display form of a model path (normalized, lossy UTF-8).
pub(crate) fn path_string(path: &Path) -> String {
    normalized_display(path).to_string_lossy().into_owned()
}

fn modified_secs_of(path: &Path) -> Option<i64> {
    let when = std::fs::metadata(path).ok().and_then(|m| m.modified().ok())?;
    match when.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => Some(d.as_secs() as i64),
        Err(e) => Some(-(e.duration().as_secs() as i64)),
    }
}

/// Resolve (or re-validate `loaded_path`) and load the model for display.
/// A failed load keeps the `path` and reports the reason in `error`; with
/// no file at all only the search paths are reported.
#[must_use]
pub fn probe_model(loaded_path: Option<&Path>) -> ModelProbe {
    let override_path = model_override();
    let (path, error, info, modified_secs) = match loaded_path.map(PathBuf::from).or_else(find_model_path) {
        None => {
            let why = match override_path.as_deref() {
                Some(bad) => format!("override model path {} is not a readable file", path_string(bad)),
                None => "no .hng model file found (searched the override path, \
                         HIME_SENTENCE_MODEL, the user data folder and the bundled data)"
                    .to_string(),
            };
            (None, Some(why), None, None)
        }
        Some(path) => {
            let modified = modified_secs_of(&path);
            let shown = path_string(&path);
            match NgramModel::load(&path) {
                Ok(model) => (Some(shown), None, Some(model.info()), modified),
                Err(e) => (Some(shown), Some(e.to_string()), None, modified),
            }
        }
    };
    ModelProbe {
        override_path: override_path.as_deref().map(path_string),
        default_path: crate::paths::model_v2_path()
            .filter(|p| p.is_file())
            .or_else(|| crate::paths::model_path().filter(|p| p.is_file()))
            .or_else(crate::paths::model_v2_path)
            .map(|p| path_string(&p)),
        path,
        error,
        modified_secs,
        info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Probe every prediction of a sentence the way `verify_hng.py` does:
    /// `BOS BOS … EOS`, returning one logP per predicted character (EOS last).
    fn probe(model: &NgramModel, sentence: &str) -> Vec<f64> {
        let mut out = Vec::new();
        let mut prev2 = CP_BOS;
        let mut prev1 = CP_BOS;
        for ch in sentence.chars().chain(std::iter::once('\u{0003}')) {
            let target = if ch == '\u{0003}' { CP_EOS } else { ch as u32 };
            out.push(model.logp(prev2, prev1, target));
            prev2 = prev1;
            prev1 = target;
        }
        out
    }

    fn load_real_model() -> Option<NgramModel> {
        // Hold the shared env/override lock so concurrent path/override tests
        // cannot redirect discovery while this test reads the real model.
        let _override_guard = crate::paths::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = find_model_path()?;
        match NgramModel::load(&path) {
            Ok(model) => Some(model),
            Err(e) => {
                eprintln!("ngram test: {path:?} failed to load: {e}");
                None
            }
        }
        .or_else(|| {
            eprintln!("ngram test: skipped (no model at {path:?})");
            None
        })
    }

    fn is_legacy_shipped_model(model: &NgramModel) -> bool {
        model.format_version() == 1
            && model.build_id() == "hng_train"
            && model.file_bytes() == 552_667_712
    }

    #[test]
    fn header_fields_match_the_shipped_model() {
        let Some(model) = load_real_model() else { return };
        assert!(model.vocab() >= 3);
        assert!(model.code_bits() == 8 || model.code_bits() == 16);
        assert!(model.bi_rows() > 0);
        assert!(model.file_bytes() > HEADER_SIZE as u64);
        assert!(model.meta().contains("HFNGMF"));
        if is_legacy_shipped_model(&model) {
            assert_eq!(model.vocab(), 20003);
            assert_eq!(model.hot_limit(), 1024);
            assert_eq!(model.code_bits(), 8);
            assert_eq!(model.bi_rows(), 19366);
            assert_eq!(model.tri_rows(), 7618013);
            assert_eq!(model.file_bytes(), 552667712);
            assert_eq!(model.build_id(), "hng_train");
            assert!(model.meta().contains("HFNGMF v1"));
        }
    }

    /// The `logp` for every trigram must match the reference `verify_hng.py --probe`
    /// to the reported 4 decimals on the legacy `hng_train` artifact, and produce
    /// well-formed negative finite log-probabilities on any installed model.
    #[test]
    fn trigram_logp_matches_the_python_oracle() {
        let Some(model) = load_real_model() else { return };
        let cases: [(&str, &[f64]); 3] = [
            ("今天天气很好", &[
                -6.0542, -0.9477, -6.0328, -3.2982, -4.1964, -1.8805, -0.8388,
            ]),
            ("中华人民共和国", &[
                -4.8135, -3.0739, -1.2008, -0.4506, -2.5429, -0.0644, -0.1158, -3.2838,
            ]),
            ("我们的", &[-3.9667, -1.2857, -2.1029, -3.6074]),
        ];
        for (sentence, expected) in cases {
            let got = probe(&model, sentence);
            assert_eq!(got.len(), expected.len(), "prediction count for {sentence}");
            for &have in &got {
                assert!(have.is_finite() && have <= 0.0, "{sentence}: bad logp {have}");
            }
            if is_legacy_shipped_model(&model) {
                for (i, (&want, &have)) in expected.iter().zip(&got).enumerate() {
                    assert!(
                        (want - have).abs() < 2e-3,
                        "{sentence} prediction {i}: oracle {want}, rust {have}"
                    );
                }
            }
        }
    }

    /// bf16 storage plus the oracle's 4-significant-figure display bound the
    /// agreement to roughly a part per hundred, so compare relatively.
    fn close_rel(got: f64, want: f64) -> bool {
        (got - want).abs() <= want.abs() * 0.02 + 1e-12
    }

    #[test]
    fn unigram_matches_the_python_oracle() {
        let Some(model) = load_real_model() else { return };
        assert!(model.unigram('今' as u32) > 0.0);
        assert!(model.unigram(CP_EOS) > model.unigram(0x10_FFFF));
        // Any unmapped code point returns the identical UNK probability, exactly.
        assert_eq!(model.unigram('\u{2014}' as u32), model.unigram(0x10_FFFF));
        if is_legacy_shipped_model(&model) {
            // 今 → 6.561e-04, EOS → 1.079e-01 (verify_hng probe p1 column).
            assert!(close_rel(model.unigram('今' as u32), 6.561e-4));
            assert!(close_rel(model.unigram(CP_EOS), 1.079e-1));
            // An out-of-vocabulary code point falls back to the UNK bucket, which
            // is exactly `uni[0]` — the '—' probe's p1 of 1.965e-10.
            assert!(close_rel(model.unigram('—' as u32), 1.965e-10));
        }
    }

    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn load_bytes(bytes: &[u8]) -> Result<NgramModel, LoadError> {
        use std::io::Write;
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!("hime-hng-test-{}-{}.hng", std::process::id(), id));
        {
            let mut f = std::fs::File::create(&path).expect("temp file");
            f.write_all(bytes).expect("write temp");
        }
        let result = NgramModel::load(&path);
        let _ = std::fs::remove_file(&path);
        result
    }

    #[test]
    fn rejects_short_or_foreign_files() {
        assert!(matches!(load_bytes(b"tiny").unwrap_err(), LoadError::NotHng));
        // Right length, wrong magic — e.g. an old TCSKNM02 export.
        let foreign = vec![0u8; HEADER_SIZE];
        assert!(matches!(load_bytes(&foreign).unwrap_err(), LoadError::NotHng));
    }

    #[test]
    fn rejects_size_mismatch_after_a_valid_magic() {
        let mut buf = vec![0u8; HEADER_SIZE];
        buf[0..8].copy_from_slice(MAGIC);
        buf[8..12].copy_from_slice(&1u32.to_le_bytes()); // version
        buf[12..16].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes()); // header_size
        buf[16..24].copy_from_slice(&999_999u64.to_le_bytes()); // file_size (wrong)
        assert!(matches!(load_bytes(&buf).unwrap_err(), LoadError::BadHeader(_)));
    }

    /// Set the model override for the duration of `body`, then restore it.
    fn with_override<T>(path: Option<PathBuf>, body: impl FnOnce() -> T) -> T {
        let guard = crate::paths::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let saved = model_override();
        set_model_override(path);
        let result = body();
        set_model_override(saved);
        drop(guard);
        result
    }

    fn scratch_file(tag: &str, bytes: &[u8]) -> PathBuf {
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hime-ngram-override-{}-{}-{}.hng",
            std::process::id(),
            tag,
            id
        ));
        std::fs::write(&path, bytes).expect("write scratch model");
        path
    }

    #[test]
    fn model_override_is_authoritative_over_discovery() {
        let present = scratch_file("present", b"not a model, a path target");
        let absent = present.with_file_name("absent-override.hng");
        with_override(Some(present.clone()), || {
            assert_eq!(
                find_model_path().as_deref(),
                Some(present.as_path()),
                "the override is returned verbatim, whatever else exists"
            );
        });
        with_override(Some(absent), || {
            assert!(
                find_model_path().is_none(),
                "a missing override blocks the fallback candidates instead of silently falling back"
            );
        });
        with_override(None, || {
            let _ = std::fs::remove_file(&present);
        });
    }

    #[test]
    fn probe_reports_a_foreign_file_as_a_load_error() {
        let foreign = scratch_file("probe", b"tiny junk file");
        let probe = with_override(None, || probe_model(Some(&foreign)));
        assert_eq!(probe.path.as_deref(), Some(foreign.to_string_lossy().as_ref()));
        assert!(probe.error.as_deref().is_some_and(|e| e.contains("HFNGMF")), "got {:?}", probe.error);
        assert!(probe.info.is_none(), "a rejected file carries no header info");
        assert!(probe.modified_secs.is_some(), "a stat-able file reports its mtime");
        let _ = std::fs::remove_file(&foreign);
    }

    #[test]
    fn probe_of_the_shipped_model_reports_the_header_fields() {
        let _guard = crate::paths::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(resolved) = find_model_path() else {
            eprintln!("probe test: skipped (no model to probe)");
            return;
        };
        let probe = probe_model(None);
        assert!(probe.error.is_none(), "the shipped model must probe clean: {:?}", probe.error);
        assert_eq!(
            probe.path.as_deref(),
            Some(normalized_display(&resolved).to_string_lossy().as_ref())
        );
        assert!(probe.modified_secs.is_some());
        let info = probe.info.clone().expect("a clean probe carries header info");
        assert!(info.format == "HFNGMF v1" || info.format == "HFNGMF v2");
        assert!(info.header_version == 1 || info.header_version == 2);
        assert!(info.order == 2 || info.order == 3);
        assert!(info.vocab >= 3);
        if info.header_version == 1 && info.build_id == "hng_train" && info.file_bytes == 552_667_712 {
            assert_eq!(info.format, "HFNGMF v1");
            assert_eq!(info.order, 3);
            assert_eq!(info.vocab, 20003);
            assert_eq!(info.hot_limit, 1024);
            assert_eq!(info.code_bits, 8);
        }
        // The probe is what hime-ffi serializes; it must stay JSON-shaped.
        let json = serde_json::to_string(&probe).expect("probe serializes");
        assert!(json.contains("\"tri_rows\""));
    }

    /// Regression test for the linear-interpolation overshoot drop bug in cold
    /// trigram buckets (where sparse high-id keys caused the probe to overshoot
    /// and return `None` for stored keys).
    #[test]
    fn bucket_search_finds_every_cold_key_including_skewed_buckets() {
        // 1. Standalone synthetic image with a heavily skewed bucket where
        //    linear interpolation overshoots keys 3015 and 3486 inside [1..12631].
        let vocab = 13_000usize;
        let hot = 3usize;
        let skewed_keys: [u16; 6] = [1, 50, 3015, 3486, 12000, 12631];
        let tri_ctx = skewed_keys.len();
        let align64 = |n: usize| (n + 63) & !63;
        let lens = [
            0x10000 * 2,          // cpmap
            vocab * 2,            // uni
            vocab * 4,            // bi_index
            (vocab + 1) * 4,      // tri_dir
            hot * hot * 4,        // hot_tri
            0,                    // bi_rows_hot
            0,                    // tri_rows_hot
            0,                    // bi_rows_cold
            tri_ctx * 2,          // tri_keys
            tri_ctx * 4,          // tri_recs
            0,                    // tri_rows_cold
            0,                    // meta
            vocab * 4,            // vocab_cp
        ];
        let mut sect = [0usize; SECT_COUNT];
        let mut cur = HEADER_SIZE;
        for i in 0..SECT_COUNT {
            sect[i] = cur;
            cur = align64(cur + lens[i]);
        }
        let mut img = vec![0u8; cur];
        img[0..8].copy_from_slice(MAGIC);
        img[8..12].copy_from_slice(&1u32.to_le_bytes());
        img[12..16].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
        img[16..24].copy_from_slice(&(cur as u64).to_le_bytes());
        img[24..28].copy_from_slice(&(ALIGN as u32).to_le_bytes());
        img[32..36].copy_from_slice(&(vocab as u32).to_le_bytes());
        img[36..40].copy_from_slice(&(hot as u32).to_le_bytes());
        img[44..48].copy_from_slice(&(tri_ctx as u32).to_le_bytes());
        img[48] = 3;
        img[49] = 16;
        img[52..54].copy_from_slice(&ID_BOS.to_le_bytes());
        img[54..56].copy_from_slice(&2u16.to_le_bytes());
        for (i, &off) in sect.iter().enumerate() {
            img[56 + 8 * i..64 + 8 * i].copy_from_slice(&(off as u64).to_le_bytes());
        }
        img[160..168].copy_from_slice(&(sect[S_TRI_ROWS_HOT] as u64).to_le_bytes());
        for (i, &k) in skewed_keys.iter().enumerate() {
            img[sect[S_TRI_KEYS] + i * 2..sect[S_TRI_KEYS] + i * 2 + 2]
                .copy_from_slice(&k.to_le_bytes());
        }
        // Place all keys in bucket b = 4117.
        for b in 4118..=vocab {
            img[sect[S_TRI_DIR] + b * 4..sect[S_TRI_DIR] + b * 4 + 4]
                .copy_from_slice(&(tri_ctx as u32).to_le_bytes());
        }

        let synth = load_bytes(&img).expect("load synthetic skewed hng");
        let NgramModelInner::V1(v1_synth) = &synth.inner else {
            panic!("expected V1 synthetic model");
        };
        for (idx, &k) in skewed_keys.iter().enumerate() {
            assert_eq!(
                v1_synth.bucket_search(0, tri_ctx, k),
                Some(idx),
                "skewed cold key {k} must be found at index {idx}"
            );
        }
        assert_eq!(v1_synth.bucket_search(0, tri_ctx, 0), None);
        assert_eq!(v1_synth.bucket_search(0, tri_ctx, 3016), None);
        assert_eq!(v1_synth.bucket_search(0, tri_ctx, 12632), None);

        // 2. When a v1 model is present, sample cold keys across every bucket.
        if let Some(model) = load_real_model() {
            if let NgramModelInner::V1(v1) = &model.inner {
                for b in 0..v1.vocab {
                    let lo = v1.u32(v1.sect[S_TRI_DIR] + b * 4) as usize;
                    let hi = v1.u32(v1.sect[S_TRI_DIR] + (b + 1) * 4) as usize;
                    if lo == hi {
                        continue;
                    }
                    let step = ((hi - lo) / 16).max(1);
                    for idx in (lo..hi).step_by(step) {
                        let a = v1.u16(v1.sect[S_TRI_KEYS] + idx * 2);
                        assert_eq!(
                            v1.bucket_search(lo, hi, a),
                            Some(idx),
                            "shipped cold key (prev1={b}, prev2={a}) missed in [{lo}..{hi})"
                        );
                    }
                }
            }
        }
    }

    /// Build a minimal valid HFNGMF v2 char image in memory exercising:
    /// - 8-bit quantization LUTs
    /// - inline singleton rows + multi-entry compact rows
    /// - hot×hot dense trigram lookup + cold bucket binary search
    /// - non-BMP Unicode code point (`𠀀` = U+20000)
    /// - full backoff chain (`tri hit`, `bow3 + bi hit`, `bow3 + bow2 + uni`)
    fn build_synthetic_hng2(unit_kind: u8) -> Vec<u8> {
        let align64 = |n: usize| (n + 63) & !63;
        // Vocab: 0=UNK, 1=BOS, 2=EOS, 3='你', 4='好', 5='吗', 6='𠀀' (U+20000)
        let vocab_cps: [u32; 7] = [0, CP_BOS, CP_EOS, '你' as u32, '好' as u32, '吗' as u32, 0x20000];
        let vocab = vocab_cps.len();
        let hot = 5usize; // ids 0..5 are hot; ids 5 ('吗') and 6 ('𠀀') are cold

        // Lookup section: 64K BMP u16 LUT + u32 non_bmp_len + sorted (cp, id)
        let mut cpmap = vec![INVALID_ID; 0x10000];
        cpmap[CP_BOS as usize] = 1;
        cpmap[CP_EOS as usize] = 2;
        cpmap['你' as usize] = 3;
        cpmap['好' as usize] = 4;
        cpmap['吗' as usize] = 5;
        let mut vocab_lookup = Vec::with_capacity(0x10000 * 2 + 4 + 8);
        for v in cpmap {
            vocab_lookup.extend_from_slice(&v.to_le_bytes());
        }
        vocab_lookup.extend_from_slice(&1u32.to_le_bytes()); // 1 non-BMP char
        vocab_lookup.extend_from_slice(&0x20000u32.to_le_bytes());
        vocab_lookup.extend_from_slice(&6u32.to_le_bytes());

        let mut vocab_data = Vec::with_capacity(vocab * 4);
        for cp in vocab_cps {
            vocab_data.extend_from_slice(&cp.to_le_bytes());
        }

        // LUTs: linear -0.0..-10.0 so code q maps to -q/25.5.
        let mut luts = Vec::with_capacity(4 * 256 * 4);
        for _ in 0..4 {
            for q in 0..256 {
                let val = -(q as f32) * (10.0 / 255.0);
                luts.extend_from_slice(&val.to_le_bytes());
            }
        }
        let lut_val = |q: u8| -> f64 { -(q as f32 * (10.0 / 255.0)) as f64 };
        let _ = lut_val;

        let uni_logp: [f32; 7] = [-12.0, -5.0, -2.0, -3.0, -3.5, -4.0, -6.0];
        let mut uni_bytes = Vec::with_capacity(vocab * 4);
        for v in uni_logp {
            uni_bytes.extend_from_slice(&v.to_le_bytes());
        }

        // Bigram rows:
        // - prev1 = 3 ('你', hot): 2 successors [4 ('好') -> lp code 20, 6 ('𠀀') -> lp code 50], bow code 30
        // - prev1 = 5 ('吗', cold): inline singleton [2 (EOS) -> lp code 10], bow code 15
        let mut bi_rows_hot = Vec::new();
        let bi_ref_3: u32 = (bi_rows_hot.len() as u32 + 1) | 0x4000_0000;
        bi_rows_hot.push(2u8); // n = 2
        bi_rows_hot.push(30u8); // bow code 30
        bi_rows_hot.extend_from_slice(&4u16.to_le_bytes());
        bi_rows_hot.extend_from_slice(&6u16.to_le_bytes());
        bi_rows_hot.push(20u8); // lp('好'|'你')
        bi_rows_hot.push(50u8); // lp('𠀀'|'你')

        let bi_ref_5: u32 = 0x8000_0000 | (2u32 << 16) | (10u32 << 8) | 15u32;

        let mut bi_index = vec![0u32; vocab];
        bi_index[3] = bi_ref_3;
        bi_index[5] = bi_ref_5;

        // Trigram rows:
        // - hot context (3='你', 4='好'): inline singleton [5 ('吗') -> lp code 5], bow code 25
        // - cold context (4='好', 5='吗'): multi-row [2 (EOS) -> lp code 8, 3 ('你') -> lp code 40], bow code 12
        let mut hot_tri = vec![0u32; hot * hot];
        hot_tri[4 * hot + 3] = 0x8000_0000 | (5u32 << 16) | (5u32 << 8) | 25u32;

        let mut tri_rows_cold = Vec::new();
        let cold_tri_ref: u32 = tri_rows_cold.len() as u32 + 1; // cold bit 0
        tri_rows_cold.push(2u8); // n = 2
        tri_rows_cold.push(12u8); // bow code 12
        tri_rows_cold.extend_from_slice(&2u16.to_le_bytes());
        tri_rows_cold.extend_from_slice(&3u16.to_le_bytes());
        tri_rows_cold.push(8u8); // lp(EOS | '好','吗')
        tri_rows_cold.push(40u8); // lp('你' | '好','吗')

        let mut tri_dir = vec![0u32; vocab + 1];
        for b in 6..=vocab {
            tri_dir[b] = 1; // bucket b=5 ('吗') has 1 entry: key prev2=4 ('好')
        }
        let tri_keys = 4u16.to_le_bytes().to_vec();
        let tri_recs = vec![cold_tri_ref];
        let meta = br#"{"format":"HFNGMF v2","unit":"char","order":3}"#;

        let raw_lens: [usize; V2_SECT_COUNT] = [
            vocab_lookup.len(),
            vocab_data.len(),
            luts.len(),
            uni_bytes.len(),
            bi_index.len() * 4,
            tri_dir.len() * 4,
            hot_tri.len() * 4,
            bi_rows_hot.len(),
            0, // tri_rows_hot
            0, // bi_rows_cold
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
        img[28] = unit_kind;
        img[29] = 3; // order
        img[30] = 2; // id_width
        img[31] = 8; // quant_bits
        img[32..36].copy_from_slice(&(V2_FLAG_INLINE_SINGLETONS | 2).to_le_bytes());
        img[36..40].copy_from_slice(&(vocab as u32).to_le_bytes());
        img[40..44].copy_from_slice(&(hot as u32).to_le_bytes());
        img[44..48].copy_from_slice(&2u32.to_le_bytes()); // bi_ctx
        img[48..52].copy_from_slice(&1u32.to_le_bytes()); // tri_ctx_cold
        img[52..56].copy_from_slice(&1u32.to_le_bytes()); // tri_ctx_hot
        for (i, &off) in sect.iter().enumerate() {
            img[64 + 8 * i..72 + 8 * i].copy_from_slice(&(off as u64).to_le_bytes());
        }
        img[176..184].copy_from_slice(&(meta.len() as u64).to_le_bytes());
        img[224..233].copy_from_slice(b"hng_forge");

        let copy_at = |buf: &mut [u8], s: usize, src: &[u8]| {
            buf[sect[s]..sect[s] + src.len()].copy_from_slice(src);
        };
        copy_at(&mut img, V2_S_VOCAB_LOOKUP, &vocab_lookup);
        copy_at(&mut img, V2_S_VOCAB_DATA, &vocab_data);
        copy_at(&mut img, V2_S_QUANT_LUTS, &luts);
        copy_at(&mut img, V2_S_UNI_LOGP, &uni_bytes);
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
        copy_at(&mut img, V2_S_BI_ROWS_HOT, &bi_rows_hot);
        copy_at(&mut img, V2_S_TRI_KEYS, &tri_keys);
        img[sect[V2_S_TRI_RECS]..sect[V2_S_TRI_RECS] + 4]
            .copy_from_slice(&tri_recs[0].to_le_bytes());
        copy_at(&mut img, V2_S_TRI_ROWS_COLD, &tri_rows_cold);
        copy_at(&mut img, V2_S_META, meta);
        img
    }

    #[test]
    fn loads_and_scores_hfngmf_v2_char_model() {
        let bytes = build_synthetic_hng2(V2_UNIT_CHAR);
        let model = load_bytes(&bytes).expect("valid synthetic .hng2 loads");
        let lut = |q: u8| -(q as f32 * (10.0 / 255.0)) as f64;

        let info = model.info();
        assert_eq!(info.format, "HFNGMF v2");
        assert_eq!(info.header_version, 2);
        assert_eq!(info.order, 3);
        assert_eq!(info.vocab, 7);
        assert_eq!(info.bi_rows, 2);
        assert_eq!(info.tri_rows, 2);
        assert_eq!(info.build_id, "hng_forge");

        // 1. Hot inline-singleton trigram HIT: P('吗' | '你','好') -> lp code 5.
        let lp_tri_hot = model.logp('你' as u32, '好' as u32, '吗' as u32);
        assert!((lp_tri_hot - lut(5)).abs() < 1e-6, "got {lp_tri_hot}");

        // 2. Cold multi-entry trigram HIT: P(EOS | '好','吗') -> lp code 8.
        let lp_tri_cold = model.logp('好' as u32, '吗' as u32, CP_EOS);
        assert!((lp_tri_cold - lut(8)).abs() < 1e-6, "got {lp_tri_cold}");

        // 3. Trigram miss -> bow3 + Bigram HIT (non-BMP target '𠀀' = 0x20000):
        //    ('吗', '你') has no trigram row (bow3=0); bi('你'->'𠀀') = lp code 50.
        let lp_non_bmp = model.logp('吗' as u32, '你' as u32, 0x20000);
        assert!((lp_non_bmp - lut(50)).abs() < 1e-6, "got {lp_non_bmp}");

        // 4. Cold trigram miss with bow3 + inline-singleton bigram miss with bow2 + unigram:
        //    ('好','吗') -> '好' misses tri (bow3=lut(12)) and misses bi('吗') (bow2=lut(15)) + uni('好'=-3.5).
        let lp_backoff = model.logp('好' as u32, '吗' as u32, '好' as u32);
        let want_backoff = lut(12) + lut(15) + (-3.5f32 as f64);
        assert!((lp_backoff - want_backoff).abs() < 1e-5, "got {lp_backoff}, want {want_backoff}");

        // 5. Unigram linear prob & has_observed_bigram.
        assert!((model.unigram('你' as u32) - (-3.0f64).exp()).abs() < 1e-6);
        assert!((model.unigram(0x20000) - (-6.0f64).exp()).abs() < 1e-6);
        assert!(model.has_observed_bigram('你' as u32, '好' as u32));
        assert!(model.has_observed_bigram('你' as u32, 0x20000));
        assert!(model.has_observed_bigram('吗' as u32, CP_EOS));
        assert!(!model.has_observed_bigram('好' as u32, '吗' as u32));
    }

    #[test]
    fn rejects_word_v2_model_as_char_ngram() {
        let word_bytes = build_synthetic_hng2(V2_UNIT_WORD);
        let err = load_bytes(&word_bytes).unwrap_err();
        assert!(
            matches!(err, LoadError::BadHeader(ref msg) if msg.contains("word-level")),
            "expected BadHeader rejecting word-level .hwng, got {err:?}"
        );
    }

    #[test]
    fn find_model_path_prefers_hng2_over_hng_in_data_dir() {
        let _guard = crate::paths::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let saved_override = model_override();
        let saved_env = std::env::var_os("HIME_SENTENCE_MODEL");
        let saved_cfg = crate::paths::config_dir_override();
        set_model_override(None);
        std::env::remove_var("HIME_SENTENCE_MODEL");

        let dir = std::env::temp_dir().join(format!(
            "hime-hng2-discover-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        crate::paths::set_config_dir_override(Some(dir.clone()));

        let v1 = dir.join(crate::paths::MODEL_FILE_NAME);
        let v2 = dir.join(crate::paths::MODEL_V2_FILE_NAME);
        std::fs::write(&v1, b"placeholder v1").unwrap();
        assert_eq!(find_model_path().as_deref(), Some(v1.as_path()));

        std::fs::write(&v2, b"placeholder v2").unwrap();
        assert_eq!(find_model_path().as_deref(), Some(v2.as_path()));

        crate::paths::set_config_dir_override(saved_cfg);
        set_model_override(saved_override);
        if let Some(val) = saved_env {
            std::env::set_var("HIME_SENTENCE_MODEL", val);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

