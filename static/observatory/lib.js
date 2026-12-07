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

/** The soft safety net's line (`{kind: "care", text, links: [{label, href}]}`, under a reply
 *  whose question touches on suicide or self-harm) as pieces `{text}` and `{text, href}`: each
 *  link's label where it first stands in the text, safe hrefs only (safeHref). [] if none. */
export function careParts(care) {
  if (!care || typeof care !== 'object' || typeof care.text !== 'string' || !care.text.trim()) return [];
  const text = care.text.trim().slice(0, 300);
  const marks = [];
  for (const l of Array.isArray(care.links) ? care.links.slice(0, 4) : []) {
    const label = typeof l?.label === 'string' ? l.label : '';
    const href = safeHref(l?.href);
    if (!label || !href) continue;
    const at = text.indexOf(label);
    if (at < 0 || marks.some((m) => at < m.end && at + label.length > m.at)) continue;
    marks.push({ at, end: at + label.length, href });
  }
  marks.sort((a, b) => a.at - b.at);
  const parts = [];
  let last = 0;
  for (const m of marks) {
    if (m.at > last) parts.push({ text: text.slice(last, m.at) });
    parts.push({ text: text.slice(m.at, m.end), href: m.href });
    last = m.end;
  }
  if (last < text.length) parts.push({ text: text.slice(last) });
  return parts;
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

// ── The chat ─────────────────────────────────────────────────────────────────────────────

/** A message as the small-talk matcher sees it: lower case, straight apostrophes, everything
 *  but letters, digits and apostrophes inside words as spaces, single spaces. */
export function normalizeMessage(text) {
  return String(text ?? '')
    .toLowerCase()
    .replace(/[‘’ʼ`´]/g, "'")
    .replace(/[^a-z0-9' ]+/g, ' ')
    .replace(/(^|[^a-z])'+|'+(?=[^a-z]|$)/g, '$1 ')
    .replace(/\s+/g, ' ')
    .trim();
}

const GREETING = "(?:hi+|hello+|hey+|heya|hiya|howdy|yo|greetings|good (?:morning|afternoon|evening|day)|(?:hi|hello|hey) there)";
const WHATS = "(?:what's|whats|what is)";
// Whole messages only (anchored): anything else is a question for the books.
const SMALL_TALK = [
  ['greeting', new RegExp(`^${GREETING}$`)],
  ['greeting', /^(?:how are you(?: doing)?|how's it going|hows it going|what's up|whats up|sup)(?: today)?$/],
  ['thanks', /^(?:(?:ok|okay|great|cool|awesome|nice|perfect|wow) )?(?:thanks|thank you|thank u|thankyou|thx|ty|cheers|much appreciated)(?: (?:so much|a lot|very much|again))?$/],
  // Thanks with praise ("thanks, that's helpful", "great answer, thank you"); feedback that
  // isn't thanks ("not a very good answer") goes to the server, which answers the last
  // question again (src/observatory/curate/followup.rs, meta_of).
  ['thanks', /^(?:(?:ok|okay|oh|wow) )?(?:(?:thanks|thank you|thank u|thx|ty|cheers)(?: (?:so much|a lot|very much|again))? )?(?:that'?s|that is|that was|this is|this was|very|really|so|super)? ?(?:(?:very|really|so|super) )?(?:helpful|useful|great|perfect|interesting|clear|cool|awesome|brilliant|excellent|lovely|fascinating|good to know|makes sense|a (?:great|good|nice|helpful) answer|(?:great|good|nice|helpful) answer)(?: (?:thanks|thank you|thank u|thx|ty|cheers)(?: (?:so much|a lot|very much))?)?$/],
  ['thanks', /^(?:that (?:helps|helped)|got it|i see|good to know|makes sense)(?: (?:thanks|thank you|thx|ty))?$/],
  ['who', new RegExp(`^(?:(?:who|what) (?:are|r) (?:you|u)(?: exactly| really)?|(?:who|what) is sage|${WHATS} sage|tell me about (?:yourself|sage)|introduce yourself|(?:are you|r u) (?:an ai|a bot|a robot|a chatbot|a human|human|real|an llm|chatgpt)|${WHATS} your name)$`)],
  ['can', /^(?:what (?:can|do) (?:you|u|sage) do|what can (?:i|you) ask(?: you| about)?|what should i ask(?: you)?|what do you know|help)$/],
  ['how', new RegExp(`^(?:how (?:does|do) (?:this|it|you|sage|this page|this site|this demo|the cube|this thing) work|how do i use this|${WHATS} this(?: page| site| thing| demo)?|what am i looking at)$`)],
  ['plan', new RegExp(`^(?:(?:where is|where's|wheres) sage (?:going|headed|heading)|where are you (?:going|headed|heading)|${WHATS} (?:the plan|next|the roadmap|the future) (?:with|for) (?:sage|you)|${WHATS} the future of sage|what are (?:the|your) plans(?: for sage| for you)?|${WHATS} (?:your|sage's) (?:plan|roadmap))$`)],
  ['reading', /^(?:what are you (?:reading|learning)(?: now| right now| at the moment| today)?|what (?:books )?have you read(?: so far)?|how many (?:books|things|documents|texts|articles|pages) (?:have you|did you|do you|you've|youve) (?:read|learned|learnt|know|remember)(?: so far| already| by now)?|(?:what|which) books (?:have you read|do you know|are you reading|do you have)(?: so far)?|what do you read)$/],
];
const LEADING_GREETING = new RegExp(`^${GREETING}(?: sage)? (.+)$`);

function intentOf(s) {
  for (const [intent, re] of SMALL_TALK) if (re.test(s)) return intent;
  return null;
}

/** What a whole message is, when the page can answer it itself without a search: "greeting",
 *  "thanks", "who" (who or what SAGE is), "can" (what it can do), "how" (how this works),
 *  "plan" (where SAGE is going), "reading" (what it is reading); else null (a question for the
 *  books). Conservative: the whole message must be one of these, give or take punctuation, the
 *  name ("thanks, SAGE") or a greeting in front ("hi! who are you?"); "hi, who is Queequeg?"
 *  is a question. */
export function smallTalkIntent(text) {
  const s = normalizeMessage(text);
  if (!s || s.length > 80) return null;
  for (const t of [s, s.replace(/^sage /, ''), s.replace(/ sage$/, '')]) {
    const hit = intentOf(t);
    if (hit) return hit;
  }
  const m = LEADING_GREETING.exec(s);
  if (m) {
    for (const rest of [m[1], m[1].replace(/ sage$/, '')]) {
      const hit = intentOf(rest);
      if (hit && hit !== 'greeting') return hit;
    }
  }
  return null;
}

/** One text of an about.json entry: a string, a list (one at random) or `{quoted, written}`
 *  (per answer mode, each a string or a list). */
export function pickText(v, mode = 'quoted', rand = Math.random) {
  if (v && typeof v === 'object' && !Array.isArray(v)) v = v[mode] ?? v.quoted;
  if (Array.isArray(v)) v = v.length ? v[Math.min(v.length - 1, Math.floor(rand() * v.length))] : '';
  return typeof v === 'string' ? v : '';
}

/** A text as segments `{text, em}` to put in with textContent: `*italics*`, and `{name}`
 *  replaced by `vars[name]` (a string, or segments such as titles in italics). An unknown
 *  placeholder is left as written. */
export function richText(template, vars = {}) {
  const out = [];
  const push = (text, em) => {
    if (!text) return;
    const last = out[out.length - 1];
    if (last && last.em === em) last.text += text;
    else out.push({ text, em });
  };
  for (const part of String(template ?? '').split(/(\*[^*\n]+\*)/)) {
    const em = part.length > 2 && part.startsWith('*') && part.endsWith('*');
    for (const p of (em ? part.slice(1, -1) : part).split(/(\{[a-z_]+\})/)) {
      const m = /^\{([a-z_]+)\}$/.exec(p);
      const v = m ? vars[m[1]] : undefined;
      if (Array.isArray(v)) for (const seg of v) push(String(seg?.text ?? ''), em || !!seg?.em);
      else push(v != null ? String(v) : p, em);
    }
  }
  return out;
}

/** Book titles as segments, in italics: "A", "A and B", "A, B and C". */
export function titleList(titles) {
  const t = (titles || []).filter(Boolean);
  const out = [];
  t.forEach((title, i) => {
    if (i) out.push({ text: i === t.length - 1 ? ' and ' : ', ', em: false });
    out.push({ text: String(title), em: true });
  });
  return out;
}

/** The shelves, in the legend's order: id, name, the words for one and many of its documents,
 *  and the kinds of origin ("wikipedia:…") on it. */
export const SHELVES = [
  { id: 'books', name: 'Books', one: 'book', many: 'books', kinds: ['gutenberg'] },
  { id: 'encyclopedia', name: 'Encyclopedia', one: 'encyclopedia article', many: 'encyclopedia articles', kinds: ['wikipedia'] },
  { id: 'news', name: 'News', one: 'news article', many: 'news articles', kinds: ['wikinews', 'govnews'] },
  { id: 'courses', name: 'Courses', one: 'course chapter', many: 'course chapters', kinds: ['wikibooks', 'openstax'] },
  { id: 'docs', name: 'Docs', one: 'documentation page', many: 'documentation pages', kinds: ['docs'] },
  { id: 'research', name: 'Research', one: 'research abstract', many: 'research abstracts', kinds: ['arxiv'] },
  { id: 'documents', name: 'Documents', one: 'historic document', many: 'historic documents', kinds: ['wikisource'] },
  { id: 'about', name: 'About SAGE', one: 'page about SAGE', many: 'pages about SAGE', kinds: ['self'] },
];

/** The shelf of a source origin ("wikipedia:Photosynthesis" → "encyclopedia"); books otherwise. */
export function shelfOf(origin) {
  const kind = String(origin ?? '').split(':')[0];
  return (SHELVES.find((s) => s.kinds.includes(kind)) || SHELVES[0]).id;
}

/** How many of `sources` (snapshot sources, with origins) are on each shelf: [[id, n]], in
 *  shelf order, only shelves with any. */
export function shelfCounts(sources) {
  const n = new Map();
  for (const s of sources || []) if (s) n.set(shelfOf(s.origin), (n.get(shelfOf(s.origin)) || 0) + 1);
  return SHELVES.filter((s) => n.has(s.id)).map((s) => [s.id, n.get(s.id)]);
}

/** What it has read, in words: "21 books" (books only), else "21 books, 40 encyclopedia
 *  articles and 3 news articles". */
export function readText(counts) {
  const list = (counts || []).filter(([, n]) => n > 0);
  if (!list.length) return booksText(0);
  if (list.length === 1 && list[0][0] === 'books') return booksText(list[0][1]);
  const words = list.map(([id, n]) => {
    const s = SHELVES.find((x) => x.id === id) || SHELVES[0];
    return `${n.toLocaleString('en')} ${n === 1 ? s.one : s.many}`;
  });
  return words.length === 1 ? words[0] : `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`;
}

/** Whether a legend entry's title matches the filter box (case- and accent-insensitive words). */
export function matchesFilter(title, query) {
  const fold = (t) => String(t ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
  const words = fold(query).split(/\s+/).filter(Boolean);
  const t = fold(title);
  return words.every((w) => t.includes(w));
}

/** "1 book", "21 books". */
export function booksText(n) {
  const k = Math.max(0, Math.round(Number(n) || 0));
  return `${k.toLocaleString('en')} ${k === 1 ? 'book' : 'books'}`;
}

/** A source chip's words: "Moby-Dick · CHAPTER 16. The Ship" (the book's short title and the
 *  passage's innermost heading). */
export function sourceLabel(hit) {
  let book = shortTitle(hit?.title || String(hit?.label ?? '').split(' › ')[0]);
  // Other shelves name theirs: "Encyclopedia: Photosynthesis · Overview".
  const shelf = SHELVES.find((s) => s.id === (hit?.doc?.shelf || shelfOf(hit?.origin)));
  if (shelf && shelf.id !== 'books') book = `${shelf.name}: ${book}`;
  const heading = String(hit?.heading ?? '')
    .split(' › ')
    .map((x) => x.trim())
    .filter(Boolean)
    .pop()
    ?.replace(/[.:;,]+$/, '');
  return heading ? `${book} · ${heading}` : book;
}

/** A quoted answer's words without its citations: "Queequeg was a native of Rokovoko. [1]" →
 *  "Queequeg was a native of Rokovoko." */
export function quoteOf(text) {
  return String(text ?? '')
    .replace(/\s*\[\d{1,2}(?:\s*,\s*\d{1,2})*\]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

/** How SAGE puts an answer when it quotes (no written answers, or a written one that fell back
 *  to the quote). `j`: the search response; `texts`: about.json's "replies"; `store`:
 *  `{books, titles}` (how many books it has read, and two or three titles to name).
 *  → `{kind, lead, quote, chips, suggest}`: `lead` as segments, `quote` the sentence quoted
 *  (or ''), `chips` the sources to show, `[{n, id, hit}]` (`id`: the memory cited; never a
 *  hit of relevance none):
 *    quote    medium or high confidence: a lead-in, the quoted sentence, its source;
 *    unsure   low confidence: the same, hedged;
 *    near     passages came close (relevance low or better) but no sentence answers it: up to
 *             three of them as sources;
 *    abstain  nothing relevant: what it has read so far, and (suggest) questions to try. */
export function phraseReply(j, texts = {}, store = {}) {
  const hits = Array.isArray(j?.hits) ? j.hits.filter(Boolean) : [];
  const kind = recallKind(j?.confidence, hits.map((h) => h.relevance));
  const answer = j?.answer || {};
  const hitOf = (id) => hits.find((h) => h.id === id || (Array.isArray(h.also) && h.also.includes(id)));
  const bookOf = (hs) => titleList([...new Set(hs.map((h) => shortTitle(h.title || String(h.label ?? '').split(' › ')[0])).filter(Boolean))].slice(0, 2));
  if (kind !== 'none' && answer.mode !== 'abstained' && Array.isArray(answer.citations)) {
    const chips = answer.citations.map((c) => ({ n: c.n, id: c.id, hit: hitOf(c.id) })).filter((c) => c.hit && c.hit.relevance !== 'none');
    const quote = quoteOf(answer.text);
    if (chips.length && quote) {
      const unsure = kind === 'low';
      const lead = richText(unsure ? texts.unsure : texts.quote, { book: bookOf(chips.map((c) => c.hit)) });
      return { kind: unsure ? 'unsure' : 'quote', lead, quote, chips, suggest: false };
    }
  }
  const relevant = hits.filter((h) => h.relevance && h.relevance !== 'none');
  if (kind !== 'none' && relevant.length) {
    const chips = relevant.slice(0, 3).map((hit, i) => ({ n: i + 1, id: hit.id, hit }));
    return { kind: 'near', lead: richText(texts.near, { book: bookOf(relevant.slice(0, 3)) }), quote: '', chips, suggest: false };
  }
  const titles = (store.titles || []).filter(Boolean).slice(0, 3);
  const lead = store.books > 0 && titles.length ? richText(texts.abstain, { books: store.read || booksText(store.books), titles: titleList(titles) }) : richText(texts.abstain_empty);
  return { kind: 'abstain', lead, quote: '', chips: [], suggest: true };
}

/** The ids (strings) of the catalog's books the store has: by origin ("gutenberg:<id>"), else
 *  by short title. `sources`: the snapshot's books. */
export function catalogIdsIn(sources, catalog) {
  const books = catalog?.books || {};
  const key = (t) => normalizeMessage(shortTitle(t));
  const byTitle = new Map(Object.entries(books).map(([id, b]) => [key(b?.title), id]));
  const have = new Set();
  for (const s of sources || []) {
    if (!s) continue;
    const m = /^gutenberg:(\d+)$/.exec(String(s.origin ?? ''));
    const shelf = shelfOf(s.origin);
    if (shelf !== 'books') have.add(`shelf:${shelf}`);
    else if (m && books[m[1]]) have.add(m[1]);
    else if (byTitle.has(key(s.title))) have.add(byTitle.get(key(s.title)));
  }
  return have;
}

function shuffle(a, rand) {
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.min(i, Math.floor(rand() * (i + 1)));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

/** Up to `n` questions to suggest from the catalog (questions.json), only about books the store
 *  has (`have`: their ids), each from a different book while there are books enough, in a
 *  random order, none of `exclude` (asked or suggested lately). → `[{q, id, title}]` */
export function pickSuggestions(catalog, have, { n = 3, exclude = [], rand = Math.random } = {}) {
  const seen = new Set(exclude.map(normalizeMessage));
  const books = [];
  const entries = [...Object.entries(catalog?.books || {}), ...Object.entries(catalog?.shelves || {}).map(([id, b]) => [`shelf:${id}`, b])];
  for (const [id, b] of entries) {
    if (!have.has(String(id)) || !Array.isArray(b?.questions)) continue;
    const qs = b.questions.filter((q) => typeof q === 'string' && q.trim() && !seen.has(normalizeMessage(q)));
    if (qs.length) books.push({ id: String(id), title: String(b.title ?? ''), qs: shuffle(qs.slice(), rand) });
  }
  shuffle(books, rand);
  const out = [];
  while (out.length < n && books.some((b) => b.qs.length)) {
    for (const b of books) {
      if (out.length >= n) break;
      const q = b.qs.shift();
      if (q) out.push({ q, id: b.id, title: b.title });
    }
  }
  return out;
}

// ── Conversation context (follow-ups) ─────────────────────────────────────────────────────
// The last few turns stay in this tab only (never stored) and go with each question, so the
// server can tell what a follow-up ("What was the cat's name?") is about. Bounds as the
// server's (src/observatory/curate/followup.rs), in characters.

export const CONTEXT_TURNS = 3;
export const CONTEXT_QUESTION_CHARS = 300;
export const CONTEXT_ANSWER_CHARS = 500;
export const CONTEXT_SOURCES = 3;
export const CONTEXT_TITLE_CHARS = 120;

/** `s` with whitespace collapsed, at most `n` characters (whole code points, an ellipsis when cut). */
export function clipText(s, n) {
  const t = String(s ?? '').replace(/\s+/g, ' ').trim();
  const chars = Array.from(t);
  return chars.length > n ? `${chars.slice(0, n - 1).join('').trimEnd()}…` : t;
}

/** One turn as the page keeps it: the question, the reply's text (citation marks dropped,
 *  shortened) and the titles it cited (at most CONTEXT_SOURCES, each shortened, no repeats). */
export function contextTurn(q, text, titles = []) {
  const a = clipText(String(text ?? '').replace(/\s*\[\d+\]/g, ''), CONTEXT_ANSWER_CHARS);
  const sources = [...new Set((Array.isArray(titles) ? titles : []).map((t) => clipText(t, CONTEXT_TITLE_CHARS)).filter(Boolean))].slice(0, CONTEXT_SOURCES);
  return { q: clipText(q, CONTEXT_QUESTION_CHARS), a, sources };
}

/** A declined turn as the page keeps it: the question only (no reply, no sources). The server
 *  reads it with the next question for the crisis checks ("Would that work for me?" after a
 *  declined question about a poisoning), and resolves nothing against it. */
export function declinedTurn(turn) {
  return { q: clipText(turn?.q, CONTEXT_QUESTION_CHARS), a: '', sources: [] };
}

/** The conversation with `turn` added: its last CONTEXT_TURNS turns. */
export function withTurn(history, turn) {
  return [...(Array.isArray(history) ? history : []), turn].filter((t) => t && typeof t.q === 'string' && t.q).slice(-CONTEXT_TURNS);
}

/** The search request's body: the question, with the turns before it when there are any. */
export function searchBody(q, history) {
  const context = (Array.isArray(history) ? history : []).slice(-CONTEXT_TURNS).map((t) => ({ q: t.q, a: t.a || '', sources: t.sources || [] }));
  return context.length ? { q, context } : { q };
}

/** The quiet line saying what a follow-up was searched as ('' when it was searched as asked). */
export function rewriteText(rewrite, template = 'Searching for: {q}') {
  if (typeof rewrite !== 'string' || !rewrite.trim()) return '';
  return template.replace('{q}', clipText(rewrite, 200));
}

/** The titles of the passages a quoted reply came from (relevant hits, best first). */
export function hitTitles(hits) {
  return (Array.isArray(hits) ? hits : []).filter((h) => h && h.relevance !== 'none' && typeof h.title === 'string').map((h) => h.title);
}
