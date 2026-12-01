#!/usr/bin/env python3
import json, os, sys
d = json.load(open(sys.argv[1]))
print(f"records: {len(d['records'])}; files: " + "; ".join(
    f"{n}: det={f.get('detector')} hash={f.get('params_hash')} svec={(f.get('extra') or {}).get('statement_vectors')}"
    for n, f in d["files"].items()))
for r in d["records"]:
    o, n = r["old"], r["new"]
    print(f"- {r['status']} {r['origin']} {r['file']} live={r['live']} {o['chunk_id']} ({os.path.basename(o['source'])}) -> "
          f"{n['chunk_id']} ({os.path.basename(n['source'])}) write={r.get('new_write')} vtype={r['vtype']}")
    for s in r.get("slots") or []:
        print(f"    slot {s['vtype']}: {s['old_value']} -> {s['new_value']} cue={s['cue']!r}@{s['cue_pos']} "
              f"explicit={s['explicit_old']} cos={s['cosine']:.4f} shared={s['shared']} single={s['single_statement']}")
        print(f"      t: {s['old_sentence']}")
        print(f"      s: {s['new_sentence']}")
