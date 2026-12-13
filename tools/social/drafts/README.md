# SAGE social drafts

Made 2026-12-12 22:46 CST from http://127.0.0.1:18577/live (dry run; nothing posted).

- [2026-12-03-til.md](2026-12-03-til.md): 3 facts from 100 sources read that day
- [2026-12-04-til.md](2026-12-04-til.md): 3 facts from 22 sources read that day
- [2026-12-05-til.md](2026-12-05-til.md): no fact passed the checks (0 sources)
- [2026-12-06-til.md](2026-12-06-til.md): 3 facts from 200 sources read that day
- [2026-12-07-til.md](2026-12-07-til.md): 3 facts from 100 sources read that day
- [2026-12-08-til.md](2026-12-08-til.md): 3 facts from 73 sources read that day
- [2026-12-09-til.md](2026-12-09-til.md): 3 facts from 100 sources read that day
- [weekly.md](weekly.md)
- [milestone.md](milestone.md)
- [milestone-1m.md](milestone-1m.md)

How these were made: the `feature/observatory-recent` build (b932acb, which serves `/api/recent`)
ran locally against a copy of the 2026-12-10 store snapshot, with learning effectively off
(nothing fetched), and `poster.py --base http://127.0.0.1:18577/live drafts --days 7 --today 2026-12-09`.
Every quote above was checked against its original page at the time (`verify.py`): the
Dec 9 thread originally quoted Wikipedia's "IPv4 … has been in use since 1983", which the
article has since changed, so that fact was dropped and the next one used. OpenStax is no longer
quoted (docs/SOCIAL.md), so Dec 6 now comes from the news fallback (USGS releases). The snapshot
ends on Dec 9, so the week is Dec 3–9; nothing was learned on Dec 5 (no post that day).
"N sources" is capped at 100 per request (200 when the fallback shelves were read too). The
milestone sample uses that snapshot's count (464,446 memories → next is 500,000). Regenerate
against the live site once it serves `/api/recent`: `python3 tools/social/poster.py drafts --days 7`.
