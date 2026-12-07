// SAGE Observatory: data, live events, search, the status pill and its details. The 3D view
// is in view.js; small pure helpers (tested with node) in lib.js.
// Everything shown from the server goes in with textContent (never as HTML).

import { View, webglAvailable } from './view.js';
import {
  agoText,
  careParts,
  catalogIdsIn,
  EventQueue,
  phraseReply,
  pickSuggestions,
  pickText,
  pumpEvents,
  recallKind,
  richText,
  safeHref,
  SHELVES,
  shelfOf,
  shelfCounts,
  readText,
  matchesFilter,
  shortTitle,
  smallTalkIntent,
  sourceLabel,
  titleList,
  untilText,
  contextTurn,
  declinedTurn,
  hitTitles,
  rewriteText,
  searchBody,
  withTurn,
} from './lib.js';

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
      // Never wait forever: a request that hangs (say, while the server restarts) is given up
      // after 20 s and retried, so the page can't sit on "Connecting…".
      const ctl = new AbortController();
      const timer = setTimeout(() => ctl.abort(), 20000);
      let snap;
      let res;
      try {
        res = await fetch(g ? `${api('snapshot')}?g=${g}` : api('snapshot'), { signal: ctl.signal });
      } finally {
        // Only waiting for the server is limited; a large snapshot on a slow link may take longer.
        clearTimeout(timer);
      }
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      snap = decodeSnapshot(await res.arrayBuffer());
      state.snapshotRetry = 0;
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
      refreshWelcome();
      if (snap.header.stats.dim > 1) for (const el of document.querySelectorAll('.dim')) el.textContent = String(snap.header.stats.dim);
      document.body.classList.toggle('empty', snap.header.points === 0);
    } catch (e) {
      console.warn('snapshot failed', e);
      // Nothing shown yet: try again, backing off up to 30 s.
      if (!state.generation) {
        state.snapshotRetry = Math.min((state.snapshotRetry || 1000) * 2, 30000);
        setTimeout(() => loadSnapshot(), state.snapshotRetry);
      }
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
    const mixed = shelfCounts(state.sources).some(([id]) => id !== 'books');
    const books = state.books != null ? (mixed ? plural(bookCount(), 'source', 'sources') : plural(bookCount(), 'book', 'books')) : '';
    label = [mem, books].filter(Boolean).join(', ') || 'Connecting';
    setText('pill-text', [mem, books].filter(Boolean).join(' · ') || 'Connecting…');
    setText('pill-count', '');
    $('pill-bar').style.setProperty('--p', '0%');
  }
  const aria = `${label}. Details`;
  if (pill.getAttribute('aria-label') !== aria) pill.setAttribute('aria-label', aria);
}

/** The legend: books newest first (a books-only brain), else the shelves with their counts,
 *  each opened to list its sources, and a filter box. */
function renderBooks() {
  const ul = $('books');
  ul.replaceChildren();
  state.bookCounts = new Map();
  // (A book being read may sit past a gap, if the snapshot is older than the events.)
  const list = state.sources.map((s, i) => (s ? { ...s, i } : null)).filter(Boolean).reverse();
  const counts = shelfCounts(list);
  const mixed = counts.some(([id]) => id !== 'books');
  const filter = $('legend-filter');
  filter.hidden = !mixed;
  const query = filter.hidden ? '' : filter.value.trim();
  state.openShelves ??= new Set();
  for (const [shelf, n] of mixed ? counts : [['books', list.length]]) {
    const items = list.filter((s) => !mixed || shelfOf(s.origin) === shelf);
    const shown = query ? items.filter((s) => matchesFilter(s.title, query)) : items;
    if (mixed) {
      if (query && !shown.length) continue;
      const open = !!query || state.openShelves.has(shelf);
      const head = document.createElement('li');
      head.className = 'shelf';
      head.tabIndex = 0;
      head.setAttribute('role', 'button');
      head.setAttribute('aria-expanded', String(open));
      const sw = document.createElement('i');
      sw.className = 'swatch';
      sw.style.setProperty('--c', items[0]?.color || '');
      const t = document.createElement('span');
      t.className = 't';
      t.textContent = `${open ? '▾' : '▸'} ${SHELVES.find((x) => x.id === shelf)?.name || shelf}`;
      const c = document.createElement('span');
      c.className = 'n';
      c.textContent = query ? `${fmt.format(shown.length)} of ${fmt.format(n)}` : fmt.format(n);
      head.append(sw, t, c);
      const toggle = () => {
        if (state.openShelves.has(shelf)) state.openShelves.delete(shelf);
        else state.openShelves.add(shelf);
        renderBooks();
        ul.querySelector(`li.shelf[data-shelf="${shelf}"]`)?.focus();
      };
      head.dataset.shelf = shelf;
      head.addEventListener('click', toggle);
      head.addEventListener('keydown', (e) => {
        if (e.key !== 'Enter' && e.key !== ' ') return;
        e.preventDefault();
        toggle();
      });
      ul.append(head);
      if (!open) {
        // Counted all the same (the counts update while a document is read).
        continue;
      }
    }
    for (const s of shown) ul.append(legendEntry(ul, s, mixed));
  }
  setText('books-count', list.length ? `(${fmt.format(list.length)})` : '');
  setText('books-h', mixed ? 'Sources' : 'Books');
  setText('stat-sources-label', mixed ? 'sources' : 'books');
  setText('colour-by', mixed ? 'shelf' : 'book');
  setText('caption-lead', mixed ? 'A public brain reading open sources. ' : 'A public brain reading public-domain books. ');
  const [what, other] = mixed ? ['what it has read', 'the books it has read'] : ['the books it has read', 'what it has read'];
  $('q').placeholder = $('q').placeholder.replace(other, what);
  for (const p of document.querySelectorAll('.fineprint')) if (p.textContent.includes(other)) p.textContent = p.textContent.replace(other, what);
  if (state.books != null) setText('stat-sources', fmt.format(bookCount()));
}

/** One source in the legend (hover or focus previews its memories, a click picks it). */
function legendEntry(ul, s, nested) {
  const li = document.createElement('li');
  li.tabIndex = 0;
  if (nested) li.className = 'in-shelf';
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
  return li;
}
$('legend-filter').addEventListener('input', () => renderBooks());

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
    if (state.connectedOnce || !state.generation) loadSnapshot();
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

// ── The chat ─────────────────────────────────────────────────────────────────────────────
//
// A thread of messages, kept only in this tab. Greetings, thanks and questions about SAGE
// itself are answered by the page from about.json, with no search (nothing is sent). Anything
// else is a question for the books, staged (the view animates each stage):
//   1 recalling   the probe dives into the cube while the server searches, then turns to the
//                 top hits and sends a ripple through that region; SAGE's reply (the quote)
//                 appears as it arrives, and the cube carries on:
//   2 candidates  the hits light up in rank order, brighter the more relevant;
//   3 choosing    (written answers) the passages the writer reads swell, the rest fade back;
//   4 curating    the answer streams into the reply; each citation [n] gets a numbered badge
//                 on its memory, numbered as the reply's source chips;
//   5 checking    a sweep passes over each cited memory while its sentence is checked;
//   then it settles: the written answer, or the quote instead (with a quiet note).

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const now = () => performance.now();
let askSeq = 0;
// The last few turns of this conversation (lib.js contextTurn), sent with each question so a
// follow-up can be understood; in this tab only, never stored; New chat forgets them.
let history = [];

function hitIds(h) {
  return [h.id, ...(Array.isArray(h.also) ? h.also : [])];
}

// If about.json can't be read (it is served with the page, so rarely): plain words, and no
// small talk (it goes to search).
const FALLBACK_TEXTS = {
  welcome: "Hi, I'm SAGE. Ask me about the books I've read.",
  intents: {},
  replies: {
    quote: 'From {book}:',
    unsure: 'Perhaps, from {book}:',
    near: 'Passages in {book} come close, but none of them answers it directly.',
    abstain: "I haven't read anything about that yet. So far I've read {books}, including {titles}.",
    abstain_empty: "I haven't read anything about that yet.",
    suggest: 'You could ask me:',
    unreachable: "I can't reach my memory right now. Try again in a moment.",
    written_footnote: 'Written by a small local AI from the passages I recalled, each sentence checked against them — it can still be wrong',
    thinking: 'SAGE is thinking…',
  },
};

const chat = {
  texts: null, // about.json
  catalog: null, // questions.json: questions to suggest, per book
  busy: false, // a reply is on its way (sending waits)
  started: false, // the visitor has said something (New chat shows)
  recent: [], // questions asked or suggested lately (not suggested again soon)
  welcome: null,
  gen: 0, // New chat starts a new one: replies to the old thread are dropped
};
const thread = $('thread');
const qBox = $('q');

const replies = () => ({ ...FALLBACK_TEXTS.replies, ...(chat.texts?.replies || {}) });

async function loadJson(name) {
  try {
    const res = await fetch(`${base}/assets/${name}`);
    if (res.ok) return await res.json();
  } catch {
    // (Below: the fallback.)
  }
  return null;
}

Promise.all([loadJson('about.json'), loadJson('questions.json')]).then(([texts, catalog]) => {
  chat.texts = texts && typeof texts === 'object' ? texts : FALLBACK_TEXTS;
  chat.catalog = catalog && typeof catalog === 'object' ? catalog : { books: {} };
  if (!chat.started) renderWelcome();
});

// ── Building messages (text only, with textContent) ──

function el(tag, cls = '', text = null) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

function rich(tag, cls, segments) {
  const p = el(tag, cls);
  for (const s of segments) p.append(s.em ? el('em', '', s.text) : document.createTextNode(s.text));
  return p;
}

/** Scroll the thread so `node` shows: all of it if it fits, else its top. */
function reveal(node) {
  if (!node?.isConnected) return;
  const top = node.getBoundingClientRect().top - thread.getBoundingClientRect().top + thread.scrollTop;
  const max = thread.scrollHeight - thread.clientHeight;
  const bottom = top + node.offsetHeight - thread.clientHeight;
  thread.scrollTop = Math.max(0, Math.min(max, top - 10, Math.max(bottom + 10, thread.scrollTop)));
}

function sageMessage(cls = '') {
  const m = el('div', `msg sage ${cls}`.trim());
  const body = el('div', 'body');
  m.append(el('span', 'who', 'SAGE'), body);
  return { m, body };
}

function userMessage(text) {
  const m = el('div', 'msg me');
  m.append(el('span', 'sr', 'You: '), el('p', 'text', text));
  thread.append(m);
  reveal(m);
}

/** The books it has finished (not the one it is reading). */
function finishedBooks() {
  return state.sources.filter((s) => s && !(state.reading && s.origin === state.reading.origin));
}

/** Questions to suggest (none asked or suggested lately). */
function suggestions(n) {
  if (!chat.catalog) return [];
  const have = catalogIdsIn(finishedBooks(), chat.catalog);
  return pickSuggestions(chat.catalog, have, { n, exclude: chat.recent });
}

function remember(questions) {
  chat.recent.push(...questions);
  chat.recent = chat.recent.slice(-30);
}

/** Two or three titles of books it has read: those of `picked` first. */
function someTitles(picked = [], n = 3) {
  const out = [...new Set(picked.map((s) => s.title).filter(Boolean))].slice(0, n);
  const rest = finishedBooks()
    .map((s) => shortTitle(s.title))
    .filter((t) => t && !out.includes(t));
  while (out.length < n && rest.length) out.push(rest.splice(Math.floor(Math.random() * rest.length), 1)[0]);
  return out;
}

function suggestBlock(list, label) {
  const d = el('div', 'suggest');
  if (label) d.append(el('p', 'suggest-h', label));
  const ul = el('ul', 'sqs');
  ul.setAttribute('aria-label', 'Suggested questions');
  for (const s of list) {
    const li = el('li');
    const b = el('button', 'sq', s.q);
    b.type = 'button';
    b.addEventListener('click', () => send(s.q));
    li.append(b);
    ul.append(li);
  }
  d.append(ul);
  remember(list.map((s) => s.q));
  return d;
}

/** The empty chat: SAGE's greeting and a few questions to start with. */
function renderWelcome() {
  if (!chat.texts) return;
  const { m, body } = sageMessage('is-welcome');
  body.append(rich('p', 'lead', richText(pickText(chat.texts.welcome, answers))));
  const list = suggestions(mobile ? 3 : 4);
  if (list.length) body.append(suggestBlock(list, ''));
  thread.replaceChildren(m);
  chat.welcome = m;
}

/** A snapshot arrived: the welcome gets its starters if it had none (its books weren't known). */
function refreshWelcome() {
  if (!chat.started && chat.texts && !chat.welcome?.querySelector('.sq')) renderWelcome();
}

// ── Sources: chips, the popover with the passage, the memory in the cube ──

let connector = null;

/** Desktop: a thin line from the edge of the chat, level with the source, to its memory. */
function showConnector(target, id) {
  if (mobile || !view) return;
  const svg = $('connector');
  const line = $('connector-line');
  const dot = $('connector-dot');
  connector = target;
  const step = () => {
    if (connector !== target) return;
    const p = target.isConnected ? view.screenPosition(id) : null;
    if (!p) {
      svg.toggleAttribute('hidden', true);
    } else {
      const r = target.getBoundingClientRect();
      const box = $('chat').getBoundingClientRect();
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

const pop = $('popover');
let active = null;
let hideTimer = 0;

/** Hover, focus or tap on a source: its memory pulses, the camera glides towards it, a line
 *  joins them (desktop), and the popover shows the book and the passage. */
function showSource(target, c) {
  clearTimeout(hideTimer);
  if (active?.target === target) return;
  if (active) endSource();
  active = { target, c };
  const ids = hitIds(c.hit);
  view?.focusMemory(c.id ?? ids[0]);
  showConnector(target, c.id ?? ids[0]);
  target.classList.add('on');
  const h = c.hit;
  setText('pop-book', h.title || sourceLabel(h));
  setText('pop-head', String(h.heading || '').split(' › ').filter(Boolean).pop() || '');
  setText('pop-text', h.snippet || '');
  $('pop-head').hidden = !$('pop-head').textContent;
  renderPopMeta(h);
  pop.hidden = false;
  $('pop-text').scrollTop = 0;
  const r = target.getBoundingClientRect();
  const w = pop.offsetWidth;
  const ht = pop.offsetHeight;
  const x = Math.max(8, Math.min(r.left, window.innerWidth - w - 8));
  const y = r.top - ht - 8 >= 8 ? r.top - ht - 8 : Math.min(r.bottom + 8, window.innerHeight - ht - 8);
  pop.style.setProperty('--x', `${Math.round(x)}px`);
  pop.style.setProperty('--y', `${Math.round(y)}px`);
}

/** Under the passage: where it comes from (shelf, attribution, licence) and its original. */
function renderPopMeta(h) {
  const meta = $('pop-meta');
  const d = h.doc;
  meta.replaceChildren();
  meta.hidden = !d;
  if (!d) return;
  const shelf = SHELVES.find((s) => s.id === (d.shelf || shelfOf(h.origin)));
  if (shelf) meta.append(el('span', 'pop-shelf', shelf.name));
  if (d.attribution) meta.append(el('span', 'pop-credit', d.attribution));
  const license = safeHref(d.license_url);
  if (d.license) {
    const l = license ? el('a', 'pop-license', d.license) : el('span', 'pop-license', d.license);
    if (license) {
      l.href = license;
      l.target = '_blank';
      l.rel = 'noopener noreferrer';
    }
    meta.append(l);
  }
  const url = safeHref(d.url);
  if (url && url.startsWith('https://')) {
    const a = el('a', 'pop-open', 'Open original');
    a.href = url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    meta.append(a);
  }
}

function endSource() {
  clearTimeout(hideTimer);
  if (!active) return;
  active.target.classList.remove('on');
  active = null;
  view?.unfocus();
  hideConnector();
  pop.hidden = true;
}

function endSoon() {
  clearTimeout(hideTimer);
  hideTimer = setTimeout(endSource, 200);
}

function bindSource(target, c) {
  if (mobile) {
    // A tap shows it, another tap (or a tap elsewhere) hides it.
    target.addEventListener('click', () => (active?.target === target ? endSource() : showSource(target, c)));
    return;
  }
  target.addEventListener('mouseenter', () => showSource(target, c));
  target.addEventListener('mouseleave', endSoon);
  target.addEventListener('focus', () => showSource(target, c));
  target.addEventListener('blur', endSoon);
  target.addEventListener('click', () => {
    showSource(target, c);
    view?.pulse(hitIds(c.hit));
  });
}
pop.addEventListener('mouseenter', () => clearTimeout(hideTimer));
pop.addEventListener('mouseleave', endSoon);

/** The chips under a reply: "1 Moby-Dick · CHAPTER 16. The Ship". `chips`: [{n, id, hit}]. */
function sourceChips(chips) {
  const ul = el('ul', 'srcs');
  ul.setAttribute('aria-label', 'Sources');
  for (const c of chips) {
    const li = el('li');
    const b = el('button', 'src');
    b.type = 'button';
    const n = el('b', 'n', String(c.n));
    const s = c.hit.source != null ? state.sources[c.hit.source] : null;
    if (s?.color) n.style.setProperty('--c', s.color);
    const label = sourceLabel(c.hit);
    b.append(n, el('span', 't', label));
    b.setAttribute('aria-label', `Source ${c.n}: ${label}. Show the passage`);
    bindSource(b, c);
    li.append(b);
    ul.append(li);
  }
  return ul;
}

/** An inline citation [n]: a small numbered chip, a source when `c` is given. */
function citeChip(n, c) {
  const chip = el('span', 'cite', String(n));
  if (c) {
    chip.tabIndex = 0;
    chip.setAttribute('role', 'button');
    chip.setAttribute('aria-label', `Source ${n}: show its passage`);
    bindSource(chip, c);
    chip.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      e.preventDefault();
      chip.click();
    });
  }
  return chip;
}

const CITE = /\[(\d{1,2}(?:\s*,\s*\d{1,2})*)\]/g;

/** The citation numbers in `text`, in order of first appearance. */
function citedNumbers(text) {
  const seen = [];
  for (const m of text.matchAll(CITE)) for (const n of m[1].split(',').map((x) => parseInt(x, 10))) if (!seen.includes(n)) seen.push(n);
  return seen;
}

/** `text` into `p`, its [n] citations as chips (sources: `cites`, n → {n, id, hit}). */
function renderCited(p, text, cites) {
  p.replaceChildren();
  let last = 0;
  for (const m of text.matchAll(CITE)) {
    p.append(document.createTextNode(text.slice(last, m.index)));
    for (const n of m[1].split(',').map((x) => parseInt(x, 10))) p.append(citeChip(n, cites.get(n)));
    last = m.index + m[0].length;
  }
  p.append(document.createTextNode(text.slice(last)));
}

/** A source for citation `n` of memory `id` (with `also`): its hit, never one of relevance none
 *  unless `checked` (a written answer's citation, which the server checked against it). */
function citeSource(j, n, id, also = [], checked = false) {
  const hit = j.hits.find((h) => hitIds(h).includes(id)) ||
    (Array.isArray(j.more) ? j.more : []).find((h) => hitIds(h).includes(id)) || { id, also, title: '', heading: '', snippet: '', relevance: 'low' };
  return hit.relevance === 'none' && !checked ? null : { n, id, hit };
}

// ── Replies ──

/** SAGE's reply to one question: a bubble with a typing indicator (and the stage, for written
 *  answers) until its content arrives. Ignored once the question isn't the current one. */
class Reply {
  /** `current()`: whether this reply is still wanted (not after New chat or a newer question). */
  constructor(current) {
    this.isCurrent = current;
    const { m, body } = sageMessage('is-typing');
    this.m = m;
    this.body = body;
    this.statusEl = el('p', 'status');
    const dots = el('span', 'dots');
    dots.setAttribute('aria-hidden', 'true');
    dots.append(el('i'), el('i'), el('i'));
    this.statusText = el('span', 'status-text');
    this.statusText.setAttribute('aria-hidden', 'true');
    this.statusEl.append(dots, this.statusText, el('span', 'sr', replies().thinking));
    body.append(this.statusEl);
    thread.append(m);
    reveal(m);
  }

  get current() {
    return this.isCurrent();
  }

  status(text) {
    if (this.current) this.statusText.textContent = text || '';
  }

  /** The reply's content in place of what was there; `busy`: the typing indicator stays below. */
  fill(nodes, kind = '', { busy = false } = {}) {
    if (!this.current) return;
    // (Its kinds as is-<kind>: quote, unsure, near, abstain, written, notice, declined, muted, about.)
    const kinds = String(kind).split(' ').filter(Boolean).map((k) => `is-${k}`);
    this.m.className = ['msg', 'sage', ...kinds, ...(busy ? ['is-busy'] : [])].join(' ');
    this.body.replaceChildren(...nodes);
    if (busy) this.body.append(this.statusEl);
    reveal(this.m);
  }

  say(text, kind = '') {
    this.fill([el('p', 'lead', text)], kind);
  }

  /** What a follow-up was searched as ("Searching for: …"), a quiet line above the reply. */
  rewrite(text) {
    if (!text || this.rewriteEl || !this.current) return;
    this.rewriteEl = el('p', 'rewrite', text);
    this.m.insertBefore(this.rewriteEl, this.body);
  }

  /** The soft safety net's quiet line under the bubble (`c`: {text, links}, see careParts),
   *  when the question touches on suicide or self-harm: once, whatever the reply becomes. */
  care(c) {
    if (this.careEl || !this.current) return;
    const parts = careParts(c);
    if (!parts.length) return;
    const p = el('p', 'care');
    for (const part of parts) {
      if (!part.href) {
        p.append(document.createTextNode(part.text));
        continue;
      }
      const a = document.createElement('a');
      a.href = part.href;
      a.rel = 'noopener noreferrer';
      if (part.href.startsWith('https:')) a.target = '_blank';
      a.textContent = part.text;
      p.append(a);
    }
    this.careEl = p;
    this.m.append(p);
  }
}

/** A quoted answer, phrased (lib.js phraseReply): `note`, a quiet footnote. → {nodes, r} */
function quotedNodes(j, note = '') {
  const picked = suggestions(3);
  const r = phraseReply(j, replies(), { books: finishedBooks().length, read: readText(shelfCounts(finishedBooks())), titles: someTitles(picked) });
  const nodes = [rich('p', 'lead', r.lead)];
  if (r.quote) {
    const q = el('blockquote', 'quote');
    q.append(document.createTextNode(`${r.quote} `));
    for (const c of r.chips) q.append(citeChip(c.n, c));
    nodes.push(q);
  }
  if (r.chips.length) nodes.push(sourceChips(r.chips));
  if (r.suggest && picked.length) nodes.push(suggestBlock(picked, replies().suggest));
  if (note) nodes.push(el('p', 'foot', note));
  return { nodes, r };
}

/** A notice instead of an answer (`{kind, text, links}`; "crisis": someone may be in danger):
 *  calm, with its links (tel:, sms: and https: only). */
function noticeNodes(n) {
  const nodes = [el('p', 'notice-text', typeof n.text === 'string' ? n.text : '')];
  const links = el('p', 'notice-links');
  for (const l of (Array.isArray(n.links) ? n.links : []).slice(0, 6)) {
    const label = typeof l?.label === 'string' ? l.label.trim().slice(0, 80) : '';
    if (!label) continue;
    const href = safeHref(l.href);
    let a;
    if (href) {
      a = document.createElement('a');
      a.href = href;
      a.rel = 'noopener noreferrer';
      if (href.startsWith('https:')) a.target = '_blank';
    } else {
      // Not a link the page renders: the words only.
      a = document.createElement('span');
    }
    a.className = 'notice-link';
    a.textContent = label;
    links.append(a);
  }
  if (links.children.length) nodes.push(links);
  return nodes;
}

/** The cube once a quote is shown: badges on its sources (numbered as its chips), the memories
 *  that answered stay lit (the other hits faintly). */
function settleQuoted(j, r, used = []) {
  view?.clearBadges();
  for (const c of r.chips) view?.badge(c.n, c.id ?? c.hit.id);
  view?.settle([...new Set([...r.chips.flatMap((c) => hitIds(c.hit)), ...used])], j.hits.flatMap(hitIds));
}

function setBusy(busy) {
  chat.busy = busy;
  $('ask-btn').disabled = busy;
}

/** Back to an empty cube: no recall, no stream (New chat). */
function clearAnswer() {
  askSeq++;
  history = [];
  closeStream();
  endSource();
  hideConnector();
  view?.clearHighlight();
  view?.clearRecall();
  document.body.classList.remove('answering');
  updateFrame();
}

// ── The answer stream ──
//
// Opened as soon as the search response arrives (the server starts writing then; a ticket
// is single use and expires after 60 s); its events wait in a queue and are played in step
// with the animation. Closed on New chat or a new question.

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

// ── Sending ──

function send(raw) {
  const q = String(raw ?? '').trim().slice(0, 300);
  if (!q || chat.busy) return;
  endSource();
  if (!chat.started) {
    chat.started = true;
    $('new-chat').hidden = false;
  }
  userMessage(q);
  remember([q]);
  qBox.value = '';
  autosize();
  // On a phone the keyboard goes down, so the cube shows.
  if (mobile) qBox.blur();
  const intent = smallTalkIntent(q);
  if (!(intent && smallTalk(intent))) ask(q);
}

/** Small talk and questions about SAGE: answered here from about.json, with no search. */
function smallTalk(intent) {
  const entry = chat.texts?.intents?.[intent];
  if (!entry) return false;
  let text = '';
  const vars = {};
  if (intent === 'reading') {
    const l = state.learning;
    text = pickText(l ? entry.say : entry.idle || entry.say, answers);
    if (!l && state.nextFeedAt && entry.next) text = `${text} ${pickText(entry.next, answers)}`;
    vars.reading = l ? [{ text: shortTitle(l.title), em: true }] : '';
    vars.books = readText(shelfCounts(finishedBooks()));
    vars.titles = titleList(someTitles());
    vars.next = state.nextFeedAt ? until(state.nextFeedAt) : '';
  } else {
    text = pickText(entry.say, answers);
  }
  if (!text) return false;
  // (No search: a recall still showing in the cube carries on.)
  const gen = chat.gen;
  const reply = new Reply(() => gen === chat.gen);
  setBusy(true);
  setTimeout(() => {
    if (!reply.current) return;
    const nodes = [rich('p', 'lead', richText(text, vars))];
    if (entry.suggest) {
      const list = suggestions(3);
      if (list.length) nodes.push(suggestBlock(list, replies().suggest));
    }
    reply.fill(nodes, `about ${intent}`);
    setBusy(false);
  }, reducedMotion ? 150 : 450 + Math.random() * 300);
  return true;
}

async function ask(q) {
  const seq = ++askSeq;
  const current = () => seq === askSeq;
  closeStream();
  hideConnector();
  setBusy(true);
  const reply = new Reply(current);
  document.body.classList.add('answering');
  updateFrame();
  view?.clearHighlight();
  view?.beginRecall();
  let myKey = null;
  let j = null;
  state.searching = true;
  try {
    const res = await fetch(api('search'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(searchBody(q, history)),
    });
    const body = await res.json().catch(() => ({}));
    if (!res.ok) {
      reply.say(typeof body.message === 'string' && body.message ? body.message : `Something went wrong (HTTP ${res.status}).`, 'muted');
      if (current()) view?.clearRecall();
      return;
    }
    j = body;
    if (!Array.isArray(j.hits)) j.hits = [];
    myKey = recallKey(j.hits.flatMap(hitIds));
    state.myRecall = { key: myKey, at: Date.now() };
  } catch {
    reply.say(replies().unreachable, 'muted');
    if (current()) view?.clearRecall();
    return;
  } finally {
    state.searching = false;
    flushRecalls(myKey);
    if (!j && current()) setBusy(false);
  }
  if (!current()) return;
  if (j.notice && typeof j.notice === 'object') {
    // A notice instead of an answer: no recall, no sources.
    view?.clearRecall();
    reply.fill(noticeNodes(j.notice), 'notice');
    reply.m.dataset.kind = typeof j.notice.kind === 'string' ? j.notice.kind.slice(0, 20) : '';
    setBusy(false);
    return;
  }
  // What a follow-up was searched as, quietly above the reply; the turn is kept for the next
  // question (the written answer replaces its text when it arrives).
  reply.rewrite(rewriteText(j.rewrite));
  reply.turn = contextTurn(q, j.answer?.text, hitTitles(j.hits));
  history = withTurn(history, reply.turn);
  // Never instead of the answer: a quiet line under it.
  reply.care(j.care);
  const written = j.hits.length && j.curate?.ticket ? openStream(j.curate.ticket) : null;
  if (!j.hits.length) {
    view?.clearRecall();
    reply.fill(quotedNodes(j).nodes, 'abstain');
    setBusy(false);
    return;
  }
  // 1–2: the probe reaches the top hits, then they light up in rank order, joined by lines.
  const kind = recallKind(j.confidence, j.hits.map((h) => h.relevance));
  let quoted = null;
  const showQuote = () => {
    quoted = quotedNodes(j);
    reply.fill(quoted.nodes, quoted.r.kind);
    setBusy(false);
  };
  if (written) reply.status(`Recalled ${j.hits.length} ${j.hits.length === 1 ? 'passage' : 'passages'}…`);
  if (view) {
    await view.recallArrive(j.hits.slice(0, 3).map((h) => h.id));
    // (Reduced motion: no probe flight to wait for; the stream gets a moment.)
    if (written && reducedMotion) await sleep(300);
    if (!current()) return;
    if (written?.queue.has('declined')) {
      await streamAnswer(j, seq, written.queue, kind, reply);
      return;
    }
    // The reply as the probe arrives; the cube carries on beside it.
    if (!written) showQuote();
    // The camera glides in to frame the hits (not when nothing came together).
    view.frameRecall(j.hits.flatMap(hitIds), { kind });
    const secs = view.candidates(j.hits.map((h) => ({ ids: hitIds(h), relevance: h.relevance })), { kind });
    await sleep(secs * 1000 + 250);
    if (!current()) return;
  } else if (!written) {
    showQuote();
  }
  if (written) {
    await streamAnswer(j, seq, written.queue, kind, reply);
  } else {
    // The memories that answered (all but the unrelated ones) stay lit and are drawn together
    // for a few seconds, then let go.
    const used = kind === 'none' ? [] : j.hits.filter((h) => h.relevance !== 'none').flatMap(hitIds);
    settleQuoted(j, quoted.r, used);
    view?.gather(used, { kind });
    view?.release(6);
  }
}

/** Stages 3–5: the written answer, played from the stream's queue into `reply`. */
async function streamAnswer(j, seq, queue, kind, reply) {
  const current = () => seq === askSeq;
  const allIds = j.hits.flatMap(hitIds);
  let sources = new Map();
  let cites = new Map();
  let shown = '';
  let draft = '';
  let draftEl = null;
  let stageAt = now();
  let sweepsEnd = now();
  let sweepSlot = 0;
  let finished = false;
  let used = [];
  reply.status('Choosing which passages to read…');

  const quoteInstead = (note, reason = '') => {
    finished = true;
    view?.clearBadges();
    view?.resetCited();
    view?.release(3);
    let foot = note;
    if (j.answer?.mode === 'abstained') {
      // No sentence of the passages answers it either: say why there's no written answer (a
      // failed check only when that's what happened: the model may be resting, busy, or over
      // its hourly budget).
      const cut = note.indexOf(': ');
      foot =
        reason === 'checks_failed'
          ? "I couldn't write an answer that passed its checks from these passages."
          : `I couldn't write an answer this time${cut >= 0 ? `: ${note.slice(cut + 2).replace(/\.$/, '')}` : ''}.`;
    }
    const q = quotedNodes(j, foot);
    reply.fill(q.nodes, q.r.kind);
    settleQuoted(j, q.r, used);
    setBusy(false);
  };
  const cite = () => {
    for (const n of citedNumbers(shown)) {
      if (!sources.has(n)) continue;
      view?.badge(n, sources.get(n)[0]);
      view?.markCited(sources.get(n));
    }
  };
  const drawDraft = () => {
    if (!draftEl) {
      // The draft is for the eyes: the finished answer is what's read out.
      draftEl = el('p', 'text draft');
      draftEl.setAttribute('aria-hidden', 'true');
      reply.fill([draftEl], 'written', { busy: true });
    }
    renderCited(draftEl, shown, cites);
    reveal(reply.m);
  };
  const typeTo = async (target) => {
    if (reducedMotion) shown = target;
    while (shown.length < target.length && current()) {
      const step = Math.max(2, Math.ceil((target.length - shown.length) / 24));
      shown = target.slice(0, shown.length + step);
      drawDraft();
      cite();
      await sleep(28);
    }
    if (!current()) return;
    drawDraft();
    cite();
  };
  const atLeast = async (ms) => {
    const wait = stageAt + (reducedMotion ? 0 : ms) - now();
    if (wait > 0) await sleep(wait);
    stageAt = now();
  };

  const handle = async (name, d) => {
    if (d && typeof d === 'object' && d.care) reply.care(d.care);
    if (name === 'stage' && d.stage === 'waking') {
      // The model was resting (unloaded): loading it takes seconds, up to a minute from disk.
      reply.status('Waking up my writing model…');
    } else if (name === 'stage' && d.stage === 'choosing') {
      await atLeast(500);
      sources = new Map((d.sources || []).map((x) => [x.n, [x.id, ...(x.also || [])]]));
      cites = new Map([...sources].map(([n, ids]) => [n, citeSource(j, n, ids[0], ids.slice(1), true)]).filter(([, c]) => c));
      used = [...sources.values()].flat();
      view?.choose(used, allIds);
      // The passages it reads are drawn together.
      view?.gather(used, { kind });
      reply.status(`Reading the ${sources.size === 1 ? 'passage' : `${sources.size} passages`} it chose…`);
    } else if (name === 'stage' && d.stage === 'curating') {
      await atLeast(700);
      reply.status('Writing an answer from them…');
    } else if (name === 'token') {
      draft += d.t;
      await typeTo(draft);
    } else if (name === 'stage' && d.stage === 'checking') {
      await typeTo(draft);
      stageAt = now();
      sweepsEnd = now();
      reply.status('Checking each sentence against its passage…');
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
      if (!current()) return false;
      finished = true;
      const text = typeof d.text === 'string' ? d.text : '';
      const final = new Map();
      for (const c of d.citations || []) {
        const src = citeSource(j, c.n, c.id, c.also || [], true);
        if (src) final.set(c.n, src);
      }
      const p = el('p', 'text');
      renderCited(p, text, final);
      const chips = citedNumbers(text)
        .map((n) => final.get(n))
        .filter(Boolean)
        .sort((a, b) => a.n - b.n);
      const nodes = [p];
      if (chips.length) nodes.push(sourceChips(chips));
      nodes.push(el('p', 'foot', replies().written_footnote));
      reply.fill(nodes, 'written');
      // (Nothing cited: the titles of the passages recalled stay.)
      const citedTitles = chips.map((c) => c.hit?.title).filter(Boolean);
      if (reply.turn) Object.assign(reply.turn, contextTurn(reply.turn.q, text, citedTitles.length ? citedTitles : reply.turn.sources));
      const cited = [...new Set((d.citations || []).flatMap((c) => [c.id, ...(c.also || [])]))];
      view?.clearBadges();
      for (const c of chips) view?.badge(c.n, c.id);
      view?.markCited(cited);
      view?.settle(cited, allIds);
      view?.release(3);
      setBusy(false);
      return false;
    } else if (name === 'fallback') {
      const wait = sweepsEnd - now();
      if (wait > 0) await sleep(wait);
      if (!current()) return false;
      quoteInstead(d.note || "I've quoted the passage instead of writing an answer.", d.reason);
      return false;
    } else if (name === 'declined') {
      // A refusal only: no sources, nothing lit.
      finished = true;
      view?.clearRecall();
      reply.say(typeof d.text === 'string' ? d.text : '', 'declined');
      // A declined question isn't something to follow up on, but the next question is still
      // read with it for the crisis checks: kept as the question alone (lib.js declinedTurn).
      history = history.map((t) => (t === reply.turn ? declinedTurn(t) : t));
      setBusy(false);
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

// ── The composer ──

function autosize() {
  qBox.style.height = 'auto';
  qBox.style.height = `${Math.min(qBox.scrollHeight, 128)}px`;
}
qBox.addEventListener('input', autosize);
// Enter sends; Shift+Enter is a new line.
qBox.addEventListener('keydown', (e) => {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
  e.preventDefault();
  send(qBox.value);
});
$('ask-form').addEventListener('submit', (e) => {
  e.preventDefault();
  send(qBox.value);
});
$('new-chat').addEventListener('click', () => {
  chat.gen++;
  clearAnswer();
  setBusy(false);
  chat.started = false;
  $('new-chat').hidden = true;
  renderWelcome();
  qBox.value = '';
  autosize();
  if (mobile) thread.focus();
  else qBox.focus();
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && active) endSource();
});
document.addEventListener(
  'pointerdown',
  (e) => {
    if (active && !active.target.contains(e.target) && !pop.contains(e.target)) endSource();
  },
  true,
);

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

// The cube goes in the part of the window the chat leaves free (desktop: right of the chat;
// phone: between the caption and the chat sheet; the pill is small and floats over a corner).
const narrow = matchMedia('(max-width: 760px)');
function updateFrame() {
  const w = window.innerWidth;
  const h = window.innerHeight;
  const box = $('chat').getBoundingClientRect();
  if (narrow.matches) {
    // On a phone the pill goes right below the caption, however many lines that takes; the
    // live events sit just above the chat sheet.
    const brandBottom = document.querySelector('.brand').getBoundingClientRect().bottom;
    document.documentElement.style.setProperty('--pill-top', `${Math.ceil(brandBottom + 6)}px`);
    document.documentElement.style.setProperty('--chat-h', `${Math.ceil(Math.max(0, h - box.top))}px`);
  }
  if (!view) return;
  let frame;
  if (narrow.matches) {
    // (While a recall is shown the pill and the chip step aside: the cube keeps its height.)
    const bar = $('pillbar').getBoundingClientRect();
    const top = bar.height ? bar.bottom + 4 : document.querySelector('.brand').getBoundingClientRect().bottom + 6;
    const bottom = Math.min(box.top - 6, h);
    frame = { left: 0, top, width: w, height: Math.max(120, bottom - top) };
  } else {
    const left = Math.min(box.right + 12, w - 200);
    frame = { left, top: 0, width: Math.max(200, w - left), height: h };
  }
  view.setFrame(frame);
}
let frameTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(frameTimer);
  frameTimer = setTimeout(updateFrame, 120);
});
// The chat sheet grows as the thread does (phone): keep the cube in the space it leaves.
if (window.ResizeObserver) {
  new ResizeObserver(() => {
    clearTimeout(frameTimer);
    frameTimer = setTimeout(updateFrame, 120);
  }).observe($('chat'));
}
updateFrame();
document.fonts?.ready.then(updateFrame);

setInterval(renderLearning, 30000);
loadSnapshot().then(connect);
