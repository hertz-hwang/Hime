//! Moran-style special translators for Shuangpin mode:
//! - Panacea (`codeA//codeB`) parser
//! - Quick symbols (`;q`..`;m`, `;;`, `;d` repeat last commit)
//! - Date / time / lunar / 24 solar terms / ganzhi / calendar query (`orq`, `osj`, `oxq`, `oww`, `onl`, `ojq`, `ors`, `oepoch`, `NYYYY[MM[DD]]`)
//! - Chinese numbers & financial currency (`S123.45`)
//! - Unicode codepoint input (`U9b54`)
//! - Symbols & kaomoji (`/xl`, `/orz`, `/tab`, `/kg`, ...)
//! - Reverse lookup: two-part ZRLF (`` ` `` / `olf`), stroke (`obh`), and wildcard (`` hk` ``, `` hk`z ``, `` ``nz ``)
//! - English mixed input with Moran Capitalizer & `/ad`/`/add` word creation

use std::collections::HashSet;

use crate::config::Config;
use crate::pinyin::{DoublePinyin, PinyinLexicon};

use super::assets::ShuangpinAssets;
use super::candidate::{CandSource, SpCandidate};

// ---------------------------------------------------------------------------
// 1. Panacea (`codeA//codeB`) parser
// ---------------------------------------------------------------------------

/// Split a Moran panacea expression `codeA//codeB` into `(pin_code, query)`.
/// `pin_code` must be non-empty ASCII alphanumeric (letters/digits), and
/// `query` may be empty while the user is still typing after `//`.
#[must_use]
pub fn split_panacea(input: &str) -> Option<(&str, &str)> {
    let idx = input.find("//")?;
    let code = &input[..idx];
    let query = &input[idx + 2..];
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some((code, query))
}

// ---------------------------------------------------------------------------
// 2. Quick symbols (`;a`..`;z`, `;;`, `;d` repeat)
// ---------------------------------------------------------------------------

/// Lookup a Moran quick symbol for the second key after an idle `;`.
#[must_use]
pub fn lookup_quick_symbol(key: u8, last_committed: &str) -> Option<String> {
    if key == b'd' {
        return (!last_committed.is_empty()).then(|| last_committed.to_owned());
    }
    let sym = match key {
        b'q' => "：“",
        b'w' => "？",
        b'e' => "（",
        b'r' => "）",
        b't' => "~",
        b'y' => "·",
        b'u' => "『",
        b'i' => "』",
        b'o' => "〖",
        b'p' => "〗",
        b'a' => "！",
        b's' => "……",
        b'f' => "“",
        b'g' => "”",
        b'h' => "‘",
        b'j' => "’",
        b'k' => "——",
        b'l' => "%",
        b';' => "；",
        b'z' => "。”",
        b'x' => "？”",
        b'c' => "！”",
        b'v' => "【",
        b'b' => "】",
        b'n' => "《",
        b'm' => "》",
        _ => return None,
    };
    Some(sym.to_owned())
}

// ---------------------------------------------------------------------------
// 3. Date / Time / Lunar / Solar Terms / Ganzhi / `N` Calendar Query
// ---------------------------------------------------------------------------

/// Broken-down local date/time (no external chrono crate required).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,       // 1..=12
    pub day: u32,         // 1..=31
    pub hour: u32,        // 0..=23
    pub minute: u32,      // 0..=59
    pub second: u32,      // 0..=59
    pub weekday: u32,     // 0=Sun .. 6=Sat
    pub yday: u32,        // 1..=366
    pub utc_offset_secs: i64,
}

impl LocalDateTime {
    /// Read current wall-clock local time via `libc::localtime_r`.
    #[must_use]
    pub fn now() -> (i64, Self) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        (secs, Self::from_unix_local(secs))
    }

    #[must_use]
    pub fn from_unix_local(unix_secs: i64) -> Self {
        let t = unix_secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe {
            libc::localtime_r(&t, &mut tm);
        }
        Self {
            year: tm.tm_year + 1900,
            month: (tm.tm_mon + 1).clamp(1, 12) as u32,
            day: tm.tm_mday.clamp(1, 31) as u32,
            hour: tm.tm_hour.clamp(0, 23) as u32,
            minute: tm.tm_min.clamp(0, 59) as u32,
            second: tm.tm_sec.clamp(0, 59) as u32,
            weekday: tm.tm_wday.clamp(0, 6) as u32,
            yday: (tm.tm_yday + 1).clamp(1, 366) as u32,
            utc_offset_secs: tm.tm_gmtoff as i64,
        }
    }
}

/// Check if `input` is a date/time/calendar command and translate it using current time.
#[must_use]
pub fn translate_datetime(input: &str) -> Option<Vec<SpCandidate>> {
    if !is_datetime_command(input) {
        return None;
    }
    let (unix_secs, dt) = LocalDateTime::now();
    translate_datetime_at(input, unix_secs, dt)
}

#[must_use]
pub fn is_datetime_command(input: &str) -> bool {
    matches!(
        input,
        "orq" | "odate" | "onl" | "ocdate" | "osj" | "ouj" | "otime" | "oxq" | "oweek"
            | "oww" | "ovu" | "ojq" | "ors" | "oepoch"
    ) || (input.starts_with('N')
        && input.len() >= 5
        && input.len() <= 11
        && input.as_bytes()[1..].iter().all(u8::is_ascii_digit))
}

/// Deterministic date/time translation for a specific timestamp (used by tests too).
#[must_use]
pub fn translate_datetime_at(
    input: &str,
    unix_secs: i64,
    dt: LocalDateTime,
) -> Option<Vec<SpCandidate>> {
    let mut out = Vec::new();
    let emit = |out: &mut Vec<SpCandidate>, text: String, comment: &str| {
        out.push(SpCandidate::simple(text, comment, input, input.len(), CandSource::Special));
    };

    match input {
        "orq" | "odate" => {
            let day_comment = format!("{:03}/{}", dt.yday, year_days(dt.year));
            emit(&mut out, format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day), &day_comment);
            emit(&mut out, format!("{:04}/{:02}/{:02}", dt.year, dt.month, dt.day), &day_comment);
            emit(&mut out, format!("{:04}.{:02}.{:02}", dt.year, dt.month, dt.day), &day_comment);
            emit(&mut out, format!("{}年{}月{}日", dt.year, dt.month, dt.day), &day_comment);
            emit(&mut out, format!("{}/{}/{}", dt.month, dt.day, dt.year), &day_comment);
            emit(&mut out, chinese_date(dt.year, dt.month, dt.day), &day_comment);
            emit(&mut out, format_ganzhi(dt.year, dt.month, dt.day, dt.hour), "");
            if let Some(lunar) = format_lunar(dt.year, dt.month, dt.day) {
                let term = solar_term_on_date(dt.year, dt.month, dt.day)
                    .map(|t| format!("-{t}"))
                    .unwrap_or_default();
                emit(&mut out, format!("{lunar}{term}"), "");
                emit(&mut out, format!("{lunar}{}", shichen(dt.hour)), "");
            }
            Some(out)
        }
        "onl" | "ocdate" => {
            if let Some(lunar) = format_lunar(dt.year, dt.month, dt.day) {
                let term = solar_term_on_date(dt.year, dt.month, dt.day)
                    .map(|t| format!("-{t}"))
                    .unwrap_or_default();
                emit(&mut out, format!("{lunar}{term}"), "");
                emit(&mut out, format_ganzhi(dt.year, dt.month, dt.day, dt.hour), "");
                emit(&mut out, format!("{lunar}{}", shichen(dt.hour)), "");
            }
            Some(out)
        }
        "osj" | "ouj" | "otime" => {
            let sc = shichen(dt.hour);
            emit(&mut out, format!("{:02}:{:02}", dt.hour, dt.minute), sc);
            let (period, h12) = if dt.hour < 12 {
                ("上午", if dt.hour == 0 { 12 } else { dt.hour })
            } else {
                ("下午", if dt.hour == 12 { 12 } else { dt.hour - 12 })
            };
            emit(&mut out, format!("{period}{h12:02}:{:02}", dt.minute), sc);
            emit(&mut out, format!("{:02}:{:02}:{:02}", dt.hour, dt.minute, dt.second), sc);
            emit(&mut out, format!("{}点{:02}分{:02}秒", dt.hour, dt.minute, dt.second), sc);
            Some(out)
        }
        "oxq" | "oweek" => {
            const CN_WD: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];
            const EN_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const EN_LONG: [&str; 7] = [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ];
            let wd = (dt.weekday as usize).min(6);
            let wk = format!("第{}周", iso_week_number(dt.year, dt.month, dt.day));
            emit(&mut out, format!("周{}", CN_WD[wd]), &wk);
            emit(&mut out, format!("星期{}", CN_WD[wd]), &wk);
            emit(&mut out, EN_SHORT[wd].to_owned(), &wk);
            emit(&mut out, EN_LONG[wd].to_owned(), &wk);
            Some(out)
        }
        "oww" | "ovu" => {
            let w = iso_week_number(dt.year, dt.month, dt.day);
            emit(&mut out, format!("W{w}"), "周");
            emit(&mut out, format!("第{w}周"), "周");
            Some(out)
        }
        "ojq" => {
            // Start 15 days before today, matching Moran's `moran_shijian.lua`.
            let start_dn = gregorian_day_number(dt.year, dt.month, dt.day) - 15;
            let (sy, sm, sd) = day_number_to_gregorian(start_dn);
            for term in upcoming_solar_terms(sy, sm, sd) {
                emit(&mut out, term, "〔节气〕");
            }
            Some(out)
        }
        "ors" => {
            emit(
                &mut out,
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
                ),
                "年-月-日 时:分:秒",
            );
            let sign = if dt.utc_offset_secs >= 0 { '+' } else { '-' };
            let abs = dt.utc_offset_secs.unsigned_abs();
            let oh = abs / 3600;
            let om = (abs % 3600) / 60;
            emit(
                &mut out,
                format!(
                    "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{oh:02}:{om:02}",
                    dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
                ),
                "年-月-日T时:分:秒+时区",
            );
            emit(
                &mut out,
                format!(
                    "{:04}{:02}{:02}{:02}{:02}{:02}",
                    dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
                ),
                "年月日时分秒",
            );
            Some(out)
        }
        "oepoch" => {
            emit(&mut out, unix_secs.to_string(), "Unix Timestamp");
            Some(out)
        }
        _ if input.starts_with('N') => {
            let digits = &input[1..];
            if !(digits.starts_with("19") || digits.starts_with("20")) {
                return None;
            }
            let suffix = match digits.len() {
                4 => "010101",
                5 => "10101",
                6 => "0101",
                7 => "101",
                8 => "01",
                9 => "0",
                10 => "",
                _ => return None,
            };
            let padded = format!("{digits}{suffix}");
            let year: i32 = padded[0..4].parse().ok()?;
            let month: u32 = padded[4..6].parse().ok()?;
            let day: u32 = padded[6..8].parse().ok()?;
            let hour: u32 = padded[8..10].parse().ok()?;
            if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 {
                return None;
            }
            if day <= month_days(year, month) {
                emit(&mut out, format!("{year:04}年{month:02}月{day:02}日"), "〔公历〕");
                if let Some(lunar) = format_lunar(year, month, day) {
                    emit(&mut out, lunar, "〔公历⇉农历〕");
                }
                emit(&mut out, format_ganzhi(year, month, day, hour), "〔公历⇉干支〕");
            }
            for leap in [false, true] {
                if let Some((gy, gm, gd)) = lunar_to_gregorian(year, month, day, leap) {
                    let tag = if leap { "（闰）" } else { "" };
                    emit(&mut out, format!("{gy}年{gm}月{gd}日{tag}"), "〔农历⇉公历〕");
                }
            }
            if out.is_empty() { None } else { Some(out) }
        }
        _ => None,
    }
}

fn year_days(year: i32) -> u32 {
    if (year % 400 == 0) || (year % 4 == 0 && year % 100 != 0) {
        366
    } else {
        365
    }
}

fn month_days(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if year_days(year) == 366 { 29 } else { 28 },
        _ => 0,
    }
}

fn gregorian_day_number(year: i32, month: u32, day: u32) -> i64 {
    let py = i64::from(year - 1);
    let mut dn = 365 * py + py.div_euclid(4) - py.div_euclid(100) + py.div_euclid(400) + i64::from(day);
    for m in 1..month {
        dn += i64::from(month_days(year, m));
    }
    dn
}

fn day_number_to_gregorian(mut dn: i64) -> (i32, u32, u32) {
    let mut year = ((dn * 400) / 146_097) as i32 + 1;
    while gregorian_day_number(year, 1, 1) > dn {
        year -= 1;
    }
    while gregorian_day_number(year + 1, 1, 1) <= dn {
        year += 1;
    }
    dn -= gregorian_day_number(year, 1, 1) - 1;
    let mut month = 1u32;
    while month < 12 && dn > i64::from(month_days(year, month)) {
        dn -= i64::from(month_days(year, month));
        month += 1;
    }
    (year, month, dn.max(1) as u32)
}

fn iso_week_number(year: i32, month: u32, day: u32) -> u32 {
    let dn = gregorian_day_number(year, month, day);
    // 1970-01-01 was Thursday (ISO weekday 4).
    let ref_dn = gregorian_day_number(1970, 1, 1);
    let iso_wd = ((dn - ref_dn + 3).rem_euclid(7) + 1) as i64; // 1=Mon..7=Sun
    let thu_dn = dn + (4 - iso_wd);
    let (thu_year, _, _) = day_number_to_gregorian(thu_dn);
    let thu_yday = (thu_dn - gregorian_day_number(thu_year, 1, 1)) as u32;
    thu_yday / 7 + 1
}

fn shichen(hour: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "子时(夜半｜三更)",
        "丑时(鸡鸣｜四更)",
        "寅时(平旦｜五更)",
        "卯时(日出)",
        "辰时(食时)",
        "巳时(隅中)",
        "午时(日中)",
        "未时(日昳)",
        "申时(晡时)",
        "酉时(日入)",
        "戌时(黄昏｜一更)",
        "亥时(人定｜二更)",
    ];
    NAMES[(((hour + 1) / 2) % 12) as usize]
}

fn chinese_date(year: i32, month: u32, day: u32) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    let mut s = String::new();
    for ch in format!("{year:04}").bytes() {
        s.push(DIGITS[usize::from(ch - b'0')]);
    }
    s.push('年');
    if month >= 10 {
        s.push('十');
        if month % 10 != 0 {
            s.push(DIGITS[(month % 10) as usize]);
        }
    } else {
        s.push(DIGITS[month as usize]);
    }
    s.push('月');
    if day >= 20 {
        s.push(DIGITS[(day / 10) as usize]);
        s.push('十');
        if day % 10 != 0 {
            s.push(DIGITS[(day % 10) as usize]);
        }
    } else if day >= 10 {
        s.push('十');
        if day % 10 != 0 {
            s.push(DIGITS[(day % 10) as usize]);
        }
    } else {
        s.push(DIGITS[day as usize]);
    }
    s.push('日');
    s
}

const STEMS: [&str; 10] = ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"];
const BRANCHES: [&str; 12] = ["子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥"];
const ANIMALS: [&str; 12] = ["鼠", "牛", "虎", "兔", "龙", "蛇", "马", "羊", "猴", "鸡", "狗", "猪"];
const LUNAR_MONTHS: [&str; 12] = [
    "正月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "冬月", "腊月",
];
const LUNAR_DAYS: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十",
    "十一", "十二", "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十",
    "廿一", "廿二", "廿三", "廿四", "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];
const SOLAR_TERM_NAMES: [&str; 24] = [
    "春分", "清明", "谷雨", "立夏", "小满", "芒种", "夏至", "小暑", "大暑", "立秋", "处暑", "白露",
    "秋分", "寒露", "霜降", "立冬", "小雪", "大雪", "冬至", "小寒", "大寒", "立春", "雨水", "惊蛰",
];

// 1899–2100 lunar table (202 entries, matching Moran `moran_shijian.lua`).
// Hex layout: [12-bit month sizes (bit 11=month1..bit0=month12)][4-bit leap size][4-bit leap month][8-bit NY MMDD].
#[rustfmt::skip]
const LUNAR_DATA: [u32; 202] = [
    0xAB500D2, 0x4BD0883, 0x4AE00DB, 0xA5700D0, 0x54D0581, 0xD2600D8, 0xD9500CC, 0x655147D,
    0x56A00D5, 0x9AD00CA, 0x55D027A, 0x4AE00D2, 0xA5B0682, 0xA4D00DA, 0xD2500CE, 0xD25157E,
    0xB5400D6, 0xD6A00CB, 0xADA027B, 0x95B00D3, 0x49717C9, 0x49700DC, 0xA4B00D0, 0xB4B0580,
    0x6A500D8, 0x6D400CD, 0xAB5147C, 0x2B600D5, 0x95700CA, 0x52F027B, 0x49700D2, 0x6560682,
    0xD4A00D9, 0xEA500CE, 0x6A9157E, 0x5AD00D6, 0x2B600CC, 0x86E137C, 0x92E00D3, 0xC8D1783,
    0xC9500DB, 0xD4A00D0, 0xD8A167F, 0xB5500D7, 0x56A00CD, 0xA5B147D, 0x25D00D5, 0x92D00CA,
    0xD2B027A, 0xA9500D2, 0xB550781, 0x6CA00D9, 0xB5500CE, 0x535157F, 0x4DA00D6, 0xA5B00CB,
    0x457137C, 0x52B00D4, 0xA9A0883, 0xE9500DA, 0x6AA00D0, 0xAEA0680, 0xAB500D7, 0x4B600CD,
    0xAAE047D, 0xA5700D5, 0x52600CA, 0xF260379, 0xD9500D1, 0x5B50782, 0x56A00D9, 0x96D00CE,
    0x4DD057F, 0x4AD00D7, 0xA4D00CB, 0xD4D047B, 0xD2500D3, 0xD550883, 0xB5400DA, 0xB6A00CF,
    0x95A1680, 0x95B00D8, 0x49B00CD, 0xA97047D, 0xA4B00D5, 0xB270ACA, 0x6A500DC, 0x6D400D1,
    0xAF40681, 0xAB600D9, 0x95700CE, 0x4AF057F, 0x49700D7, 0x64B00CC, 0x74A037B, 0xEA500D2,
    0x6B50883, 0x5AC00DB, 0xAB600CF, 0x96D0580, 0x92E00D8, 0xC9600CD, 0xD95047C, 0xD4A00D4,
    0xDA500C9, 0x755027A, 0x56A00D1, 0xABB0781, 0x25D00DA, 0x92D00CF, 0xCAB057E, 0xA9500D6,
    0xB4A00CB, 0xBAA047B, 0xAD500D2, 0x55D0983, 0x4BA00DB, 0xA5B00D0, 0x5171680, 0x52B00D8,
    0xA9300CD, 0x795047D, 0x6AA00D4, 0xAD500C9, 0x5B5027A, 0x4B600D2, 0xA6E0681, 0xA4E00D9,
    0xD2600CE, 0xEA6057E, 0xD5300D5, 0x5AA00CB, 0x76A037B, 0x96D00D3, 0x4AF0B83, 0x4AD00DB,
    0xA4D00D0, 0xD0B1680, 0xD2500D7, 0xD5200CC, 0xDD4057C, 0xB5A00D4, 0x56D00C9, 0x55B027A,
    0x49B00D2, 0xA570782, 0xA4B00D9, 0xAA500CE, 0xB25157E, 0x6D200D6, 0xADA00CA, 0x4B6137B,
    0x93700D3, 0x49F08C9, 0x49700DB, 0x64B00D0, 0x68A1680, 0xEA500D7, 0x6AA00CC, 0xA6C147C,
    0xAAE00D4, 0x92E00CA, 0xD2E0379, 0xC9600D1, 0xD550781, 0xD4A00D9, 0xDA500CD, 0x5D5057E,
    0x56A00D6, 0xA6D00CB, 0x55D047B, 0x52D00D3, 0xA9B0883, 0xA9500DB, 0xB4A00CF, 0xB6A067F,
    0xAD500D7, 0x55A00CD, 0xABA047C, 0xA5B00D4, 0x52B00CA, 0xB27037A, 0x69300D1, 0x7330781,
    0x6AA00D9, 0xAD500CE, 0x4B5157E, 0x4B600D6, 0xA5700CB, 0x54E047C, 0xD1600D2, 0xE960882,
    0xD5200DA, 0xDAA00CF, 0x6AA167F, 0x56D00D7, 0x4AE00CD, 0xA9D047D, 0xA2D00D4, 0xD1500C9,
    0xF250279, 0xD5200D1,
];

fn lunar_year_months(year: i32) -> Option<(i64, Vec<(u32, bool, u32)>)> {
    if !(1899..=2100).contains(&year) {
        return None;
    }
    let code = LUNAR_DATA[(year - 1899) as usize];
    let month_bits = (code >> 16) & 0xFFF;
    let leap_big = (code >> 12) & 0xF;
    let leap_month = (code >> 8) & 0xF;
    let ny_mmdd = code & 0xFF;
    let ny_dn = gregorian_day_number(year, ny_mmdd / 100, ny_mmdd % 100);
    let mut months = Vec::with_capacity(13);
    for m in 1..=12u32 {
        let days = 29 + ((month_bits >> (12 - m)) & 1);
        months.push((m, false, days));
        if m == leap_month {
            months.push((m, true, 29 + leap_big));
        }
    }
    Some((ny_dn, months))
}

/// Convert Gregorian date (1900–2100) to `(lunar_year, month, day, is_leap)`.
#[must_use]
pub fn gregorian_to_lunar(year: i32, month: u32, day: u32) -> Option<(i32, u32, u32, bool)> {
    if !(1900..=2100).contains(&year) || !(1..=12).contains(&month) || day == 0 || day > month_days(year, month) {
        return None;
    }
    let dn = gregorian_day_number(year, month, day);
    let (ny_dn, _) = lunar_year_months(year)?;
    let lyear = if dn < ny_dn { year - 1 } else { year };
    let (start_dn, months) = lunar_year_months(lyear)?;
    let mut rem = (dn - start_dn) as u32;
    for (m, leap, days) in months {
        if rem < days {
            return Some((lyear, m, rem + 1, leap));
        }
        rem -= days;
    }
    None
}

#[must_use]
pub fn format_lunar(year: i32, month: u32, day: u32) -> Option<String> {
    let (ly, lm, ld, leap) = gregorian_to_lunar(year, month, day)?;
    let stem = STEMS[(ly - 4).rem_euclid(10) as usize];
    let branch = BRANCHES[(ly - 4).rem_euclid(12) as usize];
    let animal = ANIMALS[(ly - 4).rem_euclid(12) as usize];
    let leap_s = if leap { "闰" } else { "" };
    let m_s = LUNAR_MONTHS.get((lm - 1) as usize)?;
    let d_s = LUNAR_DAYS.get((ld - 1) as usize)?;
    Some(format!("{stem}{branch}年({animal}){leap_s}{m_s}{d_s}"))
}

#[must_use]
pub fn lunar_to_gregorian(year: i32, month: u32, day: u32, leap: bool) -> Option<(i32, u32, u32)> {
    if !(1..=12).contains(&month) || !(1..=30).contains(&day) {
        return None;
    }
    let (mut dn, months) = lunar_year_months(year)?;
    for (m, is_leap, days) in months {
        if m == month && is_leap == leap {
            if day > days {
                return None;
            }
            dn += i64::from(day - 1);
            return Some(day_number_to_gregorian(dn));
        }
        dn += i64::from(days);
    }
    None
}

/// Apparent geocentric solar longitude in radians (Meeus Ch. 25, ~0.01° precision).
fn solar_longitude_rad(jde: f64) -> f64 {
    let t = (jde - 2_451_545.0) / 36_525.0;
    let l0 = (280.46646 + t * (36_000.76983 + 0.0003032 * t)).rem_euclid(360.0);
    let m = (357.52911 + t * (35_999.05029 - 0.0001537 * t)).to_radians();
    let c = (1.914602 - t * (0.004817 + 0.000014 * t)) * m.sin()
        + (0.019993 - 0.000101 * t) * (2.0 * m).sin()
        + 0.000289 * (3.0 * m).sin();
    let omega = (125.04 - 1934.136 * t).to_radians();
    let lambda = (l0 + c - 0.00569 - 0.00478 * omega.sin()).rem_euclid(360.0);
    lambda.to_radians()
}

/// Solve Julian Day (CST UTC+8) when solar longitude reaches `term_index * 15°`
/// (`term_index = 0` is 春分 in `year`, `21` is 立春 in `year+1`).
fn solar_term_date_cst(year: i32, term_index: usize) -> (i32, u32, u32, i64) {
    let target = ((term_index as f64) * 15.0).to_radians();
    // Estimate: 2000 春分 was JDE ~2451623.81
    let mut jde = 2_451_623.81 + 365.2422 * f64::from(year - 2000) + (term_index as f64) * 15.2184;
    for _ in 0..8 {
        let cur = solar_longitude_rad(jde);
        let mut diff = target - cur;
        while diff > std::f64::consts::PI {
            diff -= 2.0 * std::f64::consts::PI;
        }
        while diff < -std::f64::consts::PI {
            diff += 2.0 * std::f64::consts::PI;
        }
        let step = diff * (365.2422 / (2.0 * std::f64::consts::PI));
        jde += step;
        if step.abs() < 1e-6 {
            break;
        }
    }
    // Convert JDE to UTC+8 calendar day (JDE - 2440587.5 = Unix days UTC).
    let unix_secs = ((jde - 2_440_587.5) * 86_400.0).round() as i64;
    let cst_days = (unix_secs + 8 * 3600).div_euclid(86_400);
    let dn = gregorian_day_number(1970, 1, 1) + cst_days;
    let (y, m, d) = day_number_to_gregorian(dn);
    (y, m, d, unix_secs)
}

fn calendar_solar_terms(year: i32) -> Vec<(&'static str, i32, u32, u32, i64)> {
    let mut out = Vec::with_capacity(24);
    for idx in 1..=24usize {
        let term_index = (idx + 18) % 24;
        let base_year = if idx <= 5 { year - 1 } else { year };
        let (y, m, d, ts) = solar_term_date_cst(base_year, term_index);
        out.push((SOLAR_TERM_NAMES[term_index], y, m, d, ts));
    }
    out
}

fn solar_term_on_date(year: i32, month: u32, day: u32) -> Option<&'static str> {
    if !(1900..=2100).contains(&year) {
        return None;
    }
    calendar_solar_terms(year)
        .into_iter()
        .find(|&(_, y, m, d, _)| y == year && m == month && d == day)
        .map(|(name, _, _, _, _)| name)
}

fn upcoming_solar_terms(year: i32, month: u32, day: u32) -> Vec<String> {
    if !(1900..=2100).contains(&year) {
        return Vec::new();
    }
    let start_key = (year, month, day);
    let mut out = Vec::new();
    for ty in [year, year + 1] {
        for (idx, (name, y, m, d, _)) in calendar_solar_terms(ty).into_iter().enumerate() {
            if (ty == year || idx < 5) && (y, m, d) >= start_key {
                out.push(format!("{name} {y:04}-{m:02}-{d:02}"));
            }
        }
    }
    out
}

fn cycle_name(idx_1based: i32) -> String {
    let i = (idx_1based - 1).rem_euclid(60) as usize;
    format!("{}{}", STEMS[i % 10], BRANCHES[i % 12])
}

fn format_ganzhi(year: i32, month: u32, day: u32, hour: u32) -> String {
    // Convert local CST approximation to unix timestamp for solar-term year/month boundary.
    let days_since_1970 = gregorian_day_number(year, month, day) - gregorian_day_number(1970, 1, 1);
    let ts = days_since_1970 * 86_400 + (i64::from(hour) - 8) * 3600;

    let mut gz_year = year;
    let year_terms = |y: i32| -> Vec<i64> {
        let cur = calendar_solar_terms(y);
        let nxt = calendar_solar_terms(y + 1);
        let mut v: Vec<i64> = cur[2..].iter().map(|t| t.4).collect();
        v.extend(nxt[..2].iter().map(|t| t.4));
        v
    };
    let mut terms = year_terms(year);
    if ts < terms[0] {
        gz_year -= 1;
        terms = year_terms(gz_year);
    }
    let mut gz_month = 12i32;
    for i in 0..23 {
        if ts < terms[i + 1] {
            gz_month = ((i + 2) / 2) as i32;
            break;
        }
    }
    let year_idx = (gz_year - 1984).rem_euclid(60) + 1;
    let month_idx = (14 + (gz_year - 2010) * 12 + gz_month - 1).rem_euclid(60) + 1;
    let mut dn = gregorian_day_number(year, month, day);
    if hour == 23 {
        dn += 1;
    }
    let day_idx = ((dn - gregorian_day_number(2012, 8, 31)).rem_euclid(60) + 1) as i32;
    let hour_branch = (((hour + 1) / 2) % 12) as i32;
    let hour_idx = ((day_idx - 1) * 12 + hour_branch).rem_euclid(60) + 1;

    format!(
        "{}年{}月{}日{}时",
        cycle_name(year_idx),
        cycle_name(month_idx),
        cycle_name(day_idx),
        cycle_name(hour_idx)
    )
}

// ---------------------------------------------------------------------------
// 4. Chinese Numbers & Financial Currency (`S123.45`)
// ---------------------------------------------------------------------------

/// Translate Moran number / currency expressions (`S<digits>[.<digits>]`).
#[must_use]
pub fn translate_number(input: &str) -> Option<Vec<SpCandidate>> {
    if !input.starts_with('S') || input.len() < 2 {
        return None;
    }
    let rest = input.trim_start_matches('S');
    if rest.is_empty() {
        return None;
    }
    let mut parts = rest.split('.');
    let int_part = parts.next()?;
    let frac_part = parts.next();
    if parts.next().is_some() || int_part.is_empty() {
        return None;
    }
    if !int_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if let Some(f) = frac_part {
        if !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }

    const DIGIT_REG: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    const DIGIT_LOW: [&str; 10] = ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    const DIGIT_UPP: [&str; 10] = ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"];
    const DIGIT_FULL: [&str; 10] = ["０", "１", "２", "３", "４", "５", "６", "７", "８", "９"];
    const UNIT_LOW: [&str; 4] = ["", "十", "百", "千"];
    const UNIT_UPP: [&str; 4] = ["", "拾", "佰", "仟"];
    const CUR_FRAC: [&str; 4] = ["角", "分", "厘", "毫"];

    let int_val = int_part.parse::<u128>().ok();
    let regular = match int_val {
        Some(v) => {
            let mut s = format_cn_int(v, &DIGIT_REG, &UNIT_LOW);
            if let Some(stripped) = s.strip_prefix("一十") {
                s = format!("十{stripped}");
            }
            if let Some(f) = frac_part {
                s.push('点');
                s.push_str(&map_digits(f, &DIGIT_REG));
            }
            s
        }
        None => "数值超限！".to_owned(),
    };
    let code_num = {
        let mut s = map_digits(int_part, &DIGIT_LOW);
        if let Some(f) = frac_part {
            s.push('点');
            s.push_str(&map_digits(f, &DIGIT_LOW));
        }
        s
    };
    let upper = match int_val {
        Some(v) => {
            let mut s = format_cn_int(v, &DIGIT_UPP, &UNIT_UPP);
            if let Some(f) = frac_part {
                s.push('点');
                s.push_str(&map_digits(f, &DIGIT_UPP));
            }
            s
        }
        None => "数值超限！".to_owned(),
    };
    let currency = |digits: &[&str; 10], units: &[&str; 4]| -> String {
        let Some(v) = int_val else {
            return "数值超限！".to_owned();
        };
        let mut s = format_cn_int(v, digits, units);
        s.push('元');
        let f = frac_part.unwrap_or("");
        for (i, b) in f.bytes().take(CUR_FRAC.len()).enumerate() {
            s.push_str(digits[usize::from(b - b'0')]);
            s.push_str(CUR_FRAC[i]);
        }
        if f.len() < 2 {
            s.push('整');
        }
        s
    };
    let half = match frac_part {
        Some(f) => format!("{int_part}.{f}"),
        None => int_part.to_owned(),
    };
    let full = {
        let mut s = map_digits(int_part, &DIGIT_FULL);
        if let Some(f) = frac_part {
            s.push('．');
            s.push_str(&map_digits(f, &DIGIT_FULL));
        }
        s
    };

    let rows = [
        (regular, "〔常规〕"),
        (code_num, "〔编号〕"),
        (upper, "〔大写〕"),
        (currency(&DIGIT_UPP, &UNIT_UPP), "〔金额大写〕"),
        (currency(&DIGIT_LOW, &UNIT_LOW), "〔金额小写〕"),
        (half, "〔半角〕"),
        (full, "〔全角〕"),
    ];
    Some(
        rows.into_iter()
            .map(|(text, comment)| {
                SpCandidate::simple(text, comment, input, input.len(), CandSource::Special)
            })
            .collect(),
    )
}

fn map_digits(s: &str, table: &[&str; 10]) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_digit() {
            out.push_str(table[usize::from(b - b'0')]);
        }
    }
    out
}

fn format_cn_int_seg(seg: u32, digits: &[&str; 10], units: &[&str; 4]) -> String {
    let d = [seg % 10, (seg / 10) % 10, (seg / 100) % 10, (seg / 1000) % 10];
    let mut out = String::new();
    let mut last_pos: i32 = -1;
    for i in (0..4).rev() {
        if d[i] != 0 {
            if last_pos != -1 && last_pos - (i as i32) > 1 {
                out.push_str(digits[0]);
            }
            out.push_str(digits[d[i] as usize]);
            out.push_str(units[i]);
            last_pos = i as i32;
        }
    }
    out
}

fn format_big_unit(exp_groups: u32) -> String {
    if exp_groups == 0 {
        return String::new();
    }
    let yi_count = exp_groups / 2;
    let rem = exp_groups % 2;
    let mut s = String::new();
    if rem == 1 {
        s.push('万');
    }
    for _ in 0..yi_count {
        s.push('亿');
    }
    s
}

fn format_cn_int(mut n: u128, digits: &[&str; 10], units: &[&str; 4]) -> String {
    if n == 0 {
        return digits[0].to_owned();
    }
    let mut result = String::new();
    let mut group = 0u32;
    let mut last_seg = 1000u32;
    let mut first = true;
    while n > 0 {
        let seg = (n % 10_000) as u32;
        let seg_str = format_cn_int_seg(seg, digits, units);
        let unit_str = if seg_str.is_empty() {
            String::new()
        } else {
            format_big_unit(group)
        };
        let filler = if last_seg < 1000 && !first { digits[0] } else { "" };
        result = format!("{seg_str}{unit_str}{filler}{result}");
        last_seg = seg;
        n /= 10_000;
        group += 1;
        if seg != 0 {
            first = false;
        }
    }
    result
}

// ---------------------------------------------------------------------------
// 5. Unicode Codepoint Input (`U9b54`)
// ---------------------------------------------------------------------------

/// Translate Moran Unicode input (`U<2..=6 hex digits>`).
#[must_use]
pub fn translate_unicode(input: &str) -> Option<Vec<SpCandidate>> {
    let hex = input.strip_prefix('U')?;
    if hex.len() < 2 || hex.len() > 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let code = u32::from_str_radix(hex, 16).ok()?;
    let mut out = Vec::new();
    if code > 0x10_FFFF {
        out.push(SpCandidate::simple("数值超限！", "", input, input.len(), CandSource::Special));
        return Some(out);
    }
    if let Some(ch) = char::from_u32(code) {
        out.push(SpCandidate::simple(
            ch.to_string(),
            format!("U+{code:x}"),
            input,
            input.len(),
            CandSource::Special,
        ));
    }
    if code < 0x1000 {
        for i in 0..16u32 {
            if let Some(ch) = char::from_u32(code * 16 + i) {
                out.push(SpCandidate::simple(
                    ch.to_string(),
                    format!("U+{code:x}~{i:x}"),
                    input,
                    input.len(),
                    CandSource::Special,
                ));
            }
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// 6. Symbols & Kaomoji (`/xl`, `/orz`, `/tab`, `/kg`, ...)
// ---------------------------------------------------------------------------

/// Translate `/`-prefixed symbols and kaomoji from `SymbolDb`.
#[must_use]
pub fn translate_symbols(input: &str, assets: &ShuangpinAssets, limit: usize) -> Option<Vec<SpCandidate>> {
    if !input.starts_with('/') {
        return None;
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let syms = &assets.shared.symbols;

    // Exact code hits first.
    for sym in syms.exact(input) {
        if seen.insert(sym.clone()) {
            out.push(SpCandidate::simple(sym.clone(), input, input, input.len(), CandSource::Special));
            if out.len() >= limit {
                return Some(out);
            }
        }
    }
    // Prefix discovery (shows primary symbol of each matching sub-code).
    for (code, sym) in syms.matching_codes(input, limit) {
        if code == input {
            continue;
        }
        if seen.insert(sym.to_owned()) {
            out.push(SpCandidate::simple(sym.to_owned(), code, input, input.len(), CandSource::Special));
            if out.len() >= limit {
                return Some(out);
            }
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// 7. Reverse Lookup (Wildcard, Two-part ZRLF, Stroke)
// ---------------------------------------------------------------------------

/// Format active scheme's reading(s) + natural-code aux for `ch`:
/// - Shuangpin (`Some(map)`): e.g. `"hk[nz]"` in ZRM or `"hc[nz]"` in Flypy.
/// - Quanpin (`None`): e.g. `"hao[nz]"`.
#[must_use]
pub fn format_sp_aux_annotation(
    ch: char,
    map: Option<&DoublePinyin>,
    assets: &ShuangpinAssets,
) -> String {
    let mut codes: Vec<String> = Vec::new();
    if let Some(py_hint) = assets.shared.pinyin_hint.hint(ch) {
        for raw_syl in py_hint.split([' ', ',', ';', '〔', '〕', '｜', '|', '/']) {
            let ascii = strip_pinyin_tones(raw_syl);
            if ascii.is_empty() {
                continue;
            }
            if let Some(sp_map) = map {
                if let Some([a, b]) = sp_map.encode_syllable(&ascii) {
                    let sp = format!("{}{}", char::from(a), char::from(b));
                    if !codes.contains(&sp) {
                        codes.push(sp);
                    }
                }
            } else if !codes.contains(&ascii) {
                codes.push(ascii);
            }
        }
    }
    let aux_codes: Vec<String> = assets
        .shared
        .aux
        .entries(ch)
        .iter()
        .map(|e| format!("{}{}", char::from(e.aux[0]), char::from(e.aux[1])))
        .collect();
    match (codes.is_empty(), aux_codes.is_empty()) {
        (false, false) => format!("{}[{}]", codes.join("/"), aux_codes.join(" ")),
        (false, true) => codes.join("/"),
        (true, false) => format!("[{}]", aux_codes.join(" ")),
        (true, true) => String::new(),
    }
}

/// Strip tone diacritics from tone-marked pinyin (e.g. `"hǎo"` → `"hao"`, `"lǜ"` → `"lv"`).
#[must_use]
pub fn strip_pinyin_tones(syl: &str) -> String {
    let mut out = String::with_capacity(syl.len());
    for ch in syl.chars() {
        match ch {
            'a'..='z' => out.push(ch),
            'A'..='Z' => out.push(ch.to_ascii_lowercase()),
            'ā' | 'á' | 'ǎ' | 'à' => out.push('a'),
            'ē' | 'é' | 'ě' | 'è' => out.push('e'),
            'ī' | 'í' | 'ǐ' | 'ì' => out.push('i'),
            'ō' | 'ó' | 'ǒ' | 'ò' => out.push('o'),
            'ū' | 'ú' | 'ǔ' | 'ù' => out.push('u'),
            'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' => out.push('v'),
            'ń' | 'ň' | 'ǹ' => out.push('n'),
            'ḿ' => out.push('m'),
            _ => {}
        }
    }
    out
}

/// Translate Moran reverse lookup queries:
/// - `obh<h|s|p|n|z>+`: five-stroke reverse lookup (`stroke.hdict`)
/// - `olf<letters>` or `` `<letters> ``: two-part ZRLF reverse lookup (`zrlf.hdict`)
/// - Wildcard queries containing `` ` ``: Shuangpin `` hk` ``, `` hkn` ``, `` hk`z ``,
///   Quanpin `` hao` ``, `` hao`n` ``, `` hao``z ``, and aux-only `` ``nz ``, `` ```z ``
#[must_use]
pub fn translate_reverse(
    input: &str,
    map: Option<&DoublePinyin>,
    lexicon: &PinyinLexicon,
    assets: &ShuangpinAssets,
    config: Config,
    limit: usize,
) -> Option<Vec<SpCandidate>> {
    // 1. Five-stroke reverse lookup (`obh` + h/s/p/n/z).
    if let Some(strokes) = input.strip_prefix("obh") {
        if !strokes.is_empty() && strokes.bytes().all(|b| matches!(b, b'h' | b's' | b'p' | b'n' | b'z')) {
            return Some(prefix_table_reverse(
                input,
                &assets.shared.stroke,
                strokes,
                map,
                assets,
                limit,
            ));
        }
        if strokes.is_empty() {
            // Let `obh` wait cleanly with a helpful prompt when typing stroke reverse.
            return Some(Vec::new());
        }
    }

    // 2. Two-part ZRLF reverse (`olf<letters>`).
    if let Some(q) = input.strip_prefix("olf") {
        if q.is_empty() {
            return Some(Vec::new());
        }
        if q.bytes().all(|b| b.is_ascii_lowercase()) {
            return Some(prefix_table_reverse(input, &assets.shared.zrlf, q, map, assets, limit));
        }
    }

    // 3. Any input containing `` ` `` may enter reverse/wildcard lookup.
    if !input.contains('`') {
        return None;
    }

    // Bare `` ` `` → waiting for reverse query (Space commits literal `` ` `` in Session).
    if input == "`" {
        return Some(Vec::new());
    }

    // ` ``... ` (double backtick): aux-only wildcard (e.g. `` ``nz ``, `` ``n ``, `` ```z ``).
    if let Some(after_two) = input.strip_prefix("``") {
        let mut chars: Vec<char> = Vec::new();
        let bytes = after_two.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_lowercase() {
            chars.extend_from_slice(assets.shared.aux.chars_for_aux1(bytes[0]));
        } else if bytes.len() == 2 && bytes[0].is_ascii_lowercase() && bytes[1].is_ascii_lowercase() {
            chars.extend_from_slice(assets.shared.aux.chars_for_aux2([bytes[0], bytes[1]]));
        } else if bytes.len() == 2 && bytes[0] == b'`' && bytes[1].is_ascii_lowercase() {
            chars = assets.shared.aux.chars_for_aux_second(bytes[1], limit * 2);
        }
        return Some(chars_to_reverse_cands(input, chars, map, lexicon, assets, limit));
    }

    // Leading single backtick `` `<letters> `` → ZRLF two-part reverse lookup.
    if let Some(q) = input.strip_prefix('`') {
        if !q.contains('`') && q.bytes().all(|b| b.is_ascii_lowercase()) {
            let mut out = prefix_table_reverse(input, &assets.shared.zrlf, q, map, assets, limit);
            if out.is_empty() && q.len() == 2 {
                let qb = q.as_bytes();
                let chars = assets.shared.aux.chars_for_aux2([qb[0], qb[1]]).to_vec();
                out = chars_to_reverse_cands(input, chars, map, lexicon, assets, limit);
            }
            return Some(out);
        }
    }

    if let Some(map) = map {
        // Shuangpin inline wildcard starting with 2-key SP syllable (`hk\``, `hkn\``, `hk\`z`).
        let bytes = input.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_lowercase() && bytes[1].is_ascii_lowercase() {
            let syls = map.pair_syllables(
                bytes[0],
                bytes[1],
                config.shuangpin_flykeys,
                config.shuangpin_fuzzy,
            );
            if !syls.is_empty() {
                let tail = &bytes[2..];
                let filter_aux1 = match tail {
                    [b'`'] | [b'`', b'`'] => None,
                    [a1, b'`'] if a1.is_ascii_lowercase() => Some(*a1),
                    _ => None,
                };
                let filter_aux2 = match tail {
                    [b'`', a2] if a2.is_ascii_lowercase() => Some(*a2),
                    _ => None,
                };
                let is_valid_pattern = matches!(
                    tail,
                    [b'`'] | [b'`', b'`'] | [b'a'..=b'z', b'`'] | [b'`', b'a'..=b'z']
                );
                if is_valid_pattern {
                    return Some(wildcard_syllables_reverse(
                        input,
                        &syls,
                        filter_aux1,
                        filter_aux2,
                        Some(map),
                        lexicon,
                        assets,
                        limit,
                    ));
                }
            }
        }
        return Some(Vec::new());
    }

    // Quanpin (`map == None`): only intercept explicit single-syllable wildcard
    // patterns (`<syl>\``, `<syl>\`<a1>\``, `<syl>\`\`<a2>`), returning `None`
    // for inline backtick aux strings (`hao\`n`, `hao\`nz`, `ni\`rhao\`n`,
    // `fuzhumoshi\`i`, `fuzhumoshi\``).
    if let Some((syl_raw, a2_str)) = input.split_once("``") {
        let b2 = a2_str.as_bytes();
        if !syl_raw.contains('`')
            && crate::pinyin::syllables::is_syllable_text(syl_raw)
            && (b2.is_empty() || (b2.len() == 1 && b2[0].is_ascii_lowercase()))
        {
            let syls = quanpin_wildcard_syllables(syl_raw, config.shuangpin_fuzzy);
            let filter_aux2 = b2.first().copied();
            return Some(wildcard_syllables_reverse(
                input,
                &syls,
                None,
                filter_aux2,
                None,
                lexicon,
                assets,
                limit,
            ));
        }
        return None;
    }

    if let Some(stem) = input.strip_suffix('`') {
        if let Some((syl_raw, a1_str)) = stem.split_once('`') {
            let b1 = a1_str.as_bytes();
            if !syl_raw.contains('`')
                && crate::pinyin::syllables::is_syllable_text(syl_raw)
                && b1.len() == 1
                && b1[0].is_ascii_lowercase()
            {
                let syls = quanpin_wildcard_syllables(syl_raw, config.shuangpin_fuzzy);
                return Some(wildcard_syllables_reverse(
                    input,
                    &syls,
                    Some(b1[0]),
                    None,
                    None,
                    lexicon,
                    assets,
                    limit,
                ));
            }
        } else if crate::pinyin::syllables::is_syllable_text(stem) {
            let syls = quanpin_wildcard_syllables(stem, config.shuangpin_fuzzy);
            return Some(wildcard_syllables_reverse(
                input,
                &syls,
                None,
                None,
                None,
                lexicon,
                assets,
                limit,
            ));
        }
    }

    None
}

fn quanpin_wildcard_syllables(syl_raw: &str, fuzzy: crate::config::FuzzyPinyin) -> Vec<String> {
    let canon = crate::pinyin::syllables::canonical(syl_raw);
    let mut syls = vec![canon.to_owned()];
    if fuzzy.any() {
        for alt in crate::pinyin::expand_fuzzy_syllable(canon, fuzzy) {
            if !syls.contains(&alt) {
                syls.push(alt);
            }
        }
    }
    syls
}

#[allow(clippy::too_many_arguments)]
fn wildcard_syllables_reverse(
    raw_input: &str,
    syls: &[String],
    filter_aux1: Option<u8>,
    filter_aux2: Option<u8>,
    map: Option<&DoublePinyin>,
    lexicon: &PinyinLexicon,
    assets: &ShuangpinAssets,
    limit: usize,
) -> Vec<SpCandidate> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for syl in syls {
        let key = crate::pinyin::syllables::pack_ids(&[syl.as_str()]);
        if key == 0 {
            continue;
        }
        for (text, _, _) in lexicon.words_under(key, 512) {
            let mut it = text.chars();
            let (Some(ch), None) = (it.next(), it.next()) else {
                continue;
            };
            if let Some(a1) = filter_aux1 {
                if !assets.shared.aux.matches_aux1(ch, a1) {
                    continue;
                }
            }
            if let Some(a2) = filter_aux2 {
                if !assets.shared.aux.entries(ch).iter().any(|e| e.aux[1] == a2) {
                    continue;
                }
            }
            if !seen.insert(ch) {
                continue;
            }
            let comment = format_sp_aux_annotation(ch, map, assets);
            out.push(SpCandidate::simple(
                ch.to_string(),
                comment,
                raw_input,
                raw_input.len(),
                CandSource::Reverse,
            ));
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

fn prefix_table_reverse(
    raw_input: &str,
    table: &super::assets::PrefixTable,
    query: &str,
    map: Option<&DoublePinyin>,
    assets: &ShuangpinAssets,
    limit: usize,
) -> Vec<SpCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (text, code) in table.lookup_prefix(query, limit * 2) {
        if !seen.insert(text.to_owned()) {
            continue;
        }
        let mut chars = text.chars();
        let comment = match (chars.next(), chars.next()) {
            (Some(ch), None) => {
                let ann = format_sp_aux_annotation(ch, map, assets);
                if code == query {
                    ann
                } else if ann.is_empty() {
                    code.to_owned()
                } else {
                    format!("{ann} ({code})")
                }
            }
            _ => if code == query { String::new() } else { code.to_owned() },
        };
        out.push(SpCandidate::simple(
            text.to_owned(),
            comment,
            raw_input,
            raw_input.len(),
            CandSource::Reverse,
        ));
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn chars_to_reverse_cands(
    raw_input: &str,
    mut chars: Vec<char>,
    map: Option<&DoublePinyin>,
    lexicon: &PinyinLexicon,
    assets: &ShuangpinAssets,
    limit: usize,
) -> Vec<SpCandidate> {
    // Order by lexicon frequency descending so common characters appear first.
    chars.sort_by(|&a, &b| {
        let wa = lexicon.text_weight(&a.to_string());
        let wb = lexicon.text_weight(&b.to_string());
        wb.partial_cmp(&wa).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for ch in chars {
        if !seen.insert(ch) {
            continue;
        }
        let comment = format_sp_aux_annotation(ch, map, assets);
        out.push(SpCandidate::simple(
            ch.to_string(),
            comment,
            raw_input,
            raw_input.len(),
            CandSource::Reverse,
        ));
        if out.len() >= limit {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 8. English Mixed Input (`shuangpin_english`) + Capitalizer + WordCreator
// ---------------------------------------------------------------------------

/// Whether `input` should query the English translator.
#[must_use]
pub fn should_query_english(input: &str) -> bool {
    if input.is_empty() {
        return false;
    }
    if is_manual_english_add(input).is_some() {
        return true;
    }
    if !input.bytes().all(|b| b.is_ascii_alphabetic() || b == b'/') {
        return false;
    }
    let has_upper = input.bytes().any(|b| b.is_ascii_uppercase());
    has_upper || input.len() >= 4
}

/// Detect manual English word creation (`<word>/ad` or `<word>/add`).
#[must_use]
pub fn is_manual_english_add(input: &str) -> Option<String> {
    let base = input.strip_suffix("/add").or_else(|| input.strip_suffix("/ad"))?;
    if base.is_empty()
        || !base.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        || base.ends_with('/')
        || !base.bytes().all(|b| b.is_ascii_alphabetic() || b == b'/')
    {
        return None;
    }
    Some(base.replace('/', " "))
}

/// Translate English mixed-input candidates with Moran Capitalizer & WordCreator.
#[must_use]
pub fn translate_english(
    input: &str,
    assets: &ShuangpinAssets,
    limit: usize,
) -> Vec<SpCandidate> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Manual `/ad` or `/add` word creation (top priority with `*` indicator).
    if let Some(word) = is_manual_english_add(input) {
        emit_new_english_variants(&word, input, "*", &mut out, &mut seen);
        return out;
    }

    if !should_query_english(input) {
        return out;
    }

    let lookup_key = input.replace('/', "").to_ascii_lowercase();
    if lookup_key.is_empty() {
        return out;
    }

    let mut raw_hits: Vec<(String, f64)> = Vec::new();
    // User English words first (boosted quality).
    for (idx, word) in assets.english_user.search(&lookup_key, limit).into_iter().enumerate() {
        raw_hits.push((word, 100.0 - idx as f64));
    }
    // Bundled English dictionary.
    for (idx, (word, code)) in assets
        .shared
        .english
        .lookup_prefix(&lookup_key, (limit * 4).max(32))
        .into_iter()
        .enumerate()
    {
        let exact_bonus = if code == lookup_key { 10.0 } else { 0.0 };
        raw_hits.push((word.to_owned(), exact_bonus - idx as f64 * 0.1));
    }

    // Apply Moran Capitalizer to every hit.
    let input_has_upper = input.bytes().any(|b| b.is_ascii_uppercase());
    let input_all_caps = input_has_upper
        && input
            .bytes()
            .filter(|b| b.is_ascii_alphabetic())
            .all(|b| b.is_ascii_uppercase());
    let input_first_cap = input_has_upper
        && !input_all_caps
        && input.as_bytes()[0].is_ascii_uppercase()
        && input.as_bytes()[1..].iter().all(|b| b.is_ascii_lowercase() || *b == b'/');
    let input_no_slash = input.replace('/', "");

    for (word, quality) in raw_hits {
        let adjusted = if !input_has_upper {
            Some(word)
        } else if is_proper_english(&word) {
            if match_case_ignoring_spaces(&word, &input_no_slash) {
                Some(word)
            } else {
                None
            }
        } else if input_all_caps {
            Some(word.to_ascii_uppercase())
        } else if input_first_cap {
            Some(capitalize_words(&word))
        } else {
            None
        };

        if let Some(text) = adjusted {
            if seen.insert(text.clone()) {
                let mut cand = SpCandidate::simple(
                    text,
                    "",
                    input,
                    input.len(),
                    CandSource::English,
                );
                cand.quality = quality;
                out.push(cand);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }

    out
}

/// Auto-trigger English WordCreator when no Chinese or English candidates exist
/// (matching `moran_english.lua` `auto_trigger`).
#[must_use]
pub fn auto_english_new_word_candidates(input: &str) -> Vec<SpCandidate> {
    if input.is_empty()
        || input.ends_with('/')
        || !input.as_bytes()[0].is_ascii_alphabetic()
        || !input.bytes().all(|b| b.is_ascii_alphabetic() || b == b'/')
    {
        return Vec::new();
    }
    let word = input.replace('/', " ");
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    emit_new_english_variants(&word, input, "", &mut out, &mut seen);
    out
}

fn emit_new_english_variants(
    word: &str,
    raw_input: &str,
    comment: &str,
    out: &mut Vec<SpCandidate>,
    seen: &mut HashSet<String>,
) {
    if seen.insert(word.to_owned()) {
        out.push(SpCandidate::simple(
            word.to_owned(),
            comment,
            raw_input,
            raw_input.len(),
            CandSource::EnglishNewWord,
        ));
    }
    if !is_proper_english(word) {
        let cap = capitalize_words(word);
        if seen.insert(cap.clone()) {
            out.push(SpCandidate::simple(
                cap,
                comment,
                raw_input,
                raw_input.len(),
                CandSource::EnglishNewWord,
            ));
        }
        let up = word.to_ascii_uppercase();
        if seen.insert(up.clone()) {
            out.push(SpCandidate::simple(
                up,
                comment,
                raw_input,
                raw_input.len(),
                CandSource::EnglishNewWord,
            ));
        }
    }
}

fn is_proper_english(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_uppercase())
}

fn match_case_ignoring_spaces(candidate: &str, input: &str) -> bool {
    let a: String = candidate.chars().filter(|&c| c != ' ').collect();
    let min_len = a.len().min(input.len());
    a.as_bytes()[..min_len] == input.as_bytes()[..min_len]
}

fn capitalize_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_start = true;
    for ch in s.chars() {
        if ch == ' ' {
            out.push(ch);
            at_start = true;
        } else if at_start {
            out.push(ch.to_ascii_uppercase());
            at_start = false;
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::shuangpin::assets::ShuangpinAssets;

    fn sample_dt() -> (i64, LocalDateTime) {
        // 2026-02-17 09:30:05 Tuesday (2026 Lunar New Year: 丙午年(马)正月初一!)
        let dt = LocalDateTime {
            year: 2026,
            month: 2,
            day: 17,
            hour: 9,
            minute: 30,
            second: 5,
            weekday: 2,
            yday: 48,
            utc_offset_secs: 8 * 3600,
        };
        (1_771_291_805, dt)
    }

    #[test]
    fn quick_symbols_and_panacea_split() {
        assert_eq!(lookup_quick_symbol(b'w', ""), Some("？".to_owned()));
        assert_eq!(lookup_quick_symbol(b'q', ""), Some("：“".to_owned()));
        assert_eq!(lookup_quick_symbol(b';', ""), Some("；".to_owned()));
        assert_eq!(lookup_quick_symbol(b'd', "你好"), Some("你好".to_owned()));
        assert_eq!(lookup_quick_symbol(b'd', ""), None);

        assert_eq!(split_panacea("tnfb//tbnkfgbk"), Some(("tnfb", "tbnkfgbk")));
        assert_eq!(split_panacea("tnfb//"), Some(("tnfb", "")));
        assert_eq!(split_panacea("//abc"), None);
        assert_eq!(split_panacea("nihk"), None);
    }

    #[test]
    fn datetime_lunar_solar_terms_and_calendar_query() {
        let (ts, dt) = sample_dt();
        let orq = translate_datetime_at("orq", ts, dt).expect("orq");
        assert_eq!(orq[0].text, "2026-02-17");
        assert!(orq.iter().any(|c| c.text == "2026年2月17日"));
        assert!(orq.iter().any(|c| c.text == "二〇二六年二月十七日"));
        assert!(orq.iter().any(|c| c.text.contains("丙午年(马)正月初一")));

        let osj = translate_datetime_at("osj", ts, dt).expect("osj");
        assert_eq!(osj[0].text, "09:30");
        assert_eq!(osj[0].comment, "巳时(隅中)");

        let oxq = translate_datetime_at("oxq", ts, dt).expect("oxq");
        assert_eq!(oxq[0].text, "周二");
        assert_eq!(oxq[1].text, "星期二");

        let ojq = translate_datetime_at("ojq", ts, dt).expect("ojq");
        assert!(ojq.iter().any(|c| c.text.starts_with("雨水 2026-02-18") || c.text.starts_with("雨水 2026-02-19")));

        let q = translate_datetime_at("N20260217", ts, dt).expect("N query");
        assert!(q.iter().any(|c| c.text == "2026年02月17日"));
        assert!(q.iter().any(|c| c.text == "丙午年(马)正月初一"));

        // Reverse Lunar -> Gregorian: 2026 正月初一 -> 2026-02-17
        assert_eq!(lunar_to_gregorian(2026, 1, 1, false), Some((2026, 2, 17)));
    }

    #[test]
    fn numbers_and_unicode_translators() {
        let n = translate_number("S123.45").expect("number");
        assert_eq!(n[0].text, "一百二十三点四五");
        assert_eq!(n[3].text, "壹佰贰拾叁元肆角伍分");
        assert_eq!(n[5].text, "123.45");
        assert_eq!(n[6].text, "１２３．４５");

        let n10 = translate_number("S15").expect("15");
        assert_eq!(n10[0].text, "十五");
        assert_eq!(n10[3].text, "壹拾伍元整");

        let u = translate_unicode("U9b54").expect("unicode");
        assert_eq!(u[0].text, "魔");
        assert_eq!(u[0].comment, "U+9b54");
    }

    #[test]
    fn symbols_reverse_and_english_against_shipped_assets() {
        use std::sync::Arc;
        use crate::shuangpin::assets::{EnglishUserStore, PinStore, SharedShuangpinTables};

        let zrm_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/schemes/zrmpy");
        let assets = ShuangpinAssets::load_for_scheme(
            Some(&zrm_dir),
            &SharedShuangpinTables::new(),
            Arc::new(PinStore::in_memory()),
            Arc::new(EnglishUserStore::in_memory()),
        );
        let map = DoublePinyin::load(zrm_dir.join("shuangpin.toml")).expect("zrm");
        let lex = PinyinLexicon::parse("好\thao\t50000\n号\thao\t20000\n魔\tmo\t10000\n林\tlin\t15000\n");

        // Symbols `/orz`
        let syms = translate_symbols("/orz", &assets, 20).expect("symbols");
        assert!(!syms.is_empty());

        // Two-part ZRLF reverse (`olfuvuv` -> `淼`/`沝` 水水, `olfmumu` -> `林` 木木)
        let zrlf_water = translate_reverse("olfuvuv", Some(&map), &lex, &assets, Config::default(), 10).expect("zrlf water");
        assert!(zrlf_water.iter().any(|c| c.text == "淼"), "got {:?}", zrlf_water.iter().map(|c| &c.text).collect::<Vec<_>>());
        let zrlf = translate_reverse("olfmumu", Some(&map), &lex, &assets, Config::default(), 10).expect("zrlf");
        assert!(zrlf.iter().any(|c| c.text == "林"), "got {:?}", zrlf.iter().map(|c| &c.text).collect::<Vec<_>>());
        let lin = zrlf.iter().find(|c| c.text == "林").unwrap();
        assert!(lin.comment.contains("ln["), "expected zrm sp+aux, got {}", lin.comment);

        // Stroke reverse (`obhhsp`)
        let st = translate_reverse("obhhsp", Some(&map), &lex, &assets, Config::default(), 10).expect("stroke");
        assert!(!st.is_empty());

        // Wildcard reverse (`hk\`z` -> `好`, ``` ``nz ``` -> `好`)
        let w1 = translate_reverse("hk`z", Some(&map), &lex, &assets, Config::default(), 10).expect("wild1");
        assert_eq!(w1[0].text, "好");
        let w2 = translate_reverse("``nz", Some(&map), &lex, &assets, Config::default(), 10).expect("wild2");
        assert!(w2.iter().any(|c| c.text == "好"));

        // Quanpin reverse & wildcard (`map = None`)
        assert_eq!(format_sp_aux_annotation('好', None, &assets), "hao[nz]");
        let qp_zrlf = translate_reverse("olfmumu", None, &lex, &assets, Config::default(), 10).expect("qp zrlf");
        let qp_lin = qp_zrlf.iter().find(|c| c.text == "林").expect("林");
        assert!(qp_lin.comment.contains("lin["), "expected quanpin py+aux, got {}", qp_lin.comment);
        let qp_stroke = translate_reverse("obhhsp", None, &lex, &assets, Config::default(), 10).expect("qp stroke");
        assert!(!qp_stroke.is_empty());
        let qp_aux = translate_reverse("``nz", None, &lex, &assets, Config::default(), 10).expect("qp ``nz");
        assert!(qp_aux.iter().any(|c| c.text == "好"));
        let qp_w0 = translate_reverse("hao`", None, &lex, &assets, Config::default(), 10).expect("qp hao`");
        assert_eq!(qp_w0[0].text, "好");
        assert_eq!(qp_w0[0].comment, "hao[nz]");
        let qp_w1 = translate_reverse("hao`n`", None, &lex, &assets, Config::default(), 10).expect("qp hao`n`");
        assert_eq!(qp_w1[0].text, "好");
        let qp_w2 = translate_reverse("hao``z", None, &lex, &assets, Config::default(), 10).expect("qp hao``z");
        assert_eq!(qp_w2[0].text, "好");
        // Quanpin inline aux strings must return None so Hybrid/AuxFilter decodes them!
        for inline in ["hao`n", "hao`nz", "ni`rhao`n", "fuzhumoshi`i", "fuzhumoshi`"] {
            assert!(
                translate_reverse(inline, None, &lex, &assets, Config::default(), 10).is_none(),
                "Quanpin inline aux {inline:?} must NOT be swallowed by reverse lookup"
            );
        }

        // English Capitalizer + manual `/add`
        let eng_lo = translate_english("iphone", &assets, 10);
        assert!(eng_lo.iter().any(|c| c.text == "iPhone"));
        let eng_cap = translate_english("Hello", &assets, 10);
        assert!(eng_cap.iter().any(|c| c.text == "Hello"));
        let eng_all = translate_english("HELLO", &assets, 10);
        assert!(eng_all.iter().any(|c| c.text == "HELLO"));
        let eng_add = translate_english("Panda/Eats/add", &assets, 10);
        assert_eq!(eng_add[0].text, "Panda Eats");
        assert_eq!(eng_add[0].comment, "*");
        assert_eq!(eng_add[0].source, CandSource::EnglishNewWord);
    }
}
