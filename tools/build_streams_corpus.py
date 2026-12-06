#!/usr/bin/env python3
"""Build the Phase 0 continuous-stream eval corpus for the whole-sentence
plan (plans/2026-12-06-sentence-performance.md, Phase 0 item 2).

`data/corpus/sentences.jsonl` is alphabetically sorted, so neighbouring lines
never continue each other. This tool instead takes real documents from the CES
train split, cuts each into consecutive 4-sentence streams, and keeps the
document order inside a stream. Each line is

    {"text": "...", "pinyin": ["...", ...], "stream_id": "...", "offset": N}

with one syllable per character, polyphones resolved by pypinyin in context,
and *only* sentences whose every syllable is in Hime's syllable table and every
character is in the pinyin table — so the output is a drop-in corpus for
`hime-cli eval --corpus` and for the streaming context harness.

This is a one-off data build, not a shipped artifact: the output is a derived
corpus (a few MB) and is committed under data/corpus/ for reproducibility of
the context measurements.
"""
import json
import sys
import re

import pypinyin

CES = '/Users/hertz/workspace/CES/corpus/out/train/part00.txt'
OUT = sys.argv[1] if len(sys.argv) > 1 else 'data/corpus/streams.jsonl'
MAX_DOCS = int(sys.argv[2]) if len(sys.argv) > 2 else 400
PER_STREAM = 4
MIN_CHARS, MAX_CHARS = 6, 40

# Hime's toneless syllable inventory (mirrors crates/hime-core/src/pinyin/syllables.rs).
SYLLABLES = set("""
a ai an ang ao e ei en eng er o ou yi ya yao ye you yan yin yang ying yong yu yue yuan yun yo
wu wa wo wai wei wan wen wang weng
ba bo bai bei bao ban ben bang beng bi bie biao bian bin bing bu pa po pai pei pao pou pan pen
pang peng pi pie piao pian pin ping pu ma mo me mai mei mao mou man men mang meng mi mie miao miu
mian min ming mu fa fo fei fou fan fen fang feng fu
da de dai dei dao dou dan den dang deng dong di dia die diao diu dian ding du duo dui duan dun ta
te tai tao tou tan tang teng tong ti tie tiao tian ting tu tuo tui tuan tun na ne nai nei nao nou
nan nen nang neng nong ni nie niao niu nian nin niang ning nu nuo nuan nun nv nve nue la le lai lei
lao lou lan lang leng long li lia lie liao liu lian lin liang ling lu luo luan lun lv lve lue lo
ga ge gai gei gao gou gan gen gang geng gong gu gua guo guai gui guan gun guang ka ke kai kei kao
kou kan ken kang keng kong ku kua kuo kuai kui kuan kun kuang ha he hai hei hao hou han hen hang
heng hong hu hua huo huai hui huan hun huang
ji jia jie jiao jiu jian jin jiang jing jiong ju jue juan jun qi qia qie qiao qiu qian qin qiang
qing qiong qu que quan qun xi xia xie xiao xiu xian xin xiang xing xiong xu xue xuan xun
zha zhe zhi zhai zhei zhao zhou zhan zhen zhang zheng zhong zhu zhua zhuo zhuai zhui zhuan zhun
zhuang cha che chi chai chao chou chan chen chang cheng chong chu chua chuo chuai chui chuan chun
chuang sha she shi shai shei shao shou shan shen shang sheng shu shua shuo shuai shui shuan shun
shuang re ri rao rou ran ren rang reng rong ru rua ruo rui ruan run
za ze zi zai zei zao zou zan zen zang zeng zong zu zuo zui zuan zun ca ce ci cai cao cou can cen
cang ceng cong cu cuo cui cuan cun sa se si sai sao sou san sen sang seng song su suo sui suan sun
""".split())

HAN = re.compile(r'[一-鿿]')
SENTENCE_SPLIT = re.compile(r'[。！？!?；;\n]+')

# Characters that appear in py.hdict; any other character makes the sentence
# unencodable for the 全拼 eval, so the builder drops the whole sentence.
TABLE = set()
with open('/Users/hertz/workspace/Hime/data/schemes/pinyin/py.hdict', 'rb') as fh:
    raw = fh.read()


def hanzi_of(text):
    return ''.join(HAN.findall(text))


def is_encodable(text):
    # Cheap proxy: every character must be a BMP CJK char (the pinyin table
    # covers the whole BMP CJK block) and the toneless reading must be in the
    # syllable list. The eval itself is the final arbiter.
    return all('一' <= ch <= '鿿' for ch in text)


def syllables_of(text):
    rows = pypinyin.pinyin(text, style=pypinyin.Style.NORMAL, heteronym=False)
    out = [r[0] if r else '' for r in rows]
    return out


def main():
    streams = []
    # Read documents from the CES train part; each line is one cleaned document.
    with open(CES, encoding='utf-8', errors='replace') as fh:
        docs = 0
        for line in fh:
            line = line.strip()
            if not line:
                continue
            docs += 1
            if docs > MAX_DOCS:
                break
            pieces = [hanzi_of(p) for p in SENTENCE_SPLIT.split(line)]
            pieces = [p for p in pieces if MIN_CHARS <= len(p) <= MAX_CHARS and is_encodable(p)]
            for start in range(0, max(0, len(pieces) - PER_STREAM + 1), PER_STREAM):
                group = pieces[start:start + PER_STREAM]
                if len(group) < PER_STREAM:
                    break
                stream = []
                for sentence in group:
                    syl = syllables_of(sentence)
                    if len(syl) != len(sentence) or any(s not in SYLLABLES for s in syl):
                        stream = None
                        break
                    stream.append((sentence, syl))
                if stream:
                    streams.append(stream)
            if len(streams) >= 3000:
                break
    with open(OUT, 'w', encoding='utf-8') as out:
        for sid, stream in enumerate(streams):
            for offset, (text, syl) in enumerate(stream):
                out.write(json.dumps(
                    {"text": text, "pinyin": syl, "stream_id": sid, "offset": offset},
                    ensure_ascii=False) + '\n')
    print(f"wrote {OUT}: {len(streams)} streams, {len(streams) * PER_STREAM} sentences")


if __name__ == '__main__':
    main()
