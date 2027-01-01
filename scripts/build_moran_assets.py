#!/usr/bin/env python3
"""Build compressed `.hdict` Shuangpin data assets from rime-moran & rime-stroke.

Usage:
    python3 scripts/build_moran_assets.py \\
        --moran /path/to/rime-moran \\
        --stroke /path/to/stroke.dict.yaml \\
        --out-root /path/to/Hime/data

Generates HDCT v1 raw-deflate containers (read natively by `hime_core::hdict`):
  - data/shuangpin/aux_zrm.hdict      (char \\t aux \\t chai)
  - data/shuangpin/zrlf.hdict         (char \\t code)
  - data/shuangpin/stroke.hdict       (char \\t strokes)
  - data/shuangpin/charset.hdict      (char \\t flag)
  - data/shuangpin/pinyinhint.hdict   (char \\t readings)
  - data/shuangpin/t2s.hdict          (trad \\t simp)
  - data/shuangpin/s2t.hdict          (simp \\t trad)
  - data/shuangpin/emoji.hdict        (simp_word \\t emoji1 emoji2 ...)
  - data/shuangpin/english.hdict      (word \\t lower_key)
  - data/shuangpin/symbols.hdict      (/code \\t sym1 \\t sym2 ...)
  - data/schemes/zrmpy/fixed.hdict    (text \\t code)
  - data/schemes/flypy/fixed.hdict    (text \\t code)
  - data/schemes/pinyin/fixed.hdict   (text \\t code)
"""

from __future__ import annotations

import argparse
import re
import struct
import zlib
from collections import OrderedDict, defaultdict
from pathlib import Path

# ---------------------------------------------------------------------------
# HDCT v1 writer (exact match for crates/hime-core/src/hdict.rs)
# ---------------------------------------------------------------------------

HDCT_MAGIC = b"HDCT"
HDCT_VERSION = 1
HDCT_CODEC_DEFLATE = 1
HDCT_HEADER_LEN = 64


def read_hdict_lines(path: Path) -> list[str]:
    """Read UTF-8 lines from an HDCT v1 deflate container or plain text file."""
    raw = path.read_bytes()
    if raw[:4] == HDCT_MAGIC and len(raw) >= HDCT_HEADER_LEN:
        payload = zlib.decompress(raw[HDCT_HEADER_LEN:], -15).decode("utf-8")
        return payload.splitlines()
    return raw.decode("utf-8").splitlines()


def write_hdict(path: Path, lines: list[str], kind: int = 2, flags: int = 0) -> tuple[int, int]:
    """Write UTF-8 newline-terminated lines into an HDCT v1 deflate container."""
    payload = ("\n".join(lines) + "\n").encode("utf-8") if lines else b""
    compressor = zlib.compressobj(9, zlib.DEFLATED, -15)
    stored = compressor.compress(payload) + compressor.flush()
    payload_crc = zlib.crc32(payload) & 0xFFFFFFFF

    header = bytearray(HDCT_HEADER_LEN)
    struct.pack_into(
        "<4sHHHHIQQII",
        header,
        0,
        HDCT_MAGIC,
        HDCT_VERSION,
        kind,
        HDCT_CODEC_DEFLATE,
        flags,
        len(lines),
        len(payload),
        len(stored),
        payload_crc,
        0,
    )
    header_crc = zlib.crc32(header) & 0xFFFFFFFF
    struct.pack_into("<I", header, 36, header_crc)

    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(bytes(header) + stored)
    return len(lines), len(header) + len(stored)


# ---------------------------------------------------------------------------
# ZRM <-> Flypy syllable conversion (mirrors rime-moran/tools/{zrmify,flypyify})
# ---------------------------------------------------------------------------

ZRM_FINALS = {
    "a": "a", "o": "o", "e": "e", "i": "i", "u": "u", "v": "v",
    "ai": "l", "ei": "z", "ui": "v", "ao": "k", "ou": "b", "iu": "q",
    "ie": "x", "ve": "t", "ue": "t", "an": "j", "en": "f", "in": "n",
    "un": "p", "ang": "h", "eng": "g", "ing": "y", "ong": "s",
    "ia": "w", "iao": "c", "ian": "m", "iang": "d", "iong": "s",
    "ua": "w", "uo": "o", "uai": "y", "uan": "r", "uang": "d",
}

FLYPY_FINALS = {
    "a": "a", "o": "o", "e": "e", "i": "i", "u": "u", "v": "v",
    "ai": "d", "ei": "w", "ui": "v", "ao": "c", "ou": "z", "iu": "q",
    "ie": "p", "ve": "t", "ue": "t", "an": "j", "en": "f", "in": "b",
    "un": "y", "ang": "h", "eng": "g", "ing": "k", "ong": "s",
    "ia": "x", "iao": "n", "ian": "m", "iang": "l", "iong": "s",
    "ua": "x", "uo": "o", "uai": "k", "uan": "r", "uang": "l",
}

ALL_SYLLABLES = [
    "a", "ai", "an", "ang", "ao",
    "ba", "bai", "ban", "bang", "bao", "bei", "ben", "beng", "bi", "bian", "biao", "bie", "bin", "bing", "bo", "bu",
    "ca", "cai", "can", "cang", "cao", "ce", "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen",
    "cheng", "chi", "chong", "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun", "chuo", "ci", "cong",
    "cou", "cu", "cuan", "cui", "cun", "cuo",
    "da", "dai", "dan", "dang", "dao", "de", "dei", "den", "deng", "di", "dia", "dian", "diao", "die", "ding", "diu",
    "dong", "dou", "du", "duan", "dui", "dun", "duo",
    "e", "ei", "en", "eng", "er",
    "fa", "fan", "fang", "fei", "fen", "feng", "fiao", "fo", "fou", "fu",
    "ga", "gai", "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou", "gu", "gua", "guai", "guan", "guang",
    "gui", "gun", "guo",
    "ha", "hai", "han", "hang", "hao", "he", "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang",
    "hui", "hun", "huo",
    "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu", "ju", "juan", "jue", "jun",
    "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken", "keng", "kong", "kou", "ku", "kua", "kuai", "kuan", "kuang",
    "kui", "kun", "kuo",
    "la", "lai", "lan", "lang", "lao", "le", "lei", "leng", "li", "lia", "lian", "liang", "liao", "lie", "lin", "ling",
    "liu", "lo", "long", "lou", "lu", "luan", "lun", "luo", "lv", "lve",
    "ma", "mai", "man", "mang", "mao", "me", "mei", "men", "meng", "mi", "mian", "miao", "mie", "min", "ming", "miu",
    "mo", "mou", "mu",
    "na", "nai", "nan", "nang", "nao", "ne", "nei", "nen", "neng", "ni", "nian", "niang", "niao", "nie", "nin", "ning",
    "niu", "nong", "nou", "nu", "nuan", "nun", "nuo", "nv", "nve",
    "o", "ou",
    "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao", "pie", "pin", "ping", "po", "pou", "pu",
    "qi", "qia", "qian", "qiang", "qiao", "qie", "qin", "qing", "qiong", "qiu", "qu", "quan", "que", "qun",
    "ran", "rang", "rao", "re", "ren", "reng", "ri", "rong", "rou", "ru", "rua", "ruan", "rui", "run", "ruo",
    "sa", "sai", "san", "sang", "sao", "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao", "she", "shei",
    "shen", "sheng", "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang", "shui", "shun", "shuo", "si", "song",
    "sou", "su", "suan", "sui", "sun", "suo",
    "ta", "tai", "tan", "tang", "tao", "te", "tei", "teng", "ti", "tian", "tiao", "tie", "ting", "tong", "tou", "tu",
    "tuan", "tui", "tun", "tuo",
    "wa", "wai", "wan", "wang", "wei", "wen", "weng", "wo", "wu",
    "xi", "xia", "xian", "xiang", "xiao", "xie", "xin", "xing", "xiong", "xiu", "xu", "xuan", "xue", "xun",
    "ya", "yan", "yang", "yao", "ye", "yi", "yin", "ying", "yo", "yong", "you", "yu", "yuan", "yue", "yun",
    "za", "zai", "zan", "zang", "zao", "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang", "zhao", "zhe", "zhei",
    "zhen", "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai", "zhuan", "zhuang", "zhui", "zhun", "zhuo", "zi",
    "zong", "zou", "zu", "zuan", "zui", "zun", "zuo",
]


def encode_sp(syl: str, finals: dict[str, str]) -> str:
    if syl[0] in "aoe":
        if len(syl) == 1:
            return syl * 2
        if len(syl) == 2:
            return syl
        if syl == "ang":
            return "ah"
        if syl == "eng":
            return "eg"
        raise ValueError(syl)
    if syl.startswith(("zh", "ch", "sh")):
        ini = {"zh": "v", "ch": "i", "sh": "u"}[syl[:2]]
        fin = syl[2:]
    else:
        ini = syl[0]
        fin = syl[1:]
    return ini + finals[fin]


ZRM_TO_FLYPY: dict[str, str] = {}
for _syl in ALL_SYLLABLES:
    _z = encode_sp(_syl, ZRM_FINALS)
    _f = encode_sp(_syl, FLYPY_FINALS)
    ZRM_TO_FLYPY.setdefault(_z, _f)


# ---------------------------------------------------------------------------
# T -> S & S -> T maps from Moran orthography
# ---------------------------------------------------------------------------

# High-frequency simplified -> traditional phrase overrides for ambiguous chars.
EXTRA_S2T_PHRASES: list[tuple[str, str]] = [
    ("发展", "發展"), ("发现", "發現"), ("发生", "發生"), ("发表", "發表"), ("发布", "發布"),
    ("发送", "發送"), ("出发", "出發"), ("开发", "開發"), ("启发", "啟發"), ("头发", "頭髮"),
    ("理发", "理髮"), ("白发", "白髮"), ("发财", "發財"), ("发明", "發明"), ("发动", "發動"),
    ("干净", "乾淨"), ("干燥", "乾燥"), ("干活", "幹活"), ("干部", "幹部"), ("干脆", "乾脆"),
    ("干嘛", "幹嘛"), ("干涉", "干涉"), ("干扰", "干擾"), ("若干", "若干"), ("饼干", "餅乾"),
    ("后面", "後面"), ("后来", "後來"), ("以后", "以後"), ("然后", "然後"), ("最后", "最後"),
    ("背后", "背後"), ("皇后", "皇后"), ("太后", "太后"), ("后果", "後果"), ("后悔", "後悔"),
    ("历史", "歷史"), ("经历", "經歷"), ("简历", "簡歷"), ("日历", "日曆"), ("农历", "農曆"),
    ("阳历", "陽曆"), ("阴历", "陰曆"), ("公历", "公曆"),
    ("里面", "裡面"), ("这里", "這裡"), ("那里", "那裡"), ("哪里", "哪裡"), ("家里", "家裡"),
    ("心里", "心裡"), ("手里", "手裡"), ("眼里", "眼裡"), ("公里", "公里"), ("里程", "里程"),
    ("邻居", "鄰居"), ("邻里", "鄰里"),
    ("面条", "麵條"), ("面包", "麵包"), ("面粉", "麵粉"), ("方便面", "方便麵"), ("拉面", "拉麵"),
    ("方面", "方面"), ("表面", "表面"), ("面临", "面臨"), ("面对", "面對"), ("界面", "介面"),
    ("恢复", "恢復"), ("回复", "回復"), ("反复", "反覆"), ("复习", "複習"), ("复杂", "複雜"),
    ("复制", "複製"), ("复合", "複合"), ("重复", "重複"),
    ("台湾", "臺灣"), ("台北", "臺北"), ("舞台", "舞臺"), ("平台", "平臺"), ("阳台", "陽臺"),
    ("台阶", "臺階"), ("台灯", "檯燈"), ("台球", "檯球"), ("台风", "颱風"),
    ("特征", "特徵"), ("象征", "象徵"), ("征求", "徵求"), ("征税", "徵稅"), ("征服", "征服"),
    ("长征", "長征"), ("远征", "遠征"),
    ("剩余", "剩餘"), ("其余", "其餘"), ("多余", "多餘"), ("业余", "業餘"),
    ("白云", "白雲"), ("乌云", "烏雲"), ("云彩", "雲彩"), ("云计算", "雲計算"), ("云南", "雲南"),
    ("准备", "準備"), ("标准", "標準"), ("准确", "準確"), ("准则", "準則"), ("批准", "批准"),
    ("制造", "製造"), ("制作", "製作"), ("制品", "製品"), ("控制", "控制"), ("制度", "制度"),
    ("老板", "老闆"), ("手表", "手錶"), ("钟表", "鐘錶"), ("表达", "表達"), ("表示", "表示"),
    ("丑陋", "醜陋"), ("出丑", "出醜"), ("战斗", "戰鬥"), ("奋斗", "奮鬥"), ("斗争", "鬥爭"),
    ("山谷", "山谷"), ("谷物", "穀物"), ("稻谷", "稻穀"), ("五谷", "五穀"),
    ("计划", "計劃"), ("规划", "規劃"), ("划船", "划船"), ("划算", "划算"),
    ("几个", "幾個"), ("几乎", "幾乎"), ("几何", "幾何"), ("茶几", "茶几"),
    ("了解", "瞭解"), ("了不起", "了不起"), ("什么", "什麼"), ("怎么", "怎麼"), ("这么", "這麼"),
    ("那么", "那麼"), ("多么", "多麼"), ("要么", "要麼"), ("朴素", "樸素"), ("质朴", "質樸"),
    ("宿舍", "宿舍"), ("舍弃", "捨棄"), ("舍不得", "捨不得"),
    ("技术", "技術"), ("艺术", "藝術"), ("手术", "手術"), ("学术", "學術"), ("算术", "算術"),
    ("松树", "松樹"), ("轻松", "輕鬆"), ("放松", "放鬆"), ("宽松", "寬鬆"),
    ("系统", "系統"), ("关系", "關係"), ("联系", "聯繫"), ("系列", "系列"), ("体系", "體系"),
    ("方向", "方向"), ("向往", "嚮往"), ("一向", "一向"), ("防御", "防禦"), ("抵御", "抵禦"),
    ("愿望", "願望"), ("愿意", "願意"), ("志愿", "志願"), ("心愿", "心願"),
    ("导致", "導致"), ("一致", "一致"), ("精致", "精緻"), ("细致", "細緻"), ("大致", "大致"),
    ("时钟", "時鐘"), ("分钟", "分鐘"), ("钟头", "鐘頭"), ("钟爱", "鍾愛"),
    ("种类", "種類"), ("各种", "各種"), ("一种", "一種"), ("种子", "種子"), ("种植", "種植"),
    ("周围", "周圍"), ("周末", "週末"), ("周期", "週期"), ("周年", "週年"), ("每周", "每週"),
    ("注意", "注意"), ("关注", "關注"), ("注册", "註冊"), ("注释", "註釋"), ("标注", "標註"),
    ("签名", "簽名"), ("标签", "標籤"), ("签订", "簽訂"), ("签证", "簽證"), ("牙签", "牙籤"),
    ("抽签", "抽籤"), ("书签", "書籤"), ("凭借", "憑藉"), ("借助", "藉助"), ("借口", "藉口"),
    ("软件", "軟體"), ("硬件", "硬體"), ("内存", "記憶體"), ("鼠标", "滑鼠"),
    ("头发", "頭髮"), ("以后", "以後"), ("成为", "成為"), ("因为", "因為"), ("为什么", "為什麼"),
    ("我们", "我們"), ("他们", "他們"), ("你们", "你們"), ("它们", "它們"),
]

# Preferred default S -> T mapping for ambiguous characters when no phrase matches.
S2T_DEFAULT_CHAR: dict[str, str] = {
    "发": "發", "干": "乾", "后": "後", "历": "歷", "里": "裡", "面": "面",
    "复": "複", "台": "臺", "征": "徵", "余": "餘", "云": "雲", "准": "準",
    "制": "製", "板": "板", "表": "表", "丑": "醜", "斗": "鬥", "谷": "谷",
    "划": "劃", "几": "幾", "卷": "卷", "了": "了", "么": "麼", "朴": "樸",
    "舍": "捨", "术": "術", "松": "鬆", "系": "系", "咸": "鹹", "向": "向",
    "御": "禦", "愿": "願", "岳": "岳", "致": "致", "钟": "鐘", "种": "種",
    "周": "周", "注": "注", "签": "簽", "借": "借", "为": "為", "着": "著",
    "只": "只", "划": "劃", "范": "范", "丰": "豐", "刮": "刮", "谷": "谷",
    "伙": "夥", "家": "家", "姜": "薑", "尽": "盡", "据": "據", "克": "克",
    "困": "困", "累": "累", "蒙": "蒙", "弥": "彌", "拟": "擬", "辟": "闢",
    "曲": "曲", "丧": "喪", "升": "升", "适": "適", "苏": "蘇", "团": "團",
    "系": "系", "须": "須", "旋": "旋", "压": "壓", "叶": "葉", "游": "游",
    "脏": "髒", "折": "折", "症": "症", "筑": "築", "准": "準",
}


def load_t2s_maps(moran: Path) -> tuple[dict[str, str], dict[str, str]]:
    char_t2s: dict[str, str] = {}
    phrase_t2s: dict[str, str] = {}

    for line in (moran / "orthography/opencc/moran_TSCharacters.txt").read_text("utf-8").splitlines():
        if not line or line.startswith("#") or "\t" not in line:
            continue
        k, v = line.split("\t", 1)
        simp = v.split()[0]
        if k != simp:
            char_t2s[k] = simp

    for line in (moran / "orthography/opencc/moran_TSPhrases.txt").read_text("utf-8").splitlines():
        if not line or line.startswith("#") or "\t" not in line:
            continue
        k, v = line.split("\t", 1)
        simp = v.split()[0]
        phrase_t2s[k] = simp

    return char_t2s, phrase_t2s


def convert_text(text: str, phrases: dict[str, str], chars: dict[str, str]) -> str:
    # Longest-match phrase pass (max 8 chars), then per-char pass.
    n = len(text)
    out: list[str] = []
    i = 0
    while i < n:
        matched = False
        for length in range(min(8, n - i), 1, -1):
            seg = text[i : i + length]
            repl = phrases.get(seg)
            if repl is not None:
                out.append(repl)
                i += length
                matched = True
                break
        if not matched:
            ch = text[i]
            out.append(chars.get(ch, ch))
            i += 1
    return "".join(out)


def build_aux_zrm(moran: Path, out: Path) -> None:
    lines: list[str] = []
    seen: set[tuple[str, str]] = set()
    for raw in (moran / "components/chars/source/moran_chai.txt").read_text("utf-8").splitlines():
        if not raw or raw.startswith("#"):
            continue
        parts = raw.split("\t")
        if len(parts) < 3:
            continue
        ch, aux, chai = parts[0].strip(), parts[1].strip(), parts[2].strip()
        if len(ch) != 1 or len(aux) != 2 or not aux.isascii() or not aux.isalpha():
            continue
        aux = aux.lower()
        key = (ch, aux)
        if key in seen:
            continue
        seen.add(key)
        lines.append(f"{ch}\t{aux}\t{chai}")
    count, size = write_hdict(out, lines)
    print(f"aux_zrm.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_zrlf(moran: Path, out: Path) -> None:
    lines: list[str] = []
    seen: set[tuple[str, str]] = set()
    for raw in (moran / "components/zrlf/data/zrlf.txt").read_text("utf-8").splitlines():
        if not raw or raw.startswith("#") or "\t" not in raw:
            continue
        parts = raw.split("\t")
        ch, code = parts[0].strip(), parts[1].strip().lower()
        if len(ch) != 1 or not code or not code.isascii() or not code.isalpha():
            continue
        if (ch, code) in seen:
            continue
        seen.add((ch, code))
        lines.append(f"{ch}\t{code}")
    count, size = write_hdict(out, lines)
    print(f"zrlf.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_stroke(stroke_path: Path, valid_chars: set[str], out: Path) -> None:
    lines: list[str] = []
    seen: set[tuple[str, str]] = set()
    in_body = False
    for raw in stroke_path.read_text("utf-8").splitlines():
        if raw.strip() == "...":
            in_body = True
            continue
        if not in_body or not raw or raw.startswith("#") or "\t" not in raw:
            continue
        parts = raw.split("\t")
        ch, code = parts[0].strip(), parts[1].strip().lower()
        if len(ch) != 1 or not code or any(c not in "hspnz" for c in code):
            continue
        # Keep chars in BMP or Moran's char set so file stays fast & compact (~50k chars).
        if ord(ch) > 0xFFFF and ch not in valid_chars:
            continue
        if (ch, code) in seen:
            continue
        seen.add((ch, code))
        lines.append(f"{ch}\t{code}")
    count, size = write_hdict(out, lines)
    print(f"stroke.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_charset(moran: Path, out: Path) -> set[str]:
    lines: list[str] = []
    chars: set[str] = set()
    in_body = False
    for raw in (moran / "components/charset/moran_charset.dict.yaml").read_text("utf-8").splitlines():
        if raw.strip() == "...":
            in_body = True
            continue
        if not in_body or not raw or raw.startswith("#") or "\t" not in raw:
            continue
        parts = raw.split("\t")
        ch, flag = parts[0].strip(), parts[1].strip()
        if len(ch) != 1 or flag not in ("t", "j", "f"):
            continue
        if ch in chars:
            continue
        chars.add(ch)
        lines.append(f"{ch}\t{flag}")
    count, size = write_hdict(out, lines)
    print(f"charset.hdict: {count} rows, {size / 1024:.1f} KiB")
    return chars


def build_pinyinhint(moran: Path, out: Path) -> None:
    lines: list[str] = []
    seen: set[str] = set()
    for raw in (moran / "components/chars/opencc/moran_pinyinhint.txt").read_text("utf-8").splitlines():
        if not raw or raw.startswith("#") or "\t" not in raw:
            continue
        ch, hint = raw.split("\t", 1)
        ch = ch.strip()
        if len(ch) != 1 or ch in seen:
            continue
        seen.add(ch)
        # Format like Moran's comment_format: 〔hǎo〕〔hào〕 -> 〔hǎo｜hào〕
        hint = hint.strip().replace("〕〔", "｜")
        lines.append(f"{ch}\t{hint}")
    count, size = write_hdict(out, lines)
    print(f"pinyinhint.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_script_tables(
    char_t2s: dict[str, str], phrase_t2s: dict[str, str], out_t2s: Path, out_s2t: Path
) -> None:
    t2s_lines: list[str] = []
    for k, v in phrase_t2s.items():
        t2s_lines.append(f"{k}\t{v}")
    for k, v in char_t2s.items():
        t2s_lines.append(f"{k}\t{v}")
    c1, s1 = write_hdict(out_t2s, t2s_lines)
    print(f"t2s.hdict: {c1} rows, {s1 / 1024:.1f} KiB")

    # Build S -> T: reverse unambiguous chars + curated defaults + phrase disambiguations.
    s_to_t_candidates: dict[str, list[str]] = defaultdict(list)
    for trad, simp in char_t2s.items():
        if trad != simp and trad not in s_to_t_candidates[simp]:
            s_to_t_candidates[simp].append(trad)

    s2t_map: OrderedDict[str, str] = OrderedDict()
    # Phrases first (from inverted phrase_t2s + curated EXTRA_S2T_PHRASES).
    for simp, trad in EXTRA_S2T_PHRASES:
        s2t_map[simp] = trad
    for trad, simp in phrase_t2s.items():
        if simp != trad and simp not in s2t_map:
            s2t_map[simp] = trad
    # Single chars.
    for simp, trads in s_to_t_candidates.items():
        if simp in S2T_DEFAULT_CHAR:
            chosen = S2T_DEFAULT_CHAR[simp]
            if chosen != simp:
                s2t_map[simp] = chosen
        else:
            s2t_map[simp] = trads[0]

    s2t_lines = [f"{k}\t{v}" for k, v in s2t_map.items()]
    c2, s2 = write_hdict(out_s2t, s2t_lines)
    print(f"s2t.hdict: {c2} rows, {s2 / 1024:.1f} KiB")


def build_emoji(
    moran: Path, char_t2s: dict[str, str], phrase_t2s: dict[str, str], out: Path
) -> None:
    merged: OrderedDict[str, list[str]] = OrderedDict()
    for raw in (moran / "emoji/opencc/moran_emoji.txt").read_text("utf-8").splitlines():
        if not raw or raw.startswith("#") or "\t" not in raw:
            continue
        key, val = raw.split("\t", 1)
        simp_key = convert_text(key.strip(), phrase_t2s, char_t2s)
        tokens = val.strip().split()
        # First token is usually the word itself; keep only tokens different from key/simp_key.
        emojis = [t for t in tokens if t != key.strip() and t != simp_key]
        if not emojis:
            continue
        bucket = merged.setdefault(simp_key, [])
        for em in emojis:
            if em not in bucket:
                bucket.append(em)
    lines = [f"{word}\t{' '.join(ems)}" for word, ems in merged.items()]
    count, size = write_hdict(out, lines)
    print(f"emoji.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_english(moran: Path, out: Path) -> None:
    lines: list[str] = []
    seen: set[tuple[str, str]] = set()
    in_body = False
    for raw in (moran / "components/english/moran_english.dict.yaml").read_text("utf-8").splitlines():
        if raw.strip() == "...":
            in_body = True
            continue
        if not in_body or not raw or raw.startswith("#") or "\t" not in raw:
            continue
        parts = raw.split("\t")
        word = parts[0].strip()
        code = parts[1].strip().lower()
        if not word or not code or not code.isascii():
            continue
        key = (code, word)
        if key in seen:
            continue
        seen.add(key)
        lines.append(f"{code}\t{word}")
    # Sort by lowercase code so Rust can binary search directly without re-sorting!
    lines.sort(key=lambda l: l.split("\t", 1)[0])
    count, size = write_hdict(out, lines)
    print(f"english.hdict: {count} rows, {size / 1024:.1f} KiB")


def build_symbols(
    moran: Path, char_t2s: dict[str, str], phrase_t2s: dict[str, str], out: Path
) -> None:
    text = (moran / "config/prelude/symbols.yaml").read_text("utf-8")
    in_symbols = False
    anchors: dict[str, list[str]] = {}
    entries: OrderedDict[str, list[str]] = OrderedDict()

    # Parse `'/code': [ a, b, ... ]` and anchor aliases (`&name` / `*name`).
    for raw in text.splitlines():
        stripped = raw.strip()
        if stripped == "symbols:":
            in_symbols = True
            continue
        if not in_symbols or not stripped or stripped.startswith("#"):
            continue
        if not raw.startswith(" ") and ":" in stripped:
            break
        m = re.match(r"""^['"](/[^'"]+)['"]\s*:\s*(.*)$""", stripped)
        if not m:
            continue
        code, rest = m.group(1), m.group(2).strip()
        anchor_name = None
        if rest.startswith("*"):
            alias = rest[1:].split()[0]
            if alias in anchors:
                entries[code] = list(anchors[alias])
            continue
        am = re.match(r"^&(\S+)\s+(.*)$", rest)
        if am:
            anchor_name = am.group(1)
            rest = am.group(2).strip()
        if rest.startswith("["):
            # Find closing ']' outside quotes (ignoring trailing `# comments`).
            end_bracket = -1
            q: str | None = None
            idx = 1
            while idx < len(rest):
                c = rest[idx]
                if q is not None:
                    if q == '"' and c == "\\" and idx + 1 < len(rest):
                        idx += 2
                        continue
                    if c == q:
                        if q == "'" and idx + 1 < len(rest) and rest[idx + 1] == "'":
                            idx += 2
                            continue
                        q = None
                else:
                    if c in ("'", '"'):
                        q = c
                    elif c == "]":
                        end_bracket = idx
                        break
                idx += 1
            if end_bracket == -1:
                continue
            inner = rest[1:end_bracket]
            # Split YAML inline list respecting single/double quotes.
            items: list[str] = []
            buf: list[str] = []
            quote: str | None = None
            i = 0
            while i < len(inner):
                ch = inner[i]
                if quote is not None:
                    if quote == '"' and ch == "\\" and i + 1 < len(inner):
                        nxt = inner[i + 1]
                        buf.append({"n": "\n", "t": "\t", "\\": "\\", '"': '"'}.get(nxt, nxt))
                        i += 2
                        continue
                    if ch == quote:
                        if quote == "'" and i + 1 < len(inner) and inner[i + 1] == "'":
                            buf.append("'")
                            i += 2
                            continue
                        quote = None
                    else:
                        buf.append(ch)
                else:
                    if ch in ("'", '"'):
                        quote = ch
                    elif ch == ",":
                        tok = "".join(buf).strip()
                        if tok:
                            items.append(tok)
                        buf = []
                    else:
                        buf.append(ch)
                i += 1
            tok = "".join(buf).strip()
            if tok:
                items.append(tok)
            # Convert Traditional Chinese labels (e.g. 雙子座 -> 双子座) while preserving symbols.
            items = [convert_text(it, phrase_t2s, char_t2s) if any("\u4e00" <= c <= "\u9fff" for c in it) else it for it in items]
            if anchor_name:
                anchors[anchor_name] = items
            if items:
                entries[code] = items

    # Ensure Moran's documented /tab and /kg exist.
    entries.setdefault("/tab", ["\t"])
    entries.setdefault("/kg", ["\u3000"])

    lines: list[str] = []
    for code, items in entries.items():
        # Escape literal tab inside /tab as \t token handled by loader, or skip raw tab in TSV sep.
        safe_items = ["\\t" if it == "\t" else it.replace("\t", " ") for it in items]
        lines.append(code + "\t" + "\t".join(safe_items))
    count, size = write_hdict(out, lines)
    print(f"symbols.hdict: {count} rows, {size / 1024:.1f} KiB")


def convert_fixed_code_to_flypy(word: str, code: str) -> str | None:
    """Convert a simplified Moran fixed table entry from ZRM to Flypy.

    ZRM and Flypy share identical initials (including v=zh, i=ch, u=sh), so:
    - 1-key codes: unchanged.
    - 1-char codes (len >= 2): convert syllable code[:2] (except irrational `jo` -> `jo` and `o`-prefixed),
      keeping aux suffix code[2:] intact.
    - 2-char 2-key (initials), 3-char 3-key (initials), >=4-char 4-key (initials): unchanged.
    - 2-char 3-key: if code[:2] is a valid ZRM syllable, convert code[:2] + code[2].
    - 2-char 4-key: convert code[:2] and code[2:].
    - 3-char 4-key: keep code[:2] and convert code[2:].
    """
    wlen = len(word)
    clen = len(code)
    if clen == 1:
        return code
    if wlen == 1:
        if code.startswith("o") or code in ("jo", "jop"):
            return code
        sp, aux = code[:2], code[2:]
        mapped = ZRM_TO_FLYPY.get(sp)
        return (mapped + aux) if mapped else code
    if wlen == 2:
        if clen == 2:
            return code
        if clen == 3:
            # Handle ASCII-leading words like `A盘 apj` -> keep first letter + convert last 2.
            if word[0].isascii():
                mapped = ZRM_TO_FLYPY.get(code[1:3])
                return (code[0] + mapped) if mapped else code
            mapped = ZRM_TO_FLYPY.get(code[:2])
            return (mapped + code[2]) if mapped else code
        if clen == 4:
            s1 = ZRM_TO_FLYPY.get(code[:2])
            s2 = ZRM_TO_FLYPY.get(code[2:4])
            if s1 and s2:
                return s1 + s2
            return None
        return code
    if wlen == 3 and clen == 4:
        s3 = ZRM_TO_FLYPY.get(code[2:4])
        return (code[:2] + s3) if s3 else code
    return code


def build_fixed_tables(moran: Path, out_zrm: Path, out_flypy: Path) -> None:
    zrm_lines: list[str] = []
    flypy_lines: list[str] = []
    seen_zrm: set[tuple[str, str]] = set()
    seen_flypy: set[tuple[str, str]] = set()

    in_body = False
    for raw in (moran / "components/fixed/moran_fixed_simp.dict.yaml").read_text("utf-8").splitlines():
        if raw.strip() == "...":
            in_body = True
            continue
        if not in_body or not raw or raw.startswith("#") or "\t" not in raw:
            continue
        parts = raw.split("\t")
        word = parts[0].strip()
        code = parts[1].strip().lower()
        if not word or not code or not code.isascii() or not code.isalpha():
            continue
        if (word, code) not in seen_zrm:
            seen_zrm.add((word, code))
            zrm_lines.append(f"{word}\t{code}")
        fcode = convert_fixed_code_to_flypy(word, code)
        if fcode and (word, fcode) not in seen_flypy:
            seen_flypy.add((word, fcode))
            flypy_lines.append(f"{word}\t{fcode}")

    # For Flypy, converting ZRM syllables onto Flypy's final keys can cause a
    # converted 2-key single char (e.g. `好 hk -> hc`) to land on a code that
    # ZRM used as an empty non-syllable slot for a 2-char phrase (`缓存 hc`).
    # Ensure 1-char entries always precede multi-char entries on real Flypy
    # 2-key syllables so 2-key single-char quick codes stay in slot #1.
    flypy_syllables = {encode_sp(s, FLYPY_FINALS) for s in ALL_SYLLABLES}
    by_code_flypy: OrderedDict[str, list[str]] = OrderedDict()
    for row in flypy_lines:
        word, code = row.split("\t", 1)
        by_code_flypy.setdefault(code, []).append(word)
    ordered_flypy: list[str] = []
    for code, words in by_code_flypy.items():
        if len(code) == 2 and code in flypy_syllables:
            singles = [w for w in words if len(w) == 1]
            others = [w for w in words if len(w) > 1]
            for w in singles + others:
                ordered_flypy.append(f"{w}\t{code}")
        else:
            for w in words:
                ordered_flypy.append(f"{w}\t{code}")

    c1, s1 = write_hdict(out_zrm, zrm_lines)
    print(f"zrmpy/fixed.hdict: {c1} rows, {s1 / 1024:.1f} KiB")
    c2, s2 = write_hdict(out_flypy, ordered_flypy)
    print(f"flypy/fixed.hdict: {c2} rows, {s2 / 1024:.1f} KiB")
    return zrm_lines


# Exact toneless Mandarin syllable set matching `crates/hime-core/src/pinyin/syllables.rs::ALL`.
QUANPIN_SYLLABLES: set[str] = {
    "a", "ai", "an", "ang", "ao", "e", "ei", "en", "eng", "er", "o", "ou", "yi", "ya", "yao",
    "ye", "you", "yan", "yin", "yang", "ying", "yong", "yu", "yue", "yuan", "yun", "yo", "wu",
    "wa", "wo", "wai", "wei", "wan", "wen", "wang", "weng",
    "ba", "bo", "bai", "bei", "bao", "ban", "ben", "bang", "beng", "bi", "bie", "biao", "bian",
    "bin", "bing", "bu", "pa", "po", "pai", "pei", "pao", "pou", "pan", "pen", "pang", "peng",
    "pi", "pie", "piao", "pian", "pin", "ping", "pu", "ma", "mo", "me", "mai", "mei", "mao",
    "mou", "man", "men", "mang", "meng", "mi", "mie", "miao", "miu", "mian", "min", "ming",
    "mu", "fa", "fo", "fei", "fou", "fan", "fen", "fang", "feng", "fu",
    "da", "de", "dai", "dei", "dao", "dou", "dan", "den", "dang", "deng", "dong", "di", "dia",
    "die", "diao", "diu", "dian", "ding", "du", "duo", "dui", "duan", "dun", "ta", "te", "tai",
    "tao", "tou", "tan", "tang", "teng", "tong", "ti", "tie", "tiao", "tian", "ting", "tu",
    "tuo", "tui", "tuan", "tun", "na", "ne", "nai", "nei", "nao", "nou", "nan", "nen", "nang",
    "neng", "nong", "ni", "nie", "niao", "niu", "nian", "nin", "niang", "ning", "nu", "nuo",
    "nuan", "nun", "nv", "nve", "nue", "la", "le", "lai", "lei", "lao", "lou", "lan", "lang",
    "leng", "long", "li", "lia", "lie", "liao", "liu", "lian", "lin", "liang", "ling", "lu",
    "luo", "luan", "lun", "lv", "lve", "lue", "lo",
    "ga", "ge", "gai", "gei", "gao", "gou", "gan", "gen", "gang", "geng", "gong", "gu", "gua",
    "guo", "guai", "gui", "guan", "gun", "guang", "ka", "ke", "kai", "kei", "kao", "kou",
    "kan", "ken", "kang", "keng", "kong", "ku", "kua", "kuo", "kuai", "kui", "kuan", "kun",
    "kuang", "ha", "he", "hai", "hei", "hao", "hou", "han", "hen", "hang", "heng", "hong",
    "hu", "hua", "huo", "huai", "hui", "huan", "hun", "huang",
    "ji", "jia", "jie", "jiao", "jiu", "jian", "jin", "jiang", "jing", "jiong", "ju", "jue",
    "juan", "jun", "qi", "qia", "qie", "qiao", "qiu", "qian", "qin", "qiang", "qing", "qiong",
    "qu", "que", "quan", "qun", "xi", "xia", "xie", "xiao", "xiu", "xian", "xin", "xiang",
    "xing", "xiong", "xu", "xue", "xuan", "xun",
    "zha", "zhe", "zhi", "zhai", "zhei", "zhao", "zhou", "zhan", "zhen", "zhang", "zheng",
    "zhong", "zhu", "zhua", "zhuo", "zhuai", "zhui", "zhuan", "zhun", "zhuang", "cha", "che",
    "chi", "chai", "chao", "chou", "chan", "chen", "chang", "cheng", "chong", "chu", "chua",
    "chuo", "chuai", "chui", "chuan", "chun", "chuang", "sha", "she", "shi", "shai", "shei",
    "shao", "shou", "shan", "shen", "shang", "sheng", "shu", "shua", "shuo", "shuai", "shui",
    "shuan", "shun", "shuang", "re", "ri", "rao", "rou", "ran", "ren", "rang", "reng", "rong",
    "ru", "rua", "ruo", "rui", "ruan", "run",
    "za", "ze", "zi", "zai", "zei", "zao", "zou", "zan", "zen", "zang", "zeng", "zong", "zu",
    "zuo", "zui", "zuan", "zun", "ca", "ce", "ci", "cai", "cao", "cou", "can", "cen", "cang",
    "ceng", "cong", "cu", "cuo", "cui", "cuan", "cun", "sa", "se", "si", "sai", "sao", "sou",
    "san", "sen", "sang", "seng", "song", "su", "suo", "sui", "suan", "sun",
}
QUANPIN_PREFIXES: set[str] = {
    syl[:i] for syl in QUANPIN_SYLLABLES for i in range(1, len(syl))
}


def _can_segment_quanpin(code: str) -> bool:
    n = len(code)
    dp = [False] * (n + 1)
    dp[0] = True
    for i in range(n):
        if not dp[i]:
            continue
        for length in range(1, min(6, n - i) + 1):
            if code[i : i + length] in QUANPIN_SYLLABLES:
                dp[i + length] = True
    return dp[n]


def _map_zrm_initials_to_quanpin(code: str) -> str:
    return code.replace("v", "z").replace("i", "c").replace("u", "s")


def build_quanpin_fixed_table(zrm_lines: list[str], out_pinyin: Path) -> None:
    """Derive Quanpin fixed quick codes from ZRM fixed lines without syllable/prefix collisions."""
    out_lines: list[str] = []
    seen: set[tuple[str, str]] = set()
    for raw in zrm_lines:
        if not raw or raw.startswith("#") or "\t" not in raw:
            continue
        word, code = raw.split("\t", 1)
        word = word.strip()
        code = code.strip().lower()
        if not word or not code or not code.isascii() or not code.isalpha():
            continue
        wl, cl = len(word), len(code)
        qc: str | None = None
        if cl == 1:
            if code not in ("i", "u", "v"):
                qc = code
        elif cl == 2 and wl >= 2:
            cand = _map_zrm_initials_to_quanpin(code)
            if cand not in QUANPIN_PREFIXES and not _can_segment_quanpin(cand):
                qc = cand
        elif cl == 3 and wl >= 3:
            if word.isascii():
                if code not in QUANPIN_SYLLABLES and code not in QUANPIN_PREFIXES:
                    qc = code
            else:
                cand = _map_zrm_initials_to_quanpin(code)
                if cand not in QUANPIN_PREFIXES and not _can_segment_quanpin(cand):
                    qc = cand
        elif cl == 4 and wl >= 4:
            cand = _map_zrm_initials_to_quanpin(code)
            if cand not in QUANPIN_SYLLABLES and cand not in QUANPIN_PREFIXES:
                qc = cand
        if qc and (word, qc) not in seen:
            seen.add((word, qc))
            out_lines.append(f"{word}\t{qc}")

    count, size = write_hdict(out_pinyin, out_lines)
    print(f"pinyin/fixed.hdict: {count} rows, {size / 1024:.1f} KiB")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--moran", type=Path, help="Path to rime-moran checkout")
    parser.add_argument("--stroke", type=Path, help="Path to stroke.dict.yaml")
    parser.add_argument(
        "--quanpin-fixed-from-zrm",
        type=Path,
        help="Derive data/schemes/pinyin/fixed.hdict directly from an existing zrmpy fixed.hdict",
    )
    parser.add_argument("--out-root", type=Path, default=Path("data"), help="Hime data/ root")
    args = parser.parse_args()

    if args.quanpin_fixed_from_zrm is not None:
        zrm_lines = read_hdict_lines(args.quanpin_fixed_from_zrm)
        build_quanpin_fixed_table(zrm_lines, args.out_root / "schemes/pinyin/fixed.hdict")
        return

    if args.moran is None or args.stroke is None:
        parser.error("--moran and --stroke are required unless --quanpin-fixed-from-zrm is set")

    sp_dir = args.out_root / "shuangpin"
    char_t2s, phrase_t2s = load_t2s_maps(args.moran)

    build_aux_zrm(args.moran, sp_dir / "aux_zrm.hdict")
    build_zrlf(args.moran, sp_dir / "zrlf.hdict")
    valid_chars = build_charset(args.moran, sp_dir / "charset.hdict")
    build_stroke(args.stroke, valid_chars, sp_dir / "stroke.hdict")
    build_pinyinhint(args.moran, sp_dir / "pinyinhint.hdict")
    build_script_tables(char_t2s, phrase_t2s, sp_dir / "t2s.hdict", sp_dir / "s2t.hdict")
    build_emoji(args.moran, char_t2s, phrase_t2s, sp_dir / "emoji.hdict")
    build_english(args.moran, sp_dir / "english.hdict")
    build_symbols(args.moran, char_t2s, phrase_t2s, sp_dir / "symbols.hdict")
    zrm_lines = build_fixed_tables(
        args.moran,
        args.out_root / "schemes/zrmpy/fixed.hdict",
        args.out_root / "schemes/flypy/fixed.hdict",
    )
    build_quanpin_fixed_table(zrm_lines, args.out_root / "schemes/pinyin/fixed.hdict")


if __name__ == "__main__":
    main()
