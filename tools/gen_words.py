#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the clean Persian word-frequency lexicon for MK-Type-Auto.

Source: `wordfreq` (CC-BY-SA derived corpora — subtitles, Wikipedia, Twitter,
news) which gives clean, tokenized Persian words with frequencies.
Pipeline:
  1. take the top N Persian tokens,
  2. keep only Persian-script words (letters + ZWNJ),
  3. normalize Arabic variants to Persian (ي→ی, ك→ک, drop diacritics…),
  4. drop profanity / dirty tokens (whole-word + stem rules),
  5. emit `word<TAB>freq` sorted by frequency (desc).

Output: assets/words_fa.txt  — embedded into the binary via include_str!.
"""
import re
import sys
from collections import Counter

from wordfreq import top_n_list, word_frequency

TOP_N = 120_000        # tokens to pull from wordfreq
KEEP = 60_000          # words kept in the final lexicon
MAX_LEN = 24
OUT = sys.argv[1] if len(sys.argv) > 1 else "assets/words_fa.txt"

# letters allowed in a clean Persian word (Persian alphabet + hamza forms + ZWNJ)
ALLOWED = set("اآبپتثجچحخدذرزژسشصضطظعغفقکگلمنوهیءأإئؤةۀ")

# --- normalization ---------------------------------------------------------
DIACRITICS = re.compile(r"[\u064B-\u065F\u0670\u0640]")  # اعراب + تنوین + کشیده
REPLACE = {"ي": "ی", "ك": "ک", "ة": "ه", "أ": "ا", "إ": "ا", "ؤ": "و",
           "ئ": "ی", "ۀ": "ه", "ٱ": "ا", "ى": "ی"}


def norm(word: str) -> str:
    for a, b in REPLACE.items():
        word = word.replace(a, b)
    word = DIACRITICS.sub("", word)
    word = word.replace("\u200c", "\u200c")  # keep ZWNJ as-is
    return word


def is_clean_word(w: str) -> bool:
    if not (2 <= len(w) <= MAX_LEN):
        return False
    if not all(ch in ALLOWED or ch == "\u200c" for ch in w):
        return False
    if w.count("\u200c") > 3:
        return False
    if re.search(r"[\u06F0-\u06F9\u0660-\u06690-9]", w):
        return False
    return True


# --- profanity blocklist ---------------------------------------------------
# whole-word blocks (exact match after normalization)
BLOCKED_EXACT = {
    "کص", "کس", "کیر", "کون", "کونی", "جنده", "فاک", "ختل", "حرومزاده",
    "حرومی", "ناموسه", "ساک",
    "fuck", "fucking", "dick", "pussy", "porn", "sex", "sexy", "bitch",
    "کصه", "کصکش", "کصکیر", "کیری", "جندگه", "پفیوز", "بی‌ناموس",
}
# substring stems — blocked anywhere inside the word (strong vulgar stems only)
BLOCKED_STEMS = ["کص", "کیر", "فاک", "حرومزاده", "بی‌ناموس", "خارکس"]
# "کون" handled as exact-word only (سکونت، مکون etc. are legit words)


def is_dirty(w: str) -> bool:
    if w in BLOCKED_EXACT:
        return True
    return any(stem in w for stem in BLOCKED_STEMS)


def main() -> None:
    freq: Counter[str] = Counter()
    skipped = 0
    for w in top_n_list("fa", TOP_N):
        n = norm(w)
        if not is_clean_word(n) or is_dirty(n):
            skipped += 1
            continue
        f = word_frequency(w, "fa")
        if f <= 0:
            continue
        # scale relative frequency to a readable integer
        freq[n] += int(round(f * 1_000_000_000))
    ranked = freq.most_common(KEEP)
    with open(OUT, "w", encoding="utf-8") as fh:
        for w, f in ranked:
            fh.write(f"{w}\t{f}\n")
    print(f"kept {len(ranked)} words (skipped {skipped}), wrote {OUT}")
    print("top 30:", " ".join(w for w, _ in ranked[:30]))


if __name__ == "__main__":
    main()
