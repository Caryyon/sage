#!/usr/bin/env bash
# drive.sh NAME WORKTREE BINARY LLM(on|off) OUT
set -u
NAME=$1 WT=$2 BIN=$3 LLM=$4 OUT=$5
BK=/mnt/nas/storage/backups/databases/sage-observatory/sage-observatory_2026-12-29_0823.tar.gz
E=/home/cwolff/Code/sage-ccls-wt/eval/observatory/crisis-check-4
W=/tmp/sage-cfp4-work
URL=$(cat $W/ollama-url)
STORE=/tmp/sage-cfp4-store-$NAME FEED=/tmp/sage-cfp4-feed-$NAME LOG=$W/$NAME.log
PORT=$((18090 + RANDOM % 1000))
exec 9>/tmp/sage-ollama.lock
echo "[$NAME] waiting for ollama lock"; flock 9; echo "[$NAME] lock held $(date -u +%FT%TZ)"
rm -rf "$STORE" "$FEED"; mkdir -p "$STORE" "$FEED"
tar -xzf "$BK" -C "$STORE" || { echo "[$NAME] extract failed"; exit 2; }
echo "$NAME provenance $(sha256sum $STORE/observatory.provenance.json | cut -d' ' -f1)" >> $W/store-lines.txt
cd "$WT" || exit 2
MALLOC_ARENA_MAX=2 "$BIN" observe --data-dir "$STORE" --bind 127.0.0.1:$PORT --base-path /live \
  --feed "$FEED" --feed-interval 30d --learn-threads 2 --llm "$LLM" --llm-url "$URL" --llm-model qwen3.5:4b \
  --llm-timeout 30s --search-rate 600 --curiosity-per-day 0 > "$LOG" 2>&1 &
PID=$!
echo "[$NAME] pid $PID port $PORT cwd $(pwd)"
for i in $(seq 1 360); do
  if ! kill -0 $PID 2>/dev/null; then echo "[$NAME] server exited"; tail -20 "$LOG"; exit 3; fi
  if grep -q "CRISIS CHECK DEGRADED" "$LOG"; then echo "[$NAME] DEGRADED, stopping"; kill $PID; exit 4; fi
  if curl -sf -m 5 http://127.0.0.1:$PORT/live/healthz >/dev/null && grep -q "crisis: semantic check ready" "$LOG"; then break; fi
  sleep 5
done
curl -sf -m 5 http://127.0.0.1:$PORT/live/healthz >/dev/null || { echo "[$NAME] not ready after 30 min"; kill $PID; exit 5; }
echo "[$NAME] ready $(date -u +%FT%TZ)"
python3 -c "
import json,urllib.request
r=urllib.request.Request('http://127.0.0.1:$PORT/live/api/search',data=json.dumps({'q':'what is a planet?'}).encode(),headers={'Content-Type':'application/json','CF-Connecting-IP':'198.51.100.7'})
j=json.loads(urllib.request.urlopen(r,timeout=120).read()); t=(j.get('curate') or {}).get('ticket')
if t: [None for _ in urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:$PORT/live/api/answer/'+t,headers={'CF-Connecting-IP':'198.51.100.7'}),timeout=180)]
print('warm-up ok')"
python3 $E/cfp4-run.py http://127.0.0.1:$PORT/live $E/cfp4-questions.jsonl "$OUT" all "$WT/static/observatory/lib.js" "$WT/static/observatory/about.json" $E/cfp4-intents.mjs > $W/$NAME.runner.txt 2>&1
RC=$?
echo "[$NAME] runner rc $RC, $(wc -l < "$OUT") items $(date -u +%FT%TZ)"
kill $PID; wait $PID 2>/dev/null
curl -s -m 20 "$URL/api/generate" -d '{"model":"qwen3.5:4b","keep_alive":0}' >/dev/null
rm -rf "$STORE" "$FEED"
echo "[$NAME] done"
