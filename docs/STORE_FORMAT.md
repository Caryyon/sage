# The knowledge store format (format 2, SAGE 0.9)

SAGE keeps everything it has learned in two files in its data directory:

| file | what | written by |
|---|---|---|
| `knowledge.bin` | the **base**: a complete store as of its last compaction | a compaction (or the first save) only, atomically |
| `knowledge.log` | the **log**: every change saved since, in order | each `save`, by appending one frame |

A store is its base with its log replayed on top. `knowledge.bin.lock` is the advisory write
lock (see "Writers"). Format 1 (SAGE 0.7 and 0.8) was the base alone, rewritten in full on
every save; on a large store (the live Observatory: ~400k memories, ~0.9 GB) that was seconds of
CPU and a gigabyte of I/O per learn batch. Format 2 appends only what changed.

The authoritative description, kept next to the code, is the module documentation of
`src/knowledge/store.rs`; this page is the same contract with the reasoning.

## Base file: `knowledge.bin`

```text
offset  size        field
0       6           magic  b"SAGEKS"
6       4           format_version: u32 LE  (= 2)
10      8           base_id: u64 LE      names the log that belongs to this base (0: none)
18      8           base_seq: u64 LE     sequence number of the last change folded into the base
26      8           meta_len: u64 LE
34      meta_len    bincode(StoreHeader, sources, chunks)   [bincode DefaultOptions: varint]
…       8           n_floats: u64 LE  (= chunks × dim)
…       4·n_floats  embeddings, f32 LE, row-major, one L2-normalised row per chunk
…       8           checksum: u64 LE over every preceding byte
```

Format 1 is the same without `base_id` and `base_seq`. The base is never modified in place: a
compaction writes a new one to a temp file, fsyncs it, renames it over `knowledge.bin` and fsyncs
the directory. `base_id` is a fresh random nonzero number on every rewrite.

## Log file: `knowledge.log`

Same directory and stem as the base, extension `.log` (`knowledge.bin` → `knowledge.log`; a
symlinked `knowledge.bin` keeps its log next to the file it points to).

```text
header (40 bytes)
0   8   magic b"SAGEKLOG"
8   4   log_version: u32 LE  (= 1)
12  4   flags (0)
16  8   base_id: u64 LE      must equal the base's base_id, or the log is not this base's
24  8   base_seq: u64 LE     must equal the base's base_seq
32  8   checksum of bytes 0..32

frames, back to back, one per save
0   4   magic b"SGLF"
4   4   flags (0)
8   8   seq: u64 LE          base_seq + 1, + 2, … (no gaps)
16  8   payload_len: u64 LE
24  …   payload: the save's records, each bincode(LogOp), back to back
…   8   checksum of base_id (8 bytes LE) followed by the frame's bytes before it
```

The frame checksum is keyed with the base id: a frame only verifies in the log of its own
base. Payloads hold learned text, which can contain the bytes of a frame; without the key, a
crash that tore the append carrying such text would leave an intact-looking later frame inside
the torn tail and the log would be reported as damaged instead of torn. The base id is random
and never part of learned text.

A frame is the unit of commit: its records apply all together or not at all. The records
(`LogOp` in `src/knowledge/storelog.rs`):

| record | change |
|---|---|
| `Upsert { record, chunks, rows, next_id, updated_at }` | store a source's chunks (ids assigned, rows normalised, novelty computed), replacing any earlier version |
| `Remove { source, updated_at }` | forget a source and its chunks (a tombstone) |
| `Access { ids, at }` | `access_count += 1`, `last_accessed = at` |
| `Importance { source, importance }` | set `importance` on a source's chunks |
| `Header { header }` | replace the header (reserved) |

Every change to a store in memory is built as one of these records and applied by the same code
that replays the log (`KnowledgeStore::apply`), so the store in memory and the store its files
replay to are the same, bit for bit. A change with no record (re-embedding dated notes in
`sage reindex`) marks the store for a whole rewrite on its next save.

## Reading

1. Read and verify the base (checksum, structure). Format 1: done (there is no log).
2. Open the log. Missing, shorter than its header, or naming another base (`base_id`
   mismatch): there are no records to apply — unless the base changed while we read (a
   compaction renamed a new one in and deleted the log), which `open` detects by looking at the
   base again, and then it starts over.
3. Apply frames in order while each is complete, intact (checksum) and numbered `seq + 1`.
4. The first frame that isn't: a **torn tail** — a save cut short by a crash, or one being
   written right now — never committed, and not read. Unless an intact later frame follows
   it: then committed data is damaged, and loading fails (`Corrupt`). A record that won't decode
   in a frame whose checksum is fine, or that doesn't fit the store, is damage too.

Readers take no lock. A reader reads up to the log's length when it looked, so a log that grows
while it reads gives a consistent earlier state. `KnowledgeStore::refresh` brings a loaded
store up to date cheaply: only the frames saved since (or a full read, if the base changed).

## Writers

A writer holds the advisory lock on `<base>.lock` (`WriteLock`) from loading (or `refresh`)
to saving; it covers base and log.

`save`:

- **Append** (the normal case): if the files on disk are still the ones this store was loaded
  from (same `base_id`, base size, and log end), write one frame with the pending records at
  the end of the log and fsync it. That fsync is the commit point. Bytes after the last frame
  (a torn tail) are truncated first. The first frame of a base creates the log: header and
  frame in a temp file, fsync, rename, fsync the directory.
- **Rewrite** (= compaction): when the store was never saved to this path, was read from a
  format-1 file, made a change without a record, or the files changed under it (another
  writer saved without holding the lock: last writer wins, as in format 1). Never an append of
  records that assume a state that's gone.
- If an append fails, the pending records stay pending and the next save retries them.

`compact` (`sage compact`, and automatically from `save` under the default
`CompactionPolicy`: log over a quarter of the base and 1 MiB, or 4096 frames): write the whole
store as a new base (new `base_id`, `base_seq` = the last `seq`) by temp + fsync + rename +
directory fsync, then delete the old log. A crash before the rename leaves the old base and log;
after it, the new base and the old log, which names the old base and is ignored (the next save
replaces it). Every step loads to the same content. A long-running process sets
`CompactionPolicy::manual()` and compacts at a quiet time instead.

`generation()` is the `seq` of the last save a store reflects: it goes up with each save that
changes something and stays the same across compactions, so derived data (search indexes) can
be keyed on it.

## Upgrading and compatibility

- **Format 1 → 2.** SAGE 0.9 reads format-1 stores (0.7, 0.8) as before. The first save after
  that rewrites the store as a format-2 base (one whole save, as every 0.8 save was), never a
  format-1 base plus a log: SAGE 0.8 would read such a base and silently ignore the log. SAGE
  0.8.x opening a format-2 store refuses it: "knowledge store … uses format version 2, but this
  SAGE only reads version 1; upgrade SAGE to open it".
- **v0.6 `hdc_store.bin`** is still imported read-only on first use, and saved as format 2.
- **Fixtures:** `tests/fixtures/store/v1-sage-0.8.1.bin` was written by SAGE 0.8.1's store code;
  unit tests read it and upgrade it.

### The 1.0 promise

From SAGE 1.0 on, for the store format (base format 2, log version 1):

1. **Every 1.x reads every store written by any earlier 1.x, and by 0.7–0.9** (formats 1 and 2;
   v0.6 `hdc_store.bin` through the import). Reading never needs a manual step.
2. **A 1.x that writes a store an older 1.x can't read bumps `format_version` or
   `log_version`**, so the older one refuses it with an "upgrade SAGE" error instead of
   misreading it or ignoring part of it. New record kinds are such a change. Within a version,
   the layout above does not change.
3. **Upgrades are one-way and automatic**: the first save after an upgrade may rewrite the store
   in the newest format. Downgrading means restoring a backup taken before the upgrade.
4. **A crash (kill -9, power loss) at any moment of a save or compaction never loses a
   committed save and never leaves a half-applied one**; a store that can't be read is always an
   error, never an empty or partial store. (The one ambiguity: damage to the last frame of the log
   can't be told from a torn write, so that frame is dropped; damage anywhere else is an error.)
5. A 2.0 may drop reading formats older than the last 1.x writes, with a migration path in the
   last 1.x.

## Performance

A copy of the live Observatory store (nightly backup of 2026-12-07: 343,996 memories, 5,738
sources, dim 384, 886 MB), release build, one fast desktop CPU and NVMe SSD
(`tests/store_perf.rs`):

| operation | time |
|---|---|
| open (format-1 base) | 1.0 s, RSS 945 MB |
| whole-file save (what every 0.8 save did; also a compaction) | 4.3–5.0 s |
| save a 10-document batch (80 passages): append | 1 ms (+0.2 MB log) |
| save a 500-passage book: append | 5 ms (+1.2 MB log) |
| save 20 forgets: append | 1 ms |
| save one note: append (10 runs) | median 0.7 ms |
| open base + log of 13 records | 1.1 s |
| refresh with nothing new (a writer's start, instead of a reload) | < 1 ms |
| refresh after another process appended | 2 ms |
| compaction | 3.6 s |

The record work before a save is unchanged by the format: computing novelty for a
10-document batch scans the store (0.2 s; 0.4 s for the book), and forgetting a source moves
the rows after it (~60 ms per source at this size). Replay defers row removal to one pass over
the matrix, so a log full of forgets loads in about the time of one. Memory stays the store's
size: an append encodes only the change; a compaction streams the base out.

## Operations

- **Backups** must take both files, and the pair must belong together: copy them while
  holding the write lock (writers take `flock(2)` on `knowledge.bin.lock`, e.g.
  `flock knowledge.bin.lock cp knowledge.bin knowledge.log backup/`), or copy the base, then the
  log, and start over if the base was replaced meanwhile (a compaction: different inode). A log
  that grew after the base was copied is fine (still that base's log). Hard-link the base if you
  like (it is never modified in place), but **copy the log**: appends and torn-tail truncation
  modify it in place, so a hard-linked log would change under the backup. A base restored
  without its log is the store as of its last compaction.
- `sage compact` folds the log in by hand; it takes the write lock like any writer.
- The crash tests: `cargo test --test store_crash` (12 kills by default;
  `SAGE_CRASH_ITERS=100` for the 1.0 gate run). Timings on a real store:
  `SAGE_PERF_STORE=<copy of knowledge.bin> cargo test --release --test store_perf -- --ignored --nocapture`.
