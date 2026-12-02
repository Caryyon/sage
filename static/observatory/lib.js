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
 *  centroid (a negative fraction: apart). Capped in proportion: when the farthest would move
 *  more than `cap`, every offset shrinks by the same factor, so the constellation keeps its
 *  shape and spread hits stay near home. The offsets, `[dx, dy, dz]` each. */
export function pullOffsets(points, { fraction = 0.3, cap = 0.07 } = {}) {
  const n = points.length;
  if (n < 2) return points.map(() => [0, 0, 0]);
  const c = [0, 1, 2].map((a) => points.reduce((s, p) => s + p[a], 0) / n);
  const far = Math.max(...points.map((p) => dist(p, c)));
  const f = far * Math.abs(fraction) > cap ? (Math.sign(fraction) * cap) / far : fraction;
  return points.map((p) => [0, 1, 2].map((a) => (c[a] - p[a]) * f));
}

// ── Framing a recall ─────────────────────────────────────────────────────────────────────

/** A sphere round `points` ([x, y, z] each): the middle of their bounding box and the distance
 *  from there to the farthest. `{center, radius}`, or null for no points. */
export function boundingSphere(points) {
  if (!points.length) return null;
  const lo = [0, 1, 2].map((a) => Math.min(...points.map((p) => p[a])));
  const hi = [0, 1, 2].map((a) => Math.max(...points.map((p) => p[a])));
  const center = lo.map((x, a) => (x + hi[a]) / 2);
  return { center, radius: Math.max(...points.map((p) => dist(p, center))) };
}

/** How far from the centre of a sphere of `radius` the camera goes so that the sphere fills
 *  `share` of `px` CSS pixels (the shorter side of the part of the screen the cube is shown
 *  in), with a vertical field of view of `fov` degrees over a canvas `height` CSS pixels tall.
 *  Never nearer than `min` nor farther than `max`. */
export function frameDistance({ radius, fov, height, px, share = 0.4, min = 0, max = Infinity }) {
  // The sphere's projected radius is (r / √(d² − r²)) · (height / 2) / tan(fov / 2).
  const tanA = (share * px * Math.tan((fov * Math.PI) / 360)) / height;
  const d = radius > 0 && tanA > 0 ? (radius * Math.sqrt(1 + tanA * tanA)) / tanA : max;
  return Math.min(max, Math.max(min, d));
}

/** Eased in and out: 0 at 0, 1 at 1, flat at both ends. */
export function easeInOut(k) {
  if (k <= 0) return 0;
  if (k >= 1) return 1;
  return k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2;
}

/** A camera between two poses (`{target: [x, y, z], radius, theta, phi}`: what it looks at and
 *  where it is from there, in spherical coordinates) at `k` (0–1, already eased): the target
 *  moves in a straight line, the distance changes evenly in proportion (a steady dolly), and the
 *  camera turns the short way round. At 0 and 1 exactly the poses. */
export function posePath(from, to, k) {
  if (k <= 0) return { target: from.target.slice(), radius: from.radius, theta: from.theta, phi: from.phi };
  if (k >= 1) return { target: to.target.slice(), radius: to.radius, theta: to.theta, phi: to.phi };
  let dTheta = (to.theta - from.theta) % (2 * Math.PI);
  if (dTheta > Math.PI) dTheta -= 2 * Math.PI;
  if (dTheta < -Math.PI) dTheta += 2 * Math.PI;
  return {
    target: from.target.map((x, a) => x + (to.target[a] - x) * k),
    radius: from.radius * Math.pow(to.radius / from.radius, k),
    theta: from.theta + dTheta * k,
    phi: from.phi + (to.phi - from.phi) * k,
  };
}

// ── Badges ───────────────────────────────────────────────────────────────────────────────

const ANGLES = 16;

/** Whether the segment (x1, y1)–(x2, y2) crosses the box `{l, t, r, b}` (Liang–Barsky). */
export function segmentHitsBox(x1, y1, x2, y2, box) {
  const dx = x2 - x1;
  const dy = y2 - y1;
  let t0 = 0;
  let t1 = 1;
  for (const [p, q] of [[-dx, x1 - box.l], [dx, box.r - x1], [-dy, y1 - box.t], [dy, box.b - y1]]) {
    if (p === 0) {
      if (q < 0) return false;
    } else {
      const r = q / p;
      if (p < 0) {
        if (r > t1) return false;
        if (r > t0) t0 = r;
      } else {
        if (r < t0) return false;
        if (r < t1) t1 = r;
      }
    }
  }
  return true;
}

/** Where each citation badge goes on the screen: beside its memory, out from the
 *  constellation's `centre`, clear of the lines, the memories and the other badges.
 *  `items`: [{x, y, w, h, prev}]: the memory on the screen, the badge's size, and the angle the
 *  badge had (to keep it there while that stays clear). `segments`: the lines, [x1, y1, x2, y2]
 *  each; `dots`: the memories, [x, y] each; `bounds`: {l, t, r, b} to stay inside; `gap`: from
 *  the memory to the badge's nearest edge. Returns [{angle, x, y, clear}] (the badge's centre;
 *  `clear`: it touches no line). */
export function placeBadges(items, { centre = null, segments = [], dots = [], bounds = null, gap = 12, dotRadius = 6, margin = 3 } = {}) {
  const placed = [];
  return items.map((it) => {
    const outward = centre && Math.hypot(it.x - centre.x, it.y - centre.y) > 1 ? Math.atan2(it.y - centre.y, it.x - centre.x) : -Math.PI / 4;
    let best = null;
    for (let j = 0; j < ANGLES; j++) {
      const angle = -Math.PI + (2 * Math.PI * j) / ANGLES;
      const spot = badgeAt(it, angle, gap);
      const box = { l: spot.x - it.w / 2 - margin, t: spot.y - it.h / 2 - margin, r: spot.x + it.w / 2 + margin, b: spot.y + it.h / 2 + margin };
      let crossings = 0;
      for (const s of segments) if (segmentHitsBox(s[0], s[1], s[2], s[3], box)) crossings++;
      let cost = 100 * crossings;
      for (const p of placed) if (box.l < p.r && box.r > p.l && box.t < p.b && box.b > p.t) cost += 100;
      for (const d of dots) {
        if (d[0] === it.x && d[1] === it.y) continue;
        const cx = Math.max(box.l, Math.min(d[0], box.r));
        const cy = Math.max(box.t, Math.min(d[1], box.b));
        if (Math.hypot(d[0] - cx, d[1] - cy) < dotRadius) cost += 40;
      }
      if (bounds && (box.l < bounds.l || box.r > bounds.r || box.t < bounds.t || box.b > bounds.b)) cost += 60;
      // Out from the centre is best; sideways is fine; inwards only if nothing else is clear.
      cost += 4 * ((1 - Math.cos(angle - outward)) / 2) ** 2;
      // Moving costs something: a badge stays put unless another side is clearly better.
      if (it.prev !== undefined && it.prev !== null) {
        const d = (1 - Math.cos(angle - it.prev)) / 2;
        if (d > 1e-4) cost += 1.2 + 0.8 * d;
      }
      if (!best || cost < best.cost) best = { cost, angle, ...spot, clear: crossings === 0, box };
    }
    placed.push(best.box);
    return { angle: best.angle, x: best.x, y: best.y, clear: best.clear };
  });
}

/** The centre of a `w` × `h` badge whose nearest edge is `gap` from (x, y) towards `angle`. */
export function badgeAt({ x, y, w, h }, angle, gap) {
  const ux = Math.cos(angle);
  const uy = Math.sin(angle);
  const edge = Math.min(Math.abs(ux) > 1e-9 ? w / 2 / Math.abs(ux) : Infinity, Math.abs(uy) > 1e-9 ? h / 2 / Math.abs(uy) : Infinity);
  return { x: x + ux * (gap + edge), y: y + uy * (gap + edge) };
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
