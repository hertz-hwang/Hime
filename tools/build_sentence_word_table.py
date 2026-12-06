#!/usr/bin/env python3
"""Build a 形码整句 table with the word-association column (plan Phase 2 item 2).

The shipped `liuli_v1_sentence` table is char-only, so its edges carry no
word-level signal. This writes the same single-character edges plus one edge
per common two-character word, coded as the concatenation of the two
characters' own codes, with a third column that the decoder reads as the word's
character PMI (`ln P(word) - ln P(c1) - ln P(c2)`).

Why concatenated codes: the decoder must keep the exact key stream the user
already types. A word edge whose code is its characters' codes strung together
competes with the two single-character edges over the *same* keys, so the
ranking can back a genuinely collocated pair without changing a single
keystroke. A word code from a different scheme would fire on windows the user
never meant and cost far more than it gains (measured: 99.00 -> 90.85 %).

Frequency consistency matters: the word counts and the character counts must
come from one corpus, or the PMI mixes two totals and loses most of its lift
(measured: py.wordfreq chars + CES words gave +0.10 pp, CES chars + CES words
+0.27 pp).

Inputs (not committed; see plans/reports/):
  CES/corpus/out/bigram/bigram_all.txt        two-character word counts
  CES/corpus/out/charfreq/char_freq_han.txt   character counts

Usage:
  python3 tools/build_sentence_word_table.py OUT.txt
"""
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO = Path(__file__).resolve().parent.parent
TABLE = REPO / "data/schemes/liuli_v1_sentence/liuli_table.txt"
BIGRAM = Path("/Users/hertz/workspace/CES/corpus/out/bigram/bigram_all.txt")
CHARFREQ = Path("/Users/hertz/workspace/CES/corpus/out/charfreq/char_freq_han.txt")
MAX_CODE = 8


def read_counts(path: Path, length: Optional[int]) -> Dict[str, int]:
    out: Dict[str, int] = {}
    with path.open(encoding="utf-8") as fh:
        for line in fh:
            cols = line.rstrip("\n").split("\t")
            if len(cols) != 2:
                continue
            word, count = cols
            if length is not None and len(word) != length:
                continue
            try:
                out[word] = int(count)
            except ValueError:
                continue
    return out


def single_rows() -> List[Tuple[str, str]]:
    rows: List[Tuple[str, str]] = []
    with TABLE.open(encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            cols = line.split("\t")
            if len(cols) < 2:
                continue
            text, code = cols[0].strip(), cols[1].strip()
            if not text or not code or not all(c.isascii() and c.isalpha() for c in code):
                continue
            if len(text) != 1:
                continue
            rows.append((text, code))
    return rows


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    out_path = Path(sys.argv[1])

    singles = single_rows()
    # The shortest multi-key code per character is what the user actually types.
    spelling: Dict[str, str] = {}
    for text, code in singles:
        if len(code) < 2:
            continue
        if text not in spelling or (len(code), code) < (len(spelling[text]), spelling[text]):
            spelling[text] = code

    words = read_counts(BIGRAM, 2)
    chars = read_counts(CHARFREQ, 1)

    lines: List[str] = []
    for text, code in singles:
        lines.append(f"{text}\t{code}\t{chars.get(text, 0)}")

    kept = 0
    for word, count in words.items():
        if not all(ch in spelling for ch in word):
            continue
        code = "".join(spelling[ch] for ch in word)
        if not 2 <= len(code) <= MAX_CODE:
            continue
        lines.append(f"{word}\t{code}\t{count}")
        kept += 1

    out_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{out_path}: {len(singles)} single-character rows + {kept} two-character word rows")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
