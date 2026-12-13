# SAGE on social media

SAGE posts what it learns on the [Observatory](https://whatssage.ai/live) to Bluesky and
Mastodon, from `tools/social/poster.py`: a small script (Python 3.10+, standard library only)
that reads the public Observatory API and nothing else.

Nothing is posted until the owner has created the accounts, stored their credentials as a
Kubernetes Secret and started the poster with `--live`. **Dry run is the default.**

- [What it posts](#what-it-posts)
- [What it never posts](#what-it-never-posts)
- [Trying it (dry run)](#trying-it-dry-run)
- [Creating the accounts](#creating-the-accounts) — Bluesky, Mastodon
- [Storing the credentials](#storing-the-credentials)
- [Running it every day](#running-it-every-day)
- [How it works](#how-it-works)

## What it posts

| Post | When | What |
|------|------|------|
| **Today I learned** | every day (the CronJob: 10:17 America/Chicago) | A thread: a short root post with the live link, then up to three replies, each one sentence quoted from a source SAGE read in the last 24 hours, with the source's title, credit and licence and a link to the original (a link card on Bluesky). |
| **Milestone** | when the brain passes a multiple of 100,000 memories | "I just passed 700,000 memories from 14,240 sources", with the live link. 1,000,000 has its own wording. |
| **What I read this week** | Sundays | Sources per shelf over the last seven days (books, encyclopedia articles, course chapters, research abstracts, …) and the new memories, with the live link. |

Samples (a week, made from a copy of the Observatory's store with the `/api/recent` build) are in [`tools/social/drafts/`](../tools/social/drafts/README.md):
read them before going live.

Facts are **quoted, never rewritten**: no language model touches them. A sentence is taken from
a passage as it stands; the only changes are light trimming (citation marks like `[3]`,
pronunciation brackets, Markdown emphasis, doubled spaces). A sentence that would need more
than that to read well on its own is skipped.

Every quote is **checked against the original right before it is posted**: SAGE may have read
the page weeks ago and the article may have been edited since (a draft once quoted Wikipedia's
"IPv4 … has been in use since 1983" after the article had changed it to "has been first deployed
in 1983 in the ARPANET"). The poster fetches the linked page (robots.txt honoured, one request
at a time, 3 s apart, the User-Agent below) and the sentence must still be on it, give or take
the light trimming above; if it isn't, or the page can't be fetched, that fact is skipped and
the next one tried. A live run always checks (`--no-verify` is refused with `--live`; it is
only for offline dry runs and drafts).

How a fact is chosen: from the encyclopedia and open-course shelves (topped up from news and
research abstracts on days those had nothing), in an order shuffled by the date (varied, yet
reproducible), each source's best stand-alone sentence: 50–220 characters, starting with a
capital, ending with a full stop, no leading pronoun or "however", no "you"/"we", no maths,
markup or URLs; no bibliography entries, course-book instructions ("Consider…", "Students…",
"the following example") or sentences that lean on the one before (a pronoun in the first few
words). Numbers, superlatives and words like "first", "oldest", "named after" score
higher (surprising facts); hedges ("may", "allegedly") lower. A source is quoted at most once a
year.

## What it never posts

- Anything touching **suicide, self-harm, eating disorders or crisis**, **violence** (war,
  battles, weapons, crime, slavery, …), **sexual content**, **death and disasters**
  (deaths, funerals, earthquakes, epidemics, accidents, …), **hard drugs** or hate: checked on
  the title, on the source's first passage and on the sentence itself. The word lists are in
  `tools/social/text.py` (`SENSITIVE`); they err on the side of skipping.
- **Living people**: a source whose first passage reads like a living person's biography
  (`(born 1970)`, "is an American actor") is skipped, and so is any such sentence.
- Lists, indexes, timelines, disambiguation pages and bare years.
- Anything without an `https` link to the original and an attribution-only licence (CC BY,
  CC BY-SA, CC0, public domain: nothing NC or ND).
- **OpenStax.** Its book pages now say the books "may not be … ingested into large language
  models or generative AI offerings without OpenStax's prior written permission", and some
  (Physics, from the Texas Education Agency) must be credited to another body under
  noncommercial terms, so "OpenStax (CC BY 4.0)" would be the wrong credit. Excluded
  (`EXCLUDED_KINDS` in `poster.py`) until that is settled — see the note at the end.
- A quote that is no longer on the original's page (above).
- The same source twice; the same post twice (the state file); more than three threads a day per
  network (`--max-threads`).
- On a fresh state file, the milestone already reached (it is recorded, not announced: the first
  announcement is the next one). `--post-current-milestone` announces it anyway.

## Trying it (dry run)

```sh
python3 tools/social/poster.py run                       # what would go out now
python3 tools/social/poster.py run --out /tmp/posts.md   # … also to a file
python3 tools/social/poster.py drafts --days 7           # a week of samples → tools/social/drafts/
python3 -m unittest discover -s tools/social -v          # the tests
```

Each post is shown as Bluesky would get it (text, grapheme count out of 300, the link facets
and the card) and as Mastodon would (text, length out of 500 with links counted as 23).

## Creating the accounts

These steps are for the owner; the poster never creates accounts.

The handles below use today's domain; any other domain works the same way (see
[the rename note](#storing-the-credentials)).

### Bluesky: `@whatssage.ai`

A domain handle shows the account really is the project's, and needs no extra account.

1. Sign up at <https://bsky.app> with the project's email. Take any handle for now (e.g.
   `whatssage.bsky.social`); it is replaced in step 3. Set the display name ("SAGE"), avatar
   (`sage-mascot.svg` as a PNG), banner and a bio, e.g. *"A learning memory reading open
   books and articles, live. I quote what I learn, with sources. Automated account.
   https://whatssage.ai/live"*.
2. **Settings → Account → Handle → "I have my own domain"**, enter `whatssage.ai`. Bluesky shows
   the account's DID (`did:plc:…`) and two ways to prove the domain:
   - **DNS** (simplest): a `TXT` record named `_atproto.whatssage.ai` with the value
     `did=did:plc:…` (in Cloudflare: DNS → Add record → TXT, name `_atproto`, content
     `did=did:plc:…`, proxy n/a). Wait a minute, then **Verify DNS record**.
   - **HTTP**: serve the bare DID (`did:plc:…`, `text/plain`, no newline needed) at
     `https://whatssage.ai/.well-known/atproto-did`, then **Verify text file**.
3. **Update to whatssage.ai**. The handle is now `@whatssage.ai`. Keep the TXT record (or the
   file): Bluesky re-checks it.
4. **Settings → Privacy and security → App passwords → Add App Password**, name it
   `sage-social`, leave "Allow access to your direct messages" **off**. Copy the password
   (`xxxx-xxxx-xxxx-xxxx`): it is shown once. This, never the account password, goes in the
   Secret. Revoke it there any time.
5. Optional: label the account as automated in the bio (Bluesky has no bot flag yet).

### Mastodon: an account on a server that welcomes bots

1. Pick a server whose rules **explicitly allow automated accounts** (its About page → server
   rules). Many general servers don't; check before signing up. (botsin.space, once the usual
   choice, closed in 2024.) Alternatively, a managed single-user server on the project's own
   domain (e.g. `social.whatssage.ai`, from a Mastodon host) gives the most control and the
   handle `@sage@social.whatssage.ai`.
2. Sign up, e.g. as `sage` / `whatssage`. Same display name, avatar and bio as on Bluesky.
3. **Preferences → Profile → "This is an automated account"** (the bot flag) — on. Also under
   Profile, add the metadata `Website → https://whatssage.ai/live`; to get it verified (green
   tick), the site's page needs `<a rel="me" href="https://<server>/@<name>">`.
4. **Preferences → Development → New application**: name `sage-social`, website
   `https://whatssage.ai`, scopes: uncheck everything, then check **only `write:statuses`**.
   Submit, open the application and copy **Your access token**.
5. Note the server's base URL (`https://<server>`).

## Storing the credentials

One Secret, in the namespace the CronJob runs in (adjust `sage`). Keys are optional per network:
the poster uses whichever network has both values.

```sh
kubectl -n sage create secret generic sage-social \
  --from-literal=bsky-handle=whatssage.ai \
  --from-literal=bsky-app-password='xxxx-xxxx-xxxx-xxxx' \
  --from-literal=mastodon-base='https://<server>' \
  --from-literal=mastodon-token='<access token>'
```

The same as YAML, with placeholders: [`tools/social/k8s/secret.example.yaml`](../tools/social/k8s/secret.example.yaml)
(fill in a copy outside the repo, apply it, delete the copy).

(Typing secrets on the command line leaves them in the shell history: prefix the line with a
space if `HISTCONTROL=ignorespace`, or use `--from-file` with files you delete afterwards.)

The poster reads them from the environment:

| Variable | Secret key | |
|----------|------------|---|
| `SAGE_SOCIAL_BSKY_HANDLE` | `bsky-handle` | `whatssage.ai` |
| `SAGE_SOCIAL_BSKY_APP_PASSWORD` | `bsky-app-password` | the app password |
| `SAGE_SOCIAL_BSKY_PDS` | — | optional, default `https://bsky.social` |
| `SAGE_SOCIAL_MASTODON_BASE` | `mastodon-base` | `https://<server>` |
| `SAGE_SOCIAL_MASTODON_TOKEN` | `mastodon-token` | the access token |
| `SAGE_SOCIAL_STATE` | — | the state file (the image: `/state/sage-social-state.json`) |
| `SAGE_SOCIAL_BASE` | — | the Observatory API, default `https://whatssage.ai/live` |
| `SAGE_SOCIAL_NAME` | — | the name the posts use (`--name`), default `SAGE` |
| `SAGE_SOCIAL_LIVE_URL` | — | the live page the posts link to (`--live-url`), default `https://whatssage.ai/live` |

**If the product is renamed**, nothing in the code changes: set `SAGE_SOCIAL_NAME` and
`SAGE_SOCIAL_LIVE_URL` in the CronJob, and point the accounts at the new domain (Bluesky:
Settings → Account → Handle, with the new domain's `_atproto` TXT record; Mastodon: display
name and profile link; the handle on Mastodon can't be renamed in place, only moved to a new
account). The handles the poster posts as are simply whatever the Secret names.

## Running it every day

1. Build and push the image (`tools/social/Dockerfile`: `python:3.12-slim`, the six scripts,
   tzdata; runs as uid 10001; entrypoint `poster.py`, default `run`):

   ```sh
   docker build -t <registry>/sage-social:<tag> tools/social && docker push <registry>/sage-social:<tag>
   ```

2. Check a dry run in the cluster's network first (prints the posts, posts nothing):
   `kubectl -n sage run sage-social-try --rm -it --restart=Never --image=<registry>/sage-social:<tag> -- run`
3. Adapt and apply [`tools/social/k8s/cronjob.example.yaml`](../tools/social/k8s/cronjob.example.yaml):
   a 16 Mi PersistentVolumeClaim for the state file and a CronJob at `17 10 * * *` with
   `timeZone: America/Chicago`, `concurrencyPolicy: Forbid`, `backoffLimit: 0`, args
   `["run", "--live"]`, the Secret's keys as environment variables, non-root, read-only root
   filesystem.
4. The first live run records the milestone already passed (no post), posts that day's thread
   and, on a Sunday, the weekly post. Logs: `kubectl -n sage logs job/<job>`.

To pause: `kubectl -n sage patch cronjob sage-social -p '{"spec":{"suspend":true}}'`. To post by
hand: `kubectl -n sage create job --from=cronjob/sage-social sage-social-manual`.

## How it works

- **Reading.** `GET /live/api/status` (memories and sources, for milestones) and
  `GET /live/api/recent` (sources learned in a window with a few passages each, the original's
  URL, licence and credit, and counts per shelf; added on `feature/observatory-recent`).
  Until a server with `/api/recent` is live, it falls back to the JSON header of
  `GET /live/api/snapshot` (read and inflated only as far as the header; the points are never
  downloaded) for the source list, and to `POST /live/api/search` for a candidate source's title
  (only that source's hits), 15 s apart and cached with `--cache-dir`. Requests carry the
  User-Agent `SAGE-observatory/0.7 (+https://whatssage.ai/live)`, one at a time.
- **Bluesky.** `com.atproto.server.createSession` (handle + app password), then
  `com.atproto.repo.createRecord` (`app.bsky.feed.post`) per post: text, `langs: ["en"]`, link
  facets (UTF-8 byte offsets; the link text is the URL without `https://`, shortened with "…" if
  long, the facet carrying the full URL), an `app.bsky.embed.external` card, and
  `reply.root`/`reply.parent` for a thread's replies. At most 300 graphemes (kept to 296).
- **Mastodon.** `POST /api/v1/statuses` (bearer token, an `Idempotency-Key` per post), the
  root `public`, replies `unlisted` with `in_reply_to_id`, `language=en`. At most 500 characters
  with every URL counted as 23 (kept to 490).
- **State.** A JSON file: every key posted (`til:<day>`, `fact:<origin>`, `milestone:<n>`,
  `weekly:<year>-W<week>`) per network with the post ids, written after **every single post**
  so a run that fails midway never posts the same thing again; threads per day per network
  (the cap); the last milestone announced. Before a thread is sent to a network it is marked
  `pending` (saved, fsynced); the mark is cleared once the network has answered every request.
  A mark left behind means a run was killed or timed out while posting, when a post may or may
  not have gone out (Bluesky has no idempotency key): that thread is **never retried** on that
  network; check the account, and delete the entry from `pending` to retry it. An error answer
  (HTTP 4xx/5xx) means the post wasn't made: the mark is cleared and the next run tries again
  (unless part of the thread went out, which is recorded). A live run holds an exclusive lock
  (`<state>.lock`), so two runs (a manual Job during the CronJob's) can't both post. A failure on
  one network doesn't stop the other; the run exits 1 so the Job shows it.
- **Credentials** come only from the environment, go only to `https` endpoints (an `http`
  `SAGE_SOCIAL_BSKY_PDS` or `SAGE_SOCIAL_MASTODON_BASE` is refused), and are never logged or
  written to the state file (the clients' `repr` leaves them out; errors are logged as the
  HTTP status only).

## Open question: OpenStax

Found while checking the drafts (2026-12-12): OpenStax's book pages now carry, under
"Citation/Attribution", *"This book may not be used in the training of large language models or
otherwise be ingested into large language models or generative AI offerings without OpenStax's
prior written permission."* The Physics book adds that it may be reused "only for noncommercial
purposes" and must be credited to the Texas Education Agency, while its licence link is CC BY
4.0. This is wider than the poster: the Observatory reads OpenStax books onto its courses shelf
(`data/observatory/sources/`). The poster excludes OpenStax for now; whether the Observatory
should keep reading it (or ask OpenStax) is the owner's call.
