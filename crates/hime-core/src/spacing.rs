//! Smart CJK / ASCII auto-spacing (`Config::auto_space`).
//!
//! Pure character-classification and boundary-insertion helpers shared by
//! [`Processor`](crate::processor::Processor) and
//! [`Session`](crate::session::Session): inserts a single half-width space
//! strictly between Han ideographs and ASCII letters or digits, leaving all
//! Chinese and ASCII punctuation untouched and never doubling existing spaces.

/// Whether `ch` is a CJK ideograph (`汉字`, excluding CJK punctuation).
#[must_use]
pub fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3007 // 〇
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2CEAF // Extension B..E
            | 0x2CEB0..=0x2EBEF // Extension F
            | 0x30000..=0x323AF // Extension G..H
    )
}

/// Whether `ch` is an ASCII letter (`A`-`Z`, `a`-`z`) or digit (`0`-`9`).
#[must_use]
pub fn is_latin_or_digit(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
}

/// Whether a half-width space belongs between `left` and `right`: exactly when
/// one side is a CJK ideograph and the other is an ASCII letter or digit.
#[must_use]
pub fn needs_space(left: char, right: char) -> bool {
    (is_cjk(left) && is_latin_or_digit(right)) || (is_latin_or_digit(left) && is_cjk(right))
}

/// Insert half-width spaces at CJK <-> ASCII alphanumeric boundaries across
/// `text`, given the character `prev` immediately before the caret.
#[must_use]
pub fn insert_spaces(prev: Option<char>, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len() + 4);
    let mut left = prev;
    for ch in text.chars() {
        if let Some(prev_ch) = left {
            if needs_space(prev_ch, ch) {
                out.push(' ');
            }
        }
        out.push(ch);
        left = Some(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_cjk_ideographs_without_punctuation() {
        for ch in ['我', '有', '〇', '㐀', '𠀀', '豈'] {
            assert!(is_cjk(ch), "{ch:?} must be CJK");
        }
        for ch in ['，', '。', '！', '（', '「', '￥', ' ', 'a', '1', '.'] {
            assert!(!is_cjk(ch), "{ch:?} must not be CJK");
        }
    }

    #[test]
    fn inserts_spaces_across_commits_and_mixed_words() {
        assert_eq!(insert_spaces(Some('有'), "1"), " 1");
        assert_eq!(insert_spaces(Some('0'), "个"), " 个");
        assert_eq!(insert_spaces(Some('用'), "R"), " R");
        assert_eq!(insert_spaces(Some('t'), "开发"), " 开发");
        assert_eq!(insert_spaces(None, "一年365天"), "一年 365 天");
        assert_eq!(insert_spaces(None, "手机QQ"), "手机 QQ");
        assert_eq!(insert_spaces(None, "IP地址"), "IP 地址");
    }

    #[test]
    fn leaves_spaces_and_punctuation_alone() {
        assert_eq!(insert_spaces(Some(' '), "100"), "100");
        assert_eq!(insert_spaces(Some(' '), "个"), "个");
        assert_eq!(insert_spaces(Some('，'), "100"), "100");
        assert_eq!(insert_spaces(Some('0'), "，"), "，");
        assert_eq!(insert_spaces(Some('」'), "开发"), "开发");
        assert_eq!(insert_spaces(Some('t'), "。"), "。");
        assert_eq!(insert_spaces(Some('￥'), "100"), "100");
        assert_eq!(insert_spaces(None, ""), "");
    }
}
