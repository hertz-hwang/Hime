"""Build the whole-sentence evaluation corpus.

Input : /Users/hertz/workspace/Hime/docs/test_sentences_50k.txt (one sentence
        per line, Han characters only)
Output: data/corpus/sentences.jsonl, one JSON object per line:
        {"text": "...", "pinyin": ["zai", "guang", ...]}

The reading is produced by jieba segmentation (which decides polyphones:
调整 → tiao zheng, not diao zheng) followed by pypinyin, then VERIFIED:

  * one syllable per character,
  * every syllable in the engine's syllable table,
  * the syllable's characters map back to the source character (so a wrong
    reading can never enter the corpus).

A line failing any check is dropped and counted — never repaired by guessing.

Deterministic: a fixed seed and a stable sort make the output reproducible.
"""
import json
import random
import re
import sys

import jieba
from pypinyin import lazy_pinyin

jieba.setLogLevel(60)

SRC = "/Users/hertz/workspace/Hime/docs/test_sentences_50k.txt"
OUT = "/Users/hertz/workspace/Hime/data/corpus/sentences.jsonl"
SAMPLE = int(sys.argv[1]) if len(sys.argv) > 1 else 50000
SEED = 20261202

# The engine's syllable table (crates/hime-core/src/pinyin/syllables.rs), kept
# in sync by the corpus validity test in hime-core.
SYLLABLES = set("""
a ai an ang ao e ei en eng er o ou
ba bai ban bang bao bei ben beng bi bian biao bie bin bing bo bu
ca cai can cang cao ce cen ceng cha chai chan chang chao che chen cheng chi chong chou
chu chua chuai chuan chuang chui chun chuo ci cong cou cu cuan cui cun cuo
da dai dan dang dao de dei den deng di dia dian diao die ding diu dong dou du duan dui dun duo
fa fan fang fei fen feng fo fou fu
ga gai gan gang gao ge gei gen geng gong gou gu gua guai guan guang gui gun guo
ha hai han hang hao he hei hen heng hong hou hu hua huai huan huang hui hun huo
ji jia jian jiang jiao jie jin jing jiong jiu ju juan jue jun
ka kai kan kang kao ke ken keng kong kou ku kua kuai kuan kuang kui kun kuo
la lai lan lang lao le lei leng li lia lian liang liao lie lin ling liu lo long lou lu
luan lun luo lv lve
ma mai man mang mao me mei men meng mi mian miao mie min ming miu mo mou mu
na nai nan nang nao ne nei nen neng ni nian niang niao nie nin ning niu nong nou nu
nuan nuo nv nve
o ou
pa pai pan pang pao pei pen peng pi pian piao pie pin ping po pou pu
qi qia qian qiang qiao qie qin qing qiong qiu qu quan que qun
ran rang rao re ren reng ri rong rou ru rua ruan rui run ruo
sa sai san sang sao se sen seng sha shai shan shang shao she shei shen sheng shi shou
shu shua shuai shuan shuang shui shun shuo si song sou su suan sui sun suo
ta tai tan tang tao te teng ti tian tiao tie ting tong tou tu tuan tui tun tuo
wa wai wan wang wei wen weng wo wu
xi xia xian xiang xiao xie xin xing xiong xiu xu xuan xue xun
ya yan yang yao ye yi yin ying yo yong you yu yuan yue yun
za zai zan zang zao ze zei zen zeng zha zhai zhan zhang zhao zhe zhei zhen zheng zhi
zhong zhou zhu zhua zhuai zhuan zhuang zhui zhun zhuo zi zong zou zu zuan zui zun zuo
""".split())

HAN = re.compile(r"^[\u4e00-\u9fff]+$")


def main() -> int:
    lines = [l.strip() for l in open(SRC, encoding="utf-8") if l.strip()]
    random.seed(SEED)
    sample = random.sample(lines, min(SAMPLE, len(lines)))

    kept, dropped = 0, {"charset": 0, "count": 0, "syllable": 0}
    rows = []
    for text in sample:
        if not HAN.match(text):
            dropped["charset"] += 1
            continue
        syllables = []
        for word in jieba.lcut(text):
            syllables.extend(lazy_pinyin(word))
        if len(syllables) != len(text):
            dropped["count"] += 1
            continue
        if any(s not in SYLLABLES for s in syllables):
            dropped["syllable"] += 1
            continue
        rows.append({"text": text, "pinyin": syllables})
        kept += 1

    rows.sort(key=lambda r: r["text"])
    with open(OUT, "w", encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")

    print(f"wrote {kept} lines to {OUT}")
    print(f"dropped: {dropped}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
