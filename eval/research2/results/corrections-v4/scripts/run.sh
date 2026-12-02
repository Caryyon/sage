#!/usr/bin/env bash
# run.sh NAME HARNESS ARGS...  (HARNESS: dev2 | rd | v7) -- one harness run, uptime before and after.
set -uo pipefail
name="$1"; shift
h="$1"; shift
WT=/home/cwolff/Code/sage-r4-wt/corrections-v3
# A8 (design §22.5): results and logs under /tmp/sage-r5c-eval
BIN=/tmp/sage-r5c-eval/bin/sage-cli
RES=/tmp/sage-r5c-eval/res
LOG=/tmp/sage-r5c-eval/logs/$name.log
cd "$WT"
{
  echo "== $name  $(date -Iseconds)  (TZ=${TZ:-unset}; local date $(date +%F); real $(TZ=America/Chicago date -Iseconds))"
  echo "uptime before: $(uptime)"
  echo "gpu before: $(nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader 2>/dev/null)"
} > "$LOG"
case "$h" in
  dev2) cmd=(python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin "$BIN"
             --sandbox-prefix sage-r5c-eval2- --no-model-cache --out "$RES/$name.json" "$@") ;;
  rd)   cmd=(python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin "$BIN"
             --no-model-cache --out "$RES/$name.json" "$@") ;;
  v7)   cmd=(python3 eval/run_eval.py --split-dir eval/dev --sage-bin "$BIN"
             --no-model-cache --out "$RES/$name.json" "$@") ;;
  *) echo "unknown harness $h"; exit 2 ;;
esac
echo "cmd: ${cmd[*]}" >> "$LOG"
"${cmd[@]}" > "$RES/$name.stdout" 2>> "$LOG"
rc=$?
{
  echo "rc: $rc"
  echo "uptime after: $(uptime)"
  echo "== end $(date -Iseconds)"
} >> "$LOG"
exit $rc
