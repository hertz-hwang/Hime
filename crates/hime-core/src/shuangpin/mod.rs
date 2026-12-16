//! Moran-inspired Shuangpin engine: auxiliary-code hybrid decoding, aux-filter
//! mode, fixed quick codes, reorder fusion, IJRQ, special translators, reverse
//! lookup, pinning/panacea, and inspection filters.

pub mod assets;

pub use assets::{
    find_bundled_shuangpin_dir, AuxDb, AuxEntry, CharsetDb, EmojiDb, EnglishUserStore, FixedDict,
    FixedEntry, PinStore, PinyinHintDb, PrefixTable, ScriptConverter, SharedShuangpinTables,
    SharedTables, ShuangpinAssets, SymbolDb, MAX_PINS_PER_CODE,
};
