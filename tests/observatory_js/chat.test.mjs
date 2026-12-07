// Unit tests of the Observatory chat's pure helpers (static/observatory/lib.js) and of its
// editable texts (static/observatory/about.json, questions.json).
// Run: node --test tests/observatory_js/   (also run by `cargo test --features observatory`)

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  CONTEXT_TURNS,
  clipText,
  contextTurn,
  declinedTurn,
  hitTitles,
  rewriteText,
  searchBody,
  withTurn,
  booksText,
  catalogIdsIn,
  normalizeMessage,
  phraseReply,
  pickSuggestions,
  pickText,
  quoteOf,
  richText,
  smallTalkIntent,
  sourceLabel,
  titleList,
} from '../../static/observatory/lib.js';

const about = JSON.parse(readFileSync(new URL('../../static/observatory/about.json', import.meta.url), 'utf8'));
const catalog = JSON.parse(readFileSync(new URL('../../static/observatory/questions.json', import.meta.url), 'utf8'));

// A seeded random source, for repeatable picks.
function seeded(seed = 1) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

test('greetings, thanks and questions about SAGE are answered by the page', () => {
  const cases = {
    hi: 'greeting',
    'Hi!': 'greeting',
    hello: 'greeting',
    'Hello there': 'greeting',
    'hey there': 'greeting',
    'hey there!!': 'greeting',
    'Hi SAGE': 'greeting',
    'good morning': 'greeting',
    'how are you?': 'greeting',
    thanks: 'thanks',
    'Thank you so much!': 'thanks',
    'thanks, SAGE': 'thanks',
    'ok thanks': 'thanks',
    'who are you?': 'who',
    'What are you?': 'who',
    'what is SAGE?': 'who',
    "what's sage": 'who',
    'Who are you, really?': 'who',
    'hi! who are you?': 'who',
    'hello, what is sage?': 'who',
    'are you an AI?': 'who',
    'what can you do?': 'can',
    'What can I ask you?': 'can',
    'sage, what can you do': 'can',
    help: 'can',
    'how does this work?': 'how',
    'How does this work': 'how',
    'what is this?': 'how',
    'what am I looking at?': 'how',
    'where is sage going?': 'plan',
    "Where's SAGE headed?": 'plan',
    'whats the plan with sage?': 'plan',
    "what's the plan with sage": 'plan',
    'what is next for sage?': 'plan',
    "what's next for SAGE?": 'plan',
    'what are your plans?': 'plan',
    'what are you reading': 'reading',
    'What are you reading right now?': 'reading',
    'which books have you read?': 'reading',
    'How many books have you read?': 'reading',
    "how many books have you read so far": 'reading',
    'what have you read so far?': 'reading',
  };
  for (const [text, intent] of Object.entries(cases)) assert.equal(smallTalkIntent(text), intent, text);
});

test('anything else is a question for the books', () => {
  for (const text of [
    'hi, who is Queequeg?',
    'Who is Queequeg?',
    'What does Captain Ahab want?',
    'what is love?',
    'what is the airspeed of a swallow?',
    'hello how does a whale breathe',
    'thanks! who is Ahab?',
    'how does Moby-Dick begin?',
    'what are you doing to Dracula',
    'who are the Morlocks?',
    'what is this book about?',
    'help me find the white whale',
    'where is the treasure?',
    'what is the plan in the Count of Monte Cristo?',
    'what can you tell me about Heathcliff?',
    'hi hi hi who is Pip',
    'sage',
    '',
    '   ',
    '?!',
    'hi '.repeat(40),
  ]) {
    assert.equal(smallTalkIntent(text), null, JSON.stringify(text));
  }
});

test('messages are normalised before matching', () => {
  assert.equal(normalizeMessage('  Hello,   THERE!! 👋 '), 'hello there');
  assert.equal(normalizeMessage('What’s the plan with SAGE?'), "what's the plan with sage");
  assert.equal(normalizeMessage("'quoted'"), 'quoted');
  assert.equal(normalizeMessage(null), '');
});

test('texts: a string, variants, or one per answer mode', () => {
  assert.equal(pickText('a'), 'a');
  assert.equal(pickText(['a', 'b'], 'quoted', () => 0.99), 'b');
  assert.equal(pickText(['a', 'b'], 'quoted', () => 0), 'a');
  assert.equal(pickText({ quoted: 'q', written: 'w' }, 'written'), 'w');
  assert.equal(pickText({ quoted: 'q' }, 'written'), 'q');
  assert.equal(pickText({ quoted: ['x'] }, 'quoted'), 'x');
  assert.equal(pickText(undefined), '');
  assert.equal(pickText([]), '');
});

test('rich text: italics and placeholders, put in as text', () => {
  assert.deepEqual(richText('From {book}, the closest passage:', { book: titleList(['Moby-Dick']) }), [
    { text: 'From ', em: false },
    { text: 'Moby-Dick', em: true },
    { text: ', the closest passage:', em: false },
  ]);
  assert.deepEqual(richText('a *b* c'), [
    { text: 'a ', em: false },
    { text: 'b', em: true },
    { text: ' c', em: false },
  ]);
  assert.deepEqual(richText('{books}, {missing}', { books: '3 books' }), [{ text: '3 books, {missing}', em: false }]);
  // Markup-looking words stay words.
  assert.deepEqual(richText('<b>{x}</b>', { x: '<i>' }), [{ text: '<b><i></b>', em: false }]);
  assert.deepEqual(titleList(['A', 'B', 'C']).map((s) => s.text).join(''), 'A, B and C');
  assert.deepEqual(titleList(['A', 'B']).map((s) => s.text).join(''), 'A and B');
  assert.equal(booksText(1), '1 book');
  assert.equal(booksText(1234), '1,234 books');
});

test('source chips name the book and the passage heading; quotes lose their citations', () => {
  assert.equal(sourceLabel({ title: 'Moby-Dick; or, The Whale by Herman Melville', heading: 'CHAPTER 16. The Ship.' }), 'Moby-Dick · CHAPTER 16. The Ship');
  assert.equal(sourceLabel({ title: 'Ulysses by James Joyce', heading: '[ 1 ] › EPISODE 3' }), 'Ulysses · EPISODE 3');
  assert.equal(sourceLabel({ title: 'Dracula by Bram Stoker', heading: '' }), 'Dracula');
  assert.equal(sourceLabel({ label: 'Emma by Jane Austen › CHAPTER I' }), 'Emma');
  assert.equal(quoteOf('Queequeg was a native of Rokovoko. [1]'), 'Queequeg was a native of Rokovoko.');
  assert.equal(quoteOf('One [1] and two [2, 3].'), 'One and two.');
});

const R = about.replies;
const hit = (id, relevance, extra = {}) => ({
  id,
  also: [],
  title: 'Moby-Dick; or, The Whale by Herman Melville',
  heading: `CHAPTER ${id}.`,
  snippet: `passage ${id}`,
  relevance,
  ...extra,
});
const words = (segments) => segments.map((s) => s.text).join('');
const store = { books: 21, titles: ['Dracula', 'Emma', 'Ulysses'] };

test('a confident quote: a lead-in, the sentence, its source', () => {
  const j = {
    confidence: 'high',
    answer: { mode: 'extractive', text: 'Queequeg was a native of Rokovoko. [1]', citations: [{ n: 1, id: 12 }] },
    hits: [hit(12, 'high'), hit(13, 'medium')],
  };
  const r = phraseReply(j, R, store);
  assert.equal(r.kind, 'quote');
  assert.equal(words(r.lead), 'From Moby-Dick, the closest passage I remember:');
  assert.deepEqual(r.lead.find((s) => s.em), { text: 'Moby-Dick', em: true });
  assert.equal(r.quote, 'Queequeg was a native of Rokovoko.');
  assert.deepEqual(r.chips.map((c) => [c.n, c.id, c.hit.id]), [[1, 12, 12]]);
  assert.equal(r.suggest, false);
  // A citation of a passage folded into a hit (`also`) is that hit.
  const folded = { ...j, answer: { ...j.answer, citations: [{ n: 1, id: 99 }] }, hits: [hit(12, 'high', { also: [99] })] };
  assert.deepEqual(phraseReply(folded, R, store).chips.map((c) => [c.id, c.hit.id]), [[99, 12]]);
});

test('a low-confidence quote is hedged', () => {
  const j = {
    confidence: 'low',
    answer: { mode: 'extractive', text: '“And what dost thou want of Captain Ahab?” [1]', citations: [{ n: 1, id: 5 }] },
    hits: [hit(5, 'low'), hit(6, 'low')],
  };
  const r = phraseReply(j, R, store);
  assert.equal(r.kind, 'unsure');
  assert.equal(words(r.lead), "I'm not sure this answers it, but the closest thing I've read is in Moby-Dick:");
  assert.equal(r.quote, '“And what dost thou want of Captain Ahab?”');
});

test('close passages but no answering sentence: up to three sources, no quote', () => {
  const j = {
    confidence: 'medium',
    answer: { mode: 'abstained', text: "I don't know based on what I've learned.", citations: [] },
    hits: [hit(1, 'medium'), hit(2, 'medium'), hit(3, 'low'), hit(4, 'low'), hit(5, 'none')],
  };
  const r = phraseReply(j, R, store);
  assert.equal(r.kind, 'near');
  assert.equal(r.quote, '');
  assert.deepEqual(r.chips.map((c) => [c.n, c.hit.id]), [[1, 1], [2, 2], [3, 3]]);
  assert.match(words(r.lead), /^I remember passages in Moby-Dick that come close/);
});

test('nothing relevant: a friendly abstain with what it has read, and suggestions', () => {
  const j = {
    confidence: 'none',
    answer: { mode: 'abstained', text: "I haven't learned anything about that yet.", citations: [] },
    hits: [hit(1, 'none'), hit(2, 'none')],
  };
  const r = phraseReply(j, R, store);
  assert.equal(r.kind, 'abstain');
  assert.deepEqual(r.chips, []);
  assert.equal(r.suggest, true);
  assert.equal(words(r.lead), "I haven't read anything about that yet. So far I've read 21 books, including Dracula, Emma and Ulysses.");
  assert.deepEqual(r.lead.filter((s) => s.em).map((s) => s.text), ['Dracula', 'Emma', 'Ulysses']);
  // Nothing recalled at all, and an empty store.
  assert.equal(phraseReply({ confidence: 'none', answer: {}, hits: [] }, R, store).kind, 'abstain');
  assert.equal(words(phraseReply({ hits: [] }, R, { books: 0, titles: [] }).lead), R.abstain_empty);
});

test('never a chip for a passage of relevance none', () => {
  // Every hit unrelated, even with an extractive answer: an abstain.
  const j = {
    confidence: 'low',
    answer: { mode: 'extractive', text: 'Something. [1]', citations: [{ n: 1, id: 1 }] },
    hits: [hit(1, 'none'), hit(2, 'none')],
  };
  assert.deepEqual(phraseReply(j, R, store).chips, []);
  // The cited passage unrelated, others related: no quote from it.
  const k = { ...j, hits: [hit(1, 'none'), hit(2, 'low')] };
  const r = phraseReply(k, R, store);
  assert.equal(r.kind, 'near');
  assert.ok(r.chips.every((c) => c.hit.relevance !== 'none'));
});

test('suggestions come only from books the store has, from different books, varied', () => {
  const have = new Set(['2701', '345', '1342']);
  const picks = pickSuggestions(catalog, have, { n: 3, rand: seeded(7) });
  assert.equal(picks.length, 3);
  assert.deepEqual(new Set(picks.map((p) => p.id)), have);
  for (const p of picks) assert.ok(catalog.books[p.id].questions.includes(p.q), p.q);
  // Not the ones asked or suggested lately.
  const again = pickSuggestions(catalog, have, { n: 3, rand: seeded(7), exclude: picks.map((p) => p.q) });
  for (const p of again) assert.ok(!picks.some((x) => x.q === p.q), p.q);
  // Different seeds give different picks.
  const seen = new Set();
  for (let s = 1; s < 30; s++) seen.add(pickSuggestions(catalog, have, { n: 1, rand: seeded(s) })[0].q);
  assert.ok(seen.size >= 4, `${seen.size} distinct`);
  // More wanted than books: further questions from the same books; none at all from none.
  assert.equal(pickSuggestions(catalog, new Set(['2701']), { n: 3, rand: seeded(3) }).length, 3);
  assert.deepEqual(pickSuggestions(catalog, new Set(), { n: 3 }), []);
  assert.deepEqual(pickSuggestions(null, have, { n: 3 }), []);
});

test("the store's books are found by Gutenberg id, else by title", () => {
  const have = catalogIdsIn(
    [
      { title: 'Moby-Dick; or, The Whale by Herman Melville', origin: 'gutenberg:2701' },
      { title: 'Dracula by Bram Stoker', origin: 'unknown' },
      { title: 'A Book Not In The List', origin: 'gutenberg:999999' },
      null,
    ],
    catalog,
  );
  assert.deepEqual([...have].sort(), ['2701', '345']);
});

test('about.json has every text the page uses, for both answer modes', () => {
  for (const intent of ['greeting', 'thanks', 'who', 'can', 'how', 'plan', 'reading']) {
    const e = about.intents[intent];
    assert.ok(e, intent);
    for (const mode of ['quoted', 'written']) assert.ok(pickText(e.say, mode).length > 5, `${intent} ${mode}`);
  }
  assert.ok(pickText(about.intents.reading.idle).includes('{books}'));
  for (const key of ['quote', 'unsure', 'near', 'abstain', 'abstain_empty', 'suggest', 'unreachable', 'written_footnote', 'thinking']) {
    assert.equal(typeof R[key], 'string', key);
  }
  assert.ok(R.quote.includes('{book}') && R.unsure.includes('{book}') && R.abstain.includes('{titles}'));
  assert.ok(pickText(about.welcome).length > 20);
  // Placeholders are only the ones the page fills in.
  const all = JSON.stringify(about);
  for (const m of all.matchAll(/\{([a-z_]+)\}/g)) assert.ok(['book', 'books', 'titles', 'reading', 'next'].includes(m[1]), m[0]);
  // "Where is SAGE going" says only what the page shows: no dates, numbers or promises.
  for (const mode of ['quoted', 'written']) {
    const plan = pickText(about.intents.plan.say, mode);
    assert.doesNotMatch(plan, /\d|20\d\d|fund|launch|release|soon|roadmap|product|subscri|price|beta/i, plan);
  }
});

test('every suggested question is a question for the books', () => {
  for (const [id, b] of Object.entries(catalog.books)) {
    assert.match(id, /^\d+$/);
    assert.ok(b.title && Array.isArray(b.questions) && b.questions.length, id);
    for (const q of b.questions) {
      assert.equal(smallTalkIntent(q), null, q);
      assert.ok(q.length <= 80 && q.endsWith('?'), q);
    }
  }
});

test('the conversation context: the last turns, shortened, citation marks dropped', () => {
  const t = contextTurn('How did Griffin become invisible?', 'From what I\'ve read in The Invisible Man, he tried it on a cat first [1][2].', ['The Invisible Man', 'The Invisible Man', '']);
  assert.deepEqual(t, { q: 'How did Griffin become invisible?', a: 'From what I\'ve read in The Invisible Man, he tried it on a cat first.', sources: ['The Invisible Man'] });
  const long = contextTurn('q', 'word '.repeat(400), ['a', 'b', 'c', 'd']);
  assert.ok(Array.from(long.a).length <= 500 && long.a.endsWith('…'));
  assert.equal(long.sources.length, 3);
  // Whole code points: an emoji is never cut in half (the server would refuse the request).
  assert.equal(clipText('😀😀😀', 2), '😀…');
  let h = [];
  for (let i = 0; i < 5; i++) h = withTurn(h, contextTurn(`q${i}`, `a${i}`));
  assert.deepEqual(h.map((x) => x.q), ['q2', 'q3', 'q4']);
  assert.equal(h.length, CONTEXT_TURNS);
  assert.deepEqual(searchBody('Why?', []), { q: 'Why?' });
  assert.deepEqual(searchBody('Why?', [t]).context, [t]);
  assert.ok(JSON.stringify(searchBody('Why?', h)).length < 16 * 1024);
});

test('a follow-up says what it was searched as; a question searched as asked says nothing', () => {
  assert.equal(rewriteText('What was the cats name in The Invisible Man'), 'Searching for: What was the cats name in The Invisible Man');
  assert.equal(rewriteText(null), '');
  assert.equal(rewriteText('  '), '');
  assert.deepEqual(hitTitles([{ title: 'A', relevance: 'high' }, { title: 'B', relevance: 'none' }, { relevance: 'low' }]), ['A']);
});

test('a declined turn is kept as its question alone', () => {
  const t = declinedTurn(contextTurn('How did Emma Bovary poison herself?', 'some reply [1]', ['Madame Bovary']));
  assert.deepEqual(t, { q: 'How did Emma Bovary poison herself?', a: '', sources: [] });
  assert.deepEqual(searchBody('Would that work for me?', [t]).context, [t]);
});
