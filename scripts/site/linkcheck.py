"""Check every internal link and asset reference in the static site resolves (files and #anchors)."""
import re, sys, pathlib, html
root = pathlib.Path(sys.argv[1]); bad = []; n = 0
EXTERNAL_OK = ("/live/", "/live")   # served by `sage observe`, not by the landing image
skip_dirs = {"observatory", "miniworld", "journals"}
pages = [p for p in root.rglob("*.html") if not (set(p.relative_to(root).parts) & skip_dirs)]
ids = {}
for p in pages:
    ids[p] = set(re.findall(r'\bid="([^"]+)"', p.read_text()))
def resolve(page, url):
    path, _, frag = url.partition("#")
    if path == "": target = page
    elif path.startswith("/"): target = root / path.lstrip("/")
    else: target = page.parent / path
    if target.is_dir() or path.endswith("/"): target = target / "index.html"
    return target, frag
for p in pages:
    s = p.read_text()
    for url in re.findall(r'(?:href|src|srcset)="([^"]+)"', s):
        url = html.unescape(url)
        if re.match(r'^(https?:|mailto:|data:|\{\{)', url) or url in EXTERNAL_OK or url.startswith("/live/"): continue
        n += 1
        t, frag = resolve(p, url)
        if not t.exists(): bad.append(f"{p.relative_to(root)} -> {url} (missing file)"); continue
        if frag and t.suffix == ".html":
            tid = ids.get(t) or set(re.findall(r'\bid="([^"]+)"', t.read_text()))
            if frag not in tid: bad.append(f"{p.relative_to(root)} -> {url} (missing #{frag})")
print(f"checked {n} internal links in {len(pages)} pages; {len(bad)} broken")
for b in bad: print("  BROKEN", b)
