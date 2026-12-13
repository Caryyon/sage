"""What SAGE posts, as backend-neutral posts: text segments and links, rendered for Bluesky
(text + link facets + an external link card) and Mastodon (plain text; links count as 23).

Post types:

- **Today I learned**: a thread. The root says what it is; each reply quotes one sentence of a
  source learned that day, with the source's title, short credit and licence, and its link.
- **Milestone**: every 100,000 memories (special wording at 1,000,000), with the live link.
- **What I read this week**: sources (and memories) per shelf over the last seven days.
"""

from __future__ import annotations

import dataclasses
import datetime as dt
import re
from typing import Any

from text import graphemes, mastodon_length

# The defaults; the product may be renamed, so the name and the live link are configurable
# (`set_brand`, from `--name`/`--live-url` or SAGE_SOCIAL_NAME/SAGE_SOCIAL_LIVE_URL).
LIVE_URL = "https://whatssage.ai/live"
NAME = "SAGE"
BSKY_LIMIT = 300
MASTODON_LIMIT = 500
# Room left for safety under each limit (grapheme counting is close, not exact).
BSKY_BUDGET = BSKY_LIMIT - 4
MASTODON_BUDGET = MASTODON_LIMIT - 10
# Longest link text shown on Bluesky (the facet links the whole URL).
LINK_DISPLAY = 44

# Source kind (the origin's prefix) → short credit.
CREDIT = {
    "wikipedia": "Wikipedia",
    "wikibooks": "Wikibooks",
    "wikinews": "Wikinews",
    "wikisource": "Wikisource",
    "openstax": "OpenStax",
    "gutenberg": "Project Gutenberg",
    "arxiv": "arXiv",
    "govnews": "U.S. government",
    "docs": "the docs",
    "self": "",  # the brand's own pages: credit_of() uses the current name
}

# Shelf → (emoji, plural noun, singular noun) for the weekly post, in display order.
SHELVES = {
    "books": ("📖", "books", "book"),
    "encyclopedia": ("🌍", "encyclopedia articles", "encyclopedia article"),
    "courses": ("🎓", "course chapters", "course chapter"),
    "research": ("🔬", "research abstracts", "research abstract"),
    "docs": ("💻", "docs pages", "docs page"),
    "documents": ("📜", "historical documents", "historical document"),
    "news": ("📰", "news stories", "news story"),
    "about": ("🌱", "pages about myself", "page about myself"),
}


@dataclasses.dataclass
class Link:
    url: str
    # What Bluesky shows (Mastodon always shows the URL).
    display: str | None = None


@dataclasses.dataclass
class Card:
    """An external link card (Bluesky `app.bsky.embed.external`)."""

    url: str
    title: str
    description: str


@dataclasses.dataclass
class Post:
    parts: list[str | Link]
    card: Card | None = None

    # ── Bluesky ───────────────────────────────────────────────────────────────────────────

    def bluesky(self) -> tuple[str, list[dict[str, Any]]]:
        """Text and link facets (byte offsets into the UTF-8 text)."""
        text = ""
        facets: list[dict[str, Any]] = []
        for p in self.parts:
            if isinstance(p, Link):
                shown = p.display or short_url(p.url)
                start = len(text.encode("utf-8"))
                text += shown
                facets.append(
                    {
                        "index": {"byteStart": start, "byteEnd": len(text.encode("utf-8"))},
                        "features": [{"$type": "app.bsky.richtext.facet#link", "uri": p.url}],
                    }
                )
            else:
                text += p
        return text, facets

    def bluesky_record(self, now: dt.datetime, reply: dict[str, Any] | None = None) -> dict[str, Any]:
        text, facets = self.bluesky()
        rec: dict[str, Any] = {
            "$type": "app.bsky.feed.post",
            "text": text,
            "createdAt": now.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z",
            "langs": ["en"],
        }
        if facets:
            rec["facets"] = facets
        if reply:
            rec["reply"] = reply
        if self.card:
            rec["embed"] = {
                "$type": "app.bsky.embed.external",
                "external": {"uri": self.card.url, "title": self.card.title[:300], "description": self.card.description[:1000]},
            }
        return rec

    # ── Mastodon ──────────────────────────────────────────────────────────────────────────

    def mastodon(self) -> str:
        return "".join(p.url if isinstance(p, Link) else p for p in self.parts)

    def fits(self) -> bool:
        return graphemes(self.bluesky()[0]) <= BSKY_BUDGET and mastodon_length(self.mastodon()) <= MASTODON_BUDGET

    def preview(self) -> str:
        """Both renderings, for a draft file."""
        text, facets = self.bluesky()
        links = ", ".join(f["features"][0]["uri"] for f in facets)
        card = f"\n  [card: {self.card.title} — {self.card.url}]" if self.card else ""
        return (
            f"Bluesky ({graphemes(text)}/{BSKY_LIMIT}):\n{indent(text)}\n  [links: {links}]{card}\n"
            f"Mastodon ({mastodon_length(self.mastodon())}/{MASTODON_LIMIT}):\n{indent(self.mastodon())}\n"
        )


def indent(s: str) -> str:
    return "\n".join("  > " + line if line else "  >" for line in s.split("\n"))


def short_url(url: str, max_len: int = LINK_DISPLAY) -> str:
    """`url` without its scheme and "www.", cut to `max_len` with "…"."""
    s = re.sub(r"^https?://(www\.)?", "", url).rstrip("/")
    return s if len(s) <= max_len else s[: max_len - 1] + "…"


def shorten(s: str, max_len: int) -> str:
    """`s` cut at a word to at most `max_len` characters, with "…"."""
    if len(s) <= max_len:
        return s
    cut = s[: max_len - 1]
    sp = cut.rfind(" ")
    if sp > max_len // 2:
        cut = cut[:sp]
    return cut.rstrip(" ,;:—-") + "…"


def kind_of(origin: str) -> str:
    return origin.split(":", 1)[0]


def credit_of(fact: "Fact") -> str:
    return CREDIT.get(kind_of(fact.origin), "the original") or BRAND.name


def short_licence(lic: str) -> str:
    """The licence as a post shows it: "Public domain (US federal government work)" → "public domain"."""
    return "public domain" if lic.lower().startswith("public domain") else lic


def human_date(day: dt.date) -> str:
    return f"{day:%b} {day.day}"


def nice_title(title: str) -> str:
    """A source's title without the arXiv/news date tail SAGE adds: "X (arXiv:…, 9 December 2026)" → "X"."""
    t = re.sub(r"\s*\((?:arXiv:[^)]*|\d{1,2} \w+ \d{4})\)\s*$", "", title).strip()
    # OpenStax section numbers and their emoji: "9.7 🔎 Cowboys and Cattle Drives — …".
    t = re.sub(r"^\d+(?:\.\d+)+\s+(?:[^\w\s“\"']+\s+)?", "", t)
    return t


# ── Brand ─────────────────────────────────────────────────────────────────────────────────


@dataclasses.dataclass
class Brand:
    """What the account calls itself and where its live page is. Nothing else in the posts
    names the product, so a rename is a change of these two values."""

    name: str = NAME
    live_url: str = LIVE_URL

    def card(self) -> "Card":
        return Card(self.live_url, f"{self.name} Observatory — watch a memory learn", "A learning memory reading open books and articles, live.")


BRAND = Brand()


def set_brand(name: str | None = None, live_url: str | None = None) -> Brand:
    """Set the name and live link used by every post from now on (None keeps the current)."""
    global BRAND
    if live_url is not None and not live_url.startswith("https://"):
        raise ValueError("the live link must be https")
    BRAND = Brand(name or BRAND.name, live_url or BRAND.live_url)
    return BRAND


# ── Today I learned ───────────────────────────────────────────────────────────────────────


@dataclasses.dataclass
class Fact:
    sentence: str
    title: str
    origin: str
    url: str
    license: str
    shelf: str = ""
    score: float = 0.0
    learned_at: int = 0

    @property
    def key(self) -> str:
        return f"fact:{self.origin}"


def fact_post(f: Fact, n: int | None = None, of: int | None = None) -> Post:
    """One fact: the quoted sentence, then "— Title · Credit (Licence)" and the link. The title
    is shortened (never the sentence) until it fits both networks."""
    title = nice_title(f.title)
    counter = f"{n}/{of} " if n and of else ""
    for max_title in (90, 70, 50, 35, 20):
        t = shorten(title, max_title)
        parts: list[str | Link] = [
            f"{counter}“{f.sentence}”\n\n— {t} · {credit_of(f)} ({short_licence(f.license)})\n",
            Link(f.url),
        ]
        post = Post(parts, Card(f.url, title, f"{credit_of(f)} · {short_licence(f.license)} · quoted by {BRAND.name}, a learning memory"))
        if post.fits():
            return post
    raise ValueError(f"the fact from {f.origin} doesn't fit a post")


def fact_fits(f: Fact) -> bool:
    try:
        fact_post(f, 3, 3)
        return True
    except ValueError:
        return False


def til_thread(when: dt.date | str, facts: list[Fact]) -> list[Post]:
    """Root + one reply per fact. `when`: the day read (a date), or words ("in the last day")."""
    n = len(facts)
    things = {1: "one thing", 2: "two things", 3: "three things"}.get(n, f"{n} things")
    root = Post(
        [
            f"📚 Today I learned — {things} from what I read {when if isinstance(when, str) else 'on ' + human_date(when)}.\n\n"
            "Each one is quoted straight from the source, with a link. "
            "Watch me read live: ",
            Link(BRAND.live_url),
        ],
        BRAND.card(),
    )
    return [root] + [fact_post(f, i + 1, n) for i, f in enumerate(facts)]


# ── Milestones ────────────────────────────────────────────────────────────────────────────

MILESTONE_EVERY = 100_000
MILLION = 1_000_000


def next_milestone(last: int) -> int:
    return (last // MILESTONE_EVERY + 1) * MILESTONE_EVERY


def milestone_post(m: int, sources: int | None = None) -> Post:
    read = f" from {sources:,} sources" if sources else ""
    card = BRAND.card()
    if m == MILLION:
        return Post(
            [
                "🎉 One million memories.\n\n"
                f"Every one is a passage I read{read} — public-domain books, Wikipedia, open courses, research — "
                "and can quote back with its source. Thank you for watching me learn.\n\n",
                Link(BRAND.live_url),
            ],
            card,
        )
    return Post([f"🧠 I just passed {m:,} memories{read}.\n\nEvery one is a passage I can quote back with its source. Watch me read: ", Link(BRAND.live_url)], card)


# ── What I read this week ─────────────────────────────────────────────────────────────────


def weekly_post(by_shelf: dict[str, dict[str, int]], memories: int, week_end: dt.date) -> Post:
    """Counts per shelf, largest first; shelves are dropped from the end until it fits."""
    rows = sorted(((v.get("sources", 0), k) for k, v in by_shelf.items() if v.get("sources", 0) > 0), reverse=True)
    total = sum(n for n, _ in rows)
    start = week_end - dt.timedelta(days=6)
    head = f"📅 What I read this week ({human_date(start)}–{human_date(week_end)}): {total:,} sources, {memories:,} new memories.\n\n"
    tail = "\nWatch me read: "
    card = BRAND.card()
    for keep in range(len(rows), -1, -1):
        lines = []
        for n, shelf in rows[:keep]:
            emoji, plural, singular = SHELVES.get(shelf, ("•", shelf, shelf))
            noun = singular if n == 1 else plural
            lines.append(f"{emoji} {n:,} {noun}")
        post = Post([head + "\n".join(lines) + "\n" + tail, Link(BRAND.live_url)], card)
        if post.fits():
            return post
    raise ValueError("the weekly post doesn't fit")
