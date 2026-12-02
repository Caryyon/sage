// SAGE Observatory: the 3D view. One THREE.Points cloud in a unit cube; every point is a
// memory (a passage SAGE learned), coloured by book. Animations run in the shaders:
// new points fly in from the cube's edge and glow, recalls pulse and ripple outwards, and
// when the map is refitted every point glides from its old place to its new one.
//
// A recall, staged (app.js drives it): a glowing probe dives from the camera to the top hits
// and sends a ripple through that region; candidates light up in rank order; the passages the
// answer is written from swell; numbered badges mark the cited ones; a sweep passes over each
// cited memory while its sentence is checked. Points carry a "lit" level (aLit: from, to,
// start time) that the shader eases between.
//
// The constellation: as the hits light up, thin glowing lines join them (a minimum spanning
// tree over their places, each line growing from a memory already lit to the new one). The
// memories being used are then drawn together (each point's offset, aPull, scaled by one
// uniform, uPullK), held while the answer settles, and let go: points never move for good.
// When nothing came together the lines flicker faintly and dissolve, and the points drift
// apart a little before settling.

import * as THREE from './three.module.min.js';
import { OrbitControls } from './OrbitControls.js';
import { badgeAt, boundingSphere, easeInOut, frameDistance, growthPlan, placeBadges, posePath, pullOffsets, recallKind } from './lib.js';

const FLY_SECONDS = 2.4;
// A refit: every point glides to its new place over MOVE_SECONDS, starting up to
// MOVE_STAGGER later (by position), so the whole move takes about 3 s.
const MOVE_SECONDS = 2.5;
const MOVE_STAGGER = 0.5;
const RIPPLE_RADIUS = 0.085;
const RIPPLE_MAX = 90;
const CELL = 0.04;
const CELLS = Math.ceil(1 / CELL) + 1;
// The lit level eases to its new value over this long.
const LIT_SECONDS = 0.45;
const PROBE_SECONDS = 1.05;
const RIPPLE_SECONDS = 1.5;
const SWEEP_SECONDS = 0.5;
const GLIDE_SECONDS = 1.1;
// The constellation's lines: opacity by the weaker end's relevance; a line grows over
// EDGE_SECONDS. At most MAX_EDGES lines (a recall has a handful of hits).
const LINE_LEVEL = { high: 0.85, medium: 0.6, low: 0.35, none: 0.15 };
// When nothing came together, the lines' flicker peaks at this.
const NONE_LEVEL = 0.3;
const EDGE_SECONDS = 0.42;
const MAX_EDGES = 48;
// Drawn together: each used memory moves this share of the way to their centroid (low
// confidence: less), the farthest never further than PULL_CAP (cube widths: the others in
// proportion), over PULL_SECONDS; let go over RELAX_SECONDS (RELAX_FAST on Clear or a new
// question). Nothing came together: they drift apart by at most APART_CAP and settle back.
const PULL_SHARE = { strong: 0.34, low: 0.24 };
const PULL_CAP = 0.05;
const APART_CAP = 0.012;
const PULL_SECONDS = 1.0;
const RELAX_SECONDS = 1.5;
const RELAX_FAST = 0.6;
// The visitor's own recall is framed: the camera glides (FRAME_SECONDS, eased in and out, a
// dolly and a gentle turn; a little longer for a deep zoom) until the hits' bounding sphere
// fills FRAME_SHARE of the shorter side of the free part of the screen, never nearer than
// FRAME_MIN (cube widths) to its centre; it holds while the memories are drawn together and let
// go, then glides back to the visitor's own camera (FRAME_BACK s after they are let go). Points
// between the camera and the hits fade, and as the camera comes closer than usual points grow
// less than they would (Z^SIZE_GROW for a zoom Z), and not at all past SIZE_ZOOM×.
const FRAME_SECONDS = 1.2;
const FRAME_SHARE = 0.4;
const FRAME_MIN = 0.06;
const FRAME_TURN = 0.2;
const FRAME_BACK = 0.8;
const SIZE_GROW = 0.4;
const SIZE_ZOOM = 6;
// While it holds a framed recall the camera drifts round it, slowly (rad/s, the way the cube
// turns by itself), so its depth reads.
const FRAME_DRIFT = 0.03;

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
  uniform float uPullK;
  uniform float uSizeK;
  uniform vec2 uNear;
  attribute vec3 aFrom;
  attribute vec3 aPrev;
  attribute vec3 aColor;
  attribute float aBirth;
  attribute float aPulse;
  attribute float aRecency;
  attribute float aHi;
  attribute float aSrc;
  attribute vec3 aLit;
  attribute vec3 aPull;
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
    // Drawn together with the other memories a recall is using (or apart), for a while.
    p += aPull * uPullK;
    vec4 mv = modelViewMatrix * vec4(p, 1.0);
    float fresh = age >= 0.0 ? exp(-age / 6.0) : 0.0;
    float pa = uTime - aPulse;
    float pulse = pa >= 0.0 ? exp(-pa / 1.2) : 0.0;
    float hi = aHi * uHasHi;
    float lk = clamp((uTime - aLit.z) / ${LIT_SECONDS.toFixed(2)}, 0.0, 1.0);
    float lit = mix(aLit.x, aLit.y, lk * lk * (3.0 - 2.0 * lk));
    // One book shown (the legend): the others fade, except memories a recall lit up.
    float focus = uFocus < -0.5 ? 1.0 : (abs(aSrc - uFocus) < 0.5 ? 1.0 : 0.0);
    focus = max(focus, step(0.05, max(hi, lit)));
    // A search hit (hi) or a memory in a staged recall (lit: 1 lit, 1.4 swollen).
    float glow = max(fresh, pulse) + max(hi * 0.9, lit * 0.75);
    float size = uSize * uSizeK * (0.6 + 0.55 * aRecency) * (1.0 + 1.7 * glow) * (1.0 + 1.6 * max(hi, lit * 0.8));
    gl_PointSize = clamp(size * uScale / max(-mv.z, 0.05), 1.0, 110.0);
    gl_Position = projectionMatrix * mv;
    vColor = mix(aColor, vec3(1.0), clamp(glow * 0.5, 0.0, 0.8));
    float base = 0.32 + 0.5 * aRecency;
    float dim = uHasHi > 0.5 ? mix(0.3, 1.0, max(hi, min(lit, 1.0))) : 1.0;
    float fdim = mix(0.1, 1.0, focus);
    // A framed recall: points between the camera and the hits fade out (by depth).
    float near = uNear.y > 0.0 && max(hi, lit) < 0.05 ? smoothstep(uNear.x, uNear.y, -mv.z) : 1.0;
    vAlpha = clamp((base + glow) * dim * fdim * near, 0.0, 1.0);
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

/** A soft round glow (the probe), white in the middle. */
function glowTexture() {
  const c = document.createElement('canvas');
  c.width = c.height = 128;
  const ctx = c.getContext('2d');
  const g = ctx.createRadialGradient(64, 64, 0, 64, 64, 64);
  g.addColorStop(0, 'rgba(255,255,255,1)');
  g.addColorStop(0.18, 'rgba(220,232,255,0.95)');
  g.addColorStop(0.42, 'rgba(140,165,255,0.35)');
  g.addColorStop(1, 'rgba(110,130,255,0)');
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 128, 128);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

/** A thin ring (ripples), or with `arc` a bright arc fading round the ring (the check sweep). */
function ringTexture({ arc = false } = {}) {
  const c = document.createElement('canvas');
  c.width = c.height = 128;
  const ctx = c.getContext('2d');
  ctx.translate(64, 64);
  if (arc) {
    for (let i = 0; i < 48; i++) {
      const a0 = (i / 48) * Math.PI * 1.6;
      ctx.strokeStyle = `rgba(255,255,255,${(i / 48) ** 1.6})`;
      ctx.lineWidth = 7;
      ctx.beginPath();
      ctx.arc(0, 0, 50, a0, a0 + (Math.PI * 1.6) / 48 + 0.02);
      ctx.stroke();
    }
    ctx.fillStyle = 'rgba(255,255,255,0.95)';
    ctx.beginPath();
    ctx.arc(Math.cos(Math.PI * 1.6) * 50, Math.sin(Math.PI * 1.6) * 50, 6, 0, Math.PI * 2);
    ctx.fill();
  } else {
    ctx.strokeStyle = 'rgba(255,255,255,0.9)';
    ctx.lineWidth = 3;
    ctx.beginPath();
    ctx.arc(0, 0, 58, 0, Math.PI * 2);
    ctx.stroke();
  }
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

const RIPPLE_VERTEX = /* glsl */ `
  varying vec3 vN;
  varying vec3 vV;
  void main() {
    vec4 mv = modelViewMatrix * vec4(position, 1.0);
    vN = normalize(normalMatrix * normal);
    vV = normalize(-mv.xyz);
    gl_Position = projectionMatrix * mv;
  }
`;

const RIPPLE_FRAGMENT = /* glsl */ `
  uniform float uOpacity;
  uniform vec3 uColor;
  varying vec3 vN;
  varying vec3 vV;
  void main() {
    float rim = pow(1.0 - abs(dot(normalize(vN), normalize(vV))), 2.2);
    gl_FragColor = vec4(uColor * rim * uOpacity, 1.0);
  }
`;

// The constellation's lines: one quad per line, widened on the screen to a fixed width in
// pixels (WebGL draws 1-pixel lines only), with a soft profile: a thin bright core and a faint
// glow, tinted by the two memories' books. Each end stops just short of its memory; a line
// still growing has a bright head.
const LINE_VERTEX = /* glsl */ `
  uniform vec2 uRes;
  uniform float uHalf;
  attribute vec3 aA;
  attribute vec3 aB;
  attribute vec2 aCorner;
  attribute vec3 aColA;
  attribute vec3 aColB;
  attribute vec2 aStyle;
  varying vec3 vColor;
  varying float vAlpha;
  varying float vTip;
  varying vec2 vPx;
  varying float vLen;
  void main() {
    vec4 ca = projectionMatrix * modelViewMatrix * vec4(aA, 1.0);
    vec4 cb = projectionMatrix * modelViewMatrix * vec4(aB, 1.0);
    vColor = mix(aColA, aColB, aCorner.x);
    vAlpha = aStyle.x;
    vTip = aStyle.y;
    vPx = vec2(0.0);
    vLen = 0.0;
    if (ca.w < 0.02 || cb.w < 0.02 || aStyle.x <= 0.0) {
      gl_Position = vec4(0.0, 0.0, 2.0, 1.0);
      return;
    }
    vec2 sa = ca.xy / ca.w * 0.5 * uRes;
    vec2 sb = cb.xy / cb.w * 0.5 * uRes;
    vec2 d = sb - sa;
    float len = length(d);
    vec2 dir = len > 0.001 ? d / len : vec2(1.0, 0.0);
    vec2 across = vec2(-dir.y, dir.x);
    float end = aCorner.x * 2.0 - 1.0;
    vec2 s = mix(sa, sb, aCorner.x) + across * aCorner.y * uHalf + dir * end * uHalf;
    gl_Position = vec4(s / (0.5 * uRes), 0.0, 1.0);
    vPx = vec2(aCorner.x * len + end * uHalf, aCorner.y * uHalf);
    vLen = len;
  }
`;

const LINE_FRAGMENT = /* glsl */ `
  uniform float uCore;
  uniform float uHalf;
  uniform float uGap;
  varying vec3 vColor;
  varying float vAlpha;
  varying float vTip;
  varying vec2 vPx;
  varying float vLen;
  void main() {
    if (vAlpha <= 0.0) discard;
    float x = abs(vPx.y);
    float core = exp(-(x * x) / (uCore * uCore));
    float glow = exp(-(x * x) / (uHalf * uHalf * 0.12));
    // Clear of the memory at each end (at the growing end only once it has arrived); short
    // lines between memories close together keep most of their length.
    float gap = min(uGap, vLen * 0.16);
    float gapB = gap * (1.0 - vTip);
    float ends = smoothstep(gap, gap * 2.2, vPx.x) * smoothstep(gapB, gapB + gap * 1.2, vLen - vPx.x);
    float head = vTip * exp(-abs(vLen - vPx.x) / (uGap * 1.6));
    float a = (core * 0.95 + glow * 0.3) * ends * vAlpha + head * (core + 0.4 * glow) * (0.25 + 0.6 * vAlpha);
    gl_FragColor = vec4(mix(vColor, vec3(1.0), 0.3 + 0.4 * core), clamp(a, 0.0, 1.0));
  }
`;

// Under each line, a soft dark band a few pixels wide (normal blending), so a thin line still
// reads over a dense, bright part of the cube.
const HALO_FRAGMENT = /* glsl */ `
  uniform float uGap;
  uniform float uHaloW;
  varying float vAlpha;
  varying vec2 vPx;
  varying float vLen;
  void main() {
    if (vAlpha <= 0.0) discard;
    float x = abs(vPx.y);
    float band = exp(-(x * x) / (uHaloW * uHaloW));
    float gap = min(uGap, vLen * 0.16);
    float ends = smoothstep(gap * 0.4, gap * 1.6, vPx.x) * smoothstep(gap * 0.4, gap * 1.6, vLen - vPx.x);
    gl_FragColor = vec4(0.006, 0.01, 0.026, band * ends * min(1.0, vAlpha * 1.4) * 0.66);
  }
`;

const SVG = 'http://www.w3.org/2000/svg';

const ease = (k) => (k <= 0 ? 0 : k >= 1 ? 1 : k * k * (3 - 2 * k));
const easeOut = (k) => (k <= 0 ? 0 : k >= 1 ? 1 : 1 - Math.pow(1 - k, 3));
/** An eased value: `{from, to, t0, dur}` at time `t`. */
const tween = (a, t) => (a ? a.from + (a.to - a.from) * ease((t - a.t0) / a.dur) : 0);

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
    // The auto-camera (the visitor's own recall, a citation hovered): `home` is the visitor's
    // own camera, gone back to exactly; `framed` the pose it holds while a recall is framed.
    this.cam = { home: null, framed: null, glide: null, focused: false, sphere: null, userAt: -1e6, askedAt: 0 };
    this.fitDist = this.camera.position.length();
    // The visitor takes the camera by moving it (a drag, a pinch, the wheel): the auto-camera
    // stops where it is and never comes back for this question. A click or a tap that doesn't
    // move is not that: it leaves the auto-camera be. (Capture listeners: they run before the
    // controls' own, which then move the camera from where the auto-camera left it.)
    const dom = this.renderer.domElement;
    let press = null;
    const takeOver = () => {
      press = null;
      this.controls.autoRotate = false;
      clearTimeout(this.resumeTimer);
      this.cam = { ...this.cam, home: null, framed: null, glide: null, focused: false, userAt: this.now() };
    };
    dom.addEventListener('pointerdown', (e) => (press = { x: e.clientX, y: e.clientY }), { capture: true });
    dom.addEventListener(
      'pointermove',
      (e) => {
        if (!press) return;
        if (Math.hypot(e.clientX - press.x, e.clientY - press.y) > 4) takeOver();
        // (Not moved enough yet: the controls don't see it while the auto-camera has the camera.)
        else if (this.cam.home) e.stopImmediatePropagation();
      },
      { capture: true },
    );
    const lift = () => (press = null);
    dom.addEventListener('pointerup', lift, { capture: true });
    dom.addEventListener('pointercancel', lift, { capture: true });
    dom.addEventListener('wheel', takeOver, { capture: true, passive: true });
    this.controls.addEventListener('start', () => {
      // (The auto-camera has the camera: it decides when auto-rotation resumes.)
      if (this.cam.home) return;
      this.controls.autoRotate = false;
      clearTimeout(this.resumeTimer);
    });
    this.controls.addEventListener('end', () => {
      if (this.cam.home) return;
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
        uPullK: { value: 0 },
        uSizeK: { value: 1 },
        uNear: { value: new THREE.Vector2(0, 0) },
      },
    });
    this.ensureCapacity(4096);
    this.points = new THREE.Points(this.geometry, this.material);
    this.points.frustumCulled = false;
    // Positions are in [0, 1]³; the cube is drawn around the origin.
    this.points.position.set(-0.5, -0.5, -0.5);
    this.scene.add(this.points);

    this.links = [];
    // Recall animations.
    this.lit = new Map(); // id → { from, to, t0 }
    this.flights = [];
    this.ripples = [];
    this.con = null; // the constellation (one at a time)
    this.lines = this.makeLines();
    this.badges = new Map(); // n → { el, tick, pill, id, born, angle }
    this.sweeps = [];
    // Citation badges and their leader ticks: an SVG over the canvas, laid out every frame.
    this.marks = document.createElementNS(SVG, 'svg');
    this.marks.id = 'marks';
    this.marks.setAttribute('class', 'marks');
    this.marks.setAttribute('aria-hidden', 'true');
    container.appendChild(this.marks);
    this.drawnSegments = [];
    this.warmLines = 4;
    this.textures = { glow: glowTexture(), ring: ringTexture(), arc: ringTexture({ arc: true }) };
    this.rippleGeometry = new THREE.SphereGeometry(1, 32, 16);
    // Compile the recall's shaders now rather than at the first question (a visible hitch),
    // and draw each of its effects once, invisibly, in the first frames: a GPU driver may finish
    // a shader only when it is first really drawn with (up to ~0.2 s, mid-recall otherwise).
    {
      const warm = new THREE.Scene();
      this.rippleWarm = new THREE.ShaderMaterial({ vertexShader: RIPPLE_VERTEX, fragmentShader: RIPPLE_FRAGMENT, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, uniforms: { uOpacity: { value: 0 }, uColor: { value: new THREE.Color(0) } } });
      warm.add(new THREE.Mesh(this.rippleGeometry, this.rippleWarm), this.lines.clone(), this.lineHalo.clone());
      this.renderer.compile(warm, this.camera);
      for (const tex of Object.values(this.textures)) this.renderer.initTexture?.(tex);
      const shell = new THREE.Mesh(this.rippleGeometry, this.rippleWarm);
      shell.scale.setScalar(0.05);
      const sprites = Object.values(this.textures).map((map, k) => {
        const sp = new THREE.Sprite(new THREE.SpriteMaterial({ map, transparent: true, opacity: 0, depthWrite: false, depthTest: false, sizeAttenuation: k !== 2, blending: THREE.AdditiveBlending }));
        sp.scale.setScalar(0.05);
        return sp;
      });
      this.warmObjects = [shell, ...sprites];
      this.scene.add(...this.warmObjects);
    }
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
    // (Setting the size reallocates the drawing buffer even when it is the same: a hitch each
    // time the answer card changes the free frame.)
    if (w !== this.size?.w || h !== this.size?.h) {
      this.renderer.setSize(w, h, false);
      this.size = { w, h };
    }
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
      this.fitDist = dist;
      if (this.cam?.home) {
        // The camera is framing a recall: it comes back to this distance. (The same object:
        // a glide back that is under way heads there too, and still hands the camera back.)
        Object.assign(this.cam.home, { radius: dist, exact: null });
      } else {
        const off = new THREE.Vector3().subVectors(this.camera.position, this.controls.target).setLength(dist);
        this.camera.position.copy(this.controls.target).add(off);
      }
    }
    const buf = this.renderer.getDrawingBufferSize(new THREE.Vector2());
    this.material.uniforms.uScale.value = buf.y / (2 * Math.tan((this.camera.fov * Math.PI) / 360));
    // Line widths in CSS pixels (a little stronger on a phone).
    const pr = this.renderer.getPixelRatio();
    const u = this.lines.material.uniforms;
    u.uRes.value.set(buf.x, buf.y);
    u.uCore.value = Math.max(0.9, (this.mobile ? 0.8 : 0.62) * pr);
    u.uHalf.value = (this.mobile ? 5 : 4.5) * pr;
    u.uGap.value = 3.5 * pr;
    this.lineHalo.material.uniforms.uHaloW.value = 2.4 * pr;
  }

  frame() {
    this.material.uniforms.uTime.value = this.now();
    const t = this.now();
    if (this.warmObjects && this.warmLines <= 0) {
      // (Their materials are kept, not disposed: that keeps the compiled programs, which the
      // first probe would otherwise compile again.)
      this.scene.remove(...this.warmObjects);
      this.warmObjects = null;
    }
    // The auto-camera moves the camera itself; otherwise the visitor's controls do.
    if (!this.animateCamera(t)) this.controls.update();
    this.updateDepthCues();
    this.animateRecall(t);
    this.animateConstellation(t);
    this.layoutBadges(t);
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
    const spec = { position: 3, aFrom: 3, aPrev: 3, aColor: 3, aBirth: 1, aPulse: 1, aRecency: 1, aHi: 1, aSrc: 1, aLit: 3, aPull: 3 };
    for (const [name, size] of Object.entries(spec)) {
      const arr = new Float32Array(cap * size);
      const old = this.geometry.getAttribute(name);
      if (old) arr.set(old.array.subarray(0, this.count * size));
      if (name === 'aPulse') arr.fill(-1e6, this.count);
      if (name === 'aLit') for (let i = this.count; i < cap; i++) arr[3 * i + 2] = -1e6;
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
    // Every point moves in a refit: a constellation would point at old places.
    if (glide) this.endConstellation();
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
    if (this.highlighted.length || this.mine) this.material.uniforms.uHasHi.value = 1;
    {
      // Lit memories stay lit across a reload.
      const lit = this.attr('aLit').array;
      for (let i = 0; i < n; i++) {
        lit[3 * i] = 0; lit[3 * i + 1] = 0; lit[3 * i + 2] = -1e6;
      }
      for (const [id, l] of this.lit) {
        const i = this.index.get(id);
        if (i === undefined) continue;
        lit[3 * i] = l.from; lit[3 * i + 1] = l.to; lit[3 * i + 2] = l.t0;
      }
    }
    // Memories drawn together stay so across a reload that left them in place (only new books
    // arrived). If one is missing (a book still being read: its points come back after the
    // snapshot; or one that failed) or moved (a refit with reduced motion, or a resync after
    // one), the constellation is let go: its lines would point at the wrong places.
    this.attr('aPull').array.fill(0, 0, 3 * n);
    if (this.con) {
      const kept = this.con.nodes.every((node) => {
        const i = this.index.get(node.id);
        // (Positions from events are rounded to 4 decimals.)
        return i !== undefined && node.base.every((x, a) => Math.abs(pos[3 * i + a] - x) < 1e-3);
      });
      for (const node of this.con.nodes) {
        node.index = kept ? this.index.get(node.id) : undefined;
        if (kept) node.base = [pos[3 * node.index], pos[3 * node.index + 1], pos[3 * node.index + 2]];
      }
      if (kept) this.writePull(false);
      else {
        // (A framed recall's camera would be left looking at where they were: it goes back.)
        const mine = this.con.tag === 'mine';
        this.endConstellation();
        if (mine && this.cam.framed) this.unframe();
      }
    }
    this.material.uniforms.uSize.value = this.pointSize(n);
    this.geometry.setDrawRange(0, n);
    for (const name of ['position', 'aPrev', 'aFrom', 'aColor', 'aBirth', 'aPulse', 'aRecency', 'aHi', 'aSrc', 'aLit', 'aPull']) {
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
    const litArr = this.attr('aLit').array;
    const pullArr = this.attr('aPull').array;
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
      litArr[3 * i] = 0; litArr[3 * i + 1] = 0; litArr[3 * i + 2] = -1e6;
      pullArr[3 * i] = 0; pullArr[3 * i + 1] = 0; pullArr[3 * i + 2] = 0;
      this.ids[i] = ids[j];
      this.index.set(ids[j], i);
      this.addToGrid(i, x, y, z);
    });
    this.count = start + fresh.length;
    this.geometry.setDrawRange(0, this.count);
    this.material.uniforms.uSize.value = this.pointSize(this.count);
    for (const name of ['position', 'aPrev', 'aFrom', 'aColor', 'aBirth', 'aPulse', 'aRecency', 'aHi', 'aSrc', 'aLit', 'aPull']) {
      const a = this.attr(name);
      // (A constellation's pending offsets go up with these.)
      if (name !== 'aPull') a.clearUpdateRanges();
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
    const src = this.attr('aSrc').array;
    // Memories drawn away from their places are found where they are drawn.
    const moved = new Set();
    if (this.con && this.material.uniforms.uPullK.value) {
      let best = null;
      for (const node of this.con.nodes) {
        if (!node.pull.some((x) => x)) continue;
        moved.add(node.index);
        const p = this.screenPosition(node.id);
        const d = p ? Math.hypot(p.x - clientX, p.y - clientY) : Infinity;
        if (d < 10 && (!best || d < best.d)) best = { d, node };
      }
      if (best) return { id: best.node.id, source: src[best.node.index] };
    }
    const rect = this.renderer.domElement.getBoundingClientRect();
    const ndc = new THREE.Vector2(((clientX - rect.left) / rect.width) * 2 - 1, -((clientY - rect.top) / rect.height) * 2 + 1);
    const ray = new THREE.Raycaster();
    ray.params.Points.threshold = this.material.uniforms.uSize.value * 0.6;
    ray.setFromCamera(ndc, this.camera);
    const hit = ray.intersectObject(this.points, false).find((h) => !moved.has(h.index));
    if (!hit) return null;
    const i = hit.index;
    return { id: this.ids[i], source: src[i] };
  }

  // ── Recall, staged ─────────────────────────────────────────────────────────────────────

  /** Memory `id`'s place in world coordinates (the cube is centred on the origin), or null:
   *  where it is drawn, so while memories are drawn together, where they are now. */
  worldOf(id) {
    const i = this.index.get(id);
    if (i === undefined) return null;
    const p = this.attr('position').array;
    const v = new THREE.Vector3(p[3 * i] - 0.5, p[3 * i + 1] - 0.5, p[3 * i + 2] - 0.5);
    const k = this.material.uniforms.uPullK.value;
    if (k) {
      const q = this.attr('aPull').array;
      v.x += q[3 * i] * k;
      v.y += q[3 * i + 1] * k;
      v.z += q[3 * i + 2] * k;
    }
    return v;
  }

  /** The centre of the first `k` of `ids` that are in the view. */
  centroidOf(ids, k = 3) {
    const pts = [];
    for (const id of ids) {
      const w = this.worldOf(id);
      if (w) pts.push(w);
      if (pts.length >= k) break;
    }
    if (!pts.length) return null;
    const c = new THREE.Vector3();
    for (const p of pts) c.add(p);
    return c.divideScalar(pts.length);
  }

  /** Memory `id` on the screen (CSS pixels), or null when it isn't in front of the camera. */
  screenPosition(id) {
    const w = this.worldOf(id);
    if (!w) return null;
    const v = w.project(this.camera);
    if (v.z < -1 || v.z > 1) return null;
    const r = this.renderer.domElement.getBoundingClientRect();
    return { x: r.left + ((v.x + 1) / 2) * r.width, y: r.top + ((1 - v.y) / 2) * r.height };
  }

  /** The lit level of memory `id` at time `t` (what the shader shows). */
  litAt(id, t) {
    const l = this.lit.get(id);
    if (!l) return 0;
    return l.from + (l.to - l.from) * ease((t - l.t0) / LIT_SECONDS);
  }

  /** Ease memories `ids` to lit level `level` (0: as usual; 1: lit; 1.6: swollen). */
  setLit(ids, level, t = this.now()) {
    const arr = this.attr('aLit').array;
    const a = this.attr('aLit');
    let touched = false;
    for (const id of ids) {
      const from = this.litAt(id, t);
      if (level === 0 && !this.lit.has(id)) continue;
      this.lit.set(id, { from, to: level, t0: t });
      const i = this.index.get(id);
      if (i === undefined) continue;
      arr[3 * i] = from; arr[3 * i + 1] = level; arr[3 * i + 2] = t;
      a.addUpdateRange(3 * i, 3);
      touched = true;
    }
    if (touched) a.needsUpdate = true;
  }

  /** Run `fn` `delay` seconds from now (`tag` lets clearRecall cancel it). */
  later(delay, fn, tag = 'mine') {
    (this.queue ||= []).push({ at: this.now() + delay, fn, tag });
  }

  /** A probe: from just in front of the camera to `to` (null: towards the middle, slowly,
   *  until retargeted). `onArrive` runs when it gets there. */
  launchProbe(to, onArrive, { tag = 'mine' } = {}) {
    const dir = new THREE.Vector3();
    this.camera.getWorldDirection(dir);
    const up = new THREE.Vector3(0, 1, 0).applyQuaternion(this.camera.quaternion);
    const right = new THREE.Vector3(1, 0, 0).applyQuaternion(this.camera.quaternion);
    const from = this.camera.position.clone().addScaledVector(dir, 0.3).addScaledVector(up, -0.1).addScaledVector(right, 0.06);
    const sprite = new THREE.Sprite(
      new THREE.SpriteMaterial({ map: this.textures.glow, color: 0xdfe8ff, transparent: true, depthWrite: false, depthTest: false, blending: THREE.AdditiveBlending }),
    );
    sprite.renderOrder = 20;
    // A fading trail of smaller glows behind it.
    const ghosts = Array.from({ length: 12 }, () => {
      const g = new THREE.Sprite(
        new THREE.SpriteMaterial({ map: this.textures.glow, color: 0x9fb2ff, transparent: true, depthWrite: false, depthTest: false, blending: THREE.AdditiveBlending, opacity: 0 }),
      );
      g.renderOrder = 19;
      return g;
    });
    this.scene.add(sprite, ...ghosts);
    const f = { sprite, ghosts, points: [], tag, onArrive, arrived: false, gone: 0 };
    this.aim(f, from, to);
    sprite.position.copy(from);
    this.flights.push(f);
    return f;
  }

  /** Point flight `f` from `from` to `to` (null: the middle, slowly) along a gentle curve. */
  aim(f, from, to, dur) {
    const end = to ? to.clone() : new THREE.Vector3(0, 0, 0);
    const mid = from.clone().lerp(end, 0.5);
    const side = new THREE.Vector3().subVectors(end, from).cross(new THREE.Vector3(0, 1, 0));
    if (side.lengthSq() < 1e-6) side.set(1, 0, 0);
    mid.addScaledVector(side.normalize(), 0.18).add(new THREE.Vector3(0, 0.12, 0));
    Object.assign(f, { from: from.clone(), ctrl: mid, to: end, t0: this.now(), dur: dur ?? (to ? PROBE_SECONDS : 2.6), searching: !to });
  }

  probeAt(f, t) {
    const k = ease((t - f.t0) / f.dur);
    const a = (1 - k) * (1 - k), b = 2 * (1 - k) * k, c = k * k;
    return new THREE.Vector3(
      a * f.from.x + b * f.ctrl.x + c * f.to.x,
      a * f.from.y + b * f.ctrl.y + c * f.to.y,
      a * f.from.z + b * f.ctrl.z + c * f.to.z,
    );
  }

  /** An expanding shell and ring at `center` (world). */
  ripple(center, { color = 0x9fc0ff, size = 0.22, mine = false } = {}) {
    const mat = new THREE.ShaderMaterial({
      vertexShader: RIPPLE_VERTEX,
      fragmentShader: RIPPLE_FRAGMENT,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      uniforms: { uOpacity: { value: 1 }, uColor: { value: new THREE.Color(color) } },
    });
    const shell = new THREE.Mesh(this.rippleGeometry, mat);
    shell.position.copy(center);
    const ring = new THREE.Sprite(new THREE.SpriteMaterial({ map: this.textures.ring, color, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending }));
    ring.position.copy(center);
    this.scene.add(shell, ring);
    this.ripples.push({ shell, ring, t0: this.now(), size, mine });
  }

  /** Someone (else) recalled: a probe dives to the hits, a ripple, and they glow. */
  /** Someone else's recall (ids only, best first, and the overall confidence): a probe dives
   *  to the hits, a ripple, they light up in rank order joined by the same lines the asker
   *  sees, and are drawn together for a few seconds (unless a constellation is already
   *  showing: one at a time). */
  recallFlight(ids, { confidence = 'medium' } = {}) {
    const kind = recallKind(confidence);
    const hits = ids.map((id) => ({ ids: [id], relevance: confidence }));
    if (this.reduced || this.flights.length >= 4) {
      this.pulse(ids);
      if (this.reduced && !this.con && kind !== 'none') {
        // Still lines, for a few seconds.
        const c = this.startConstellation(hits, { tag: 'others', kind, step: 0 });
        this.later(5, () => this.con === c && this.endConstellation(), 'others');
      }
      return;
    }
    const to = this.centroidOf(ids);
    if (!to) return;
    this.launchProbe(to, () => {
      this.ripple(to, { color: 0x7fe8c0, size: 0.16 });
      this.pulse(ids);
      const step = 0.12;
      ids.forEach((id, rank) => this.later(rank * step, () => this.setLit([id], 0.7), 'others'));
      let until = 1.6 + ids.length * step;
      const c = this.con ? null : this.startConstellation(hits, { tag: 'others', kind, step });
      if (c && kind !== 'none') {
        const shown = ids.length * step + EDGE_SECONDS;
        this.later(shown, () => this.gather(ids, { kind, con: c }), 'others');
        this.release(shown + PULL_SECONDS + 2.2, { residual: 0, con: c });
        until = shown + PULL_SECONDS + 2.2 + RELAX_SECONDS;
      }
      this.later(until, () => this.setLit(ids.filter((id) => !this.mine?.has(id)), 0), 'others');
    }, { tag: 'others' });
  }

  /** Stage 1, the asker's own question: a probe leaves the camera at once and heads into the
   *  cube while the server recalls. */
  beginRecall() {
    this.clearRecall();
    this.mine = new Set();
    this.cam.askedAt = this.now();
    if (this.reduced) return;
    this.myFlight = this.launchProbe(null, null);
  }

  /** Stage 1 continued: the hits are known; the probe turns to the top hits, arrives and
   *  sends a ripple through the region. Resolves on arrival. */
  recallArrive(ids) {
    for (const id of ids) this.mine?.add(id);
    const to = this.centroidOf(ids);
    return new Promise((resolve) => {
      const arrive = () => {
        if (to && !this.reduced) this.ripple(to, { mine: true });
        // The rest of the cube dims so the candidates stand out as they light up.
        this.material.uniforms.uHasHi.value = 1;
        this.pulse(ids);
        resolve();
      };
      if (this.reduced || !to) return arrive();
      const f = this.myFlight && this.flights.includes(this.myFlight) && !this.myFlight.arrived ? this.myFlight : null;
      if (f) {
        const t = this.now();
        this.aim(f, this.probeAt(f, t), to, Math.max(0.55, PROBE_SECONDS * 0.7));
        f.onArrive = arrive;
      } else {
        this.myFlight = this.launchProbe(to, arrive);
      }
    });
  }

  /** Stage 2: candidates light up in rank order, brighter the more relevant, and thin lines
   *  join them as they do. `hits`: [{ ids, relevance }], best first; `kind`: "strong", "low"
   *  or "none" (nothing came together: the lines flicker and dissolve). */
  candidates(hits, { step = 0.16, kind = 'strong' } = {}) {
    const level = { high: 1, medium: 0.8, low: 0.6, none: 0.45 };
    this.startConstellation(hits, { tag: 'mine', kind, step });
    hits.forEach((h, rank) => {
      const go = () => this.setLit(h.ids, level[h.relevance] ?? 0.5);
      if (this.reduced) go();
      else this.later(rank * step, go);
    });
    return this.reduced ? 0 : hits.length * step;
  }

  // ── The constellation ──────────────────────────────────────────────────────────────────

  /** The lines' mesh: MAX_EDGES quads, filled in every frame from the constellation. */
  makeLines() {
    const g = new THREE.BufferGeometry();
    const v = MAX_EDGES * 4;
    const corner = new Float32Array(v * 2);
    const index = [];
    for (let q = 0; q < MAX_EDGES; q++) {
      corner.set([0, -1, 0, 1, 1, -1, 1, 1], q * 8);
      const b = q * 4;
      index.push(b, b + 2, b + 1, b + 1, b + 2, b + 3);
    }
    g.setIndex(index);
    g.setAttribute('position', new THREE.BufferAttribute(new Float32Array(v * 3), 3));
    g.setAttribute('aCorner', new THREE.BufferAttribute(corner, 2));
    for (const [name, size] of [['aA', 3], ['aB', 3], ['aColA', 3], ['aColB', 3], ['aStyle', 2]]) {
      g.setAttribute(name, new THREE.BufferAttribute(new Float32Array(v * size), size).setUsage(THREE.DynamicDrawUsage));
    }
    g.setDrawRange(0, 0);
    const material = new THREE.ShaderMaterial({
      vertexShader: LINE_VERTEX,
      fragmentShader: LINE_FRAGMENT,
      transparent: true,
      depthTest: false,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      uniforms: { uRes: { value: new THREE.Vector2(1, 1) }, uCore: { value: 1 }, uHalf: { value: 8 }, uGap: { value: 6 } },
    });
    const mesh = new THREE.Mesh(g, material);
    mesh.frustumCulled = false;
    mesh.renderOrder = 5;
    // In the points' frame: positions in [0, 1]³.
    mesh.position.copy(this.points.position);
    this.scene.add(mesh);
    // The dark band under the lines: the same quads, drawn just before them.
    const u = material.uniforms;
    const halo = new THREE.Mesh(
      g,
      new THREE.ShaderMaterial({
        vertexShader: LINE_VERTEX,
        fragmentShader: HALO_FRAGMENT,
        transparent: true,
        depthTest: false,
        depthWrite: false,
        uniforms: { uRes: u.uRes, uHalf: u.uHalf, uGap: u.uGap, uHaloW: { value: 3 } },
      }),
    );
    halo.frustumCulled = false;
    halo.renderOrder = 4;
    halo.position.copy(this.points.position);
    this.scene.add(halo);
    this.lineHalo = halo;
    return mesh;
  }

  /** A new constellation over `hits` ([{ ids, relevance }], best first), its lines growing as
   *  hit `rank` lights up at `rank * step` s. Replaces any other. */
  startConstellation(hits, { tag, kind = 'strong', step = 0.16 }) {
    this.endConstellation();
    const pos = this.attr('position').array;
    const col = this.attr('aColor').array;
    const nodes = [];
    hits.forEach((h, rank) => {
      for (const id of h.ids) {
        const i = this.index.get(id);
        if (i === undefined || nodes.some((n) => n.id === id)) continue;
        nodes.push({
          id,
          index: i,
          rank,
          relevance: h.relevance,
          base: [pos[3 * i], pos[3 * i + 1], pos[3 * i + 2]],
          color: [col[3 * i], col[3 * i + 1], col[3 * i + 2]],
          pull: [0, 0, 0],
        });
      }
    });
    const t = this.now();
    const plan = growthPlan(nodes.map((n) => n.base)).slice(0, MAX_EDGES);
    const edges = plan.map(({ from, to }, k) => ({
      a: from,
      b: to,
      t0: this.reduced ? t - EDGE_SECONDS : t + nodes[to].rank * step,
      level: Math.min(LINE_LEVEL[nodes[from].relevance] ?? 0.3, LINE_LEVEL[nodes[to].relevance] ?? 0.3),
      cite: { from: 1, to: 1, t0: 0, dur: 0.6 },
      seed: k * 1.7 + 0.3,
    }));
    const c = { tag, kind, nodes, edges, cited: new Set(), pull: null, fade: { from: 1, to: 1, t0: t, dur: 1 }, glow: null, dropAt: null };
    this.con = c;
    if (kind === 'none' && this.reduced) {
      // Reduced motion: lines at their final strength, and these dissolve: none.
      c.fade = { from: 0, to: 0, t0: t, dur: 1 };
      c.dropAt = t;
    } else if (kind === 'none' && nodes.length > 1) {
      // Nothing came together: SAGE checks those memories and finds them unrelated. The lines
      // flicker in faintly and dissolve; the points drift apart a little, then settle.
      const shown = Math.max(0, ...edges.map((e) => e.t0 - t)) + EDGE_SECONDS;
      const fadeAt = t + shown + 0.15;
      c.fade = { from: 1, to: 0, t0: fadeAt, dur: this.reduced ? 0.001 : 1.0 };
      c.dropAt = fadeAt + 1.0;
      if (!this.reduced) {
        const off = pullOffsets(nodes.map((n) => n.base), { fraction: -0.25, cap: APART_CAP });
        nodes.forEach((n, j) => (n.pull = off[j]));
        this.writePull();
        const t1 = t + Math.min(shown, 0.5);
        c.pull = { from: 0, to: 1, t0: t1, dur: 0.8 };
        this.later(t1 + 0.8 - t, () => this.con === c && (c.pull = { from: 1, to: 0, t0: this.now(), dur: 1.1 }), tag);
        c.dropAt = Math.max(c.dropAt, t1 + 0.8 + 1.1);
      }
    }
    return c;
  }

  /** Stage 3: the memories being used (`ids`) are drawn toward their shared centroid, a share
   *  of the way (less at low confidence), capped so they stay near home; a faint glow gathers
   *  there. Once per constellation; never when nothing came together. */
  gather(ids, { kind = 'strong', con = this.con } = {}) {
    const c = this.con;
    if (!c || c !== con || c.pull || c.kind === 'none' || c.dropAt !== null || this.reduced) return;
    // (Drawn together once the camera has arrived, so the gathering is seen whole.)
    const left = this.framingLeft();
    if (left > 0.05) return this.later(left, () => this.gather(ids, { kind, con }), c.tag);
    const want = new Set(ids);
    const used = c.nodes.filter((n) => want.has(n.id));
    if (used.length < 2) return;
    const off = pullOffsets(used.map((n) => n.base), { fraction: PULL_SHARE[kind] ?? PULL_SHARE.strong, cap: PULL_CAP });
    used.forEach((n, j) => (n.pull = off[j]));
    this.writePull();
    c.center = [0, 1, 2].map((a) => used.reduce((s, n) => s + n.base[a] + n.pull[a], 0) / used.length);
    c.pull = { from: 0, to: 1, t0: this.now(), dur: PULL_SECONDS };
    const glow = new THREE.Sprite(
      new THREE.SpriteMaterial({ map: this.textures.glow, color: 0xc9d6ff, transparent: true, opacity: 0, depthWrite: false, depthTest: false, blending: THREE.AdditiveBlending }),
    );
    glow.renderOrder = 4;
    glow.position.set(c.center[0] - 0.5, c.center[1] - 0.5, c.center[2] - 0.5);
    // (About the size of the constellation, so a framed one isn't lost in a haze.)
    const reach = Math.max(...used.map((n) => Math.hypot(...[0, 1, 2].map((a) => n.base[a] + n.pull[a] - c.center[a]))));
    glow.scale.setScalar(Math.max(0.004, Math.min(0.085, reach * 1.6)));
    this.scene.add(glow);
    c.glow = glow;
  }

  /** Stage 4: the lines of cited memories (`ids`, added to those already cited) brighten, the
   *  others fade. */
  markCited(ids) {
    const c = this.con;
    if (!c) return;
    let changed = false;
    for (const id of ids) if (!c.cited.has(id)) c.cited.add(id), (changed = true);
    if (changed) this.retarget(c);
  }

  /** No citations (a quote instead of the written answer): every line as it was. */
  resetCited() {
    const c = this.con;
    if (!c || !c.cited.size) return;
    c.cited.clear();
    this.retarget(c);
  }

  retarget(c) {
    const t = this.now();
    for (const e of c.edges) {
      const n = (c.cited.has(c.nodes[e.a].id) ? 1 : 0) + (c.cited.has(c.nodes[e.b].id) ? 1 : 0);
      const to = !c.cited.size ? 1 : n === 2 ? 1.35 : n === 1 ? 0.6 : 0.25;
      if (to !== e.cite.to) e.cite = { from: tween(e.cite, t), to, t0: t, dur: this.reduced ? 0.001 : 0.6 };
    }
  }

  /** Hold, then let go: after `hold` s the memories return to their places over about 1.5 s and
   *  the lines fade to `residual` of their strength (0: gone); then a framed recall's camera
   *  glides back to the visitor's own. */
  release(hold, { residual = 0.5, con = this.con } = {}) {
    const c = con;
    if (!c) return;
    const go = () => {
      if (this.con !== c || c.dropAt !== null) return;
      // Reduced motion: nothing moved; the lines stay as they are (or go).
      if (this.reduced) return residual ? undefined : this.endConstellation();
      const t = this.now();
      const dur = this.reduced ? 0.001 : RELAX_SECONDS;
      if (c.pull) c.pull = { from: tween(c.pull, t), to: 0, t0: t, dur };
      c.fade = { from: tween(c.fade, t), to: residual, t0: t, dur };
      if (!residual) c.dropAt = t + dur;
      const framed = this.cam.framed;
      if (c.tag === 'mine' && framed) this.later(dur + FRAME_BACK, () => this.cam.framed === framed && this.unframe(), 'mine');
    };
    this.later(Math.max(0, hold), go, c.tag);
  }

  /** Let go at once (Clear, a new question, a refusal): back to their places quickly, lines out. */
  dropConstellation() {
    const c = this.con;
    if (!c) return;
    const t = this.now();
    if (this.reduced) return this.endConstellation();
    if (c.pull) c.pull = { from: tween(c.pull, t), to: 0, t0: t, dur: RELAX_FAST };
    c.fade = { from: tween(c.fade, t), to: 0, t0: t, dur: 0.45 };
    c.dropAt = t + RELAX_FAST;
  }

  /** Gone: offsets cleared, nothing drawn. */
  endConstellation() {
    const c = this.con;
    if (!c) return;
    for (const n of c.nodes) n.pull = [0, 0, 0];
    this.writePull();
    if (c.glow) {
      this.scene.remove(c.glow);
      c.glow.material.dispose();
    }
    this.con = null;
    this.material.uniforms.uPullK.value = 0;
    this.lines.geometry.setDrawRange(0, 0);
    this.drawnSegments = [];
  }

  /** The first frames draw one line nobody can see (the GPU's first real draw of the lines
   *  takes ~0.1–0.2 s: better at load than in the middle of the first recall). */
  warmUpLines() {
    const g = this.lines.geometry;
    for (let v = 0; v < 4; v++) {
      g.getAttribute('aA').array.set([0.5, 0.5, 0.5], 3 * v);
      g.getAttribute('aB').array.set([0.56, 0.5, 0.5], 3 * v);
      g.getAttribute('aStyle').array.set([0.002, 0], 2 * v);
    }
    for (const name of ['aA', 'aB', 'aStyle']) g.getAttribute(name).needsUpdate = true;
    this.warmLines--;
    g.setDrawRange(0, this.warmLines > 0 ? 6 : 0);
  }

  /** The constellation's offsets into aPull. */
  writePull(ranges = true) {
    const c = this.con;
    if (!c) return;
    const a = this.attr('aPull');
    for (const n of c.nodes) {
      if (n.index === undefined) continue;
      a.array.set(n.pull, 3 * n.index);
      if (ranges) a.addUpdateRange(3 * n.index, 3);
    }
    a.needsUpdate = true;
  }

  animateConstellation(t) {
    const c = this.con;
    if (!c) {
      if (this.warmLines > 0) this.warmUpLines();
      return;
    }
    if (c.dropAt !== null && t >= c.dropAt) {
      this.endConstellation();
      return;
    }
    const k = c.pull ? tween(c.pull, t) : 0;
    this.material.uniforms.uPullK.value = k;
    const fade = tween(c.fade, t);
    const g = this.lines.geometry;
    const A = g.getAttribute('aA').array;
    const B = g.getAttribute('aB').array;
    const CA = g.getAttribute('aColA').array;
    const CB = g.getAttribute('aColB').array;
    const S = g.getAttribute('aStyle').array;
    const at = (n) => [n.base[0] + n.pull[0] * k, n.base[1] + n.pull[1] * k, n.base[2] + n.pull[2] * k];
    let m = 0;
    // (Where the lines are drawn, for the badges to keep clear of.)
    const segs = [];
    for (const e of c.edges) {
      if (t < e.t0) continue;
      const grow = easeOut((t - e.t0) / EDGE_SECONDS);
      let alpha = (c.kind === 'none' ? NONE_LEVEL : e.level) * fade * tween(e.cite, t) * (this.mobile ? 1.2 : 1);
      // Nothing came together: a faint, unsteady flicker.
      if (c.kind === 'none' && !this.reduced) alpha *= 0.72 + 0.28 * Math.sin(t * 23 + e.seed) * Math.sin(t * 9.1 + 2.1 * e.seed);
      alpha = Math.min(1, alpha);
      if (alpha < 0.004) continue;
      const na = c.nodes[e.a], nb = c.nodes[e.b];
      const pa = at(na), pb0 = at(nb);
      const pb = [0, 1, 2].map((x) => pa[x] + (pb0[x] - pa[x]) * grow);
      const cb = [0, 1, 2].map((x) => na.color[x] + (nb.color[x] - na.color[x]) * grow);
      const tip = grow < 1 && !this.reduced ? Math.sin(Math.PI * grow) : 0;
      if (alpha > 0.03) segs.push([...pa, ...pb]);
      for (let v = 0; v < 4; v++) {
        const o = m * 4 + v;
        A.set(pa, 3 * o);
        B.set(pb, 3 * o);
        CA.set(na.color, 3 * o);
        CB.set(cb, 3 * o);
        S[2 * o] = alpha;
        S[2 * o + 1] = tip;
      }
      m++;
    }
    for (const name of ['aA', 'aB', 'aColA', 'aColB', 'aStyle']) g.getAttribute(name).needsUpdate = true;
    g.setDrawRange(0, m * 6);
    this.drawnSegments = segs;
    if (c.glow) {
      const breathe = 0.85 + 0.15 * Math.sin(t * 2.1);
      c.glow.material.opacity = 0.16 * Math.max(0, k) * Math.min(1, fade) * breathe;
    }
  }

  /** Stage 3: the memories used as sources swell; the other candidates fade back. */
  choose(sourceIds, otherIds) {
    this.setLit(otherIds.filter((id) => !sourceIds.includes(id)), 0.3);
    this.setLit(sourceIds, 1.4);
  }

  /** Stage 4: a numbered badge beside memory `id` (citation [n]), with a short tick to it. */
  badge(n, id) {
    if (this.badges.has(n) || !this.index.has(id)) return;
    const h = this.mobile ? 16 : 17;
    const w = Math.max(h, 6.5 * String(n).length + 10);
    const el = document.createElementNS(SVG, 'g');
    el.setAttribute('class', 'mark');
    el.setAttribute('opacity', '0');
    const tick = document.createElementNS(SVG, 'line');
    tick.setAttribute('class', 'tick');
    const pill = document.createElementNS(SVG, 'g');
    const rect = document.createElementNS(SVG, 'rect');
    for (const [k, v] of [['x', -w / 2], ['y', -h / 2], ['width', w], ['height', h], ['rx', h / 2]]) rect.setAttribute(k, String(v));
    const text = document.createElementNS(SVG, 'text');
    text.setAttribute('text-anchor', 'middle');
    text.setAttribute('dominant-baseline', 'central');
    text.setAttribute('y', '0.5');
    text.textContent = String(n);
    pill.append(rect, text);
    el.append(tick, pill);
    this.marks.append(el);
    this.badges.set(n, { el, tick, pill, id, w, h, born: this.now(), angle: null, shown: null });
  }

  /** Stage 5: a sweep round memory `id` while its sentence is checked, after `delay` seconds;
   *  green when it passed, amber when not. */
  sweep(id, ok, delay = 0) {
    const run = () => {
      const sprite = new THREE.Sprite(
        new THREE.SpriteMaterial({ map: this.textures.arc, color: 0xcfe0ff, sizeAttenuation: false, depthTest: false, depthWrite: false, transparent: true, blending: THREE.AdditiveBlending }),
      );
      sprite.renderOrder = 25;
      this.scene.add(sprite);
      this.sweeps.push({ sprite, id, ok, t0: this.now() });
    };
    if (this.reduced) return;
    this.later(delay, run);
  }

  /** Settle: the answer is final (or quoted instead). Its sources stay lit; the other
   *  candidates (`others`) faintly. */
  settle(ids, others = []) {
    this.setLit(others.filter((id) => !ids.includes(id)), 0.3);
    this.setLit(ids, 1.1);
  }

  /** Remove the asker's badges and sweeps (e.g. before showing a quote instead). */
  clearBadges() {
    for (const b of this.badges.values()) b.el.remove();
    this.badges.clear();
  }

  /** Back to normal: nothing lit, no badges, lines or sweeps of ours, our probe gone; the
   *  camera goes home. */
  clearRecall() {
    this.dropConstellation();
    const f = this.myFlight;
    if (f && this.flights.includes(f) && !f.arrived) {
      // Still searching (nothing was recalled, or a notice instead): it fades where it is.
      f.onArrive = null;
      f.arrived = true;
      f.gone = this.now();
    }
    this.myFlight = null;
    this.clearBadges();
    for (const s of this.sweeps) {
      this.scene.remove(s.sprite);
      s.sprite.material.dispose();
    }
    this.sweeps = [];
    this.queue = (this.queue || []).filter((q) => q.tag !== 'mine');
    if (this.lit.size) this.setLit([...this.lit.keys()], 0);
    if (!this.highlighted.length) this.material.uniforms.uHasHi.value = 0;
    this.mine = null;
    this.unframe();
  }

  // ── The auto-camera ────────────────────────────────────────────────────────────────────

  /** The camera now: what it looks at and where it is from there (spherical), and exactly
   *  where it is (to come back to exactly). */
  pose() {
    const off = new THREE.Vector3().subVectors(this.camera.position, this.controls.target);
    const s = new THREE.Spherical().setFromVector3(off);
    return {
      target: this.controls.target.toArray(),
      radius: s.radius,
      theta: s.theta,
      phi: s.phi,
      exact: { p: this.camera.position.clone(), t: this.controls.target.clone() },
    };
  }

  setPose(p) {
    if (p.exact) {
      this.controls.target.copy(p.exact.t);
      this.camera.position.copy(p.exact.p);
    } else {
      this.controls.target.fromArray(p.target);
      this.camera.position.setFromSpherical(new THREE.Spherical(p.radius, p.phi, p.theta)).add(this.controls.target);
    }
    this.camera.lookAt(this.controls.target);
  }

  /** The auto-camera takes the camera, remembering the visitor's to come back to. */
  takeCamera() {
    if (this.cam.home) return;
    this.cam.home = this.pose();
    this.controls.autoRotate = false;
    clearTimeout(this.resumeTimer);
    // No leftover spin or zoom from the controls once they have the camera back.
    this.controls._sphericalDelta?.set(0, 0, 0);
    this.controls._panOffset?.set(0, 0, 0);
    if (typeof this.controls._scale === 'number') this.controls._scale = 1;
  }

  glideTo(to, dur, onDone, { arrive = false } = {}) {
    this.cam.glide = { from: this.pose(), to, t0: this.now(), dur, onDone, arrive };
  }

  /** One frame of the auto-camera; whether it has the camera (then the controls don't move it). */
  animateCamera(t) {
    const c = this.cam;
    const g = c.glide;
    const dt = Math.min(0.1, Math.max(0, t - (this.camT ?? t)));
    this.camT = t;
    if (!g && c.framed && !c.focused && !this.reduced) {
      // (Easing into the drift, from standing still.)
      c.framed.theta -= FRAME_DRIFT * ease((t - (c.driftFrom ?? t)) / 1.5) * dt;
      this.setPose(c.framed);
      return true;
    }
    if (g) {
      const k = (t - g.t0) / g.dur;
      if (k >= 1) {
        c.glide = null;
        c.driftFrom = t;
        this.setPose(g.to);
        g.onDone?.();
      } else {
        this.setPose(posePath(g.from, g.to, easeInOut(k)));
      }
      return true;
    }
    return !!c.home;
  }

  /** Stage 1, the visitor's own recall: the camera glides so the hits (`ids`) fill a good part
   *  of the free screen, centred there. Not when nothing came together, with reduced motion,
   *  or once the visitor has moved the camera during this question. */
  frameRecall(ids, { kind = 'strong' } = {}) {
    if (this.reduced || kind === 'none' || this.cam.userAt >= this.cam.askedAt) return;
    const pos = this.attr('position').array;
    const pts = [];
    const hit = new Set();
    for (const id of ids) {
      const i = this.index.get(id);
      if (i === undefined) continue;
      hit.add(i);
      pts.push([pos[3 * i] - 0.5, pos[3 * i + 1] - 0.5, pos[3 * i + 2] - 0.5]);
    }
    const sphere = boundingSphere(pts);
    if (!sphere) return;
    const home = this.cam.home || this.pose();
    const f = this.frameRect || { width: this.container.clientWidth, height: this.container.clientHeight };
    const radius = frameDistance({
      radius: sphere.radius,
      fov: this.camera.fov,
      height: this.container.clientHeight || window.innerHeight,
      px: Math.min(f.width, f.height),
      share: FRAME_SHARE,
      min: FRAME_MIN,
      max: Math.max(FRAME_MIN, home.radius),
    });
    // Hits spread across the cube already fill the view: the camera stays where it is.
    if (radius >= home.radius * 0.92) return;
    this.takeCamera();
    const turn = this.clearestTurn(sphere, radius, home, hit);
    // As the camera comes in, the probe's ripple keeps to the hits' neighbourhood.
    const near = Math.min(0.22, Math.max(sphere.radius * 1.8, radius * 0.15));
    for (const r of this.ripples) if (r.mine) r.size = Math.min(r.size, near);
    this.cam.sphere = sphere;
    this.cam.framed = { target: sphere.center, radius, theta: turn.theta, phi: turn.phi };
    this.controls.minDistance = Math.min(0.3, radius);
    this.glideTo(this.cam.framed, FRAME_SECONDS * (1 + 0.2 * Math.max(0, Math.log2(home.radius / radius / SIZE_ZOOM))), null, { arrive: true });
  }

  /** Seconds until the camera has framed the recall (0 when it isn't gliding in to it). */
  framingLeft() {
    const g = this.cam.glide;
    return g && g.arrive && g.to === this.cam.framed ? Math.max(0, g.t0 + g.dur - this.now()) : 0;
  }

  /** Of a few gentle turns from the visitor's view (a camera `dist` from the centre of
   *  `sphere`), the one with the fewest memories between the camera and the hits (nearer ones
   *  count more) that sees the hits spread out, not foreshortened. A turn the way the cube turns
   *  by itself is preferred when it is about as good. */
  clearestTurn(sphere, dist, home, hit) {
    const pos = this.attr('position').array;
    const [cx, cy, cz] = sphere.center;
    const hits = [...hit].map((i) => [pos[3 * i] - 0.5 - cx, pos[3 * i + 1] - 0.5 - cy, pos[3 * i + 2] - 0.5 - cz]);
    // How wide the hits look from direction `d` (the largest distance across, side on).
    const across = (d) => {
      const flat = hits.map((p) => {
        const a = p[0] * d.x + p[1] * d.y + p[2] * d.z;
        return [p[0] - a * d.x, p[1] - a * d.y, p[2] - a * d.z];
      });
      let w = 0;
      for (let i = 0; i < flat.length; i++) for (let j = i + 1; j < flat.length; j++) w = Math.max(w, Math.hypot(flat[i][0] - flat[j][0], flat[i][1] - flat[j][1], flat[i][2] - flat[j][2]));
      return w;
    };
    const reach = sphere.radius + 0.025;
    // Only points near enough to matter (every few, when there are many: it is a comparison).
    const near = new Float32Array(this.count * 3);
    let m = 0;
    const lim = (dist + reach) ** 2;
    const stride = Math.max(1, Math.floor(this.count / 2500));
    for (let i = 0; i < this.count; i += stride) {
      const x = pos[3 * i] - 0.5 - cx, y = pos[3 * i + 1] - 0.5 - cy, z = pos[3 * i + 2] - 0.5 - cz;
      if (x * x + y * y + z * z >= lim || hit.has(i)) continue;
      near[m++] = x;
      near[m++] = y;
      near[m++] = z;
    }
    const dir = new THREE.Vector3();
    const sph = new THREE.Spherical();
    let best = null;
    for (const dTheta of [-FRAME_TURN, -FRAME_TURN * 0.5, 0, FRAME_TURN * 0.5, FRAME_TURN, -FRAME_TURN * 1.75, FRAME_TURN * 1.75]) {
      for (const dPhi of [0, -0.15, 0.15]) {
        const theta = home.theta + dTheta;
        const phi = Math.min(Math.PI * 0.78, Math.max(Math.PI * 0.22, home.phi + dPhi));
        dir.setFromSpherical(sph.set(1, phi, theta));
        let blocked = 0;
        for (let j = 0; j < m; j += 3) {
          const along = near[j] * dir.x + near[j + 1] * dir.y + near[j + 2] * dir.z;
          if (along <= sphere.radius * 0.5 || along >= dist) continue;
          const perp = near[j] * near[j] + near[j + 1] * near[j + 1] + near[j + 2] * near[j + 2] - along * along;
          if (perp > reach * reach) continue;
          blocked += 1 / Math.max(dist - along, 0.04);
        }
        const wide = sphere.radius > 0 ? Math.min(1, across(dir) / (2 * sphere.radius)) : 1;
        const cost = (blocked + 1) * (1 + (0.15 * Math.abs(dTheta + FRAME_TURN)) / FRAME_TURN + (0.5 * Math.abs(dPhi)) / 0.15) * (1 + 3 * (1 - wide));
        if (!best || cost < best.cost) best = { cost, theta, phi };
      }
    }
    return best;
  }

  /** Back to the visitor's own camera (after the hold, on Clear or a new question). */
  unframe(dur = FRAME_SECONDS) {
    const c = this.cam;
    c.framed = null;
    c.focused = false;
    if (!c.home) {
      c.sphere = null;
      return;
    }
    const home = c.home;
    this.glideTo(home, dur, () => {
      if (this.cam.home !== home) return;
      this.cam.home = null;
      this.cam.sphere = null;
      clearTimeout(this.resumeTimer);
      this.resumeTimer = setTimeout(() => (this.controls.autoRotate = !this.reduced), 8000);
    });
  }

  /** Hover or tap on a citation: the memory pulses and the camera glides gently towards it. */
  focusMemory(id) {
    this.pulse([id]);
    if (this.reduced) return;
    const w = this.worldOf(id);
    if (!w) return;
    this.takeCamera();
    const framed = this.cam.framed;
    const base = framed || this.cam.home;
    const target = new THREE.Vector3().fromArray(base.target).lerp(w, framed ? 0.3 : 0.4);
    this.cam.focused = true;
    this.glideTo({ target: target.toArray(), radius: base.radius * (framed ? 0.94 : 0.86), theta: base.theta, phi: base.phi }, GLIDE_SECONDS);
  }

  /** The camera glides back from a citation: to the framed recall, or the visitor's camera. */
  unfocus() {
    if (!this.cam.focused) return;
    this.cam.focused = false;
    if (this.cam.framed) this.glideTo(this.cam.framed, GLIDE_SECONDS);
    else this.unframe(GLIDE_SECONDS);
  }

  /** Point sizes and the fade of points in front of a framed recall, from where the camera is:
   *  points grow less than they would as the camera comes closer than its usual distance, and
   *  once it is in among the points, those between it and the hits fade. */
  updateDepthCues() {
    const u = this.material.uniforms;
    const d = this.camera.position.distanceTo(this.controls.target);
    const zoom = this.fitDist / Math.max(d, 1e-3);
    u.uSizeK.value = zoom > 1 ? Math.pow(Math.min(zoom, SIZE_ZOOM), SIZE_GROW) / zoom : 1;
    // (The visitor can zoom out of a deep frame, but not nearer than they could before.)
    if (this.controls.minDistance < 0.3 && !this.cam.home) this.controls.minDistance = Math.min(0.3, Math.max(this.controls.minDistance, d));
    const s = this.cam.sphere;
    if (!s || !this.mine) {
      u.uNear.value.set(0, 0);
      return;
    }
    const dc = this.camera.position.distanceTo(new THREE.Vector3().fromArray(s.center));
    const front = dc - s.radius;
    const amount = 1 - ease((dc - 0.8) / 0.9);
    if (amount <= 0 || front <= 0.02) u.uNear.value.set(0, 0);
    else u.uNear.value.set(front * 0.45 * amount, front * 0.95 * amount);
  }

  /** Badges sit beside their memory, out from the constellation's centre, clear of its lines,
   *  its memories and each other, with a short tick to the memory; they stay where they are
   *  while that stays clear, and turn smoothly to a new side when it doesn't. */
  layoutBadges(t) {
    if (!this.badges.size) {
      this.badgeLayout = null;
      return;
    }
    const W = this.container.clientWidth || window.innerWidth;
    const H = this.container.clientHeight || window.innerHeight;
    const v = new THREE.Vector3();
    const screen = (x, y, z) => {
      v.set(x, y, z).project(this.camera);
      return v.z < -1 || v.z > 1 ? null : [((v.x + 1) / 2) * W, ((1 - v.y) / 2) * H];
    };
    const c = this.con;
    const k = this.material.uniforms.uPullK.value;
    const dots = [];
    if (c) {
      for (const n of c.nodes) {
        const p = screen(n.base[0] + n.pull[0] * k - 0.5, n.base[1] + n.pull[1] * k - 0.5, n.base[2] + n.pull[2] * k - 0.5);
        if (p) dots.push(p);
      }
    }
    const segments = [];
    for (const sg of this.drawnSegments) {
      const a = screen(sg[0] - 0.5, sg[1] - 0.5, sg[2] - 0.5);
      const b = a && screen(sg[3] - 0.5, sg[4] - 0.5, sg[5] - 0.5);
      if (a && b) segments.push([a[0], a[1], b[0], b[1]]);
    }
    const centre = dots.length > 1 ? { x: dots.reduce((s, p) => s + p[0], 0) / dots.length, y: dots.reduce((s, p) => s + p[1], 0) / dots.length } : null;
    const items = [];
    const shown = [];
    // While the camera glides in to frame the recall the badges wait (they would swing round as
    // the view turns); they pop in once it has arrived.
    const arriving = this.framingLeft() > 0;
    for (const [, b] of [...this.badges.entries()].sort((x, y) => x[0] - y[0])) {
      const w = this.worldOf(b.id);
      const p = w && screen(w.x, w.y, w.z);
      if (arriving) {
        b.born = t;
        b.el.setAttribute('opacity', '0');
        continue;
      }
      if (!p) {
        b.el.setAttribute('opacity', '0');
        continue;
      }
      items.push({ x: p[0], y: p[1], w: b.w, h: b.h, prev: b.angle });
      shown.push(b);
    }
    const f = this.frameRect || { left: 0, top: 0, width: W, height: H };
    const bounds = { l: f.left + 4, t: f.top + 4, r: f.left + f.width - 4, b: f.top + f.height - 4 };
    const gap = this.mobile ? 11 : 13;
    const spots = placeBadges(items, { centre, segments, dots, bounds, gap, dotRadius: 7 });
    let crossing = 0;
    spots.forEach((s, j) => {
      const b = shown[j];
      const it = items[j];
      b.angle = s.angle;
      if (b.shown === null || this.reduced) b.shown = s.angle;
      else b.shown += Math.atan2(Math.sin(s.angle - b.shown), Math.cos(s.angle - b.shown)) * 0.22;
      const spot = badgeAt(it, b.shown, gap);
      const age = this.reduced ? 1 : Math.min(1, (t - b.born) / 0.35);
      const pop = age < 1 ? 1.18 * Math.sin((age * Math.PI) / 2) - 0.18 * age * age : 1;
      b.pill.setAttribute('transform', `translate(${spot.x.toFixed(1)} ${spot.y.toFixed(1)}) scale(${Math.max(0.01, pop).toFixed(3)})`);
      const ux = Math.cos(b.shown);
      const uy = Math.sin(b.shown);
      const r0 = 5;
      b.tick.setAttribute('x1', (it.x + ux * r0).toFixed(1));
      b.tick.setAttribute('y1', (it.y + uy * r0).toFixed(1));
      b.tick.setAttribute('x2', (it.x + ux * gap).toFixed(1));
      b.tick.setAttribute('y2', (it.y + uy * gap).toFixed(1));
      b.el.setAttribute('opacity', Math.min(1, age * 1.5).toFixed(2));
      if (!s.clear) crossing++;
    });
    this.badgeLayout = { overlaps: crossing, badges: spots.length };
  }

  animateRecall(t) {
    for (const [id, l] of this.lit) if (l.to === 0 && t - l.t0 > LIT_SECONDS) this.lit.delete(id);
    if (this.queue?.length) {
      const due = this.queue.filter((q) => q.at <= t);
      if (due.length) {
        this.queue = this.queue.filter((q) => q.at > t);
        for (const q of due) q.fn();
      }
    }
    for (const f of this.flights) {
      if (!f.arrived) {
        const p = this.probeAt(f, t);
        f.sprite.position.copy(p);
        const s = 0.085 + 0.02 * Math.sin(t * 14);
        f.sprite.scale.set(s, s, 1);
        f.points.push(p);
        if (f.points.length > 40) f.points.shift();
        if (!f.searching && t - f.t0 >= f.dur) {
          f.arrived = true;
          f.gone = t;
          f.onArrive?.();
        }
      } else {
        const k = Math.min(1, (t - f.gone) / 0.5);
        f.sprite.material.opacity = 1 - k;
        f.sprite.scale.setScalar(0.1 * (1 + k));
        f.points.splice(0, 3);
      }
      const n = f.points.length;
      f.ghosts.forEach((g, j) => {
        const p = f.points[n - 1 - (j + 1) * 3];
        if (!p) {
          g.material.opacity = 0;
          return;
        }
        g.position.copy(p);
        g.material.opacity = 0.55 * Math.pow(1 - j / f.ghosts.length, 1.6);
        g.scale.setScalar(0.07 * (1 - j / (f.ghosts.length + 4)));
      });
    }
    const doneFlights = this.flights.filter((f) => f.arrived && t - f.gone > 0.6);
    for (const f of doneFlights) {
      this.scene.remove(f.sprite, ...f.ghosts);
      f.sprite.material.dispose();
      for (const g of f.ghosts) g.material.dispose();
    }
    if (doneFlights.length) this.flights = this.flights.filter((f) => !doneFlights.includes(f));

    for (const r of this.ripples) {
      const k = Math.min(1, (t - r.t0) / RIPPLE_SECONDS);
      const e = 1 - Math.pow(1 - k, 3);
      const radius = 0.015 + r.size * e;
      r.shell.scale.setScalar(radius);
      r.shell.material.uniforms.uOpacity.value = 0.9 * Math.pow(1 - k, 1.4);
      r.ring.scale.setScalar(radius * 2.15);
      r.ring.material.opacity = 0.8 * Math.pow(1 - k, 1.2);
    }
    const doneRipples = this.ripples.filter((r) => t - r.t0 >= RIPPLE_SECONDS);
    for (const r of doneRipples) {
      this.scene.remove(r.shell, r.ring);
      r.shell.material.dispose();
      r.ring.material.dispose();
    }
    if (doneRipples.length) this.ripples = this.ripples.filter((r) => !doneRipples.includes(r));

    const sz = this.mobile ? 0.075 : 0.095;
    for (const s of this.sweeps) {
      const w = this.worldOf(s.id);
      if (w) s.sprite.position.copy(w);
      const k = (t - s.t0) / SWEEP_SECONDS;
      s.sprite.material.rotation = -k * Math.PI * 2.2;
      const grow = 1.35 - 0.35 * ease(Math.min(1, k));
      s.sprite.scale.set(sz * grow, sz * grow, 1);
      if (k >= 1 && !s.tinted) {
        s.tinted = true;
        s.sprite.material.color.set(s.ok ? 0x5ef0b0 : 0xffb27a);
        if (s.ok) this.pulse([s.id]);
      }
      s.sprite.material.opacity = k < 1 ? 1 : Math.max(0, 1 - (k - 1) * 1.6);
    }
    const doneSweeps = this.sweeps.filter((s) => (t - s.t0) / SWEEP_SECONDS > 1.7);
    for (const s of doneSweeps) {
      this.scene.remove(s.sprite);
      s.sprite.material.dispose();
    }
    if (doneSweeps.length) this.sweeps = this.sweeps.filter((s) => !doneSweeps.includes(s));
  }
}
