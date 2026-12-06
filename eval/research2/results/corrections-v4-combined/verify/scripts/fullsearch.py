#!/usr/bin/env python3
"""Independent search pass over a kept sandbox: 'sage search Q --json -n K' for every question,
storing the CLI's full JSON (full chunk texts). Also 'sage dream --list --json' (read-only) and
the sha256 of every top-level store file before and after, to show nothing was written.
usage: fullsearch.py SANDBOX QUESTIONS.jsonl KS OUT.json [--skip-cat book-detail]"""
import hashlib, json, os, subprocess, sys
sys.dont_write_bytecode = True
BIN = os.environ.get("BIN", "/tmp/sage-r5i-v/bin/sage-cli")
sb, qpath, ks, out = sys.argv[1], sys.argv[2], [int(x) for x in sys.argv[3].split(",")], sys.argv[4]
skip = set(sys.argv[sys.argv.index("--skip-cat") + 1].split(",")) if "--skip-cat" in sys.argv else set()
sb = os.path.realpath(sb)
assert sb.startswith("/tmp/sage-r5i-v-"), sb
assert not sb.startswith(os.path.realpath(os.path.expanduser("~/.sage")))
env = {"PATH": "/usr/bin:/bin", "HOME": sb, "SAGE_HOME": sb, "XDG_CONFIG_HOME": f"{sb}/.config",
       "XDG_DATA_HOME": f"{sb}/.local/share", "XDG_CACHE_HOME": f"{sb}/.cache", "HF_HOME": f"{sb}/.cache/huggingface",
       "NO_COLOR": "1"}
if os.environ.get("TZ"):
    env["TZ"] = os.environ["TZ"]
def hashes():
    h = {}
    for n in sorted(os.listdir(sb)):
        p = os.path.join(sb, n)
        if os.path.isfile(p) and not os.path.islink(p) and not n.endswith(".lock"):
            h[n] = hashlib.sha256(open(p, "rb").read()).hexdigest()
    return h
def js(stdout):
    i = stdout.find("{")
    return json.loads(stdout[i:]) if i >= 0 else None
before = hashes()
qs = [json.loads(l) for l in open(qpath) if l.strip()]
res = {"sandbox": sb, "bin_sha256": hashlib.sha256(open(BIN, "rb").read()).hexdigest(), "tz": env.get("TZ"),
       "config": open(f"{sb}/config.toml").read() if os.path.exists(f"{sb}/config.toml") else None, "searches": {}}
for q in qs:
    if q["category"] in skip:
        continue
    for k in ks:
        p = subprocess.run([BIN, "search", q["question"], "--json", "-n", str(k)], env=env, cwd=sb,
                           capture_output=True, text=True, timeout=600)
        d = js(p.stdout) if p.returncode == 0 else None
        res["searches"][f"{q['id']}@{k}"] = {"rc": p.returncode, "out": d, "stderr": p.stderr[-500:]}
p = subprocess.run([BIN, "dream", "--list", "--json"], env=env, cwd=sb, capture_output=True, text=True, timeout=600)
res["dream_list"] = js(p.stdout) if p.returncode == 0 else {"rc": p.returncode, "stderr": p.stderr[-800:]}
p = subprocess.run([BIN, "status", "--json"], env=env, cwd=sb, capture_output=True, text=True, timeout=600)
res["status"] = js(p.stdout) if p.returncode == 0 else {"rc": p.returncode}
after = hashes()
res["store_before"], res["store_after"] = before, after
res["store_unchanged"] = before == after
json.dump(res, open(out, "w"), indent=1, ensure_ascii=False)
print(f"{out}: {len(res['searches'])} searches; store unchanged: {before == after}; errors: "
      f"{[k for k, v in res['searches'].items() if v['rc'] != 0]}")
