//! C-ABI boundary for the Hime engine (SPEC §6).
//!
//! Only flat C functions cross this boundary; every structured value is
//! serialized to a JSON string first. The global engine owns the dictionary
//! and all sessions (`Mutex<Option<Engine>>`), so any thread holding the
//! `hime.h` contract may call in. Every export catches panics so Rust
//! unwinding never runs through C frames.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};

use hime_core::models::{import_model_path, models_status, remove_installed_models};
use hime_core::ngram::{find_model_path, probe_model, set_model_override, NgramModel};
use hime_core::eval::{load_corpus, EvalReport, Evaluator};
use hime_core::sentence::SentenceEngine;
use hime_core::pinyin::SharedPinyin;
use hime_core::typing::{TypingStats, TypingStatsInfo};
use hime_core::user_lexicon::{UserLexicon, UserLexiconEdit, UserLexiconQuery};
use hime_core::user_ngram::{UserNgram, UserNgramEdit, UserNgramQuery};
use hime_core::practice::{PracticeHost, PracticeStore};
use hime_core::shuangpin::{
    find_bundled_shuangpin_dir, load_english_table, EnglishUserStore, PinStore, PrefixTable,
    SharedShuangpinTables, ShuangpinAssets,
};
use hime_core::switchless::{
    load_memory_entries, remove_memory_entry, resolve_chat_completions_url, resolve_models_url,
    BYOK_PRESETS, EMOJI_CATEGORIES, PUNCTUATION_CATEGORIES, QUICK_EMOJIS, QUICK_PUNCTUATION,
    SUPPORTED_LANGUAGES, TRANSLATE_TARGETS,
};
use hime_core::{
    articles_dir, bundled_dir_override, ensure_config_layout, ensure_statistics_dir,
    ensure_user_lexicon_dir, ensure_user_ngram_dir, load_scheme, practice_path, quanpin_pins_path,
    scan_schemes, schemes_dir, set_bundled_dir_override, set_config_dir_override, shuangpin_dir,
    shuangpin_english_user_path, shuangpin_pins_path, switchless_settings_path, typing_stats_path,
    user_lexicon_path, user_ngram_path, CodeType,
    Config, Dictionary, PinyinLexicon, ReverseLookup, Session, SwitchlessSettings,
};

#[cfg(any(target_os = "android", test))]
mod android_jni;
mod voice_ffi;
pub use voice_ffi::*;

/// Where candidates come from: a 形码 word table, the whole-sentence engine a
/// 形码整句 (type 3) scheme needs, a 全拼 (type 0) scheme, whose words come
/// from [`Engine::pinyin`], or a 双拼 (type 1) scheme, which converts its
/// codes and reads that same table. This decides how every session is built.
enum EngineSource {
    Table(Arc<Dictionary>),
    Sentence(Arc<SentenceEngine>),
    /// A 全拼 (type 0) scheme: candidate retrieval uses the shared
    /// [`Engine::pinyin`] handle + Moran auxiliary/quick-code/special assets +
    /// optional sentence n-gram model.
    Pinyin {
        model: Option<Arc<NgramModel>>,
        assets: ShuangpinAssets,
    },
    /// A 双拼 (type 1) scheme: the spelling map converts each code pair to
    /// full pinyin, paired with Moran auxiliary/quick-code/special assets and
    /// the shared [`Engine::pinyin`] table + optional sentence model (SPEC §8.5).
    Shuangpin {
        map: Arc<hime_core::DoublePinyin>,
        model: Option<Arc<NgramModel>>,
        assets: ShuangpinAssets,
    },
}

/// Global engine state, present only after a successful `hime_init`.
struct Engine {
    source: EngineSource,
    config: Config,
    sessions: HashMap<u64, Session>,
    next_session_id: u64,
    /// The shared pinyin table: the candidate source of a 全拼 scheme and the
    /// query side of 反查 in every other scheme (SPEC §8). This is the only
    /// pinyin table the process loads, so 全拼 and 反查 read one copy. The
    /// table is read on first use, so a process that never needs pinyin pays
    /// nothing for it; `None` when no table was found beside the schemes, in
    /// which case 反查 stays unavailable.
    pinyin: Option<Arc<SharedPinyin>>,
    /// The `.hng` path a 形码整句 source loaded from (SPEC §7.5); `None`
    /// for a word table. Reported by `hime_model_status` so the panel can
    /// show the file the engine actually uses.
    model_path: Option<PathBuf>,
    /// The learned per-user model (SPEC §7.7), loaded when the selected
    /// scheme declares `user_ngram = true`. Every session of that scheme
    /// records into it, and the sources blend it into their score.
    user_ngram: Option<Arc<UserNgram>>,
    /// Dynamic word-level user lexicon (Hime-BMR), loaded for Quanpin and
    /// Shuangpin schemes declaring `user_ngram = true`.
    user_lexicon: Option<Arc<UserLexicon>>,
    /// Daily character counts, first-choice counters and the per-scheme key
    /// histograms (SPEC §9). Loaded once per process and shared by every
    /// session; a scheme switch only redirects the histogram.
    typing: Arc<TypingStats>,
}

impl Engine {
    fn new(source: EngineSource, pinyin: Option<Arc<SharedPinyin>>) -> Self {
        Self {
            source,
            config: Config::default(),
            sessions: HashMap::new(),
            next_session_id: 1,
            model_path: None,
            pinyin,
            user_ngram: None,
            user_lexicon: None,
            typing: Arc::new(TypingStats::load(typing_stats_path())),
        }
    }

    /// The pinyin table a 全拼 session retrieves from. It is the same handle
    /// 反查 uses — one table is parsed once and held once (SPEC §8.4) — so
    /// building a session is an atomic read plus an `Arc` clone. This is the one
    /// reader that waits for a load: a 全拼 session is useless without the
    /// table, and [`hime_select_scheme`] has resolved it before rebuilding any
    /// session. A missing or unreadable table leaves the sessions with nothing
    /// to offer, which is what an empty lexicon means.
    fn pinyin_lexicon(&self) -> Arc<PinyinLexicon> {
        self.pinyin
            .as_ref()
            .and_then(|shared| shared.get())
            .unwrap_or_else(|| Arc::new(PinyinLexicon::empty()))
    }

    /// Build a fresh session for the current source and config. A 形码整句
    /// source builds a sentence session (long codes decode whole sentences);
    /// a table source builds the word-lookup session. Every session records
    /// into the shared typing statistics (SPEC §9).
    fn build_session(&self) -> Session {
        self.build_source_session()
            .with_stats(Arc::clone(&self.typing))
            .with_switchless_settings(current_switchless_settings())
            .with_switchless_english(switchless_english_table())
    }

    fn build_source_session(&self) -> Session {
        // 反查 shares one pinyin table across schemes; a scheme whose table is
        // missing simply keeps `` ` `` as punctuation. A 全拼 session has no
        // lookup at all — that scheme *is* the pinyin side (SPEC §8.3).
        let session = match &self.source {
            EngineSource::Table(dict) => Session::with_config(Arc::clone(dict), self.config),
            EngineSource::Sentence(engine) => Session::sentence(Arc::clone(engine), self.config),
            EngineSource::Pinyin { model: None, assets } => {
                // Without the sentence model the word stage still serves the
                // window; the learned model keeps recording commits there.
                return Session::pinyin_with_assets(
                    self.pinyin_lexicon(),
                    assets.clone(),
                    self.config,
                )
                .with_user_ngram(self.user_ngram.clone())
                .with_user_lexicon(self.user_lexicon.clone());
            }
            EngineSource::Pinyin { model: Some(model), assets } => {
                return Session::pinyin_sentence_with_assets(
                    self.pinyin_lexicon(),
                    Arc::clone(model),
                    self.user_ngram.clone(),
                    hime_core::delta4::shared(),
                    assets.clone(),
                    self.config,
                )
                .with_user_lexicon(self.user_lexicon.clone());
            }
            EngineSource::Shuangpin { map, model: None, assets } => {
                return Session::shuangpin_with_assets(
                    map.as_ref().clone(),
                    self.pinyin_lexicon(),
                    assets.clone(),
                    self.config,
                )
                .with_user_ngram(self.user_ngram.clone())
                .with_user_lexicon(self.user_lexicon.clone());
            }
            EngineSource::Shuangpin { map, model: Some(model), assets } => {
                return Session::shuangpin_sentence_with_assets(
                    map.as_ref().clone(),
                    self.pinyin_lexicon(),
                    Arc::clone(model),
                    self.user_ngram.clone(),
                    hime_core::delta4::shared(),
                    assets.clone(),
                    self.config,
                )
                .with_user_lexicon(self.user_lexicon.clone());
            }
        };
        match (&self.pinyin, &self.source) {
            (Some(pinyin), EngineSource::Table(dict)) => session.with_reverse(Arc::new(
                ReverseLookup::for_table(Arc::clone(pinyin), Arc::clone(dict)),
            )),
            (Some(pinyin), EngineSource::Sentence(engine)) => session.with_reverse(Arc::new(
                ReverseLookup::for_sentence(Arc::clone(pinyin), Arc::clone(engine)),
            )),
            _ => session,
        }
    }

    /// Rebuild every live session in place (ids kept) for the current source and
    /// config, dropping in-progress compositions. Used when a scheme switches
    /// the candidate source, including between word and whole-sentence modes,
    /// which a session cannot change by mutation.
    fn rebuild_sessions(&mut self) {
        let ids: Vec<u64> = self.sessions.keys().copied().collect();
        for id in ids {
            if let Some(previous) = self.sessions.get_mut(&id) {
                previous.end_run();
            }
            let session = self.build_session();
            self.sessions.insert(id, session);
        }
    }
}

/// Where the pinyin table lives: the `pinyin` scheme folder beside the one
/// being selected (both the bundled `data/schemes` and the user folder keep
/// that layout, SPEC §5.2/§8.1), falling back to the configured bundled root
/// (`hime_set_bundled_dir`) so user-installed schemes still find the bundled
/// pinyin table. A 全拼 scheme carries its own table, so it wins.
fn pinyin_table_near(scheme_path: &Path) -> Option<PathBuf> {
    if let Some(schemes_dir) = scheme_path.parent() {
        if let Ok(info) = load_scheme(&schemes_dir.join("pinyin")) {
            if let Some(table) = info.table {
                let path = PathBuf::from(table);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    if let Some(bundled) = bundled_dir_override() {
        if let Ok(info) = load_scheme(&bundled.join("schemes").join("pinyin")) {
            if let Some(table) = info.table {
                let path = PathBuf::from(table);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

static ENGINE: OnceLock<Mutex<Option<Engine>>> = OnceLock::new();
static SHUANGPIN_TABLES: OnceLock<SharedShuangpinTables> = OnceLock::new();
static SWITCHLESS_SETTINGS: OnceLock<Mutex<Arc<SwitchlessSettings>>> = OnceLock::new();
static SWITCHLESS_ENGLISH: OnceLock<Option<Arc<PrefixTable>>> = OnceLock::new();

fn shuangpin_tables() -> &'static SharedShuangpinTables {
    SHUANGPIN_TABLES.get_or_init(SharedShuangpinTables::new)
}

fn switchless_settings_lock() -> &'static Mutex<Arc<SwitchlessSettings>> {
    SWITCHLESS_SETTINGS.get_or_init(|| Mutex::new(Arc::new(SwitchlessSettings::load_default())))
}

fn current_switchless_settings() -> Arc<SwitchlessSettings> {
    Arc::clone(
        &switchless_settings_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    )
}

fn reload_switchless_settings_from_disk() {
    let loaded = Arc::new(SwitchlessSettings::load_default());
    *switchless_settings_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Arc::clone(&loaded);
    with_engine("reload_switchless_settings", |slot| {
        if let Some(engine) = slot.as_mut() {
            for session in engine.sessions.values_mut() {
                session.set_switchless_settings(Arc::clone(&loaded));
            }
        }
    });
}

fn switchless_english_table() -> Option<Arc<PrefixTable>> {
    SWITCHLESS_ENGLISH
        .get_or_init(|| {
            let table = load_english_table(None);
            if table.is_empty() {
                None
            } else {
                Some(Arc::new(table))
            }
        })
        .clone()
}

fn engine_mutex() -> &'static Mutex<Option<Engine>> {
    ENGINE.get_or_init(|| Mutex::new(None))
}

/// Run `f` against the global engine slot. A poisoned lock is recovered (no
/// invariant depends on it), and panics are caught at this boundary.
fn with_engine<T: Default>(what: &str, f: impl FnOnce(&mut Option<Engine>) -> T) -> T {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let mut guard = engine_mutex()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }));
    match outcome {
        Ok(value) => value,
        Err(_) => {
            eprintln!("hime-ffi: panic while executing {what}");
            T::default()
        }
    }
}

/// Load the lexicon and (re)initialize the global engine.
///
/// `dict_path` is a NUL-terminated path to a lexicon file: a scheme table
/// (`text<TAB>code`, the default — e.g. 琉璃v1) or a weighted TSV
/// (`code<TAB>text<TAB>weight`). Returns `false` on a null/invalid path, an
/// unreadable file, or a parse error. Calling this again re-initializes the
/// engine and drops all live sessions.
///
/// # Safety
/// `dict_path` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_init(dict_path: *const c_char) -> bool {
    if dict_path.is_null() {
        eprintln!("hime-ffi: hime_init called with a null dict_path");
        return false;
    }
    let path = match unsafe { CStr::from_ptr(dict_path) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            eprintln!("hime-ffi: dict_path is not valid UTF-8");
            return false;
        }
    };
    match Dictionary::load(path) {
        Ok(dict) => {
            let dict = Arc::new(dict);
            let pinyin = pinyin_table_near(Path::new(path))
                .map(|path| Arc::new(SharedPinyin::new(path)));
            // The legacy entry point has no scheme folder; attribute its key
            // presses to the table's own folder when there is one.
            let scheme = Path::new(path)
                .parent()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            with_engine("hime_init", |slot| {
                if let Some(previous) = slot.take() {
                    previous.typing.flush();
                    if let Some(user) = previous.user_ngram {
                        user.flush();
                    }
                    if let Some(ulex) = previous.user_lexicon {
                        ulex.flush();
                    }
                }
                let engine = Engine::new(EngineSource::Table(dict), pinyin.clone());
                engine.typing.set_scheme(&scheme);
                *slot = Some(engine);
            });
            // 反查 answers a keystroke only from a table already in memory, so
            // the read starts now and on its own thread (SPEC §8.4).
            if let Some(handle) = pinyin {
                handle.preheat();
            }
            true
        }
        Err(e) => {
            eprintln!("hime-ffi: failed to load dictionary {path:?}: {e}");
            false
        }
    }
}

/// Create a session. Returns the session id, or `0` when no engine is
/// initialized (session ids from [`hime_create_session`] always start at 1).
#[no_mangle]
pub extern "C" fn hime_create_session() -> u64 {
    with_engine("hime_create_session", |slot| match slot.as_mut() {
        None => {
            eprintln!("hime-ffi: hime_create_session before hime_init");
            0
        }
        Some(engine) => {
            let id = engine.next_session_id;
            engine.next_session_id += 1;
            let session = engine.build_session();
            engine.sessions.insert(id, session);
            id
        }
    })
}

/// Destroy a session. Unknown ids are ignored. The session's typing stretch
/// is closed into the statistics first, and the counters are flushed, so an
/// app switch or a quit does not lose the last run.
#[no_mangle]
pub extern "C" fn hime_destroy_session(session_id: u64) {
    with_engine("hime_destroy_session", |slot| {
        if let Some(engine) = slot.as_mut() {
            if let Some(mut session) = engine.sessions.remove(&session_id) {
                session.end_run();
            }
            engine.typing.flush();
            if let Some(user) = engine.user_ngram.as_ref() {
                user.flush();
            }
            if let Some(ulex) = engine.user_lexicon.as_ref() {
                ulex.flush();
            }
        }
    });
}

/// Process one keystroke and return the `EngineResponse` as a
/// NUL-terminated JSON string owned by the caller (release it with
/// [`hime_free_string`]). `modifiers` is reserved and ignored.
/// Printable keys pass their ASCII code, punctuation included: in the
/// `ascii_punct = 1` mode the engine commits full-width punctuation for
/// mapped keys, and answers `handled: false` for the rest so the host
/// inserts them itself. With `english_punct_after_alnum` the first
/// correctable mapped punctuation right after English letters or digits is
/// staged as inline Marked Text (`handled: true`, `preedit` = ASCII char,
/// `code_in_window: false`); pressing that same key again replaces it with
/// 中文标点 (`commit_text` = 中文标点, `preedit: ""`), Backspace discards it,
/// and any other key flushes the ASCII character before acting on the new key.
/// With `semicolon_quote_select` a standing candidate turns `;` and `'`
/// into 2nd/3rd-selection keys (SPEC §3).
///
/// The response carries `preedit` (the raw encoding), `code_line` (the
/// display line, word-separated when the focused candidate supplies a split),
/// `code_in_window` (render it in the candidate window), `focus` (the
/// zero-based focused candidate Space commits), one-based `page` /
/// `page_count`, and candidates whose `code` is the whole-sentence split and
/// whose `spans` are character-level diff runs against the first candidate
/// (empty for table matches).
///
/// Returns null if the engine is uninitialized, the session id is unknown,
/// or serialization fails.
#[no_mangle]
pub extern "C" fn hime_process_key(
    session_id: u64,
    key_code: u32,
    modifiers: u32,
) -> *mut c_char {
    with_engine("hime_process_key", |slot| {
        let Some(engine) = slot.as_mut() else {
            eprintln!("hime-ffi: hime_process_key before hime_init");
            return ptr::null_mut();
        };
        let (response, new_cfg) = match engine.sessions.get_mut(&session_id) {
            Some(session) => {
                let before = session.config();
                let resp = session.process_key_with_modifiers(key_code, modifiers);
                let after = session.config();
                (resp, (after != before).then_some(after))
            }
            None => {
                eprintln!("hime-ffi: unknown session id {session_id}");
                return ptr::null_mut();
            }
        };
        if let Some(updated) = new_cfg {
            engine.config = updated;
            for (&other_id, other) in engine.sessions.iter_mut() {
                if other_id != session_id {
                    other.set_config(updated);
                }
            }
        }
        match serde_json::to_string(&response)
            .ok()
            .and_then(|json| CString::new(json).ok())
        {
            Some(s) => s.into_raw(),
            None => {
                eprintln!("hime-ffi: failed to serialize EngineResponse");
                ptr::null_mut()
            }
        }
    })
}

/// Update `session_id`'s tracked character immediately before the caret from a
/// host context probe (`scalar` = Unicode code point, or `0` to clear). Ignored
/// when the session is uninitialized, unknown, or actively composing / holding
/// pending punctuation.
#[no_mangle]
pub extern "C" fn hime_set_context_char(session_id: u64, scalar: u32) {
    let ch = if scalar == 0 { None } else { char::from_u32(scalar) };
    with_engine("hime_set_context_char", |slot| {
        if let Some(session) = slot.as_mut().and_then(|engine| engine.sessions.get_mut(&session_id))
        {
            session.set_context_char(ch);
        }
    });
}

/// Read the current engine configuration as a NUL-terminated JSON string
/// owned by the caller (release it with [`hime_free_string`]). The shape is
/// `{"page_size":<n>,"max_code_len":<n>,"code_type":<n>,"auto_commit":<bool>,
/// "auto_commit_length":<n>,"commit_next_code":<n>,"ascii_punct":<n>,
/// "english_punct_after_alnum":<bool>,"semicolon_quote_select":<bool>,
/// "show_code_in_window":<bool>,"vertical_candidates":<bool>,
/// "shuangpin_preedit_pinyin":<bool>,"auto_space":<bool>}` (see
/// [`hime_set_config`] and [`hime_core::Config`]).
///
/// Before `hime_init` the default configuration is reported. Returns null
/// only if serialization fails.
#[no_mangle]
pub extern "C" fn hime_get_config() -> *mut c_char {
    let config = with_engine("hime_get_config", |slot| {
        slot.as_ref().map(|engine| engine.config).unwrap_or_default()
    });
    match serde_json::to_string(&config).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize Config");
            ptr::null_mut()
        }
    }
}

/// Apply a configuration to every live session and to all sessions created
/// afterwards. `json` is a NUL-terminated JSON object; missing fields keep
/// their defaults and out-of-range values are clamped (see
/// [`hime_core::Config::sanitized`]).
///
/// Returns `false` on a null pointer, invalid UTF-8, malformed JSON, or an
/// uninitialized engine; the stored configuration survives a failed call
/// unchanged.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_set_config(json: *const c_char) -> bool {
    if json.is_null() {
        eprintln!("hime-ffi: hime_set_config called with a null json");
        return false;
    }
    let text = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            eprintln!("hime-ffi: hime_set_config json is not valid UTF-8");
            return false;
        }
    };
    let config = match serde_json::from_str::<Config>(text) {
        Ok(config) => config.sanitized(),
        Err(e) => {
            eprintln!("hime-ffi: failed to parse config {text:?}: {e}");
            return false;
        }
    };
    with_engine("hime_set_config", |slot| match slot.as_mut() {
        None => {
            eprintln!("hime-ffi: hime_set_config before hime_init");
            false
        }
        Some(engine) => {
            engine.config = config;
            for session in engine.sessions.values_mut() {
                session.set_config(config);
            }
            true
        }
    })
}

/// List the schemes under `dir` (the `data/schemes/` layout: one folder per
/// scheme, each with a `metadata.toml` and a `*.txt` table) as a
/// NUL-terminated JSON array owned by the caller (release it with
/// [`hime_free_string`]). This is a plain filesystem read: it works at any
/// time, including before [`hime_init`]. Entries are sorted by folder name
/// and shaped like
/// `{"dir":…,"path":…,"table":…,"name":…,"describe":…,"author":…,"type":…,"max_code":…,"auto_commit":…,"auto_commit_length":…,"commit_next_code":…,"ascii_punct":…}`;
/// `dir` is the stable id, `path` is what to hand to [`hime_select_scheme`].
///
/// An unreadable directory yields `"[]"`; folders that fail to load are
/// skipped. Returns null on a null/invalid path or a serialization failure.
///
/// # Safety
/// `dir` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_scan_schemes(dir: *const c_char) -> *mut c_char {
    if dir.is_null() {
        eprintln!("hime-ffi: hime_scan_schemes called with a null dir");
        return ptr::null_mut();
    }
    let path = match unsafe { CStr::from_ptr(dir) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            eprintln!("hime-ffi: hime_scan_schemes dir is not valid UTF-8");
            return ptr::null_mut();
        }
    };
    let schemes = scan_schemes(Path::new(path));
    match serde_json::to_string(&schemes).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize the scheme list");
            ptr::null_mut()
        }
    }
}

/// Load the scheme folder at `scheme_dir` (as reported in the
/// [`hime_scan_schemes`] `path` field): its table becomes the engine
/// dictionary and its `metadata.toml` values become the engine
/// configuration, replacing user changes — that is how selecting a scheme
/// reloads the scheme defaults. `page_size`, `english_punct_after_alnum`,
/// `semicolon_quote_select`, `show_code_in_window`, `vertical_candidates`,
/// `shuangpin_preedit_pinyin` and `auto_space` are not scheme-defined and survive. Live
/// sessions keep their ids, drop any in-progress composition,
/// and are rebuilt for the new source, so a scheme can be switched while
/// typing (including between a 形码 and a 形码整句 scheme). The engine is
/// initialized on demand.
///
/// A 形码整句 scheme (`type = 3` in its metadata) decodes whole sentences and
/// additionally needs the HFNGMF n-gram model; it is located as everywhere
/// else (see `find_model_path`: the [`hime_set_model_path`] override if set,
/// then `HIME_SENTENCE_MODEL`, then the user folder
/// `~/.config/hime/sentence-ngram.hng`, then the bundled
/// `data/sentence-ngram.hng`). If that model is absent, selecting such a
/// scheme fails and leaves the engine unchanged.
///
/// A 全拼 scheme's pinyin table is read by this call: a scheme the user cannot
/// type with should not be selected, and reading it outside the engine lock
/// keeps other threads' keystrokes running while it is. A 形码 scheme's table is
/// only ever read by 反查, so this starts that read on a background thread and
/// returns (SPEC §8.4).
///
/// Returns `false` on a null/invalid path or when the folder's metadata, table
/// or (for 形码整句) model fails to load, or a 全拼/双拼 scheme's table yields no
/// candidates; the engine stays unchanged.
///
/// # Safety
/// `scheme_dir` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_select_scheme(scheme_dir: *const c_char) -> bool {
    if scheme_dir.is_null() {
        eprintln!("hime-ffi: hime_select_scheme called with a null scheme_dir");
        return false;
    }
    let path = match unsafe { CStr::from_ptr(scheme_dir) }.to_str() {
        Ok(s) => s,
        Err(_) => {
            eprintln!("hime-ffi: hime_select_scheme scheme_dir is not valid UTF-8");
            return false;
        }
    };
    let info = match load_scheme(Path::new(path)) {
        Ok(info) => info,
        Err(e) => {
            eprintln!("hime-ffi: failed to load scheme {path:?}: {e}");
            return false;
        }
    };
    // A 形码整句 (type 3) scheme decodes with the n-gram model over a sentence
    // table, a 全拼 (type 0) scheme looks pinyin words up, and every other
    // scheme is a word table. Building the source here lets a bad model or
    // word table fail the call without touching the live engine; a pinyin
    // table is checked against the shared handle below.
    let mut pinyin = pinyin_table_near(Path::new(path));
    // The learned user model is per user, not per scheme: the scheme only
    // decides whether it is used (SPEC §7.7).
    let user = if info.metadata.user_ngram { load_user_ngram() } else { None };
    let user_lex = if info.metadata.user_ngram
        && matches!(
            info.metadata.code_type,
            CodeType::Quanpin | CodeType::Shuangpin
        )
    {
        load_user_lexicon()
    } else {
        None
    };
    let (source, loaded_model) = match info.metadata.code_type {
        CodeType::XingmaSentence => {
            let Some(model) = find_model_path() else {
                eprintln!(
                    "hime-ffi: scheme {path:?} is 形码整句 but no .hng model was found (set one in the preferences 模型 page, or via HIME_SENTENCE_MODEL, or place ~/.config/hime/sentence-ngram.hng)"
                );
                return false;
            };
            let Some(table) = info.table.as_ref() else {
                eprintln!("hime-ffi: scheme {path:?} is 形码整句 but ships no table");
                return false;
            };
            match SentenceEngine::load(&model, table) {
                Ok(engine) => {
                    let engine = engine
                        .with_user_ngram(user.clone())
                        .with_delta4(hime_core::delta4::shared())
                        .with_word_lm(hime_core::word_lm::shared());
                    (EngineSource::Sentence(Arc::new(engine)), Some(model))
                }
                Err(e) => {
                    eprintln!("hime-ffi: failed to load sentence engine for {path:?}: {e}");
                    return false;
                }
            }
        }
        CodeType::Quanpin => {
            // The scheme's own table is also the reverse source, so a
            // user pinyin scheme serves 反查 in the shape schemes. The rows
            // are not read here: the shared handle built below is the one
            // place this table is ever loaded, and it is checked there.
            let Some(table) = info.table.as_ref() else {
                eprintln!("hime-ffi: scheme {path:?} is 全拼 but ships no table");
                return false;
            };
            pinyin = Some(PathBuf::from(table));
            // Whole-sentence decoding needs the n-gram model; without one
            // the scheme still types words and 简拼, so a missing model is
            // reported and not fatal here.
            let model = find_model_path().and_then(|path| match NgramModel::load(&path) {
                Ok(model) => Some((Arc::new(model), path)),
                Err(e) => {
                    eprintln!(
                        "hime-ffi: 全拼 sentence decoding is off, model {path:?} failed to load: {e}"
                    );
                    None
                }
            });
            let model_path = model.as_ref().map(|(_, path)| path.clone());
            let pins = Arc::new(PinStore::load(quanpin_pins_path()));
            let english_user = Arc::new(EnglishUserStore::load(shuangpin_english_user_path()));
            let assets = ShuangpinAssets::load_for_scheme(
                Some(Path::new(path)),
                shuangpin_tables(),
                pins,
                english_user,
            );
            (
                EngineSource::Pinyin {
                    model: model.map(|(model, _)| model),
                    assets,
                },
                model_path,
            )
        }
        CodeType::Shuangpin => {
            // A 双拼 scheme ships no lexicon: the vocabulary is the shared
            // 全拼 table, which `pinyin_table_near` resolved above, and the
            // folder must carry its spelling map (SPEC §8.5).
            let Some(spelling) = info.spelling.as_ref() else {
                eprintln!("hime-ffi: scheme {path:?} is 双拼 but ships no shuangpin.toml");
                return false;
            };
            let map = match hime_core::DoublePinyin::load(spelling) {
                Ok(map) => map,
                Err(e) => {
                    eprintln!("hime-ffi: failed to load spelling map {spelling:?}: {e}");
                    return false;
                }
            };
            if pinyin.is_none() {
                eprintln!(
                    "hime-ffi: scheme {path:?} is 双拼 but no 全拼 table was found beside the schemes"
                );
                return false;
            }
            // Whole-sentence decoding needs the n-gram model exactly as in
            // 全拼; without one the word stage still serves the window.
            let model = find_model_path().and_then(|path| match NgramModel::load(&path) {
                Ok(model) => Some((Arc::new(model), path)),
                Err(e) => {
                    eprintln!(
                        "hime-ffi: 双拼 sentence decoding is off, model {path:?} failed to load: {e}"
                    );
                    None
                }
            });
            let model_path = model.as_ref().map(|(_, path)| path.clone());
            let pins = Arc::new(PinStore::load(shuangpin_pins_path()));
            let english_user = Arc::new(EnglishUserStore::load(shuangpin_english_user_path()));
            let assets = ShuangpinAssets::load_for_scheme(
                Some(Path::new(path)),
                shuangpin_tables(),
                pins,
                english_user,
            );
            (
                EngineSource::Shuangpin {
                    map: Arc::new(map),
                    model: model.map(|(model, _)| model),
                    assets,
                },
                model_path,
            )
        }
        _ => {
            let Some(table) = info.table.as_ref() else {
                eprintln!("hime-ffi: scheme {path:?} ships no table to read");
                return false;
            };
            match Dictionary::load(table) {
                Ok(dict) => (EngineSource::Table(Arc::new(dict)), None),
                Err(e) => {
                    eprintln!("hime-ffi: failed to load dictionary {table:?}: {e}");
                    return false;
                }
            }
        }
    };
    // The key histogram follows the scheme the user typed with (SPEC §9);
    // presses recorded before any scheme loads stay unattributed.
    let scheme_dir = info.dir.clone();
    let pinyin_based =
        matches!(source, EngineSource::Pinyin { .. } | EngineSource::Shuangpin { .. });
    // Resolve the shared handle while the engine lock is held, but read the
    // table outside it: a 全拼 scheme cannot answer a single keystroke without
    // its table, so that check has to run before any of the live engine is
    // touched, and holding the lock across a load would stop the keystrokes of
    // every other thread for the same seconds.
    let shared = with_engine("hime_select_scheme", |slot| {
        shared_pinyin(slot.as_ref().and_then(|engine| engine.pinyin.as_ref()), pinyin.as_deref())
    });
    if pinyin_based && shared.as_ref().and_then(|table| table.get()).is_none() {
        // A 全拼 or 双拼 scheme types from this table, so the switch waits for
        // it and a table that offers nothing fails the call.
        eprintln!("hime-ffi: scheme {path:?} reads the 全拼 table, which offers no candidates");
        return false;
    }
    // A 形码 scheme reads this table for 反查 alone, and 反查 answers a keystroke
    // from memory only, so the read starts here, on its own thread (SPEC §8.4).
    // A handle the check above has already resolved starts nothing new.
    if let Some(handle) = shared.as_ref() {
        handle.preheat();
    }
    let switched = with_engine("hime_select_scheme", |slot| {
        // A concurrent switch can have installed another handle in between, and
        // the engine's own handle is the one to keep when it reads this table.
        let current = slot.as_ref().and_then(|engine| engine.pinyin.as_ref());
        let shared = shared_pinyin(current.or(shared.as_ref()), pinyin.as_deref());
        match slot.as_mut() {
            None => {
                let mut engine = Engine::new(source, shared);
                engine.config = info.metadata.defaults_for(engine.config);
                engine.model_path = loaded_model;
                engine.user_ngram = user;
                engine.user_lexicon = user_lex;
                engine.typing.set_scheme(&scheme_dir);
                *slot = Some(engine);
                true
            }
            Some(engine) => {
                engine.config = info.metadata.defaults_for(engine.config);
                engine.source = source;
                engine.model_path = loaded_model;
                // Learned counts still in memory are written before the handle
                // they belong to is replaced.
                if let Some(previous) = engine.user_ngram.take() {
                    previous.flush();
                }
                if let Some(previous) = engine.user_lexicon.take() {
                    previous.flush();
                }
                engine.user_ngram = user;
                engine.user_lexicon = user_lex;
                // The same handle serves 反查 and every 全拼 session, so a
                // table already loaded for one of them is never loaded again.
                engine.pinyin = shared;
                engine.typing.set_scheme(&scheme_dir);
                engine.rebuild_sessions();
                engine.typing.flush();
                true
            }
        }
    });
    switched
}

/// The shared pinyin handle for `table`: `current` when it already reads that
/// same file, so a scheme switch between shape schemes, or back to 全拼, keeps
/// the loaded table instead of paying for it again (SPEC §8.4). `None` when the
/// selected scheme's folder has no pinyin table at all.
fn shared_pinyin(
    current: Option<&Arc<SharedPinyin>>,
    table: Option<&Path>,
) -> Option<Arc<SharedPinyin>> {
    if let (Some(handle), Some(path)) = (current, table) {
        if handle.path() == path {
            return Some(Arc::clone(handle));
        }
    }
    table.map(|path| Arc::new(SharedPinyin::new(path.to_path_buf())))
}

/// Load the shared user model when the data folder resolves. A file the
/// loader rejects still yields a handle: it reports the error and blocks
/// writes, so the panel can offer a clear instead of silently overwriting.
fn load_user_ngram() -> Option<Arc<UserNgram>> {
    let path = user_ngram_path()?;
    Some(Arc::new(UserNgram::load(path)))
}

fn load_user_lexicon() -> Option<Arc<UserLexicon>> {
    let path = user_lexicon_path()?;
    Some(Arc::new(UserLexicon::load(path)))
}

/// Path of the user's scheme folder `<data-dir>/schemes` (SPEC §5.2), where
/// user schemes sit beside the bundled `data/schemes/`, as a NUL-terminated
/// string owned by the caller (release it with [`hime_free_string`]). A
/// plain path query that works at any time, including before [`hime_init`].
/// Returns null when no data folder can be resolved.
#[no_mangle]
pub extern "C" fn hime_schemes_dir() -> *mut c_char {
    let Some(dir) = schemes_dir() else { return ptr::null_mut() };
    match CString::new(dir.as_os_str().to_string_lossy().into_owned()) {
        Ok(s) => s.into_raw(),
        Err(_) => {
            eprintln!("hime-ffi: schemes dir {dir:?} is not representable as a C string");
            ptr::null_mut()
        }
    }
}

/// Create the user data folder and its `schemes` subfolder when absent
/// (SPEC §5.2); a model file is never created or touched. Call it before
/// pointing the user at those folders. Returns false when no location can
/// be resolved or the filesystem fails.
#[no_mangle]
pub extern "C" fn hime_ensure_data_dir() -> bool {
    match ensure_config_layout() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("hime-ffi: hime_ensure_data_dir failed: {e}");
            false
        }
    }
}

/// Set or clear the process-wide user data directory override. Thread-safe
/// replacement for `HIME_CONFIG_HOME` on mobile platforms (Android). Passing
/// `NULL` or an empty string clears the override.
///
/// # Safety
/// `path` must be null or point to a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hime_set_data_dir(path: *const c_char) -> bool {
    let value = if path.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(path) }.to_str() {
            Ok("") => None,
            Ok(s) => Some(PathBuf::from(s)),
            Err(_) => {
                eprintln!("hime-ffi: hime_set_data_dir path is not valid UTF-8");
                return false;
            }
        }
    };
    catch_unwind(AssertUnwindSafe(|| {
        set_config_dir_override(value);
        reload_switchless_settings_from_disk();
        true
    }))
    .unwrap_or(false)
}

/// Set or clear the process-wide bundled resources root (`<dir>/schemes`,
/// `<dir>/shuangpin`, `<dir>/corpus`). Passing `NULL` or an empty string clears
/// the override.
///
/// # Safety
/// `path` must be null or point to a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hime_set_bundled_dir(path: *const c_char) -> bool {
    let value = if path.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(path) }.to_str() {
            Ok("") => None,
            Ok(s) => Some(PathBuf::from(s)),
            Err(_) => {
                eprintln!("hime-ffi: hime_set_bundled_dir path is not valid UTF-8");
                return false;
            }
        }
    };
    catch_unwind(AssertUnwindSafe(|| {
        set_bundled_dir_override(value);
        true
    }))
    .unwrap_or(false)
}

/// Ensure a valid `.hidx` mmap index exists beside `table_path`, building it
/// atomically when absent or stale. Returns `true` when the index is ready.
///
/// # Safety
/// `table_path` must be null or point to a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hime_ensure_pinyin_index(table_path: *const c_char) -> bool {
    if table_path.is_null() {
        return false;
    }
    let path = match unsafe { CStr::from_ptr(table_path) }.to_str() {
        Ok(s) if !s.is_empty() => s,
        _ => {
            eprintln!("hime-ffi: hime_ensure_pinyin_index received empty or invalid UTF-8 path");
            return false;
        }
    };
    match catch_unwind(AssertUnwindSafe(|| PinyinLexicon::ensure_index(path))) {
        Ok(Ok(_)) => true,
        Ok(Err(e)) => {
            eprintln!("hime-ffi: hime_ensure_pinyin_index({path:?}) failed: {e}");
            false
        }
        Err(_) => {
            eprintln!("hime-ffi: panic in hime_ensure_pinyin_index");
            false
        }
    }
}

/// Point the whole-sentence engine at one explicit `.hng` model file (the
/// preferences 模型 page, SPEC §7.5). `path` is a NUL-terminated path to an
/// existing readable file; null or an empty string clears the override and
/// restores automatic discovery (see [`hime_core::ngram::find_model_path`]).
/// The override is authoritative while set. It takes effect on the next
/// scheme load; the running engine keeps its already-mapped model, so a
/// shell applies a change by selecting the scheme again.
///
/// Returns false on invalid UTF-8 or when `path` names no existing file; a
/// failed call leaves the stored override unchanged.
///
/// # Safety
/// `path` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_set_model_path(path: *const c_char) -> bool {
    let text = if path.is_null() {
        ""
    } else {
        match unsafe { CStr::from_ptr(path) }.to_str() {
            Ok(s) => s,
            Err(_) => {
                eprintln!("hime-ffi: hime_set_model_path path is not valid UTF-8");
                return false;
            }
        }
    };
    if text.is_empty() {
        set_model_override(None);
        return true;
    }
    let candidate = Path::new(text);
    if !candidate.is_file() {
        eprintln!("hime-ffi: hime_set_model_path: no readable file at {text}");
        return false;
    }
    set_model_override(Some(candidate.to_path_buf()));
    true
}

/// Describe the whole-sentence n-gram model for the preferences 模型 page
/// (SPEC §7.5), as a NUL-terminated JSON string owned by the caller (release
/// it with [`hime_free_string`]). The shape is
/// `{"online":<bool>,"override_path":…,"default_path":…,"path":…,"error":…,
/// "modified_secs":…,"info":{…}|null}`:
///
/// - `online` is true exactly while the loaded engine decodes with the
///   model: a 形码整句 scheme, or a 全拼 scheme whose `.hng` loaded (面板显示
///   onAir/offLine);
/// - `override_path` / `default_path` report the [`hime_set_model_path`]
///   override and `<data-dir>/sentence-ngram.hng` when set/resolvable;
/// - `path`, `error`, `modified_secs` and `info` describe the file the
///   engine loaded, or (while offline) the file discovery resolves today;
///   `info` carries the header fields (`format`, `header_version`, `order`,
///   `vocab`, `hot_limit`, `bi_rows`, `tri_rows`, `code_bits`,
///   `code_range_oct`, `file_bytes`, `build_id`, `meta`) and is null when no
///   file loaded, with the reason in `error`.
///
/// Works before [`hime_init`] (then `online` is false). Returns null only
/// on a serialization failure.
#[no_mangle]
pub extern "C" fn hime_model_status() -> *mut c_char {
    let (online, loaded) = with_engine("hime_model_status", |slot| match slot.as_ref() {
        Some(engine) => {
            (
                matches!(
                    engine.source,
                    EngineSource::Sentence(_)
                        | EngineSource::Pinyin { model: Some(_), .. }
                        | EngineSource::Shuangpin { model: Some(_), .. }
                ),
                engine.model_path.clone(),
            )
        }
        None => (false, None),
    });
    let probe = probe_model(loaded.as_deref());
    let mut value = match serde_json::to_value(&probe) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("hime-ffi: failed to serialize the model status");
            return ptr::null_mut();
        }
    };
    value["online"] = serde_json::Value::Bool(online);
    match CString::new(value.to_string()) {
        Ok(s) => s.into_raw(),
        Err(_) => {
            eprintln!("hime-ffi: model status contains an interior NUL");
            ptr::null_mut()
        }
    }
}

/// Describe the official ModelScope model catalog and the local installation
/// status of every model (`sentence-ngram.hng2`, `sentence-delta4.h4d`, and
/// `word-ngram.hwng`) as a NUL-terminated JSON string owned by the caller
/// (release with [`hime_free_string`]). Purely local filesystem + header
/// inspection; makes no network requests.
#[no_mangle]
pub extern "C" fn hime_models_status() -> *mut c_char {
    let outcome = catch_unwind(AssertUnwindSafe(models_status));
    let status = match outcome {
        Ok(status) => status,
        Err(_) => {
            eprintln!("hime-ffi: panic in hime_models_status");
            return ptr::null_mut();
        }
    };
    match serde_json::to_string(&status)
        .ok()
        .and_then(|json| CString::new(json).ok())
    {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize hime_models_status");
            ptr::null_mut()
        }
    }
}

/// Validate and import one model file (`.hng2`, `.hng`, `.hwng`, or `.h4d`) or
/// a directory of model files into `<user-data-dir>`. `json` is
/// `{"path":"...","move_file":false,"expected_id":null}` (`move_file` and
/// `expected_id` are optional). Returns a NUL-terminated JSON string
/// `{"ok":bool,"error":string|null,"imported":[{"id","file_name","target_path","file_bytes"}]}`
/// owned by the caller (release with [`hime_free_string`]).
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_import_model(json: *const c_char) -> *mut c_char {
    #[derive(serde::Deserialize)]
    struct Request {
        path: String,
        #[serde(default)]
        move_file: bool,
        #[serde(default)]
        expected_id: Option<String>,
    }
    let Some(req) = (unsafe { parse_json_arg::<Request>("hime_import_model", json) }) else {
        return ptr::null_mut();
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        import_model_path(Path::new(&req.path), req.move_file, req.expected_id.as_deref())
    }));
    let report = match outcome {
        Ok(report) => report,
        Err(_) => {
            eprintln!("hime-ffi: panic in hime_import_model");
            return ptr::null_mut();
        }
    };
    match serde_json::to_string(&report)
        .ok()
        .and_then(|json| CString::new(json).ok())
    {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize hime_import_model result");
            ptr::null_mut()
        }
    }
}

/// Remove one installed model (`"sentence_ngram"`, `"sentence_delta4"`, or
/// `"word_ngram"`) or all installed models (`NULL`, `""`, or `"all"`) from
/// `<user-data-dir>`. Returns a NUL-terminated JSON string
/// `{"ok":bool,"error":string|null,"removed":[...]}` owned by the caller
/// (release with [`hime_free_string`]).
///
/// # Safety
/// `id` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_remove_model(id: *const c_char) -> *mut c_char {
    let target = if id.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(id) }.to_str() {
            Ok(s) => Some(s),
            Err(_) => {
                eprintln!("hime-ffi: hime_remove_model id is not valid UTF-8");
                return ptr::null_mut();
            }
        }
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| remove_installed_models(target)));
    let report = match outcome {
        Ok(report) => report,
        Err(_) => {
            eprintln!("hime-ffi: panic in hime_remove_model");
            return ptr::null_mut();
        }
    };
    match serde_json::to_string(&report)
        .ok()
        .and_then(|json| CString::new(json).ok())
    {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize hime_remove_model result");
            ptr::null_mut()
        }
    }
}

/// Describe the whole-sentence rerank assets for the preferences 整句重排 page:
/// the char 4-gram delta table (`.h4d`), the 形码整句 word-edge graph, and the
/// session Cache LM (plan Phase 2 items 2/3, SPEC §7.3/§7.7). Returned as a
/// NUL-terminated JSON string owned by the caller (release it with
/// [`hime_free_string`]). The shape is
///
/// ```text
/// {"delta4":{"enabled":bool,"path":…,"loaded":bool,"error":…,
///            "info":{"vocab","entries","bytes","beta"}|null},
///  "word_edges":{"active":bool,"entries":n,"word_edges":n,
///                "from_sidecar":bool,"has_association":bool,
///                "max_code_length":n,"source":…}|null,
///  "cache_lm":{"active":bool,"enabled":bool,"window":n,"max_tracked":n,
///              "bonus":f64,"characters":n,"total":n,
///              "top":[{"char","count"}]}}
/// ```
///
/// - `delta4.enabled` is false when `HIME_DELTA4=none`; `path` is the file the
///   override or discovery resolves (whether or not it exists); `info` is the
///   header summary of the mapped table, and is null while nothing is mapped
///   (with the reason in `error`). Loading is lazy — the table is mapped on
///   the first sentence decode — so `loaded` can be false on a fresh process.
/// - `word_edges` describes the selected scheme's sentence graph; null for a
///   scheme with no whole-sentence stage. `active` is true exactly for a
///   形码整句 scheme (the graph is the candidate source).
/// - `cache_lm` is always present: `enabled` mirrors `HIME_CACHE_LM`, `active`
///   reports whether the selected scheme's sessions hold a cache, and `top`
///   lists the live characters of the most recently created session (empty
///   when no session exists yet).
///
/// Works before [`hime_init`] (then `word_edges` is null and `cache_lm.active`
/// is false). Returns null only on a serialization failure.
#[no_mangle]
pub extern "C" fn hime_rerank_status() -> *mut c_char {
    let (sentence, cache) = with_engine("hime_rerank_status", |slot| match slot.as_ref() {
        Some(engine) => {
            let sentence = match &engine.source {
                EngineSource::Sentence(sentence) => Some(Arc::clone(sentence)),
                _ => None,
            };
            // The newest session is the one the user is typing in; its cache
            // is the live readout. Sessions share ids monotonically.
            let cache = engine
                .sessions
                .iter()
                .max_by_key(|(id, _)| **id)
                .and_then(|(_, session)| session.cache_lm().cloned());
            (sentence, cache)
        }
        None => (None, None),
    });

    let delta4 = delta4_status();
    let word_lm = word_lm_status();
    let word_edges = sentence.as_ref().map(|engine| engine.lexicon_status());

    let cache_lm = {
        let mut top = Vec::new();
        let (mut characters, mut total) = (0u64, 0u64);
        let active = cache.is_some();
        if let Some(cache) = cache.as_deref() {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            characters = cache.len() as u64;
            total = cache.total();
            top = cache
                .top(12)
                .into_iter()
                .map(|(ch, count)| {
                    serde_json::json!({"char": ch.to_string(), "count": count})
                })
                .collect();
        }
        serde_json::json!({
            "active": active,
            "enabled": hime_core::cache_lm::enabled(),
            "window": hime_core::cache_lm::WINDOW,
            "max_tracked": hime_core::cache_lm::MAX_TRACKED,
            "bonus": hime_core::cache_lm::BONUS,
            "characters": characters,
            "total": total,
            "top": top,
        })
    };

    let value = serde_json::json!({
        "delta4": delta4,
        "word_lm": word_lm,
        "word_edges": word_edges,
        "cache_lm": cache_lm,
    });
    match serde_json::to_string(&value).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize the rerank status");
            ptr::null_mut()
        }
    }
}

/// The delta 4-gram half of [`hime_rerank_status`].
fn delta4_status() -> serde_json::Value {
    let path = hime_core::delta4::resolve_path();
    let loaded = hime_core::delta4::loaded();
    let info = loaded.as_ref().map(|table| table.info());
    let error = if !hime_core::delta4::enabled() {
        Some("rerank off: HIME_DELTA4 is set to none/0/off".to_string())
    } else if loaded.is_none() {
        Some(match path {
            Some(_) => "the table has not been mapped yet (it loads on the first sentence decode)"
                .to_string(),
            None => "no .h4d table found (searched HIME_DELTA4, the data folder beside \
                     the model, and the bundled data)"
                .to_string(),
        })
    } else {
        None
    };
    serde_json::json!({
        "enabled": hime_core::delta4::enabled(),
        "path": path.map(|path| path.display().to_string()),
        "loaded": loaded.is_some(),
        "error": error,
        "info": info,
    })
}

/// The word-level `.hwng` model half of [`hime_rerank_status`].
fn word_lm_status() -> serde_json::Value {
    let enabled = hime_core::word_lm::enabled();
    let path = hime_core::word_lm::resolve_path();
    let loaded = hime_core::word_lm::loaded();
    let (info, error) = if !enabled {
        (None, Some("word LM off: HIME_WORD_LM is set to none/0/off".to_string()))
    } else if let Some(model) = loaded.as_ref() {
        (Some(model.info()), None)
    } else if let Some(ref file) = path {
        // Probe header metadata directly (zero-copy mmap header read) so the
        // settings UI immediately displays order, vocab size, and file size
        // right after download/import, while `loaded` truthfully stays false
        // until the first sentence decode maps it into the shared cache.
        match hime_core::word_lm::WordNgramModel::load(file) {
            Ok(model) => (Some(model.info()), None),
            Err(e) => (None, Some(e.to_string())),
        }
    } else {
        (
            None,
            Some(
                "no .hwng word model found (searched HIME_WORD_LM, the data folder \
                 beside the model, and the bundled data)"
                    .to_string(),
            ),
        )
    };
    serde_json::json!({
        "enabled": enabled,
        "path": path.map(|path| path.display().to_string()),
        "loaded": loaded.is_some(),
        "error": error,
        "info": info,
    })
}

/// Describe the learned user n-gram model for the preferences 用户模型 page
/// (SPEC §7.7), as a NUL-terminated JSON string owned by the caller (release
/// it with [`hime_free_string`]). The shape is
/// `{"active":<bool>,"path":…,"folder":…,"info":{…}}`:
///
/// - `active` is true exactly while the selected scheme declares
///   `user_ngram = true`, i.e. while commits are learned and blended;
/// - `path` is `<data-dir>/userNgram/user.hng` (the folder is reported
///   beside it for the "open folder" action);
/// - `info` carries the model's statistics (`format`, `storage`, `exists`,
///   `file_bytes`, `modified_secs`, `unigrams`, `bigrams`, `trigrams`,
///   `vocab`, `unigram_total`, `built_unixtime`) and `error` when the file
///   could not be read. It is null only when no data folder resolves.
///
/// Works before [`hime_init`] (then `active` is false). Returns null only on
/// a serialization failure.
#[no_mangle]
pub extern "C" fn hime_user_ngram_status() -> *mut c_char {
    let (active, model) = with_engine("hime_user_ngram_status", |slot| match slot.as_ref() {
        Some(engine) => (
            engine.config.user_ngram && engine.user_ngram.is_some(),
            engine.user_ngram.clone(),
        ),
        None => (false, None),
    });
    let model = model.or_else(|| load_user_ngram());
    let (path, folder) = match user_ngram_path() {
        Some(path) => (
            path.display().to_string(),
            path.parent().map(|dir| dir.display().to_string()),
        ),
        None => (String::new(), None),
    };
    let value = serde_json::json!({
        "active": active,
        "path": path,
        "folder": folder,
        "info": model.as_deref().map(UserNgram::info),
    });
    match CString::new(value.to_string()) {
        Ok(s) => s.into_raw(),
        Err(_) => {
            eprintln!("hime-ffi: user model status contains an interior NUL");
            ptr::null_mut()
        }
    }
}

/// Query one table of the learned user model (SPEC §7.7). `json` is a
/// NUL-terminated object `{"scope":"char"|"bigram"|"trigram",
/// "query":<substring>,"limit":<n>,"offset":<n>}`; missing fields default to
/// the character table, no filter, 100 rows and no offset. Returns
/// `{"scope":…,"total":<matching rows>,"entries":[{"scope","key","prev2",
/// "prev","text","count","total"}],"info":{…}}` — `total` on each entry is
/// the context's own total, so a row can render `count / total`.
///
/// Returns null on a null/invalid pointer, malformed JSON or a serialization
/// failure; an unusable request yields `"total":0` instead.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_user_ngram_query(json: *const c_char) -> *mut c_char {
    let Some(request) = (unsafe { parse_json_arg::<UserNgramQuery>("hime_user_ngram_query", json) })
    else {
        return ptr::null_mut();
    };
    let model = user_ngram_handle();
    let result = match model {
        Some(model) => model.query(&request),
        None => return ptr::null_mut(),
    };
    match serde_json::to_string(&result).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize the user model query");
            ptr::null_mut()
        }
    }
}

/// Apply one edit to the learned user model and save it immediately (SPEC
/// §7.7). `json` is a NUL-terminated object `{"action":"add"|"set"|"delete"|
/// "clear","scope":"char"|"bigram"|"trigram","prev2":<char>,"prev":<char>,
/// "text":<char>,"count":<n>}`. `add` increments by `count` (0 means 1),
/// `set` replaces the count (0 deletes), `delete` removes the entry, and
/// `clear` wipes the whole model, which also unblocks a file the loader
/// rejected. Returns false on a null/invalid pointer, malformed JSON, a text
/// that is not exactly one storable character, or a model whose file is
/// unreadable (clear it first); the running engine sees the change on the
/// next query.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_user_ngram_edit(json: *const c_char) -> bool {
    let Some(edit) = (unsafe { parse_json_arg::<UserNgramEdit>("hime_user_ngram_edit", json) })
    else {
        return false;
    };
    let Some(model) = user_ngram_handle() else { return false };
    match model.edit(&edit) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("hime-ffi: hime_user_ngram_edit failed: {e}");
            false
        }
    }
}

/// Create the `userNgram` folder under the data directory (SPEC §7.7) and
/// return the model path as a NUL-terminated string owned by the caller
/// (release it with [`hime_free_string`]). The model file itself appears on
/// the first save. Returns null when no data folder resolves.
#[no_mangle]
pub extern "C" fn hime_user_ngram_ensure_dir() -> *mut c_char {
    match ensure_user_ngram_dir() {
        Ok(path) => match CString::new(path.as_os_str().to_string_lossy().into_owned()) {
            Ok(s) => s.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        Err(e) => {
            eprintln!("hime-ffi: hime_user_ngram_ensure_dir failed: {e}");
            ptr::null_mut()
        }
    }
}

/// Save the learned user model now (throttled saves happen while typing; a
/// session end or an app quit should call this). Returns false when nothing
/// could be written because the file is unreadable.
#[no_mangle]
pub extern "C" fn hime_user_ngram_save() -> bool {
    match user_ngram_handle() {
        Some(model) => match model.save() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("hime-ffi: hime_user_ngram_save failed: {e}");
                false
            }
        },
        None => false,
    }
}

/// The model the management calls act on: the engine's live handle when the
/// selected scheme learned anything, or a fresh load of the same file, so the
/// panel can read and edit before any scheme is selected.
fn user_ngram_handle() -> Option<Arc<UserNgram>> {
    let live = with_engine("user_ngram_handle", |slot| {
        slot.as_ref().and_then(|engine| engine.user_ngram.clone())
    });
    live.or_else(load_user_ngram)
}

fn user_lexicon_handle() -> Option<Arc<UserLexicon>> {
    let live = with_engine("user_lexicon_handle", |slot| {
        slot.as_ref().and_then(|engine| engine.user_lexicon.clone())
    });
    live.or_else(load_user_lexicon)
}

/// Describe the dynamic word-level user lexicon (Hime-BMR) as JSON:
/// `{"active":bool,"path":…,"folder":…,"info":{…}|null}`.
/// `active` is true while the selected Quanpin or Shuangpin scheme enables
/// user learning (`user_ngram = true`).
#[no_mangle]
pub extern "C" fn hime_user_lexicon_status() -> *mut c_char {
    let (active, lex) = with_engine("hime_user_lexicon_status", |slot| match slot.as_ref() {
        Some(engine) => (
            engine.config.user_ngram && engine.user_lexicon.is_some(),
            engine.user_lexicon.clone(),
        ),
        None => (false, None),
    });
    let lex = lex.or_else(load_user_lexicon);
    let (path, folder) = match user_lexicon_path() {
        Some(path) => (
            path.display().to_string(),
            path.parent().map(|dir| dir.display().to_string()),
        ),
        None => (String::new(), None),
    };
    let value = serde_json::json!({
        "active": active,
        "path": path,
        "folder": folder,
        "info": lex.as_deref().map(UserLexicon::info),
    });
    match CString::new(value.to_string()) {
        Ok(s) => s.into_raw(),
        Err(_) => {
            eprintln!("hime-ffi: user lexicon status contains an interior NUL");
            ptr::null_mut()
        }
    }
}

/// Query dynamic user lexicon entries (`{"query":…,"limit":n,"offset":n}`).
/// Returns `{"total":n,"entries":[…],"info":{…}}`. Release with
/// [`hime_free_string`].
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_user_lexicon_query(json: *const c_char) -> *mut c_char {
    let Some(request) =
        (unsafe { parse_json_arg::<UserLexiconQuery>("hime_user_lexicon_query", json) })
    else {
        return ptr::null_mut();
    };
    let Some(lex) = user_lexicon_handle() else {
        return ptr::null_mut();
    };
    let result = lex.query(&request);
    match serde_json::to_string(&result)
        .ok()
        .and_then(|json| CString::new(json).ok())
    {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize user lexicon query");
            ptr::null_mut()
        }
    }
}

/// Apply one edit (`add` / `set` / `delete` / `clear`) to the dynamic user
/// lexicon and persist immediately.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_user_lexicon_edit(json: *const c_char) -> bool {
    let Some(edit) =
        (unsafe { parse_json_arg::<UserLexiconEdit>("hime_user_lexicon_edit", json) })
    else {
        return false;
    };
    let Some(lex) = user_lexicon_handle() else {
        return false;
    };
    match lex.edit(&edit) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("hime-ffi: hime_user_lexicon_edit failed: {e}");
            false
        }
    }
}

/// Create `<data-dir>/userDict` when absent and return the user lexicon file
/// path (release with [`hime_free_string`]).
#[no_mangle]
pub extern "C" fn hime_user_lexicon_ensure_dir() -> *mut c_char {
    match ensure_user_lexicon_dir() {
        Ok(path) => match CString::new(path.as_os_str().to_string_lossy().into_owned()) {
            Ok(s) => s.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        Err(e) => {
            eprintln!("hime-ffi: hime_user_lexicon_ensure_dir failed: {e}");
            ptr::null_mut()
        }
    }
}

/// Save the dynamic user lexicon to disk now. Returns false if unreadable.
#[no_mangle]
pub extern "C" fn hime_user_lexicon_save() -> bool {
    match user_lexicon_handle() {
        Some(lex) => match lex.save() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("hime-ffi: hime_user_lexicon_save failed: {e}");
                false
            }
        },
        None => false,
    }
}

/// The corpus shipped beside the app, or the repo copy during development.
fn eval_corpus_path() -> Option<PathBuf> {
    if let Some(bundled) = bundled_dir_override() {
        let path = bundled.join("corpus/sentences.jsonl");
        if path.is_file() {
            return Some(path);
        }
    }
    // The bundle puts it at Contents/Resources/corpus/sentences.jsonl; the
    // binary lives at Contents/MacOS/Hime.
    if let Some(exe) = std::env::current_exe().ok() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("../Resources/corpus/sentences.jsonl");
            if bundled.is_file() {
                return Some(bundled);
            }
        }
    }
    let repo = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../data/corpus/sentences.jsonl"
    ));
    repo.is_file().then_some(repo)
}

/// The scheme folders the evaluation may score: the app's bundled schemes plus
/// any the user added under the data folder, bundled first.
///
/// The panel must list the bundled 全拼 and 形码整句 even when the user folder
/// is empty (the usual case — the data folder only holds user additions), so
/// resolution cannot rely on [`schemes_dir`] alone.
fn eval_scheme_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(bundled) = bundled_dir_override() {
        let schemes = bundled.join("schemes");
        if schemes.is_dir() {
            roots.push(schemes);
        }
    }
    // The bundle puts schemes at Contents/Resources/schemes; the binary lives
    // at Contents/MacOS/Hime.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("../Resources/schemes");
            if bundled.is_dir() {
                roots.push(bundled);
            }
        }
    }
    // The repository copy, so the CLI and the tests score the same folders.
    let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/schemes"));
    if repo.is_dir() {
        roots.push(repo);
    }
    if let Some(user) = schemes_dir().filter(|dir| dir.is_dir()) {
        roots.push(user);
    }
    roots
}

/// Every whole-sentence scheme across [`eval_scheme_roots`], by folder name.
fn eval_schemes() -> Vec<hime_core::SchemeInfo> {
    let mut seen = std::collections::HashSet::new();
    let mut schemes = Vec::new();
    for root in eval_scheme_roots() {
        for info in scan_schemes(&root) {
            if !matches!(
                info.metadata.code_type,
                CodeType::Quanpin | CodeType::XingmaSentence
            ) {
                continue;
            }
            if seen.insert(info.dir.clone()) {
                schemes.push(info);
            }
        }
    }
    schemes
}

/// The 全拼 table to score a 全拼 scheme against: the scheme's own table when
/// it ships one, else the shared table beside the schemes, else the engine's
/// live handle. A 全拼 scheme folder normally carries its table, so a user
/// scheme folder works on its own without a bundled copy.
fn eval_pinyin_table(info: &hime_core::SchemeInfo) -> Option<PathBuf> {
    if let Some(table) = info.table.as_deref() {
        let path = PathBuf::from(table);
        if path.is_file() {
            return Some(path);
        }
    }
    for root in eval_scheme_roots() {
        if let Ok(shared) = load_scheme(&root.join("pinyin")) {
            if let Some(table) = shared.table {
                let path = PathBuf::from(table);
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    with_engine("eval_pinyin_table", |slot| {
        slot.as_ref()
            .and_then(|engine| engine.pinyin.as_ref())
            .map(|shared| shared.path().to_path_buf())
            .filter(|path| path.is_file())
    })
}

/// One scheme the evaluation can score, as the panel's list shows it.
#[derive(serde::Serialize)]
struct EvalScheme {
    dir: String,
    name: String,
    code_type: u8,
}

/// List the schemes a whole-sentence evaluation can score, as a NUL-terminated
/// JSON string owned by the caller (release it with [`hime_free_string`]).
///
/// Shape: `{"corpus":<path|null>,"corpus_lines":<n|null>,"model":<path|null>,
/// "schemes":[{"dir","name","code_type"}]}`. Only 全拼 and 形码整句 schemes
/// appear; a word-table scheme has no whole-sentence stage to measure.
#[no_mangle]
pub extern "C" fn hime_eval_status() -> *mut c_char {
    let corpus = eval_corpus_path();
    let corpus_lines = corpus
        .as_deref()
        .and_then(|path| load_corpus(path).ok())
        .map(|entries| entries.len());
    let model = find_model_path();
    let schemes: Vec<EvalScheme> = eval_schemes()
        .into_iter()
        .map(|info| EvalScheme {
            dir: info.dir,
            name: info.metadata.name,
            code_type: u8::from(info.metadata.code_type),
        })
        .collect();
    let value = serde_json::json!({
        "corpus": corpus.map(|path| path.display().to_string()),
        "corpus_lines": corpus_lines,
        "model": model.map(|path| path.display().to_string()),
        "schemes": schemes,
    });
    match serde_json::to_string(&value).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => ptr::null_mut(),
    }
}

/// Score one scheme over the evaluation corpus (SPEC §11), as a NUL-terminated
/// JSON string owned by the caller (release it with [`hime_free_string`]).
///
/// `json` is `{"scheme":"<dir>","limit":<n optional>,"model":<path optional>}`.
/// The learned user model is never loaded, so the number describes the scheme
/// and the n-gram model alone. Returns null on a null/invalid pointer, an
/// unknown scheme, or a scheme with no whole-sentence stage; the reason is
/// written to stderr.
///
/// This call decodes the whole corpus and takes seconds, so a shell should call
/// it from a background thread, never from a key handler.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_eval_run(json: *const c_char) -> *mut c_char {
    #[derive(serde::Deserialize)]
    struct Request {
        scheme: String,
        #[serde(default)]
        limit: usize,
        #[serde(default)]
        model: Option<String>,
    }
    let Some(request) =
        (unsafe { parse_json_arg::<Request>("hime_eval_run", json) })
    else {
        return ptr::null_mut();
    };
    let Some(model) = eval_model_path(request.model.as_deref()) else {
        eprintln!("hime-ffi: hime_eval_run: no n-gram model");
        return ptr::null_mut();
    };
    let Some((report, corpus)) = eval_score(&request.scheme, request.limit, &model) else {
        return ptr::null_mut();
    };
    let value = serde_json::json!({
        "scheme": report.scheme,        "name": report.name,
        "code_type": u8::from(report.code_type),
        "total": report.total,
        "unencodable": report.unencodable,
        "top1": report.top1,
        "top5": report.top5,
        "top_any": report.top_any,
        "top1_percent": report.top1_percent(),
        "top5_percent": report.top5_percent(),
        "top_any_percent": report.top_any_percent(),
        "cer": report.cer,
        "cer_percent": report.cer_percent(),
        "mean_keys_per_char": report.mean_keys_per_char,
        "mean_equiv_per_key": report.mean_equiv_per_key,
        "model": model.display().to_string(),
        "corpus": corpus.display().to_string(),
        "misses": report.miss_count(),
        "unencodable_examples": report.unencodable_examples,
    });
    match serde_json::to_string(&value).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => ptr::null_mut(),
    }
}

/// The model a request scores with: the path it names, else the one the engine
/// resolves (SPEC §7.5).
fn eval_model_path(model: Option<&str>) -> Option<PathBuf> {
    model.map(PathBuf::from).or_else(find_model_path)
}

/// Score one scheme and remember its 错句 for [`hime_eval_export`]. The second
/// value is the corpus file the report scored. `None` means the scheme, the
/// table, the corpus or the model could not be used; the reason goes to stderr,
/// and the C entry points answer with null.
fn eval_score(scheme: &str, limit: usize, model: &Path) -> Option<(EvalReport, PathBuf)> {
    let info = match eval_schemes().into_iter().find(|info| info.dir == scheme) {
        Some(info) => info,
        None => {
            eprintln!("hime-ffi: eval: no whole-sentence scheme {scheme:?}");
            return None;
        }
    };
    let Some(pinyin) = eval_pinyin_table(&info) else {
        eprintln!("hime-ffi: eval: no 全拼 table");
        return None;
    };
    let Some(corpus) = eval_corpus_path() else {
        eprintln!("hime-ffi: eval: no evaluation corpus");
        return None;
    };
    let mut entries = match load_corpus(&corpus) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("hime-ffi: eval: {e}");
            return None;
        }
    };
    if limit > 0 && limit < entries.len() {
        entries.truncate(limit);
    }
    let evaluator = match Evaluator::load(&info, &pinyin, model) {
        Ok(evaluator) => evaluator,
        Err(e) => {
            eprintln!("hime-ffi: eval: {scheme}: {e}");
            return None;
        }
    };
    let report = evaluator.run(&entries, &mut |_, _| {});
    remember_misses(scheme, model, limit, &report);
    Some((report, corpus))
}

/// 错句导出：write the sentences whose first candidate was wrong to a TSV file
/// (SPEC §11.3), as a NUL-terminated JSON string owned by the caller (release
/// it with [`hime_free_string`]).
///
/// `json` is
/// `{"scheme":"<dir>","path":"<file>","limit":<n optional>,"model":<path optional>}`.
/// The file has one line per 错句 — the corpus order is kept — with four
/// columns: 原句, 编码串, 实际首选, 正确候选实际排位 (`0` when the expected
/// sentence is not among the candidates at all). Lines the scheme cannot encode
/// have no keys and no first candidate, so they get no row.
///
/// When this process already scored that scheme with the same model and limit,
/// the cached rows are written, so the file matches the 首选率 on screen and no
/// corpus is decoded a second time; otherwise the scheme is scored first. Either
/// way this call can take as long as [`hime_eval_run`]: call it from a
/// background thread.
///
/// Returns `{"scheme","path","misses":<rows>}`. Returns null on a null/invalid
/// pointer, an empty path, an unscoreable scheme or a failed write; the reason
/// is written to stderr.
///
/// # Safety
/// `json` must be null or point to a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn hime_eval_export(json: *const c_char) -> *mut c_char {
    #[derive(serde::Deserialize)]
    struct Request {
        scheme: String,
        path: String,
        #[serde(default)]
        limit: usize,
        #[serde(default)]
        model: Option<String>,
    }
    let Some(request) =
        (unsafe { parse_json_arg::<Request>("hime_eval_export", json) })
    else {
        return ptr::null_mut();
    };
    if request.path.is_empty() {
        eprintln!("hime-ffi: hime_eval_export: no output path");
        return ptr::null_mut();
    }
    let Some(model) = eval_model_path(request.model.as_deref()) else {
        eprintln!("hime-ffi: hime_eval_export: no n-gram model");
        return ptr::null_mut();
    };
    let (text, misses) = match cached_misses(&request.scheme, &model, request.limit) {
        Some(text) => {
            let misses = text.lines().count().saturating_sub(1);
            (text, misses)
        }
        None => match eval_score(&request.scheme, request.limit, &model) {
            Some((report, _)) => (report.misses_tsv(), report.miss_count()),
            None => return ptr::null_mut(),
        },
    };
    if let Err(e) = std::fs::write(&request.path, text) {
        eprintln!(
            "hime-ffi: hime_eval_export: write {}: {e}",
            Path::new(&request.path).display()
        );
        return ptr::null_mut();
    }
    let value = serde_json::json!({
        "scheme": request.scheme,
        "path": request.path,
        "misses": misses,
    });
    match serde_json::to_string(&value).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => ptr::null_mut(),
    }
}

/// The 错句 of the last run this process scored, per scheme.
///
/// Exporting is a follow-up to a score the panel already shows, and a full 全拼
/// run takes about a minute (SPEC §11.3), so re-decoding the corpus to answer a
/// save would be the whole cost of the feature. The rows are kept as the
/// rendered TSV, which is what the writer needs and is a few megabytes at worst.
static EVAL_MISSES: OnceLock<Mutex<HashMap<String, CachedMisses>>> = OnceLock::new();

/// One run's rows, tagged with the measurement that produced them: a request
/// naming another model or another limit describes a different run, so its
/// export scores afresh rather than relabelling these rows.
struct CachedMisses {
    model: PathBuf,
    limit: usize,
    tsv: String,
}

fn miss_cache() -> &'static Mutex<HashMap<String, CachedMisses>> {
    EVAL_MISSES.get_or_init(Mutex::default)
}

fn lock_miss_cache() -> std::sync::MutexGuard<'static, HashMap<String, CachedMisses>> {
    miss_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Remember a run's rows, so [`hime_eval_export`] can write them without
/// decoding the corpus again.
fn remember_misses(scheme: &str, model: &Path, limit: usize, report: &hime_core::EvalReport) {
    let tsv = report.misses_tsv();
    lock_miss_cache().insert(
        scheme.to_string(),
        CachedMisses { model: model.to_path_buf(), limit, tsv },
    );
}

/// The rows of the run scored with this exact model and limit, if any.
fn cached_misses(scheme: &str, model: &Path, limit: usize) -> Option<String> {
    let cache = lock_miss_cache();
    let Some(entry) = cache.get(scheme) else {
        return None;
    };
    (entry.model == model && entry.limit == limit).then(|| entry.tsv.clone())
}

/// Describe the typing statistics for the preferences 数据指标 and 键盘用指
/// pages (SPEC §9), as a NUL-terminated JSON string owned by the caller
/// (release it with [`hime_free_string`]). The shape is
/// `{"path":…,"exists":…,"file_bytes":…,"modified_secs":…,"active_scheme":…,
/// "error":…,"first_day":…,"chars":{"total","today","week","month","year"},
/// "speed":{"runs","chars","keys","millis","chars_per_min","keys_per_sec",
/// "code_length"},"first_choice":{"selections","preferred","rate"},
/// "keyboard":{…},"keyboards":[…],"days":[{"date":…,"chars":…}]}`.
///
/// - `chars` counts every committed or released character (punctuation,
///   letters and digits included); `today` / `week` / `month` / `year` follow
///   the local calendar;
/// - `speed` averages the runs that carried more than
///   [`hime_core::typing::RUN_MIN_CHARS`] characters: characters per minute,
///   keystrokes per second and keystrokes per character;
/// - `first_choice.rate` is the share of candidate selections that took the
///   first entry, in percent;
/// - `keyboard` is the selected scheme's heat map (`keys`: canonical key
///   name → presses) with its left/right/two-thumb totals, `balance`
///   (`100 - |left - right| / (left + right) * 100`) and per-finger shares;
///   `keyboards` carries one such block per scheme with recorded presses;
/// - `days` lists the last [`hime_core::typing::HEATMAP_DAYS`] days, oldest
///   first, for the activity grid.
///
/// Works before any scheme is selected and without a data folder (then the
/// counters are zero and `path` is empty). Reads the live engine's counters,
/// so it reflects typing that has not been saved yet. Returns null only on a
/// serialization failure.
#[no_mangle]
pub extern "C" fn hime_typing_stats() -> *mut c_char {
    let info: Option<TypingStatsInfo> =
        with_engine("hime_typing_stats", |slot| match slot.as_ref() {
            Some(engine) => Some(engine.typing.info()),
            None => Some(TypingStats::load(typing_stats_path()).info()),
        });
    let Some(info) = info else {
        eprintln!("hime-ffi: hime_typing_stats panicked while collecting");
        return ptr::null_mut();
    };
    match serde_json::to_string(&info).ok().and_then(|json| CString::new(json).ok()) {
        Some(s) => s.into_raw(),
        None => {
            eprintln!("hime-ffi: failed to serialize the typing statistics");
            ptr::null_mut()
        }
    }
}

/// Create the `statistics` folder under the data directory and return the
/// statistics file path as a NUL-terminated string owned by the caller
/// (release it with [`hime_free_string`]). The file itself appears on the
/// first save. Returns null when no data folder resolves.
#[no_mangle]
pub extern "C" fn hime_typing_ensure_dir() -> *mut c_char {
    match ensure_statistics_dir() {
        Ok(path) => match CString::new(path.as_os_str().to_string_lossy().into_owned()) {
            Ok(s) => s.into_raw(),
            Err(_) => ptr::null_mut(),
        },
        Err(e) => {
            eprintln!("hime-ffi: hime_typing_ensure_dir failed: {e}");
            ptr::null_mut()
        }
    }
}

/// Save the typing statistics now. Typing saves them on a throttle; call
/// this when the preferences window closes or the app quits. Returns true
/// when everything is on disk (a missing data folder is nothing to save).
#[no_mangle]
pub extern "C" fn hime_typing_save() -> bool {
    let live = with_engine("hime_typing_save", |slot| {
        slot.as_ref().map(|engine| Arc::clone(&engine.typing))
    });
    let stats = match live {
        Some(stats) => stats,
        None => Arc::new(TypingStats::load(typing_stats_path())),
    };
    match stats.save() {
        Ok(()) => true,
        Err(e) => {
            eprintln!("hime-ffi: hime_typing_save failed: {e}");
            false
        }
    }
}

/// Parse a JSON argument for a management call, reporting the reason.
unsafe fn parse_json_arg<T: serde::de::DeserializeOwned>(
    what: &str,
    json: *const c_char,
) -> Option<T> {
    if json.is_null() {
        eprintln!("hime-ffi: {what} called with a null json");
        return None;
    }
    let text = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(text) => text,
        Err(_) => {
            eprintln!("hime-ffi: {what} json is not valid UTF-8");
            return None;
        }
    };
    match serde_json::from_str::<T>(text) {
        Ok(value) => Some(value),
        Err(e) => {
            eprintln!("hime-ffi: failed to parse {what} json {text:?}: {e}");
            None
        }
    }
}

/// The practice window's host. It is independent of the input-method engine:
/// Higen Datch runs in its own process, loads a shape table only for ideal
/// codes and hints, and keeps its records in `<data-dir>/statistics/
/// practice.json`. Created on first use so callers may configure the data
/// folder before the first request.
static PRACTICE: OnceLock<PracticeHost> = OnceLock::new();

fn practice_host() -> &'static PracticeHost {
    PRACTICE.get_or_init(|| {
        PracticeHost::new(PracticeStore::load_with_articles(
            practice_path(),
            articles_dir(),
        ))
    })
}

/// Dispatch one practice request as JSON and return the JSON answer. The
/// request is a tagged object; ops and fields:
///
/// - `{"op":"configure","table":path|null,"kind":n}`: load the shape table
///   (`kind` 0/1 are pinyin schemes and skip the table). Returns the state.
/// - `{"op":"state"}`: the current [`Snapshot`](hime_core::practice::Snapshot)
///   in `state`.
/// - `{"op":"load","text":…,"title":…,"options":{…}}`: normalize a text into
///   paragraphs and start at `options.index` (default 0). Options:
///   `replace_spaces`, `replace_symbols`, `shuffle`, `shuffle_all`,
///   `paragraph_size`, `index`. Text ending with a `-…第x段…` marker line is
///   a posted 段 block (the label is ASCII digits or letters): the marker
///   never joins the typing text, the line above the body names the article,
///   the posted 段 keep their own boundaries, and the label answers as
///   `marker_paragraph` while the article stays one paragraph.
/// - `{"op":"welcome"}`: load the built-in guide.
/// - `{"op":"key","name":"a","composing":false}`: count one forwarded key;
///   `composing` marks a digit pressed inside an input-method composition.
/// - `{"op":"text","text":…}`: the editor's full text after a change. When a
///   run finishes, `finished_record` holds the settled [`Record`].
/// - `pause`, `resume`, `retry`, `next`, `previous`, `shuffle`.
/// - `{"op":"goto","index":n}`.
/// - `{"op":"drill","kind":…,"options":{…}}`: `front`/`middle`/`end` load
///   the built-in 500-char single drills; `random_article` loads a random
///   built-in article; `letters`/`letters_mixed`/`digits`/`alnum` generate
///   text.
/// - `{"op":"builtin_text","kind":…}`: return `title` and `text` for
///   `front`/`middle`/`end`/`random_article`.
/// - `{"op":"set_criteria","criteria":{…}}`: persist target thresholds.
/// - `books`, `upload_book`, `update_book`, `delete_book`, `start_book`:
///   manage and practice books under `<data-dir>/articles`.
/// - `{"op":"records","offset":n,"limit":n}`: a page in `records`.
/// - `{"op":"delete_record","id":n}`: remove one record, returning page 0.
/// - `{"op":"progress"}`: articles 继续发文 can restore, in `progress`.
/// - `{"op":"resume_progress","id":n}`.
/// - `share`: the article as text in `text`.
/// - `save`, `close`: flush the store (`close` also saves the article
///   position).
///
/// Every answer carries `ok`; a failed request adds `error`. State-bearing
/// answers put the full snapshot in `state`, which owns the target, input,
/// marks, ideal segments, hints, metrics, criteria and today's totals. The
/// caller must release the string with [`hime_free_string`]. Returns null on a
/// null or non-UTF-8 pointer, or if serialization fails.
///
/// # Safety
/// `json` must be null or point at a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hime_practice(json: *const c_char) -> *mut c_char {
    if json.is_null() {
        return ptr::null_mut();
    }
    let request = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(text) => text,
        Err(_) => return ptr::null_mut(),
    };
    let answer = catch_unwind(AssertUnwindSafe(|| practice_host().handle(request)));
    let answer = match answer {
        Ok(answer) => answer,
        Err(_) => {
            eprintln!("hime-ffi: hime_practice panicked");
            return ptr::null_mut();
        }
    };
    match CString::new(answer) {
        Ok(s) => s.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

/// Flush the practice image now. The window also saves after every finished
/// run, every paragraph change and on close; this is the last chance at quit.
/// Returns true when the image is on disk (a missing data folder is nothing
/// to save).
#[no_mangle]
pub extern "C" fn hime_practice_save() -> bool {
    let result = catch_unwind(AssertUnwindSafe(|| match PRACTICE.get() {
        Some(host) => host.save(),
        None => PracticeStore::load(practice_path()).save(),
    }));
    match result {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            eprintln!("hime-ffi: hime_practice_save failed: {e}");
            false
        }
        Err(_) => {
            eprintln!("hime-ffi: hime_practice_save panicked");
            false
        }
    }
}

/// Dispatch one Switchless (免切换输入 & BYOK) command as a JSON-tagged object
/// (`{"op": "..."}`) and return a JSON answer owned by the caller (release with
/// [`hime_free_string`]).
///
/// Supported ops:
/// - `get_settings`
/// - `set_settings` (`settings`: full or partial `SwitchlessSettings`)
/// - `set_enabled` (`enabled`: bool)
/// - `preview` (`session_id`)
/// - `reset` (`session_id`, `keep_revert`?: bool)
/// - `pick_candidate` (`session_id`, `index`)
/// - `prepare_convert` (`session_id`, `force_ai`?, `selected_text`?, `context_before`?, `host_before`?, `app_name`?, `bundle_id`?)
/// - `prepare_polish` (`session_id`, `selected_text`?, `context_before`?, `host_before`?)
/// - `prepare_explain` (`session_id`, `selected_text`?, `context_before`?, `host_before`?, `app_name`?)
/// - `pick_polish_option` (`session_id`, `index`)
/// - `complete_remote` (`session_id`, `request_id`, `raw_response`)
/// - `cancel_remote` (`session_id`, `request_id`?)
/// - `revert` (`session_id`)
/// - `resolve_urls` (`endpoint`)
///
/// # Safety
/// `json` must be null or point at a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn hime_switchless_dispatch(json: *const c_char) -> *mut c_char {
    if json.is_null() {
        return ptr::null_mut();
    }
    let request = match unsafe { CStr::from_ptr(json) }.to_str() {
        Ok(s) => s,
        Err(_) => return ptr::null_mut(),
    };
    let answer = catch_unwind(AssertUnwindSafe(|| handle_switchless_json(request)));
    let answer = match answer {
        Ok(s) => s,
        Err(_) => {
            eprintln!("hime-ffi: hime_switchless_dispatch panicked");
            serde_json::json!({ "ok": false, "error": "internal panic in switchless dispatch" })
                .to_string()
        }
    };
    match CString::new(answer) {
        Ok(s) => s.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

fn switchless_settings_payload(settings: &SwitchlessSettings, saved: Option<bool>) -> serde_json::Value {
    let mut obj = serde_json::json!({
        "ok": true,
        "settings": settings,
        "languages": SUPPORTED_LANGUAGES,
        "presets": BYOK_PRESETS,
        "quick_punctuation": QUICK_PUNCTUATION,
        "quick_emojis": QUICK_EMOJIS,
        "punctuation_categories": PUNCTUATION_CATEGORIES,
        "emoji_categories": EMOJI_CATEGORIES,
        "translate_targets": TRANSLATE_TARGETS,
        "chat_url": resolve_chat_completions_url(&settings.endpoint),
        "models_url": resolve_models_url(&settings.endpoint),
        "settings_path": switchless_settings_path().map(|p| p.to_string_lossy().into_owned()),
    });
    if let Some(s) = saved {
        obj["saved"] = serde_json::Value::Bool(s);
    }
    obj
}

fn apply_switchless_settings(next: SwitchlessSettings) -> serde_json::Value {
    let sanitized = next.sanitized();
    let saved = sanitized.save_default().is_ok();
    let shared = Arc::new(sanitized.clone());
    *switchless_settings_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Arc::clone(&shared);
    with_engine("switchless_apply_settings", |slot| {
        if let Some(engine) = slot.as_mut() {
            for session in engine.sessions.values_mut() {
                session.set_switchless_settings(Arc::clone(&shared));
            }
        }
    });
    switchless_settings_payload(&sanitized, Some(saved))
}

fn handle_switchless_json(request: &str) -> String {
    let val: serde_json::Value = match serde_json::from_str(request) {
        Ok(v) => v,
        Err(e) => {
            return serde_json::json!({ "ok": false, "error": format!("invalid json: {e}") })
                .to_string();
        }
    };
    let op = val.get("op").and_then(serde_json::Value::as_str).unwrap_or("");
    match op {
        "get_settings" => {
            let cur = current_switchless_settings();
            switchless_settings_payload(&cur, None).to_string()
        }
        "set_settings" => {
            let Some(settings_val) = val.get("settings") else {
                return serde_json::json!({ "ok": false, "error": "missing settings object" })
                    .to_string();
            };
            // Merge onto current settings so partial updates preserve unset fields.
            let mut merged = serde_json::to_value(current_switchless_settings().as_ref())
                .unwrap_or_else(|_| serde_json::json!({}));
            if let (Some(base), Some(patch)) = (merged.as_object_mut(), settings_val.as_object()) {
                for (k, v) in patch {
                    base.insert(k.clone(), v.clone());
                }
            } else {
                return serde_json::json!({ "ok": false, "error": "settings must be a JSON object" })
                    .to_string();
            }
            match serde_json::from_value::<SwitchlessSettings>(merged) {
                Ok(parsed) => apply_switchless_settings(parsed).to_string(),
                Err(e) => {
                    serde_json::json!({ "ok": false, "error": format!("invalid settings: {e}") })
                        .to_string()
                }
            }
        }
        "set_enabled" => {
            let Some(enabled) = val.get("enabled").and_then(serde_json::Value::as_bool) else {
                return serde_json::json!({ "ok": false, "error": "missing enabled bool" })
                    .to_string();
            };
            let mut next = (*current_switchless_settings()).clone();
            next.enabled = enabled;
            apply_switchless_settings(next).to_string()
        }
        "resolve_urls" => {
            let endpoint = val.get("endpoint").and_then(serde_json::Value::as_str).unwrap_or("");
            serde_json::json!({
                "ok": true,
                "chat_url": resolve_chat_completions_url(endpoint),
                "models_url": resolve_models_url(endpoint),
            })
            .to_string()
        }
        "memory_list" => {
            serde_json::json!({
                "ok": true,
                "entries": load_memory_entries(),
            })
            .to_string()
        }
        "memory_remove" => {
            let text = val.get("text").and_then(serde_json::Value::as_str).unwrap_or("");
            serde_json::json!({
                "ok": true,
                "entries": remove_memory_entry(text),
            })
            .to_string()
        }
        "preview"
        | "reset"
        | "inspect_text"
        | "apply_local"
        | "memory_add"
        | "pick_candidate"
        | "pick_polish_option"
        | "prepare_convert"
        | "prepare_polish"
        | "prepare_translate"
        | "prepare_explain"
        | "complete_remote"
        | "cancel_remote"
        | "revert" => {
            let session_id = val.get("session_id").and_then(serde_json::Value::as_u64).unwrap_or(0);
            if session_id == 0 {
                return serde_json::json!({ "ok": false, "error": "missing or zero session_id" })
                    .to_string();
            }
            with_engine("hime_switchless_dispatch", |slot| {
                let Some(engine) = slot.as_mut() else {
                    return serde_json::json!({ "ok": false, "error": "engine not initialized" })
                        .to_string();
                };
                if op == "inspect_text" {
                    let shared = shuangpin_tables().get_or_load(
                        find_bundled_shuangpin_dir(None).as_deref(),
                        shuangpin_dir().as_deref(),
                    );
                    let pinyin_lex = engine.pinyin.as_ref().and_then(|s| s.get());
                    if let Some(session) = engine.sessions.get_mut(&session_id) {
                        session.set_switchless_shared(shared);
                        if let Some(lex) = pinyin_lex {
                            session.set_switchless_pinyin(lex);
                        }
                    }
                }
                let Some(session) = engine.sessions.get_mut(&session_id) else {
                    return serde_json::json!({ "ok": false, "error": "unknown session_id" })
                        .to_string();
                };
                match op {
                    "preview" => {
                        let preview = session.switchless_preview();
                        serde_json::json!({ "ok": true, "preview": preview }).to_string()
                    }
                    "inspect_text" => {
                        let selected = val.get("selected_text").and_then(serde_json::Value::as_str);
                        let host_before = val.get("host_before").and_then(serde_json::Value::as_str);
                        let inspect = session.switchless_inspect_text(selected, host_before);
                        serde_json::json!({ "ok": true, "inspect": inspect }).to_string()
                    }
                    "apply_local" => {
                        let expected = val
                            .get("expected_original")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        let commit = val
                            .get("commit_text")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        let from_selection = val
                            .get("from_selection")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let applied = session.switchless_apply_local_replacement(
                            expected,
                            commit,
                            from_selection,
                        );
                        let preview = session.switchless_preview();
                        serde_json::json!({
                            "ok": true,
                            "applied": applied,
                            "preview": preview,
                        })
                        .to_string()
                    }
                    "memory_add" => {
                        let text = val.get("text").and_then(serde_json::Value::as_str).unwrap_or("");
                        let entries = session.switchless_memory_add(text);
                        serde_json::json!({
                            "ok": true,
                            "entries": entries,
                        })
                        .to_string()
                    }
                    "reset" => {
                        let keep_revert = val
                            .get("keep_revert")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true);
                        session.switchless_reset(keep_revert);
                        let preview = session.switchless_preview();
                        serde_json::json!({ "ok": true, "preview": preview }).to_string()
                    }
                    "pick_candidate" => {
                        let index = val
                            .get("index")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0) as usize;
                        match session.switchless_pick_candidate(index) {
                            Some(applied) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "applied": applied,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            None => serde_json::json!({
                                "ok": false,
                                "error": "candidate index out of range",
                            })
                            .to_string(),
                        }
                    }
                    "pick_polish_option" => {
                        let index = val
                            .get("index")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0) as usize;
                        match session.switchless_pick_polish_option(index) {
                            Some(applied) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "applied": applied,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            None => serde_json::json!({
                                "ok": false,
                                "error": "polish option index out of range",
                            })
                            .to_string(),
                        }
                    }
                    "prepare_convert" => {
                        let force_ai = val
                            .get("force_ai")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false);
                        let selected = val.get("selected_text").and_then(serde_json::Value::as_str);
                        let ctx = val.get("context_before").and_then(serde_json::Value::as_str);
                        let host_before = val.get("host_before").and_then(serde_json::Value::as_str);
                        let app_name = val.get("app_name").and_then(serde_json::Value::as_str);
                        let bundle_id = val.get("bundle_id").and_then(serde_json::Value::as_str);
                        match session.switchless_prepare_convert_with_app(
                            force_ai,
                            selected,
                            ctx,
                            host_before,
                            app_name,
                            bundle_id,
                        ) {
                            Ok(outcome) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "outcome": outcome,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
                        }
                    }
                    "prepare_polish" => {
                        let selected = val.get("selected_text").and_then(serde_json::Value::as_str);
                        let ctx = val.get("context_before").and_then(serde_json::Value::as_str);
                        let host_before = val.get("host_before").and_then(serde_json::Value::as_str);
                        match session.switchless_prepare_polish(selected, ctx, host_before) {
                            Ok(outcome) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "outcome": outcome,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
                        }
                    }
                    "prepare_translate" => {
                        let target_lang = val
                            .get("target_lang")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("en");
                        let selected = val.get("selected_text").and_then(serde_json::Value::as_str);
                        let ctx = val.get("context_before").and_then(serde_json::Value::as_str);
                        let host_before = val.get("host_before").and_then(serde_json::Value::as_str);
                        match session.switchless_prepare_translate(
                            target_lang,
                            selected,
                            ctx,
                            host_before,
                        ) {
                            Ok(outcome) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "outcome": outcome,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
                        }
                    }
                    "prepare_explain" => {
                        let selected = val.get("selected_text").and_then(serde_json::Value::as_str);
                        let ctx = val.get("context_before").and_then(serde_json::Value::as_str);
                        let host_before = val.get("host_before").and_then(serde_json::Value::as_str);
                        let app_name = val.get("app_name").and_then(serde_json::Value::as_str);
                        let output_lang = val.get("output_lang").and_then(serde_json::Value::as_str);
                        let reply_mode = val
                            .get("mode")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|m| m.eq_ignore_ascii_case("reply"));
                        let explicit_text = val.get("explicit_text").and_then(serde_json::Value::as_str);
                        match session.switchless_prepare_explain_with_options(
                            selected,
                            ctx,
                            host_before,
                            app_name,
                            output_lang,
                            reply_mode,
                            explicit_text,
                        ) {
                            Ok(outcome) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "outcome": outcome,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
                        }
                    }
                    "complete_remote" => {
                        let request_id = val
                            .get("request_id")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let raw_response = val
                            .get("raw_response")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        match session.switchless_complete_remote(request_id, raw_response) {
                            Ok(applied) => {
                                let preview = session.switchless_preview();
                                serde_json::json!({
                                    "ok": true,
                                    "applied": applied,
                                    "preview": preview,
                                })
                                .to_string()
                            }
                            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
                        }
                    }
                    "cancel_remote" => {
                        let request_id = val.get("request_id").and_then(serde_json::Value::as_u64);
                        let cancelled = session.switchless_cancel_remote(request_id);
                        let preview = session.switchless_preview();
                        serde_json::json!({
                            "ok": true,
                            "cancelled": cancelled,
                            "preview": preview,
                        })
                        .to_string()
                    }
                    "revert" => match session.switchless_revert() {
                        Some(reverted) => {
                            let preview = session.switchless_preview();
                            serde_json::json!({
                                "ok": true,
                                "reverted": reverted,
                                "preview": preview,
                            })
                            .to_string()
                        }
                        None => serde_json::json!({
                            "ok": false,
                            "error": "没有可撤销的转换记录",
                        })
                        .to_string(),
                    },
                    _ => unreachable!(),
                }
            })
        }
        _ => serde_json::json!({ "ok": false, "error": format!("unknown switchless op: {op}") })
            .to_string(),
    }
}

/// Free a string returned by [`hime_process_key`], [`hime_get_config`],
/// [`hime_scan_schemes`], [`hime_schemes_dir`], [`hime_model_status`],
/// [`hime_user_ngram_status`], [`hime_user_ngram_query`],
/// [`hime_user_ngram_ensure_dir`], [`hime_typing_stats`] or
/// [`hime_typing_ensure_dir`]. Null is a no-op.
///
/// # Safety
/// `ptr` must be null or a value returned by one of those functions in this
/// process and not yet freed.
#[no_mangle]
pub unsafe extern "C" fn hime_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| drop(CString::from_raw(ptr))));
    if outcome.is_err() {
        eprintln!("hime-ffi: panic while freeing string (leaked)");
    }
}
