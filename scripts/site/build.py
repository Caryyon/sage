"""Fill generated SVG fragments and the shared header/footer into the site's pages (idempotent)."""
import math, random, re, sys, pathlib
root = pathlib.Path(sys.argv[1])
NAV = [("memory", "/memory/", "How it remembers"), ("docs", "/docs/", "Docs"), ("research", "/research/", "Research"),
       ("whitepaper", "/whitepaper/", "Whitepaper"), ("blog", "/blog/", "Notes")]
def head(cur):
    links = "".join(f'<a href="{h}"{" aria-current=\"page\"" if k == cur else ""}>{t}</a>' for k, h, t in NAV)
    return ('<a class="skip" href="#main">Skip to content</a>\n<header class="site-head"><div class="wrap">'
            '<a class="brand" href="/"><img src="/favicon.svg" alt="" width="26" height="26">SAGE</a>'
            f'<nav class="nav" aria-label="Main">{links}<a href="https://github.com/Caryyon/sage">GitHub</a></nav>'
            '<a class="live-link" href="/live/"><span class="dot" aria-hidden="true"></span>Live</a></div></header>')
FOOT = '''<footer class="site-foot"><div class="wrap"><div class="foot-grid">
<div><a class="brand" href="/"><img src="/favicon.svg" alt="" width="26" height="26">SAGE</a><p>A learning memory that runs on your machine. The people's AI: open source, local, and yours.</p></div>
<div><h2>SAGE</h2><ul><li><a href="/live/">Observatory (live)</a></li><li><a href="/memory/">How SAGE remembers</a></li><li><a href="/docs/">Docs</a></li></ul></div>
<div><h2>Research</h2><ul><li><a href="/research/">Research program</a></li><li><a href="/whitepaper/">Whitepaper</a></li><li><a href="/blog/">Notes and archive</a></li></ul></div>
<div><h2>Source</h2><ul><li><a href="https://github.com/Caryyon/sage">GitHub (MIT)</a></li><li><a href="https://github.com/Caryyon/sage/pull/65">v0.7, in review</a></li><li><a href="https://github.com/Caryyon/sage/pull/66">v0.8, in review</a></li></ul></div>
</div><p class="fine">The Observatory reads only public-domain and openly licensed texts; every passage links to its original and licence. Page content as of 3 December 2026.</p></div></footer>'''

rnd = random.Random(7)
def grid384():
    out = []
    for r in range(16):
        for c in range(24):
            v = math.sin(c * 0.9 + r * 1.7) * 0.6 + math.cos(c * 0.37 - r * 0.8) * 0.4 + rnd.uniform(-0.25, 0.25)
            v = max(-1, min(1, v))
            col = "#9fb2ff" if v >= 0 else "#f3b65a"
            op = 0.12 + 0.88 * abs(v)
            cls = ""
            if rnd.random() < 0.12: cls = f' class="s s{rnd.randint(1,3)}"'
            out.append(f'<rect{cls} x="{6 + c*9.5:.1f}" y="{18 + r*9.5:.1f}" width="8" height="8" rx="1.5" fill="{col}" fill-opacity="{op:.2f}"/>')
    return '<g class="shimmer">' + "".join(out) + "</g>"

def proj(x, y, z, cx=120, cy=100, s=50):
    return cx + (x - z) * s * 0.866, cy + (x + z) * s * 0.5 - y * s

def cube():
    V = [(x, y, z) for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)]
    edges = [(a, b) for i, a in enumerate(V) for b in V[i+1:] if sum(p != q for p, q in zip(a, b)) == 1]
    out = ['<g stroke="#9fb2ff" stroke-width=".9" fill="none">']
    for a, b in edges:
        back = (a[0] == -1 and b[0] == -1) or (a[2] == -1 and b[2] == -1) or (a[1] == -1 and b[1] == -1)
        (x1, y1), (x2, y2) = proj(*a), proj(*b)
        out.append(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke-opacity="{.18 if back else .4}"/>')
    out.append("</g><g>")
    clusters = [((-.5, .4, -.3), "#f3b65a"), ((.5, -.3, -.5), "#6fb6ff"), ((.3, .5, .5), "#6fe0a0"), ((-.4, -.5, .4), "#b49bff"), ((.6, .2, -.1), "#ff8f7a")]
    pts = []
    for (cx_, cy_, cz_), col in clusters:
        for _ in range(34):
            p = [max(-.95, min(.95, c + rnd.gauss(0, .22))) for c in (cx_, cy_, cz_)]
            pts.append((p, col))
    pts.sort(key=lambda t: t[0][0] + t[0][2])
    for (x, y, z), col in pts:
        px, py = proj(x, y, z)
        out.append(f'<circle cx="{px:.1f}" cy="{py:.1f}" r="{1.1 + (x + z + 2) * .35:.1f}" fill="{col}" fill-opacity=".7"/>')
    nx, ny = proj(-.45, .45, -.25)
    out.append(f'</g><g transform="translate({nx:.1f},{ny:.1f})"><circle class="ripple" r="5" fill="none" stroke="#f3b65a" stroke-width="1.2"/>'
               '<circle class="arrive" r="3.6" fill="#fff4dc" stroke="#f3b65a" stroke-width="1.4"/></g>')
    return "".join(out)

def heromatrix():
    out = []
    for r in range(8):
        for c in range(14):
            v = math.sin(c * 1.3 + r * 0.7) * math.cos(r * 1.1 - c * 0.4)
            col = "#9fb2ff" if v >= 0 else "#f3b65a"
            cls = ' class="s s%d"' % (1 + (r * 14 + c) % 3) if (r * 7 + c * 3) % 9 == 0 else ""
            out.append(f'<rect{cls} x="{318 + c*9.2:.1f}" y="{128 + r*9.2:.1f}" width="7.6" height="7.6" rx="1.4" fill="{col}" fill-opacity="{.2 + .8*abs(v):.2f}"/>')
    return '<g class="shimmer">' + "".join(out) + "</g>"

def tapematrix():
    out = []
    for r in range(6):
        for c in range(44):
            v = math.sin(c * .7 + r * 2.1) * math.cos(c * .23 - r)
            out.append(f'<rect x="{499 + c*9.4:.1f}" y="{46 + r*10.2:.1f}" width="8" height="8.4" rx="1.2" fill="#3a2600" fill-opacity="{.08 + .5*abs(v):.2f}"/>')
    return "".join(out)

def int8():
    W0, X0, Y0, H = 900, 70, 30, 200   # plot area: x 70..880, y 30..230 (score 0.3..0.9)
    def y(s): return Y0 + H - (s - 0.3) / 0.6 * H
    n = 40
    r = random.Random(11)
    exact = [0.35 + 0.35 * r.random() ** 2.2 for _ in range(n)]
    for i, v in zip((6, 17, 29, 33), (0.82, 0.78, 0.76, 0.72)): exact[i] = v
    err = [0.03 + 0.03 * r.random() for _ in range(n)]
    est = [e + r.uniform(-.6, .6) * w for e, w in zip(exact, err)]
    k = 3
    lows = sorted((e - w for e, w in zip(est, err)), reverse=True)
    thr = lows[k - 1]
    top = sorted(range(n), key=lambda i: -exact[i])[:k]
    out = []
    for s in (0.4, 0.5, 0.6, 0.7, 0.8, 0.9):
        out.append(f'<line x1="{X0}" x2="880" y1="{y(s):.1f}" y2="{y(s):.1f}" stroke="#9fb2ff" stroke-opacity=".08"/>')
        out.append(f'<text x="{X0-10}" y="{y(s)+4:.1f}" text-anchor="end" class="t-small">{s:.1f}</text>')
    out.append(f'<text x="18" y="{Y0 + H/2:.0f}" class="t-small" transform="rotate(-90 18 {Y0 + H/2:.0f})" text-anchor="middle">similarity</text>')
    step = (880 - X0 - 20) / (n - 1)
    resc = 0
    for i in range(n):
        x = X0 + 10 + i * step
        hi, lo = est[i] + err[i], est[i] - err[i]
        cand = hi >= thr
        resc += cand
        col, op = ("#9fb2ff", 1) if cand else ("#7a84aa", .45)
        out.append(f'<line x1="{x:.1f}" x2="{x:.1f}" y1="{y(hi):.1f}" y2="{y(lo):.1f}" stroke="{col}" stroke-opacity="{op}" stroke-width="{4 if cand else 3}" stroke-linecap="round"/>')
        if i in top:
            out.append(f'<path d="M{x:.1f} {y(exact[i])-7:.1f} l7 7 l-7 7 l-7 -7z" fill="#5ef0b0" stroke="#03050b" stroke-width="1.2" class="glowpulse"/>')
        elif cand:
            out.append(f'<circle cx="{x:.1f}" cy="{y(exact[i]):.1f}" r="3.2" fill="#e3e8fb"/>')
    out.append(f'<line x1="{X0}" x2="880" y1="{y(thr):.1f}" y2="{y(thr):.1f}" stroke="#ffb27a" stroke-width="1.6" stroke-dasharray="6 5"/>')
    out.append(f'<text x="{X0+8}" y="{y(thr)+17:.1f}" class="t-small t-warn">k-th best guaranteed score</text>')
    out.append(f'<line x1="{X0}" x2="880" y1="{Y0+H}" y2="{Y0+H}" stroke="#9fb2ff" stroke-opacity=".3"/>')
    out.append(f'<text x="{X0 + (880-X0)/2:.0f}" y="{Y0+H+22}" text-anchor="middle" class="t-small">memories (40 shown)</text>')
    ly = Y0 + H + 50
    out.append(f'<g transform="translate({X0},{ly})"><line x1="0" x2="0" y1="-8" y2="8" stroke="#9fb2ff" stroke-width="4" stroke-linecap="round"/><text x="12" y="5" class="t-small">could still make the top: rescored in f32 ({resc} of {n})</text>'
               f'<line x1="330" x2="330" y1="-8" y2="8" stroke="#7a84aa" stroke-opacity=".45" stroke-width="3" stroke-linecap="round"/><text x="342" y="5" class="t-small">ruled out by the int8 pass</text>'
               f'<path d="M560 -7 l7 7 l-7 7 l-7 -7z" fill="#5ef0b0"/><text x="574" y="5" class="t-small">the top {k}, exact</text></g>')
    return "".join(out)

FRAG = {"grid384": grid384, "cube": cube, "heromatrix": heromatrix, "tapematrix": tapematrix, "int8": int8}
for f in sorted(root.rglob("*.html")):
    if "observatory" in f.parts or "miniworld" in f.parts or "journals" in f.parts: continue
    s = f.read_text(); o = s
    s = re.sub(r'<!--@head:(\w+)-->(?:.*?<!--/@head-->)?', lambda m: f'<!--@head:{m[1]}-->{head(m[1])}<!--/@head-->', s, flags=re.S)
    s = re.sub(r'<!--@foot-->(?:.*?<!--/@foot-->)?', lambda m: f'<!--@foot-->{FOOT}<!--/@foot-->', s, flags=re.S)
    for k, fn in FRAG.items():
        s = re.sub(rf'<!--@{k}-->(?:.*?<!--/@{k}-->)?', lambda m, fn=fn, k=k: f'<!--@{k}-->{fn()}<!--/@{k}-->', s, flags=re.S)
    if s != o: f.write_text(s); print("built", f.relative_to(root))
