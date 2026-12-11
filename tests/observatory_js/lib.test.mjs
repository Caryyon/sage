// Unit tests of the Observatory page's pure helpers (static/observatory/lib.js).
// Run: node --test tests/observatory_js/   (also run by `cargo test --features observatory`,
// src/observatory/assets.rs, when node is installed)

import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  smallTalkIntent as smallTalkIntentForThanks,
  agoText,
  badgeAt,
  boundingSphere,
  careParts,
  easeInOut,
  EventQueue,
  frameDistance,
  growthPlan,
  placeBadges,
  posePath,
  pullOffsets,
  pumpEvents,
  recallKind,
  safeHref,
  shortTitle,
  segmentHitsBox,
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

test('a capped pull shrinks every offset alike, so the constellation keeps its shape', () => {
  const pts = [[0, 0, 0], [0.4, 0, 0], [0, 0.2, 0], [0.1, 0.1, 0.5]];
  const c = [0, 1, 2].map((a) => pts.reduce((s, p) => s + p[a], 0) / pts.length);
  const off = pullOffsets(pts, { fraction: 0.3, cap: 0.05 });
  // Every offset points at the centroid and is the same share of the way there.
  const shares = pts.map((p, i) => {
    const to = p.map((x, a) => c[a] - x);
    const k = Math.hypot(...off[i]) / Math.hypot(...to);
    for (let a = 0; a < 3; a++) assert.ok(Math.abs(off[i][a] - to[a] * k) < 1e-12, 'towards the centroid');
    return k;
  });
  for (const k of shares) assert.ok(Math.abs(k - shares[0]) < 1e-12, `one share: ${shares}`);
  assert.ok(shares[0] < 0.3, 'less than the fraction when capped');
  // The farthest moves exactly the cap.
  assert.ok(Math.abs(Math.max(...off.map((o) => Math.hypot(...o))) - 0.05) < 1e-12);
  // Uncapped: exactly the fraction, for every point.
  const tight = pullOffsets([[0, 0, 0], [0.02, 0, 0], [0, 0.02, 0]], { fraction: 0.34, cap: 0.05 });
  assert.ok(Math.abs(tight[1][0] - (0.02 / 3 - 0.02) * 0.34) < 1e-12);
});

test('the hits are framed by a sphere round them', () => {
  assert.equal(boundingSphere([]), null);
  assert.deepEqual(boundingSphere([[0.2, 0.3, 0.4]]), { center: [0.2, 0.3, 0.4], radius: 0 });
  const pts = [[0, 0, 0], [0.2, 0, 0], [0.1, 0.1, 0], [0.05, 0, 0.06]];
  const s = boundingSphere(pts);
  assert.deepEqual(s.center, [0.1, 0.05, 0.03]);
  for (const p of pts) assert.ok(Math.hypot(...p.map((x, a) => x - s.center[a])) <= s.radius + 1e-12);
  // An outlier doesn't drag the centre the way a centroid would.
  const o = boundingSphere([[0, 0, 0], [0.01, 0, 0], [0.02, 0, 0], [1, 0, 0]]);
  assert.ok(Math.abs(o.center[0] - 0.5) < 1e-12 && Math.abs(o.radius - 0.5) < 1e-12);
});

test('the camera stands where the sphere fills the share of the screen asked for', () => {
  const fov = 42;
  const height = 900;
  const t = Math.tan((fov * Math.PI) / 360);
  // Projected radius in CSS pixels of a sphere of radius r seen from d.
  const projected = (r, d) => (r / Math.sqrt(d * d - r * r)) * (height / 2) / t;
  for (const [r, px, share] of [[0.05, 780, 0.4], [0.2, 780, 0.35], [0.007, 310, 0.45], [0.3, 1000, 0.4]]) {
    const d = frameDistance({ radius: r, fov, height, px, share });
    assert.ok(d > r, 'outside the sphere');
    assert.ok(Math.abs(projected(r, d) - (share * px) / 2) < 1e-9, `${r} ${px} ${share}: ${projected(r, d)}`);
  }
  // Nearer for a smaller sphere; clamped to [min, max].
  assert.ok(frameDistance({ radius: 0.02, fov, height, px: 780 }) < frameDistance({ radius: 0.05, fov, height, px: 780 }));
  assert.equal(frameDistance({ radius: 0.001, fov, height, px: 780, min: 0.06 }), 0.06);
  assert.equal(frameDistance({ radius: 0.9, fov, height, px: 780, max: 2.67 }), 2.67);
  assert.equal(frameDistance({ radius: 0, fov, height, px: 780, max: 2.67 }), 2.67);
});

test('the camera glides eased in and out, the short way round, exactly to its pose', () => {
  assert.equal(easeInOut(0), 0);
  assert.equal(easeInOut(1), 1);
  assert.equal(easeInOut(-1), 0);
  assert.equal(easeInOut(2), 1);
  assert.ok(Math.abs(easeInOut(0.5) - 0.5) < 1e-12);
  let prev = 0;
  for (let k = 0.01; k <= 1; k += 0.01) {
    const e = easeInOut(k);
    assert.ok(e >= prev, 'never goes back');
    assert.ok(Math.abs(e + easeInOut(1 - k) - 1) < 1e-9, 'symmetric');
    prev = e;
  }
  assert.ok(easeInOut(0.05) < 0.01 && easeInOut(0.95) > 0.99, 'gentle at both ends');
  const from = { target: [0, 0, 0], radius: 2.67, theta: 3.0, phi: 1.1 };
  const to = { target: [0.1, -0.2, 0.05], radius: 0.4, theta: -3.0, phi: 1.2 };
  assert.deepEqual(posePath(from, to, 0), from);
  assert.deepEqual(posePath(from, to, 1), to);
  const mid = posePath(from, to, 0.5);
  // 3.0 → −3.0 is 0.28 rad across ±π, not 6 rad the other way.
  assert.ok(Math.abs(mid.theta - (3.0 + (2 * Math.PI - 6) / 2)) < 1e-12, `${mid.theta}`);
  assert.ok(Math.abs(mid.radius - Math.sqrt(2.67 * 0.4)) < 1e-12, 'an even dolly (in proportion)');
  assert.deepEqual(mid.target, [0.05, -0.1, 0.025]);
  // The returned target is a copy.
  posePath(from, to, 1).target[0] = 9;
  assert.equal(to.target[0], 0.1);
});

test('a line crossing a badge is found, a line beside it is not', () => {
  const box = { l: 10, t: 10, r: 30, b: 20 };
  assert.equal(segmentHitsBox(0, 15, 40, 15, box), true, 'straight through');
  assert.equal(segmentHitsBox(15, 12, 18, 14, box), true, 'inside');
  assert.equal(segmentHitsBox(0, 0, 40, 5, box), false, 'above');
  assert.equal(segmentHitsBox(0, 0, 9, 30, box), false, 'left of it');
  assert.equal(segmentHitsBox(20, 0, 20, 9, box), false, 'stops short');
  assert.equal(segmentHitsBox(20, 0, 20, 40, box), true, 'vertical through');
  assert.equal(segmentHitsBox(0, 30, 40, 0, box), true, 'diagonal through');
  assert.equal(segmentHitsBox(0, 40, 40, 30, box), false, 'diagonal below');
});

test('badges sit beside their memory, out from the constellation and clear of its lines', () => {
  const gap = 12;
  // Going out from the memory towards `angle`, the badge begins `gap` away (where its tick
  // ends), whichever way it goes; the memory itself is never under it.
  for (let a = -Math.PI; a < Math.PI; a += 0.3) {
    const it = { x: 100, y: 100, w: 20, h: 16 };
    const c = badgeAt(it, a, gap);
    const ex = 100 + Math.cos(a) * gap - c.x;
    const ey = 100 + Math.sin(a) * gap - c.y;
    assert.ok(Math.abs(ex) <= 10 + 1e-9 && Math.abs(ey) <= 8 + 1e-9, `on the badge: ${a}`);
    assert.ok(Math.abs(Math.abs(ex) - 10) < 1e-9 || Math.abs(Math.abs(ey) - 8) < 1e-9, `on its edge: ${a}`);
    assert.ok(Math.abs(100 - c.x) > 10 || Math.abs(100 - c.y) > 8, `the memory is uncovered: ${a}`);
  }
  // Nothing in the way: straight out from the centre (here to the right).
  const [free] = placeBadges([{ x: 200, y: 100, w: 18, h: 17 }], { centre: { x: 100, y: 100 }, gap });
  assert.ok(Math.abs(free.angle) < 0.2 && free.clear, JSON.stringify(free));
  assert.ok(free.x > 200 + gap);
  // A line leaves the memory outwards: the badge goes elsewhere, clear of it.
  const seg = [200, 100, 300, 100];
  const [side] = placeBadges([{ x: 200, y: 100, w: 18, h: 17 }], { centre: { x: 100, y: 100 }, segments: [seg], gap });
  assert.ok(side.clear, JSON.stringify(side));
  const box = { l: side.x - 9, t: side.y - 8.5, r: side.x + 9, b: side.y + 8.5 };
  assert.equal(segmentHitsBox(...seg, box), false);
  // Every line of a small constellation is kept clear, and two badges never overlap.
  const dots = [[100, 100], [140, 90], [120, 140], [160, 130]];
  const segs = [[100, 100, 140, 90], [140, 90, 160, 130], [100, 100, 120, 140]];
  const centre = { x: 130, y: 115 };
  const spots = placeBadges(dots.slice(0, 3).map(([x, y]) => ({ x, y, w: 18, h: 17 })), { centre, segments: segs, dots, gap });
  const boxes = spots.map((s) => ({ l: s.x - 9, t: s.y - 8.5, r: s.x + 9, b: s.y + 8.5 }));
  for (const [i, b] of boxes.entries()) {
    assert.ok(spots[i].clear);
    for (const sg of segs) assert.equal(segmentHitsBox(...sg, b), false, `badge ${i}`);
    for (const [j, o] of boxes.entries()) if (j !== i) assert.ok(b.r <= o.l || o.r <= b.l || b.b <= o.t || o.b <= b.t, `${i} over ${j}`);
  }
  // A badge stays where it was while that is still clear (no flicker between sides)...
  const [kept] = placeBadges([{ x: 200, y: 100, w: 18, h: 17, prev: Math.PI / 2 }], { centre: { x: 100, y: 100 }, gap });
  assert.ok(Math.abs(kept.angle - Math.PI / 2) < 1e-9, JSON.stringify(kept));
  // ...but not inwards, over the constellation, when it could be beside it.
  const [turned] = placeBadges([{ x: 200, y: 100, w: 18, h: 17, prev: Math.PI }], { centre: { x: 100, y: 100 }, gap });
  assert.ok(Math.abs(Math.cos(turned.angle)) < 0.75, JSON.stringify(turned));
  // ...and off a line that has come across it.
  const [moved] = placeBadges([{ x: 200, y: 100, w: 18, h: 17, prev: 0 }], { centre: { x: 100, y: 100 }, segments: [seg], gap });
  assert.ok(moved.clear && Math.abs(moved.angle) > 0.3, JSON.stringify(moved));
  // And inside the free part of the screen.
  const [edge] = placeBadges([{ x: 395, y: 100, w: 18, h: 17 }], { centre: { x: 300, y: 100 }, bounds: { l: 0, t: 0, r: 400, b: 300 }, gap });
  assert.ok(edge.x + 9 <= 400, JSON.stringify(edge));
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

test('sources sit on shelves, counted and put in words', async () => {
  const { shelfOf, shelfCounts, readText, matchesFilter, SHELVES } = await import('../../static/observatory/lib.js');
  assert.equal(shelfOf('gutenberg:11'), 'books');
  assert.equal(shelfOf('wikipedia:Photosynthesis'), 'encyclopedia');
  assert.equal(shelfOf('wikinews:2026-05-01-2'), 'news');
  assert.equal(shelfOf('wikibooks:Cookbook/01-Eggs'), 'courses');
  assert.equal(shelfOf('docs:rust-book/ch04-00-ownership'), 'docs');
  assert.equal(shelfOf('unknown'), 'books');
  assert.equal(shelfOf('govnews:nasa/2026-12-02-Moon'), 'news');
  assert.equal(shelfOf('openstax:physics/0002-m3'), 'courses');
  assert.equal(shelfOf('arxiv:cs-AI/2026-12-07-2612-00001'), 'research');
  assert.equal(shelfOf('wikisource:speeches/gettysburg-address'), 'documents');
  assert.deepEqual(SHELVES.map((s) => s.name), ['Books', 'Encyclopedia', 'News', 'Courses', 'Docs', 'Research', 'Documents', 'About SAGE']);
  assert.equal(readText([['research', 2], ['documents', 1]]), '2 research abstracts and 1 historic document');
  const sources = [{ origin: 'gutenberg:1' }, null, { origin: 'docs:mdn/x' }, { origin: 'gutenberg:2' }, { origin: 'wikipedia:A' }];
  assert.deepEqual(shelfCounts(sources), [['books', 2], ['encyclopedia', 1], ['docs', 1]]);
  // A books-only brain says it as before.
  assert.equal(readText([['books', 21]]), '21 books');
  assert.equal(readText([]), '0 books');
  assert.equal(readText(shelfCounts(sources)), '2 books, 1 encyclopedia article and 1 documentation page');
  assert.ok(matchesFilter('Émile Zola — Germinal', 'emile germ'));
  assert.ok(!matchesFilter('Moby-Dick', 'whale'));
  assert.ok(matchesFilter('anything', '  '));
});

test('chips name the shelf, and shelf questions come once the shelf has content', async () => {
  const { sourceLabel, catalogIdsIn, pickSuggestions, phraseReply } = await import('../../static/observatory/lib.js');
  assert.equal(sourceLabel({ title: 'Moby-Dick', heading: 'CHAPTER 16. The Ship.', origin: 'gutenberg:2701' }), 'Moby-Dick · CHAPTER 16. The Ship');
  assert.equal(sourceLabel({ title: 'Photosynthesis', heading: 'Overview', origin: 'wikipedia:Photosynthesis', doc: { shelf: 'encyclopedia' } }), 'Encyclopedia: Photosynthesis · Overview');
  const catalog = { books: { 11: { title: 'Alice', questions: ['Who is the Mock Turtle?'] } }, shelves: { docs: { title: 'Docs', questions: ['What is a pod?'] }, news: { questions: ['What happened?'] } } };
  const have = catalogIdsIn([{ origin: 'gutenberg:11', title: 'Alice' }, { origin: 'docs:kubernetes/x', title: 'Pods — K8s' }], catalog);
  assert.deepEqual([...have].sort(), ['11', 'shelf:docs']);
  const qs = pickSuggestions(catalog, have, { n: 5 }).map((x) => x.q).sort();
  assert.deepEqual(qs, ['What is a pod?', 'Who is the Mock Turtle?']);
  const r = phraseReply({ hits: [], confidence: 'none' }, { abstain: "So far I've read {books}, including {titles}." }, { books: 3, read: '2 books and 1 news article', titles: ['Emma'] });
  assert.equal(r.lead.map((x) => x.text ?? x).join(''), "So far I've read 2 books and 1 news article, including Emma.");
});

test('careParts: the care line with its links in place, safe links only', () => {
  const care = {
    kind: 'care',
    text: "If you're going through something hard, you can call or text 988 (US) or find a line near you at findahelpline.com.",
    links: [
      { label: '988', href: 'tel:988' },
      { label: 'findahelpline.com', href: 'https://findahelpline.com/' },
      { label: 'hard', href: 'javascript:alert(1)' },
      { label: 'not in the text', href: 'https://example.org/' },
    ],
  };
  const parts = careParts(care);
  assert.equal(parts.map((p) => p.text).join(''), care.text);
  assert.deepEqual(
    parts.filter((p) => p.href).map((p) => [p.text, p.href]),
    [
      ['988', 'tel:988'],
      ['findahelpline.com', 'https://findahelpline.com/'],
    ],
  );
  assert.deepEqual(careParts(null), []);
  assert.deepEqual(careParts({ text: '' }), []);
  assert.deepEqual(careParts({ text: 'Plain words.' }), [{ text: 'Plain words.' }]);
});

test('the About SAGE shelf: its pages are named as such', async () => {
  const { shelfOf, readText, sourceLabel } = await import('../../static/observatory/lib.js');
  assert.equal(shelfOf('self:memory'), 'about');
  assert.equal(sourceLabel({ title: 'How SAGE remembers', heading: 'Storage', origin: 'self:memory', doc: { shelf: 'about' } }), 'About SAGE: How SAGE remembers · Storage');
  assert.equal(readText([['books', 2], ['about', 5]]), '2 books and 5 pages about SAGE');
});

test('thanks with praise is small talk; feedback and requests go to the server', () => {
  for (const s of ["thanks, that's helpful", 'great answer, thank you', 'that helps', 'very helpful!', 'thanks!']) {
    assert.equal(smallTalkIntentForThanks(s), 'thanks', s);
  }
  for (const s of ['not a very good answer...', 'tell me more', "that's wrong", 'simpler please', 'who is great?']) {
    assert.equal(smallTalkIntentForThanks(s), null, s);
  }
});
