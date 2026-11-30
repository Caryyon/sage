# The SAGE Observatory

`sage observe` serves a public, live 3D view of a SAGE brain learning: every point is one
memory (a passage of a book), coloured by book, and you can watch new memories arrive, see
recalls light up, and ask the brain a question. It is meant to run at
`https://whatssage.ai/live`.

It is built with the cargo feature `observatory` (off by default):

```bash
cargo build --release --features observatory            # or bundled-models,observatory for releases
sage observe --data-dir /srv/sage-observatory --seed-corpus ~/books
open http://127.0.0.1:8090/live/
```

## The rules it keeps

- **A dedicated public brain.** It learns only public-domain books from Project Gutenberg:
  a reading list compiled into the binary ([`data/observatory/feed.txt`](../data/observatory/feed.txt),
  175 well-known works, US public domain), one book every `--feed-interval`. Nothing else.
- **Never your memories, not even by accident.** `--data-dir` is required, and `sage observe`
  refuses (before serving anything) a directory that is SAGE's own data directory
  (`SAGE_HOME`, and `~/.sage` whatever `SAGE_HOME` says), contains it or is inside it, that holds v0.6 SAGE
  data, or whose `knowledge.bin` holds a single source that didn't come from the public
  feed. "From the feed" means: the source is `<data dir>/public/gutenberg/pg<id>.txt` **and**
  `observatory.provenance.json` records that book with the same SHA-256 the store has for it.
  A store built with `sage learn` has no provenance file, so it is refused. Local books
  (`--seed-corpus`, `--feed DIR`) are accepted only as `pg<id>.txt` files that are real Project
  Gutenberg texts (with the `*** START OF THE PROJECT GUTENBERG EBOOK` line) or books on the
  reading list; a folder of your own documents yields nothing.
- **Read-only for visitors.** The only POST is a rate-limited search. No LLM anywhere (the
  answer is extractive, `answer::answer` without an engine), whatever `config.toml` says. No
  write endpoints.
- **Questions stay private.** A search is answered to the person who asked; other viewers get
  a `recall` event with the hit ids and the overall confidence, never the text. Questions and
  client addresses are not logged or stored.
- **Honest labelling.** Positions are a 3D projection of meaning (PCA), not the Memory Cube;
  the page says so in its caption and in "About this view".

## Options

| flag | default | |
|---|---|---|
| `--data-dir DIR` | (required) | the Observatory's own data directory |
| `--bind ADDR` | `127.0.0.1:8090` | port `0` picks one; the first stdout line is `SAGE Observatory listening on http://ADDR/live/`. The container image listens on `0.0.0.0:8090` |
| `--base-path PATH` | `/live` | prefix of every route (`/` for the root) |
| `--feed DIR_OR_LIST` | built-in list | a reading list file (`id \| title \| author` lines), or a directory of `pg<id>.txt` books |
| `--feed-interval D` | `2h` | `90s`, `30m`, `2h`, `1d` |
| `--seed-corpus DIR` | none | `pg<id>.txt` books learned first when the store is empty |
| `--bootstrap N` | `20` | with an empty store and no seed corpus: the first N feed books, fetched back to back (10 s apart, at most one interval) |
| `--embedder ID` | SAGE's default | embedder of a new store (`hash:v1` for tests) |
| `--search-rate N` | `6` | searches per minute per visitor |
| `--no-rerank` | | don't rerank (and don't download the reranker) |
| `--healthcheck` | | GET `<bind><base>/healthz` and exit 0/1 (container health checks) |

A flag given twice takes its last value (the image's entrypoint puts its defaults first).

## The data directory

```
<data-dir>/
  knowledge.bin                   the store (written through sage::app::Sage, locked, atomic)
  observatory.layout.json         the PCA basis (next to the store, so positions survive restarts)
  observatory.provenance.json     where every book came from: id, origin (seed/feed/feed-dir), URL, SHA-256
  observatory.state.json          feed progress: next download time, failures by kind and their backoff, seeded
  public/gutenberg/pg<id>.txt     every book exactly as learned (the store's source ids)
```

## The learner

1. **Seed.** With an empty store, the `pg<id>.txt` books of `--seed-corpus` are learned one at a
   time; without a seed corpus, the first `--bootstrap` books of the reading list are downloaded
   back to back, 10 s apart (that is what the Docker image does on its first start unless it
   was built with seed books: the first 20 entries are the 20-book evaluation corpus). An
   interrupted seed or bootstrap is finished on the next start.
2. **Feed.** Then the next book every `--feed-interval`, at most one download per interval, from
   `https://www.gutenberg.org/cache/epub/<id>/pg<id>.txt` with the generic User-Agent
   `SAGE-observatory/0.7 (+https://whatssage.ai/live)`.
3. **Failures.** A failed book is skipped and retried after 2, 4, 8, … intervals, never more
   than 24 h (unless the interval itself is longer). What happens next depends on why it failed:
   - *Not the book's fault* (a network error, a timeout, HTTP 429 or 5xx, an HTML error page
     such as Gutenberg's maintenance page instead of the book, a local disk error): retried
     like that forever; it never counts toward giving up. While downloads keep failing the
     interval stretches too (2×, then 4×, at most 24 h), and a bootstrap stops fetching back
     to back after two failures in a row.
   - *The book's fault* (it downloaded but is no usable book, e.g. not a Gutenberg text or too
     large, or learning it failed): given up after 6 of these.
   - *HTTP 404 or 410*: given up at once.

   The next attempt and every book's backoff are kept in `observatory.state.json`, so a restart
   (a crash-looping container, a redeploy) waits for them, empty store or not: it never starts
   the bootstrap over.
4. **Resume.** Books already in the store are skipped; a book downloaded but not learned (the
   process stopped mid-book) is learned from its file without downloading it again. Stopping
   the server abandons the book being learned (it isn't saved; saves are atomic).

Every book goes through `Sage::learn` with a `ProgressSink` (`LearnOptions::on_progress`):
`FileStarted`, then one `Embedded` per embedding batch of 64 passages with the vectors and the
chunk ids they get when stored, then `FileFinished`. Each batch becomes a `learn` event with the
new points' positions, so the view fills in as the book is read, and the memories count (in
`status` and in each `learn` event) goes up batch by batch rather than when the book is saved.

## Placement: `MapLayout`

```rust
pub trait MapLayout: Send + Sync {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn position(&self, chunk_id: u64) -> Option<[f32; 3]>;   // in [0, 1]³
    fn place(&self, embedding: &[f32]) -> Option<[f32; 3]>;  // for memories not stored yet
    fn sync(&mut self, store: &KnowledgeStore) -> SyncOutcome;
    fn generation(&self) -> u64;                             // bumps when everything moved
}
```

Today's implementation is `PcaLayout` (`src/observatory/layout.rs`): the top three principal
components of the store's normalised embeddings (power iteration with deflation on the
covariance matrix, or on the Gram matrix when there are fewer passages than dimensions; at most
50,000 rows in a fit; summed in fixed blocks, so a fit is deterministic), each axis then
rank-normalised into [0, 1] through a 1,025-point quantile table so points fill the cube. The
basis is fitted once and persisted; new passages are placed with it, so existing points never
move. It is refitted only when the store's embedder changes (`sage reindex`) or the store has
grown by more than 50% since the fit; viewers then get a `layout` event and the points glide to
their new places. The Memory Cube's learned placement can replace it behind the same trait.

## HTTP

Everything is under `--base-path` (`/live` below). Nothing else exists: other paths are 404,
other methods 405.

| route | |
|---|---|
| `GET /live`, `GET /live/` | the page (compiled in; `Cache-Control: no-cache`); it preloads its modules (`modulepreload`) and the snapshot, so they load in parallel |
| `GET /live/assets/{app.js, view.js, style.css, favicon.svg, three.module.min.js, three.core.min.js, OrbitControls.js, LICENSE-three.txt}` | compiled in; `max-age=300` |
| `GET /live/api/snapshot` | every point, binary (below); `Cache-Control: public, max-age=30`, ETag; `?g=<generation>` busts caches |
| `GET /live/api/events` | Server-Sent Events (below) |
| `POST /live/api/search` | `{"q": "..."}` → answer + hits |
| `GET /live/healthz` | `ok` |

The page, assets and snapshot are served gzipped to clients that accept it (`Vary:
Accept-Encoding`), compressed once per generation.

### Snapshot format (version 1, little-endian)

```
"SGOB" | u32 format=1 | u32 header_len | header JSON | 0–3 zero bytes (align 4)
u32 n | n × (f32 x, f32 y, f32 z) | n × u16 source index | n × u8 flags
```

15 bytes per point, positions 4-byte aligned (a `Float32Array` view works). The header:
`format`, `generation`, `layout {name, description, generation}`, `sources [{title, color,
learned_at, chunks, origin: "gutenberg:<id>"}]` (never a server path), `stats {memories,
sources, embedder, dim, updated_at}`, `ids` (point `i`'s chunk id, as runs `[first, count]`),
`points`, `generated_at`, `version`. Flags: 1 = learned in the last 24 h, 2 = novel when
learned (novelty ≥ 0.35), 4 = first passage of its section.

### Events (schema 1)

| event | data |
|---|---|
| `learn` | `{phase: start\|batch\|done\|failed, source: {index, title, color, origin}, ids, positions: [x0,y0,z0,…], done, total, memories, at}`; `memories` counts the book's passages so far (`failed`: without them) |
| `recall` | `{hits: [chunk ids], confidence: none\|low\|medium\|high, at}`: never the question |
| `status` | `{schema, memories, sources, generation, layout, learning: {title, origin, done, total, started_at}?, last_learned: {title, origin, chunks, at}?, next_feed_at?, feed_remaining, viewers, uptime_s, version, at}`, on connect and every 15 s |
| `layout` | `{generation, reason: refit\|resync, at}`: re-fetch the snapshot (`resync`: this viewer fell behind) |
| `dream` | `{kind, links: [{a, b, strength}], at}`: reserved for Memory Cube consolidation; not emitted yet |

### Search

`POST /live/api/search` with `Content-Type: application/json` and exactly `{"q": "..."}` (1–300
characters, control characters dropped; body ≤ 4 KB). Response:

```json
{"answer": {"text": "...", "mode": "extractive|abstained", "citations": [{"n": 1, "id": 123, "label": "Title › Chapter"}]},
 "confidence": "high",
 "hits": [{"id": 123, "also": [456], "title": "...", "heading": "...", "label": "Title › Chapter", "snippet": "...",
           "relevance": "high", "score": 0.83, "source": 4, "origin": "gutenberg:84", "position": [x, y, z]}],
 "elapsed_ms": 42}
```

A passage is listed once: hits whose snippets read the same (case, punctuation and "…" aside)
or mostly the same (≥ 60% of the shorter one's word 3-shingles; neighbouring chunks share a
sentence, and a question about it shows that sentence in both), or whose passages are
near-identical (word 3-shingles, Jaccard ≥ 0.8; the same passage in two editions), are folded
into the best of them, their ids in `also`. The page lights up every point (`id` and `also`),
and the `recall` event names them all.

Rate limit: a token bucket per client (`--search-rate`, default 6 a minute), keyed on
`CF-Connecting-IP` when it holds a valid address, else the TCP peer; IPv6 per /64. Plus 240 a
minute for everybody together, and at most 2 searches running at once (others wait up to 8 s,
then 503). Over the limit: `429` with `Retry-After`. Errors: `400` (bad JSON, unknown fields,
empty or too long), `413` (body), `415` (not JSON).

## Security

- Every response: `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src
  'self'; img-src 'self'; connect-src 'self'; font-src 'self'; manifest-src 'self'; base-uri
  'none'; form-action 'none'; frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`,
  `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cross-Origin-Opener-Policy` and
  `Cross-Origin-Resource-Policy: same-origin`, a restrictive `Permissions-Policy`, HSTS.
- No inline script or style, no CDN, no tracker, no cookie. three.js r180 is vendored under
  its MIT licence (`static/observatory/vendor/`; `OrbitControls.js` imports
  `./three.module.min.js` instead of the bare `three`, since an import map would be an inline
  script).
- Server data never reaches the page as HTML (`textContent` only); titles and snippets are the
  only text from the store, and no server path is ever sent.
- Searches use a read-only `Sage` with `[llm] provider = "none"`, record nothing (no access
  log), and only the learner writes, through `Sage::learn` restricted to `public/gutenberg/`.
- Event streams: at most 2,000 at once, 20 per client (same client key as search); a viewer
  that falls behind gets a `layout` (`resync`) event instead of a backlog.

## Deployment (not done yet)

The Docker image (`Dockerfile.observatory`) builds `sage-cli` with
`--features bundled-models,observatory` (the embedder and reranker compiled in: no model
downloads), runs as a non-root user with `/data` as a volume, exposes 8090 and has a
`HEALTHCHECK` (`sage observe --healthcheck`). Its entrypoint
([`scripts/observatory-entrypoint.sh`](../scripts/observatory-entrypoint.sh)) runs
`sage observe --data-dir /data --bind 0.0.0.0:8090 --base-path /live --feed-interval 2h`, plus
`--seed-corpus /seed` when `/seed` holds `pg<id>.txt` books, plus whatever the container is
given (`docker run … IMAGE --feed-interval 1h`, Kubernetes `args:`); a flag given again wins.
Inside the container it listens on all addresses: the published port, or the Kubernetes
Service / Ingress, is the only way in. (`sage observe` run by hand still defaults to
`127.0.0.1:8090`.)

```bash
docker build -f Dockerfile.observatory -t sage-observatory .
docker run -d --name sage-observatory --restart unless-stopped \
  -p 127.0.0.1:8090:8090 -v sage-observatory:/data sage-observatory
```

### Seed books in the image

By default the image ships no books: on the first start it downloads the 20 seed books from
gutenberg.org (10 s apart), then one book every 2 h. To bake them in (a first start without
downloads, a pod that comes up with a full brain within minutes), pass a directory of
`pg<id>.txt` books as the `seed` build context (BuildKit); they are copied read-only (owned by
root) to `/seed` and learned first:

```bash
mkdir -p /tmp/sage-observatory-seed && cp ~/.sage/corpus/pg*.txt /tmp/sage-observatory-seed/
docker build -f Dockerfile.observatory --build-context seed=/tmp/sage-observatory-seed \
  -t sage-observatory .
```

The same guard applies as for `--seed-corpus`: only `pg<id>.txt` files that are real Project
Gutenberg texts (with the `*** START OF THE PROJECT GUTENBERG EBOOK` line) or books on the
reading list are learned. SAGE's 20-book evaluation corpus (`~/.sage/corpus`) has the
Gutenberg header and footer stripped, and all 20 are the first 20 entries of the reading list,
so they are accepted as listed books (titled from the list). Without the build context `/seed`
is empty and the image bootstraps from gutenberg.org as before. Mounting a directory at
`/seed` at run time works the same way.

### Kubernetes

- One replica (the store is a single file with a writer lock), a `PersistentVolumeClaim` on
  `/data`, `containerPort: 8090`, a `ClusterIP` Service, and the Ingress routing
  `whatssage.ai/live` (prefix) to it. No `hostPort` or `NodePort`: the Ingress is the only way in.
- Probes: `httpGet` on `/live/healthz`, port 8090 (readiness and liveness; give the first start
  a minute or two, longer while seed books are learned: the page and search work during that).
- Requests: plan ~1 GB memory at 20 books (measured 715 MB resident), more as it grows.
- Event streams are `text/event-stream` with `Cache-Control: no-cache, no-transform` and
  `X-Accel-Buffering: no`, so ingress-nginx and other proxies pass events through unbuffered;
  a comment every 20 s keeps idle connections open (keep the proxy read timeout above that).
- The per-visitor search limit is keyed on `CF-Connecting-IP`, else the TCP peer. Behind
  Cloudflare that is the visitor. Behind an Ingress without Cloudflare in front, every visitor
  arrives from the ingress controller's address and shares one bucket (6 searches a minute for
  everyone): put Cloudflare in front, or raise `--search-rate`.

### Behind Cloudflare

Put it behind Cloudflare (a tunnel to `127.0.0.1:8090`, route `whatssage.ai/live*`):

- Only Cloudflare should reach it: the rate limit trusts `CF-Connecting-IP`. Bind to
  localhost (as above) or firewall the port; the global search limit is the backstop if it leaks.
- SSE works through Cloudflare (no buffering is needed: `Cache-Control: no-cache, no-transform`,
  `X-Accel-Buffering: no`, a comment every 20 s and a `status` every 15 s keep it under the
  100 s idle timeout).
- `/live/api/snapshot` may be cached at the edge for 30 s (ETag; the page asks for
  `?g=<generation>`, so a new book is never hidden behind a stale copy).
- Memory: two copies of the store (the learner's and the one searches read) plus the models.
  Measured at 20 books: 715 MB resident, most of it the embedder and reranker; at 500,000
  passages plan for ~3 GB while a book is being swapped in.

## Measurements (2026-11-30, 20-book store)

A sandbox run of the release build (default embedder BGE-small, reranker on), seeded with the
20-book evaluation corpus (17 as `--seed-corpus`, 3 through a `--feed` directory to watch them
arrive), on a shared 24-core machine under heavy load from other jobs (load average ~40):

| | |
|---|---|
| store | 20 books, 17,623 memories; `knowledge.bin` 46 MB |
| learning | 4–15 passages/s on that loaded machine (Moby-Dick, 1,506 passages: ~2 min) |
| snapshot | 267,577 bytes (15.0 bytes/point + a 3.2 KB header; one id run), 190,684 gzipped |
| page weight | 399 KB transferred (gzip), 1.09 MB decoded, three.js included |
| page load, localhost, 5 cold loads (median) | DOMContentLoaded 104 ms; snapshot received 118 ms; all points in the view 153 ms |
| page load, emulated Fast 4G (9 Mbit/s, 60 ms RTT), phone profile | DOMContentLoaded ~570 ms; all points in the view ~800 ms |
| search | ~280 ms per question with the reranker (hybrid retrieval + rerank + extractive answer) |
| server memory | 715 MB resident |
