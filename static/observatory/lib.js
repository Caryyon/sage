// SAGE Observatory: small pure helpers of the page (no DOM, no WebGL), unit-tested with node
// (tests/observatory_js/lib.test.mjs, run by `cargo test --features observatory`).

// ── Words ────────────────────────────────────────────────────────────────────────────────

/** How long until something `secs` seconds from now: "in about 2 h 5 min", "in about 24 h",
 *  "in under a minute", "any moment now" (due or past due). Rounded once, to the minute, so
 *  it never says "60 min". */
export function untilText(secs) {
  if (!(secs > 0)) return 'any moment now';
  if (secs < 60) return 'in under a minute';
  const m = Math.round(secs / 60);
  if (m < 60) return `in about ${m} min`;
  const h = Math.floor(m / 60);
  const r = m % 60;
  return r ? `in about ${h} h ${r} min` : `in about ${h} h`;
}

/** How long ago, `secs` seconds: "just now", "12 min ago", "3 h ago", "2 days ago". */
export function agoText(secs) {
  if (!(secs >= 60)) return 'just now';
  const m = Math.round(secs / 60);
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} h ago`;
  const d = Math.round(h / 24);
  return d === 1 ? '1 day ago' : `${d} days ago`;
}

/** A book's title without its author and subtitle, for the status pill:
 *  "Frankenstein; Or, The Modern Prometheus by Mary Wollstonecraft Shelley" → "Frankenstein". */
export function shortTitle(title) {
  let t = String(title ?? '').trim();
  const by = t.lastIndexOf(' by ');
  if (by >= 3) t = t.slice(0, by).trim();
  const m = t.match(/^(.{3,}?)(?:\s*[:;]\s+|\s+[—–]\s+|,\s+or,?\s+)/i);
  return m ? m[1] : t;
}

/** A link the page may render from server data, or null: only `tel:`, `sms:` and `https:`
 *  (with a host, no credentials). Everything else (javascript:, data:, http:, relative) is
 *  shown as plain text if at all. */
export function safeHref(href) {
  if (typeof href !== 'string' || href.length > 500) return null;
  let u;
  try {
    u = new URL(href.trim());
  } catch {
    return null;
  }
  if (u.protocol === 'tel:' || u.protocol === 'sms:') {
    let number = '';
    try {
      number = decodeURIComponent(u.pathname);
    } catch {
      return null;
    }
    return /^[+0-9][0-9\-.() ]{0,30}$/.test(number) ? u.href : null;
  }
  if (u.protocol === 'https:' && u.hostname && !u.username && !u.password) return u.href;
  return null;
}

/** "none" when nothing came together (the overall confidence is none, or every hit is),
 *  "low", else "strong". */
export function recallKind(confidence, relevances = []) {
  if (confidence === 'none' || (relevances.length && relevances.every((r) => r === 'none'))) return 'none';
  return confidence === 'low' ? 'low' : 'strong';
}

// ── The constellation ────────────────────────────────────────────────────────────────────

const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);

/** A minimum spanning tree over `points` ([x, y, z] each; Prim's algorithm): `n - 1` edges
 *  `[i, j]`, `i < j`. */
export function spanningTree(points) {
  const n = points.length;
  if (n < 2) return [];
  const inTree = new Array(n).fill(false);
  const best = new Array(n).fill(Infinity);
  const from = new Array(n).fill(-1);
  const edges = [];
  best[0] = 0;
  for (let k = 0; k < n; k++) {
    let u = -1;
    for (let v = 0; v < n; v++) if (!inTree[v] && (u < 0 || best[v] < best[u])) u = v;
    inTree[u] = true;
    if (from[u] >= 0) edges.push([Math.min(u, from[u]), Math.max(u, from[u])]);
    for (let v = 0; v < n; v++) {
      if (inTree[v]) continue;
      const d = dist(points[u], points[v]);
      if (d < best[v]) {
        best[v] = d;
        from[v] = u;
      }
    }
  }
  return edges;
}

/** How the tree over `points` (in the order they light up) is drawn: each edge grows from the
 *  memory that lit up first to the later one, as soon as both are lit. `[{from, to}]`, in the
 *  order they appear. */
export function growthPlan(points) {
  return spanningTree(points)
    .map(([i, j]) => ({ from: i, to: j }))
    .sort((a, b) => a.to - b.to || dist(points[a.from], points[a.to]) - dist(points[b.from], points[b.to]));
}

/** Where `points` go when they are drawn together: each moves `fraction` of the way to their
 *  centroid (a negative fraction: apart), at most `cap` far. The offsets, `[dx, dy, dz]` each. */
export function pullOffsets(points, { fraction = 0.3, cap = 0.07 } = {}) {
  const n = points.length;
  if (n < 2) return points.map(() => [0, 0, 0]);
  const c = [0, 1, 2].map((a) => points.reduce((s, p) => s + p[a], 0) / n);
  return points.map((p) => {
    const d = [0, 1, 2].map((a) => (c[a] - p[a]) * fraction);
    const len = Math.hypot(...d);
    const k = len > cap ? cap / len : 1;
    return d.map((x) => x * k);
  });
}

// ── The answer stream ────────────────────────────────────────────────────────────────────

/** Server-Sent Events, parsed as they arrive: `push(text)` returns the complete events so far,
 *  `{name, data}` with `data` parsed as JSON (events without JSON data are skipped). */
export class SseParser {
  constructor() {
    this.buf = '';
  }

  push(text) {
    this.buf += text.replace(/\r\n?/g, '\n');
    const out = [];
    let cut;
    while ((cut = this.buf.indexOf('\n\n')) >= 0) {
      const block = this.buf.slice(0, cut);
      this.buf = this.buf.slice(cut + 2);
      let name = 'message';
      let data = '';
      for (const line of block.split('\n')) {
        if (line.startsWith('event:')) name = line.slice(6).trim();
        else if (line.startsWith('data:')) data += line.slice(5).trim();
      }
      if (!data) continue;
      try {
        out.push({ name, data: JSON.parse(data) });
      } catch {
        // Not JSON: not one of ours.
      }
    }
    return out;
  }
}

/** Events buffered until the page is ready for them: `push` as they arrive, `end` when the
 *  stream is over, `next()` resolves to the next one in order, or null after the end. */
export class EventQueue {
  constructor() {
    this.items = [];
    this.waiting = [];
    this.ended = false;
  }

  push(ev) {
    if (this.ended) return;
    const w = this.waiting.shift();
    if (w) w(ev);
    else this.items.push(ev);
  }

  end() {
    this.ended = true;
    for (const w of this.waiting.splice(0)) w(null);
  }

  next() {
    if (this.items.length) return Promise.resolve(this.items.shift());
    if (this.ended) return Promise.resolve(null);
    return new Promise((r) => this.waiting.push(r));
  }

  /** Whether an event named `name` has arrived and is still waiting to be played. */
  has(name) {
    return this.items.some((ev) => ev.name === name);
  }
}

/** Read a `text/event-stream` body into `queue` until it ends (or fails); then `queue.end()`. */
export async function pumpEvents(body, queue) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  const parser = new SseParser();
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      for (const ev of parser.push(decoder.decode(value, { stream: true }))) queue.push(ev);
    }
  } finally {
    queue.end();
  }
}
