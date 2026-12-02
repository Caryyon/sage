// SAGE Observatory: data, live events, search and the panels. The 3D view is in view.js.
// Everything shown from the server goes in with textContent (never as HTML).

import { View, webglAvailable } from './view.js';

const base = document.querySelector('meta[name="sage-base"]')?.content ?? '';
const api = (p) => `${base}/api/${p}`;
const $ = (id) => document.getElementById(id);
const mobile = matchMedia('(max-width: 760px), (pointer: coarse)').matches;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;
const fmt = new Intl.NumberFormat();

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
      if (!state.learning) setText('stat-memories', fmt.format(snap.header.stats.memories));
      setText('stat-sources', fmt.format(snap.header.stats.sources));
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

// ── Panels ───────────────────────────────────────────────────────────────────────────────

function setText(id, text) {
  const el = $(id);
  if (el && el.textContent !== text) el.textContent = text;
}

function ago(secs) {
  const d = Math.max(0, Date.now() / 1000 - secs);
  if (d < 60) return 'just now';
  if (d < 3600) return `${Math.round(d / 60)} min ago`;
  if (d < 86400) return `${Math.round(d / 3600)} h ago`;
  return `${Math.round(d / 86400)} days ago`;
}

function until(secs) {
  const d = secs - Date.now() / 1000;
  if (d < 60) return 'any minute now';
  if (d < 3600) return `in about ${Math.round(d / 60)} min`;
  const h = Math.floor(d / 3600);
  const m = Math.round((d % 3600) / 60);
  return m ? `in about ${h} h ${m} min` : `in about ${h} h`;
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
    const on = () => view?.focusSource(s.i);
    const off = () => view?.focusSource(null);
    li.addEventListener('mouseenter', on);
    li.addEventListener('mouseleave', off);
    li.addEventListener('focus', on);
    li.addEventListener('blur', off);
    li.addEventListener('click', () => {
      const active = li.classList.toggle('active');
      for (const other of ul.children) if (other !== li) other.classList.remove('active');
      view?.focusSource(active ? s.i : null);
    });
    ul.append(li);
  }
  setText('books-count', list.length ? `(${fmt.format(list.length)})` : '');
}

function renderLearning() {
  const l = state.learning;
  const now = $('now');
  now.classList.toggle('idle', !l);
  if (l) {
    setText('now-title', l.title);
    const pct = l.total ? Math.round((100 * l.done) / l.total) : 0;
    $('now-fill').style.setProperty('--p', `${pct}%`);
    $('now-bar').setAttribute('aria-valuenow', String(pct));
    // A downloaded book names the mirror that served it (gutenberg.org or a PGLAF mirror).
    setText('now-sub', `${fmt.format(l.done)} of ${fmt.format(l.total)} passages${l.mirror ? ` · via ${l.mirror}` : ''}`);
  } else {
    setText('now-title', 'Resting between books');
    $('now-fill').style.setProperty('--p', '0%');
    $('now-bar').setAttribute('aria-valuenow', '0');
    const next = state.nextFeedAt ? `Next book ${until(state.nextFeedAt)}` : state.feedRemaining === 0 ? 'It has read everything on its reading list' : '';
    setText('now-sub', next);
  }
}

function onStatus(s) {
  if (!s.learning && state.reading && state.generation >= s.generation) state.reading = null;
  setText('stat-memories', fmt.format(s.memories));
  setText('stat-sources', fmt.format(s.sources));
  setText('stat-viewers', fmt.format(s.viewers));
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
  if (typeof e.memories === 'number') setText('stat-memories', fmt.format(e.memories));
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
  view?.pulse(e.hits);
  // The server announces a recall before it answers the one who asked: hold recalls that
  // arrive while our own search is in flight, to tell ours from others'.
  if (state.searching) {
    state.stashedRecalls.push(e);
    return;
  }
  const mine = state.myRecall && Date.now() - state.myRecall.at < 5000 && state.myRecall.key === recallKey(e.hits);
  if (mine) state.myRecall = null;
  tickRecall(e, mine);
}

function flushRecalls(myKey) {
  for (const e of state.stashedRecalls) tickRecall(e, myKey !== null && recallKey(e.hits) === myKey);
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

function renderAnswer(j) {
  const box = $('answer');
  box.hidden = false;
  const text = $('answer-text');
  text.textContent = j.answer.text;
  text.classList.toggle('abstained', j.answer.mode === 'abstained');
  const cited = new Map(j.answer.citations.map((c) => [c.id, c.n]));
  const ol = $('hits');
  ol.replaceChildren();
  // The server lists a passage once; `also` are hits with the same passage (lit up too).
  for (const h of j.hits) {
    const ids = hitIds(h);
    const ns = [...new Set(ids.map((id) => cited.get(id)).filter((n) => n != null))].sort((a, b) => a - b);
    const li = document.createElement('li');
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
    li.addEventListener('click', () => view?.pulse(ids));
    ol.append(li);
  }
  document.body.classList.add('answering');
  updateFrame();
}

function hitIds(h) {
  return [h.id, ...(Array.isArray(h.also) ? h.also : [])];
}

function clearAnswer() {
  $('answer').hidden = true;
  $('hits').replaceChildren();
  view?.clearHighlight();
  document.body.classList.remove('answering');
  updateFrame();
}

async function ask(q) {
  const btn = $('ask-btn');
  btn.disabled = true;
  btn.textContent = '…';
  const text = $('answer-text');
  let myKey = null;
  state.searching = true;
  try {
    const res = await fetch(api('search'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ q }),
    });
    const j = await res.json().catch(() => ({}));
    if (!res.ok) {
      $('answer').hidden = false;
      $('hits').replaceChildren();
      text.classList.add('abstained');
      text.textContent = j.message || `Something went wrong (HTTP ${res.status}).`;
      return;
    }
    const ids = j.hits.flatMap(hitIds);
    myKey = recallKey(ids);
    state.myRecall = { key: myKey, at: Date.now() };
    renderAnswer(j);
    view?.highlight(ids);
  } catch {
    $('answer').hidden = false;
    text.textContent = 'The Observatory is unreachable right now.';
  } finally {
    state.searching = false;
    flushRecalls(myKey);
    btn.disabled = false;
    btn.textContent = 'Ask';
  }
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

// ── About, panel toggle, hover ───────────────────────────────────────────────────────────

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
$('panel-toggle').addEventListener('click', () => {
  const open = $('panel').classList.toggle('open');
  $('panel-toggle').setAttribute('aria-expanded', String(open));
});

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

// The cube goes in the part of the window the panels leave free.
const narrow = matchMedia('(max-width: 760px)');
function updateFrame() {
  if (narrow.matches) {
    // On a phone the panel goes right below the caption, however many lines that takes.
    const brandBottom = document.querySelector('.brand').getBoundingClientRect().bottom;
    document.documentElement.style.setProperty('--panel-top', `${Math.ceil(brandBottom + 6)}px`);
  }
  if (!view) return;
  const w = window.innerWidth;
  const h = window.innerHeight;
  const panelEl = $('panel');
  const form = $('ask-form').getBoundingClientRect();
  const answerEl = $('answer');
  const answer = answerEl.hidden ? null : answerEl.getBoundingClientRect();
  let frame;
  if (narrow.matches) {
    const panelShown = getComputedStyle(panelEl).display !== 'none';
    const panel = panelEl.getBoundingClientRect();
    const top = panelShown ? panel.bottom + 4 : document.querySelector('.brand').getBoundingClientRect().bottom + 4;
    const bottom = Math.min(answer ? answer.top - 6 : form.top - 34, h);
    frame = { left: 0, top, width: w, height: Math.max(120, bottom - top) };
  } else {
    const panel = panelEl.getBoundingClientRect();
    const right = panel.left - 12;
    const left = answer && answer.right < right - 200 ? answer.right + 12 : 0;
    const bottom = form.left < right ? form.top - 8 : h;
    frame = { left, top: 0, width: Math.max(200, right - left), height: Math.max(200, bottom) };
  }
  view.setFrame(frame);
}
let frameTimer = 0;
window.addEventListener('resize', () => {
  clearTimeout(frameTimer);
  frameTimer = setTimeout(updateFrame, 120);
});
updateFrame();
document.fonts?.ready.then(updateFrame);

setInterval(renderLearning, 30000);
loadSnapshot().then(connect);
