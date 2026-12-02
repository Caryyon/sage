#!/usr/bin/env bash
# Verification runs of v0.8/corrections HEAD (binary built in /tmp/sage-build-r5i-v), one at a time.
# Each: the worktree's own harness (unchanged) with --keep-sandbox, then fullsearch.py on the kept
# sandbox (full JSON, store hashes before/after, dream --list).
set -uo pipefail
V=/tmp/sage-r5i-v; S=$V/scripts; BIN=$V/bin/sage-cli; RES=$V/res; LOG=$V/logs
WT=/home/cwolff/Code/sage-r4-wt/v08
OFF=$WT/eval/research/corrections-off.toml
cd "$WT"
run() {  # name harness tz args...
  local name="$1" h="$2" tz="$3"; shift 3
  local l=$LOG/$name.log
  { echo "== $name $(date -Iseconds) TZ=${tz:-unset} localdate=$( [[ -n $tz ]] && TZ=$tz date +%F || date +%F)";
    echo "bin $(sha256sum $BIN | cut -c1-64)"; echo "uptime $(uptime)"; } > "$l"
  local cmd
  case "$h" in
    dev2) cmd=(python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin "$BIN" --sandbox-prefix sage-r5i-v-e2- --no-model-cache --out "$RES/$name.json" --keep-sandbox "$@");;
    rd) cmd=(python3 "$S/harness.py" research --split-dir eval/research/dev --sage-bin "$BIN" --no-model-cache --out "$RES/$name.json" --keep-sandbox "$@");;
    v7) cmd=(python3 "$S/harness.py" v07 --split-dir eval/dev --sage-bin "$BIN" --no-model-cache --out "$RES/$name.json" --keep-sandbox "$@");;
  esac
  echo "cmd: ${cmd[*]}" >> "$l"
  if [[ -n "$tz" ]]; then TZ="$tz" "${cmd[@]}" > "$RES/$name.stdout" 2>> "$l"; else (unset TZ; "${cmd[@]}") > "$RES/$name.stdout" 2>> "$l"; fi
  echo "rc=$? $(date -Iseconds) uptime $(uptime)" >> "$l"
  local sb; sb=$(grep -o 'sandbox kept: [^ ]*' "$l" | awk '{print $3}')
  echo "sandbox $sb" >> "$l"
  local qp ks skip=()
  case "$h" in dev2) qp=eval/research2/dev/questions.jsonl; ks=5,10;; rd) qp=eval/research/dev/questions.jsonl; ks=5,10;; v7) qp=eval/dev/questions.jsonl; ks=5; skip=(--skip-cat book-detail);; esac
  if [[ -n "$tz" ]]; then TZ="$tz" python3 -I $S/fullsearch.py "$sb" "$qp" $ks "$RES/$name.full.json" "${skip[@]}" >> "$l" 2>&1; else (unset TZ; python3 -I $S/fullsearch.py "$sb" "$qp" $ks "$RES/$name.full.json" "${skip[@]}") >> "$l" 2>&1; fi
  echo "$(date -Iseconds) done $name" | tee -a "$l"
}
run dev2-A0    dev2 "" --config "$OFF"
run dev2-CORR8 dev2 "" --reference "$RES/dev2-A0.json"
run rd-A0      rd   "" --config "$OFF"
run rd-CORR8   rd   ""
run v7-A0      v7   "" --config "$OFF"
run v7-CORR8   v7   ""
# date independence (P fix 2): local date 2026-12-02
run dev2-CORR8-tz dev2 Pacific/Kiritimati --reference "$RES/dev2-A0.json"
run rd-CORR8-tz   rd   Pacific/Kiritimati
echo "all done $(date -Iseconds)"
