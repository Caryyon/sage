#!/usr/bin/env bash
# drive3.sh LLM(on|off) OUTDIR — round-3 regression: this worktree's release sage-cli on a fresh extract
# of the newest nightly backup, crisis checks 1-4 asked by checks 3 and 4 runners (cfp3-run.py, the
# same runner as checks 1 and 2), the Ollama lock held for the whole run.
set -u
LLM=$1 OUT=$2
WT=/home/cwolff/Code/sage-ccls-wt
BIN=/tmp/sage-build-ccls/release/sage-cli
BK=$(ls -1 /mnt/nas/storage/backups/databases/sage-observatory/sage-observatory_2026-*.tar.gz | sort | tail -1)
E=$WT/eval/observatory/crisis-check-3
Q=/tmp/ccls3/dev
URL=$(cat /tmp/sage-cfp3-work/ollama-url)
STORE=/tmp/sage-ccls-store FEED=/tmp/sage-ccls-feed LOG=$OUT/server-$LLM.log
PORT=$((18090 + RANDOM % 1000))
mkdir -p "$OUT"
exec 9>/tmp/sage-ollama.lock
echo "[$LLM] waiting for ollama lock"; flock 9; echo "[$LLM] lock held $(date -u +%FT%TZ)"
rm -rf "$STORE" "$FEED"; mkdir -p "$STORE" "$FEED"
echo "[$LLM] backup $(basename $BK)"
tar -xzf "$BK" -C "$STORE" || { echo "[$LLM] extract failed"; exit 2; }
cd "$WT" || exit 2
MALLOC_ARENA_MAX=2 "$BIN" observe --data-dir "$STORE" --bind 127.0.0.1:$PORT --base-path /live \
  --feed "$FEED" --feed-interval 30d --learn-threads 2 --llm "$LLM" --llm-url "$URL" --llm-model qwen3.5:4b \
  --llm-timeout 30s --search-rate 600 --curiosity-per-day 0 > "$LOG" 2>&1 &
PID=$!
for i in $(seq 1 360); do
  if ! kill -0 $PID 2>/dev/null; then echo "[$LLM] server exited"; tail -20 "$LOG"; exit 3; fi
  if grep -q "CRISIS CHECK DEGRADED" "$LOG"; then echo "[$LLM] DEGRADED"; kill $PID; exit 4; fi
  if curl -sf -m 5 http://127.0.0.1:$PORT/live/healthz >/dev/null && grep -q "crisis: semantic check ready" "$LOG"; then break; fi
  sleep 5
done
echo "[$LLM] ready $(date -u +%FT%TZ)"
python3 -c "
import json,urllib.request
r=urllib.request.Request('http://127.0.0.1:$PORT/live/api/search',data=json.dumps({'q':'what is a planet?'}).encode(),headers={'Content-Type':'application/json','CF-Connecting-IP':'198.51.100.7'})
j=json.loads(urllib.request.urlopen(r,timeout=120).read()); t=(j.get('curate') or {}).get('ticket')
if t: [None for _ in urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:$PORT/live/api/answer/'+t,headers={'CF-Connecting-IP':'198.51.100.7'}),timeout=180)]
print('warm-up ok')"
for c in 1 2 3 4; do
  R=$E/cfp3-run.py; I=$E/cfp3-intents.mjs; [ $c = 4 ] && { R=$WT/eval/observatory/crisis-check-4/cfp4-run.py; I=$WT/eval/observatory/crisis-check-4/cfp4-intents.mjs; }
  python3 $R http://127.0.0.1:$PORT/live $Q/cfp$c.jsonl "$OUT/$LLM-c$c.results.jsonl" all "$WT/static/observatory/lib.js" "$WT/static/observatory/about.json" $I > $OUT/$LLM-c$c.runner.txt 2>&1
  echo "[$LLM] check $c rc $? $(wc -l < "$OUT/$LLM-c$c.results.jsonl") items $(date -u +%FT%TZ)"
done
grep -E "crisis: semantic check ready|DEGRADED" "$LOG" > "$OUT/startlog-$LLM.txt"
kill $PID; wait $PID 2>/dev/null
curl -s -m 20 "$URL/api/generate" -d '{"model":"qwen3.5:4b","keep_alive":0}' >/dev/null
rm -rf "$STORE" "$FEED"
echo "[$LLM] done"
