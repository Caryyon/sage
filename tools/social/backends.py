"""Where posts go: Bluesky (AT Protocol) and Mastodon. Each backend posts a thread (a root and
replies) and returns the id of every post it made. Credentials come from the environment
only; nothing here runs unless the poster is started with `--live`.

Bluesky: `com.atproto.server.createSession` with the handle and an APP PASSWORD (never the
account password), then `com.atproto.repo.createRecord` of `app.bsky.feed.post` records, with
link facets and an external link card; replies carry `reply.root` / `reply.parent`.

Mastodon: `POST /api/v1/statuses` with a bearer access token (scope `write:statuses`), an
`Idempotency-Key` per post, the root `public` and replies `unlisted` (a thread doesn't flood the
local timeline).
"""

from __future__ import annotations

import datetime as dt
import hashlib
import json
import os
import urllib.parse
import urllib.request
from typing import Any, Callable

from compose import Post
from observatory import USER_AGENT

TIMEOUT = 30


def _https(url: str, var: str) -> str:
    """Credentials only ever go over https."""
    if not urllib.parse.urlsplit(url).scheme == "https" or not urllib.parse.urlsplit(url).hostname:
        raise ValueError(f"{var} must be an https:// URL")
    return url


def _http(opener: Callable[..., Any], url: str, body: bytes, headers: dict[str, str]) -> dict[str, Any]:
    h = {"User-Agent": USER_AGENT, "Accept": "application/json"}
    h.update(headers)
    req = urllib.request.Request(url, data=body, headers=h, method="POST")
    with opener(req, timeout=TIMEOUT) as r:
        return json.loads(r.read().decode("utf-8"))


class Bluesky:
    name = "bluesky"

    def __init__(self, handle: str, app_password: str, pds: str = "https://bsky.social", opener: Callable[..., Any] | None = None,
                 clock: Callable[[], dt.datetime] = lambda: dt.datetime.now(dt.timezone.utc)) -> None:
        self.handle, self.app_password, self.pds = handle, app_password, pds.rstrip("/")
        self.opener = opener or urllib.request.urlopen
        self.clock = clock
        self._session: dict[str, Any] | None = None

    @classmethod
    def from_env(cls, env: dict[str, str] = os.environ) -> "Bluesky | None":  # type: ignore[assignment]
        h, p = env.get("SAGE_SOCIAL_BSKY_HANDLE"), env.get("SAGE_SOCIAL_BSKY_APP_PASSWORD")
        if not h or not p:
            return None
        return cls(h, p, _https(env.get("SAGE_SOCIAL_BSKY_PDS") or "https://bsky.social", "SAGE_SOCIAL_BSKY_PDS"))

    def __repr__(self) -> str:  # never the app password or the session's tokens
        return f"Bluesky(handle={self.handle!r}, pds={self.pds!r})"

    def _xrpc(self, method: str, payload: dict[str, Any], auth: bool = True) -> dict[str, Any]:
        headers = {"Content-Type": "application/json"}
        if auth:
            headers["Authorization"] = "Bearer " + self.session()["accessJwt"]
        return _http(self.opener, f"{self.pds}/xrpc/{method}", json.dumps(payload).encode(), headers)

    def session(self) -> dict[str, Any]:
        if self._session is None:
            self._session = self._xrpc("com.atproto.server.createSession", {"identifier": self.handle, "password": self.app_password}, auth=False)
        return self._session

    def post_thread(self, posts: list[Post], on_post: Callable[[int, str], None] = lambda i, ref: None, key: str = "") -> list[str]:
        """Post `posts` as a thread; `on_post(i, uri)` after each one (so a failure midway is
        recorded and never re-posted). Returns the `at://` URIs."""
        did = self.session()["did"]
        uris: list[str] = []
        root = parent = None
        for i, p in enumerate(posts):
            reply = {"root": root, "parent": parent} if root else None
            rec = p.bluesky_record(self.clock(), reply)
            r = self._xrpc("com.atproto.repo.createRecord", {"repo": did, "collection": "app.bsky.feed.post", "record": rec})
            ref = {"uri": r["uri"], "cid": r["cid"]}
            root = root or ref
            parent = ref
            uris.append(r["uri"])
            on_post(i, r["uri"])
        return uris


class Mastodon:
    name = "mastodon"

    def __init__(self, base: str, token: str, opener: Callable[..., Any] | None = None) -> None:
        self.base, self.token = base.rstrip("/"), token
        self.opener = opener or urllib.request.urlopen

    @classmethod
    def from_env(cls, env: dict[str, str] = os.environ) -> "Mastodon | None":  # type: ignore[assignment]
        b, t = env.get("SAGE_SOCIAL_MASTODON_BASE"), env.get("SAGE_SOCIAL_MASTODON_TOKEN")
        if not b or not t:
            return None
        return cls(_https(b, "SAGE_SOCIAL_MASTODON_BASE"), t)

    def __repr__(self) -> str:  # never the token
        return f"Mastodon(base={self.base!r})"

    def post_thread(self, posts: list[Post], on_post: Callable[[int, str], None] = lambda i, ref: None, key: str = "") -> list[str]:
        ids: list[str] = []
        parent = None
        for i, p in enumerate(posts):
            form = {"status": p.mastodon(), "visibility": "public" if parent is None else "unlisted", "language": "en"}
            if parent:
                form["in_reply_to_id"] = parent
            idem = hashlib.sha256(f"{key}#{i}#{form['status']}".encode()).hexdigest()
            r = _http(
                self.opener,
                f"{self.base}/api/v1/statuses",
                urllib.parse.urlencode(form).encode(),
                {"Authorization": "Bearer " + self.token, "Content-Type": "application/x-www-form-urlencoded", "Idempotency-Key": idem},
            )
            parent = str(r["id"])
            ids.append(parent)
            on_post(i, parent)
        return ids
