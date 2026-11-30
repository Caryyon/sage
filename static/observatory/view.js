// SAGE Observatory: the 3D view. One THREE.Points cloud in a unit cube; every point is a
// memory (a passage SAGE learned), coloured by book. Animations run in the shaders:
// new points fly in from the cube's edge and glow, recalls pulse and ripple outwards, and
// when the map is refitted every point glides from its old place to its new one.

import * as THREE from './three.module.min.js';
import { OrbitControls } from './OrbitControls.js';

const FLY_SECONDS = 2.4;
// A refit: every point glides to its new place over MOVE_SECONDS, starting up to
// MOVE_STAGGER later (by position), so the whole move takes about 3 s.
const MOVE_SECONDS = 2.5;
const MOVE_STAGGER = 0.5;
const RIPPLE_RADIUS = 0.085;
const RIPPLE_MAX = 90;
const CELL = 0.04;
const CELLS = Math.ceil(1 / CELL) + 1;

export function webglAvailable() {
  try {
    const c = document.createElement('canvas');
    return !!(window.WebGLRenderingContext && (c.getContext('webgl2') || c.getContext('webgl')));
  } catch {
    return false;
  }
}

const VERTEX = /* glsl */ `
  uniform float uTime;
  uniform float uSize;
  uniform float uScale;
  uniform float uFly;
  uniform float uHasHi;
  uniform float uFocus;
  uniform float uMove0;
  uniform float uMoveDur;
  attribute vec3 aFrom;
  attribute vec3 aPrev;
  attribute vec3 aColor;
  attribute float aBirth;
  attribute float aPulse;
  attribute float aRecency;
  attribute float aHi;
  attribute float aSrc;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    float age = uTime - aBirth;
    float t = clamp(age / uFly, 0.0, 1.0);
    float e = 1.0 - pow(1.0 - t, 3.0);
    vec3 p = mix(aFrom, position, e);
    // Refit: glide from the old place (aPrev) to the new one, eased in and out.
    float stagger = fract(sin(dot(position, vec3(12.9898, 78.233, 37.719))) * 43758.5453) * ${MOVE_STAGGER.toFixed(2)};
    float m = clamp((uTime - uMove0 - stagger) / uMoveDur, 0.0, 1.0);
    p = mix(aPrev, p, m * m * (3.0 - 2.0 * m));
    vec4 mv = modelViewMatrix * vec4(p, 1.0);
    float fresh = age >= 0.0 ? exp(-age / 6.0) : 0.0;
    float pa = uTime - aPulse;
    float pulse = pa >= 0.0 ? exp(-pa / 1.2) : 0.0;
    float hi = aHi * uHasHi;
    float focus = uFocus < -0.5 ? 1.0 : (abs(aSrc - uFocus) < 0.5 ? 1.0 : 0.0);
    float glow = max(fresh, pulse) + hi * 0.9;
    float size = uSize * (0.6 + 0.55 * aRecency) * (1.0 + 1.7 * glow) * (1.0 + 1.6 * hi);
    gl_PointSize = clamp(size * uScale / max(-mv.z, 0.05), 1.0, 72.0);
    gl_Position = projectionMatrix * mv;
    vColor = mix(aColor, vec3(1.0), clamp(glow * 0.5, 0.0, 0.8));
    float base = 0.32 + 0.5 * aRecency;
    float dim = uHasHi > 0.5 ? mix(0.3, 1.0, hi) : 1.0;
    float fdim = mix(0.1, 1.0, focus);
    vAlpha = clamp((base + glow) * dim * fdim, 0.0, 1.0);
    if (age < 0.0) vAlpha = 0.0;
  }
`;

const FRAGMENT = /* glsl */ `
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float d = length(c);
    if (d > 0.5) discard;
    float core = 1.0 - smoothstep(0.0, 0.5, d);
    gl_FragColor = vec4(vColor * (0.55 + 0.45 * core), vAlpha * core * core);
  }
`;

function hexToRgb(hex) {
  const n = parseInt(String(hex).replace('#', ''), 16);
  if (!Number.isFinite(n)) return [0.7, 0.75, 1];
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** A text label that always faces the camera. `vertical`: turned a quarter, reading upwards
 *  (for the vertical axis: it then sticks out sideways by its height only, not its length,
 *  so it stays inside a narrow screen as the cube turns). */
function labelSprite(text, size, { vertical = false } = {}) {
  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d');
  const px = 44;
  ctx.font = `500 ${px}px system-ui, -apple-system, Segoe UI, sans-serif`;
  const w = Math.ceil(ctx.measureText(text).width) + 16;
  canvas.width = w;
  canvas.height = px + 20;
  ctx.font = `500 ${px}px system-ui, -apple-system, Segoe UI, sans-serif`;
  ctx.fillStyle = 'rgba(150, 165, 215, 0.95)';
  ctx.textBaseline = 'middle';
  ctx.fillText(text, 8, canvas.height / 2);
  const tex = new THREE.CanvasTexture(canvas);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.minFilter = THREE.LinearFilter;
  const mat = new THREE.SpriteMaterial({ map: tex, transparent: true, opacity: 0.55, depthWrite: false, rotation: vertical ? Math.PI / 2 : 0 });
  const s = new THREE.Sprite(mat);
  s.scale.set((size * canvas.width) / canvas.height, size, 1);
  return s;
}

export class View {
  constructor(container, { mobile = false, reducedMotion = false } = {}) {
    this.container = container;
    this.mobile = mobile;
    this.reduced = reducedMotion;
    this.renderer = new THREE.WebGLRenderer({ antialias: !mobile, powerPreference: 'high-performance' });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, mobile ? 1.5 : 2));
    this.renderer.setClearColor(0x03050b, 1);
    container.appendChild(this.renderer.domElement);
    this.renderer.domElement.setAttribute('aria-hidden', 'true');

    this.scene = new THREE.Scene();
    this.camera = new THREE.PerspectiveCamera(42, 1, 0.01, 60);
    const d = mobile ? 2.55 : 1.95;
    this.camera.position.set(1.0 * d, 0.62 * d, 1.18 * d);

    this.controls = new OrbitControls(this.camera, this.renderer.domElement);
    this.controls.enableDamping = true;
    this.controls.dampingFactor = 0.08;
    this.controls.enablePan = false;
    this.controls.minDistance = 0.3;
    this.controls.maxDistance = 7;
    this.controls.rotateSpeed = mobile ? 0.7 : 0.55;
    this.controls.zoomSpeed = 0.8;
    this.controls.autoRotateSpeed = 0.32;
    this.controls.autoRotate = !this.reduced;
    this.resumeTimer = 0;
    this.controls.addEventListener('start', () => {
      this.controls.autoRotate = false;
      clearTimeout(this.resumeTimer);
    });
    this.controls.addEventListener('end', () => {
      clearTimeout(this.resumeTimer);
      if (!this.reduced) this.resumeTimer = setTimeout(() => (this.controls.autoRotate = true), 15000);
    });

    // The cube, its faint inner cross and the axis labels.
    const edges = new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1));
    this.cube = new THREE.LineSegments(
      edges,
      new THREE.LineBasicMaterial({ color: 0x6d7fe0, transparent: true, opacity: 0.3, depthWrite: false }),
    );
    this.scene.add(this.cube);
    const ticks = [];
    for (const a of [-0.5, 0.5]) {
      for (const b of [-0.5, 0.5]) {
        ticks.push(0, a, b, 0, a * 0.94, b * 0.94);
        ticks.push(a, 0, b, a * 0.94, 0, b * 0.94);
        ticks.push(a, b, 0, a * 0.94, b * 0.94, 0);
      }
    }
    const tg = new THREE.BufferGeometry();
    tg.setAttribute('position', new THREE.Float32BufferAttribute(ticks, 3));
    this.scene.add(new THREE.LineSegments(tg, new THREE.LineBasicMaterial({ color: 0x6d7fe0, transparent: true, opacity: 0.35 })));
    // Each along the middle of an edge, just outside the cube. The cube is fitted to the free
    // part of the screen (resize), so nothing may reach much further out than its corners:
    // the vertical axis's label runs along its edge instead of across it.
    // (Only for the projection: a learned map's axes mean nothing on their own.)
    const ls = mobile ? 0.05 : 0.04;
    const l1 = labelSprite('meaning axis 1', ls);
    l1.position.set(0, -0.56, 0.56);
    const l2 = labelSprite('meaning axis 2', ls, { vertical: true });
    l2.position.set(-0.53, 0, 0.53);
    const l3 = labelSprite('meaning axis 3', ls);
    l3.position.set(0.56, -0.56, 0);
    this.axisLabels = [l1, l2, l3];
    for (const l of this.axisLabels) l.visible = false;
    this.scene.add(l1, l2, l3);

    // Points.
    this.count = 0;
    this.capacity = 0;
    this.ids = [];
    this.index = new Map();
    this.grid = new Map();
    this.highlighted = [];
    this.geometry = new THREE.BufferGeometry();
    this.material = new THREE.ShaderMaterial({
      vertexShader: VERTEX,
      fragmentShader: FRAGMENT,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      uniforms: {
        uTime: { value: 0 },
        uSize: { value: 0.012 },
        uScale: { value: 500 },
        uFly: { value: this.reduced ? 0.001 : FLY_SECONDS },
        uHasHi: { value: 0 },
        uFocus: { value: -1 },
        uMove0: { value: -1e6 },
        uMoveDur: { value: this.reduced ? 0.001 : MOVE_SECONDS },
      },
    });
    this.ensureCapacity(4096);
    this.points = new THREE.Points(this.geometry, this.material);
    this.points.frustumCulled = false;
    // Positions are in [0, 1]³; the cube is drawn around the origin.
    this.points.position.set(-0.5, -0.5, -0.5);
    this.scene.add(this.points);

    this.links = [];
    this.clock = performance.now();
    this.resize();
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(container);
    this.renderer.setAnimationLoop(() => this.frame());
  }

  now() {
    return (performance.now() - this.clock) / 1000;
  }

  /** The layout's name ("som-3d", "pca-3d"): axis labels only for the projection. */
  setLayout(name) {
    for (const l of this.axisLabels) l.visible = name === 'pca-3d';
  }

  /** Whether a refit's glide is still under way. */
  moving() {
    return this.now() < this.material.uniforms.uMove0.value + MOVE_SECONDS + MOVE_STAGGER;
  }

  /** The part of the window not covered by panels (CSS pixels): the cube is centred in it
   *  and sized to fit it. */
  setFrame(rect) {
    const changed = !this.frameRect || Math.abs(rect.width - this.frameRect.width) > 40 || Math.abs(rect.height - this.frameRect.height) > 120;
    this.frameRect = rect;
    this.resize(changed);
  }

  resize(refit = false) {
    const w = this.container.clientWidth || window.innerWidth;
    const h = this.container.clientHeight || window.innerHeight;
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h;
    // Keep the whole cube in view on narrow (portrait) screens.
    this.camera.fov = w < h ? 58 : 42;
    const f = this.frameRect || { left: 0, top: 0, width: w, height: h };
    const dx = f.left + f.width / 2 - w / 2;
    const dy = f.top + f.height / 2 - h / 2;
    this.camera.setViewOffset(w, h, -dx, -dy, w, h);
    this.camera.updateProjectionMatrix();
    if (refit) {
      // Distance at which the cube fills ~90% of the free frame.
      const share = Math.max(0.2, Math.min(f.height / h, (f.width / w) * (w / h)));
      const half = Math.tan((this.camera.fov * Math.PI) / 360) * 0.9 * share;
      const dist = Math.min(6, Math.max(1.2, 0.8 / half));
      this.camera.position.setLength(dist);
    }
    const buf = this.renderer.getDrawingBufferSize(new THREE.Vector2());
    this.material.uniforms.uScale.value = buf.y / (2 * Math.tan((this.camera.fov * Math.PI) / 360));
  }

  frame() {
    this.material.uniforms.uTime.value = this.now();
    this.controls.update();
    const t = this.now();
    for (const l of this.links) l.line.material.opacity = Math.max(0, 0.7 * (1 - (t - l.born) / 6));
    const done = this.links.filter((l) => t - l.born > 6);
    for (const l of done) {
      this.scene.remove(l.line);
      l.line.geometry.dispose();
      l.line.material.dispose();
    }
    if (done.length) this.links = this.links.filter((l) => t - l.born <= 6);
    this.renderer.render(this.scene, this.camera);
  }

  // ── Buffers ────────────────────────────────────────────────────────────────────────────

  ensureCapacity(n) {
    if (n <= this.capacity) return;
    const cap = Math.max(n, this.capacity * 2, 4096);
    const spec = { position: 3, aFrom: 3, aPrev: 3, aColor: 3, aBirth: 1, aPulse: 1, aRecency: 1, aHi: 1, aSrc: 1 };
    for (const [name, size] of Object.entries(spec)) {
      const arr = new Float32Array(cap * size);
      const old = this.geometry.getAttribute(name);
      if (old) arr.set(old.array.subarray(0, this.count * size));
      if (name === 'aPulse') arr.fill(-1e6, this.count);
      const attr = new THREE.BufferAttribute(arr, size);
      attr.setUsage(THREE.DynamicDrawUsage);
      this.geometry.setAttribute(name, attr);
    }
    this.capacity = cap;
  }

  attr(name) {
    return this.geometry.getAttribute(name);
  }

  touch(...names) {
    for (const n of names) this.attr(n).needsUpdate = true;
  }

  cellKey(x, y, z) {
    const c = (v) => Math.min(CELLS - 1, Math.max(0, Math.floor(v / CELL)));
    return c(x) + c(y) * CELLS + c(z) * CELLS * CELLS;
  }

  addToGrid(i, x, y, z) {
    const k = this.cellKey(x, y, z);
    let cell = this.grid.get(k);
    if (!cell) this.grid.set(k, (cell = []));
    cell.push(i);
  }

  pointSize(n) {
    const s = Math.min(0.026, Math.max(0.0042, 0.27 / Math.cbrt(Math.max(n, 800))));
    return this.mobile ? s * 0.85 : s;
  }

  recencyOf(sourceIndex, sourceCount) {
    // The newest book is brightest; older books fade gently (never below 0).
    const age = Math.max(0, sourceCount - 1 - sourceIndex);
    return Math.max(0, 1 - age / 24);
  }

  // ── Data ───────────────────────────────────────────────────────────────────────────────

  /** Replace every point with a snapshot. With `animate` (a refit), every point glides from
   *  where it was to its new place, together, over about 3 s; new ones fly in. Otherwise
   *  points keep their place and whatever animation they are in. */
  setSnapshot(snap, { animate = false } = {}) {
    const n = snap.ids.length;
    const t = this.now();
    const glide = animate && !this.reduced;
    const moving = !animate && this.moving();
    // Where each point is now, and what it is doing.
    const before = new Map();
    {
      const pos = this.attr('position').array;
      const prev = this.attr('aPrev').array;
      const b = this.attr('aBirth').array;
      const p = this.attr('aPulse').array;
      const fr = this.attr('aFrom').array;
      for (let i = 0; i < this.count; i++) {
        before.set(this.ids[i], {
          pos: [pos[3 * i], pos[3 * i + 1], pos[3 * i + 2]],
          prev: [prev[3 * i], prev[3 * i + 1], prev[3 * i + 2]],
          from: [fr[3 * i], fr[3 * i + 1], fr[3 * i + 2]],
          birth: b[i],
          pulse: p[i],
        });
      }
    }
    const highlightIds = this.highlighted.map((i) => this.ids[i]);
    this.ensureCapacity(n);
    this.sources = snap.header.sources;
    const colors = snap.header.sources.map((s) => hexToRgb(s.color));
    const sc = snap.header.sources.length;
    const pos = this.attr('position').array;
    const prev = this.attr('aPrev').array;
    const from = this.attr('aFrom').array;
    const col = this.attr('aColor').array;
    const birth = this.attr('aBirth').array;
    const pulse = this.attr('aPulse').array;
    const rec = this.attr('aRecency').array;
    const hi = this.attr('aHi').array;
    const src = this.attr('aSrc').array;
    this.ids = Array.from(snap.ids);
    this.index = new Map();
    this.grid = new Map();
    for (let i = 0; i < n; i++) {
      const x = snap.positions[3 * i], y = snap.positions[3 * i + 1], z = snap.positions[3 * i + 2];
      pos[3 * i] = x; pos[3 * i + 1] = y; pos[3 * i + 2] = z;
      prev[3 * i] = x; prev[3 * i + 1] = y; prev[3 * i + 2] = z;
      const s = snap.sources[i];
      const c = colors[s] || [0.7, 0.75, 1];
      col[3 * i] = c[0]; col[3 * i + 1] = c[1]; col[3 * i + 2] = c[2];
      src[i] = s;
      rec[i] = this.recencyOf(s, sc);
      hi[i] = 0;
      pulse[i] = -1e6;
      const old = before.get(this.ids[i]);
      // (Positions from events are rounded to 4 decimals.)
      const same = old && Math.abs(old.pos[0] - x) < 1e-3 && Math.abs(old.pos[1] - y) < 1e-3 && Math.abs(old.pos[2] - z) < 1e-3;
      if (old && glide) {
        // Glide from where it is now (mid-flight or not) to the new place.
        const e = this.shownAt(old, t);
        prev[3 * i] = e[0]; prev[3 * i + 1] = e[1]; prev[3 * i + 2] = e[2];
        from[3 * i] = x; from[3 * i + 1] = y; from[3 * i + 2] = z;
        birth[i] = -1e6;
        pulse[i] = old.pulse;
      } else if (old && same) {
        // Unchanged: keep its fly-in, pulse and (mid-refit) glide.
        birth[i] = old.birth;
        pulse[i] = old.pulse;
        from[3 * i] = old.from[0]; from[3 * i + 1] = old.from[1]; from[3 * i + 2] = old.from[2];
        if (moving) {
          prev[3 * i] = old.prev[0]; prev[3 * i + 1] = old.prev[1]; prev[3 * i + 2] = old.prev[2];
        }
      } else if (!old && glide) {
        this.edgeOf(x, y, z, from, i);
        birth[i] = t + Math.random() * 1.5;
      } else {
        from[3 * i] = x; from[3 * i + 1] = y; from[3 * i + 2] = z;
        birth[i] = -1e6;
      }
      this.index.set(this.ids[i], i);
      this.addToGrid(i, x, y, z);
    }
    if (glide) this.material.uniforms.uMove0.value = t;
    this.count = n;
    this.highlighted = [];
    this.material.uniforms.uHasHi.value = 0;
    for (const id of highlightIds) {
      const i = this.index.get(id);
      if (i === undefined) continue;
      hi[i] = 1;
      this.highlighted.push(i);
    }
    if (this.highlighted.length) this.material.uniforms.uHasHi.value = 1;
    this.material.uniforms.uSize.value = this.pointSize(n);
    this.geometry.setDrawRange(0, n);
    for (const name of ['position', 'aPrev', 'aFrom', 'aColor', 'aBirth', 'aPulse', 'aRecency', 'aHi', 'aSrc']) {
      const a = this.attr(name);
      a.clearUpdateRanges();
      a.needsUpdate = true;
    }
  }

  /** Where a point is drawn at time `t` (what the vertex shader computes; stagger aside). */
  shownAt(p, t) {
    const age = t - p.birth;
    const f = Math.min(1, Math.max(0, age / this.material.uniforms.uFly.value));
    const e = 1 - Math.pow(1 - f, 3);
    const flown = [0, 1, 2].map((a) => p.from[a] + (p.pos[a] - p.from[a]) * e);
    const m0 = this.material.uniforms.uMove0.value;
    const m = Math.min(1, Math.max(0, (t - m0) / this.material.uniforms.uMoveDur.value));
    const me = m * m * (3 - 2 * m);
    return [0, 1, 2].map((a) => p.prev[a] + (flown[a] - p.prev[a]) * me);
  }

  /** Where a new point at (x, y, z) starts: on the cube's surface, straight out from the centre. */
  edgeOf(x, y, z, out, i) {
    let dx = x - 0.5, dy = y - 0.5, dz = z - 0.5;
    let m = Math.max(Math.abs(dx), Math.abs(dy), Math.abs(dz));
    if (m < 1e-3) {
      dx = Math.random() - 0.5; dy = Math.random() - 0.5; dz = Math.random() - 0.5;
      m = Math.max(Math.abs(dx), Math.abs(dy), Math.abs(dz)) || 1;
    }
    const k = (0.5 / m) * 1.06;
    out[3 * i] = 0.5 + dx * k;
    out[3 * i + 1] = 0.5 + dy * k;
    out[3 * i + 2] = 0.5 + dz * k;
  }

  /** New memories from a `learn` batch: they fly in from the edge, glow, then settle.
   *  `instant`: already in place (a book in progress shown to a viewer who just arrived). */
  addPoints(ids, flat, sourceIndex, color, { instant = false } = {}) {
    const fresh = [];
    for (let j = 0; j < ids.length; j++) if (!this.index.has(ids[j])) fresh.push(j);
    if (!fresh.length) return;
    this.ensureCapacity(this.count + fresh.length);
    const pos = this.attr('position').array;
    const prev = this.attr('aPrev').array;
    const from = this.attr('aFrom').array;
    const col = this.attr('aColor').array;
    const birth = this.attr('aBirth').array;
    const pulse = this.attr('aPulse').array;
    const rec = this.attr('aRecency').array;
    const hi = this.attr('aHi').array;
    const src = this.attr('aSrc').array;
    const c = hexToRgb(color);
    const t = this.now();
    const start = this.count;
    fresh.forEach((j, k) => {
      const i = start + k;
      const x = flat[3 * j], y = flat[3 * j + 1], z = flat[3 * j + 2];
      pos[3 * i] = x; pos[3 * i + 1] = y; pos[3 * i + 2] = z;
      prev[3 * i] = x; prev[3 * i + 1] = y; prev[3 * i + 2] = z;
      if (instant) {
        from[3 * i] = x; from[3 * i + 1] = y; from[3 * i + 2] = z;
        birth[i] = -1e6;
      } else if (this.reduced) {
        from[3 * i] = x; from[3 * i + 1] = y; from[3 * i + 2] = z;
        birth[i] = t;
      } else {
        this.edgeOf(x, y, z, from, i);
        birth[i] = t + k * (1.4 / Math.max(fresh.length, 1));
      }
      col[3 * i] = c[0]; col[3 * i + 1] = c[1]; col[3 * i + 2] = c[2];
      pulse[i] = -1e6;
      rec[i] = 1;
      hi[i] = 0;
      src[i] = sourceIndex;
      this.ids[i] = ids[j];
      this.index.set(ids[j], i);
      this.addToGrid(i, x, y, z);
    });
    this.count = start + fresh.length;
    this.geometry.setDrawRange(0, this.count);
    this.material.uniforms.uSize.value = this.pointSize(this.count);
    for (const name of ['position', 'aPrev', 'aFrom', 'aColor', 'aBirth', 'aPulse', 'aRecency', 'aHi', 'aSrc']) {
      const a = this.attr(name);
      a.clearUpdateRanges();
      a.addUpdateRange(start * a.itemSize, fresh.length * a.itemSize);
      a.needsUpdate = true;
    }
  }

  /** A recall: the hit points pulse, and a ripple runs out to their nearest neighbours. */
  pulse(ids) {
    const pulse = this.attr('aPulse').array;
    const pos = this.attr('position').array;
    const t = this.now();
    for (const id of ids) {
      const i = this.index.get(id);
      if (i === undefined) continue;
      pulse[i] = t;
      if (this.reduced) continue;
      const x = pos[3 * i], y = pos[3 * i + 1], z = pos[3 * i + 2];
      const near = [];
      const r = Math.ceil(RIPPLE_RADIUS / CELL);
      const cx = Math.floor(x / CELL), cy = Math.floor(y / CELL), cz = Math.floor(z / CELL);
      for (let a = -r; a <= r; a++) for (let b = -r; b <= r; b++) for (let c = -r; c <= r; c++) {
        const X = cx + a, Y = cy + b, Z = cz + c;
        if (X < 0 || Y < 0 || Z < 0 || X >= CELLS || Y >= CELLS || Z >= CELLS) continue;
        const cell = this.grid.get(X + Y * CELLS + Z * CELLS * CELLS);
        if (!cell) continue;
        for (const j of cell) {
          if (j === i) continue;
          const dx = pos[3 * j] - x, dy = pos[3 * j + 1] - y, dz = pos[3 * j + 2] - z;
          const dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
          if (dist < RIPPLE_RADIUS) near.push([dist, j]);
        }
      }
      near.sort((p, q) => p[0] - q[0]);
      for (const [dist, j] of near.slice(0, RIPPLE_MAX)) {
        const at = t + 0.12 + dist * 7;
        if (pulse[j] < t - 0.5 || pulse[j] > at) pulse[j] = at;
      }
    }
    this.touch('aPulse');
  }

  /** Search results: these points stay lit, everything else dims, until cleared. */
  highlight(ids) {
    this.clearHighlight(false);
    const hi = this.attr('aHi').array;
    for (const id of ids) {
      const i = this.index.get(id);
      if (i === undefined) continue;
      hi[i] = 1;
      this.highlighted.push(i);
    }
    this.material.uniforms.uHasHi.value = this.highlighted.length ? 1 : 0;
    this.touch('aHi');
    this.pulse(ids);
  }

  clearHighlight(update = true) {
    const hi = this.attr('aHi').array;
    for (const i of this.highlighted) hi[i] = 0;
    this.highlighted = [];
    this.material.uniforms.uHasHi.value = 0;
    if (update) this.touch('aHi');
  }

  /** Show one book only (legend hover); `null` shows all. */
  focusSource(index) {
    this.material.uniforms.uFocus.value = index === null || index === undefined ? -1 : index;
  }

  /** Dream links (reserved): faint lines between memories that fade out. */
  dream(links) {
    const pos = this.attr('position').array;
    const seg = [];
    for (const l of links.slice(0, 400)) {
      const a = this.index.get(l.a), b = this.index.get(l.b);
      if (a === undefined || b === undefined) continue;
      seg.push(pos[3 * a] - 0.5, pos[3 * a + 1] - 0.5, pos[3 * a + 2] - 0.5, pos[3 * b] - 0.5, pos[3 * b + 1] - 0.5, pos[3 * b + 2] - 0.5);
    }
    if (!seg.length) return;
    const g = new THREE.BufferGeometry();
    g.setAttribute('position', new THREE.Float32BufferAttribute(seg, 3));
    const line = new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color: 0xb9c6ff, transparent: true, opacity: 0.7, blending: THREE.AdditiveBlending, depthWrite: false }));
    this.scene.add(line);
    this.links.push({ line, born: this.now() });
  }

  /** The book of the point under the pointer (desktop hover), or null. */
  pick(clientX, clientY) {
    if (!this.count) return null;
    const rect = this.renderer.domElement.getBoundingClientRect();
    const ndc = new THREE.Vector2(((clientX - rect.left) / rect.width) * 2 - 1, -((clientY - rect.top) / rect.height) * 2 + 1);
    const ray = new THREE.Raycaster();
    ray.params.Points.threshold = this.material.uniforms.uSize.value * 0.6;
    ray.setFromCamera(ndc, this.camera);
    const hit = ray.intersectObject(this.points, false)[0];
    if (!hit) return null;
    const i = hit.index;
    return { id: this.ids[i], source: this.attr('aSrc').array[i] };
  }
}
