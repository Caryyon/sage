"""Text helpers for the social poster: grapheme counting, passage cleaning, sentence picking
and the content filter. Standard library only.

Facts are quoted, never rewritten: a sentence is taken from a passage as it stands, with only
light trimming (citation marks like "[3]", pronunciation brackets, Markdown emphasis and
links-as-text, doubled spaces). Anything that would need more than that is skipped.
"""

from __future__ import annotations

import re
import unicodedata

# ── Length ────────────────────────────────────────────────────────────────────────────────

ZWJ = "‍"


def _extends(ch: str) -> bool:
    """Whether `ch` continues the grapheme before it (combining mark, variation selector,
    emoji modifier, tag character)."""
    cp = ord(ch)
    if unicodedata.category(ch) in ("Mn", "Me", "Mc"):
        return True
    return (
        0xFE00 <= cp <= 0xFE0F  # variation selectors
        or 0x1F3FB <= cp <= 0x1F3FF  # skin-tone modifiers
        or 0xE0020 <= cp <= 0xE007F  # tags
        or cp == 0x20E3  # combining enclosing keycap
    )


def _regional(ch: str) -> bool:
    return 0x1F1E6 <= ord(ch) <= 0x1F1FF


def graphemes(s: str) -> int:
    """Extended grapheme clusters in `s`, closely enough for Bluesky's 300 limit: combining
    marks, ZWJ sequences, variation selectors, skin tones and flag pairs count once. (Hangul
    syllable sequences and a few rare cases may count higher than Bluesky does: safe.)"""
    n = 0
    prev_zwj = False
    pending_ri = False
    for ch in s:
        if ch == ZWJ:
            prev_zwj = True
            continue
        if prev_zwj:
            prev_zwj = False
            continue
        if _extends(ch):
            continue
        if _regional(ch):
            if pending_ri:
                pending_ri = False
                continue
            pending_ri = True
            n += 1
            continue
        pending_ri = False
        n += 1
    return n


MASTODON_URL_LEN = 23
_URL = re.compile(r"https?://\S+")


def mastodon_length(s: str) -> int:
    """Characters Mastodon counts: every URL is 23, whatever its length."""
    return len(_URL.sub("x" * MASTODON_URL_LEN, s))


# ── Cleaning ──────────────────────────────────────────────────────────────────────────────

_CITE = re.compile(r"\[(?:\d+|[a-z]|citation needed|note \d+|nb \d+)\]", re.I)
# Pronunciation / transliteration brackets in an article's first sentence:
# "(/ˈkeɪv/ KAYV; French: grotte)" — only brackets holding IPA slashes or "pronounced".
_PRON = re.compile(r"\s*\((?:[^()]*?/[^()]*?/[^()]*?|[^()]*?pronounced[^()]*?|[^()]*?listen[^()]*?)\)", re.I)
# Wikipedia's respelled pronunciations: "( APP-yuu-LEE-əs)", "( WUUD-howss; 15 October 1881 – …)".
# A respelling is hyphenated syllables with at least one in capitals (the stressed one).
_SYL = r"[A-Za-zəɪʊæɒʌɛɔː'’]+"
_RESPELL_WORD = rf"(?=[^\s;)]*\b[A-Z]{{2,}}\b){_SYL}(?:-{_SYL})+"
_RESPELL = re.compile(rf"\(\s*{_RESPELL_WORD}(?:\s+{_RESPELL_WORD})*\s*(?:;\s*|(?=\)))")
_MD_LINK = re.compile(r"\[([^\]]+)\]\((?:[^)]+)\)")
_MD_EMPH = re.compile(r"(\*\*|__|\*|_)(?=\S)(.+?)(?<=\S)\1")


def clean(s: str) -> str:
    """Light trimming of a passage or sentence (see the module docs)."""
    s = _MD_LINK.sub(r"\1", s)
    s = _MD_EMPH.sub(r"\2", s)
    s = _CITE.sub("", s)
    s = _PRON.sub("", s)
    s = _RESPELL.sub("(", s)
    s = re.sub(r"\s*\(\s*\)", "", s)
    s = s.replace(" ", " ")
    s = re.sub(r"\s+", " ", s).strip()
    # A space before punctuation, but not before ".NET" or "!important".
    s = re.sub(r"\s+([,.;:!?])(?=\s|$|[\"”’)])", r"\1", s)
    return s


# A sentence ends at . ! or ? (optionally followed by a closing quote or bracket) then a space
# and a capital letter, digit or opening quote. Abbreviations below don't end one.
_ABBREV = {
    "e.g", "i.e", "etc", "vs", "mr", "mrs", "ms", "dr", "st", "jr", "sr", "no", "co", "inc", "ltd", "fig", "approx",
    "c", "ca", "u.s", "u.k", "a.d", "b.c", "mt", "ft", "lb", "oz", "vol", "pp", "ed", "est", "jan", "feb", "mar", "apr",
    "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec", "gen", "col", "lt", "capt", "prof", "rev", "op", "cf",
}
_BOUNDARY = re.compile(r"([.!?][\"'”’)\]]?)\s+(?=[\"“'(\[]?[A-Z0-9])")


def sentences(passage: str) -> list[str]:
    """`passage` split into sentences (paragraph breaks always split). Fragments cut by a
    search snippet (starting or ending with "…") are dropped."""
    out: list[str] = []
    for para in re.split(r"\n\s*\n|\n(?=[-*#|>])", passage):
        para = para.strip()
        if not para:
            continue
        start = 0
        for m in _BOUNDARY.finditer(para):
            end = m.end(1)
            word = re.search(r"([\w.]+)[.!?][\"'”’)\]]?$", para[start:end])
            if word and word.group(1).lower().rstrip(".") in _ABBREV:
                continue
            if word and re.fullmatch(r"[A-Z]", word.group(1)):  # an initial: "J. R. R."
                continue
            out.append(para[start:end].strip())
            start = m.end()
        out.append(para[start:].strip())
    return [s for s in out if s and not s.startswith("…") and not s.endswith("…")]


# ── What not to post ──────────────────────────────────────────────────────────────────────

def _words(*ws: str) -> re.Pattern[str]:
    return re.compile(r"\b(?:" + "|".join(ws) + r")\b", re.I)


SENSITIVE = {
    "crisis": _words(
        r"suicid\w*", r"self[- ]harm\w*", r"self[- ]injur\w*", r"overdos\w*", r"anorexi\w*", r"bulimi\w*",
        r"euthanas\w*", r"depress(?:ion|ive)", r"kill(?:ed|ing|s)? (?:him|her|them)sel(?:f|ves)", r"hang(?:ed|ing) (?:him|her)self",
    ),
    "violence": _words(
        r"murder\w*", r"kill\w*", r"massacre\w*", r"genocid\w*", r"wars?", r"warfare", r"weapon\w*", r"guns?", r"shoot\w*",
        r"bomb\w*", r"terror\w*", r"tortur\w*", r"rap(?:e|ed|es|ing|ist)", r"assault\w*", r"abus\w*", r"execut(?:ed|ion|ions)",
        r"slaughter\w*", r"battles?", r"attack\w*", r"violen\w*", r"behead\w*", r"lynch\w*", r"holocaust", r"assassinat\w*",
        r"invasion", r"invad\w*", r"soldiers?", r"militar\w*", r"army", r"armies", r"blood\w*", r"stab\w*", r"hostage\w*",
        r"slaver?y?", r"slaves", r"enslav\w*", r"persecut\w*", r"riots?", r"prison\w*", r"crim(?:e|es|inal\w*)",
    ),
    "sexual": _words(
        r"sex", r"sexual\w*", r"sexy", r"porn\w*", r"erotic\w*", r"nud(?:e|ity)", r"naked", r"prostitut\w*", r"brothel\w*",
        r"intercourse", r"genital\w*", r"fetish\w*", r"incest\w*", r"orgasm\w*", r"masturbat\w*", r"penis", r"vagin\w*",
        r"breasts?", r"escort\w*", r"stripper\w*",
    ),
    "death": _words(
        r"deaths?", r"died", r"dies", r"dying", r"dead", r"deadl\w*", r"fatal\w*", r"funeral\w*", r"corpses?", r"buried", r"burial",
        r"earthquakes?", r"tsunami\w*", r"hurricanes?", r"tornado\w*", r"disasters?", r"crash\w*", r"famine\w*", r"epidemic\w*",
        r"pandemic\w*", r"plague\w*", r"wildfires?", r"casualt\w*", r"victims?", r"mourn\w*", r"obituar\w*", r"cancer\w*",
        r"tumou?rs?", r"injur\w*", r"outbreaks?", r"ebola", r"cholera", r"measles", r"infectio\w*", r"emergenc\w*", r"wounded", r"drown\w*", r"accident\w*", r"collapse\w*", r"catastroph\w*", r"refugee\w*",
    ),
    "drugs": _words(r"cocaine", r"heroin", r"methamphetamine", r"opioid\w*", r"narcotic\w*", r"drug abuse"),
    "divisive": _words(r"racis\w*", r"nazi\w*", r"hitler", r"extremis\w*", r"hate", r"abortion\w*", r"religious conflict"),
}

# A living person's biography: "(born 4 May 1970)", "is an American actor", "née".
_LIVING = [
    re.compile(r"\((?:[^()]*;\s*)?born\b", re.I),
    re.compile(r"\bnée\b", re.I),
    re.compile(
        r"\bis an? (?:[\w-]+ ){0,4}(?:actor|actress|singer|rapper|politician|businessman|businesswoman|"
        r"footballer|player|musician|songwriter|youtuber|influencer|model|journalist|author|writer|comedian|"
        r"presenter|entrepreneur|athlete|coach|director|producer|artist|activist|lawyer|professor|"
        r"scientist|personality|celebrity|streamer|executive|investor|chef|dancer|designer|photographer|poet)\b",
        re.I,
    ),
]


def sensitive(text: str) -> str | None:
    """The first content category `text` touches (`crisis`, `violence`, `sexual`, `death`,
    `drugs`, `divisive`, `person`), or None."""
    for name, pat in SENSITIVE.items():
        if pat.search(text):
            return name
    if any(p.search(text) for p in _LIVING):
        return "person"
    return None


# ── Picking a sentence ────────────────────────────────────────────────────────────────────

MIN_FACT = 50
MAX_FACT = 220

_PRONOUN_START = re.compile(
    r"^(?:it|its|this|these|those|that|they|their|them|he|she|his|her|we|our|you|your|i|such|there|here|"
    r"however|also|thus|therefore|hence|moreover|furthermore|but|and|or|so|then|see|for example|in addition|"
    r"as a result|similarly|likewise|meanwhile|instead|both|another|other|the latter|the former|one|some)\b",
    re.I,
)
_BAD_CHARS = re.compile(r"[|#`{}<>$\\=_~^]|https?://|www\.|\.{3}|…|\s[-–]\s*$|:$")
# First and second person, at the start of a sentence too ("Your line is now open."); "US"
# in capitals is the country, "I" only as a word.
_SECOND_PERSON = re.compile(r"\b(?:[Yy]ou(?:rs?|rsel(?:f|ves))?|[Ww]e|[Oo]urs?|us|I|[Mm]y|[Mm]e)\b")
# A bibliography entry, not a fact: "Crosby, Alfred W. The Columbian Exchange: …",
# "Smith, J. (1999). …", "… University Press, 2004.", "pp. 12–19".
_REFERENCE = re.compile(
    r"^[A-Z][\w'’-]+, (?:[A-Z][a-z]+ )*[A-Z]\.(?:\s|$)"
    r"|^[A-Z][\w'’-]+, [A-Z][\w'’-]+(?: [A-Z]\.)* \(?\d{4}\)?[.,]"
    r"|\b(?:University Press|Publishers|Publishing|ISBN|doi:|pp\.|eds?\.|Retrieved)\b"
    r"|\b(?:Press|Books), (?:\d{4}|[A-Z][a-z]+, \d{4})\.$"
)
# Course-book instructions and headings rather than facts: "Consider a page …", "Facilitation
# Notes: Students …", and text broken by stripped markup ("… database: has become …").
_INSTRUCTION = re.compile(
    r"^(?:consider|imagine|suppose|note|notice|remember|recall|try|let|make sure|click|use|select|open|go to|read|"
    r"complete|discuss|write|answer|compare|look at|think about|review|students?|learners?|teachers?|instructors?)\b"
    r"|^[A-Z][\w’' -]{0,30}:\s"
    r"|^the (?:following|above|previous|preceding|next|outer|inner|same|first|second|third) (?:\w+ )?(?:substring|step|line|example|figure|table|circle|group|code|column|row|query|function|method|command|exercise|round|part)s?\b"
    r"|\w: (?:has|have|is|are|was|were|can|will)\b"
    r"|^(?:first|second|next|then|finally|now|here),\s|\bkeep in mind\b|\bnote that\b"
    r"|(?<!\w)[α-ωΑ-Ω](?!\w)"  # a lone Greek letter: a symbol in a formula
    r"|\b(?:this (?:chapter|section|book|activity|lesson|module|page|exercise)|the (?:reader|student)s?|homework|in class)\b",
    re.I,
)
_EARLY_PRONOUN = re.compile(r"^(?:\S+\s+){1,5}(?:it|its|they|their|them|he|his|she|her|this|these)\b", re.I)
_HEDGES = re.compile(r"\b(?:may|might|perhaps|possibly|allegedly|reportedly|controvers\w*|disputed|unclear)\b", re.I)
_SURPRISE = re.compile(
    r"\b(?:first|oldest|earliest|largest|smallest|longest|tallest|deepest|fastest|slowest|highest|lowest|only|"
    r"unique\w*|discovered|invented|named after|known as|nicknamed|originally|world'?s|record|unusual\w*|"
    r"surprising\w*|remarkabl\w*|rare|rarest|ancient|million|billion|thousand|centuries|century|years old|"
    r"can|cannot|able to|despite|although|unlike|even)\b",
    re.I,
)


def fact_score(sentence: str, title: str = "") -> float | None:
    """How good `sentence` is as a stand-alone "Today I learned" fact; None when it can't be one.

    It must stand alone (no leading pronoun or connective, no first or second person), read
    as plain prose (no markup, maths, URLs, lists), be 50–220 characters, start with a capital
    and end with a full stop, and touch nothing in [`SENSITIVE`] or a living person. Numbers,
    superlatives and "named after"-style words make it more surprising; hedges make it less.
    """
    s = sentence.strip()
    if not (MIN_FACT <= len(s) <= MAX_FACT):
        return None
    if not s[0].isupper() or not s.endswith((".", "!")) or s.endswith(("e.g.", "i.e.", "etc.")):
        return None
    if _PRONOUN_START.match(s) or _BAD_CHARS.search(s) or _SECOND_PERSON.search(s):
        return None
    if _REFERENCE.search(s) or _INSTRUCTION.search(s):
        return None
    if _EARLY_PRONOUN.search(s):  # "The information it presents …": needs the passage before it
        return None
    if re.search(r"\b(?:these|those)\b", s, re.I):  # "the sand within these lake deposits": which?
        return None
    if s.count("(") != s.count(")") or s.count('"') % 2 or s.count("“") != s.count("”"):
        return None
    if sum(ch.isupper() for ch in s) > len(s) * 0.3:  # headings, acronyms soup
        return None
    if sensitive(s):
        return None
    score = 1.0
    score += 0.6 * min(3, len(_SURPRISE.findall(s)))
    if re.search(r"\d", s):
        score += 0.5
    if _HEDGES.search(s):
        score -= 1.0
    head = re.sub(r"\s*\(.*$", "", title).strip().lower()
    if head and head in s.lower():
        score += 0.4  # it is about the subject: reads well out of context
    if 80 <= len(s) <= 180:
        score += 0.3
    if s.count(",") > 4:
        score -= 0.5
    return score


def best_sentence(passages: list[str], title: str = "") -> tuple[str, float] | None:
    """The best fact among `passages`' sentences (cleaned), with its score."""
    best: tuple[str, float] | None = None
    for i, p in enumerate(passages):
        for s in sentences(p):
            s = clean(s)
            sc = fact_score(s, title)
            if sc is None:
                continue
            if i == 0:
                sc += 0.2  # the lead: introduces its subject
            if best is None or sc > best[1]:
                best = (s, sc)
    return best
