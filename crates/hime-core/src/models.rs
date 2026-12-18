//! Official whole-sentence model catalog, local status inspection, and offline
//! import / removal helpers (SPEC §5.2, §7.1, §7.5).
//!
//! `hime-core` remains strictly synchronous and network-free: this module owns
//! the canonical ModelScope repository metadata, binary header validation
//! (`.hng` HFNGMF v1, `.hng2`/`.hwng` HFNGMF v2, and `.h4d` HMD4G02), atomic
//! placement into the user data directory (`<data-dir>/sentence-ngram.hng2`,
//! `<data-dir>/sentence-delta4.h4d`, and `<data-dir>/word-ngram.hwng`), and
//! status reporting. Platform shells (macOS Swift, Android Kotlin) read
//! [`models_status`] over FFI to drive first-use prompts, online downloads,
//! and offline imports from a single source of truth.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::delta4::{self, Delta4};
use crate::ngram::{self, NgramModel};
use crate::paths::{
    config_dir, delta4_path, ensure_config_layout, model_path, model_v2_path, word_lm_path,
    DELTA4_FILE_NAME, MODEL_FILE_NAME, MODEL_V2_FILE_NAME, WORD_LM_FILE_NAME,
};
use crate::word_lm::{self, WordNgramModel};

/// Official ModelScope repository hosting Hime's whole-sentence models.
pub const MODELSCOPE_REPO_URL: &str =
    "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram";

/// Direct download base URL on ModelScope (branch `master`).
pub const MODELSCOPE_RESOLVE_BASE: &str =
    "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master";

/// Stable catalog identifier for `sentence-ngram.hng2` (legacy `.hng` also accepted).
pub const ASSET_ID_NGRAM: &str = "sentence_ngram";

/// Stable catalog identifier for `sentence-delta4.h4d`.
pub const ASSET_ID_DELTA4: &str = "sentence_delta4";

/// Stable catalog identifier for `word-ngram.hwng`.
pub const ASSET_ID_WORD_LM: &str = "word_ngram";

/// Recognized downloadable/importable model asset kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelKind {
    SentenceNgram,
    SentenceDelta4,
    WordNgram,
}

impl ModelKind {
    /// Stable string identifier exposed across FFI JSON.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            ModelKind::SentenceNgram => ASSET_ID_NGRAM,
            ModelKind::SentenceDelta4 => ASSET_ID_DELTA4,
            ModelKind::WordNgram => ASSET_ID_WORD_LM,
        }
    }

    /// Canonical filename inside `<user-data-dir>`.
    #[must_use]
    pub const fn file_name(self) -> &'static str {
        match self {
            ModelKind::SentenceNgram => MODEL_V2_FILE_NAME,
            ModelKind::SentenceDelta4 => DELTA4_FILE_NAME,
            ModelKind::WordNgram => WORD_LM_FILE_NAME,
        }
    }

    /// Parse a model identifier (`"sentence_ngram"`, `"sentence_delta4"`, or `"word_ngram"`).
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            ASSET_ID_NGRAM => Some(ModelKind::SentenceNgram),
            ASSET_ID_DELTA4 => Some(ModelKind::SentenceDelta4),
            ASSET_ID_WORD_LM => Some(ModelKind::WordNgram),
            _ => None,
        }
    }
}

/// Static specification of one official model asset on ModelScope.
#[derive(Debug, Clone, Copy)]
pub struct ModelAssetSpec {
    pub kind: ModelKind,
    pub id: &'static str,
    pub name: &'static str,
    pub file_name: &'static str,
    pub description: &'static str,
    pub download_url: &'static str,
    /// Reference byte size on ModelScope (used for UI estimates & fallback when
    /// HTTP `Content-Length` is omitted).
    pub expected_bytes: u64,
    /// Reference SHA-256 digest of the published ModelScope LFS object.
    pub sha256: &'static str,
    /// Required for whole-sentence decoding (`.hng` is core; `.h4d` enhances
    /// reranking and is included in "download all models").
    pub required: bool,
}

/// Canonical catalog of all downloadable Hime model files on ModelScope.
pub const MODEL_CATALOG: &[ModelAssetSpec] = &[
    ModelAssetSpec {
        kind: ModelKind::SentenceNgram,
        id: ASSET_ID_NGRAM,
        name: "字级 3-gram 整句模型",
        file_name: MODEL_V2_FILE_NAME,
        description: "全拼、双拼与琉璃整句解码核心字级语言模型（HFNGMF v2，兼容 .hng）",
        download_url: "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-ngram.hng2",
        expected_bytes: 232_763_648,
        sha256: "3a56beeb44a5ae5e257c539723851c723204b43400638a321234216fc597e00a",
        required: true,
    },
    ModelAssetSpec {
        kind: ModelKind::SentenceDelta4,
        id: ASSET_ID_DELTA4,
        name: "字符 4-gram 重排增量表",
        file_name: DELTA4_FILE_NAME,
        description: "提升整句同音词消歧精度的字级 4-gram 增量重排模型（HMD4G02）",
        download_url: "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/sentence-delta4.h4d",
        expected_bytes: 89_181_240,
        sha256: "51b467fc76065a3dbe820447d7b55f5336adc389ec642f32c7948ebf0951a46f",
        required: false,
    },
    ModelAssetSpec {
        kind: ModelKind::WordNgram,
        id: ASSET_ID_WORD_LM,
        name: "词级 3-gram 语言模型",
        file_name: WORD_LM_FILE_NAME,
        description: "与字级模型联合解码与重排，提升全拼、双拼及整句词语搭配精度（HFNGMF v2）",
        download_url: "https://www.modelscope.cn/models/hertzovo/hime-sentence-ngram/resolve/master/word-ngram.hwng",
        expected_bytes: 112_827_904,
        sha256: "33c445f31005f82b070431b05c08f043c25e115499876d71843ba71d7a49a694",
        required: false,
    },
];

/// On-disk inspection snapshot for one catalog asset.
#[derive(Debug, Clone, Serialize)]
pub struct ModelAssetStatus {
    pub id: &'static str,
    pub name: &'static str,
    pub file_name: &'static str,
    pub description: &'static str,
    pub download_url: &'static str,
    pub expected_bytes: u64,
    pub sha256: &'static str,
    pub required: bool,
    /// Canonical destination inside the user data directory (`<data-dir>/<file>`).
    pub target_path: Option<String>,
    /// Actual file currently discovered by the engine, if any.
    pub installed_path: Option<String>,
    /// Whether `<data-dir>/<file>` exists on disk.
    pub in_data_dir: bool,
    /// True only when a readable, header-valid model file is discovered.
    pub installed: bool,
    /// Actual file size in bytes when a file was discovered.
    pub file_bytes: Option<u64>,
    /// Header validation or I/O error if a file exists at `installed_path`
    /// (or at an explicit override) but cannot be loaded.
    pub error: Option<String>,
}

/// Complete model installation status returned by [`models_status`] and
/// `hime_models_status`.
#[derive(Debug, Clone, Serialize)]
pub struct ModelsStatus {
    pub repo_url: &'static str,
    pub data_dir: Option<String>,
    /// True when every asset in [`MODEL_CATALOG`] is installed and valid.
    pub all_installed: bool,
    /// True when the core 3-gram sentence model (`sentence-ngram.hng`) is
    /// installed and valid.
    pub core_installed: bool,
    /// True when at least one catalog model is installed and valid.
    pub any_installed: bool,
    /// True when at least one catalog model is absent or invalid.
    pub any_missing: bool,
    /// Number of catalog models currently absent or invalid.
    pub missing_count: usize,
    /// Sum of `expected_bytes` across all catalog models.
    pub total_bytes: u64,
    /// Sum of `expected_bytes` across models that are not yet installed.
    pub missing_bytes: u64,
    pub assets: Vec<ModelAssetStatus>,
}

/// Inspect all official model assets against the user data directory and the
/// engine's active discovery order. Purely read-only and synchronous.
#[must_use]
pub fn models_status() -> ModelsStatus {
    let data_dir = config_dir().map(|p| ngram::path_string(&p));
    let mut assets = Vec::with_capacity(MODEL_CATALOG.len());

    for spec in MODEL_CATALOG {
        let target_buf = match spec.kind {
            ModelKind::SentenceNgram => model_v2_path(),
            ModelKind::SentenceDelta4 => delta4_path(),
            ModelKind::WordNgram => word_lm_path(),
        };
        let in_data_dir = match spec.kind {
            ModelKind::SentenceNgram => {
                model_v2_path().is_some_and(|p| p.is_file())
                    || model_path().is_some_and(|p| p.is_file())
            }
            ModelKind::SentenceDelta4 | ModelKind::WordNgram => {
                target_buf.as_ref().is_some_and(|p| p.is_file())
            }
        };
        let target_path = target_buf.as_ref().map(|p| ngram::path_string(p));

        let resolved = match spec.kind {
            ModelKind::SentenceNgram => ngram::find_model_path(),
            ModelKind::SentenceDelta4 => delta4::find_delta4_path()
                .or_else(|| delta4_path().filter(|p| p.is_file())),
            ModelKind::WordNgram => word_lm::find_word_lm_path()
                .or_else(|| word_lm_path().filter(|p| p.is_file())),
        };

        let (installed_path, installed, file_bytes, error) = match resolved {
            None => (None, false, None, None),
            Some(path) => {
                let shown = ngram::path_string(&path);
                let size = fs::metadata(&path).ok().map(|m| m.len());
                let validation = match spec.kind {
                    ModelKind::SentenceNgram => NgramModel::load(&path).map(|m| m.file_bytes()).map_err(|e| e.to_string()),
                    ModelKind::SentenceDelta4 => Delta4::load(&path).map(|d| d.file_bytes()).map_err(|e| e.to_string()),
                    ModelKind::WordNgram => WordNgramModel::load(&path).map(|w| w.file_bytes()).map_err(|e| e.to_string()),
                };
                match validation {
                    Ok(bytes) => (Some(shown), true, Some(bytes), None),
                    Err(err) => (Some(shown), false, size, Some(err)),
                }
            }
        };

        assets.push(ModelAssetStatus {
            id: spec.id,
            name: spec.name,
            file_name: spec.file_name,
            description: spec.description,
            download_url: spec.download_url,
            expected_bytes: spec.expected_bytes,
            sha256: spec.sha256,
            required: spec.required,
            target_path,
            installed_path,
            in_data_dir,
            installed,
            file_bytes,
            error,
        });
    }

    let missing_count = assets.iter().filter(|a| !a.installed).count();
    let all_installed = missing_count == 0;
    let core_installed = assets
        .iter()
        .find(|a| a.id == ASSET_ID_NGRAM)
        .is_some_and(|a| a.installed);
    let any_installed = assets.iter().any(|a| a.installed);
    let total_bytes = assets.iter().map(|a| a.expected_bytes).sum();
    let missing_bytes = assets
        .iter()
        .filter(|a| !a.installed)
        .map(|a| a.expected_bytes)
        .sum();

    ModelsStatus {
        repo_url: MODELSCOPE_REPO_URL,
        data_dir,
        all_installed,
        core_installed,
        any_installed,
        any_missing: !all_installed,
        missing_count,
        total_bytes,
        missing_bytes,
        assets,
    }
}

/// Detect a model file's kind from its magic bytes and validate its binary
/// header completely. Rejects non-model files, truncated images, and user
/// n-gram files (`user.hng`).
pub fn detect_and_validate_model(path: &Path) -> Result<(ModelKind, u64), String> {
    let mut file = File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut head = [0u8; 32];
    let n = file
        .read(&mut head)
        .map_err(|e| format!("无法读取文件：{e}"))?;
    drop(file);
    if n < 8 {
        return Err("文件过短，不是有效的 Hime 模型文件（需要 .hng2 / .hng / .hwng / .h4d）".to_string());
    }
    let magic = &head[0..8];

    if magic == ngram::MAGIC {
        let model = NgramModel::load(path)
            .map_err(|e| format!("整句语言模型 (.hng) 校验失败：{e}"))?;
        Ok((ModelKind::SentenceNgram, model.file_bytes()))
    } else if magic == ngram::MAGIC_V2 {
        if n < 32 {
            return Err("HFNGMF v2 模型文件头过短".to_string());
        }
        match head[28] {
            ngram::V2_UNIT_CHAR => {
                let model = NgramModel::load(path)
                    .map_err(|e| format!("整句字级语言模型 (.hng2) 校验失败：{e}"))?;
                Ok((ModelKind::SentenceNgram, model.file_bytes()))
            }
            ngram::V2_UNIT_WORD => {
                let model = WordNgramModel::load(path)
                    .map_err(|e| format!("词级语言模型 (.hwng) 校验失败：{e}"))?;
                Ok((ModelKind::WordNgram, model.file_bytes()))
            }
            other => Err(format!("未知的 HFNGMF v2 模型单元类型：{other}")),
        }
    } else if magic == delta4::MAGIC {
        let table = Delta4::load(path)
            .map_err(|e| format!("4-gram 重排增量表 (.h4d) 校验失败：{e}"))?;
        Ok((ModelKind::SentenceDelta4, table.file_bytes()))
    } else {
        Err("不是有效的 Hime 模型文件（支持 HFNGMF v1/v2 .hng2/.hng 字级模型、.hwng 词级模型或 HMD4G02 .h4d 重排表）"
            .to_string())
    }
}

/// One model file placed into `<user-data-dir>` by [`import_model_path`].
#[derive(Debug, Clone, Serialize)]
pub struct ImportedModel {
    pub id: &'static str,
    pub file_name: &'static str,
    pub target_path: String,
    pub file_bytes: u64,
}

/// Structured outcome of [`import_model_path`] / `hime_import_model`.
#[derive(Debug, Clone, Serialize)]
pub struct ModelImportReport {
    pub ok: bool,
    pub error: Option<String>,
    pub imported: Vec<ImportedModel>,
}

impl ModelImportReport {
    fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()), imported: Vec::new() }
    }
}

/// Validate and import one model file (or a directory containing `.hng`/`.h4d`
/// model files) into `<user-data-dir>`.
///
/// - `move_file == false`: copies the source atomically into `<user-data-dir>`
///   (leaving the user's offline file untouched).
/// - `move_file == true`: moves/renames a staging file (e.g. a fresh download
///   or Android SAF temp copy) into `<user-data-dir>` without an extra copy
///   when on the same filesystem.
/// - `expected_id`: when `Some`, requires the validated file to match that
///   specific catalog id (`"sentence_ngram"` or `"sentence_delta4"`).
#[must_use]
pub fn import_model_path(
    src: &Path,
    move_file: bool,
    expected_id: Option<&str>,
) -> ModelImportReport {
    let data_dir = match ensure_config_layout() {
        Ok(dir) => dir,
        Err(e) => return ModelImportReport::err(format!("无法创建用户数据目录：{e}")),
    };

    if src.is_dir() {
        if move_file || expected_id.is_some() {
            return ModelImportReport::err("导入目标必须是单个模型文件，不能是目录");
        }
        return import_models_from_dir(src, &data_dir);
    }

    if !src.is_file() {
        return ModelImportReport::err(format!("找不到文件：{}", src.display()));
    }

    match import_single_file(src, &data_dir, move_file, expected_id) {
        Ok(item) => ModelImportReport { ok: true, error: None, imported: vec![item] },
        Err(msg) => ModelImportReport::err(msg),
    }
}

fn import_models_from_dir(dir: &Path, data_dir: &Path) -> ModelImportReport {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return ModelImportReport::err(format!("无法读取目录：{}（{e}）", dir.display())),
    };

    let mut candidates: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    // Prefer canonical filenames first (and .hng2 before .hng), then alphabetical.
    candidates.sort_by(|a, b| {
        let a_prio = canonical_model_priority(a);
        let b_prio = canonical_model_priority(b);
        b_prio.cmp(&a_prio).then_with(|| a.cmp(b))
    });

    let mut imported = Vec::new();
    let mut seen_ngram = false;
    let mut seen_delta4 = false;
    let mut seen_word = false;
    let mut last_error: Option<String> = None;

    for path in candidates {
        let ext_matches = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("hng")
                    || ext.eq_ignore_ascii_case("hng2")
                    || ext.eq_ignore_ascii_case("hwng")
                    || ext.eq_ignore_ascii_case("h4d")
            });
        if !ext_matches {
            continue;
        }
        match detect_and_validate_model(&path) {
            Ok((kind, _)) => {
                let already = match kind {
                    ModelKind::SentenceNgram => seen_ngram,
                    ModelKind::SentenceDelta4 => seen_delta4,
                    ModelKind::WordNgram => seen_word,
                };
                if already {
                    continue;
                }
                match import_single_file(&path, data_dir, false, Some(kind.id())) {
                    Ok(item) => {
                        match kind {
                            ModelKind::SentenceNgram => seen_ngram = true,
                            ModelKind::SentenceDelta4 => seen_delta4 = true,
                            ModelKind::WordNgram => seen_word = true,
                        }
                        imported.push(item);
                    }
                    Err(e) => last_error = Some(e),
                }
            }
            Err(e) => last_error = Some(e),
        }
    }

    if imported.is_empty() {
        let detail = last_error.unwrap_or_else(|| {
            "目录中未找到有效的 sentence-ngram.hng2/.hng、sentence-delta4.h4d 或 word-ngram.hwng 文件"
                .to_string()
        });
        ModelImportReport::err(detail)
    } else {
        ModelImportReport { ok: true, error: None, imported }
    }
}

fn canonical_model_priority(path: &Path) -> u8 {
    match path.file_name().and_then(|n| n.to_str()) {
        Some(MODEL_V2_FILE_NAME) => 3,
        Some(MODEL_FILE_NAME) | Some(DELTA4_FILE_NAME) | Some(WORD_LM_FILE_NAME) => 2,
        _ => match path.extension().and_then(|s| s.to_str()) {
            Some(ext) if ext.eq_ignore_ascii_case("hng2") || ext.eq_ignore_ascii_case("hwng") => 1,
            _ => 0,
        },
    }
}

fn is_v2_magic(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else { return false };
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).is_ok() && &magic == ngram::MAGIC_V2
}

fn import_single_file(
    src: &Path,
    data_dir: &Path,
    move_file: bool,
    expected_id: Option<&str>,
) -> Result<ImportedModel, String> {
    let (kind, file_bytes) = detect_and_validate_model(src)?;
    if let Some(want) = expected_id {
        if kind.id() != want {
            return Err(format!(
                "模型类型不匹配：期望 {want}，但文件内容为 {}（{}）",
                kind.id(),
                kind.file_name()
            ));
        }
    }

    let (target_name, obsolete_sibling) = match kind {
        ModelKind::SentenceNgram => {
            if is_v2_magic(src) {
                (MODEL_V2_FILE_NAME, Some(MODEL_FILE_NAME))
            } else {
                (MODEL_FILE_NAME, Some(MODEL_V2_FILE_NAME))
            }
        }
        ModelKind::SentenceDelta4 => (DELTA4_FILE_NAME, None),
        ModelKind::WordNgram => (WORD_LM_FILE_NAME, None),
    };
    let target = data_dir.join(target_name);
    let same_file = match (fs::canonicalize(src), fs::canonicalize(&target)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };

    if !same_file {
        if move_file {
            if fs::rename(src, &target).is_err() {
                // Cross-filesystem fallback: copy atomically into data_dir, then remove src.
                atomic_copy(src, &target)?;
                let _ = fs::remove_file(src);
            }
        } else {
            atomic_copy(src, &target)?;
        }
    }

    // Remove stale sibling char model (.hng vs .hng2) so the newly imported
    // char model always wins automatic discovery without wasting disk space.
    if let Some(stale_name) = obsolete_sibling {
        let stale = data_dir.join(stale_name);
        if stale != target && stale.is_file() {
            let _ = fs::remove_file(&stale);
        }
    }

    match kind {
        ModelKind::SentenceNgram => ngram::set_model_override(None),
        ModelKind::SentenceDelta4 => delta4::reset_cache(),
        ModelKind::WordNgram => word_lm::reset_cache(),
    }

    Ok(ImportedModel {
        id: kind.id(),
        file_name: target_name,
        target_path: ngram::path_string(&target),
        file_bytes,
    })
}

fn atomic_copy(src: &Path, target: &Path) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| format!("目标路径无父目录：{}", target.display()))?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.bin");
    let tmp = parent.join(format!(".{file_name}.import-{}.tmp", std::process::id()));

    let result = (|| -> std::io::Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = File::create(&tmp)?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
        writer.sync_all()?;
        drop(writer);
        fs::rename(&tmp, target)?;
        Ok(())
    })();

    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入目标模型文件失败：{e}"));
    }
    Ok(())
}

/// Outcome of [`remove_installed_models`] / `hime_remove_model`.
#[derive(Debug, Clone, Serialize)]
pub struct ModelRemoveReport {
    pub ok: bool,
    pub error: Option<String>,
    pub removed: Vec<&'static str>,
}

/// Remove one installed model (`"sentence_ngram"`, `"sentence_delta4"`, or
/// `"word_ngram"`) or all installed models (`None`, `Some("")`, or
/// `Some("all")`) from `<user-data-dir>`.
#[must_use]
pub fn remove_installed_models(id: Option<&str>) -> ModelRemoveReport {
    let targets: Vec<ModelKind> = match id.map(str::trim) {
        None | Some("") | Some("all") => vec![
            ModelKind::SentenceNgram,
            ModelKind::SentenceDelta4,
            ModelKind::WordNgram,
        ],
        Some(other) => match ModelKind::from_id(other) {
            Some(kind) => vec![kind],
            None => {
                return ModelRemoveReport {
                    ok: false,
                    error: Some(format!("未知的模型标识：{other}")),
                    removed: Vec::new(),
                };
            }
        },
    };

    let mut removed = Vec::new();
    for kind in targets {
        let paths: Vec<PathBuf> = match kind {
            ModelKind::SentenceNgram => [model_v2_path(), model_path()]
                .into_iter()
                .flatten()
                .collect(),
            ModelKind::SentenceDelta4 => delta4_path().into_iter().collect(),
            ModelKind::WordNgram => word_lm_path().into_iter().collect(),
        };
        let mut any_removed = false;
        for path in paths {
            if path.is_file() {
                if let Err(e) = fs::remove_file(&path) {
                    return ModelRemoveReport {
                        ok: false,
                        error: Some(format!("移除 {} 失败：{e}", path.display())),
                        removed,
                    };
                }
                any_removed = true;
            }
        }
        if any_removed {
            removed.push(kind.id());
        }
        match kind {
            ModelKind::SentenceNgram => ngram::set_model_override(None),
            ModelKind::SentenceDelta4 => delta4::reset_cache(),
            ModelKind::WordNgram => word_lm::reset_cache(),
        }
    }

    ModelRemoveReport { ok: true, error: None, removed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn align64(n: usize) -> usize {
        (n + 63) & !63
    }

    /// Build a minimal valid HFNGMF v1 (`.hng`) binary image in memory.
    fn minimal_hng_bytes(meta: &str) -> Vec<u8> {
        let vocab: usize = 4; // UNK, BOS, EOS, '你'
        let hot: usize = 3;
        let cpmap_len = 0x10000 * 2;
        let uni_len = vocab * 2;
        let bi_index_len = vocab * 4;
        let tri_dir_len = (vocab + 1) * 4;
        let hot_tri_len = hot * hot * 4;
        let meta_bytes = meta.as_bytes();
        let meta_len = meta_bytes.len();
        let vocab_len = vocab * 4;

        let mut sect = [0usize; 13];
        let mut cursor = ngram::HEADER_SIZE;
        for (i, len) in [
            cpmap_len,
            uni_len,
            bi_index_len,
            tri_dir_len,
            hot_tri_len,
            0, // bi_rows_hot
            0, // tri_rows_hot
            0, // bi_rows_cold
            0, // tri_keys
            0, // tri_recs
            0, // tri_rows_cold
            meta_len,
            vocab_len,
        ]
        .into_iter()
        .enumerate()
        {
            sect[i] = cursor;
            cursor = align64(cursor + len);
        }
        let file_size = cursor;
        let mut out = vec![0u8; file_size];
        out[0..8].copy_from_slice(ngram::MAGIC);
        out[8..12].copy_from_slice(&1u32.to_le_bytes()); // version
        out[12..16].copy_from_slice(&(ngram::HEADER_SIZE as u32).to_le_bytes());
        out[16..24].copy_from_slice(&(file_size as u64).to_le_bytes());
        out[24..28].copy_from_slice(&(ngram::ALIGN as u32).to_le_bytes());
        out[32..36].copy_from_slice(&(vocab as u32).to_le_bytes());
        out[36..40].copy_from_slice(&(hot as u32).to_le_bytes());
        out[48] = 3; // order
        out[49] = 16; // code_bits
        out[52..54].copy_from_slice(&1u16.to_le_bytes()); // ID_BOS
        out[54..56].copy_from_slice(&2u16.to_le_bytes()); // ID_EOS
        for (i, &start) in sect.iter().enumerate() {
            out[56 + 8 * i..56 + 8 * i + 8].copy_from_slice(&(start as u64).to_le_bytes());
        }
        out[160..168].copy_from_slice(&(sect[6] as u64).to_le_bytes()); // hot_end
        out[168..176].copy_from_slice(&(meta_len as u64).to_le_bytes());
        out[232..241].copy_from_slice(b"test_hng\0");

        // Fill cpmap with INVALID_ID (0xFFFF)
        for chunk in out[sect[0]..sect[0] + cpmap_len].chunks_exact_mut(2) {
            chunk.copy_from_slice(&0xFFFFu16.to_le_bytes());
        }
        out[sect[11]..sect[11] + meta_len].copy_from_slice(meta_bytes);
        out
    }

    /// Build a minimal valid HMD4G02 (`.h4d`) binary image in memory.
    fn minimal_h4d_bytes() -> Vec<u8> {
        let vocab = ['你', '好', '吗', '呀'];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(delta4::MAGIC);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(vocab.len() as u32).to_le_bytes());
        for c in vocab {
            bytes.extend_from_slice(&(c as u32).to_le_bytes());
        }
        let key = (0u64 << 39) | (1u64 << 26) | (2u64 << 13) | 3u64;
        let entry = (key << 12) | 370u64;
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&entry.to_le_bytes());
        bytes
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hime-models-test-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn with_isolated_data_dir<T>(tag: &str, body: impl FnOnce(&Path) -> T) -> T {
        let _guard = crate::paths::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let root = temp_root(tag);
        let data = root.join("data");
        let prev_dir = crate::paths::config_dir_override();
        let prev_model = ngram::model_override();
        let prev_env_hng = std::env::var_os("HIME_SENTENCE_MODEL");
        let prev_env_d4 = std::env::var_os("HIME_DELTA4");
        let prev_env_wlm = std::env::var_os("HIME_WORD_LM");

        std::env::remove_var("HIME_SENTENCE_MODEL");
        std::env::remove_var("HIME_DELTA4");
        std::env::remove_var("HIME_WORD_LM");
        ngram::set_model_override(None);
        crate::paths::set_config_dir_override(Some(data.clone()));
        delta4::reset_cache();
        word_lm::reset_cache();

        let result = body(&root);

        crate::paths::set_config_dir_override(prev_dir);
        ngram::set_model_override(prev_model);
        if let Some(v) = prev_env_hng {
            std::env::set_var("HIME_SENTENCE_MODEL", v);
        }
        if let Some(v) = prev_env_d4 {
            std::env::set_var("HIME_DELTA4", v);
        }
        if let Some(v) = prev_env_wlm {
            std::env::set_var("HIME_WORD_LM", v);
        }
        delta4::reset_cache();
        word_lm::reset_cache();
        let _ = fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn empty_data_dir_reports_all_catalog_models_missing() {
        with_isolated_data_dir("empty", |root| {
            let status = models_status();
            assert_eq!(status.repo_url, MODELSCOPE_REPO_URL);
            assert_eq!(status.assets.len(), 3);
            assert!(!status.all_installed);
            assert!(!status.core_installed);
            assert!(!status.any_installed);
            assert!(status.any_missing);
            assert_eq!(status.missing_count, 3);
            assert_eq!(status.missing_bytes, status.total_bytes);
            assert_eq!(
                status.assets[0].target_path.as_deref(),
                Some(root.join("data").join(MODEL_V2_FILE_NAME).to_string_lossy().as_ref())
            );
            assert_eq!(
                status.assets[1].target_path.as_deref(),
                Some(root.join("data").join(DELTA4_FILE_NAME).to_string_lossy().as_ref())
            );
            assert_eq!(
                status.assets[2].target_path.as_deref(),
                Some(root.join("data").join(WORD_LM_FILE_NAME).to_string_lossy().as_ref())
            );
        });
    }

    #[test]
    fn import_validates_copies_moves_and_removes_all_model_types() {
        with_isolated_data_dir("import", |root| {
            let offline_dir = root.join("offline");
            fs::create_dir_all(&offline_dir).unwrap();

            let hng_src = offline_dir.join("custom-name.hng2");
            let h4d_src = offline_dir.join("custom-delta.h4d");
            let hwng_src = offline_dir.join("custom-word.hwng");
            let junk_src = offline_dir.join("junk.hng");
            let user_hng = offline_dir.join("user.hng");

            fs::write(&hng_src, minimal_hng2_bytes()).unwrap();
            fs::write(&h4d_src, minimal_h4d_bytes()).unwrap();
            fs::write(&hwng_src, crate::word_lm::tests::synthetic_hwng(3)).unwrap();
            fs::write(&junk_src, b"not a model").unwrap();
            fs::write(
                &user_hng,
                minimal_hng_bytes(r#"{"hime-kind":"user-ngram","format":"HFNGMF v1"}"#),
            )
            .unwrap();

            // Junk and user.hng are rejected.
            let bad = import_model_path(&junk_src, false, None);
            assert!(!bad.ok);
            let bad_user = import_model_path(&user_hng, false, None);
            assert!(!bad_user.ok);

            // Expected-id mismatch is rejected.
            let mismatch = import_model_path(&h4d_src, false, Some(ASSET_ID_NGRAM));
            assert!(!mismatch.ok);
            let mismatch_wlm = import_model_path(&hwng_src, false, Some(ASSET_ID_NGRAM));
            assert!(!mismatch_wlm.ok);

            // Copy-import .hng2 keeps source file intact and writes canonical name.
            let r1 = import_model_path(&hng_src, false, None);
            assert!(r1.ok, "unexpected error: {:?}", r1.error);
            assert_eq!(r1.imported.len(), 1);
            assert_eq!(r1.imported[0].id, ASSET_ID_NGRAM);
            assert_eq!(r1.imported[0].file_name, MODEL_V2_FILE_NAME);
            assert!(hng_src.is_file(), "copy mode preserves offline source");
            assert!(root.join("data").join(MODEL_V2_FILE_NAME).is_file());

            let st_partial = models_status();
            assert!(st_partial.core_installed);
            assert!(!st_partial.all_installed);
            assert_eq!(st_partial.missing_count, 2);

            // Move-import .h4d moves staging file into canonical destination.
            let r2 = import_model_path(&h4d_src, true, Some(ASSET_ID_DELTA4));
            assert!(r2.ok, "unexpected error: {:?}", r2.error);
            assert_eq!(r2.imported[0].id, ASSET_ID_DELTA4);
            assert!(!h4d_src.exists(), "move mode consumes staging file");
            assert!(root.join("data").join(DELTA4_FILE_NAME).is_file());

            // Move-import .hwng moves staging file into canonical destination.
            let r3 = import_model_path(&hwng_src, true, Some(ASSET_ID_WORD_LM));
            assert!(r3.ok, "unexpected error: {:?}", r3.error);
            assert_eq!(r3.imported[0].id, ASSET_ID_WORD_LM);
            assert!(!hwng_src.exists(), "move mode consumes staging file");
            assert!(root.join("data").join(WORD_LM_FILE_NAME).is_file());

            let st_full = models_status();
            assert!(st_full.all_installed);
            assert!(!st_full.any_missing);
            assert_eq!(st_full.missing_count, 0);
            assert_eq!(st_full.missing_bytes, 0);

            // Re-importing the already-installed file in place is a safe no-op.
            let in_place =
                import_model_path(&root.join("data").join(MODEL_V2_FILE_NAME), false, None);
            assert!(in_place.ok);

            // Remove single model (.h4d), then remove remaining.
            let rm1 = remove_installed_models(Some(ASSET_ID_DELTA4));
            assert!(rm1.ok);
            assert_eq!(rm1.removed, vec![ASSET_ID_DELTA4]);
            assert_eq!(models_status().missing_count, 1);

            let rm_all = remove_installed_models(Some("all"));
            assert!(rm_all.ok);
            assert_eq!(rm_all.removed, vec![ASSET_ID_NGRAM, ASSET_ID_WORD_LM]);
            assert_eq!(models_status().missing_count, 3);
        });
    }

    #[test]
    fn import_directory_picks_up_all_models_and_skips_junk() {
        with_isolated_data_dir("import-dir", |root| {
            let bundle = root.join("downloaded_repo");
            fs::create_dir_all(&bundle).unwrap();
            fs::write(bundle.join("README.md"), b"readme").unwrap();
            fs::write(
                bundle.join("user.hng"),
                minimal_hng_bytes(r#"{"hime-kind":"user-ngram"}"#),
            )
            .unwrap();
            fs::write(bundle.join(MODEL_V2_FILE_NAME), minimal_hng2_bytes()).unwrap();
            fs::write(bundle.join(DELTA4_FILE_NAME), minimal_h4d_bytes()).unwrap();
            fs::write(
                bundle.join(WORD_LM_FILE_NAME),
                crate::word_lm::tests::synthetic_hwng(3),
            )
            .unwrap();

            let report = import_model_path(&bundle, false, None);
            assert!(report.ok, "dir import failed: {:?}", report.error);
            assert_eq!(report.imported.len(), 3);
            assert!(models_status().all_installed);
        });
    }

    /// Minimal valid HFNGMF v2 char model (`.hng2`) for import/status tests.
    fn minimal_hng2_bytes() -> Vec<u8> {
        let vocab: usize = 4;
        let hot: usize = 3;
        let lookup_len = 0x10000 * 2 + 4;
        let vocab_data_len = vocab * 4;
        let luts_len = 4 * 256 * 4;
        let uni_len = vocab * 4;
        let bi_index_len = vocab * 4;
        let tri_dir_len = (vocab + 1) * 4;
        let hot_tri_len = hot * hot * 4;
        let meta = br#"{"format":"HFNGMF v2","unit":"char"}"#;
        let raw_lens = [
            lookup_len,
            vocab_data_len,
            luts_len,
            uni_len,
            bi_index_len,
            tri_dir_len,
            hot_tri_len,
            0,
            0,
            0,
            0,
            0,
            0,
            meta.len(),
        ];
        let mut sect = [0usize; ngram::V2_SECT_COUNT];
        let mut cursor = ngram::HEADER_SIZE;
        for (i, len) in raw_lens.into_iter().enumerate() {
            sect[i] = cursor;
            cursor = align64(cursor + len);
        }
        let mut out = vec![0u8; cursor];
        out[0..8].copy_from_slice(ngram::MAGIC_V2);
        out[8..12].copy_from_slice(&2u32.to_le_bytes());
        out[12..16].copy_from_slice(&(ngram::HEADER_SIZE as u32).to_le_bytes());
        out[16..24].copy_from_slice(&(cursor as u64).to_le_bytes());
        out[24..28].copy_from_slice(&(ngram::ALIGN as u32).to_le_bytes());
        out[28] = ngram::V2_UNIT_CHAR;
        out[29] = 3;
        out[30] = 2;
        out[31] = 8;
        out[36..40].copy_from_slice(&(vocab as u32).to_le_bytes());
        out[40..44].copy_from_slice(&(hot as u32).to_le_bytes());
        for (i, &start) in sect.iter().enumerate() {
            out[64 + 8 * i..72 + 8 * i].copy_from_slice(&(start as u64).to_le_bytes());
        }
        out[176..184].copy_from_slice(&(meta.len() as u64).to_le_bytes());
        out[224..233].copy_from_slice(b"hng_forge");
        for chunk in out[sect[0]..sect[0] + 0x10000 * 2].chunks_exact_mut(2) {
            chunk.copy_from_slice(&0xFFFFu16.to_le_bytes());
        }
        out[sect[ngram::V2_S_META]..sect[ngram::V2_S_META] + meta.len()].copy_from_slice(meta);
        out
    }

    #[test]
    fn import_hng2_replaces_stale_hng_and_cleans_up_on_remove() {
        with_isolated_data_dir("import-hng2", |root| {
            let offline = root.join("offline");
            fs::create_dir_all(&offline).unwrap();
            let v1_src = offline.join("old.hng");
            let v2_src = offline.join("new.hng2");
            fs::write(&v1_src, minimal_hng_bytes(r#"{"format":"HFNGMF v1"}"#)).unwrap();
            fs::write(&v2_src, minimal_hng2_bytes()).unwrap();

            // Import v1 first.
            let r1 = import_model_path(&v1_src, false, Some(ASSET_ID_NGRAM));
            assert!(r1.ok, "{:?}", r1.error);
            assert!(root.join("data").join(MODEL_FILE_NAME).is_file());

            // Import v2 replaces v1 cleanly without leaving a duplicate .hng behind.
            let r2 = import_model_path(&v2_src, false, Some(ASSET_ID_NGRAM));
            assert!(r2.ok, "{:?}", r2.error);
            assert_eq!(r2.imported[0].file_name, MODEL_V2_FILE_NAME);
            assert!(root.join("data").join(MODEL_V2_FILE_NAME).is_file());
            assert!(!root.join("data").join(MODEL_FILE_NAME).exists());

            let st = models_status();
            assert!(st.core_installed);
            assert!(st.assets[0].installed);
            assert!(st.assets[0].in_data_dir);
            assert!(st.assets[0]
                .installed_path
                .as_deref()
                .is_some_and(|p| p.ends_with(MODEL_V2_FILE_NAME)));

            // Remove removes the .hng2 file cleanly.
            let rm = remove_installed_models(Some(ASSET_ID_NGRAM));
            assert!(rm.ok);
            assert_eq!(rm.removed, vec![ASSET_ID_NGRAM]);
            assert!(!root.join("data").join(MODEL_V2_FILE_NAME).exists());
        });
    }

    #[test]
    fn import_and_remove_word_hwng_model() {
        with_isolated_data_dir("import-hwng", |root| {
            let offline = root.join("offline");
            fs::create_dir_all(&offline).unwrap();
            let hwng_src = offline.join("custom-word-3gram.hwng");
            fs::write(&hwng_src, crate::word_lm::tests::synthetic_hwng(3)).unwrap();

            let r = import_model_path(&hwng_src, false, Some(ASSET_ID_WORD_LM));
            assert!(r.ok, "{:?}", r.error);
            assert_eq!(r.imported.len(), 1);
            assert_eq!(r.imported[0].id, ASSET_ID_WORD_LM);
            assert_eq!(r.imported[0].file_name, WORD_LM_FILE_NAME);
            assert!(root.join("data").join(WORD_LM_FILE_NAME).is_file());

            // Auto-discovery picks it up immediately via word_lm::shared().
            let prev_env = std::env::var_os("HIME_WORD_LM");
            std::env::remove_var("HIME_WORD_LM");
            assert!(crate::word_lm::shared().is_some());

            let rm = remove_installed_models(Some(ASSET_ID_WORD_LM));
            assert!(rm.ok);
            assert_eq!(rm.removed, vec![ASSET_ID_WORD_LM]);
            assert!(!root.join("data").join(WORD_LM_FILE_NAME).exists());
            assert!(crate::word_lm::loaded().is_none());

            if let Some(v) = prev_env {
                std::env::set_var("HIME_WORD_LM", v);
            }
        });
    }
}
