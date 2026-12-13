"""Tests for the social poster: python3 -m unittest discover -s tools/social -v"""

from __future__ import annotations

import contextlib
import datetime as dt
import gzip
import io
import json
import os
import struct
import sys
import tempfile
import unittest
import urllib.error

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import compose  # noqa: E402
import poster  # noqa: E402
from backends import Bluesky, Mastodon  # noqa: E402
from compose import Fact, Link, Post, fact_post, milestone_post, short_url, til_thread, weekly_post  # noqa: E402
from observatory import Observatory, Source, read_snapshot_header  # noqa: E402
from text import best_sentence, clean, fact_score, graphemes, mastodon_length, sensitive, sentences  # noqa: E402

CAVE = (
    "In archaeology, cave paintings are a type of parietal art, found on the wall or ceilings of caves. "
    "The oldest known cave painting is a red hand stencil in Maltravieso cave, Cáceres, Spain, dated to more than 64,000 years ago. "
    "It was made by a Neanderthal."
)


def fact(**kw) -> Fact:
    base = dict(
        sentence="The oldest known cave painting is a red hand stencil in Maltravieso cave, Spain, made more than 64,000 years ago.",
        title="Cave painting",
        origin="wikipedia:Cave_painting",
        url="https://en.wikipedia.org/wiki/Cave_painting",
        license="CC BY-SA 4.0",
        shelf="encyclopedia",
    )
    base.update(kw)
    return Fact(**base)


class Length(unittest.TestCase):
    def test_graphemes(self):
        self.assertEqual(graphemes("hello"), 5)
        self.assertEqual(graphemes("é"), 1, "combining accent")
        self.assertEqual(graphemes("👍🏽"), 1, "skin tone")
        self.assertEqual(graphemes("👨‍👩‍👧"), 1, "ZWJ family")
        self.assertEqual(graphemes("🇺🇸🇫🇷"), 2, "flags are pairs")
        self.assertEqual(graphemes("❤️"), 1, "variation selector")
        self.assertEqual(graphemes("a\nb"), 3)

    def test_mastodon_counts_urls_as_23(self):
        self.assertEqual(mastodon_length("see https://example.com/" + "x" * 100), 4 + 23)


class Cleaning(unittest.TestCase):
    def test_light_trimming_only(self):
        self.assertEqual(clean("Ochre[3] is a **clay** pigment[citation needed]."), "Ochre is a clay pigment.")
        self.assertEqual(clean("Lascaux (/læsˈkoʊ/; French: grotte) is a cave."), "Lascaux is a cave.")
        self.assertEqual(clean("See [the cave](https://x.org) now"), "See the cave now")
        self.assertEqual(clean("Paris (the capital) is big."), "Paris (the capital) is big.", "ordinary brackets stay")

    def test_sentences(self):
        s = sentences(CAVE)
        self.assertEqual(len(s), 3)
        self.assertTrue(s[1].startswith("The oldest"))
        self.assertEqual(len(sentences("Dr. Smith met Mr. Jones in St. Louis. Then they left.")), 2)
        self.assertEqual(len(sentences("J. R. R. Tolkien wrote books. He was British.")), 2)
        self.assertEqual(sentences("… cut mid-way. A whole sentence here. And a cut one …"), ["A whole sentence here."])


class Filtering(unittest.TestCase):
    def test_sensitive_topics(self):
        cases = {
            "He died by suicide in 1890.": "crisis",
            "The massacre of the villagers.": "violence",
            "A war broke out.": "violence",
            "Its sexual behaviour is unusual.": "sexual",
            "The earthquake destroyed the town.": "death",
            "Over 200 deaths were recorded.": "death",
            "Jane Doe (born 4 May 1970) is a lawyer.": "person",
            "John Smith is an American actor and producer.": "person",
        }
        for text, want in cases.items():
            self.assertEqual(sensitive(text), want, text)
        for ok in ("Honeybees can recognise human faces.", "The oldest known cave painting is a red hand stencil.", "Warsaw is a city."):
            self.assertIsNone(sensitive(ok), ok)

    def test_fact_must_stand_alone(self):
        self.assertIsNone(fact_score("It was made by a Neanderthal more than 64,000 years ago in Spain."), "leading pronoun")
        self.assertIsNone(fact_score("You can see the cave paintings in many places in southern France today."), "second person")
        self.assertIsNone(fact_score("Short one."), "too short")
        self.assertIsNone(fact_score("x" * 300 + "."), "too long")
        self.assertIsNone(fact_score("The formula $e=mc^2$ relates mass and energy in special relativity."), "maths")
        self.assertIsNone(fact_score("Visit https://example.com for the full list of cave paintings in Europe."), "url")
        self.assertIsNone(fact_score("the oldest cave painting is a red hand stencil in Spain, very old."), "lowercase start")
        self.assertIsNone(fact_score("The oldest cave painting is a red hand stencil in Spain, very old"), "no full stop")
        self.assertIsNone(fact_score("The battle of the caves was fought by two armies over many long years."), "violence")

    def test_surprising_beats_plain(self):
        plain = fact_score("Cave paintings are a type of parietal art found on the walls of caves.", "Cave painting")
        surprising = fact_score("The oldest known cave painting is a red hand stencil, made more than 64,000 years ago.", "Cave painting")
        hedged = fact_score("The oldest known cave painting may be a red hand stencil, made more than 64,000 years ago.", "Cave painting")
        self.assertGreater(surprising, plain)
        self.assertGreater(surprising, hedged)

    def test_best_sentence(self):
        s, score = best_sentence([CAVE], "Cave painting")
        self.assertTrue(s.startswith("The oldest known cave painting"), s)
        self.assertGreater(score, poster.MIN_FACT_SCORE)

    def test_titles(self):
        for bad in ("List of caves", "1987", "Mercury (disambiguation)", "Category:Caves", "Suicide prevention", "Battle of Hastings"):
            self.assertFalse(poster.title_ok(bad), bad)
        self.assertTrue(poster.title_ok("Cave painting"))


class Selecting(unittest.TestCase):
    def src(self, origin, title, passages, url="https://en.wikipedia.org/wiki/X", shelf=""):
        return Source(title, origin, 100, 3, shelf, {"url": url, "license": "CC BY-SA 4.0"}, passages)

    def test_pick_facts(self):
        good = self.src("wikipedia:Cave_painting", "Cave painting", [CAVE])
        living = self.src("wikipedia:Jane_Doe", "Jane Doe", ["Jane Doe (born 4 May 1970) is the first person to swim the whole Danube river, over 2,800 km."])
        violent = self.src("wikipedia:Siege", "The Great Siege", ["The siege lasted 900 days and the city was attacked daily by guns."])
        no_link = self.src("wikipedia:Ochre", "Ochre", [CAVE.replace("cave painting", "ochre painting")], url="http://insecure")
        used = self.src("wikipedia:Used", "Used", [CAVE])
        book = self.src("gutenberg:11", "Alice", [CAVE])
        filled = []
        facts = poster.pick_facts([good, living, violent, no_link, used, book], filled.append, {"wikipedia:Used"}, seed="2026-12-12")
        self.assertEqual([f.origin for f in facts], ["wikipedia:Cave_painting"])
        self.assertNotIn(book, filled, "books are not a TIL shelf")
        self.assertNotIn(used, filled, "never quoted twice")
        f = facts[0]
        self.assertIn("64,000 years ago", f.sentence)
        self.assertIn(f.sentence.rstrip("."), CAVE, "quoted, not rewritten")

    def test_reproducible_by_day(self):
        srcs = [self.src(f"wikipedia:S{i}", f"Subject {i}", [CAVE.replace("cave painting", f"subject {i} painting")]) for i in range(30)]
        a = poster.pick_facts(srcs, lambda s: None, set(), seed="2026-12-12", max_candidates=5)
        b = poster.pick_facts(srcs, lambda s: None, set(), seed="2026-12-12", max_candidates=5)
        self.assertEqual([f.origin for f in a], [f.origin for f in b])
        self.assertEqual(len(a), 3)


class Posts(unittest.TestCase):
    def test_facets_are_utf8_byte_offsets(self):
        p = Post(["Café “ü” → ", Link("https://en.wikipedia.org/wiki/Caf%C3%A9_au_lait_and_a_very_long_path_indeed")])
        text, facets = p.bluesky()
        f = facets[0]
        b = text.encode("utf-8")
        shown = b[f["index"]["byteStart"] : f["index"]["byteEnd"]].decode("utf-8")
        self.assertEqual(shown, short_url("https://en.wikipedia.org/wiki/Caf%C3%A9_au_lait_and_a_very_long_path_indeed"))
        self.assertTrue(shown.endswith("…") and len(shown) <= compose.LINK_DISPLAY)
        self.assertEqual(f["features"][0]["uri"], "https://en.wikipedia.org/wiki/Caf%C3%A9_au_lait_and_a_very_long_path_indeed")
        self.assertIn("https://en.wikipedia.org/wiki/Caf%C3%A9", p.mastodon(), "Mastodon shows the whole URL")

    def test_fact_post_fits_and_credits(self):
        p = fact_post(fact(), 1, 3)
        text, facets = p.bluesky()
        self.assertLessEqual(graphemes(text), 300)
        self.assertLessEqual(mastodon_length(p.mastodon()), 500)
        self.assertIn("Cave painting · Wikipedia (CC BY-SA 4.0)", text)
        self.assertIn("“The oldest known cave painting", text)
        self.assertEqual(facets[0]["features"][0]["uri"], "https://en.wikipedia.org/wiki/Cave_painting")
        rec = p.bluesky_record(dt.datetime(2026, 12, 12, 16, 17, tzinfo=dt.timezone.utc))
        self.assertEqual(rec["embed"]["$type"], "app.bsky.embed.external")
        self.assertEqual(rec["embed"]["external"]["uri"], "https://en.wikipedia.org/wiki/Cave_painting")
        self.assertEqual(rec["createdAt"], "2026-12-12T16:17:00.000Z")

    def test_a_long_title_is_shortened_never_the_sentence(self):
        s = "The oldest known cave painting is a red hand stencil in Maltravieso cave in Cáceres, Spain, dated to more than sixty-four thousand years ago, by uranium-thorium."
        p = fact_post(fact(sentence=s, title="A " + "very " * 40 + "long title"), 2, 3)
        text, _ = p.bluesky()
        self.assertIn(s, text)
        self.assertLessEqual(graphemes(text), 300)
        self.assertIn("…", text.split("—")[1])

    def test_til_thread(self):
        posts = til_thread(dt.date(2026, 12, 12), [fact(), fact(origin="wikipedia:B")])
        self.assertEqual(len(posts), 3)
        self.assertIn("two things from what I read on Dec 12", posts[0].bluesky()[0])
        self.assertTrue(all(p.fits() for p in posts))
        self.assertTrue(posts[1].bluesky()[0].startswith("1/2 "))

    def test_milestones(self):
        self.assertEqual(compose.next_milestone(600_000), 700_000)
        self.assertEqual(compose.next_milestone(0), 100_000)
        p = milestone_post(700_000, 14_240)
        self.assertIn("700,000 memories from 14,240 sources", p.bluesky()[0])
        self.assertTrue(p.fits())
        m = milestone_post(1_000_000)
        self.assertIn("One million memories", m.bluesky()[0])
        self.assertTrue(m.fits())
        self.assertEqual(m.bluesky()[1][0]["features"][0]["uri"], compose.LIVE_URL)

    def test_weekly(self):
        by = {"books": {"sources": 12, "memories": 9000}, "encyclopedia": {"sources": 1834, "memories": 80000}, "news": {"sources": 1, "memories": 2}}
        p = weekly_post(by, 89002, dt.date(2026, 12, 13))
        text = p.bluesky()[0]
        self.assertIn("1,847 sources, 89,002 new memories", text)
        self.assertLess(text.index("encyclopedia"), text.index("books"), "largest first")
        self.assertIn("1 news story", text)
        self.assertTrue(p.fits())
        # Many shelves still fit (rows are dropped if needed).
        many = {k: {"sources": 10_000 + i, "memories": 1} for i, k in enumerate(compose.SHELVES)}
        self.assertTrue(weekly_post(many, 10**7, dt.date(2026, 12, 13)).fits())


class Api(unittest.TestCase):
    def snapshot_bytes(self):
        header = json.dumps({"format": 1, "sources": [
            {"title": "Cave painting", "origin": "wikipedia:Cave_painting", "learned_at": 5, "chunks": 4, "color": "#fff"},
            {"title": "x", "origin": "unknown", "learned_at": 5, "chunks": 1, "color": "#fff"},
        ]}).encode()
        pad = b"\0" * ((4 - len(header) % 4) % 4)
        return b"SGOB" + struct.pack("<II", 1, len(header)) + header + pad + struct.pack("<I", 0) + os.urandom(100000)

    def test_snapshot_header_plain_and_gzip(self):
        raw = self.snapshot_bytes()
        for gz, body in ((False, raw), (True, gzip.compress(raw))):
            r = io.BytesIO(body)
            h = read_snapshot_header(r.read, gz)
            self.assertEqual(h["sources"][0]["origin"], "wikipedia:Cave_painting")
            self.assertLess(r.tell(), len(body) if gz else 70000, "doesn't read the whole body")

    def test_fallback_and_search_pacing(self):
        calls, sleeps = [], []
        snap = gzip.compress(self.snapshot_bytes())

        class Resp(io.BytesIO):
            def __init__(self, b, h=None):
                super().__init__(b)
                self.headers = h or {}

            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        def opener(req, timeout):
            calls.append((req.get_method(), req.full_url, req.get_header("User-agent")))
            if "/api/recent" in req.full_url:
                raise urllib.error.HTTPError(req.full_url, 404, "nf", {}, None)
            if req.full_url.endswith("/api/snapshot"):
                return Resp(snap, {"Content-Encoding": "gzip"})
            if req.full_url.endswith("/api/search"):
                hit = {"origin": "wikipedia:Cave_painting", "snippet": CAVE, "doc": {"url": "https://en.wikipedia.org/wiki/Cave_painting", "license": "CC BY-SA 4.0"}}
                other = {"origin": "wikipedia:Other", "snippet": "Other text.", "doc": {"url": "https://o", "license": "x"}}
                return Resp(json.dumps({"hits": [other, hit]}).encode())
            raise AssertionError(req.full_url)

        with tempfile.TemporaryDirectory() as cache:
            obs = Observatory("https://example.test/live", cache_dir=cache, search_pause=15, opener=opener, sleep=sleeps.append)
            r = poster.Reader(obs)
            srcs = r.sources(0, 10, ["encyclopedia"])
            self.assertEqual([s.origin for s in srcs], ["wikipedia:Cave_painting"], "unknown origins dropped")
            r.fill(srcs[0])
            self.assertEqual(srcs[0].passages, [CAVE], "only the source's own hits")
            self.assertEqual(srcs[0].doc["license"], "CC BY-SA 4.0")
            s2 = Source("Cave painting", "wikipedia:Cave_painting", 5)
            obs.fill_by_search(s2)  # cached: no second request
            self.assertEqual(sum(1 for c in calls if c[1].endswith("/api/search")), 1)
            by, mem = r.counts(0, 10)
            self.assertEqual((by, mem), ({"encyclopedia": {"sources": 1, "memories": 4}}, 4))
        self.assertTrue(all(c[2] == "SAGE-observatory/0.7 (+https://whatssage.ai/live)" for c in calls))
        self.assertEqual(sum(1 for c in calls if "/api/recent" in c[1]), 1, "the missing route is asked once")


class Backends(unittest.TestCase):
    def test_bluesky_thread(self):
        sent = []

        class Resp(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        def opener(req, timeout):
            body = json.loads(req.data)
            sent.append((req.full_url, req.get_header("Authorization"), body))
            if req.full_url.endswith("createSession"):
                return Resp(json.dumps({"accessJwt": "jwt", "did": "did:plc:abc"}).encode())
            n = len(sent)
            return Resp(json.dumps({"uri": f"at://did:plc:abc/app.bsky.feed.post/{n}", "cid": f"cid{n}"}).encode())

        b = Bluesky("whatssage.ai", "app-pass", opener=opener)
        posts = til_thread(dt.date(2026, 12, 12), [fact(), fact(origin="wikipedia:B")])
        got = []
        uris = b.post_thread(posts, lambda i, ref: got.append(ref))
        self.assertEqual(len(uris), 3)
        self.assertEqual(got, uris)
        self.assertEqual(sent[0][2], {"identifier": "whatssage.ai", "password": "app-pass"})
        self.assertIsNone(sent[0][1])
        recs = [s[2]["record"] for s in sent[1:]]
        self.assertTrue(all(s[1] == "Bearer jwt" for s in sent[1:]))
        self.assertNotIn("reply", recs[0])
        self.assertEqual(recs[1]["reply"]["root"]["uri"], uris[0])
        self.assertEqual(recs[2]["reply"]["parent"]["uri"], uris[1])
        self.assertEqual(recs[2]["reply"]["root"]["cid"], "cid2")

    def test_mastodon_thread(self):
        sent = []

        class Resp(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        def opener(req, timeout):
            sent.append((req.full_url, dict(req.header_items()), req.data.decode()))
            return Resp(json.dumps({"id": str(100 + len(sent))}).encode())

        m = Mastodon("https://bots.example.social/", "tok", opener=opener)
        ids = m.post_thread(til_thread(dt.date(2026, 12, 12), [fact()]), key="til:2026-12-12")
        self.assertEqual(ids, ["101", "102"])
        self.assertEqual(sent[0][0], "https://bots.example.social/api/v1/statuses")
        self.assertIn("visibility=public", sent[0][2])
        self.assertIn("visibility=unlisted", sent[1][2])
        self.assertIn("in_reply_to_id=101", sent[1][2])
        self.assertEqual(sent[0][1]["Authorization"], "Bearer tok")
        self.assertNotEqual(sent[0][1]["Idempotency-key"], sent[1][1]["Idempotency-key"])

    def test_no_credentials_no_backend(self):
        self.assertIsNone(Bluesky.from_env({}))
        self.assertIsNone(Mastodon.from_env({"SAGE_SOCIAL_MASTODON_BASE": "https://x"}))


class FakeCheck:
    """Stands in for verify.SourceCheck: no network; every quote is still on its page unless
    its URL is in `gone`."""

    gone: set[str] = set()
    calls: list[str] = []

    def __init__(self, *a, **k):
        pass

    def confirms(self, sentence, url):
        FakeCheck.calls.append(url)
        return url not in FakeCheck.gone


class NoNetwork(unittest.TestCase):
    def setUp(self):
        self._orig_check = poster.SourceCheck
        poster.SourceCheck = FakeCheck  # type: ignore[assignment,misc]
        FakeCheck.gone, FakeCheck.calls = set(), []

    def tearDown(self):
        poster.SourceCheck = self._orig_check  # type: ignore[misc]


class Running(NoNetwork):
    """The run command end to end, with a fake API and fake backends."""

    def setUp(self):
        super().setUp()
        self.tmp = tempfile.TemporaryDirectory()
        self.state_path = os.path.join(self.tmp.name, "state.json")

    def tearDown(self):
        self.tmp.cleanup()
        super().tearDown()

    def fake_reader(self, memories=682_021):
        class Obs:
            searches = 0

            def status(self):
                return {"memories": memories, "sources": 14_240}

        class R:
            obs = Obs()

            def sources(self, since, until, shelves):
                return [Source("Cave painting", "wikipedia:Cave_painting", since + 1, 3, "", {"url": "https://en.wikipedia.org/wiki/Cave_painting", "license": "CC BY-SA 4.0"}, [CAVE])]

            def fill(self, s):
                pass

            def counts(self, since, until):
                return {"encyclopedia": {"sources": 10, "memories": 100}}, 100

        return R()

    def test_plan_first_run_records_milestone_without_posting(self):
        state = poster.State.load(self.state_path)
        now = dt.datetime(2026, 12, 13, 10, 17, tzinfo=poster.TZ)  # a Sunday
        plans = poster.plan(self.fake_reader(), state, now, weekly_day=6)
        kinds = [p.kind for p in plans]
        self.assertEqual(kinds, ["milestone-init", "til", "weekly"])
        self.assertEqual(plans[0].record_only, 600_000)
        state.last_milestone = 600_000
        plans = poster.plan(self.fake_reader(700_001), state, now, weekly_day=6)
        self.assertEqual(plans[0].key, "milestone:700000")
        plans = poster.plan(self.fake_reader(699_999), state, now - dt.timedelta(days=1), weekly_day=6)
        self.assertEqual([p.kind for p in plans], ["til"], "no milestone, not the weekly day")

    def test_live_run_posts_once_and_respects_the_cap(self):
        posted = []

        class FakeBackend:
            name = "bluesky"

            def post_thread(self, posts, on_post, key=""):
                for i, _ in enumerate(posts):
                    posted.append((key, i))
                    on_post(i, f"at://x/{key}/{i}")

        orig_reader, orig_from_env, orig_m = poster.Reader, Bluesky.from_env, Mastodon.from_env
        reader = self.fake_reader()
        try:
            poster.Reader = lambda obs: reader  # type: ignore[assignment]
            Bluesky.from_env = classmethod(lambda cls, env=None: FakeBackend())  # type: ignore[assignment]
            Mastodon.from_env = classmethod(lambda cls, env=None: None)  # type: ignore[assignment]
            args = ["run", "--live", "--state", self.state_path, "--now", "2026-12-13T10:17:00-06:00"]
            self.assertEqual(poster.main(args), 0)
            first = list(posted)
            self.assertEqual({k for k, _ in first}, {"til:2026-12-13", "weekly:2026-W50"})
            with open(self.state_path) as f:
                st = json.load(f)
            self.assertEqual(st["last_milestone"], 600_000)
            self.assertIn("fact:wikipedia:Cave_painting", st["posted"])
            # Again: nothing new is posted (same keys; the fact is used).
            self.assertEqual(poster.main(args), 0)
            self.assertEqual(posted, first)
            # Dry run never posts, even with --live.
            self.assertEqual(poster.main(args + ["--dry-run"]), 0)
            self.assertEqual(posted, first)
            # The daily cap.
            os.remove(self.state_path)
            posted.clear()
            self.assertEqual(poster.main(args + ["--max-threads", "1"]), 0)
            self.assertEqual({k for k, _ in posted}, {"til:2026-12-13"})
        finally:
            poster.Reader, Bluesky.from_env, Mastodon.from_env = orig_reader, orig_from_env, orig_m  # type: ignore[assignment]


class Brand(unittest.TestCase):
    """The product may be renamed: the name and live link are settings, not constants."""

    def tearDown(self):
        compose.set_brand(compose.NAME, compose.LIVE_URL)

    def test_rename(self):
        compose.set_brand("Foresight", "https://example.org/live")
        posts = til_thread(dt.date(2026, 12, 12), [fact()])
        root = posts[0]
        self.assertEqual(root.bluesky()[1][0]["features"][0]["uri"], "https://example.org/live")
        self.assertIn("Foresight Observatory", root.card.title)
        self.assertIn("quoted by Foresight", posts[1].card.description)
        m = milestone_post(700_000, 1)
        self.assertIn("https://example.org/live", m.mastodon())
        for p in posts + [m]:
            self.assertNotIn("SAGE", p.mastodon() + p.card.title + p.card.description)
            self.assertNotIn("whatssage", p.mastodon() + p.card.url)

    def test_live_url_must_be_https(self):
        with self.assertRaises(ValueError):
            compose.set_brand(None, "http://example.org/live")

    def test_from_the_command_line(self):
        orig = poster.cmd_run
        try:
            poster.cmd_run = lambda a: 0  # type: ignore[assignment]
            poster.main(["--name", "Foresight", "--live-url", "https://example.org/live", "run"])
        finally:
            poster.cmd_run = orig  # type: ignore[assignment]
        self.assertEqual(compose.BRAND.name, "Foresight")
        self.assertEqual(compose.BRAND.live_url, "https://example.org/live")


class References(unittest.TestCase):
    def test_bibliography_entries_are_not_facts(self):
        for s in (
            "Crosby, Alfred W. The Columbian Exchange: Biological and Cultural Consequences of 1492.",
            "Smith, John (1999). A history of the very long and important thing in the world.",
            "A history of the Columbian exchange in the Atlantic world, Oxford University Press, 2004.",
        ):
            self.assertIsNone(fact_score(s), s)
        self.assertIsNotNone(fact_score("Paris, the capital of France, has been a major centre of finance for more than 300 years."))


class CourseBooksAndRespellings(unittest.TestCase):
    def test_instructions_and_headings_are_not_facts(self):
        for s in (
            "Consider a page called Arithmetic that only covers addition, or a page called Animals.",
            "Facilitation Notes: Students can complete the readings for this activity in class or for homework.",
            "The term Native XML database: has become popular since 1999, after Software AG released Tamino.",
            "The first chapter introduces the reader to the XML document, XML schema and XML stylesheet.",
        ):
            self.assertIsNone(fact_score(s), s)

    def test_respelled_pronunciations_are_trimmed(self):
        self.assertEqual(
            clean("Apuleius ( APP-yuu-LEE-əs), also called Lucius Apuleius Madaurensis, was a writer."),
            "Apuleius, also called Lucius Apuleius Madaurensis, was a writer.",
        )
        self.assertEqual(
            clean("P. G. Wodehouse ( WUUD-howss; 15 October 1881 – 14 February 1975) was an English writer."),
            "P. G. Wodehouse (15 October 1881 – 14 February 1975) was an English writer.",
        )
        self.assertEqual(clean("Hydrogen (H-1) is light."), "Hydrogen (H-1) is light.", "not a respelling")

    def test_quoted_as_it_stands(self):
        self.assertEqual(clean("Using Web services a .NET client can call Java , here ."), "Using Web services a .NET client can call Java, here.")

    def test_a_pronoun_early_on_needs_context(self):
        self.assertIsNone(fact_score("The information it presents is not obviously incorrect, and only suffers in certain details."))
        self.assertIsNone(fact_score("Exploring the systematic behavior of their interactions has revealed more about matter and energy."))
        self.assertIsNotNone(fact_score("When a computer has a Java bytecode interpreter, it can run any Java bytecode program anywhere."))


class DryRunByDefault(NoNetwork):
    def test_credentials_without_live_never_post(self):
        called = []

        class Boom:
            name = "bluesky"

            def post_thread(self, *a, **k):
                called.append(1)

        orig_reader, orig_b, orig_m = poster.Reader, Bluesky.from_env, Mastodon.from_env
        reader = Running.fake_reader(Running())
        with tempfile.TemporaryDirectory() as d:
            try:
                poster.Reader = lambda obs: reader  # type: ignore[assignment]
                Bluesky.from_env = classmethod(lambda cls, env=None: Boom())  # type: ignore[assignment]
                Mastodon.from_env = classmethod(lambda cls, env=None: Boom())  # type: ignore[assignment]
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    self.assertEqual(poster.main(["run", "--state", os.path.join(d, "s.json"), "--now", "2026-12-13T10:17:00-06:00"]), 0)
                self.assertEqual(called, [])
                self.assertFalse(os.path.exists(os.path.join(d, "s.json")), "a dry run writes no state")
                self.assertIn("Today I learned", buf.getvalue())
            finally:
                poster.Reader, Bluesky.from_env, Mastodon.from_env = orig_reader, orig_b, orig_m  # type: ignore[assignment]


class Verifying(unittest.TestCase):
    """Quotes are checked against the original before they are posted (verify.py)."""

    PAGE = (
        "<html><head><title>P. G. Wodehouse</title><style>p{}</style></head><body><p><b>Sir Pelham Grenville Wodehouse</b> "
        '(<span class="IPA">/ˈwʊdhaʊs/</span> <i>WUUD-howss</i>; 15 October 1881 – 14 February 1975) was an English writer '
        'and one of the most widely read humorists of the 20th century.<sup class="reference"><a href="#c1">[1]</a></sup></p>'
        "<p>Internet Protocol version 4 (IPv4) was the first standalone specification for the IP address, and has been first "
        "deployed in 1983 in the ARPANET.</p><p>The abundance of <math><semantics><msup><mrow></mrow><mn>14</mn></msup>"
        "<mtext>C</mtext><annotation-xml>14 C</annotation-xml></semantics></math> nuclei in them is greater.</p>"
        "<p>Apuleius (<span>/ˌæpjʊˈliːəs/</span> APP-yuu-LEE-əs), also called Lucius Apuleius Madaurensis (c. 124 – after "
        "170<sup>[1]</sup>), was a Numidian Latin-language prose writer.</p></body></html>"
    )

    def test_the_quote_must_still_be_there(self):
        from verify import contains_quote, page_text

        t = page_text(self.PAGE)
        for ok in [
            "Sir Pelham Grenville Wodehouse (15 October 1881 – 14 February 1975) was an English writer and one of the most widely read humorists of the 20th century.",
            "Apuleius, also called Lucius Apuleius Madaurensis (c. 124 – after 170), was a Numidian Latin-language prose writer.",
            "The abundance of 14 C nuclei in them is greater.",
            "Internet Protocol version 4 (IPv4) was the first standalone specification for the IP address, and has been first deployed in 1983 in the ARPANET.",
        ]:
            self.assertTrue(contains_quote(t, ok), ok)
        for gone in [
            # The article was edited since SAGE read it.
            "Internet Protocol version 4 (IPv4) was the first standalone specification for the IP address, and has been in use since 1983.",
            "Sir Pelham Grenville Wodehouse (15 October 1881 – 14 February 1976) was an English writer.",
            "Apuleius was a Numidian Latin-language prose writer.",
        ]:
            self.assertFalse(contains_quote(t, gone), gone)
        self.assertNotIn("p{}", t, "styles aren't text")

    def fake(self, pages, robots="User-agent: *\nDisallow: /w/\n"):
        calls, sleeps = [], []

        class Resp:
            def __init__(self, b):
                self.b = b

            def read(self, n=-1):
                return self.b

            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        def opener(req, timeout=None):
            calls.append(req.full_url)
            self.assertIn("SAGE-observatory", req.get_header("User-agent"))
            if req.full_url.endswith("/robots.txt"):
                return Resp(robots.encode())
            if req.full_url not in pages:
                raise urllib.error.HTTPError(req.full_url, 404, "Not Found", {}, io.BytesIO(b""))
            return Resp(pages[req.full_url].encode())

        from verify import SourceCheck

        return SourceCheck(opener=opener, pause=3.0, sleep=sleeps.append), calls, sleeps

    def test_fetched_politely_once(self):
        url = "https://en.wikipedia.org/wiki/P._G._Wodehouse"
        check, calls, sleeps = self.fake({url: self.PAGE})
        s = "The abundance of 14 C nuclei in them is greater."
        self.assertTrue(check.confirms(s, url))
        self.assertTrue(check.confirms(s, url))
        self.assertFalse(check.confirms("Nothing like this is on the page at all, anywhere.", url))
        self.assertEqual(calls, ["https://en.wikipedia.org/robots.txt", url], "robots.txt, then the page once")
        self.assertEqual(len(sleeps), 1, "a pause between requests")
        # Disallowed by robots.txt, not https, or gone: never confirmed.
        self.assertFalse(check.confirms(s, "https://en.wikipedia.org/w/index.php?title=X"))
        self.assertFalse(check.confirms(s, "http://en.wikipedia.org/wiki/X"))
        self.assertFalse(check.confirms(s, "https://en.wikipedia.org/wiki/Missing"))

    def test_pick_facts_skips_unconfirmed_and_excluded(self):
        sel = Selecting()

        def src(origin, url, lic="CC BY-SA 4.0", topic="cave painting"):
            return Source(origin.split(":")[1], origin, 100, 3, "", {"url": url, "license": lic}, [CAVE.replace("cave painting", topic)])

        srcs = [
            src("wikipedia:A", "https://en.wikipedia.org/wiki/A", topic="alpha painting"),
            src("wikipedia:B", "https://en.wikipedia.org/wiki/B", topic="beta painting"),
            src("openstax:physics/1", "https://openstax.org/books/physics/pages/1", lic="CC BY 4.0", topic="gamma painting"),
            src("wikibooks:NC", "https://en.wikibooks.org/wiki/NC", lic="CC BY-NC-SA 4.0", topic="delta painting"),
        ]
        asked = []

        def confirm(f):
            asked.append(f.origin)
            return f.origin != "wikipedia:A"

        facts = poster.pick_facts(srcs, lambda s: None, set(), seed="d", shelves=["encyclopedia", "courses"], confirm=confirm)
        self.assertEqual([f.origin for f in facts], ["wikipedia:B"])
        self.assertNotIn("openstax:physics/1", asked, "OpenStax is never quoted")
        self.assertNotIn("wikibooks:NC", asked, "nothing noncommercial")
        self.assertIn("wikipedia:A", asked)
        del sel


class CrashSafety(NoNetwork):
    """A run that stops mid-post never posts that thread again; two runs never overlap."""

    def setUp(self):
        super().setUp()
        self.tmp = tempfile.TemporaryDirectory()
        self.state_path = os.path.join(self.tmp.name, "state.json")
        self.orig = poster.Reader, Bluesky.from_env, Mastodon.from_env
        reader = Running.fake_reader(Running())
        poster.Reader = lambda obs: reader  # type: ignore[assignment]
        Mastodon.from_env = classmethod(lambda cls, env=None: None)  # type: ignore[assignment]
        self.posted = []
        self.args = ["run", "--live", "--state", self.state_path, "--now", "2026-12-12T10:17:00-06:00", "--weekly-day", "6"]

    def tearDown(self):
        poster.Reader, Bluesky.from_env, Mastodon.from_env = self.orig  # type: ignore[assignment]
        self.tmp.cleanup()
        super().tearDown()

    def backend(self, fail_at=None, exc=None):
        posted = self.posted

        class B:
            name = "bluesky"

            def post_thread(self, posts, on_post, key=""):
                for i, _ in enumerate(posts):
                    if i == fail_at:
                        raise exc
                    posted.append((key, i))
                    on_post(i, f"at://x/{key}/{i}")

        Bluesky.from_env = classmethod(lambda cls, env=None: B())  # type: ignore[assignment]

    def state(self):
        with open(self.state_path) as f:
            return json.load(f)

    def test_killed_mid_thread_is_never_reposted(self):
        # Killed after the root went out (KeyboardInterrupt stands in for SIGKILL: no cleanup).
        self.backend(fail_at=1, exc=KeyboardInterrupt())
        with self.assertRaises(KeyboardInterrupt):
            poster.main(self.args)
        self.assertEqual(self.posted, [("til:2026-12-12", 0)])
        self.assertIn("til:2026-12-12/bluesky", self.state()["pending"])
        # The next run (healthy network) doesn't touch it.
        self.backend()
        self.assertEqual(poster.main(self.args), 0)
        self.assertEqual(self.posted, [("til:2026-12-12", 0)])

    def test_killed_before_the_first_post_answered_is_not_retried(self):
        self.backend(fail_at=0, exc=TimeoutError("timed out"))
        self.assertEqual(poster.main(self.args), 1)
        self.assertIn("til:2026-12-12/bluesky", self.state()["pending"], "no answer: it may be out")
        self.backend()
        self.assertEqual(poster.main(self.args), 0)
        self.assertEqual(self.posted, [])

    def test_a_refusal_is_retried_next_time(self):
        self.backend(fail_at=0, exc=urllib.error.HTTPError("https://bsky.social/xrpc/x", 502, "Bad Gateway", {}, io.BytesIO(b"")))
        self.assertEqual(poster.main(self.args), 1)
        self.assertEqual(self.state()["pending"], {})
        self.backend()
        self.assertEqual(poster.main(self.args), 0)
        self.assertEqual(self.posted, [("til:2026-12-12", i) for i in range(2)])

    def test_two_runs_never_overlap(self):
        import fcntl

        self.backend()
        with open(self.state_path + ".lock", "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            self.assertEqual(poster.main(self.args), 1)
        self.assertEqual(self.posted, [])
        self.assertEqual(poster.main(self.args), 0)
        self.assertTrue(self.posted)

    def test_live_runs_always_verify(self):
        self.backend()
        self.assertEqual(poster.main(["--no-verify"] + self.args), 2)
        self.assertEqual(self.posted, [])
        FakeCheck.gone = {"https://en.wikipedia.org/wiki/Cave_painting"}
        self.assertEqual(poster.main(self.args), 0)
        self.assertEqual(self.posted, [], "the only fact is no longer on its page: no TIL")
        self.assertIn("https://en.wikipedia.org/wiki/Cave_painting", FakeCheck.calls)


class Credentials(unittest.TestCase):
    def test_https_only(self):
        with self.assertRaises(ValueError):
            Bluesky.from_env({"SAGE_SOCIAL_BSKY_HANDLE": "h", "SAGE_SOCIAL_BSKY_APP_PASSWORD": "p", "SAGE_SOCIAL_BSKY_PDS": "http://pds.example"})
        with self.assertRaises(ValueError):
            Mastodon.from_env({"SAGE_SOCIAL_MASTODON_BASE": "http://m.example", "SAGE_SOCIAL_MASTODON_TOKEN": "t"})

    def test_never_shown(self):
        b = Bluesky("sage.example", "app-pass-SECRET")
        m = Mastodon("https://m.example", "tok-SECRET")
        self.assertNotIn("SECRET", repr(b) + str(b) + repr(m) + str(m))

    def test_a_failed_login_logs_no_secret(self):
        def opener(req, timeout=None):
            raise urllib.error.HTTPError(req.full_url, 401, "Unauthorized", {}, io.BytesIO(b'{"error":"AuthenticationRequired"}'))

        orig = poster.Reader, Bluesky.from_env, Mastodon.from_env, poster.SourceCheck
        reader = Running.fake_reader(Running())
        with tempfile.TemporaryDirectory() as d:
            try:
                poster.Reader = lambda obs: reader  # type: ignore[assignment]
                poster.SourceCheck = FakeCheck  # type: ignore[assignment,misc]
                Bluesky.from_env = classmethod(lambda cls, env=None: Bluesky("sage.example", "app-pass-SECRET", opener=opener))  # type: ignore[assignment]
                Mastodon.from_env = classmethod(lambda cls, env=None: Mastodon("https://m.example", "tok-SECRET", opener=opener))  # type: ignore[assignment]
                err = io.StringIO()
                with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                    rc = poster.main(["run", "--live", "--state", os.path.join(d, "s.json"), "--now", "2026-12-12T10:17:00-06:00"])
                self.assertEqual(rc, 1)
                self.assertIn("HTTP 401", err.getvalue())
                self.assertNotIn("SECRET", err.getvalue())
                with open(os.path.join(d, "s.json")) as f:
                    self.assertNotIn("SECRET", f.read(), "the state file holds no secret")
            finally:
                poster.Reader, Bluesky.from_env, Mastodon.from_env, poster.SourceCheck = orig  # type: ignore[assignment,misc]


class NewsTone(unittest.TestCase):
    """Found in the 2026-12-06 drafts: a press-call transcript naming a reporter, on an Ebola
    outbreak, nearly became a "Today I learned"."""

    def test_press_calls_and_outbreaks_are_skipped(self):
        self.assertIsNone(fact_score("The first question in the queue is from Melody Schreiber with Guardian U.S. Your line is now open."))
        self.assertIsNone(fact_score("Your line is now open, and the operator will take the first question from the queue."))
        self.assertIsNone(fact_score("We expect the new satellite to reach its final orbit some time early in the next year."))
        self.assertEqual(sensitive("Update on Ebola Outbreak in the Democratic Republic of the Congo"), "death")
        self.assertFalse(poster.title_ok("Transcript - Update on the agency's response"))
        self.assertIsNone(fact_score("Beginning about 6.6 million years ago, the sand within these lake deposits shows a clear Colorado River signature."))
        self.assertEqual(compose.short_licence("Public domain (US federal government work)"), "public domain")
        self.assertIn("(public domain)", fact_post(fact(license="Public domain (US federal government work)", origin="govnews:usgs/x")).mastodon())
        self.assertIsNotNone(fact_score("The US Geological Survey has provided continuous Earth observation data for more than 50 years."))


if __name__ == "__main__":
    unittest.main()
