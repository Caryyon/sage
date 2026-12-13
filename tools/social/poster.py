#!/usr/bin/env python3
"""SAGE's social poster: "Today I learned", milestones and "what I read this week", from the
public Observatory API, to Bluesky and Mastodon. Standard library only (Python 3.10+).

Dry run is the default: posts are printed (and written to --out). Nothing is posted unless
`--live` is given AND a backend's credentials are in the environment (docs/SOCIAL.md):

    SAGE_SOCIAL_BSKY_HANDLE, SAGE_SOCIAL_BSKY_APP_PASSWORD [, SAGE_SOCIAL_BSKY_PDS]
    SAGE_SOCIAL_MASTODON_BASE, SAGE_SOCIAL_MASTODON_TOKEN

The name the posts use and the live link are configurable (the product may be renamed):
`--name` / SAGE_SOCIAL_NAME (default "SAGE"), `--live-url` / SAGE_SOCIAL_LIVE_URL.
The account handles are whatever the credentials name.

    poster.py run                     # what would be posted now (dry run)
    poster.py run --live              # post it, record it in the state file
    poster.py drafts --days 7 --out-dir tools/social/drafts
"""

from __future__ import annotations

import argparse
import contextlib
import dataclasses
import datetime as dt
import hashlib
import json
import os
import random
import re
import sys
import tempfile
import urllib.error
from typing import Any, Callable, Iterator
from zoneinfo import ZoneInfo

from backends import Bluesky, Mastodon
from compose import (
    Fact,
    Post,
    fact_fits,
    milestone_post,
    next_milestone,
    til_thread,
    weekly_post,
    MILESTONE_EVERY,
    set_brand,
)
import compose
from observatory import DEFAULT_BASE, Observatory, Source
from text import best_sentence, sensitive
from verify import SourceCheck

TZ = ZoneInfo("America/Chicago")
# Shelves "Today I learned" quotes from: the encyclopedia and open courses read as facts.
# (Books are fiction and old prose; news and research are left out for tone; docs are code.)
TIL_SHELVES = ["encyclopedia", "courses"]
# When those gave too few facts that day: news (U.S. government releases, Wikinews) and
# research abstracts, under the same filters (deaths, disasters, violence are skipped).
FALLBACK_SHELVES = ["news", "research"]
FACTS_PER_DAY = 3
MIN_FACT_SCORE = 1.6
# Sources tried per day at most (each is a search request in the fallback).
MAX_CANDIDATES = 12
MAX_THREADS_PER_DAY = 3
# Don't quote the same source again within this many days.
REUSE_AFTER_DAYS = 365
# Sources never quoted. OpenStax: its books' pages now say they "may not be … ingested into
# large language models or generative AI offerings without OpenStax's prior written
# permission", and some (Physics, from the Texas Education Agency) must be credited to another
# body under noncommercial terms, so "OpenStax (CC BY 4.0)" would be the wrong credit.
EXCLUDED_KINDS = {"openstax"}
# Licences a quote may carry: attribution (and share-alike) only; nothing NC or ND.
_LICENCE_OK = re.compile(r"^(?:CC BY(?:-SA)? [1-4]\.\d|CC0(?: 1\.0)?|Public domain\b.*)$", re.I)

_BAD_TITLE = re.compile(
    r"^(?:list of|lists of|index of|outline of|glossary of|timeline of|category:|talk:|template:|portal:|transcript\b|"
    r"\d{1,4}(?: (?:bc|ad))?$|.*\(disambiguation\)$)",
    re.I,
)


def log(msg: str) -> None:
    print(msg, file=sys.stderr)


# ── State ─────────────────────────────────────────────────────────────────────────────────


@dataclasses.dataclass
class State:
    """What has been posted (never post the same thing twice), per backend.

    `posted[key][backend]` = the ids posted for `key` (`til:2026-12-12`, `fact:<origin>`,
    `milestone:700000`, `weekly:2026-W50`); `threads[day]` = threads started that day;
    `last_milestone`; `pending["<key>/<backend>"]` = a thread being posted. A pending entry
    left behind means a run stopped (crashed, killed, timed out) while posting, when a post
    may or may not have gone out: that thread is never retried on that network (a person
    checks the account and removes the entry to retry)."""

    posted: dict[str, dict[str, Any]] = dataclasses.field(default_factory=dict)
    threads: dict[str, int] = dataclasses.field(default_factory=dict)
    last_milestone: int | None = None
    path: str | None = None
    pending: dict[str, dict[str, Any]] = dataclasses.field(default_factory=dict)

    @classmethod
    def load(cls, path: str | None) -> "State":
        if not path or not os.path.exists(path):
            return cls(path=path)
        with open(path, encoding="utf-8") as f:
            j = json.load(f)
        return cls(j.get("posted", {}), j.get("threads", {}), j.get("last_milestone"), path, j.get("pending", {}))

    def save(self) -> None:
        if not self.path:
            return
        d = os.path.dirname(os.path.abspath(self.path))
        os.makedirs(d, exist_ok=True)
        fd, tmp = tempfile.mkstemp(dir=d, prefix=".state-")
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(
                {"posted": self.posted, "threads": self.threads, "last_milestone": self.last_milestone, "pending": self.pending},
                f,
                indent=1,
                sort_keys=True,
            )
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, self.path)

    def done(self, key: str, backend: str) -> bool:
        return backend in self.posted.get(key, {})

    def used_origins(self, now: dt.datetime) -> set[str]:
        cutoff = (now - dt.timedelta(days=REUSE_AFTER_DAYS)).timestamp()
        return {k[5:] for k, v in self.posted.items() if k.startswith("fact:") and v.get("at", 0) >= cutoff}


@contextlib.contextmanager
def run_lock(state_path: str) -> Iterator[bool]:
    """An exclusive lock next to the state file for a live run: two runs at once (a manual
    run during the CronJob's) could both post. Yields False when another run holds it."""
    import fcntl

    d = os.path.dirname(os.path.abspath(state_path))
    os.makedirs(d, exist_ok=True)
    with open(os.path.abspath(state_path) + ".lock", "w") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield False
            return
        try:
            yield True
        finally:
            fcntl.flock(f, fcntl.LOCK_UN)


# ── Picking facts ─────────────────────────────────────────────────────────────────────────


def title_ok(title: str) -> bool:
    return not _BAD_TITLE.match(title.strip()) and sensitive(title) is None


def licence_ok(lic: str) -> bool:
    return bool(_LICENCE_OK.match(lic.strip()))


def pick_facts(
    sources: list[Source],
    fill: Callable[[Source], None],
    used: set[str],
    seed: str,
    n: int = FACTS_PER_DAY,
    max_candidates: int = MAX_CANDIDATES,
    shelves: list[str] = TIL_SHELVES,
    confirm: Callable[[Fact], bool] | None = None,
) -> list[Fact]:
    """Up to `n` facts, one per source, from `sources` (learned in the window).

    Candidates: sources on `shelves`, not quoted before (`used`), whose title is fine; tried in
    an order shuffled by `seed` (the day: variety, yet reproducible), at most `max_candidates`.
    A source is dropped when its first passage touches crisis, violence, sexual content or a
    living person; then its best stand-alone sentence ([`text.best_sentence`]) must score at
    least [`MIN_FACT_SCORE`], have an https link and an attribution-only licence, and fit a post.
    Best first, each is then checked against its original (`confirm`, [`verify.SourceCheck`]):
    one whose sentence is no longer there is dropped.
    """
    cands = [
        s
        for s in sources
        if s.shelf in shelves and s.origin not in used and s.origin.split(":", 1)[0] not in EXCLUDED_KINDS and title_ok(s.title)
    ]
    rng = random.Random(hashlib.sha256(seed.encode()).hexdigest())
    rng.shuffle(cands)
    facts: list[Fact] = []
    for s in cands[:max_candidates]:
        fill(s)
        doc = s.doc or {}
        url, lic = doc.get("url") or "", doc.get("license") or ""
        if not url.startswith("https://") or not licence_ok(lic) or not s.passages:
            continue
        if sensitive(s.passages[0]) in ("crisis", "violence", "sexual", "person"):
            continue
        best = best_sentence(s.passages, s.title)
        if not best or best[1] < MIN_FACT_SCORE:
            continue
        f = Fact(best[0], s.title, s.origin, url, lic, s.shelf, best[1], s.learned_at)
        if fact_fits(f):
            facts.append(f)
        if len(facts) >= n + 2:  # a little choice beyond n is enough
            break
    facts.sort(key=lambda f: -f.score)
    if confirm is None:
        return facts[:n]
    out: list[Fact] = []
    for f in facts:
        if len(out) >= n:
            break
        if confirm(f):
            out.append(f)
    return out


# ── Gathering ─────────────────────────────────────────────────────────────────────────────


class Reader:
    """Sources and counts for a window, from `/api/recent` or the fallback."""

    def __init__(self, obs: Observatory) -> None:
        self.obs = obs
        self._snapshot: list[Source] | None = None

    def _all(self) -> list[Source]:
        if self._snapshot is None:
            self._snapshot = self.obs.snapshot_sources()
        return self._snapshot

    def sources(self, since: int, until: int, shelves: list[str]) -> list[Source]:
        j = self.obs.recent(since, until, shelves, limit=100, passages=4)
        if j is not None:
            return Observatory.sources_from_recent(j)
        return [s for s in self._all() if since <= s.learned_at < until and s.shelf in shelves]

    def fill(self, s: Source) -> None:
        if s.passages is None or s.doc is None:
            self.obs.fill_by_search(s)

    def counts(self, since: int, until: int) -> tuple[dict[str, dict[str, int]], int]:
        j = self.obs.recent(since, until, None, limit=1, passages=0)
        if j is not None:
            w = j.get("window", {})
            return w.get("by_shelf", {}), int(w.get("memories", 0))
        by: dict[str, dict[str, int]] = {}
        mem = 0
        for s in self._all():
            if since <= s.learned_at < until:
                e = by.setdefault(s.shelf, {"sources": 0, "memories": 0})
                e["sources"] += 1
                e["memories"] += s.chunks
                mem += s.chunks
        return by, mem


def gather_facts(
    reader: "Reader", since: int, until: int, used: set[str], seed: str, n: int = FACTS_PER_DAY, confirm: Callable[[Fact], bool] | None = None
) -> tuple[list[Fact], int]:
    """Facts for the window: from [`TIL_SHELVES`], topped up from [`FALLBACK_SHELVES`]. Also
    returns how many sources were considered."""
    srcs = reader.sources(since, until, TIL_SHELVES)
    facts = pick_facts(srcs, reader.fill, used, seed, n, confirm=confirm)
    seen = len(srcs)
    if len(facts) < n:
        more = reader.sources(since, until, FALLBACK_SHELVES)
        seen += len(more)
        facts += pick_facts(more, reader.fill, used | {f.origin for f in facts}, seed, n - len(facts), shelves=FALLBACK_SHELVES, confirm=confirm)
    return facts, seen


def day_bounds(day: dt.date) -> tuple[int, int]:
    start = dt.datetime.combine(day, dt.time(0), TZ)
    end = dt.datetime.combine(day + dt.timedelta(days=1), dt.time(0), TZ)
    return int(start.timestamp()), int(end.timestamp())


# ── Planning ──────────────────────────────────────────────────────────────────────────────


@dataclasses.dataclass
class Planned:
    key: str
    kind: str
    posts: list[Post]
    facts: list[Fact] = dataclasses.field(default_factory=list)
    # A milestone reached before the state knew of any: recorded, not posted.
    record_only: int | None = None


def plan(
    reader: Reader, state: State, now: dt.datetime, weekly_day: int, post_current_milestone: bool = False, confirm: Callable[[Fact], bool] | None = None
) -> list[Planned]:
    """What to post at `now` (local time), in priority order: milestone, TIL, weekly."""
    out: list[Planned] = []
    status = reader.obs.status()
    memories, n_sources = int(status.get("memories", 0)), int(status.get("sources", 0))
    reached = memories // MILESTONE_EVERY * MILESTONE_EVERY
    if state.last_milestone is None and not post_current_milestone:
        # First run: don't announce a milestone passed long ago.
        out.append(Planned(f"milestone:{reached}", "milestone-init", [], record_only=reached))
    else:
        last = state.last_milestone if state.last_milestone is not None else reached - MILESTONE_EVERY
        if memories >= next_milestone(last) and reached > 0:
            out.append(Planned(f"milestone:{reached}", "milestone", [milestone_post(reached, n_sources)]))
    # Today I learned: the last 24 hours.
    until = int(now.timestamp())
    since = until - 24 * 3600
    day = now.date().isoformat()
    facts, seen = gather_facts(reader, since, until, state.used_origins(now), seed=day, confirm=confirm)
    if facts:
        out.append(Planned(f"til:{day}", "til", til_thread("in the last day", facts), facts))
    else:
        log(f"til: no fact passed the checks among {seen} sources")
    if now.weekday() == weekly_day:
        by, mem = reader.counts(until - 7 * 24 * 3600, until)
        if by:
            iso = now.isocalendar()
            out.append(Planned(f"weekly:{iso[0]}-W{iso[1]:02d}", "weekly", [weekly_post(by, mem, now.date())]))
    return out


def render(p: Planned) -> str:
    lines = [f"### {p.kind}: {p.key}", ""]
    for i, post in enumerate(p.posts):
        lines.append(f"[{i + 1}/{len(p.posts)}] " + post.preview())
    if p.facts:
        lines.append("Facts (source → sentence score):")
        lines += [f"  - {f.origin} ({f.shelf}) score {f.score:.2f}" for f in p.facts]
    return "\n".join(lines) + "\n"


# ── Commands ──────────────────────────────────────────────────────────────────────────────


def make_checker(a: argparse.Namespace) -> Callable[[Fact], bool] | None:
    """The check of each quote against its original ([`verify`]); None with --no-verify."""
    if a.no_verify:
        return None
    check = SourceCheck(log=log)
    return lambda f: check.confirms(f.sentence, f.url)


def cmd_run(a: argparse.Namespace) -> int:
    backends = []
    if a.live:
        backends = [b for b in (Bluesky.from_env(), Mastodon.from_env()) if b is not None]
        if not backends:
            log("--live, but no credentials in the environment: dry run")
    if not backends:
        return _run(a, [])
    if a.no_verify:
        log("--no-verify is for dry runs only: a live run checks every quote against its original")
        return 2
    with run_lock(a.state) as locked:
        if not locked:
            log(f"another run holds {a.state}.lock: nothing posted")
            return 1
        return _run(a, backends)


def _run(a: argparse.Namespace, backends: list[Any]) -> int:
    obs = Observatory(a.base, cache_dir=a.cache_dir, search_pause=a.search_pause, log=log)
    state = State.load(a.state)
    now = dt.datetime.now(TZ) if not a.now else dt.datetime.fromisoformat(a.now).astimezone(TZ)
    plans = plan(Reader(obs), state, now, a.weekly_day, a.post_current_milestone, confirm=make_checker(a))
    text = "".join(render(p) for p in plans if p.posts)
    if a.out:
        with open(a.out, "w", encoding="utf-8") as f:
            f.write(text)
    if not backends:
        print(text or "(nothing to post)")
        return 0
    today = now.date().isoformat()
    failed = False
    for p in plans:
        if p.record_only is not None:
            state.last_milestone = p.record_only
            state.save()
            log(f"milestone: first run, recorded {p.record_only:,} without posting")
            continue
        for b in backends:
            pend = f"{p.key}/{b.name}"
            if pend in state.pending:
                log(f"{p.key}: an earlier run stopped while posting it to {b.name}; not retried (check the account, then remove {pend!r} from the state's pending to retry)")
                continue
            if state.done(p.key, b.name):
                log(f"{p.key}: already on {b.name}")
                continue
            if any(state.done(f.key, b.name) for f in p.facts):
                log(f"{p.key}: a fact in it is already on {b.name}; skipped")
                continue
            if state.threads.get(f"{today}/{b.name}", 0) >= a.max_threads:
                log(f"{p.key}: today's cap of {a.max_threads} threads on {b.name} reached")
                continue
            ids: list[str] = []

            def record(i: int, ref: str, p: Planned = p, b: Any = b, ids: list[str] = ids) -> None:
                # After every single post: a failure midway never re-posts what went out.
                ids.append(ref)
                ts = int(now.timestamp())
                state.posted.setdefault(p.key, {})[b.name] = {"ids": list(ids), "at": ts}
                state.posted[p.key]["at"] = ts
                for f in p.facts:
                    state.posted.setdefault(f.key, {})[b.name] = {"in": p.key}
                    state.posted[f.key]["at"] = ts
                if i == 0:
                    state.threads[f"{today}/{b.name}"] = state.threads.get(f"{today}/{b.name}", 0) + 1
                state.save()

            # Marked before anything is sent: a crash from here on leaves it, and the thread
            # is not retried (it may be out). Cleared when the network answered every request.
            state.pending[pend] = {"at": int(now.timestamp())}
            state.save()
            try:
                b.post_thread(p.posts, record, key=p.key)
                log(f"{p.key}: posted to {b.name} ({len(ids)} posts)")
                del state.pending[pend]
            except urllib.error.HTTPError as e:
                # The network answered with an error: that post wasn't made. Whatever went out
                # before it is recorded (so the thread isn't started again).
                failed = True
                e.close()
                log(f"{p.key}: {b.name} refused post {len(ids) + 1} (HTTP {e.code}); {len(ids)} posted")
                del state.pending[pend]
            except Exception as e:  # noqa: BLE001 — no answer (timeout, connection): it may be out
                failed = True
                log(f"{p.key}: {b.name} stopped after {len(ids)} posts with no answer ({type(e).__name__}); not retried")
            state.save()
        if p.kind == "milestone":
            state.last_milestone = int(p.key.split(":")[1])
            state.save()
    return 1 if failed else 0


def cmd_drafts(a: argparse.Namespace) -> int:
    """Sample posts for review: a TIL thread for each of the last `--days` days (calendar days,
    America/Chicago, today included), this week's weekly post and the next milestone."""
    obs = Observatory(a.base, cache_dir=a.cache_dir, search_pause=a.search_pause, log=log)
    reader = Reader(obs)
    confirm = make_checker(a)
    today = dt.datetime.now(TZ).date() if not a.today else dt.date.fromisoformat(a.today)
    os.makedirs(a.out_dir, exist_ok=True)
    used: set[str] = set()
    index = [f"# {compose.BRAND.name} social drafts", "", f"Made {dt.datetime.now(TZ):%Y-%m-%d %H:%M %Z} from {a.base} (dry run; nothing posted).", ""]
    for k in range(a.days - 1, -1, -1):
        day = today - dt.timedelta(days=k)
        since, until = day_bounds(day)
        facts, seen = gather_facts(reader, since, until, used, seed=day.isoformat(), confirm=confirm)
        used |= {f.origin for f in facts}
        name = f"{day.isoformat()}-til.md"
        if facts:
            p = Planned(f"til:{day.isoformat()}", "til", til_thread(day, facts), facts)
            body = render(p)
            index.append(f"- [{name}]({name}): {len(facts)} facts from {seen} sources read that day")
        else:
            body = f"### til: {day.isoformat()}\n\nNo fact passed the checks among {seen} sources read that day: nothing would be posted.\n"
            index.append(f"- [{name}]({name}): no fact passed the checks ({seen} sources)")
        with open(os.path.join(a.out_dir, name), "w", encoding="utf-8") as f:
            f.write(f"# Today I learned — {day.isoformat()}\n\n{body}")
        log(f"{day}: {len(facts)} facts from {seen} sources ({obs.searches} searches so far)")
    end = int(dt.datetime.combine(today + dt.timedelta(days=1), dt.time(0), TZ).timestamp())
    by, mem = reader.counts(end - 7 * 24 * 3600, end)
    iso = today.isocalendar()
    weekly = Planned(f"weekly:{iso[0]}-W{iso[1]:02d}", "weekly", [weekly_post(by, mem, today)])
    status = obs.status()
    m = next_milestone(int(status.get("memories", 0)))
    milestone = Planned(f"milestone:{m}", "milestone", [milestone_post(m, int(status.get("sources", 0)))])
    million = Planned("milestone:1000000", "milestone", [milestone_post(1_000_000, None)])
    for name, p in (("weekly.md", weekly), ("milestone.md", milestone), ("milestone-1m.md", million)):
        with open(os.path.join(a.out_dir, name), "w", encoding="utf-8") as f:
            f.write(f"# {p.kind} — {p.key}\n\n{render(p)}")
        index.append(f"- [{name}]({name})")
    with open(os.path.join(a.out_dir, "README.md"), "w", encoding="utf-8") as f:
        f.write("\n".join(index) + "\n")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", default=os.environ.get("SAGE_SOCIAL_BASE", DEFAULT_BASE), help="Observatory URL (default %(default)s)")
    ap.add_argument("--cache-dir", default=os.environ.get("SAGE_SOCIAL_CACHE"), help="cache search responses here (fallback only)")
    ap.add_argument("--name", default=os.environ.get("SAGE_SOCIAL_NAME"), help="the name posts use (default SAGE)")
    ap.add_argument("--live-url", default=os.environ.get("SAGE_SOCIAL_LIVE_URL"), help="the live page posts link to (default https://whatssage.ai/live)")
    ap.add_argument("--search-pause", type=float, default=15.0, help="seconds between searches (fallback only)")
    ap.add_argument("--no-verify", action="store_true", help="don't check quotes against their originals (dry runs and drafts only)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run", help="post what is due now (dry run unless --live)")
    r.add_argument("--live", action="store_true", help="really post (needs credentials in the environment)")
    r.add_argument("--dry-run", action="store_true", help="never post (the default; wins over --live)")
    r.add_argument("--state", default=os.environ.get("SAGE_SOCIAL_STATE", "sage-social-state.json"))
    r.add_argument("--out", help="also write the posts to this file")
    r.add_argument("--now", help="pretend it is this ISO time (testing)")
    r.add_argument("--weekly-day", type=int, default=6, help="weekday of the weekly post, 0=Mon … 6=Sun (default 6)")
    r.add_argument("--max-threads", type=int, default=MAX_THREADS_PER_DAY, help="threads per day per network at most")
    r.add_argument("--post-current-milestone", action="store_true", help="on a fresh state, announce the milestone already reached")
    d = sub.add_parser("drafts", help="write sample posts for review (never posts)")
    d.add_argument("--days", type=int, default=7)
    d.add_argument("--out-dir", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), "drafts"))
    d.add_argument("--today", help="YYYY-MM-DD (default: today in America/Chicago)")
    a = ap.parse_args(argv)
    set_brand(a.name, a.live_url)
    if a.cmd == "run":
        if a.dry_run:
            a.live = False
        return cmd_run(a)
    return cmd_drafts(a)


if __name__ == "__main__":
    sys.exit(main())
