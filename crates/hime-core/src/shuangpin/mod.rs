//! Moran-inspired Shuangpin engine: auxiliary-code hybrid decoding, aux-filter
//! mode, fixed quick codes, reorder fusion, IJRQ, special translators, reverse
//! lookup, pinning/panacea, and inspection filters.

pub mod assets;
pub mod candidate;
pub mod composer;
pub mod filters;
pub mod fushai;
pub mod hybrid;
pub mod special;

pub use assets::{
    find_bundled_shuangpin_dir, load_english_table, AuxDb, AuxEntry, CharsetDb, EmojiDb,
    EnglishUserStore, FixedDict, FixedEntry, PinStore, PinyinHintDb, PrefixTable, ScriptConverter,
    SharedShuangpinTables, SharedTables, ShuangpinAssets, SymbolDb, MAX_PINS_PER_CODE,
};
pub use candidate::{CandSource, SpCandidate};
pub use composer::{
    apply_shorthand, pick_smart_semicolon, rotate_segmentation, ConfirmedSegment,
    ShuangpinComposer, SP_WINDOW_LIMIT,
};
pub use filters::{apply_filters, FilterContext};
pub use fushai::{candidate_matches_aux, AuxPriorityState, FushaiEngine, AUX_PRIORITY_INDICATOR};
pub use hybrid::{
    apply_word_ijrq, apply_word_ijrq_quanpin, HybridEngine, WordIjrqState, PIN_INDICATOR,
    QUICK_CODE_INDICATOR,
};
