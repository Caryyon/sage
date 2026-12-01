#!/usr/bin/env python3
"""Amendment A9 §A9.2, an LLMQ2 probe: `sage search --cube --cube-arm llmq --cube-prompts SET` on chosen
research-dev or v0.7 dev questions, in a copy of the kept A0 sandbox (K = 5, the date pin), recording the decision,
q2, the reply, the logits tried and whether the insertion is a false insert. Dev only.
usage: a9_llmq_probe.py NAME CONFIG SET GATE QIDS(comma|all) [rd|v7]"""
import json, os, shutil, subprocess, sys, time
sys.path.insert(0, '/home/cwolff/Code/sage-r4-wt/llm-dream/eval/research2')
sys.path.insert(0, '/home/cwolff/Code/sage-r4-wt/llm-dream/eval/research')
sys.path.insert(0, '/home/cwolff/Code/sage-r4-wt/llm-dream/eval')
from run_eval2 import llm_device_snapshot
import cube_a3 as A
name, cfg, pset, gate, qids = sys.argv[1:6]
split = sys.argv[6] if len(sys.argv) > 6 else 'rd'
E = '/tmp/sage-r5d-eval'
SRC = '/tmp/sage-r5d-rd-fact4pxb' if split == 'rd' else '/tmp/sage-r5d-v7-the645p8'
S = f'/tmp/sage-r5d-probe-{name}'
shutil.rmtree(S, ignore_errors=True); os.makedirs(S); os.symlink(S, S + '/.sage')
shutil.copy(SRC + '/knowledge.bin', S); shutil.copy(cfg, S + '/config.toml')
qs = [json.loads(l) for l in open('/home/cwolff/Code/sage-r4-wt/llm-dream/eval/' + ('research/dev' if split == 'rd' else 'dev') + '/questions.jsonl') if l.strip()]
if split == 'v7':
    v7ids = {q['id'] for q in json.load(open(E + '/res/v7-A0.json'))['questions']}
    qs = [q for q in qs if q['id'] in v7ids]
if qids != 'all':
    want = qids.split(','); qs = [q for q in qs if q['id'] in want]
gold = json.load(open(E + '/refs/cube-R3-gold-' + split + '.json'))
env = {k: v for k, v in os.environ.items() if not k.startswith('SAGE_')}
env.update(HOME=S, SAGE_HOME=S, LD_PRELOAD=E + '/bin/shift_clock.so', SHIFT_SECONDS='0')
out = open(f'{E}/res/{name}.jsonl', 'w')
out.write(json.dumps({'probe': name, 'config': cfg, 'set': pset, 'gate': gate, 'before': llm_device_snapshot('http://localhost:11434')}) + '\n')
from collections import Counter
cnt = Counter(); t0 = time.time()
for q in qs:
    p = subprocess.run([E + '/bin/sage-cli', 'search', q['question'], '--json', '-n', '5', '--cube', '--cube-arm', 'llmq',
                        '--cube-gate', gate, '--cube-prompts', pset], env=env, cwd=S, capture_output=True, text=True)
    d = json.loads(p.stdout)
    lq = d['cube'].get('llmq') or {}
    tg = A.role_ids(gold, q['id'], 'target'); g = A.gold_ids(gold, q['id'], v7=(split == 'v7'))
    ins = [h['chunk_id'] for h in d['hits'] if (h.get('via') or {}).get('kind') == 'llmq']
    r = {'id': q['id'], 'category': q.get('category'), 'answerable': q.get('answerable'), 'question': q['question'], 'decision': lq.get('decision'), 'q2': lq.get('q2'),
         'reply': (lq.get('call') or {}).get('reply'), 'ms': (lq.get('call') or {}).get('ms'),
         'target_in_cands': [c['q2_rank'] for c in lq.get('candidates') or [] if c['chunk_id'] in tg],
         'inserted': ins, 'tried': lq.get('tried'), 'l_ref': lq.get('l_ref'), 'fields': (lq.get('call') or {}).get('fields'), 'inserted_gold': [i for i in ins if i in g], 'false_insert': bool(ins) and not any(i in g for i in ins)}
    cnt[r['decision']] += 1
    out.write(json.dumps(r, ensure_ascii=False) + '\n'); out.flush()
    print(f"{q['id']:8} {r['decision']:12} q2={r['q2']!r:50.50} tgt={r['target_in_cands']} ins={ins} fi={r['false_insert']}")
out.write(json.dumps({'counts': dict(cnt), 'seconds': round(time.time() - t0, 1), 'after': llm_device_snapshot('http://localhost:11434')}) + '\n')
print(dict(cnt), round(time.time() - t0, 1), 's')
