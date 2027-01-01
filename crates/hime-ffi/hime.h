/* Hime input method engine — C ABI.
 *
 * Rust implementation: crates/hime-ffi (staticlib, libhime_ffi.a).
 * All structured data crosses this boundary as JSON strings; see
 * docs/SPEC.md §6.
 *
 * Threading: every function is safe to call from any thread; Rust guards
 * the engine with a mutex.
 * Memory: hime_process_key, hime_get_config, hime_scan_schemes,
 * hime_schemes_dir and hime_model_status return heap strings owned by the
 * caller, which must release them with hime_free_string. Do not free them
 * with free().
 */

#ifndef HIME_H
#define HIME_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Virtual key codes accepted by hime_process_key. Printable keys pass their
 * ASCII code: lowercase letters are 97..122, digits are 49..57, punctuation
 * its own shifted code (e.g. '?' is 63); the backtick is 96. Arrow keys use
 * codes above ASCII so they can never collide with a printable key. While a candidate stands, the
 * axis matching the candidate-window orientation moves the focus (horizontal
 * candidates: Left/Right; vertical: Up/Down); the other axis is swallowed. */
#define HIME_KEY_BACKSPACE 8
#define HIME_KEY_TAB 9
#define HIME_KEY_ENTER 13
#define HIME_KEY_ESCAPE 27
#define HIME_KEY_SPACE 32
#define HIME_KEY_ARROW_LEFT 0x2190
#define HIME_KEY_ARROW_UP 0x2191
#define HIME_KEY_ARROW_RIGHT 0x2192
#define HIME_KEY_ARROW_DOWN 0x2193
#define HIME_KEY_UNDO_DELETE 0x21B6
#define HIME_KEY_BACKTICK 96

/* Modifier bitmask passed to hime_process_key (combinable with bitwise OR). */
#define HIME_MOD_SHIFT 1
#define HIME_MOD_CTRL 2
#define HIME_MOD_ALT 4
#define HIME_MOD_SUPER 8

/* Load a lexicon (absolute path) and initialize the global engine. Accepted
 * row formats: scheme table `text\tcode` (the default, e.g. 琉璃v1) or
 * weighted TSV `code\ttext\tweight`; a `.hdict` container is read as its
 * payload row stream (docs/SPEC.md §8.1). Returns false when the path is
 * null/invalid or the dictionary fails to load. Calling again re-initializes
 * the engine and drops all sessions. */
bool hime_init(const char* dict_path);

/* Create a session. Returns a session id >= 1, or 0 if the engine is not
 * initialized. Sessions are independent typing contexts. */
uint64_t hime_create_session(void);

/* Destroy a session. Unknown ids are ignored. */
void hime_destroy_session(uint64_t session_id);

/* Process one keystroke. Returns a NUL-terminated JSON string describing the
 * EngineResponse, or NULL on unknown session / uninitialized engine. Fields:
 * handled, commit_text, replace_text (text already at the caret that
 * commit_text overwrites; see the punctuation rule below), preedit (the raw
 * encoding), code_line (the display line; word-separated when the focused
 * candidate supplies a code split),
 * code_in_window (render code_line in the candidate window instead of inline),
 * candidates (each with text, comment, code and spans), focus (zero-based
 * focused candidate in candidates), page (one-based), page_count. A candidate
 * span is {"text":…,"kind":…} with kind equal, modified, deleted or inserted
 * relative to the first candidate; table candidates carry empty spans.
 * Space commits the focused candidate. The arrow keys move the focus along
 * the axis of vertical_candidates and are swallowed on the other axis while a
 * candidate stands. modifiers is a bitmask of HIME_MOD_* flags (used by 双拼
 * for Tab/Shift+Tab cursor jump, Ctrl+L/O/T/-/=/I/./U/S/Q/X/K/Shift+G
 * shortcuts, and Shift+B/L/Y/V/Q shorthands; ignored when idle so host Ctrl
 * shortcuts remain untouched). handled is false when
 * the engine leaves the key to the host, which happens for idle ordinary keys
 * and, in punctuation mode, for
 * punctuation the mapping does not claim. When english_punct_after_alnum is on,
 * the first correctable mapped punctuation right after English letters/digits
 * is staged as inline Marked Text (handled true, preedit holds the ASCII
 * character, code_in_window false); pressing that same punctuation key again
 * replaces it with 中文标点 (commit_text holds the 中文标点, preedit empty),
 * Backspace drops it, and any other key flushes the ASCII mark first.
 * When semicolon_quote_select is on and a candidate is shown, ';' and '''
 * select the 2nd/3rd candidate instead of emitting punctuation.
 *
 * Shape schemes (形码 / 形码整句) also answer 反查 (docs/SPEC.md §8.3): a
 * backtick (key 96) opens the lookup, the letters that follow are full
 * pinyin, and each candidate's comment holds the active scheme's complete
 * code for that word (empty when the scheme lists no such entry). Backtick
 * then Space commits the literal '`'. A 全拼 scheme has no lookup, so the
 * backtick stays punctuation there. The caller must release the string with
 * hime_free_string. */
char* hime_process_key(uint64_t session_id, uint32_t key_code, uint32_t modifiers);

/* Update session_id's tracked character immediately before the caret from a
 * host context probe (scalar = Unicode code point, or 0 to clear). Ignored
 * while the session is composing, in 反查, or staging pending punctuation. */
void hime_set_context_char(uint64_t session_id, uint32_t scalar);

/* Read the current engine config as JSON (code_type is 0 全拼 / 1 双拼 /
 * 2 形码 / 3 形码整句):
 * {"page_size":5,"max_code_len":4,"code_type":2,"auto_commit":false,
 *  "auto_commit_length":4,"commit_next_code":0,"ascii_punct":0,
 *  "user_ngram":false,"english_punct_after_alnum":false,
 *  "semicolon_quote_select":false,"show_code_in_window":false,
 *  "vertical_candidates":false,"shuangpin_preedit_pinyin":false,
 *  "auto_space":true}.
 * user_ngram is the scheme's metadata key: true while the selected scheme
 * learns the user's commits and blends the learned model into ranking
 * (SPEC §7.7).
 * ascii_punct is 0 (English punctuation) or 1 (Chinese punctuation).
 * english_punct_after_alnum stages the first correctable punctuation right
 * after English letters/digits as inline Marked Text (e.g. the ':' in
 * 12:30); pressing that key a second time replaces it with 中文标点.
 * semicolon_quote_select makes ';' pick the 2nd candidate and ''' the 3rd
 * while a candidate stands. show_code_in_window renders the encoding in the
 * candidate window instead of inline. vertical_candidates stacks the window
 * in a column and makes Up/Down the focus-movement arrows (horizontal uses
 * Left/Right). shuangpin_preedit_pinyin renders decoded full pinyin in 双拼.
 * auto_space inserts half-width spaces between CJK characters and ASCII
 * letters/digits. Reports the defaults before hime_init. The caller must
 * release the string with hime_free_string. */
char* hime_get_config(void);

/* Apply a config given as JSON (keys as in hime_get_config; see
 * hime_core::Config for ranges). Missing fields keep their defaults,
 * out-of-range values are clamped. Applies to live sessions and to every
 * session created afterwards. Returns false on NULL, malformed JSON, or an
 * uninitialized engine. */
bool hime_set_config(const char* json);

/* List the schemes under dir (the data/schemes layout: one folder per
 * scheme with a metadata.toml and a *.txt table) as a JSON array, sorted by
 * folder name; each entry:
 * {"dir":…,"path":…,"table":…,"name":…,"describe":…,"author":…,"type":…,"max_code":…,"auto_commit":…,"auto_commit_length":…,"commit_next_code":…,"ascii_punct":…,"user_ngram":…}.
 * A plain filesystem read, valid before hime_init; unloadable folders are
 * skipped, an unreadable dir yields "[]". Returns NULL on an invalid path.
 * The caller must release the string with hime_free_string. */
char* hime_scan_schemes(const char* dir);

/* Load the scheme folder at scheme_dir (an entry's "path" from
 * hime_scan_schemes): its table becomes the engine dictionary, its
 * metadata.toml values replace the engine config (that is how selecting a
 * scheme reloads its defaults; page_size, english_punct_after_alnum,
 * semicolon_quote_select, show_code_in_window, vertical_candidates,
 * shuangpin_preedit_pinyin and auto_space survive). Live
 * sessions keep their
 * ids, drop any in-progress composition, and are rebuilt for the new source,
 * so a scheme can be switched while typing (including between a 形码 and a
 * 形码整句 scheme). Initializes the engine if needed.
 *
 * A 形码整句 scheme (metadata "type" 3) decodes whole sentences and also needs
 * the HFNGMF n-gram model, located via the hime_set_model_path override if
 * set, else HIME_SENTENCE_MODEL, else the user folder
 * ~/.config/hime/sentence-ngram.hng, else the bundled
 * data/sentence-ngram.hng; if the model is absent this fails and the engine is
 * unchanged. Returns false on an invalid path or unloadable scheme/model. */
bool hime_select_scheme(const char* scheme_dir);

/* Path of the user's scheme folder <data-dir>/schemes (SPEC §5.2) as a
 * NUL-terminated string, or NULL when no data folder resolves. A plain
 * path query, valid before hime_init. The caller must release the string
 * with hime_free_string. */
char* hime_schemes_dir(void);

/* Create the user data folder and its "schemes" subfolder when absent
 * (SPEC §5.2); a model file is never created or touched. Returns false
 * when no location resolves or the filesystem fails. */
bool hime_ensure_data_dir(void);

/* Override the process-wide user data directory (thread-safe alternative to
 * HIME_CONFIG_HOME for mobile shells such as Android where HOME is unset and
 * setenv() is unsafe in multithreaded runtimes). Passing NULL or an empty
 * string clears the override and restores environment lookup. Returns false
 * only on invalid UTF-8. */
bool hime_set_data_dir(const char* path);

/* Override the process-wide bundled resources root (<dir>/schemes,
 * <dir>/shuangpin, <dir>/corpus). Allows user-installed schemes under the data
 * folder to still locate shared bundled pinyin/shuangpin tables on platforms
 * without a macOS .app bundle layout. Passing NULL or an empty string clears
 * the override. Returns false only on invalid UTF-8. */
bool hime_set_bundled_dir(const char* path);

/* Ensure a valid `.hidx` mmap index exists beside a pinyin table file
 * (e.g. `py.hdict` -> `py.hidx`). Returns true when the index is ready
 * (already current or freshly built atomically), false on invalid path or I/O
 * error. Call off the UI thread on first launch for mobile builds that omit
 * the large prebuilt `.hidx` from the APK. */
bool hime_ensure_pinyin_index(const char* table_path);

/* Point the whole-sentence engine at one explicit .hng model file (the
 * preferences 模型 page). path names an existing readable file; NULL or an
 * empty string clears the override and restores automatic discovery. The
 * override is authoritative while set. It takes effect on the next
 * hime_select_scheme; the running engine keeps its mapped model. Returns
 * false on invalid UTF-8 or when path names no existing file; a failed
 * call leaves the stored override unchanged. */
bool hime_set_model_path(const char* path);

/* Describe the whole-sentence n-gram model for the preferences 模型 page
 * as JSON:
 * {"online":bool,"override_path":…,"default_path":…,"path":…,"error":…,
 *  "modified_secs":…,"info":{…}|null}.
 * online is true while the loaded engine decodes with the model (a 形码整句
 * scheme is selected). override_path/default_path mirror hime_set_model_path
 * and <data-dir>/sentence-ngram.hng; path/error/modified_secs/info describe
 * the engine's loaded file, or (while offline) the file discovery resolves
 * today; info carries the header fields (format, header_version, order,
 * vocab, hot_limit, bi_rows, tri_rows, code_bits, code_range_oct,
 * file_bytes, build_id, meta) and is null when no file loaded, with the
 * reason in error. Valid before hime_init (then online is false). The
 * caller must release the string with hime_free_string. */
char* hime_model_status(void);

/* Describe the official ModelScope model catalog and local installation status
 * of every model asset (sentence-ngram.hng2, sentence-delta4.h4d, and
 * word-ngram.hwng) as JSON:
 * {"repo_url":…,"data_dir":…,"all_installed":bool,"core_installed":bool,
 *  "any_installed":bool,"any_missing":bool,"missing_count":n,"total_bytes":n,
 *  "missing_bytes":n,"assets":[{"id","name","file_name","description",
 *  "download_url","expected_bytes","sha256","required","target_path",
 *  "installed_path","in_data_dir","installed","file_bytes","error"}]}.
 * Purely local inspection; makes no network requests. Valid before hime_init.
 * The caller must release the string with hime_free_string. */
char* hime_models_status(void);

/* Validate and import one model file (.hng, .hng2, .hwng, or .h4d) or a
 * directory containing model files into <user-data-dir>. json is
 * {"path":"…","move_file":false,"expected_id":null} (move_file and expected_id
 * are optional). Automatically clears any stale model override when importing
 * sentence-ngram.hng/.hng2, resets the delta4 cache when importing
 * sentence-delta4.h4d, and resets the word-LM cache when importing
 * word-ngram.hwng. Returns
 * {"ok":bool,"error":string|null,"imported":[{"id","file_name","target_path","file_bytes"}]}.
 * The caller must release the string with hime_free_string. */
char* hime_import_model(const char* json);

/* Remove one installed model ("sentence_ngram", "sentence_delta4", or
 * "word_ngram") or all installed models (NULL, "", or "all") from
 * <user-data-dir>. Returns {"ok":bool,"error":string|null,"removed":[…]}.
 * The caller must release the string with hime_free_string. */
char* hime_remove_model(const char* id);

/* Describe the whole-sentence rerank assets for the preferences 整句重排 page
 * (plan Phase 2 items 2/3; SPEC §7.3/§7.7) as JSON:
 * {"delta4":{"enabled":bool,"path":…,"loaded":bool,"error":…,
 *            "info":{"vocab","entries","bytes","beta"}|null},
 *  "word_lm":{"enabled":bool,"path":…,"loaded":bool,"error":…,
 *             "info":{"format","order","vocab","hot_limit","bi_rows","tri_rows",
 *                     "quant_bits","bytes","beta","build_id"}|null},
 *  "word_edges":{"active":bool,"entries":n,"word_edges":n,
 *                "from_sidecar":bool,"has_association":bool,
 *                "max_code_length":n,"source":…}|null,
 *  "cache_lm":{"active":bool,"enabled":bool,"window":n,"max_tracked":n,
 *              "bonus":f64,"characters":n,"total":n,
 *              "top":[{"char","count"}]}}.
 * delta4 reports the char 4-gram delta table (lazily mapped on the first
 * sentence decode, so loaded can be false on a fresh process; enabled is false
 * under HIME_DELTA4=none). word_edges describes the selected scheme's sentence
 * graph and is null for a scheme with no whole-sentence stage. cache_lm is the
 * session character cache: always present, active while the selected scheme's
 * sessions hold one, top lists the live characters of the newest session.
 * Valid before hime_init. The caller must release the string with
 * hime_free_string. */
char* hime_rerank_status(void);

/* Describe the learned user n-gram model for the preferences 用户模型 page
 * (SPEC §7.7) as JSON:
 * {"active":bool,"path":…,"folder":…,"info":{…}|null}.
 * active is true exactly while the selected scheme declares
 * user_ngram = true, i.e. while commits are learned and blended; path is
 * <data-dir>/userNgram/user.hng and folder its directory; info carries
 * format, storage, exists, file_bytes, modified_secs, unigrams, bigrams,
 * trigrams, vocab, unigram_total, built_unixtime and error (when the file
 * could not be read). Valid before hime_init (then active is false). The
 * caller must release the string with hime_free_string. */
char* hime_user_ngram_status(void);

/* Describe the whole-sentence evaluation (SPEC §11) as JSON:
 * {"corpus":path|null,"corpus_lines":n|null,"model":path|null,
 *  "schemes":[{"dir","name","code_type"}]}. schemes lists only 全拼 and
 * 形码整句 folders, the ones with a whole-sentence stage. Valid before
 * hime_init. The caller must release the string with hime_free_string. */
char* hime_eval_status(void);

/* Score one scheme over the evaluation corpus. json is
 * {"scheme":dir,"limit":n,"model":path}; limit and model are optional (0 and
 * the resolved model). Returns
 * {"scheme","name","code_type","total","unencodable","top1","top5","top_any",
 *  "top1_percent","top5_percent","top_any_percent","mean_keys_per_char",
 *  "mean_equiv_per_key","model","corpus","misses","unencodable_examples":[…]}.
 * mean_equiv_per_key is 键均当量 (SPEC §11.3), the mean 键对速度当量 of the
 * priced key pairs of the encoded sentences, or null when none was priced.
 * misses counts the encoded sentences whose first candidate is not the expected
 * text — the rows hime_eval_export writes. The learned user model is
 * never loaded, so the number describes the scheme and the n-gram model alone.
 * Decodes the whole corpus: call it from a background thread, never from a key
 * handler. Returns NULL on a null/invalid pointer, an unknown scheme, or a
 * scheme with no whole-sentence stage. The caller must release the string. */
char* hime_eval_run(const char* json);

/* Write the 错句 of a whole-sentence evaluation to a TSV file (SPEC §11.3):
 * json is {"scheme":dir,"path":file,"limit":n,"model":path}; path is required,
 * limit and model are optional. One row per encoded sentence whose first
 * candidate is not the expected text, in corpus order, four columns:
 * 原句, 编码串, 实际首选, 正确候选实际排位 (0 = not among the candidates).
 * The file starts with a header row and a UTF-8 BOM, so a spreadsheet opens it
 * directly. Unencodable sentences have no keys and no first candidate, so they
 * get no row.
 * When this process already scored that scheme with the same model and limit,
 * the cached rows are written — the file then matches the score on screen;
 * otherwise the corpus is decoded first, which takes as long as hime_eval_run.
 * Call it from a background thread. Returns {"scheme","path","misses":n}, or
 * NULL on a null/invalid pointer, an empty path, an unscoreable scheme or a
 * failed write; the reason goes to stderr. The caller must release the string. */
char* hime_eval_export(const char* json);

/* Query one table of the learned user model. json is
 * {"scope":"char"|"bigram"|"trigram","query":substring,"limit":n,
 * "offset":n}; missing fields mean the character table, no filter, 100 rows
 * and no offset. Returns
 * {"scope":…,"total":matching rows,"entries":[{"scope","key","prev2",
 * "prev","text","count","total"}],"info":{…}}, where each entry's total is
 * its context's own total. Returns NULL on a null/invalid pointer, malformed
 * JSON or a serialization failure. The caller must release the string with
 * hime_free_string. */
char* hime_user_ngram_query(const char* json);

/* Apply one edit to the learned user model and save it: json is
 * {"action":"add"|"set"|"delete"|"clear","scope":"char"|"bigram"|"trigram",
 * "prev2":char,"prev":char,"text":char,"count":n}. add increments by count
 * (0 means 1), set replaces the count (0 deletes), delete removes the entry,
 * clear wipes the model (which also unblocks a file the loader rejected).
 * Returns false on a null/invalid pointer, malformed JSON, a text that is not
 * exactly one storable character, or an unreadable model file. */
bool hime_user_ngram_edit(const char* json);

/* Create the userNgram folder under the data directory and return the model
 * path as a NUL-terminated string, or NULL when no data folder resolves. The
 * model file appears on the first save. The caller must release the string
 * with hime_free_string. */
char* hime_user_ngram_ensure_dir(void);

/* Save the learned user model now. Typing saves on a throttle; call this when
 * a session ends or the app quits. Returns false when nothing could be
 * written (an unreadable file needs a clear first). */
bool hime_user_ngram_save(void);

/* Describe the dynamic word-level user lexicon (Hime-BMR) as JSON:
 * {"active":bool,"path":…,"folder":…,"info":{…}|null}.
 * active is true while a Quanpin or Shuangpin scheme with user_ngram = true is
 * selected; path is <data-dir>/userDict/user_dict.hud. Valid before hime_init.
 * Release the returned string with hime_free_string. */
char* hime_user_lexicon_status(void);

/* Query the dynamic word-level user lexicon. json is
 * {"query":substring,"limit":n,"offset":n}. Returns
 * {"total":n,"entries":[{"pinyin","code","text","commits","episodes",
 * "fast_mass","slow_mass","boost","probationary","origin","last_ts"}],
 * "info":{…}}. Release the returned string with hime_free_string. */
char* hime_user_lexicon_query(const char* json);

/* Apply one edit to the dynamic word-level user lexicon and save immediately:
 * json is {"action":"add"|"set"|"delete"|"clear","code":pinyin,"text":phrase,
 * "count":n}. For delete, an empty code removes every entry matching text.
 * clear wipes the dictionary and unblocks a corrupt file. */
bool hime_user_lexicon_edit(const char* json);

/* Create <data-dir>/userDict when absent and return the user lexicon file path
 * (release with hime_free_string). */
char* hime_user_lexicon_ensure_dir(void);

/* Save the dynamic word-level user lexicon now. Returns false if the file is
 * unreadable (clear it first). */
bool hime_user_lexicon_save(void);

/* Describe the typing statistics for the preferences 数据指标 and 键盘用指
 * pages (docs/SPEC.md §9), as JSON:
 * {"path":…,"exists":bool,"file_bytes":…,"modified_secs":…,"active_scheme":…,
 *  "error":…,"first_day":…,
 *  "chars":{"total","today","week","month","year"},
 *  "speed":{"runs","chars","keys","millis","chars_per_min","keys_per_sec",
 *           "code_length"},
 *  "first_choice":{"selections","preferred","rate"},
 *  "keyboard":{"scheme","total","left","right","thumb","balance","keys":{…},
 *              "fingers":[{"id","name","hand","count"}]},
 *  "keyboards":[… same shape, one per scheme …],
 *  "days":[{"date":"YYYY-MM-DD","chars":n}]}.
 *
 * chars counts every committed or released character, punctuation, letters
 * and digits included. today/week/month/year follow the local calendar.
 * speed averages only runs longer than 15 characters: characters per minute,
 * keystrokes per second and keystrokes per character (the average code
 * length). first_choice.rate is the percentage of candidate selections that
 * took the first entry. keyboard is the selected scheme's heat map keyed by
 * canonical key name, with left/right/two-thumb totals, balance
 * (100 - |left - right| / (left + right) * 100) and per-finger shares; a key
 * outside the main block (arrows, function keys) stays in keys but joins no
 * hand or finger total. days lists the last 371 days, oldest first, for the
 * activity grid. Reads live counters, so unsaved typing is included. Works
 * without a data folder (path is empty, counters are zero). The caller must
 * release the string with hime_free_string. */
char* hime_typing_stats(void);

/* Create the statistics folder under the data directory and return the
 * statistics file path as a NUL-terminated string, or NULL when no data
 * folder resolves. The file appears on the first save. The caller must
 * release the string with hime_free_string. */
char* hime_typing_ensure_dir(void);

/* Save the typing statistics now. Typing saves on a 15-second throttle; call
 * this when the preferences window closes or the app quits. Returns true when
 * everything is on disk. */
bool hime_typing_save(void);

/* 跟打 (follow-typing) window: dispatch one JSON request and return the JSON
 * answer, or NULL on a null/invalid pointer. The practice host is separate
 * from the input-method engine and survives across calls; the helper process
 * calls configure once with the active scheme's shape table, then forwards
 * keys and editor text. Requests (tagged by "op"):
 *
 *   configure {table:string|null, kind:0..3, max_code?:number}
 *   state | welcome | pause | resume | retry | next | previous | shuffle
 *   load {text, title?, options?:{replace_spaces, replace_symbols, shuffle,
 *         shuffle_all, paragraph_size, index}}
 *   key {name, composing?:bool}
 *   text {text}
 *   goto {index}
 *   drill {kind: front|middle|end|random_article|letters|letters_mixed|digits|alnum,
 *          options?:{replace_spaces, replace_symbols, shuffle, shuffle_all,
 *                    paragraph_size, index}}
 *   builtin_text {kind: front|middle|end|random_article}
 *   set_criteria {criteria:{enabled, speed, keystroke, accuracy, target_count,
 *                           action: random|retry|noop}}
 *   books | upload_book {title, text, paragraph_size?}
 *   update_book {file_name, paragraph_size?, start_paragraph?}
 *   delete_book {file_name}
 *   start_book {file_name, paragraph_size?, start_paragraph?, shuffle_all?, options?}
 *   records {offset?, limit?} | delete_record {id}
 *   progress | resume_progress {id} | share | save | close
 *
 * Every answer holds {"ok":bool, "error"?:string, "state"?:Snapshot,
 * "finished_record"?:Record, "records"?:RecordPage, "progress"?:[ProgressItem],
 * "books"?:[BookItem], "articles_dir"?:string, "title"?:string, "text"?:string}.
 * The snapshot carries status (empty/ready/running/paused/finished), the target
 * text, the committed input, mark runs over target offsets, the ideal-code
 * segments and hints, live metrics, criteria & achieved_count, today's totals
 * and a generation number that changes whenever the editor must be reset. A
 * load whose text ends with a `-…第x段…` marker line treats it as a posted 段
 * block (the label is ASCII digits or letters): the marker is dropped, the
 * line above the body names the article, the posted 段 keep their own
 * boundaries, and the snapshot reports the label in marker_paragraph while the
 * article stays one paragraph. start_paragraph and current_paragraph are
 * 0-based. The caller must release the string with hime_free_string. */
char* hime_practice(const char* json);

/* Flush the practice image (<data-dir>/statistics/practice.json) now.
 * The window also saves after each finished run and paragraph change. */
bool hime_practice_save(void);

/* Local voice input (dictation): dispatch one JSON-tagged RPC command
 * ({"op":"get_settings"|"set_settings"|"list_models"|"verify_model"|
 *   "register_custom_model"|"remove_model"|"prepare_model"|"unload_model"|
 *   "engine_status"|"cancel_inflight"|"stream_begin"|"stream_cancel"|
 *   "process_text"|"finalize_external_transcript"|"history_query"|
 *   "history_delete"|"history_clear"|"history_stats"|"history_last_paste"|
 *   "history_recording_path"|"history_restore_version"|"retranscribe_entry"|
 *   "sound_wav_file"|"vocabulary_export_csv"|"vocabulary_import_csv"|
 *   "learn_correction", ...}). Release the returned string with hime_free_string. */
char* hime_voice_dispatch(const char* json);

/* Transcribe a mono float32 PCM buffer at sample_rate Hz using the local speech
 * engine, apply the post-processing pipeline, record history, and return
 * DictationOutcome JSON. options_json may be NULL or {"context":{...},"raw":false}.
 * Release the returned string with hime_free_string. */
char* hime_voice_transcribe_pcm(const float* samples,
                                uint32_t sample_count,
                                uint32_t sample_rate,
                                const char* options_json);

/* Feed a live mono float32 PCM chunk into an active streaming speech session
 * and return StreamPartial JSON. Release the returned string with hime_free_string. */
char* hime_voice_stream_feed(const float* samples,
                             uint32_t sample_count,
                             uint32_t sample_rate);

/* Push one HUD lifecycle event JSON to the dedicated lock-isolated 240 Hz
 * WaveMatrix physics simulator. Never stalls on speech inference. */
bool hime_voice_hud_event(const char* json);

/* Step the WaveMatrix HUD physics simulator by dt_seconds (optionally updating
 * the loudness meter in dBFS) and return HudFrame JSON. Release with hime_free_string. */
char* hime_voice_hud_step(float dt_seconds, float meter_dbfs, bool has_meter);

/* Switchless (免切换输入 & BYOK) JSON-tagged RPC dispatcher:
 *   {"op":"get_settings"|"set_settings"|"set_enabled"|"preview"|"reset"|
 *         "pick_candidate"|"prepare_convert"|"prepare_polish"|
 *         "complete_remote"|"cancel_remote"|"revert"|"resolve_urls", ...}
 * Returns a heap JSON string owned by the caller; release with hime_free_string. */
char* hime_switchless_dispatch(const char* json);

/* Release a string returned by hime_process_key, hime_get_config,
 * hime_scan_schemes, hime_schemes_dir, hime_model_status, hime_models_status,
 * hime_import_model, hime_remove_model, hime_rerank_status,
 * hime_user_ngram_status, hime_user_ngram_query, hime_user_ngram_ensure_dir,
 * hime_user_lexicon_status, hime_user_lexicon_query, hime_user_lexicon_ensure_dir,
 * hime_typing_stats, hime_typing_ensure_dir, hime_practice, hime_voice_*, or
 * hime_switchless_dispatch. NULL is a no-op. */
void hime_free_string(char* ptr);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* HIME_H */
