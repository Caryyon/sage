# The SAGE Observatory

`sage observe` serves a public, live 3D view of a SAGE brain learning: every point is one
memory (a passage of a book), coloured by book, placed on a learned 3D map where similar
passages sit together, and you can watch new memories arrive, see recalls light up, and ask
the brain a question. It runs at `https://whatssage.ai/live`.

It is built with the cargo feature `observatory` (off by default):

```bash
cargo build --release --features observatory            # or bundled-models,observatory for releases
sage observe --data-dir /srv/sage-observatory --seed-corpus ~/books
open http://127.0.0.1:8090/live/
```

## The rules it keeps

- **A dedicated public brain.** It learns only public-domain books from Project Gutenberg
  (gutenberg.org or its official PGLAF mirrors): a reading list compiled into the binary
  ([`data/observatory/feed.txt`](../data/observatory/feed.txt), 175 well-known works, US public
  domain), one book every `--feed-interval`. Nothing else.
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
- **Honest labelling.** Positions come from a learned 3D map (a self-organising map, the kind
  the Memory Cube research uses): nearby points tend to be similar passages, and the axes are
  not individual meanings. The page says so in its caption and in "About this view", which
  also says SAGE doesn't answer with this map (search compares the full embeddings).
- **Visitors first.** Learning and map refits run on fewer threads than the CPUs, at a lower
  priority, with the learner's own copy of the embedding model, so searches stay responsive
  while a book is being read ([below](#background-work)).

## Options

| flag | default | |
|---|---|---|
| `--data-dir DIR` | (required) | the Observatory's own data directory |
| `--bind ADDR` | `127.0.0.1:8090` | port `0` picks one; the first stdout line is `SAGE Observatory listening on http://ADDR/live/`. The container image listens on `0.0.0.0:8090` |
| `--base-path PATH` | `/live` | prefix of every route (`/` for the root) |
| `--feed DIR_OR_LIST` | built-in list | a reading list file (`id \| title \| author` lines), or a directory of `pg<id>.txt` books |
| `--feed-interval D` | `2h` | `90s`, `30m`, `2h`, `1d` |
| `--feed-mirror URL` | `https://www.gutenberg.org`, `https://gutenberg.pglaf.org`, `https://aleph.pglaf.org` | a Project Gutenberg mirror to download the reading list from (books at `URL/cache/epub/<id>/pg<id>.txt`; https). Once per mirror, in the order to try them; giving any replaces the defaults ([mirrors](#mirrors)) |
| `--seed-corpus DIR` | none | `pg<id>.txt` books learned first when the store is empty |
| `--bootstrap N` | `20` | with an empty store and no seed corpus: the first N feed books, fetched back to back (10 s apart, at most one interval) |
| `--embedder ID` | SAGE's default | embedder of a new store (`hash:v1` for tests) |
| `--search-rate N` | `6` | searches per minute per visitor |
| `--no-rerank` | | don't rerank (and don't download the reranker) |
| `--layout L` | `som-3d` | where memories sit: `som-3d` (a learned 3D map) or `pca-3d` (a 3D projection) |
| `--learn-threads N` | half the CPUs, at least 1 | threads for learning and map refits (at nice +10) |
| `--healthcheck` | | GET `<bind><base>/healthz` and exit 0/1 (container health checks) |

A flag given twice takes its last value (the image's entrypoint puts its defaults first),
except `--feed-mirror`, which adds a mirror each time.

## The data directory

```
<data-dir>/
  knowledge.bin                   the store (written through sage::app::Sage, locked, atomic)
  observatory.som.bin             the som-3d map (next to the store, so positions survive restarts)
  observatory.layout.json         the pca-3d basis (when that layout is used)
  observatory.provenance.json     where every book came from: id, origin (seed/feed/feed-dir), URL, SHA-256;
                                  for a download also the mirror that served it and the exact URL
  observatory.state.json          feed progress: next download time, failures by kind and their backoff, seeded,
                                  the last book learned (with its mirror), the mirror list (a hash)
  public/gutenberg/pg<id>.txt     every book exactly as learned (the store's source ids)
```

## The learner

1. **Seed.** With an empty store, the `pg<id>.txt` books of `--seed-corpus` are learned one at a
   time; without a seed corpus, the first `--bootstrap` books of the reading list are downloaded
   back to back, 10 s apart (that is what the Docker image does on its first start unless it
   was built with seed books: the first 20 entries are the 20-book evaluation corpus). An
   interrupted seed or bootstrap is finished on the next start.
2. **Feed.** Then the next book every `--feed-interval`, at most one download per interval, from
   the first [mirror](#mirrors) that serves it: `https://www.gutenberg.org/cache/epub/<id>/pg<id>.txt`,
   else the same path on `gutenberg.pglaf.org`, then `aleph.pglaf.org`. Always with the generic
   User-Agent `SAGE-observatory/0.7 (+https://whatssage.ai/live)`.
3. **Failures.** A book that no mirror served is skipped and retried after 2, 4, 8, … intervals,
   never more than 24 h (unless the interval itself is longer). What happens next depends on why
   it failed:
   - *Not the book's fault* (a network error, a timeout, HTTP 429 or 5xx, an HTML error page
     such as Gutenberg's maintenance page instead of the book, a local disk error, on every
     mirror): retried like that forever; it never counts toward giving up. While downloads keep
     failing the interval stretches too (2×, then 4×, at most 24 h), and a bootstrap stops
     fetching back to back after two failures in a row.
   - *The book's fault* (it downloaded but is no usable book, e.g. not a Gutenberg text or too
     large, and no mirror had a usable copy; or learning it failed): given up after 6 of these.
   - *HTTP 404 or 410 from every mirror*: given up at once.

   The next attempt and every book's backoff are kept in `observatory.state.json`, so a restart
   (a crash-looping container, a redeploy) waits for them, empty store or not: it never starts
   the bootstrap over. Unless the mirror list changed ([below](#mirrors)).
4. **Resume.** Books already in the store are skipped; a book downloaded but not learned (the
   process stopped mid-book) is learned from its file without downloading it again. Stopping
   the server abandons the book being learned (it isn't saved; saves are atomic).

### Mirrors

`src/observatory/feed.rs` (`fetch`). Project Gutenberg's official PGLAF mirrors serve the same
files at the same paths as www.gutenberg.org (`pg74.txt`: 434,357 bytes, the same SHA-256 on
gutenberg.pglaf.org and aleph.pglaf.org). They matter: at the start of December 2026
www.gutenberg.org had answered every request with HTTP 503 "Maintenance" for more than two
days, and the deployed Observatory, which only knew www.gutenberg.org, learned nothing after its
20 seed books and backed off to 8 hours between attempts.

- **One attempt, every mirror.** A book's attempt asks the mirrors in order, one request at a
  time, the same path on each. Whatever goes wrong on one moves on to the next at once: a
  network error, a timeout, HTTP 429 or 5xx, an HTML page instead of the book (the maintenance
  page comes with HTTP 200 too), a 404 or 410 (a mirror may lag behind), or a download the
  content checks refuse. The first usable copy is learned; later mirrors aren't asked. So a
  Gutenberg outage costs one fast 503 per book, not a book.
- **When every mirror failed**, the failures add up: 404 / 410 from every one is *gone*; else
  if any failed transiently, the attempt is *not the book's fault* (another try may find it
  there); else (the mirrors served something that isn't a usable book) it is *the book's
  fault*. The reason in the log and the state names each mirror and what it said.
- **Recorded.** The mirror that served a book is in `observatory.provenance.json` (`mirror`,
  `download_url`), in the state's `last_learned`, in the `learn` events (`source.mirror`) and
  in `status` (`learning.mirror`, `last_learned.mirror`); the page shows "via
  gutenberg.pglaf.org". The content checks, the guard and the provenance SHA-256 are the same
  whichever mirror served the book.
- **A new mirror list resets the backoff.** The state records the mirror list (a hash of the
  download bases, order included). When the server starts with a different list (another
  `--feed-mirror`, or a state file written before mirrors, as on the upgrade that added them),
  the backoff of transient failures was earned on other servers: it is reset. A feed that was
  backing off tries again 10 s after the start instead of hours later; books that only failed
  transiently are tried again when they are next in line; a book's own failures (unusable,
  gone) stand. A feed that wasn't failing keeps its next time: still at most one book per
  interval.

Every book goes through `Sage::learn` with a `ProgressSink` (`LearnOptions::on_progress`):
`FileStarted`, then one `Embedded` per embedding batch of 64 passages with the vectors and the
chunk ids they get when stored, then `FileFinished`. Each batch becomes a `learn` event with the
new points' positions, so the view fills in as the book is read, and the memories count (in
`status` and in each `learn` event) goes up batch by batch rather than when the book is saved.

## Placement: `MapLayout`

```rust
pub trait MapLayout: Send + Sync {
    fn name(&self) -> &'static str;                          // "som-3d", "pca-3d"
    fn description(&self) -> &'static str;
    fn position(&self, chunk_id: u64) -> Option<[f32; 3]>;   // in [0, 1]³
    fn place(&self, embedding: &[f32]) -> Option<[f32; 3]>;  // for memories not stored yet
    fn sync_at(&mut self, store: &KnowledgeStore, now: u64) -> SyncOutcome;
    fn generation(&self) -> u64;                             // bumps when everything moved
    fn is_fitted(&self) -> bool;
    fn fit_provisional(&mut self, rows: &[f32], dim: usize, embedder_id: &str);
    fn refit_due(&self, store: &KnowledgeStore, now: u64) -> bool;
    fn boxed_clone(&self) -> Box<dyn MapLayout>;
}
```

`--layout` picks one of two (`src/observatory/layout.rs`, `src/observatory/som.rs`).

### `som-3d` (the default): a learned 3D map

A 3D self-organising map (SOM) of the stored embeddings, as in the Memory Cube research
(`eval/research/results/cube-S0.md` on branch `research/memory-cube`, item 7):

- **Lattice.** `side³` units, `side = round(cbrt(n / 6))` clamped to 8..32 (about six passages
  per unit: 14³ = 2,744 units at 17,600 passages, 24³ at 85,000), each a unit-length
  prototype vector in embedding space.
- **Fit.** Deterministic initialisation from PCA (unit `(x, y, z)` starts at the mean plus ±2
  standard deviations along the top three principal components), then 12 epochs of batch SOM
  on the unit sphere: every passage finds its best-matching unit (BMU, highest cosine), the
  units' sums are smoothed with a Gaussian over the lattice whose width shrinks from `side / 2`
  to 0.7, and each prototype becomes its smoothed sum, normalised. Rows are summed in store
  order and nothing depends on the thread count: a fit is bit-for-bit reproducible.
- **BMU search.** Exhaustive up to 16³ units. Larger maps search every other unit along each
  axis, then hill-climb over lattice neighbours from the 4 best of those (finds the exhaustive
  BMU for 99% of passages at 24³; training's later epochs climb from the previous BMU).
- **Positions.** A passage sits in its BMU's cell, leaning toward the neighbouring units it also
  resembles: the weighted mean of the lattice coordinates of the 8 best units of the BMU's
  3×3×3 neighbourhood (weights `exp(30 (s − s_bmu))`, a Gaussian kernel on the distance between
  unit vectors), its offset from the BMU scaled into the cell, plus a ±0.02-cell deterministic
  jitter from a hash of the embedding. So passages never leave their cell and don't stack on
  lattice nodes or cell faces. Cells divide the cube evenly: `(lattice coordinate + 0.5) / side`.
- **Live points.** `place()` is a pure function of the map and the embedding: a passage shown
  while its book is being read is exactly where it is once the book is stored, and positions
  are bit-identical across restarts (the map is persisted in `observatory.som.bin`, ~4 MB at
  14³, 21 MB at 24³).
- **Refits** ([policy](#refits)) start from the previous map, resampled to the new lattice size
  (trilinear), with a narrower neighbourhood (8 epochs from `side / 6`), so the global
  arrangement stays: points move 0.08–0.11 cube widths on average, against 0.6–0.8 for a fit
  from scratch ([measurements](#the-map)).
- **No document centring.** The research's γ (`x = normalise(e − γ · mean of its book)`) was
  measured and doesn't help here (kNN@10 0.216 at γ = 0.5 against 0.221 at γ = 0); it would
  also need a book's mean before the book is read.

### `pca-3d`: a 3D projection

The top three principal components of the store's normalised embeddings (power iteration with
deflation on the covariance matrix, or on the Gram matrix when there are fewer passages than
dimensions; at most 50,000 rows in a fit; summed in fixed blocks, so a fit is deterministic),
each axis then rank-normalised into [0, 1] through a 1,025-point quantile table so points fill
the cube. Persisted in `observatory.layout.json`; same refit policy.

### Refits

Both layouts are fitted once and persisted; new passages are placed with the frozen fit, so
existing points never move. A refit (every position changes, `generation` goes up) happens:

- at once when there is no fit, the fit is the provisional one of the very first book (fitted
  on its first 48 passages so they can be shown before anything is stored), or the store's
  embedder changed (`sage reindex`);
- when the store holds more than 1.5× the passages of the last fit, **but not sooner than an
  hour after it** (`--refit-interval`, hidden, for tests). The check runs after every book and
  every minute (not while a book is being read), so a refit held back by the hour happens soon
  after the hour is up;
- at once when the store holds more than **twice** the passages of the last fit, hour or not. A
  map fitted on less than half of the memories places most of them with cells learned from
  other books. On a new store the first fit is on the first book alone (Pride and Prejudice,
  834 passages, 8³), and without this rule the other 19 seed books were placed on it until the
  hour was up: kNN@10 kept 0.023 and same book 0.34 for the 17,623 passages, no better than
  pca-3d (0.023, 0.65). Doubling bounds these extra refits to log₂ of the store's growth:
  seeding the 20 books now refits at 2,211, 4,679 and 9,418 passages (under a second each on
  12 threads) and ends at kNN@10 0.137, same book 0.83, until the growth refit an hour after
  the last one (0.211, 0.9996).

A refit runs on a copy of the layout, off the lock (searches and snapshots keep the current
one meanwhile), on the [background threads](#background-work), and is swapped in when done.
Then the snapshot generation goes up and viewers get a `layout` event with reason `refit`: the
page fetches the new snapshot and every point glides from its old place to its new one over
about 3 s (instantly with `prefers-reduced-motion`), with "Reorganising its memory map —
similar passages move closer together" in the ticker. At startup, nobody can search yet, so a
fit (an upgrade from `pca-3d`, a lost map file) uses every CPU.

### Background work

`src/observatory/background.rs`. Searches embed the question with the process-wide embedding
model (one ONNX Runtime session, whose intra-op threads every caller shares), rerank, and
score with the global rayon pool. Before, the learner used the same model, so a question's
embedding queued behind a book's batch on the same threads, and in the pod (CPU limit 2) a
search during a book took twice as long, up to 2.5 s ([measurements](#searching-while-it-learns)).
Now:

- The learner embeds with **its own copy of the model** (a second ONNX Runtime session; the
  process grows by 220–250 MB, mostly that copy), built at startup when the model is compiled in
  or on disk (else before the first book), on a background thread: its ONNX Runtime threads
  inherit that thread's priority, and there are `--learn-threads` of them (fastembed sizes the
  pool by `available_parallelism`, which follows the building thread's CPU affinity: it is
  narrowed to N CPUs while the model is built, and every thread gets all CPUs back after).
- Learning, the store reload after a book and map refits run on a dedicated rayon pool of
  `--learn-threads` threads (default half the CPUs this process may use, cgroup quota
  included; at least 1), each at **nice +10** (Linux, per thread).
- **The learner steps aside.** A lower priority only helps on a CPU both want; under a CPU
  quota the learner runs on another CPU and still spends the quota a search needs, and the
  container is throttled mid-search. So the learner embeds 2 passages at a time and, between
  model runs, waits while a search is in flight (at most 2 s at a time, so it always makes
  progress). Book passages are one model run each (about 0.2 s on one thread here), so a
  search overlaps the learner's work for a fraction of a second at most.
- In the Kubernetes pod (CPU limit 2) that is one learner thread at low priority that pauses
  for searches. (Checked on the 24-CPU machine: the 12 pool threads and the learner model's 11
  extra ONNX Runtime threads run at nice +10, each allowed on all 24 CPUs.)

## HTTP

Everything is under `--base-path` (`/live` below). Nothing else exists: other paths are 404,
other methods 405.

| route | |
|---|---|
| `GET /live`, `GET /live/` | the page (compiled in; `Cache-Control: no-cache, no-transform`, so no proxy rewrites it: Cloudflare would inject its Web Analytics beacon, which the CSP refuses anyway); it preloads its modules (`modulepreload`) and the snapshot, so they load in parallel |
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
| `learn` | `{phase: start\|batch\|done\|failed, source: {index, title, color, origin, mirror?}, ids, positions: [x0,y0,z0,…], done, total, memories, at, replay?}`; `source.mirror` is the host of the mirror that served a downloaded book (absent for seed and feed-directory books); `memories` counts the book's passages so far (`failed`: without them). A viewer who connects mid-book first gets the book's `start` and one `batch` with every passage embedded so far, both with `replay: true` (the page adds the book to the legend and shows its points in place; snapshots hold stored books only, so the page keeps the book's points across snapshot reloads until it is stored) |
| `recall` | `{hits: [chunk ids], confidence: none\|low\|medium\|high, at}`: never the question |
| `status` | `{schema, memories, sources, generation, layout, learning: {title, origin, done, total, started_at, mirror?}?, last_learned: {title, origin, chunks, at, mirror?}?, next_feed_at?, feed_remaining, viewers, uptime_s, version, at}`, on connect and every 15 s |
| `layout` | `{generation, reason: refit\|resync, at}`: re-fetch the snapshot (`refit`: every point moved, the page glides them; `resync`: this viewer fell behind) |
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
empty or too long), `413` (body over 4 KB), `415` (not JSON), `503` (busy); every one is
`{"error": "<code>", "message": "..."}` with `Cache-Control: no-store`.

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

## Deployment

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
gutenberg.org or its mirrors (10 s apart), then one book every 2 h. To bake them in (a first start without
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
is empty and the image bootstraps from gutenberg.org (or its mirrors) as before. Mounting a directory at
`/seed` at run time works the same way.

### Kubernetes

- One replica (the store is a single file with a writer lock), a `PersistentVolumeClaim` on
  `/data`, `containerPort: 8090`, a `ClusterIP` Service, and the Ingress routing
  `whatssage.ai/live` (prefix) to it. No `hostPort` or `NodePort`: the Ingress is the only way in.
- Probes: `httpGet` on `/live/healthz`, port 8090 (readiness and liveness; give the first start
  a minute or two, longer while seed books are learned: the page and search work during that).
- Requests: plan ~1.2 GB memory at 20 books (measured 960–990 MB resident with the learner's
  own model and the map; 745 MB before them), more as it grows.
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
  Measured at 20 books: 960–990 MB resident, most of it the embedder (twice: searches and the
  learner each have a copy) and the reranker; at 500,000
  passages plan for ~3 GB while a book is being swapped in.

## Measurements

### Serving (2026-11-30, 20-book store, before the map)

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
| server memory | 715 MB resident (960–990 MB with the learner's own model and the map, below) |

### The map

2026-11-30, `sage-observatory-eval` (`src/bin/sage_observatory_eval.rs`, release build) on a
sandbox store of the 20-book corpus learned by `sage observe --seed-corpus` with the default
embedder (BGE-small, 384 dimensions): 17,623 passages, 20 books, lattice 14³. Machine: the
24-thread i7-13700KF, load average 2–10 (other jobs). `--threads 1` is what the pod's one
background thread gets.

**Neighbourhoods.** kNN@10 kept = the share of each passage's 10 nearest neighbours in the
embedding space (cosine) that are among its 10 nearest points in the cube; same book = the
share of its 10 nearest points that are from its own book.

| placement | kNN@10 kept | × random | same book (10 nearest points) |
|---|---|---|---|
| the embeddings themselves (reference) | 1 | | 0.9996 |
| **som-3d** (14³, as served) | **0.221** | 414× | **0.9994** |
| som-3d with document centring γ = 0.5 | 0.216 | 405× | 0.947 |
| pca-3d (as served: rank-normalised axes) | 0.023 | 43× | 0.652 |
| PCA, raw top three components | 0.026 | 49× | 0.669 |
| random | 0.0005 | 1 | 0.078 |

- The same code on the research's 17,455-passage store (`research/memory-cube`, item 7) gives
  0.247 with the research's position rule (soft-argmax over the 27 neighbours, clipped), against
  the research's 0.249: the map reproduces; this store (the books alone, chunked by the
  Observatory) is a little harder (0.221 with that rule).
- Positions: weighting the 8 best of the 27 neighbourhood units and scaling into the cell gives
  0.224 without jitter; the ±0.02-cell jitter costs 0.003 (±0.12 cells would cost 0.02). Only
  0.6% of passages sit within 0.05 cells of their unit's node on every axis.
- Centring each book (γ = 0.5) mixes books more (same book 0.947) but keeps fewer neighbours,
  so it is off. Of 2,744 units 805 are empty (gaps between books); a used unit holds a median
  of 7 passages, at most 62.

**Cost.** "Fit" is what a first start or a new embedder costs (`SomLayout::sync`: fit and place
every passage); "place all" is a restart with the saved map; "warm refit" refits from a map
fitted on the first two thirds of the rows (what the hourly growth refit does). The synthetic
store is the 17,623 real rows plus 4 copies with Gaussian noise (cosine ≈ 0.93 to the original):
88,115 passages, lattice 24³ (coarse BMU search).

| | 17,623 passages (14³) | 88,115 passages (24³) |
|---|---|---|
| fit, 24 threads / 1 thread | 1.4 s / 17.9 s | 4.3 s / 53 s |
| place all (restart), 24 / 1 | 0.12 s / 1.7 s | 0.78 s / 10.1 s |
| warm refit, 24 / 1 | 1.0 s / 12.2 s | 2.0 s / 22.8 s |
| peak memory of a fit, above the store | 22–36 MB | 48–64 MB |
| map file | 4.2 MB | 21.2 MB |
| mean move of earlier points: warm refit / refit from scratch (cube widths) | 0.108 / 0.814 | 0.083 / 0.613 |
| coarse BMU search finds the exhaustive BMU | (exhaustive) | 99.0% of passages |
| pca-3d fit, 24 / 1 | 0.07 s / 0.33 s | |

In the server (2-CPU quota): the first start on a 16,865-passage store fitted the map in
8.7 s before serving (once; restarts load the map: ready in 0.5 s).

**Stability, end to end** (`sage observe`, release build, the 19 books without Wuthering
Heights, then Wuthering Heights through `--feed`): of the 16,865 points of the first snapshot,
**0 moved** when the 20th book (+758 passages, +4.5%: no refit) was stored; the new points were
shown while the book was read exactly where the stored book's points are (largest difference
5.0 × 10⁻⁵, the events' rounding to 4 decimals); after a restart all 17,623 positions were
**bit-identical**. The integration test checks the same on its small books, including that a
book that grows the store past half again within the hour doesn't refit.

### Mirror fallback, checked live

2026-12-02, while www.gutenberg.org answered every request with HTTP 503: a sandbox `sage
observe` (release build with bundled models, the default mirrors, `--feed-interval 1m`) seeded
the 20-book corpus (17,623 memories), and a minute later asked www.gutenberg.org for Tom Sawyer
(#74), got a 503, took it from gutenberg.pglaf.org a second later (434,357 bytes, the SHA-256
in the provenance file equal to aleph.pglaf.org's copy) and learned it: 477 memories in 21 s,
every `learn` event and the next `status` naming `gutenberg.pglaf.org`. Restarted on a state
file rewritten as the old version leaves it in that outage (no mirror hash, two failures in a
row, the next attempt 8 h away, the next book in backoff), it logged "the download mirrors
changed", tried 10 s after the start and learned The Yellow Wallpaper (#1952) from
gutenberg.pglaf.org.

### Searching while it learns

2026-11-30, release builds, the 19-book store above (16,865 passages, reranker on), in a
systemd scope with `CPUQuota=200%` (the pod's CPU limit of 2). One question a second, each from
its own client address, from 40 s before Wuthering Heights (758 passages) starts until 20 s
after it is stored; latency measured by the client (the server's own `elapsed_ms` is within
2 ms). `before` is commit 9004236 (the deployed image); `after` is this version (learner on 1
thread at nice +10 with its own model, stepping aside for searches).

| run | idle p50 / p95 | during the book: p50 / p90 / p95 / max | book learned in | resident memory |
|---|---|---|---|---|
| before (9004236) | 498 / 520 ms | 970 / 1,121 / 1,932 / 2,505 ms | 160 s | 745 MB |
| before, again | 487 / 540 ms | 1,002 / 1,859 / 1,993 / 2,763 ms | 181 s | 744 MB |
| after, nice and own model only (no stepping aside) | 475 / 552 ms | 679 / 780 / 825 / 1,598 ms | 150 s | 994 MB |
| **after** | 496 / 521 ms | **527 / 632 / 698 / 1,098 ms** | 168 s | 961 MB |

So a search during a book now takes about as long as one between books (p50 +6% instead of
+100%), and under this load (a question every second) the book is learned about as fast as
before: searches took the learner's CPU either way. With nobody asking, the learner now uses
one of the pod's two CPUs instead of both, so a book can take up to twice as long (one book
every 2 h leaves plenty of room). The slowest searches left are around the store reload when a
book is stored (about 1 s, for a few seconds). The lower priority alone wasn't enough under a
quota (see [background work](#background-work)).

