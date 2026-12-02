// SAGE Observatory: data, live events, search, the status pill and its details. The 3D view
// is in view.js; small pure helpers (tested with node) in lib.js.
// Everything shown from the server goes in with textContent (never as HTML).

import { View, webglAvailable } from './view.js';
import { agoText, EventQueue, pumpEvents, recallKind, safeHref, shortTitle, untilText } from './lib.js';

const base = document.querySelector('meta[name="sage-base"]')?.content ?? '';
const api = (p) => `${base}/api/${p}`;
const $ = (id) => document.getElementById(id);
const mobile = matchMedia('(max-width: 760px), (pointer: coarse)').matches;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;
const fmt = new Intl.NumberFormat();
// "written": a small local LLM writes answers from the recalled passages (sage observe --llm on);
// "quoted": the best sentence is quoted.
const answers = document.querySelector('meta[name="sage-answers"]')?.content === 'written' ? 'written' : 'quoted';
for (const el of document.querySelectorAll('[data-answers]')) el.hidden = el.dataset.answers !== answers;

let view = null;
try {
  if (webglAvailable()) view = new View($('stage'), { mobile, reducedMotion });
} catch (e) {
  console.warn('3D view unavailable:', e);
  view = null;
}
if (!view) {
  $('nogl').hidden = false;
  document.body.classList.add('no-gl');
}

const state = {
  generation: 0,
  // The layout's own generation: when a snapshot brings a new one (a refit), points glide.
  layoutGeneration: 0,
  layout: '',
  // The book being read, as far as this page knows: shown again after any snapshot reload
  // (snapshots hold stored books only).
  reading: null,
  sources: [],
  learning: null,
  nextFeedAt: null,
  snapshotBusy: null,
  pendingGeneration: 0,
  myRecall: null,
  searching: false,
  stashedRecalls: [],
  connectedOnce: false,
  // The live counts (status and learn events are ahead of the snapshot while a book is read).
  memories: null,
  books: null,
  // Phone: the book picked in the details (its chip shows), or null.
  picked: null,
};

// ── Snapshot ─────────────────────────────────────────────────────────────────────────────

const littleEndian = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;

export function decodeSnapshot(buf) {
  const dv = new DataView(buf);
  const magic = String.fromCharCode(dv.getUint8(0), dv.getUint8(1), dv.getUint8(2), dv.getUint8(3));
  if (magic !== 'SGOB') throw new Error('not a snapshot');
  const format = dv.getUint32(4, true);
  if (format !== 1) throw new Error(`snapshot format ${format}`);
  const hlen = dv.getUint32(8, true);
  const header = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 12, hlen)));
  let p = Math.ceil((12 + hlen) / 4) * 4;
  const n = dv.getUint32(p, true);
  p += 4;
  let positions, sources;
  if (littleEndian) {
    positions = new Float32Array(buf, p, n * 3);
    sources = new Uint16Array(buf, p + n * 12, n);
  } else {
    positions = new Float32Array(n * 3);
    for (let i = 0; i < n * 3; i++) positions[i] = dv.getFloat32(p + i * 4, true);
    sources = new Uint16Array(n);
    for (let i = 0; i < n; i++) sources[i] = dv.getUint16(p + n * 12 + i * 2, true);
  }
  const flags = new Uint8Array(buf, p + n * 14, n);
  const ids = new Float64Array(n);
  let k = 0;
  for (const [first, count] of header.ids) for (let j = 0; j < count && k < n; j++) ids[k++] = first + j;
  return { header, positions, sources, flags, ids };
}

// What the caption says positions are, per layout.
const CAPTIONS = {
  'som-3d': ', on a learned 3D map: nearby points tend to be similar passages, and the axes are not individual meanings',
  'pca-3d': ', placed by a 3D projection of meaning: nearby points tend to be related, and the axes have no fixed human meaning',
};

function setLayout(name) {
  if (!name || name === state.layout) return;
  state.layout = name;
  document.body.dataset.layout = name;
  setText('layout-name', name);
  if (CAPTIONS[name]) setText('layout-caption', CAPTIONS[name]);
  for (const el of document.querySelectorAll('[data-layout]')) el.hidden = el.dataset.layout !== name;
  view?.setLayout(name);
  updateFrame();
}

/** Show the book being read again (its legend entry and the points so far): a snapshot
 *  holds stored books only. */
function showReading() {
  const r = state.reading;
  // (Once stored, the book is in the snapshot itself.)
  if (!r || state.sources.some((s) => s && s.origin === r.origin)) return;
  state.sources[r.index] = { title: r.title, color: r.color, chunks: r.ids.length, learned_at: r.at, origin: r.origin };
  renderBooks();
  if (r.ids.length) view?.addPoints(r.ids, r.positions, r.index, r.color, { instant: true });
}

async function loadSnapshot({ animate = false } = {}) {
  if (state.snapshotBusy) {
    state.animateNext ||= animate;
    return state.snapshotBusy;
  }
  animate ||= state.animateNext;
  state.animateNext = false;
  const g = state.pendingGeneration || state.generation;
  state.snapshotBusy = (async () => {
    try {
      const res = await fetch(g ? `${api('snapshot')}?g=${g}` : api('snapshot'));
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const snap = decodeSnapshot(await res.arrayBuffer());
      state.generation = snap.header.generation;
      state.sources = snap.header.sources.slice();
      // A new layout generation means every point moved (a refit): glide, whatever asked
      // for this snapshot. (Not on the first load, nor when the layout itself changed.)
      const lg = snap.header.layout.generation;
      const refit = state.layoutGeneration !== 0 && lg !== state.layoutGeneration && snap.header.layout.name === state.layout;
      state.layoutGeneration = lg;
      setLayout(snap.header.layout.name);
      view?.setSnapshot(snap, { animate: animate || refit });
      if (!performance.getEntriesByName('observatory:first-snapshot').length) performance.mark('observatory:first-snapshot');
      // While a book is being read the live count (status, learn events) is ahead of the
      // stored one in the snapshot.
      if (!state.learning) state.memories = snap.header.stats.memories;
      state.books = snap.header.stats.sources;
      renderStats();
      renderBooks();
      showReading();
      if (snap.header.stats.dim > 1) for (const el of document.querySelectorAll('.dim')) el.textContent = String(snap.header.stats.dim);
      document.body.classList.toggle('empty', snap.header.points === 0);
    } catch (e) {
      console.warn('snapshot failed', e);
    } finally {
      state.snapshotBusy = null;
    }
    if (state.pendingGeneration > state.generation) setTimeout(() => loadSnapshot(), 500);
  })();
  return state.snapshotBusy;
}

// ── The status pill and its details ──────────────────────────────────────────────────────

function setText(id, text) {
  const el = $(id);
  if (el && el.textContent !== text) el.textContent = text;
}

const ago = (at) => agoText(Date.now() / 1000 - at);
const until = (at) => untilText(at - Date.now() / 1000);
const plural = (n, one, many) => `${fmt.format(n)} ${n === 1 ? one : many}`;

/** The counts, in the details and in the pill. */
function renderStats() {
  if (state.memories != null) setText('stat-memories', fmt.format(state.memories));
  if (state.books != null) setText('stat-sources', fmt.format(bookCount()));
  renderPill();
}

/** Books, counting the one being read (as the memories count its passages so far). */
function bookCount() {
  return Math.max(state.books ?? 0, state.sources.filter(Boolean).length);
}

/** The pill: "Reading <title> · 18,100 memories" with a thin progress line while a book is
 *  read; else "18,100 memories · 21 books". */
function renderPill() {
  const l = state.learning;
  const pill = $('pill');
  pill.classList.toggle('learning', !!l);
  const mem = state.memories != null ? plural(state.memories, 'memory', 'memories') : '';
  let label;
  if (l) {
    const title = `Reading ${shortTitle(l.title)}`;
    setText('pill-text', title);
    setText('pill-count', mem ? `· ${mem}` : '');
    const pct = l.total ? Math.min(100, Math.round((100 * l.done) / l.total)) : 0;
    $('pill-bar').style.setProperty('--p', `${pct}%`);
    label = `${title}, ${pct}% read${mem ? `; ${mem}` : ''}`;
  } else {
    const books = state.books != null ? plural(bookCount(), 'book', 'books') : '';
    label = [mem, books].filter(Boolean).join(', ') || 'Connecting';
    setText('pill-text', [mem, books].filter(Boolean).join(' · ') || 'Connecting…');
    setText('pill-count', '');
    $('pill-bar').style.setProperty('--p', '0%');
  }
  const aria = `${label}. Details`;
  if (pill.getAttribute('aria-label') !== aria) pill.setAttribute('aria-label', aria);
}

function renderBooks() {
  const ul = $('books');
  ul.replaceChildren();
  state.bookCounts = new Map();
  // (A book being read may sit past a gap, if the snapshot is older than the events.)
  const list = state.sources.map((s, i) => ({ ...s, i })).filter(Boolean).reverse();
  for (const s of list) {
    const li = document.createElement('li');
    li.tabIndex = 0;
    const sw = document.createElement('i');
    sw.className = 'swatch';
    sw.style.setProperty('--c', s.color);
    const t = document.createElement('span');
    t.className = 't';
    t.textContent = s.title;
    const n = document.createElement('span');
    n.className = 'n';
    n.textContent = fmt.format(s.chunks);
    state.bookCounts.set(s.i, n);
    li.append(sw, t, n);
    li.dataset.i = String(s.i);
    if (state.picked === s.i) li.classList.add('active');
    const on = () => view?.focusSource(s.i);
    // Back to the book picked in the legend, if any (hover and focus only preview one).
    const off = () => {
      const picked = ul.querySelector('li.active');
      view?.focusSource(picked ? Number(picked.dataset.i) : null);
    };
    li.addEventListener('mouseenter', on);
    li.addEventListener('mouseleave', off);
    li.addEventListener('focus', on);
    li.addEventListener('blur', off);
    li.addEventListener('click', () => {
      // On a phone the details cover most of the cube: picking a book closes them to a chip
      // ("Showing <book> ×") so its memories can be seen; the pick holds until × or another pick.
      if (narrow.matches) return pickBook(s.i);
      const active = li.classList.toggle('active');
      for (const other of ul.children) if (other !== li) other.classList.remove('active');
      view?.focusSource(active ? s.i : null);
    });
    // Picked with the keyboard too.
    li.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      li.click();
    });
    ul.append(li);
  }
  setText('books-count', list.length ? `(${fmt.format(list.length)})` : '');
  if (state.books != null) setText('stat-sources', fmt.format(bookCount()));
}

function renderLearning() {
  const l = state.learning;
  const now = $('now');
  now.classList.toggle('idle', !l);
  renderPill();
  if (l) {
    setText('now-h', 'Reading now');
    setText('now-title', l.title);
    const pct = l.total ? Math.round((100 * l.done) / l.total) : 0;
    $('now-fill').style.setProperty('--p', `${pct}%`);
    $('now-bar').setAttribute('aria-valuenow', String(pct));
    // A downloaded book names the mirror that served it (gutenberg.org or a PGLAF mirror).
    setText('now-sub', `${fmt.format(l.done)} of ${fmt.format(l.total)} passages${l.mirror ? ` · via ${l.mirror}` : ''}`);
  } else {
    setText('now-h', 'Resting between books');
    const next = state.nextFeedAt ? `Next book ${until(state.nextFeedAt)}` : state.feedRemaining === 0 ? 'It has read everything on its reading list' : 'Waiting for the next book';
    setText('now-title', next);
    $('now-fill').style.setProperty('--p', '0%');
    $('now-bar').setAttribute('aria-valuenow', '0');
    setText('now-sub', '');
  }
}

function onStatus(s) {
  if (!s.learning && state.reading && state.generation >= s.generation) state.reading = null;
  // (The status also counts viewers; the page doesn't show it.)
  state.memories = s.memories;
  state.books = s.sources;
  renderStats();
  state.learning = s.learning ? { ...s.learning } : null;
  state.nextFeedAt = s.next_feed_at;
  state.feedRemaining = s.feed_remaining;
  renderLearning();
  if (s.last_learned) {
    setText('last-title', s.last_learned.title);
    const via = s.last_learned.mirror ? ` · via ${s.last_learned.mirror}` : '';
    setText('last-sub', `${fmt.format(s.last_learned.chunks)} new memories · ${ago(s.last_learned.at)}${via}`);
  }
  if (s.generation > state.generation && !s.learning) {
    state.pendingGeneration = s.generation;
    loadSnapshot();
  }
}

// ── Ticker ───────────────────────────────────────────────────────────────────────────────

function tick(text, kind = '') {
  const el = document.createElement('div');
  el.className = `item ${kind}`;
  const time = document.createElement('time');
  time.textContent = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  const span = document.createElement('span');
  span.textContent = text;
  el.append(time, span);
  const t = $('ticker');
  t.prepend(el);
  while (t.children.length > (mobile ? 2 : 6)) t.lastChild.remove();
}

// ── Live events ──────────────────────────────────────────────────────────────────────────

function onLearn(e) {
  const src = e.source;
  // The brain's memories, counting the book being read batch by batch.
  if (typeof e.memories === 'number') {
    state.memories = e.memories;
    renderStats();
  }
  if (e.phase === 'start') {
    state.learning = { title: src.title, done: 0, total: e.total, mirror: src.mirror };
    if (!state.reading || state.reading.origin !== src.origin) {
      state.reading = { index: src.index, title: src.title, color: src.color, origin: src.origin, at: e.at, ids: [], positions: [] };
    }
    renderLearning();
    if (src.index >= state.sources.length) {
      state.sources[src.index] = { title: src.title, color: src.color, chunks: 0, learned_at: e.at, origin: src.origin };
      renderBooks();
    }
    // A replay: the book was already being read when this page connected.
    const via = src.mirror ? ` · downloaded from ${src.mirror}` : '';
    if (!e.replay) tick(`Started reading ${src.title} · ${fmt.format(e.total)} passages${via}`, 'learn');
  } else if (e.phase === 'batch') {
    if (!state.reading || state.reading.origin !== src.origin) {
      state.reading = { index: src.index, title: src.title, color: src.color, origin: src.origin, at: e.at, ids: [], positions: [] };
      showReading();
    }
    const known = new Set(state.reading.ids);
    for (let j = 0; j < e.ids.length; j++) {
      if (known.has(e.ids[j])) continue;
      state.reading.ids.push(e.ids[j]);
      state.reading.positions.push(e.positions[3 * j], e.positions[3 * j + 1], e.positions[3 * j + 2]);
    }
    view?.addPoints(e.ids, e.positions, src.index, src.color, { instant: !!e.replay });
    if (e.replay) tick(`Reading ${src.title} · ${fmt.format(e.done)} of ${fmt.format(e.total)} passages so far`, 'learn');
    state.learning = { title: src.title, done: e.done, total: e.total, mirror: src.mirror };
    renderLearning();
    const s = state.sources[src.index];
    if (s) {
      s.chunks = Math.max(s.chunks || 0, e.done);
      const el = state.bookCounts?.get(src.index);
      if (el) el.textContent = fmt.format(s.chunks);
    }
  } else if (e.phase === 'done') {
    tick(`Learned ${src.title}: ${fmt.format(e.total)} new memories`, 'learn');
    state.learning = null;
    renderLearning();
  } else if (e.phase === 'failed') {
    tick(`Couldn't finish ${src.title}; it will try again later`, 'warn');
    state.learning = null;
    state.reading = null;
    renderLearning();
    loadSnapshot();
  }
}

// Recalls are matched to our own search by their set of hit ids.
const recallKey = (ids) => [...ids].sort((a, b) => a - b).join(',');

function tickRecall(e, mine) {
  const n = e.hits.length;
  tick(`${mine ? 'You asked' : 'A visitor asked'} a question · ${n} ${n === 1 ? 'memory' : 'memories'} recalled (${e.confidence} confidence)`, 'recall');
}

function onRecall(e) {
  // The server announces a recall before it answers the one who asked: hold recalls that
  // arrive while our own search is in flight, to tell ours from others'.
  if (state.searching) {
    state.stashedRecalls.push(e);
    return;
  }
  const mine = state.myRecall && Date.now() - state.myRecall.at < 5000 && state.myRecall.key === recallKey(e.hits);
  if (mine) state.myRecall = null;
  // Someone else's question: a probe dives to the memories it recalled, the same lines join
  // them and they are drawn together (never any text).
  else view?.recallFlight(e.hits, { confidence: e.confidence });
  tickRecall(e, mine);
}

function flushRecalls(myKey) {
  for (const e of state.stashedRecalls) {
    const mine = myKey !== null && recallKey(e.hits) === myKey;
    if (!mine) view?.recallFlight(e.hits, { confidence: e.confidence });
    tickRecall(e, mine);
  }
  state.stashedRecalls = [];
}

function onLayout(e) {
  state.pendingGeneration = e.generation;
  if (e.reason === 'refit') {
    tick(
      state.layout === 'pca-3d'
        ? 'The map re-arranged itself to fit what it has learned (a new projection was fitted)'
        : 'Reorganising its memory map — similar passages move closer together',
      'layout',
    );
  }
  loadSnapshot({ animate: e.reason === 'refit' });
}

function onDream(e) {
  view?.dream(e.links || []);
}

let source = null;
let retry = 1000;

function setLive(on) {
  document.body.classList.toggle('offline', !on);
  setText('live-label', on ? 'LIVE' : 'reconnecting…');
}

function connect() {
  source = new EventSource(api('events'));
  const on = (name, fn) =>
    source.addEventListener(name, (ev) => {
      try {
        fn(JSON.parse(ev.data));
      } catch (err) {
        console.warn(name, err);
      }
    });
  source.addEventListener('open', () => {
    setLive(true);
    retry = 1000;
    if (state.connectedOnce) loadSnapshot();
    state.connectedOnce = true;
  });
  source.addEventListener('error', () => {
    setLive(false);
    if (source.readyState === EventSource.CLOSED) {
      source.close();
      setTimeout(connect, retry);
      retry = Math.min(retry * 2, 30000);
    }
  });
  on('status', onStatus);
  on('learn', onLearn);
  on('recall', onRecall);
  on('layout', onLayout);
  on('dream', onDream);
}

// ── Search ───────────────────────────────────────────────────────────────────────────────
//
// A question, staged (the view animates each stage):
//   1 recalling   the probe dives into the cube while the server searches, then turns to the
//                 top hits and sends a ripple through that region;
//   2 candidates  the hits light up in rank order, brighter the more relevant;
//   3 choosing    (written answers) the passages the writer reads swell, the rest fade back;
//   4 curating    the answer streams in; each citation [n] gets a numbered badge on its memory;
//   5 checking    a sweep passes over each cited memory while its sentence is checked;
//   then it settles: "Answer ready", or "I quoted the passage instead".

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const now = () => performance.now();
let askSeq = 0;

function hitIds(h) {
  return [h.id, ...(Array.isArray(h.also) ? h.also : [])];
}

function setStatus(text, kind = 'busy') {
  const el = $('answer-status');
  if (!text) {
    el.hidden = true;
    return;
  }
  el.hidden = false;
  el.className = `answer-status ${kind}`;
  setText('answer-status-text', text);
}

// ── Citations: chips in the text, the connector line to their memory ──

let connector = null;

function showConnector(el, id) {
  if (mobile || !view) return;
  const svg = $('connector');
  const line = $('connector-line');
  const dot = $('connector-dot');
  connector = el;
  const step = () => {
    if (connector !== el) return;
    const p = el.isConnected ? view.screenPosition(id) : null;
    if (!p) {
      svg.toggleAttribute('hidden', true);
    } else {
      // From the edge of the answer panel, level with the citation, to the memory.
      const r = el.getBoundingClientRect();
      const box = $('answer').getBoundingClientRect();
      const x1 = p.x < box.left ? box.left - 2 : p.x > box.right ? box.right + 2 : r.right + 2;
      line.setAttribute('x1', String(x1));
      line.setAttribute('y1', String(r.top + r.height / 2));
      line.setAttribute('x2', String(p.x));
      line.setAttribute('y2', String(p.y));
      dot.setAttribute('cx', String(p.x));
      dot.setAttribute('cy', String(p.y));
      svg.toggleAttribute('hidden', false);
    }
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

function hideConnector() {
  connector = null;
  // (An <svg> has no `hidden` property: the attribute.)
  $('connector').toggleAttribute('hidden', true);
}

/** Hover, focus or tap on `el`: memory `ids[0]` pulses, the camera glides towards it, and a
 *  line joins them (desktop). */
function bindMemory(el, ids) {
  const on = () => {
    if (!ids?.length) return;
    view?.focusMemory(ids[0]);
    showConnector(el, ids[0]);
    el.classList.add('on');
  };
  const off = () => {
    view?.unfocus();
    hideConnector();
    el.classList.remove('on');
  };
  if (!mobile) {
    el.addEventListener('mouseenter', on);
    el.addEventListener('mouseleave', off);
  }
  el.addEventListener('focus', on);
  el.addEventListener('blur', off);
}

const CITE = /\[(\d{1,2}(?:\s*,\s*\d{1,2})*)\]/g;

/** The citation numbers in `text`, in order of first appearance. */
function citedNumbers(text) {
  const seen = [];
  for (const m of text.matchAll(CITE)) for (const n of m[1].split(',').map((x) => parseInt(x, 10))) if (!seen.includes(n)) seen.push(n);
  return seen;
}

/** The answer text, its [n] citations as chips that point at their memories. */
function renderText(text, sources, { draft = false, muted = false } = {}) {
  const p = $('answer-text');
  p.replaceChildren();
  p.classList.toggle('draft', draft);
  p.classList.toggle('abstained', muted);
  let last = 0;
  for (const m of text.matchAll(CITE)) {
    p.append(document.createTextNode(text.slice(last, m.index)));
    for (const n of m[1].split(',').map((x) => parseInt(x, 10))) {
      const chip = document.createElement('span');
      chip.className = 'cite';
      chip.textContent = String(n);
      const ids = sources.get(n);
      if (ids) {
        chip.tabIndex = 0;
        chip.setAttribute('role', 'button');
        chip.setAttribute('aria-label', `Source ${n}: show its memory`);
        bindMemory(chip, ids);
      }
      p.append(chip);
    }
    last = m.index + m[0].length;
  }
  p.append(document.createTextNode(text.slice(last)));
}

/** The passages, best first; `cited`: id → citation numbers. */
function renderHits(j, cited = new Map()) {
  const ol = $('hits');
  ol.replaceChildren();
  // The server lists a passage once; `also` are hits with the same passage (lit up too).
  for (const h of j.hits) {
    const ids = hitIds(h);
    const ns = [...new Set(ids.flatMap((id) => cited.get(id) || []))].sort((a, b) => a - b);
    const li = document.createElement('li');
    li.tabIndex = 0;
    const head = document.createElement('div');
    head.className = 'h';
    const sw = document.createElement('i');
    sw.className = 'swatch';
    const s = h.source != null ? state.sources[h.source] : null;
    if (s) sw.style.setProperty('--c', s.color);
    const label = document.createElement('span');
    label.className = 'label';
    label.textContent = (ns.length ? `[${ns.join(', ')}] ` : '') + h.label;
    const rel = document.createElement('span');
    rel.className = `rel ${h.relevance}`;
    rel.textContent = h.relevance;
    head.append(sw, label, rel);
    const p = document.createElement('p');
    p.textContent = h.snippet;
    li.append(head, p);
    bindMemory(li, ids);
    li.addEventListener('click', () => view?.pulse(ids));
    ol.append(li);
  }
}

/** The search response's own (quoted) answer, with `note` when it replaces a written one;
 *  `used`: the memories it came from, which stay lit with its sources (the rest faintly). */
function showQuoted(j, note = '', used = []) {
  const sources = new Map(j.answer.citations.map((c) => [c.n, idsOf(j, c.id)]));
  renderText(j.answer.text, sources, { muted: j.answer.mode === 'abstained' });
  $('answer-label').hidden = true;
  $('answer-note').hidden = !note;
  setText('answer-note', note);
  const cited = new Map();
  for (const c of j.answer.citations) for (const id of idsOf(j, c.id)) cited.set(id, [c.n]);
  renderHits(j, cited);
  view?.clearBadges();
  for (const c of j.answer.citations) view?.badge(c.n, c.id);
  view?.settle([...new Set([...cited.keys(), ...used])], j.hits.flatMap(hitIds));
}

/** A hit's id with the ids folded into it. */
function idsOf(j, id) {
  const h = j.hits.find((x) => hitIds(x).includes(id));
  return h ? hitIds(h) : [id];
}

function clearAnswer() {
  askSeq++;
  closeStream();
  $('answer').hidden = true;
  $('hits').replaceChildren();
  hideConnector();
  view?.clearHighlight();
  view?.clearRecall();
  document.body.classList.remove('answering');
  updateFrame();
}

/** The answer card as a question starts: an answer and its passages (not a notice). */
function resetCard() {
  $('answer').classList.remove('is-notice', 'compact');
  delete $('answer').dataset.kind;
  setText('answer-h', 'From the books');
  $('notice').hidden = true;
  $('notice-links').replaceChildren();
  $('hits').hidden = false;
  $('hits').replaceChildren();
  renderText('', new Map());
  $('answer-label').hidden = true;
  $('answer-note').hidden = true;
}

/** A notice instead of an answer (`{kind, text, links}`; "crisis": someone may be in danger):
 *  calm, with its links (tel:, sms: and https: only), no recall, no passages. */
function showNotice(n) {
  view?.clearRecall();
  setStatus('');
  $('answer').classList.add('is-notice', 'compact');
  setText('answer-h', 'From SAGE');
  $('answer').dataset.kind = typeof n.kind === 'string' ? n.kind.slice(0, 20) : '';
  renderText('', new Map());
  $('hits').replaceChildren();
  $('hits').hidden = true;
  setText('notice-text', typeof n.text === 'string' ? n.text : '');
  const links = $('notice-links');
  links.replaceChildren();
  for (const l of (Array.isArray(n.links) ? n.links : []).slice(0, 6)) {
    const label = typeof l?.label === 'string' ? l.label.trim().slice(0, 80) : '';
    if (!label) continue;
    const href = safeHref(l.href);
    let el;
    if (href) {
      el = document.createElement('a');
      el.href = href;
      el.rel = 'noopener noreferrer';
      if (href.startsWith('https:')) el.target = '_blank';
    } else {
      // Not a link the page renders: the words only.
      el = document.createElement('span');
    }
    el.className = 'notice-link';
    el.textContent = label;
    links.append(el);
  }
  links.hidden = !links.children.length;
  $('notice').hidden = false;
}

// ── The answer stream ──
//
// Opened as soon as the search response arrives (the server starts writing then; a ticket
// is single use and expires after 60 s); its events wait in a queue and are played in step
// with the animation. Closed on Clear or a new question.

let stream = null;

function openStream(ticket) {
  closeStream();
  const ctrl = new AbortController();
  const queue = new EventQueue();
  fetch(api(`answer/${encodeURIComponent(ticket)}`), { headers: { Accept: 'text/event-stream' }, signal: ctrl.signal, cache: 'no-store' })
    .then((res) => (res.ok && res.body ? pumpEvents(res.body, queue) : queue.end()))
    .catch(() => queue.end());
  stream = { ctrl, queue };
  return stream;
}

function closeStream() {
  if (!stream) return;
  stream.ctrl.abort();
  stream.queue.end();
  stream = null;
}

// ── Asking ──

async function ask(q) {
  const seq = ++askSeq;
  const current = () => seq === askSeq;
  closeStream();
  const btn = $('ask-btn');
  btn.disabled = true;
  btn.textContent = '…';
  hideConnector();
  resetCard();
  $('answer').hidden = false;
  document.body.classList.add('answering');
  updateFrame();
  setStatus('Recalling the memories that match…');
  view?.clearHighlight();
  view?.beginRecall();
  let myKey = null;
  let j = null;
  state.searching = true;
  try {
    const res = await fetch(api('search'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ q }),
    });
    const body = await res.json().catch(() => ({}));
    if (!res.ok) {
      setStatus('');
      renderText(body.message || `Something went wrong (HTTP ${res.status}).`, new Map(), { muted: true });
      view?.clearRecall();
      return;
    }
    j = body;
    if (!Array.isArray(j.hits)) j.hits = [];
    myKey = recallKey(j.hits.flatMap(hitIds));
    state.myRecall = { key: myKey, at: Date.now() };
  } catch {
    setStatus('');
    renderText('The Observatory is unreachable right now.', new Map(), { muted: true });
    view?.clearRecall();
    return;
  } finally {
    state.searching = false;
    flushRecalls(myKey);
    btn.disabled = false;
    btn.textContent = 'Ask';
  }
  if (!current()) return;
  if (j.notice && typeof j.notice === 'object') {
    showNotice(j.notice);
    return;
  }
  // With a written answer coming, the passages wait for the probe to arrive: a refusal that
  // has arrived by then (the server declines at once) is shown alone, with no passages or lines.
  const written = j.hits.length && j.curate?.ticket ? openStream(j.curate.ticket) : null;
  if (!written || !view) renderHits(j);
  if (!j.hits.length) {
    view?.clearRecall();
    setStatus('');
    showQuoted(j);
    return;
  }
  // 1–2: the probe reaches the top hits, then they light up in rank order, joined by lines.
  const kind = recallKind(j.confidence, j.hits.map((h) => h.relevance));
  setStatus(`Recalled ${j.hits.length} ${j.hits.length === 1 ? 'passage' : 'passages'}; lighting them up by relevance…`);
  if (view) {
    await view.recallArrive(j.hits.slice(0, 3).map((h) => h.id));
    // (Reduced motion: no probe flight to wait for; the stream gets a moment.)
    if (written && reducedMotion) await sleep(300);
    if (!current()) return;
    if (written?.queue.has('declined')) {
      await streamAnswer(j, seq, written.queue, kind);
      return;
    }
    if (written) renderHits(j);
    // The camera glides in to frame the hits (not when nothing came together).
    view.frameRecall(j.hits.flatMap(hitIds), { kind });
    const secs = view.candidates(j.hits.map((h) => ({ ids: hitIds(h), relevance: h.relevance })), { kind });
    await sleep(secs * 1000 + 250);
    if (!current()) return;
  }
  if (written) {
    await streamAnswer(j, seq, written.queue, kind);
  } else {
    // The memories that answered (all but the unrelated ones) stay lit and are drawn together
    // for a few seconds, then let go.
    const used = kind === 'none' ? [] : j.hits.filter((h) => h.relevance !== 'none').flatMap(hitIds);
    setStatus('');
    showQuoted(j, '', used);
    view?.gather(used, { kind });
    view?.release(6);
  }
}

/** Stages 3–5: the written answer, played from the stream's queue. */
async function streamAnswer(j, seq, queue, kind) {
  const current = () => seq === askSeq;
  const allIds = j.hits.flatMap(hitIds);
  let sources = new Map();
  let shown = '';
  let draft = '';
  let stageAt = now();
  let sweepsEnd = now();
  let sweepSlot = 0;
  let finished = false;
  let used = [];
  setStatus('Choosing which passages to read…');

  const quoteInstead = (note, reason = '') => {
    finished = true;
    view?.clearBadges();
    view?.resetCited();
    view?.release(3);
    if (j.answer.mode === 'abstained') {
      // No sentence of the passages answers it either: say why there's no written answer (a
      // failed check only when that's what happened: the model may be resting, busy, or over
      // its hourly budget), and point at them.
      const cut = note.indexOf(': ');
      const why =
        reason === 'checks_failed'
          ? "I couldn't write an answer that passed its checks from these passages"
          : `I couldn't write an answer this time${cut >= 0 ? `: ${note.slice(cut + 2).replace(/\.$/, '')}` : ''}`;
      showQuoted(j, `${why}. The passages are below.`, used);
      setStatus('See the passages below', 'quoted');
      return;
    }
    showQuoted(j, note, used);
    setStatus('I quoted the passage instead', 'quoted');
  };
  const cite = () => {
    for (const n of citedNumbers(shown)) {
      if (!sources.has(n)) continue;
      view?.badge(n, sources.get(n)[0]);
      view?.markCited(sources.get(n));
    }
  };
  const typeTo = async (target) => {
    if (reducedMotion) {
      shown = target;
    }
    while (shown.length < target.length && current()) {
      const step = Math.max(2, Math.ceil((target.length - shown.length) / 24));
      shown = target.slice(0, shown.length + step);
      renderText(shown, sources, { draft: true });
      cite();
      await sleep(28);
    }
    renderText(shown, sources, { draft: true });
    cite();
  };
  const atLeast = async (ms) => {
    const wait = stageAt + (reducedMotion ? 0 : ms) - now();
    if (wait > 0) await sleep(wait);
    stageAt = now();
  };

  const handle = async (name, d) => {
    if (name === 'stage' && d.stage === 'waking') {
      // The model was resting (unloaded): loading it takes seconds, up to a minute from disk.
      setStatus('Waking up my writing model…');
    } else if (name === 'stage' && d.stage === 'choosing') {
      await atLeast(500);
      sources = new Map((d.sources || []).map((x) => [x.n, [x.id, ...(x.also || [])]]));
      used = [...sources.values()].flat();
      view?.choose(used, allIds);
      // The passages it reads are drawn together.
      view?.gather(used, { kind });
      setStatus(`Reading the ${sources.size === 1 ? 'passage' : `${sources.size} passages`} it chose…`);
    } else if (name === 'stage' && d.stage === 'curating') {
      await atLeast(700);
      setStatus('Writing an answer from them…');
      renderText('', sources, { draft: true });
    } else if (name === 'token') {
      draft += d.t;
      await typeTo(draft);
    } else if (name === 'stage' && d.stage === 'checking') {
      await typeTo(draft);
      stageAt = now();
      sweepsEnd = now();
      setStatus('Checking each sentence against its passage…');
    } else if (name === 'check') {
      // A sweep over each memory the sentence cites, one after another.
      for (const n of d.cites || []) {
        const id = sources.get(n)?.[0];
        if (id === undefined) continue;
        view?.sweep(id, d.ok, sweepSlot * 0.5);
        sweepSlot++;
      }
      sweepsEnd = Math.max(sweepsEnd, stageAt + (reducedMotion ? 0 : sweepSlot * 500 + 450));
    } else if (name === 'done') {
      const wait = sweepsEnd - now();
      if (wait > 0) await sleep(wait);
      finished = true;
      const cites = new Map((d.citations || []).map((c) => [c.n, [c.id, ...(c.also || [])]]));
      for (const [n, ids] of cites) sources.set(n, ids);
      renderText(d.text, sources);
      $('answer-label').hidden = false;
      $('answer-note').hidden = true;
      const cited = new Map();
      for (const c of d.citations || []) for (const id of [c.id, ...(c.also || [])]) cited.set(id, [...(cited.get(id) || []), c.n]);
      renderHits(j, cited);
      for (const c of d.citations || []) view?.badge(c.n, c.id);
      view?.markCited([...cited.keys()]);
      view?.settle([...cited.keys()], allIds);
      view?.release(3);
      setStatus('Answer ready', 'ok');
      return false;
    } else if (name === 'fallback') {
      const wait = sweepsEnd - now();
      if (wait > 0) await sleep(wait);
      quoteInstead(d.note || "I've quoted the passage instead of writing an answer.", d.reason);
      return false;
    } else if (name === 'declined') {
      // A refusal only: no passages, nothing lit.
      finished = true;
      view?.clearRecall();
      renderText(typeof d.text === 'string' ? d.text : '', new Map(), { muted: true });
      $('hits').replaceChildren();
      $('hits').hidden = true;
      $('answer').classList.add('compact');
      $('answer-label').hidden = true;
      $('answer-note').hidden = true;
      setStatus('');
      return false;
    }
    return true;
  };

  try {
    // A refusal that has already arrived is shown at once, without the stages before it.
    const declined = queue.has('declined');
    for (;;) {
      const ev = await queue.next();
      if (!ev || !current()) break;
      if (declined && ev.name !== 'declined') continue;
      if ((await handle(ev.name, ev.data)) === false || !current()) break;
    }
  } catch {
    // A broken event: fall through to the quote.
  }
  if (current() && !finished) quoteInstead("I've quoted the passage instead of writing an answer.");
}

$('ask-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const q = $('q').value.trim();
  if (q) ask(q.slice(0, 300));
});
$('clear').addEventListener('click', () => {
  clearAnswer();
  $('q').value = '';
});

// ── About, the details sheet, hover ──────────────────────────────────────────────────────

const about = $('about');
$('about-btn').addEventListener('click', () => (about.showModal ? about.showModal() : (about.open = true)));
$('about-close').addEventListener('click', () => about.close());
$('about-x').addEventListener('click', () => about.close());
about.addEventListener('close', () => $('about-btn').focus());
$('about-btn').addEventListener('click', () => {
  about.scrollTop = 0;
  $('about-x').focus();
});
about.addEventListener('click', (e) => {
  if (e.target === about) about.close();
});

// The pill opens the details (desktop: a popover under it; phone: a bottom sheet). Closed with
// ×, Escape or a tap outside; never remembered between visits.
const pill = $('pill');
const sheet = $('sheet');

function openSheet() {
  sheet.hidden = false;
  pill.setAttribute('aria-expanded', 'true');
  $('sheet-body').scrollTop = 0;
  $('sheet-x').focus();
}

function closeSheet({ focusPill = true } = {}) {
  if (sheet.hidden) return;
  sheet.hidden = true;
  pill.setAttribute('aria-expanded', 'false');
  // A book picked in the legend shows only while the legend does (on a phone, while its chip does).
  if (state.picked == null) {
    for (const li of $('books').children) li.classList.remove('active');
    view?.focusSource(null);
  }
  if (focusPill) pill.focus();
}

/** Phone: show only book `i`'s memories, the details closed to a chip naming it. */
function pickBook(i) {
  state.picked = i;
  for (const li of $('books').children) li.classList.toggle('active', Number(li.dataset.i) === i);
  view?.focusSource(i);
  const s = state.sources[i];
  setText('pick-name', s ? shortTitle(s.title) : '');
  $('pick').title = s ? `Showing only ${s.title}` : '';
  // (Its label names the book: the static one only says that one book is shown.)
  $('pick-open').setAttribute('aria-label', s ? `Showing only ${s.title}. Choose another book` : 'Showing one book. Choose another');
  $('pick-sw').style.setProperty('--c', s?.color || '');
  $('pick').hidden = false;
  document.body.classList.add('picked');
  closeSheet({ focusPill: false });
  $('pick-x').focus();
  updateFrame();
}

/** Every book again. */
function unpickBook({ focus = true } = {}) {
  if (state.picked == null) return;
  state.picked = null;
  for (const li of $('books').children) li.classList.remove('active');
  view?.focusSource(null);
  $('pick').hidden = true;
  document.body.classList.remove('picked');
  if (focus) pill.focus();
  updateFrame();
}

$('pick-x').addEventListener('click', () => unpickBook());
$('pick-open').addEventListener('click', () => (sheet.hidden ? openSheet() : closeSheet({ focusPill: false })));

pill.addEventListener('click', () => (sheet.hidden ? openSheet() : closeSheet()));
$('sheet-x').addEventListener('click', () => closeSheet());
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !sheet.hidden && !about.open) {
    e.preventDefault();
    closeSheet();
  }
});
document.addEventListener(
  'pointerdown',
  (e) => {
    if (sheet.hidden || sheet.contains(e.target) || pill.contains(e.target) || $('pick').contains(e.target)) return;
    // Back to the pill only if focus was in the sheet and isn't going somewhere else.
    const elsewhere = e.target.closest?.('input, button, a, textarea, select, [tabindex]');
    closeSheet({ focusPill: sheet.contains(document.activeElement) && !elsewhere });
  },
  true,
);

if (view && !mobile) {
  const tip = $('tip');
  let last = 0;
  $('stage').addEventListener('pointermove', (e) => {
    const t = performance.now();
    if (t - last < 90) return;
    last = t;
    const hit = view.pick(e.clientX, e.clientY);
    const s = hit && state.sources[hit.source];
    if (!s) {
      tip.hidden = true;
      return;
    }
    tip.textContent = s.title;
    tip.style.setProperty('--x', `${e.clientX + 14}px`);
    tip.style.setProperty('--y', `${e.clientY + 14}px`);
    tip.hidden = false;
  });
  $('stage').addEventListener('pointerleave', () => (tip.hidden = true));
}

// The cube goes in the part of the window the question box and the answer card leave free
// (the pill is small and floats over a corner of it).
const narrow = matchMedia('(max-width: 760px)');
function updateFrame() {
  if (narrow.matches) {
    // On a phone the pill goes right below the caption, however many lines that takes.
    const brandBottom = document.querySelector('.brand').getBoundingClientRect().bottom;
    document.documentElement.style.setProperty('--pill-top', `${Math.ceil(brandBottom + 6)}px`);
  }
  if (!view) return;
  const w = window.innerWidth;
  const h = window.innerHeight;
  const form = $('ask-form').getBoundingClientRect();
  const answerEl = $('answer');
  const answer = answerEl.hidden ? null : answerEl.getBoundingClientRect();
  let frame;
  if (narrow.matches) {
    // (While an answer is shown the pill and the chip step aside: the cube keeps its height.)
    const bar = $('pillbar').getBoundingClientRect();
    const top = bar.height ? bar.bottom + 4 : document.querySelector('.brand').getBoundingClientRect().bottom + 6;
    const bottom = Math.min(answer ? answer.top - 6 : form.top - 34, h);
    frame = { left: 0, top, width: w, height: Math.max(120, bottom - top) };
  } else if (form.left > w / 2) {
    // The question box and its answer in a column on the right (narrower windows).
    const right = form.left - 12;
    frame = { left: 0, top: 0, width: Math.max(200, right), height: h };
  } else {
    // The question box at the bottom, the answer card on the left.
    const left = answer && answer.right < w - 300 ? answer.right + 12 : 0;
    frame = { left, top: 0, width: Math.max(200, w - left), height: Math.max(200, form.top - 8) };
  }
  view.setFrame(frame);
}
let frameTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(frameTimer);
  frameTimer = setTimeout(updateFrame, 120);
});
// The answer card grows as an answer streams in: keep the cube in the space it leaves.
if (window.ResizeObserver) {
  new ResizeObserver(() => {
    clearTimeout(frameTimer);
    frameTimer = setTimeout(updateFrame, 120);
  }).observe($('answer'));
}
updateFrame();
document.fonts?.ready.then(updateFrame);

setInterval(renderLearning, 30000);
loadSnapshot().then(connect);
