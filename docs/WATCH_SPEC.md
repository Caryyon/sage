# `sage watch`: watched folders, files and URLs (v0.9 contract)

Status: **pre-registered specification** for the v0.9 part of gate 9 ("watched folders + URLs",
docs/V1_PLAN.md). It was written, with its acceptance scenarios (`eval/watch/`), before any
code. The implementation follows this document; where they disagree, the document is fixed in
its own commit with the reason, never quietly.

`sage watch` keeps SAGE's memory in step with folders, single files and web pages: what is
added is learned, what changes is re-learned (the old version replaced), what is deleted is
forgotten, and nothing is re-learned that didn't change. It is a mirror, not an archive.

Words used below:

- **watch**: one entry made by `sage watch add`: a directory, a file or a URL.
- **root**: a directory watch's directory, or a file watch's file (canonical path).
- **pass**: one round of the watcher: every directory/file watch scanned, every due URL
  checked, the changes committed.
- **source**: what the store calls one learned document (`sage sources`): a file's canonical
  path, or a URL.
- **commit**: one save of the knowledge store, i.e. one frame of `knowledge.log`
  (docs/STORE_FORMAT.md). A frame applies completely or not at all.

## 1. Commands

```text
sage watch add <dir|file|url> [--every <dur>] [--exclude <pattern>]... [--on-delete forget|keep] [--json]
sage watch list [--json]
sage watch remove <id|path|url> [--forget] [--json]
sage watch run [--quiet]          # foreground; SIGINT / SIGTERM stop it cleanly
sage watch once [--force] [--json]  # one pass, then exit (cron, systemd timers, launchd)
```

`sage watch` without a subcommand prints help. Durations (`--every`, `[watch] settle`) are
`90s`, `30m`, `6h`, `1d`, fractions allowed (`0.5s`), or a bare number of seconds.

### 1.1 `sage watch add`

- **Never touches the store or the network.** It validates the target and records the watch;
  learning happens in `run` / `once`. It prints
  `Watching <target> as <id> (every <dur>). Run \`sage watch run\` or \`sage watch once\` to learn it.`
  With `--json` it prints the watch object (the shape of one entry of `list --json`, §6.1).
- **Directory or file**: the path (relative to the current directory, `~` expanded) must
  exist and be readable; it is stored as its canonical absolute path (symlinks resolved). A
  file must have a supported extension (§3.1). Refused, with exit code 1:
  - a path that doesn't exist, can't be read, or is neither a directory nor a regular file;
  - `/` and the user's home directory itself (choose the folders you mean);
  - the SAGE data directory, or any path inside it. (A watched directory that *contains* the
    data directory is fine: the data directory is skipped while scanning.)
- **URL**: `http://` or `https://` only (anything else: exit 1). Stored normalised: scheme
  and host lower-cased, default port dropped, an empty path becomes `/`, the fragment
  (`#...`) dropped, the query kept. A URL with credentials (`user:pass@`) is refused.
- `--every`: how often the watch is scanned (directory, file) or checked (URL).
  - directory / file: default **5s**, allowed 1s to 1d;
  - URL: default **6h**, allowed **15m** to 30d. Anything shorter than 15 minutes is refused.
- `--exclude <pattern>` (repeatable; directories only): extra ignore patterns (§3.3).
- `--on-delete forget|keep` (directories and files only; default `forget`): what a deleted
  file does to its memories (§3.5).
- A target that is already watched (same canonical path, same normalised URL) is refused with
  exit 1, naming the existing id. Nested watches (a directory inside another watched
  directory) are allowed (§3.8).
- `--exclude` on a file or URL watch, or `--on-delete` on a URL watch: exit 1.
- Ids are `w1`, `w2`, ... in order of creation and are never reused in a data directory.

### 1.2 `sage watch list`

Reads the watch definitions and state; never touches the network and never takes the store's
write lock. Text: one line per watch (id, kind, target, interval, state, sources, last
checked, last changed, the error if any). `--json`: §6.1. With no watches:
`No watches. Add one with: sage watch add <dir|file|url>` (JSON: `"watches": []`).

### 1.3 `sage watch remove <id|path|url>`

The argument is matched first as an id, then as a URL (normalised), then as a path
(canonical). No match: exit 1. The watch's definition and state are deleted.

- Default: **memories are kept** (they become ordinary learned sources; `sage forget`
  removes them).
- `--forget`: also forget, in one commit, every source the watch manages (§3.8) that no
  remaining watch manages. The watch is removed from `watches.toml` *before* the forget,
  under the store's write lock, so a running watcher can't re-learn what was just forgotten.

### 1.4 `sage watch run`

Runs passes until stopped: each directory/file watch is scanned every `--every`, each URL
when it is due (§4.6). Logs one line per change to stderr (`learned`, `replaced`, `moved`,
`forgot`, `kept`, `error`, with the source); `--quiet` logs errors only. `watches.toml` is
re-read whenever it changes, so `add` / `remove` take effect without a restart.

- **SIGINT / SIGTERM**: stops within 5 s: a commit already in progress is finished, work not
  yet committed is abandoned (the next pass redoes it), the state file is written, locks are
  released, exit code **0**.
- Errors in a pass (a file, a URL, a locked or unreadable store) never stop `run`: they are
  reported (§6) and retried on a later pass.

### 1.5 `sage watch once`

One pass over every watch, then exit. Directory and file watches are always scanned; URL
watches are checked only when due (§4.6), or all of them with `--force` (ignores the schedule
and the failure backoff; robots.txt still applies). `once` waits for files that are still
being written to settle (§3.4), at most 30 s in total; a file still changing after that is
reported (`still changing`) and left for the next pass. `--json`: §6.3.

### 1.6 One watcher at a time

`run` and `once` hold an exclusive lock on `$SAGE_HOME/watch/run.lock` (`flock`) and write
their pid into it. If another `run` or `once` holds it, they wait up to 2 s, then exit with
code **3** and `another sage watch is running (pid N)`, changing nothing. `add`, `list` and
`remove` don't need this lock.

### 1.7 Exit codes

| command | 0 | 1 | 3 |
|---|---|---|---|
| `add`, `remove`, `list` | done | invalid target, duplicate, no match, I/O error | - |
| `once` | the pass ran (problems with single files or URLs are reported, not fatal) | the pass couldn't run: the store is unreadable, the write lock was held by another sage process for more than 30 s (nothing lost; the next pass retries), `watches.toml` unreadable | another watcher is running |
| `run` | stopped by SIGINT / SIGTERM | couldn't start (`watches.toml` unreadable, ...) | another watcher is running |

Usage errors (unknown flags) keep clap's exit code 2.

## 2. Where things live

All in the data directory (`$SAGE_HOME`, default `~/.sage`), created by the first `add`,
files mode 0600:

| file | what | written by |
|---|---|---|
| `watch/watches.toml` | the watch definitions (§6.2): what the user asked for | `add`, `remove` (temp file + rename) |
| `watch/state.json` | per-watch status (§6.1) and a per-file cache: size, mtime, ctime, inode, content hash | `run`, `once` (temp file + rename, after each commit and at the end of a pass) |
| `watch/run.lock` | the one-watcher lock (§1.6); holds the pid | `run`, `once` |

**The knowledge store is the truth about what is learned; `state.json` is only a cache.**
Every decision to learn, replace or forget compares the file (or page) with the store's own
record of that source (its `content_hash`). Deleting `state.json` is always safe: the next
pass re-reads and re-hashes every file once, re-learns nothing that is unchanged, and writes
nothing to the store.

`[watch]` in `config.toml` (optional):

```toml
[watch]
settle = "2s"   # how long a file must be quiet before it is learned or forgotten (0.5s-60s)
```

## 3. Folders and files

### 3.1 What is learned

Exactly what `sage learn -r <dir>` would learn, with the same readers, chunking, embedder and
limits: `.txt .text .md .markdown .html .htm .pdf` (case-insensitive), at most 50 MB, a
text-format file with a NUL byte in its first 8 KiB is binary, paths must be valid UTF-8. The
source key is the canonical path, so `sage sources`, `search`, `ask`, `forget` and MCP see
watched files exactly like learned ones. A store that doesn't exist yet is created with the
default embedder, as `sage learn` would; an existing store keeps its embedder (start a store
with another embedder by running `sage learn --embedder <id>` first). The corrections check
(`[memory] corrections`) runs on each commit as it does after `learn`.

### 3.2 Skipped silently, never learned

Below the root: any file or directory whose name starts with `.` (hidden), and directories
named `.git`, `node_modules` and `target` (`ingest::IGNORED_DIR_NAMES`); files with an
unsupported extension; the SAGE data directory. They are only counted (`ignored` in §6.3).

### 3.3 Ignore patterns: `.sageignore` and `--exclude`

The file `<root>/.sageignore` (only at the root in v0.9) and the watch's `--exclude`
patterns form one list. A line is a pattern; blank lines and lines starting with `#` are
skipped; surrounding whitespace is trimmed. Patterns are matched against the path relative to
the root, with `/` separators, case-sensitively:

- `*` matches any characters except `/`; `?` one character except `/`; `**` (as a whole path
  component: `**/x`, `x/**`, `a/**/b`) any number of directories.
- A pattern ending in `/` matches directories only, and with them everything below.
- A pattern containing a `/` anywhere but at its end is anchored at the root (a leading `/`
  is dropped); otherwise it matches a file or directory name at any depth.
- An excluded directory excludes everything below it.

Changes to `.sageignore` apply on the next pass. **Ignored means not in memory**: a source
under a watched root that is now ignored (by a pattern, or by §3.2, e.g. a hidden file
learned by hand) is forgotten on the next pass, whatever `--on-delete` says. Not in v0.9:
`!` negation, character classes, `.sageignore` files in subdirectories.

### 3.4 Settling: bursts, partial writes, editor saves

A new or changed file is learned only once it has **settled**: the watcher has seen the same
size, mtime, ctime and inode at two moments at least `settle` apart (default 2 s), and its
size and mtime are the same again right after it is read. (`run`: two passes; `once`: after
its scan it waits `settle` and looks again, repeating for files still changing, 30 s in
total.) A file whose content turns out to equal the store's needs no settling: nothing is
learned. So:

- a burst of writes to one file is learned once, with the final content, after the burst;
- a file being written is never learned half-written;
- a temporary file that exists for less than `settle` is never learned;
- an editor's save (write a temp file and rename it over the original; or rename the
  original to a backup, write the new file, delete the backup) results in one replacement of
  the file's memories (§3.5) and nothing learned from the temporary or backup names, as long
  as the file is back within `settle`;
- a file that never stops changing for `settle` (a log written every second) is not learned
  until it does.

A file found **missing** is treated as deleted only if it is still missing `settle` later
(`run`: on a pass at least `settle` after it went missing; `once`: it waits `settle` and looks
again before it ends).

### 3.5 New, changed, deleted, renamed

For one path under a watched root (all changes go through §5):

| on disk | store | what the pass does |
|---|---|---|
| new file, settled | no source | learn it (`added`) |
| content hash equals the store's | source | nothing: no read beyond the hash, no embedding, no store write (`unchanged`) |
| content changed, settled | source | **replace** it: one commit stores the new version's passages and removes all of the old version's (`replaced`). Importance is kept, as `sage learn` keeps it. |
| deleted (confirmed, §3.4) | source | `--on-delete forget` (default): forget it (`forgotten`). `keep`: keep its memories (`kept`), reported once |
| renamed / moved within the watched roots, same content | source at the old path | **move**: one commit that removes the old source and learns the new path (`moved`, with `from`). The new path waits for the old path's deletion to be confirmed, so the two never exist side by side (one exception: if the move leaves the old watched folder empty, the empty-root guard in §3.7 puts that watch in error and forgets nothing, so both paths stay until the old folder has an entry again) |
| renamed and changed in the same pass | source at the old path | a deletion plus a new file |
| moved out of every watched root / in from outside | | a deletion / a new file |
| became empty, binary, too large, or has no text | source | forget the old version (the file no longer holds text SAGE can learn) and report the reason (problem kind `skipped`) |
| unreadable (permissions, I/O), or can't be decoded / parsed | source | **keep** the old version, report it (problem kind `error`); retried every pass |
| unreadable, unparsable, empty, binary, too large | no source | not learned, reported (problem); retried when the file changes (errors: every pass) |

Why deleted files are forgotten by default: a watch is a mirror, and a deleted note that
keeps answering questions is wrong in a way nobody notices. A mirror is only dangerous when a
whole tree *seems* to vanish (an unmounted drive, a failing mount, a permissions change on
the root), so that case never forgets anything (§3.7). `--on-delete keep` is for archives:
folders where files are moved away but should stay in memory.

`sage forget` on a watched file is undone by the next pass (the file is still there): to drop
a file for good, ignore it (§3.3) or remove the watch.

### 3.6 Symlinks

- Symlinked **directories** below the root are never followed (no loops, no escaping).
- Symlinked **files** are followed only if their canonical target lies inside the canonical
  root and is not ignored (§3.2, §3.3) as a path relative to the root; the source key is the
  canonical target, so a link and its target are one source. A link whose target is outside
  the root, or a broken link, is not learned and is reported (kind `skipped`).
- The root itself may be given through a symlink: `add` stores the canonical directory.

### 3.7 The root itself

Each pass resolves the watch's target again. If the root

- doesn't exist, can't be read, is no longer a directory (a file watch: no longer a regular
  file, or its parent directory is gone),
- now resolves to a different canonical path (replaced by a symlink to somewhere else), or
- is a directory that is **completely empty** (no entries at all: what a mount point looks
  like when its drive isn't mounted),

the watch is in error (`state: "error"`, the reason in `error`), **nothing is learned or
forgotten for it**, and every memory it manages is kept. It is retried every pass and recovers
on its own; files unchanged meanwhile are not re-learned. A root deleted and re-created at the
same path is the same root (a normal pass follows). A file watch whose file is deleted while
its parent directory exists is a deletion (§3.5); the watch stays and learns the file again
if it comes back.

A subdirectory that can't be listed (permissions) is reported (problem kind `error`) and
everything learned below it is kept.

### 3.8 Overlapping watches and who manages a source

A directory watch **manages** every source whose path lies inside its root; a file watch
manages its file; a URL watch its URL. Nested and overlapping watches are allowed. For a path
managed by several watches:

- it is learned if at least one of them includes it (exists, settled, not ignored by that
  watch's rules) — learned once, one source;
- a confirmed deletion forgets it only if none of them has `--on-delete keep` and none of
  them is in a root error (§3.7);
- it is forgotten as ignored only if every one of them ignores it.

Sources that no watch manages (other files, notes, other URLs) are never touched.

### 3.9 Scale

- Change detection is a scan (§8: no OS notifications in v0.9). A file whose size, mtime,
  ctime and inode match the state cache, and whose cached hash equals the store's, is not
  opened. A pass that finds nothing to change reads no file contents and writes nothing.
- 10,000 files: the first pass commits in batches; a pass with nothing changed takes well
  under a second with a release build on an SSD (the acceptance bound is generous).
- The watcher holds the store's write lock only while committing a batch (at most 200 files
  or 15 s of work), never while scanning or waiting, so a `sage learn` or `remember` at the
  same time waits at most about that long (the CLI waits up to 30 s).

## 4. URLs

### 4.1 Network rule

**No network at all unless a URL watch is configured.** `add`, `list`, `remove`, and `run` /
`once` with only directory and file watches open no network connection of any kind (no DNS,
no HTTP client). With URL watches, the watcher connects only to the hosts of those URLs, only
when a check is due (or `--force`), and only for `robots.txt` and the URL itself (plus
same-host redirects, §4.4). Requests honour `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` /
`NO_PROXY` like every SAGE download. User-Agent: `sage/<version> (+https://github.com/Caryyon/sage)`.

### 4.2 robots.txt

Before checking a URL, the watcher reads `<scheme>://<host>[:port]/robots.txt` (cached in the
state for 24 h; `--force` doesn't bypass the cache), following RFC 9309: the group whose
`User-agent` matches the token `sage` (case-insensitive) if there is one, else the `*` group;
`Allow` / `Disallow` path prefixes with `*` and `$`; the longest match wins, `Allow` on a tie.
A 2xx is parsed (first 500 KiB); a 4xx means everything is allowed; a 5xx or a network
failure means the check fails this time (a failure, §4.6). A disallowed URL is not fetched:
the watch is in error (`disallowed by robots.txt`) and keeps what it learned before.

### 4.3 Fetching

- `GET` with `If-None-Match` (the stored `ETag`) and `If-Modified-Since` (the stored
  `Last-Modified`) when known. **304** means unchanged: nothing is fetched or learned,
  `last_checked` is updated.
- Size cap: **10 MiB** of body (10,485,760 bytes), enforced while streaming (a
  `Content-Length` above it is refused before reading the body). Larger: a failure
  (`larger than 10 MiB`), nothing learned.
- Timeouts: 15 s to connect, 60 s for the whole response.
- Statuses other than 200 and 304 are failures (`HTTP 404`, ...). `429` and `503` honour
  `Retry-After` (§4.6).
- Content types, by the `Content-Type` media type (parameters other than `charset` ignored):

  | media type | read as |
  |---|---|
  | `text/html`, `application/xhtml+xml` | HTML (exactly as an `.html` file: navigation, banners, footers, scripts removed) |
  | `text/markdown`, `text/x-markdown` | Markdown |
  | `text/plain` | text (Markdown if the URL path ends in `.md` / `.markdown`) |
  | `application/pdf` | PDF (same reader and limits as `.pdf` files) |
  | missing | by the URL path's extension, as for files; none: unsupported |
  | anything else | a failure: `unsupported content type <type>` |

  The `charset` parameter is honoured; otherwise as for files (HTML `<meta charset>`, UTF-8,
  BOM detection).

### 4.4 Redirects

At most **5** redirects. Each target must be `http`/`https`, on the **same host** as the
watched URL (exact host match after normalisation; `127.0.0.1` and `localhost` are different
hosts) and the **same port** — except that `http://host` → `https://host` on the default
ports is allowed. `https` → `http` is refused. A refused target is **never requested**: the
check fails with `redirected to another host (<host:port>); watch that URL instead` (or the
matching reason). Too many redirects: `too many redirects`. What is learned is stored under
the **watched URL** (the source key), not the final one.

### 4.5 Change detection and replacement

A page is re-learned only if its **extracted text** changed: the SHA-256 of what learning
would store (the title, then each section's heading path and text, in order) is the URL
source's `content_hash`. Markup, attributes, comments, whitespace, scripts, styles and
whatever HTML reading drops (navigation, banners, footers, hidden elements) don't count, so a
page whose only change is a timestamp in its footer or a script is not re-learned and the
store is not written. A 200 with unchanged text updates only the stored `ETag` /
`Last-Modified` and `last_checked`. A changed page is replaced exactly like a file (§3.5:
one commit, never both versions, never neither). The source's title is the page title, else
the URL; its format is `html`, `markdown`, `text` or `pdf`. Because the hash is in the store,
a restart or a lost `state.json` doesn't re-learn an unchanged page.

### 4.6 Schedule, failures and backoff

- A URL is due when `now >= next_check`. A new watch is due at once.
- After a success (200 or 304): `failures = 0`, `next_check = last_checked + every`.
- After a failure (network error, timeout, status, size, content type, redirect, robots):
  the watch keeps everything it learned before (a URL is never forgotten by the watcher in
  v0.9), `failures += 1`, `error` is set, and
  `next_check = last_checked + every × 2^min(failures, 5)`, at most 7 days later; a
  `Retry-After` that is later wins (still capped at 7 days).
- `once --force` checks every URL now, whatever `next_check` says.

## 5. Consistency: commits, crashes, readers, locks

- **One change, one record.** Learning a new version of a source is a single `Upsert` record
  (it replaces any earlier version); a move is an `Upsert` and a `Remove` in the same commit;
  a forget is a `Remove`. The watcher never removes a source and learns its new version in two
  different commits.
- Hence, **after a crash at any moment (kill -9, power loss)** every source is entirely its old
  version or entirely its new one: never both versions in search results, never neither (a
  file that existed before and after keeps memories), and never twice (sources are keyed by
  path / URL). The next pass after a restart compares every file and page with the store and
  finishes the work: no duplicates, nothing missed, nothing unchanged re-embedded.
- A batch is committed with the store's write lock held, after reading the store's latest
  state (`refresh`), and re-reading `watches.toml`: changes for a watch removed meanwhile are
  dropped.
- **Another process holding the write lock** (`sage learn`, `remember`, `forget`, `compact`,
  the MCP server, another tool): `run` never blocks on it — the pass's changes wait, every
  watch with changes waiting shows `state: "error"` and
  `error: "waiting for the knowledge store's write lock"` until they are committed, and the
  next pass retries. `once` waits up to 30 s, then exits 1 with nothing lost.
- **Readers in other processes** (`sage ask`, `search`, `sources`, `sage mcp`, `sage chat`)
  see each commit as soon as it is made: the CLI reads the store per command, the MCP server
  re-reads it before each call when it changed. A change on disk is visible to them within
  `every + settle` plus the time to embed it.
- An unreadable or damaged store is never replaced: `once` exits 1; `run` reports it and
  retries every pass.

## 6. Visibility

### 6.1 `sage watch list --json`

```json
{
  "watcher": { "running": true, "pid": 4242 },
  "watches": [
    {
      "id": "w1",
      "kind": "dir",
      "target": "/home/me/notes",
      "every_secs": 5,
      "on_delete": "forget",
      "exclude": ["drafts/"],
      "added_at": 1796750000,
      "state": "ok",
      "error": null,
      "last_checked": 1796750105,
      "last_changed": 1796750050,
      "next_check": 1796750110,
      "sources": 12,
      "totals": { "added": 12, "replaced": 3, "moved": 1, "forgotten": 2 },
      "problems": [
        { "path": "/home/me/notes/scan.pdf", "kind": "skipped", "reason": "the PDF has no text layer" }
      ],
      "problems_total": 1,
      "http": null
    },
    {
      "id": "w2",
      "kind": "url",
      "target": "https://example.org/docs/",
      "every_secs": 21600,
      "on_delete": null,
      "exclude": [],
      "added_at": 1796750000,
      "state": "error",
      "error": "HTTP 503",
      "last_checked": 1796750100,
      "last_changed": 1796700000,
      "next_check": 1796793300,
      "sources": 1,
      "totals": { "added": 1, "replaced": 0, "moved": 0, "forgotten": 0 },
      "problems": [],
      "problems_total": 0,
      "http": {
        "status": 503,
        "etag": "\"abc123\"",
        "last_modified": "Mon, 07 Dec 2026 10:00:00 GMT",
        "content_type": "text/html",
        "failures": 1,
        "robots": "allowed"
      }
    }
  ]
}
```

- Times are Unix seconds; `null` before the first pass / check / change.
- `kind`: `dir`, `file` or `url`. `target`: canonical path or normalised URL.
- `state`: `new` (never checked), `ok`, or `error` (then `error` says why: a root problem
  (§3.7), a URL failure, a store problem; the latest one).
- `last_checked`: the end of the last pass that scanned it / the last check.
  `last_changed`: the last commit that changed a source it manages. `next_check`: when it is
  next scanned or due (URLs: §4.6).
- `sources`: sources it manages that are in the store, as of its last pass.
- `totals`: changes it has committed since it was added (`added`, `replaced`, `moved`,
  `forgotten`); informational (a crash between a commit and the state write can undercount).
- `problems`: files that are not learned or not current, as of the last pass, at most 100
  (`problems_total` has the count): `kind` `skipped` (by policy: binary, too large, no text,
  symlink outside the root, broken symlink, still changing) or `error` (unreadable, parse
  error, unlistable directory). Unsupported, hidden and ignored files are not problems.
- `http` (URL watches only, else `null`): last HTTP `status`, stored `etag` and
  `last_modified`, `content_type`, consecutive `failures`, `robots`: `allowed`,
  `disallowed` or `unknown`.
- `watcher.running`: whether a `run` or `once` holds `watch/run.lock`; `pid` its pid.

### 6.2 `watch/watches.toml`

Human-readable; hand edits are read on the next pass (a file that doesn't parse: `once` / `run`
exit 1 at start, a running watcher keeps the last good version and reports the error).

```toml
# Written by `sage watch add` / `sage watch remove`.
next_id = 3

[[watch]]
id = "w1"
kind = "dir"
target = "/home/me/notes"
every = "5s"
on_delete = "forget"
exclude = ["drafts/"]
added_at = 1796750000

[[watch]]
id = "w2"
kind = "url"
target = "https://example.org/docs/"
every = "6h"
added_at = 1796750000
```

### 6.3 `sage watch once --json`

```json
{
  "watches": 2, "urls_checked": 1,
  "added": 1, "replaced": 1, "moved": 0, "forgotten": 1, "kept": 0,
  "unchanged": 10, "skipped": 0, "errors": 0, "ignored": 4,
  "changes": [
    { "watch": "w1", "action": "added", "source": "/home/me/notes/new.md" },
    { "watch": "w1", "action": "moved", "source": "/home/me/notes/b.md", "from": "/home/me/notes/a.md" },
    { "watch": "w1", "action": "forgotten", "source": "/home/me/notes/old.md" },
    { "watch": "w2", "action": "replaced", "source": "https://example.org/docs/" }
  ],
  "elapsed_ms": 2140
}
```

`action` is one of `added`, `replaced`, `moved` (with `from`), `forgotten`, `kept` (a
deletion kept by `--on-delete keep`, or a file kept because it can't be read, with `reason`),
`skipped` and `error` (with `reason`). Unchanged files are only counted. Without `--json`,
`once` prints the same as one line per change and a summary line.

### 6.4 `sage status`

Text: `Watches: 2 (1 with an error); watcher running (pid 4242)`, or `Watches: none`.
`sage status --json` gains `"watch": { "watches": 2, "errors": 1, "running": true, "pid": 4242 }`.

## 7. Running it as a service

The watcher is an ordinary foreground process; let the system start and restart it.

**Linux, systemd user service** — `~/.config/systemd/user/sage-watch.service`:

```ini
[Unit]
Description=SAGE: keep memory in step with watched folders and URLs

[Service]
ExecStart=%h/.local/bin/sage watch run
Restart=on-failure
RestartSec=30
Nice=10
IOSchedulingClass=idle

[Install]
WantedBy=default.target
```

```sh
systemctl --user daemon-reload
systemctl --user enable --now sage-watch.service
journalctl --user -u sage-watch -f      # its log
loginctl enable-linger "$USER"          # optional: keep running while logged out
```

Or a timer instead of a daemon: a `sage-watch.service` with `Type=oneshot` and
`ExecStart=%h/.local/bin/sage watch once`, plus a `sage-watch.timer` with
`OnUnitActiveSec=10min`. (With cron: `*/10 * * * * $HOME/.local/bin/sage watch once`.)

**macOS, launchd agent** — `~/Library/LaunchAgents/ai.whatssage.watch.plist` (launchd
expands neither `~` nor `$HOME`: write absolute paths):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>ai.whatssage.watch</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Users/YOU/.local/bin/sage</string>
    <string>watch</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Background</string>
  <key>StandardErrorPath</key><string>/Users/YOU/Library/Logs/sage-watch.log</string>
</dict>
</plist>
```

```sh
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/ai.whatssage.watch.plist
launchctl kickstart -k gui/$(id -u)/ai.whatssage.watch     # restart
launchctl bootout gui/$(id -u)/ai.whatssage.watch          # stop and unload
```

Watching `~/Documents`, `~/Desktop` or `~/Downloads` from launchd needs the binary to be
allowed in System Settings → Privacy & Security → Files and Folders (or Full Disk Access);
otherwise the root is unreadable and the watch reports it (§3.7).

**Windows**: run SAGE in WSL (docs: "Windows via WSL"). `sage watch run` works there as on
Linux, including on Windows folders under `/mnt/c/...` (scanning works where file-change
notifications don't, though such folders are slower to scan). Start it from a WSL systemd
user service (WSL with `systemd=true`) or the Windows Task Scheduler
(`wsl.exe -d <distro> -- ~/.local/bin/sage watch run`). Native Windows: not in v0.9.

## 8. Not in v0.9

- OS file-change notifications (inotify, FSEvents): v0.9 scans. Fine for ~10k files per
  watch; notifications may later wake a pass sooner, never replace the scan.
- Native Windows (WSL only); `sage watch install-service` (the unit and plist above are
  written by hand).
- `.sageignore` in subdirectories, `!` negation, character classes.
- URLs: crawling links, sitemaps, RSS/Atom, JavaScript-rendered pages, authentication
  (cookies, headers, credentials), `Crawl-delay`; forgetting a page that disappears (404/410:
  the watch reports it and keeps the memories; `sage watch remove --forget` drops them).
- Learning a file that never stops changing (§3.4).
- MCP tools to add or list watches; per-watch embedder or importance.

## 9. Implementation notes (not part of the contract)

- New module `src/watch/` (definitions, state, scan, settle, ignore patterns, URL fetch and
  robots.txt) and `Commands::Watch` in `src/bin/sage.rs`. The app needs one new write
  path: commit a batch of prepared changes (`Upsert` of an already chunked and embedded
  document, `Remove`) in one save, under the write lock, after `refresh` — `Sage::learn`
  holds the lock while embedding and has no move. URL pages need `ingest` to read bytes with a
  given format (today `parse_bytes` is private).
- Ignore patterns: the `glob` crate (already in `Cargo.lock`) or a few dozen lines. HTTP:
  `reqwest::blocking` with a custom redirect policy, created only when a URL check runs.
  Signals: the `ctrlc` dependency (with its `termination` feature for SIGTERM) or
  `signal-hook` (already in the lock file). No new crate is required; any new one must keep
  `cargo deny check` clean and build on Linux and macOS.
- The v0.6 research binary `src/bin/sage_watch.rs` (an `~/.sage/inbox` poller that embeds with
  Ollama into the v0.6 HDC store; `research` feature only) is unrelated; remove it with this
  feature so the names don't collide.

## 10. Acceptance

`eval/watch/ACCEPTANCE.md` lists the public scenarios; `eval/watch/run_acceptance.py --bin
<sage-cli>` runs them black-box (python3 stdlib only), each in its own sandbox data directory,
with its own HTTP server on 127.0.0.1 for the URL scenarios. A held-out set of further
scenarios, kept outside the repository and run once at the end, tests this same contract and
nothing beyond it.
