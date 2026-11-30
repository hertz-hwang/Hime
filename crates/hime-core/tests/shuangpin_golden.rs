//! The shipped 双拼 configs must decode exactly the codes the cross-checked
//! reference tables produce (SPEC §8.5).
//!
//! `tests/data/shuangpin_golden.tsv` holds one row per layout and syllable
//! (`scheme \t syllable \t code`): the two-key code each syllable gets under
//! the 小鹤 and 自然码 layouts, derived independently from the rime-ice and
//! rime-frost flypy/zrm tables (the two derivations agreed on every row).
//! The test checks the relation both ways: every golden syllable must be
//! reachable through its golden code, and no two-key code may decode to a
//! syllable the golden table does not derive from that code.

use std::collections::BTreeMap;

use hime_core::DoublePinyin;

fn shipped_map(scheme: &str) -> DoublePinyin {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/schemes/");
    DoublePinyin::load(format!("{path}{scheme}/shuangpin.toml"))
        .unwrap_or_else(|e| panic!("{scheme}/shuangpin.toml: {e}"))
}

/// Typing the `v` (`ü`) key after `j q x y` also reaches the syllable the
/// layout codes with `u` (`jv` → `ju`); the reference tables, whose pinyin
/// side already spells 居 `ju`, derive only the `u` code.
fn u_spelling_extra(syllable: &str, code: &str) -> bool {
    matches!(syllable, "ju" | "qu" | "xu" | "yu")
        && code.len() == 2
        && code.starts_with(&syllable[0..1])
        && &code[1..] == "v"
}

#[test]
fn shipped_maps_match_the_cross_checked_golden_table() {
    let mut golden: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for line in include_str!("data/shuangpin_golden.tsv").lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [scheme, syllable, code] = fields.as_slice() else {
            panic!("bad golden line {line:?}");
        };
        assert!(golden.insert((scheme, syllable), code).is_none(), "duplicate {line:?}");
    }

    for scheme in ["flypy", "zrmpy"] {
        let map = shipped_map(scheme);

        // Reachability: each of the 413 syllables types with its golden code.
        for ((golden_scheme, syllable), code) in &golden {
            if golden_scheme != &scheme {
                continue;
            }
            let readings = map.queries(code);
            assert!(
                readings.iter().any(|query| query == syllable),
                "{scheme}: code {code:?} decodes to {readings:?}, golden wants {syllable:?}"
            );
        }

        // Exactness: no two-key code invents a syllable the golden table
        // derives from some other code.
        for first in b'a'..=b'z' {
            for second in b'a'..=b'z' {
                let code = format!("{}{}", first as char, second as char);
                for syllable in map.queries(&code) {
                    if u_spelling_extra(&syllable, &code) {
                        continue;
                    }
                    assert_eq!(
                        golden.get(&(scheme, syllable.as_str())),
                        Some(&code.as_str()),
                        "{scheme}: code {code:?} decodes to {syllable:?}, golden derives it from another code"
                    );
                }
            }
        }
    }
}
