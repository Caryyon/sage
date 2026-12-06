#!/usr/bin/env bash
# run.sh NAME HARNESS ARGS...  (HARNESS: dev2 | rd | v7) -- one harness run of the combined build
# (v0.8/corrections merge), uptime before and after. Real local date; no TZ pinning (the note fix
# takes note dates out of everything search and corrections read).
set -uo pipefail
name="$1"; shift
h="$1"; shift
WT=/home/cwolff/Code/sage-r4-wt/v08
BIN=${BIN:-/tmp/sage-r5i-eval/bin/sage-cli}
RES=/tmp/sage-r5i-eval/res
LOG=/tmp/sage-r5i-eval/logs/$name.log
S=/tmp/sage-r5i-eval/scripts
cd "$WT"
unset TZ
{
  echo "== $name  $(date -Iseconds)  (TZ=${TZ:-unset}; local date $(date +%F))"
  echo "binary sha256: $(sha256sum $BIN | cut -c1-64)"
  echo "uptime before: $(uptime)"
  echo "gpu before: $(nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader 2>/dev/null)"
} > "$LOG"
case "$h" in
  dev2) cmd=(python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin "$BIN"
             --sandbox-prefix sage-r5i-eval2- --no-model-cache --out "$RES/$name.json" "$@") ;;
  rd)   cmd=(python3 "$S/harness.py" research --split-dir eval/research/dev --sage-bin "$BIN"
             --no-model-cache --out "$RES/$name.json" "$@") ;;
  v7)   cmd=(python3 "$S/harness.py" v07 --split-dir eval/dev --sage-bin "$BIN"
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
