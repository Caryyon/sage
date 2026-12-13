# tools/social — SAGE's social poster

"Today I learned", milestones and "what I read this week", from the public Observatory API to
Bluesky and Mastodon. Dry run by default. Standard library only (Python 3.10+).

```sh
python3 tools/social/poster.py run                 # what would be posted now
python3 tools/social/poster.py drafts --days 7     # sample posts → drafts/
python3 -m unittest discover -s tools/social -v    # tests
```

| file | |
|------|---|
| `poster.py` | the command line, the state file, picking facts, planning a run |
| `observatory.py` | reading the public API (`/api/status`, `/api/recent`; snapshot header + search as a fallback) |
| `text.py` | grapheme counting, light trimming, sentences, the content filter, scoring a fact |
| `compose.py` | the posts, rendered for Bluesky (facets, link card) and Mastodon |
| `backends.py` | Bluesky (AT Protocol) and Mastodon clients |
| `verify.py` | checking each quote against its original page right before it is posted |
| `Dockerfile`, `k8s/*.example.yaml` | the image, an example daily CronJob and Secret (not applied) |
| `drafts/` | a week of sample posts (from a store snapshot), for review |

Accounts, credentials and deployment: [docs/SOCIAL.md](../../docs/SOCIAL.md).
