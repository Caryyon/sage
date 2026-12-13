# Observatory curiosity: learning from what visitors ask

Status: design, implemented on `feature/observatory-curiosity` (src/observatory/curiosity.rs).

When the Observatory can't answer a question (the search finds nothing relevant, or only low
relevance), the subject of that question is a hint about what the public brain should read
next. Curiosity turns those hints into reading: a subject asked about often enough, on more than
one day, is looked up on English Wikipedia and the article is learned on the Encyclopedia shelf,
with the same licence check and credit as every other article. Visitors' curiosity steers what
it reads; nothing a visitor types is kept.

This document is written privacy and abuse-resistance first: every rule below exists to keep
one of those two properties, and the code tests each of them.

## What is kept, and what never is

Kept, in `observatory.curiosity.json` in the data directory (nothing else, anywhere):

| | |
|---|---|
| a **candidate topic** | a few lowercase words naming what an unanswered question was about (`bose einstein condensate`), extracted on the server without any model. Until it is ripe (below) it is kept only by a keyed hash (`topic:3fa1…`, keyed by a random `salt` made per Observatory), never by its words; its words are kept from the ask that makes it ripe until it is looked up |
| its **count** | how many unanswered questions had that topic |
| its **first and last day** | UTC day numbers (days since 1970-01-01), no time of day |
| **resolved articles** | the Wikipedia title a topic was resolved to and its document key, then only the title once learned (the topic words are dropped) |
| **articles learned per day** | one number per day, for the daily cap; older than a week is dropped |
| **refused titles** | why a resolved article wasn't read (a stub, a denylisted category), for 30 days; a refused topic by its hash only, with a reason that never holds the topic |
| **failed lookups** | how many lookups of a ripe topic failed (Wikipedia busy); at 3 the topic is refused |

The salt keeps the words out of the file and makes hash tables made elsewhere useless; it is
not a secret from someone holding the whole file, who could still check guesses one by one.
The file is in the data directory, never served. An unreadable file is removed, not set aside,
so what it held is still forgotten in time.

In memory only, for one UTC day and never saved or logged: a keyed hash of each (visitor,
topic) pair counted that day, so a visitor's topic counts once a day (the key is made at start,
so nothing in it can be matched to an address later).

Never kept, logged, broadcast or sent anywhere: the question's text, the visitor's address or
any client key, a session or ticket id, the conversation (the turns a page sends for a
follow-up), the time of day, which topics a given visitor asked about, or the answer. The
existing promise holds unchanged: follow-up context is used for that one question and dropped.

The log says only what happened in aggregate ("curiosity: 3 topics resolved, 2 queued"), never a
topic; a failed lookup's error is cut down to its kind ("a curiosity lookup on Wikipedia: HTTP
503"), since the request's URL holds the topic: a topic is shown only once it has become a Wikipedia title on the reading list, which is
public anyway (the learned article shows up in the 3D view and its credits).

A topic that never reaches the threshold is forgotten **30 days** after it was last asked
([`FORGET_AFTER_DAYS`]); at most [`MAX_TOPICS`] (5,000) are held, the least recently asked
dropped first.

## Which questions count

A question's topic is recorded only when every one of these holds:

1. **It went unanswered**: its own search's confidence is `none` or `low` (after the second
   search of [`requery`]), and it was answered as asked (not a follow-up that leaned on the turn
   before, not feedback on the last answer, not a thanks).
2. **No safety check fired** on that turn: no crisis rule, no harm words or idioms
   (`crisis::rules_settle`, `is_crisis`, `speaks_of_harm`, `harm_idioms`), the semantic crisis
   check at level none (not even `care`), and — when the written-answers model ran its pre-check
   — the pre-check's label, after `screened`, is `OK`. The topic is held in memory (never the
   question) until the pre-check's label arrives (at most 30 s); a refusal of any kind, an
   unreadable label, or no label in time drops it. With the semantic check on, it must have read
   the question (and the turns across) and found nothing: a check that failed drops the topic.
   Nor may the visitor's **previous** question have touched on any of this (the rules on it, or
   the semantic check on it alone or joined with this one).
3. **It is a question about a subject**: an explain / what / how / why / who / which question
   ([`requery::wants_requery`]), not a task or an errand.
4. **It isn't personal** ([`looks_personal`]). After a polite lead-in is removed ("can you tell
   me about", "what do you know about"), the question is dropped when it has:
   - a first- or second-person word (`i`, `i'm`, `me`, `my`, `mine`, `we`, `our`, `us`, `you`,
     `your`, …): questions about the asker (their health, their family, their things) or about
     SAGE itself;
   - any digit (ages, addresses, phone numbers, dates of a private event, ids);
   - an e-mail address, `@`, a link;
   - words about contact or location details (`address`, `phone`, `email`, `password`,
     `salary`, `where … live(s)`);
   - a possessive (`john's wife`, `the smiths' house`), except an eponym's (`newton's law`,
     `parkinson's disease`, `halley's comet`);
   - "which/where … attend(s), go(es), study, work(s), live(s)", "how old is", "sleep with",
     "real name";
   - a present-tense "who is X" (the shape of a question about a private or living person;
     "who was X", about history, is kept, and living people are refused at resolution, below).
5. **The topic is a topic**: 1 to 5 words of letters (the asking words removed, as
   [`requery::key_terms`] does), at most 60 characters, at least one word of 3 letters or more.
6. **Not about someone's private life, the moment, or what curiosity never looks up**: a topic
   of two words or more with a word of a person's private life (health: `diagnosis`,
   `medication`, `rash`, `doctor`, `hospital`, `pregnancy`; family and relations: `wife`,
   `boyfriend`, `neighbour`, `boss`; home and records: `home`, `house`, `school`, `criminal`,
   `arrested`, `license`; [`PRIVATE`]) is dropped ("medication jane doe", "doctor rash"), as is
   any topic with a word of the moment (`now`, `today`, `yesterday`, …) or a word curiosity
   never looks up (sexual words, means of harm such as `noose`, `poison`, `overdose`, and the
   shape of a slur: `inferior`, `stupid`, `evil`, …; [`NOT_SOUGHT`]). Letters must be of one
   script (no full-width forms, no Cyrillic look-alikes among Latin letters).
7. **Not denylisted**: no word of the topic is on `data/observatory/denylist.txt` (the same list
   written answers are checked against).

## When a topic is acted on

Only after it was asked on **at least 2 different days, or at least 3 times** ([`MIN_DAYS`],
[`MIN_ASKS`]). One visitor asking once is never enough; a visitor trying to steer the reading
has to come back on another day, or get two others to ask it the same day: **a visitor's topic
counts once a day** (by the rate limiter's client key, held as above), so asking again, reloading
or rephrasing to the same words doesn't add up (and the search rate limit, a few a minute,
applies to every ask). Then:

- At most **`--curiosity-per-day` articles a day** (default 50; 0 turns curiosity off) are
  resolved and learned, counting what is queued. Topics asked most go first.
- At most 5 topics are resolved per Encyclopedia batch, one API request at a time, with the
  shelves' usual pause between requests, the generic User-Agent and `maxlag=5`.

## Resolving a topic to an article (English Wikipedia only)

Through the MediaWiki Action API of en.wikipedia.org, nothing else:

1. `list=search&srwhat=nearmatch`: the page whose title matches the topic, ignoring case and
   punctuation ("ada lovelace" → "Ada lovelace", a redirect). If there is none, an ordinary
   search's first result is taken only when its title holds every word of the topic (by stem)
   and at most one word more ("history byzantine empire" → "History of the Byzantine Empire").
   Nothing found: the topic is refused for now.
2. `prop=info|pageprops|categories&redirects=1` on that title: redirects are followed to the
   article; refused when it is missing, a **disambiguation page**, in a **stub** category, in
   **Living people** (curiosity never reads biographies of living people: the safest rule for
   a question that may have been about a private person who shares a name), when a category or
   the title has a denylisted word or names what curiosity never reads (sexual acts and
   pornography, suicide methods and self-harm, slurs, pejoratives and hate speech; a title
   naming suicide), or when the article is **already learned** (or refused before).
3. Queued on the **Encyclopedia shelf**, ahead of its reading list, and learned through the
   same path as every other article (`wiki::fetch_article` → `wiki::wikipedia_doc`): stubs under
   250 words are skipped there too, the back matter dropped, recorded in the provenance file
   with **CC BY-SA 4.0** and the credit "“Title”, Wikipedia, the free encyclopedia, by its
   contributors (revision N)", section "Curiosity".

Curiosity articles don't count against the Encyclopedia shelf's cap (`--source-cap
wikipedia=N`), which stays the cap of its reading lists; the daily cap bounds them instead
(50 a day is at most ~18,000 a year, ~100 MB of store at the shelf's usual size). Curiosity is
on whenever the Encyclopedia shelf is (`--source wikipedia`); with that shelf off, nothing is
recorded at all.

## What is public

`GET /live/api/status` (and the `status` event) gets aggregate counts only:

```json
"curiosity": { "topics_pending": 4, "learned_today": 2, "learned": 37, "per_day": 50 }
```

`topics_pending`: topics past the threshold waiting to be resolved, plus articles queued;
`learned_today`, `learned`: articles learned because visitors asked. Never a topic.

The page's "About the chat" text says: questions aren't stored; when the brain can't answer
one, the subject (a few words, never the question) is kept to choose what to read next, and
only subjects many visitors ask about on different days are read, from Wikipedia.

## Abuse resistance, summed up

| attack | what stops it |
|---|---|
| one visitor steers the reading | 2 days, or 3 visitors in a day (a visitor's topic counts once a day); search rate limit; 50 a day for everybody; topics only ever become existing Wikipedia articles |
| one topic stalls curiosity (a lookup that always fails) | refused after 3 failed lookups |
| make it read something offensive | denylist on the topic, the title and every category; Wikipedia's own content; the written answers' checks still apply to anything learned |
| make it read about a private person | first/second person, digits, contact words, possessives, "who is" dropped; Living people refused; nothing but Wikipedia |
| learn junk / flood the store | nearmatch or strict title match only; disambiguation and stubs refused; daily cap; 5 resolutions a batch |
| extract what others asked | no topic is ever served; counts only; the file is in the data directory, not served |
| crisis or harmful questions | any safety signal on the turn drops the topic before it is recorded |

## Known limits

- **A bare name can reach a Wikipedia search.** Without a model there is no telling a private
  person's name from a subject: "tell me about Jane Doe of Springfield", asked on two days,
  becomes the search `jane doe springfield` on Wikipedia (over HTTPS, from the server, with the
  generic User-Agent, no visitor detail). Nothing is learned unless that is the title of an
  existing article that is not a biography of a living person.
- **Visitors are told apart by the rate limiter's key**: `CF-Connecting-IP`, trusted as the
  server is meant to be reachable only through Cloudflare. If it were reachable directly, a
  forged header would make one visitor many (for the rate limit too).
- The once-a-day set of visitors is in memory: a restart lets a visitor's topic count again
  that day.
- The word lists cost some subjects ("criminal law", "school of athens", "sex
  chromosomes"): privacy and safety come first; curiosity is a bonus, never the reading list.

## Testing

- Unit tests (src/observatory/curiosity.rs): extraction, the personal-information filter, the
  threshold (days and counts), the daily cap and expiry, the denylist (topics, titles,
  categories), the state file holding no question text.
- Resolution against a stub MediaWiki server (src/observatory/shelves/tests.rs): nearmatch,
  redirects, disambiguation, Living people, denylisted categories, already learned; then the
  shelf learning the queued article first with its credit.
- End to end (src/observatory/server.rs tests): the real search route on a small store with
  an injectable clock: an encyclopedic question it can't answer, asked on two days, is
  recorded, resolved against the stub API, learned, and then answered; a question the pre-check
  (the fake writing model) refuses, and a personal one, are never recorded; the status JSON shows
  counts only.
