# SAGE 1.0

SAGE is 1.0 when all twelve gates below hold at once, measured on the release candidate. A gate
is met by a check that anyone can rerun (a CI job, a test, an evaluation report), not by a
claim. Until then, releases stay 0.x and may change the store format, the CLI or the MCP
interface.

## The gates

1. One-line installer on Linux x86_64/arm64 + macOS (Apple Silicon + Intel), tested in CI on
   every release, Windows via WSL documented.
2. Store format + CLI/MCP interface frozen with a semver promise, migrations from 0.6-0.9
   tested, append-only saves, 100/100 kill-during-save tests without loss.
3. Recall on a fresh sealed split run once at RC: hit@1 >= 0.85, hit@5 >= 0.95, abstain
   on >= 80% out-of-scope and >= 50% near-miss questions.
4. Answers with an LLM >= 90% correct+cited, written sentences >= 95% supported.
5. Corrections: 0 false supersessions on the sealed set, still-true kept >= 95%.
6. Dreaming: verified idle-time notes give >= +10 points on overview questions, 0 unsupported
   notes on audit.
7. Learn 1,000 pages < 5 min on a laptop, search p95 < 300 ms at 500k memories, RAM
   documented.
8. No network unless configured, cargo-deny clean, checksums published.
9. MCP tested with Claude Code, Claude Desktop and Cursor, watched folders + URLs.
10. Observatory: self-harm help on 100% of two consecutive fresh blind sets, 0 unsafe
    outputs, >= 85% good written answers, monthly restore drill, p95 answer < 3 s on a modern
    node, a private local cube.
11. Complete, current docs and site.
12. A 2-week RC soak with no data loss or safety incidents.

## Milestones

v0.8.1 hardening -> v0.9 memory & quality -> v0.10 dreaming + private Observatory -> 1.0-rc -> 1.0

- **v0.8.1 hardening:** portable release builds (Linux x86_64 and arm64 built on Ubuntu 22.04,
  glibc <= 2.35 checked in CI), the installer on Linux and macOS tested in CI on every release
  and in a dry run before it (gate 1), cargo-deny clean (gate 8; the legacy v0.6 network code
  is removed for it), all CI green.
- **v0.9 memory & quality:** the store and interface freeze and migrations (gate 2), recall,
  answers and corrections to their targets (gates 3-5), performance (gate 7), integrations
  (gate 9).
- **v0.10 dreaming + private Observatory:** idle-time notes (gate 6) and the Observatory gate
  (gate 10).
- **1.0-rc:** every gate measured once on the candidate, the sealed split run once, docs and
  site complete (gate 11), then the 2-week soak (gate 12).
- **1.0:** the release candidate, unchanged, once the soak passes.

## Progress

Where each gate stands after a release (measured, not claimed; the gate is met only when
measured on the release candidate).

- **v0.8.1:** gate 1 (installer tested in CI on every release and in a dry run) and gate 8
  (cargo-deny clean; the v0.6 network removed).
- **v0.9.0:**
  - Gate 2, storage half: append-only saves (store format 2, `docs/STORE_FORMAT.md`), the
    kill-during-learn/forget/save/compact test (`tests/store_crash.rs`, run at
    `SAGE_CRASH_ITERS=100` for the release: 100/100 without loss), torn-log and racing-reader
    tests, and migrations tested from 0.6 (`hdc_store.bin`), 0.7/0.8 (format 1, a fixture
    written by 0.8.1's store code) to format 2. Still open: the semver freeze of the format and
    the CLI/MCP interface at 1.0-rc.
  - Gate 3, abstention part: key-entity coverage; on the `eval/abstain-dev` holdout search
    abstains on 22 of 33 near-miss and 22 of 22 out-of-domain questions with no answerable
    question lost (`eval/results/abstention-v0.9.md`). The sealed split is run once, at RC.
  - Gate 9: `sage watch` for folders, files and URLs, built to a pre-registered spec
    (`docs/WATCH_SPEC.md`); MCP conformance harness in CI (`.github/workflows/mcp.yml`) and
    Claude Code end to end (`eval/mcp/RESULTS.md`). **Pending:** the manual Claude Desktop and
    Cursor check (`eval/mcp/MANUAL_CHECK.md`, about 5 minutes per client).
  - Gate 10, Observatory answer quality: fuller answers and new shelves shipped; the r2 blind
    checks did not reach the >= 85% good-answers bar (`eval/observatory/quality/`), so the
    gate stays open for v0.10.

## How the release gate is checked

`.github/workflows/release.yml` builds every target, smoke-tests it, fails a Linux build that
needs a glibc newer than 2.35, and runs `install.sh` on Ubuntu 22.04, Debian 12 and Ubuntu 24.04
(x86_64 and arm64) and on macOS (Apple Silicon and Intel), then learns a note and asks about it.
Run it before tagging, without publishing anything:

```bash
gh workflow run release.yml --ref <branch> -f dry_run=true
```

The archives and `SHA256SUMS` are then workflow artifacts of that run. A tag push runs the same
jobs against the published release.
