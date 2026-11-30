# Specialists: ready-made knowledge packs

A specialist is a **knowledge pack**: a few dozen curated facts about one field, shipped inside
SAGE, that you can ask questions about. It answers through exactly the same retrieval and
answer path as `sage ask`: a short answer with a citation when one of its facts answers the
question, and "I don't know" when none does.

A specialist is not a trained model and not an "AI employee". It knows what its facts say and
nothing else. The accounting pack, for example, is 46 facts about bookkeeping, financial
statements, tax, payroll and auditing basics. Ask it about photosynthesis and it says it
doesn't know.

## Commands

```bash
sage specialist list                         # every pack: facts, hired or not, what it covers
sage specialist hire accounting              # build the pack locally (a few seconds)
sage specialist ask accounting "What is a trial balance?"
sage specialist info accounting              # topics, fact counts, where the pack is
sage specialist fire accounting              # remove the pack (hire it again any time)
```

```
$ sage specialist ask accounting "What is a trial balance?" --no-llm
A trial balance lists all accounts and their balances to verify that total debits equal total credits. [1]

Sources:
  [1] Accounting › Bookkeeping fundamentals — specialist:accounting

$ sage specialist ask accounting "What is photosynthesis?" --no-llm
I haven't learned anything about that yet.

(accounting is a knowledge pack of 46 curated facts about bookkeeping, financial statements, tax, payroll and auditing basics; none of them answers this.)
```

Options:

- `ask --no-llm`: never use an LLM; quote the best-matching fact (extractive) or abstain.
- `ask --json`: the same JSON object as `sage ask --json` (`question`, `answer`, `mode`,
  `citations`, `retrieval`, `engine`).
- `ask -k N`: facts retrieved and answered from (default 5).
- `hire --embedder ID`: build the pack with another embedder (default
  `fastembed:bge-small-en-v1.5`; `hash:v1` needs no model and is meant for tests).
- `list --json`, `info --json`, `hire --json`, `fire --json`: machine-readable output.

Names: each specialist has a short canonical name (`accounting`, `marketing`,
`software-engineer`, ...). The v0.6 hub names still work (`accounting-specialist`,
`marketing-specialist`, ...), as do a few short forms (`devops`, `react`, `support`, `writer`).

## The packs

| name | facts | about |
|---|---|---|
| `accounting` | 46 | bookkeeping, financial statements, tax, payroll and auditing basics |
| `content-writer` | 60 | technical writing, developer relations, and Markdown and documentation tools |
| `customer-support` | 48 | customer communication, support tools and metrics, sales techniques and conflict resolution |
| `data-analyst` | 50 | statistics, SQL, data visualization, spreadsheets, and data cleaning and reporting |
| `devops-engineer` | 80 | Docker, Kubernetes, CI/CD and infrastructure as code |
| `high-school-graduate` | 175 | high-school math, science, English, history, civics, economics, technology and geography |
| `junior-react-dev` | 120 | React, TypeScript, Next.js, Tailwind CSS and frontend testing |
| `marketing` | 50 | marketing principles, content strategy, social media, SEO and analytics, and copywriting |
| `paralegal` | 46 | the US legal system, contracts, legal research, legal documents and legal ethics |
| `software-engineer` | 70 | programming basics, data structures, algorithms, Git, the development lifecycle, testing and web APIs |

Each domain pack holds only its own field's facts. `high-school-graduate` is a pack of its own.
The facts are general, textbook-level knowledge (US-centric for tax and law); they are not
professional advice.

## How it works

- The curricula in `curricula/*.json` are compiled into the binary. `hire` turns one into a
  knowledge store at `$SAGE_HOME/specialists/<name>/knowledge.bin`: one chunk per fact, the
  fact's topic as its heading ("Accounting › Payroll basics"), source `specialist:<name>`.
  Nothing is downloaded, except that a build without bundled models fetches the embedding
  model the first time any SAGE command needs it (the same model `sage learn` uses).
- `hire` is idempotent: if the pack is already built from the same facts with the same
  embedder, nothing is written. A newer SAGE whose curriculum changed rebuilds the pack on the
  next `hire` (`list` shows such a pack as `outdated`). Like every SAGE store, a pack that
  can't be read is reported (`ERROR` in `list`) and never silently replaced: `fire` removes it,
  then `hire` builds a new one.
- `ask` opens the pack with the same application layer as `sage ask` (`sage::app::Sage`) and
  your own `config.toml`, so retrieval (dense + BM25, fused), the confidence calibration,
  abstention and the answer engine are identical. With `[llm]` configured, the LLM writes a
  cited answer from the retrieved facts; with `provider = "none"` or `--no-llm`, the best
  fact is quoted. The LLM is never called when retrieval finds nothing relevant.
- A pack is separate from your own knowledge store: hiring a specialist doesn't add its facts
  to `sage ask`/`sage search`, and `sage learn` doesn't add to a pack.
- Specialist answers are not recorded in the access log (`knowledge.access.jsonl`): packs are
  rebuilt from shipped data.

## Measured behaviour

Default embedder (`fastembed:bge-small-en-v1.5`), `--no-llm`, debug build, Nov 2026. Small and
hand-picked, so a smoke test rather than an evaluation:

| pack | in-domain answered correctly | off-domain abstained |
|---|---|---|
| `accounting` | 6 / 6 | 4 / 4 |
| `software-engineer` | 5 / 6 | 4 / 4 |

The one miss was "What is the difference between a stack and a queue?": retrieval found both
facts (confidence high), but an extractive answer quotes one sentence and the answerer
declined to quote either. With an LLM configured, both facts go to the LLM. Off-domain
questions included "What is the capital of France?" against the accounting pack (which
mentions working capital): it abstained.

Hiring took 2.6–5.5 s (accounting) and 3.4–8 s (software-engineer), including loading the
model (debug build, on a machine busy with other builds); a pack is 80–120 KB. One `ask` took
0.8–2.9 s, most of it process start-up and loading the model.

## Upgrading from v0.6

v0.6 specialists were NCA "brain templates" downloaded from GitHub releases (~42 MB each into
`~/.sage/templates/`), plus optional profiles in `~/.sage/specialists/*.specialist`. They also
carried the 175 high-school facts, so they answered off-domain questions with unrelated trivia.
This version never reads, changes or deletes those files; `sage specialist list` and `info`
point them out so you can delete them. Run `sage specialist hire <name>` to get the new pack.

The `--model` option of `sage specialist ask` is gone: the answer engine comes from
`config.toml` `[llm]` (see `sage status`).

The profile types (`SpecialistProfile` and friends) remain for the network server's hub API
and the research build (`sage-specialist`, the worker loop).

## Adding a specialist

1. Add `curricula/<name>.json`:
   `{"name": ..., "domain": ..., "topics": [{"name": "topic-id", "facts": [{"fact": "..."}]}]}`.
   Each fact should stand on its own as one sentence: it becomes one retrievable chunk, headed
   by its topic.
2. Add an entry to `DEFS` in `src/specialist/pack.rs` (name, title, what it covers, aliases,
   an example question, `include_str!` of the file).
3. If you change how packs are built (titles, chunk text), bump `PACK_VERSION` there so
   existing packs are rebuilt on the next `hire`.
