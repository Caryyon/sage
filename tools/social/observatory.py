"""Reading the public Observatory API (read-only; one request at a time).

- `GET /live/api/status`: memories and sources now (milestones).
- `GET /live/api/recent`: what was learned in a window, with passages, links and licences, and
  counts per shelf (feature/observatory-recent). Preferred.
- Fallback while a server without `/api/recent` is live: the source list from the header of
  `GET /live/api/snapshot` (only the header is read and decoded; the points are never
  downloaded in full), and passages from `POST /live/api/search` for a source's title (hits of
  that source only), paced well under the per-visitor rate limit and cached on disk.
"""

from __future__ import annotations

import dataclasses
import hashlib
import json
import os
import struct
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from typing import Any, Callable

DEFAULT_BASE = "https://whatssage.ai/live"
USER_AGENT = "SAGE-observatory/0.7 (+https://whatssage.ai/live)"
TIMEOUT = 30

# origin prefix → shelf (src/observatory/sources/mod.rs, Kind::shelf).
SHELF_OF_KIND = {
    "gutenberg": "books",
    "wikipedia": "encyclopedia",
    "wikinews": "news",
    "wikibooks": "courses",
    "docs": "docs",
    "self": "about",
    "openstax": "courses",
    "govnews": "news",
    "arxiv": "research",
    "wikisource": "documents",
}


def shelf_of(origin: str) -> str:
    return SHELF_OF_KIND.get(origin.split(":", 1)[0], "other")


@dataclasses.dataclass
class Source:
    title: str
    origin: str
    learned_at: int
    chunks: int = 0
    shelf: str = ""
    # {"url", "license", "license_url", "attribution", ...}; None until known.
    doc: dict[str, Any] | None = None
    # Passage texts; None until fetched (fallback).
    passages: list[str] | None = None

    def __post_init__(self) -> None:
        self.shelf = self.shelf or shelf_of(self.origin)


class ApiError(RuntimeError):
    pass


class Observatory:
    """The public API at `base`. `opener(req) -> (status, headers, body_iter)` is injectable for
    tests; the default uses urllib."""

    def __init__(
        self,
        base: str = DEFAULT_BASE,
        cache_dir: str | None = None,
        search_pause: float = 15.0,
        log: Callable[[str], None] = lambda m: None,
        opener: Callable[..., Any] | None = None,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        self.base = base.rstrip("/")
        self.cache_dir = cache_dir
        self.search_pause = search_pause
        self.log = log
        self.opener = opener or urllib.request.urlopen
        self.sleep = sleep
        self._last_search = 0.0
        self.has_recent: bool | None = None
        self.searches = 0

    # ── plumbing ──────────────────────────────────────────────────────────────────────────

    def _request(self, path: str, data: bytes | None = None, headers: dict[str, str] | None = None) -> Any:
        h = {"User-Agent": USER_AGENT, "Accept": "application/json"}
        h.update(headers or {})
        req = urllib.request.Request(self.base + path, data=data, headers=h, method="POST" if data is not None else "GET")
        return self.opener(req, timeout=TIMEOUT)

    def _json(self, path: str, data: bytes | None = None) -> Any:
        headers = {"Content-Type": "application/json"} if data is not None else None
        with self._request(path, data, headers) as r:
            return json.loads(r.read().decode("utf-8"))

    # ── status ────────────────────────────────────────────────────────────────────────────

    def status(self) -> dict[str, Any]:
        return self._json("/api/status")

    # ── recent ────────────────────────────────────────────────────────────────────────────

    def recent(self, since: int, until: int | None, shelves: list[str] | None = None, limit: int = 100, passages: int = 4) -> dict[str, Any] | None:
        """`/api/recent` for the window, or None when this server has no such route."""
        if self.has_recent is False:
            return None
        q = {"since": since, "limit": limit, "passages": passages}
        if until is not None:
            q["until"] = until
        if shelves:
            q["shelf"] = ",".join(shelves)
        try:
            j = self._json("/api/recent?" + urllib.parse.urlencode(q))
        except urllib.error.HTTPError as e:
            if e.code in (404, 405):
                self.has_recent = False
                self.log("this Observatory has no /api/recent: falling back to the snapshot header and search")
                return None
            raise
        self.has_recent = True
        return j

    @staticmethod
    def sources_from_recent(j: dict[str, Any]) -> list[Source]:
        out = []
        for s in j.get("sources", []):
            out.append(
                Source(
                    title=s["title"],
                    origin=s["origin"],
                    learned_at=int(s["learned_at"]),
                    chunks=int(s.get("chunks", 0)),
                    shelf=s.get("shelf", ""),
                    doc=s.get("doc") or {},
                    passages=[p["text"] for p in s.get("passages", [])],
                )
            )
        return out

    # ── fallback: the snapshot's header ───────────────────────────────────────────────────

    def snapshot_sources(self) -> list[Source]:
        """Every source from the snapshot's JSON header. Reads (and inflates) only as many bytes
        as the header needs, then closes the connection."""
        with self._request("/api/snapshot", headers={"Accept-Encoding": "gzip", "Accept": "application/octet-stream"}) as r:
            gz = (r.headers.get("Content-Encoding") or "").lower() == "gzip"
            header = read_snapshot_header(lambda n: r.read(n), gz)
        return [
            Source(title=s["title"], origin=s["origin"], learned_at=int(s["learned_at"]), chunks=int(s.get("chunks", 0)))
            for s in header.get("sources", [])
            if s.get("origin", "unknown") != "unknown"
        ]

    # ── fallback: passages by search ──────────────────────────────────────────────────────

    def _cache_path(self, key: str) -> str | None:
        if not self.cache_dir:
            return None
        os.makedirs(self.cache_dir, exist_ok=True)
        return os.path.join(self.cache_dir, hashlib.sha256(key.encode()).hexdigest()[:24] + ".json")

    def search(self, q: str) -> dict[str, Any]:
        path = self._cache_path("search:" + q)
        if path and os.path.exists(path):
            with open(path, encoding="utf-8") as f:
                return json.load(f)
        for attempt in range(4):
            wait = self._last_search + self.search_pause - time.monotonic()
            if wait > 0:
                self.sleep(wait)
            self._last_search = time.monotonic()
            try:
                self.searches += 1
                j = self._json("/api/search", json.dumps({"q": q[:300]}).encode())
                break
            except urllib.error.HTTPError as e:
                if e.code == 429 or e.code == 503:
                    retry = int(e.headers.get("Retry-After") or 30)
                    self.log(f"search: HTTP {e.code}, waiting {retry} s")
                    self.sleep(min(retry, 120))
                    continue
                raise
        else:
            raise ApiError("search kept being rate-limited")
        if path:
            with open(path, "w", encoding="utf-8") as f:
                json.dump(j, f)
        return j

    def fill_by_search(self, s: Source) -> None:
        """Passages and doc for `s` from a search for its title: only `s`'s own hits."""
        if s.passages is not None and s.doc:
            return
        j = self.search(s.title)
        if j.get("notice"):  # the crisis notice: nothing to post from
            s.passages, s.doc = [], {}
            return
        hits = [h for h in j.get("hits", []) + j.get("more", []) if h.get("origin") == s.origin]
        s.passages = [h["snippet"] for h in hits if h.get("snippet")]
        s.doc = next((h.get("doc") for h in hits if h.get("doc")), None) or {}


def read_snapshot_header(read: Callable[[int], bytes], gzipped: bool) -> dict[str, Any]:
    """The JSON header of a snapshot body (src/observatory/snapshot.rs: "SGOB", u32 format,
    u32 header_len, header), read through `read(n)` (gzip-inflated when `gzipped`)."""
    inflater = zlib.decompressobj(16 + zlib.MAX_WBITS) if gzipped else None
    buf = b""
    need = 12
    header_len = None
    while True:
        while len(buf) < need:
            chunk = read(65536)
            if not chunk:
                raise ApiError("the snapshot ended before its header")
            buf += inflater.decompress(chunk) if inflater else chunk
        if header_len is None:
            if buf[:4] != b"SGOB":
                raise ApiError("not a snapshot (bad magic)")
            fmt, header_len = struct.unpack("<II", buf[4:12])
            if fmt != 1:
                raise ApiError(f"snapshot format {fmt} is not supported")
            if header_len > 64 * 1024 * 1024:
                raise ApiError("snapshot header is implausibly large")
            need = 12 + header_len
            continue
        return json.loads(buf[12 : 12 + header_len].decode("utf-8"))
