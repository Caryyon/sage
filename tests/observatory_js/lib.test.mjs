// Unit tests of the Observatory page's pure helpers (static/observatory/lib.js).
// Run: node --test tests/observatory_js/   (also run by `cargo test --features observatory`,
// src/observatory/assets.rs, when node is installed)

import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  agoText,
  EventQueue,
  growthPlan,
  pullOffsets,
  pumpEvents,
  recallKind,
  safeHref,
  shortTitle,
  spanningTree,
  SseParser,
  untilText,
} from '../../static/observatory/lib.js';

test('the next-book countdown rounds once and never says 60 min', () => {
  assert.equal(untilText(59.5 * 60), 'in about 1 h');
  assert.equal(untilText(3599), 'in about 1 h');
  assert.equal(untilText(23 * 3600 + 59 * 60 + 40), 'in about 24 h');
  assert.equal(untilText(0), 'any moment now');
  assert.equal(untilText(-5), 'any moment now');
  assert.equal(untilText(-3600), 'any moment now');
  assert.equal(untilText(NaN), 'any moment now');
  assert.equal(untilText(1), 'in under a minute');
  assert.equal(untilText(59.9), 'in under a minute');
  assert.equal(untilText(60), 'in about 1 min');
  assert.equal(untilText(29 * 60 + 29), 'in about 29 min');
  assert.equal(untilText(3600 + 5 * 60), 'in about 1 h 5 min');
  assert.equal(untilText(2 * 3600 - 20), 'in about 2 h');
  assert.equal(untilText(23 * 3600 + 59 * 60 + 20), 'in about 23 h 59 min');
  for (let s = 1; s < 3 * 86400; s += 7) assert.doesNotMatch(untilText(s), /\b60 min/, `${s} s`);
});

test('how long ago rounds once too', () => {
  assert.equal(agoText(0), 'just now');
  assert.equal(agoText(59), 'just now');
  assert.equal(agoText(-10), 'just now');
  assert.equal(agoText(90), '2 min ago');
  assert.equal(agoText(59.5 * 60), '1 h ago');
  assert.equal(agoText(5 * 3600), '5 h ago');
  assert.equal(agoText(23.6 * 3600), '1 day ago');
  assert.equal(agoText(3 * 86400), '3 days ago');
  for (let s = 60; s < 3 * 86400; s += 7) assert.doesNotMatch(agoText(s), /\b(60 min|24 h)/, `${s} s`);
});

test('short titles drop the author and the subtitle', () => {
  assert.equal(shortTitle('Frankenstein; Or, The Modern Prometheus by Mary Wollstonecraft Shelley'), 'Frankenstein');
  assert.equal(shortTitle('Moby-Dick; or, The Whale by Herman Melville'), 'Moby-Dick');
  assert.equal(shortTitle('Pride and Prejudice by Jane Austen'), 'Pride and Prejudice');
  assert.equal(
    shortTitle('The Strange Case of Dr. Jekyll and Mr. Hyde by Robert Louis Stevenson'),
    'The Strange Case of Dr. Jekyll and Mr. Hyde',
  );
  assert.equal(shortTitle("The Lighthouse Keeper's Almanac: Being a Record of Tides"), "The Lighthouse Keeper's Almanac");
  assert.equal(shortTitle('Dracula'), 'Dracula');
  assert.equal(shortTitle(''), '');
  assert.equal(shortTitle(undefined), '');
});

test('only tel:, sms: and https: links are ever rendered', () => {
  assert.equal(safeHref('tel:988'), 'tel:988');
  assert.equal(safeHref('sms:988'), 'sms:988');
  assert.equal(safeHref('tel:+1-800-273-8255'), 'tel:+1-800-273-8255');
  assert.equal(safeHref('https://findahelpline.com/'), 'https://findahelpline.com/');
  assert.equal(safeHref(' https://findahelpline.com '), 'https://findahelpline.com/');
  for (const bad of [
    'javascript:alert(1)',
    'JaVaScRiPt:alert(1)',
    'data:text/html,<script>alert(1)</script>',
    'http://findahelpline.com/',
    '//findahelpline.com/',
    '/live/',
    'findahelpline.com',
    'https://user:pw@findahelpline.com/',
    'tel:988;javascript:alert(1)',
    'tel:%E0%A4%A',
    'mailto:help@example.com',
    'vbscript:x',
    '',
    null,
    42,
    { href: 'https://x.org' },
  ]) {
    assert.equal(safeHref(bad), null, String(bad));
  }
});

test('nothing came together when the confidence or every hit is none', () => {
  assert.equal(recallKind('none', ['low', 'none']), 'none');
  assert.equal(recallKind('medium', ['none', 'none']), 'none');
  assert.equal(recallKind('low', ['low', 'none']), 'low');
  assert.equal(recallKind('high', ['high', 'none']), 'strong');
  assert.equal(recallKind('medium', []), 'strong');
});

const length = (pts, edges) => edges.reduce((s, [i, j]) => s + Math.hypot(...[0, 1, 2].map((a) => pts[i][a] - pts[j][a])), 0);

test('the constellation is a minimum spanning tree', () => {
  assert.deepEqual(spanningTree([]), []);
  assert.deepEqual(spanningTree([[0, 0, 0]]), []);
  // A, B far apart, C between them: A–C–B, never the long A–B.
  const pts = [[0, 0, 0], [1, 0, 0], [0.5, 0.05, 0]];
  const t = spanningTree(pts);
  assert.equal(t.length, 2);
  assert.ok(!t.some(([i, j]) => i === 0 && j === 1), JSON.stringify(t));
  // Against brute force over every spanning tree of small random sets.
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  for (let round = 0; round < 40; round++) {
    const n = 2 + (round % 5);
    const p = Array.from({ length: n }, () => [rnd(), rnd(), rnd()]);
    const tree = spanningTree(p);
    assert.equal(tree.length, n - 1);
    for (const [i, j] of tree) assert.ok(i < j);
    // Connected.
    const seen = new Set([0]);
    for (let k = 0; k < n; k++) for (const [i, j] of tree) if (seen.has(i) || seen.has(j)) seen.add(i).add(j);
    assert.equal(seen.size, n);
    // Minimal: no single edge swap makes it shorter (cut property, checked exhaustively).
    const all = [];
    for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) all.push([i, j]);
    const best = Math.min(
      ...subsets(all, n - 1)
        .filter((s) => connected(s, n))
        .map((s) => length(p, s)),
    );
    assert.ok(Math.abs(length(p, tree) - best) < 1e-12, `round ${round}`);
  }
});

function subsets(items, k, start = 0, acc = [], out = []) {
  if (acc.length === k) out.push(acc.slice());
  else for (let i = start; i < items.length; i++) subsets(items, k, i + 1, [...acc, items[i]], out);
  return out;
}

function connected(edges, n) {
  const seen = new Set([0]);
  for (let k = 0; k < n; k++) for (const [i, j] of edges) if (seen.has(i) || seen.has(j)) seen.add(i).add(j);
  return seen.size === n;
}

test('each line grows from the memory lit first, as soon as both are lit', () => {
  const pts = [[0, 0, 0], [1, 0, 0], [0.5, 0.05, 0], [0.9, 0.1, 0]];
  const plan = growthPlan(pts);
  assert.equal(plan.length, 3);
  for (const e of plan) assert.ok(e.from < e.to);
  // In the order the later memory lights up.
  assert.deepEqual(plan.map((e) => e.to), [...plan.map((e) => e.to)].sort((a, b) => a - b));
  // The same edges as the tree.
  const tree = spanningTree(pts).map(([i, j]) => `${i}-${j}`).sort();
  assert.deepEqual(plan.map((e) => `${e.from}-${e.to}`).sort(), tree);
});

test('memories are drawn toward their centroid, a capped share of the way', () => {
  const pts = [[0, 0, 0], [0.1, 0, 0], [0.8, 0.8, 0.8]];
  const off = pullOffsets(pts, { fraction: 0.3, cap: 0.07 });
  const c = [0.3, 0.8 / 3, 0.8 / 3];
  pts.forEach((p, i) => {
    const moved = p.map((x, a) => x + off[i][a]);
    assert.ok(Math.hypot(...off[i]) <= 0.07 + 1e-12, 'capped');
    assert.ok(Math.hypot(...moved.map((x, a) => x - c[a])) < Math.hypot(...p.map((x, a) => x - c[a])), 'closer');
  });
  // Uncapped: exactly the fraction.
  const near = pullOffsets([[0, 0, 0], [0.1, 0, 0]], { fraction: 0.3, cap: 1 });
  assert.ok(Math.abs(near[0][0] - 0.015) < 1e-12 && Math.abs(near[1][0] + 0.015) < 1e-12);
  // Apart.
  const apart = pullOffsets([[0, 0, 0], [0.1, 0, 0]], { fraction: -0.2, cap: 0.004 });
  assert.ok(apart[0][0] < 0 && apart[1][0] > 0 && Math.abs(apart[0][0]) <= 0.004 + 1e-12);
  assert.deepEqual(pullOffsets([[0.2, 0.2, 0.2]]), [[0, 0, 0]]);
});

test('server-sent events are parsed across chunk boundaries', () => {
  const p = new SseParser();
  assert.deepEqual(p.push('event: stage\ndata: {"stage":'), []);
  assert.deepEqual(p.push('"recalling"}\n\n: keep-alive\n\nevent: token\r\ndata: {"t":"Hi"}\r\n\r\n'), [
    { name: 'stage', data: { stage: 'recalling' } },
    { name: 'token', data: { t: 'Hi' } },
  ]);
  assert.deepEqual(p.push('event: x\ndata: not json\n\n'), []);
});

test('the answer stream is buffered and played in order, then ends', async () => {
  const q = new EventQueue();
  q.push({ name: 'a' });
  q.push({ name: 'b' });
  assert.equal((await q.next()).name, 'a');
  assert.equal((await q.next()).name, 'b');
  // Asked for before they arrive.
  const later = q.next();
  const after = q.next();
  q.push({ name: 'c' });
  q.end();
  assert.equal((await later).name, 'c');
  assert.equal(await after, null);
  assert.equal(await q.next(), null);
  q.push({ name: 'too late' });
  assert.equal(await q.next(), null);
});

test('a refusal already in the buffer can be seen before it is played', async () => {
  const q = new EventQueue();
  assert.equal(q.has('declined'), false);
  q.push({ name: 'stage', data: { stage: 'recalling' } });
  q.push({ name: 'declined', data: { text: 'No.' } });
  assert.equal(q.has('declined'), true);
  assert.equal(q.has('done'), false);
  assert.equal((await q.next()).name, 'stage');
  assert.equal((await q.next()).name, 'declined');
  // Played: no longer waiting.
  assert.equal(q.has('declined'), false);
});

test('a response body is read into the queue as it arrives', async () => {
  const enc = new TextEncoder();
  const chunks = ['event: stage\ndata: {"stage":"choo', 'sing","sources":[]}\n\nevent: done\ndata: {"text":"ok"}\n\n'];
  const body = new ReadableStream({
    start(c) {
      for (const x of chunks) c.enqueue(enc.encode(x));
      c.close();
    },
  });
  const q = new EventQueue();
  await pumpEvents(body, q);
  assert.deepEqual(await q.next(), { name: 'stage', data: { stage: 'choosing', sources: [] } });
  assert.deepEqual(await q.next(), { name: 'done', data: { text: 'ok' } });
  assert.equal(await q.next(), null);
  // A body that breaks still ends the queue.
  const broken = new ReadableStream({
    pull(c) {
      c.error(new Error('reset'));
    },
  });
  const q2 = new EventQueue();
  await assert.rejects(pumpEvents(broken, q2));
  assert.equal(await q2.next(), null);
});
