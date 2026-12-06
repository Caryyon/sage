"""Split a written answer into sentences the way the server's checks do (src/observatory/curate/checks.rs
`sentences`): a citation after the full stop belongs to the sentence before it; abbreviations, initials and
decimals don't end a sentence; a lowercase continuation doesn't either."""
import re

ABBR = {"mr", "mrs", "ms", "dr", "st", "jr", "sr", "capt", "col", "gen", "lt", "rev", "prof", "sgt", "mme", "mlle", "messrs",
        "vs", "etc", "vol", "ch", "chap", "no", "fig", "e.g", "i.e", "viz", "esq", "hon", "gov", "mt", "ft"}
CITE = re.compile(r"(?i)^\[\s*(?:sources?\s*)?\d{1,3}(?:\s*(?:,|;|&|-|–|—|\band\b)\s*(?:sources?\s*)?\d{1,3})*\s*\]")


def _abbrev(text, i):
    j = i
    while j > 0 and (text[j - 1].isalnum() or text[j - 1] == "."):
        j -= 1
    word = text[j:i]
    if word.lower() in ABBR:
        return True
    return len(word) == 1 and word.isupper()


def sentences(text):
    out, start, i, n = [], 0, 0, len(text)

    def push(s):
        s = s.strip()
        if any(c.isalnum() for c in s):
            out.append(s)

    while i < n:
        c = text[i]
        if c == "\n":
            push(text[start:i]); start = i + 1; i += 1; continue
        if c in ".!?…":
            if c == "." and ((i > 0 and text[i - 1].isdigit() and i + 1 < n and text[i + 1].isdigit()) or _abbrev(text, i)):
                i += 1; continue
            j = i + 1
            while j < n and text[j] in ".!?…\"'”’)_*":
                j += 1
            while True:
                k = j
                while k < n and text[k] in " \t":
                    k += 1
                m = CITE.match(text[k:])
                if not m:
                    break
                j = k + m.end()
                while j < n and text[j] in ".!?":
                    j += 1
            k = j
            while k < n and text[k] in " \t":
                k += 1
            if k >= n or not text[k].islower():
                push(text[start:j]); start = j
            i = j; continue
        i += 1
    push(text[start:])
    return out


def citations(sentence):
    nums = set()
    for m in re.finditer(r"\[[^\]]*\]", sentence):
        g = CITE.match(m.group(0))
        if g:
            nums.update(int(x) for x in re.findall(r"\d{1,3}", g.group(0)))
    return sorted(nums)
