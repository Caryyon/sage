"""Checking a quote against the original before it is posted.

SAGE quotes the passage it learned, which may be days or weeks old: a wiki article can have
been edited since (a draft once quoted "IPv4 … has been in use since 1983" after Wikipedia had
changed the sentence to "has been first deployed in 1983 in the ARPANET"). So before a fact is
posted, its page is fetched (once, politely: robots.txt is honoured, one request at a time with
a pause, a clear User-Agent) and the sentence must still be there, as it stands, give or take
the light trimming [`text.clean`] does (citation marks, pronunciation brackets, spacing). A page
that can't be fetched, is disallowed, or no longer holds the sentence: the fact is skipped.
"""

from __future__ import annotations

import html
import re
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
import urllib.robotparser
from typing import Any, Callable

from observatory import USER_AGENT

TIMEOUT = 30
# Read at most this much of a page (the largest Wikipedia articles are ~2 MB of HTML).
MAX_PAGE_BYTES = 6 * 1024 * 1024

# Not visible text: scripts, styles, and MathML's second (content) copy of each formula.
_DROP = re.compile(r"<(script|style|noscript|annotation-xml|annotation)\b[^>]*>.*?</\1\s*>", re.S | re.I)
# Block elements separate words; inline ones (links, spans, MathML parts) don't.
_BLOCK = re.compile(
    r"</?(?:p|div|br|hr|li|ul|ol|tr|td|th|table|h[1-6]|section|article|header|footer|nav|aside|main|dd|dt|dl|"
    r"blockquote|figure|figcaption|caption|pre|title|option)\b[^>]*>",
    re.I,
)
_TAG = re.compile(r"<[^>]+>")
_CITE = re.compile(r"\[\s*(?:\d+|[a-z]|citation needed|note \d+|nb \d+|clarification needed|when\?|who\?)\s*\]", re.I)


def normalise(s: str) -> str:
    """Lower case, NFKC, straight quotes, no citation marks, single spaces, no space before
    punctuation."""
    s = unicodedata.normalize("NFKC", s)
    s = s.translate({0x2018: "'", 0x2019: "'", 0x201C: '"', 0x201D: '"', 0x00A0: " ", 0x2009: " ", 0x200B: None})
    s = _CITE.sub("", s)
    s = re.sub(r"\s+", " ", s)
    s = re.sub(r"\s+([,.;:!?)])", r"\1", s)
    s = re.sub(r"\(\s+", "(", s)
    return s.strip().lower()


def page_text(raw_html: str) -> str:
    """The visible text of a page, normalised ([`normalise`])."""
    s = _DROP.sub(" ", raw_html)
    s = _BLOCK.sub(" ", s)
    s = _TAG.sub("", s)
    return normalise(html.unescape(s))


_TOKEN = re.compile(r"\w+|[^\w\s]")
# Between two words of the sentence the page may hold a bracket the trimming removed
# (pronunciation, "(listen)"): at most one, at most 160 characters.
_GAP = r"(?:\s?\([^()]{0,160}\))?\s?"
# Just inside an opening bracket, a pronunciation before the part that was kept:
# "(/ˈwʊdhaʊs/ wuud-howss; 15 october 1881 – …)" quoted as "(15 october 1881 – …)".
_AFTER_OPEN = r"(?:[^()]{0,120}?;\s?)?"


def quote_pattern(sentence: str) -> re.Pattern[str]:
    toks = _TOKEN.findall(normalise(sentence))
    out = []
    for i, t in enumerate(toks):
        if i:
            out.append(_GAP)
        out.append(re.escape(t))
        if t == "(":
            out.append(_AFTER_OPEN)
    return re.compile("".join(out))


def contains_quote(text: str, sentence: str) -> bool:
    """Whether normalised page `text` holds `sentence` as it stands (see the module docs)."""
    n = normalise(sentence)
    if n in text:
        return True
    return quote_pattern(sentence).search(text) is not None


class SourceCheck:
    """Fetches originals to confirm quotes. `opener` is injectable for tests."""

    def __init__(
        self,
        opener: Callable[..., Any] | None = None,
        pause: float = 3.0,
        sleep: Callable[[float], None] = time.sleep,
        log: Callable[[str], None] = lambda m: None,
    ) -> None:
        self.opener = opener or urllib.request.urlopen
        self.pause = pause
        self.sleep = sleep
        self.log = log
        self._last = 0.0
        self._robots: dict[str, urllib.robotparser.RobotFileParser | None] = {}
        self._pages: dict[str, str | None] = {}
        self.fetches = 0

    def _get(self, url: str) -> bytes:
        wait = self._last + self.pause - time.monotonic()
        if wait > 0 and self.fetches:
            self.sleep(wait)
        self._last = time.monotonic()
        self.fetches += 1
        req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "text/html, text/plain;q=0.9"})
        with self.opener(req, timeout=TIMEOUT) as r:
            return r.read(MAX_PAGE_BYTES)

    def allowed(self, url: str) -> bool:
        u = urllib.parse.urlsplit(url)
        if u.scheme != "https" or not u.hostname:
            return False
        host = f"{u.scheme}://{u.netloc}"
        if host not in self._robots:
            rp: urllib.robotparser.RobotFileParser | None = urllib.robotparser.RobotFileParser()
            try:
                rp.parse(self._get(host + "/robots.txt").decode("utf-8", "replace").splitlines())  # type: ignore[union-attr]
            except urllib.error.HTTPError as e:
                e.close()
                # No robots.txt (4xx): allowed; a server error: don't fetch this time.
                if 400 <= e.code < 500:
                    rp.parse([])  # type: ignore[union-attr]
                else:
                    rp = None
            except Exception as e:  # noqa: BLE001
                self.log(f"verify: robots.txt of {u.netloc}: {e}")
                rp = None
            self._robots[host] = rp
        rp = self._robots[host]
        return rp is not None and rp.can_fetch(USER_AGENT, url)

    def text(self, url: str) -> str | None:
        if url not in self._pages:
            body = None
            if not self.allowed(url):
                self.log(f"verify: not fetching {url} (robots.txt or not https)")
            else:
                try:
                    body = page_text(self._get(url).decode("utf-8", "replace"))
                except Exception as e:  # noqa: BLE001 — any failure: the fact is skipped
                    self.log(f"verify: {url}: {e}")
            self._pages[url] = body
        return self._pages[url]

    def confirms(self, sentence: str, url: str) -> bool:
        t = self.text(url)
        if t is None:
            return False
        ok = contains_quote(t, sentence)
        if not ok:
            self.log(f"verify: the quote is no longer on {url}: skipped")
        return ok
