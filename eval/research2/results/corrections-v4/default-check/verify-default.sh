#!/usr/bin/env bash
# §22.7 rule 5: after corrections go on by default, the frozen check on the dev splits must still
# reproduce A0 and CORR5; the default (no config) must give CORR8's lists.
set -uo pipefail
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
BIN=/tmp/sage-r5c-eval/bin/sage-cli-default
RES=/tmp/sage-r5c-eval/res-default; mkdir -p $RES
L=/tmp/sage-r5c-eval/logs/verify-default.txt
pick_tz() { if [[ "$(TZ='XXX+20' date +%F)" == 2026-11-30 ]]; then echo 'XXX+20'; else echo 'XXX+24'; fi; }
run() {
  local name="$1" h="$2"; shift 2
  local tz=""; [[ "$h" != dev2 ]] && tz=$(pick_tz)
  echo "== $name $(date -Iseconds) TZ=${tz:-unset} uptime: $(uptime)" >> $L
  case "$h" in
    dev2) cmd=(python3 eval/research2/run_eval2.py --split-dir eval/research2/dev --sage-bin $BIN --sandbox-prefix sage-r5c-eval2- --no-model-cache --out $RES/$name.json "$@") ;;
    rd)   cmd=(python3 eval/research/run_research_eval.py --split-dir eval/research/dev --sage-bin $BIN --no-model-cache --out $RES/$name.json "$@") ;;
    v7)   cmd=(python3 eval/run_eval.py --split-dir eval/dev --sage-bin $BIN --no-model-cache --out $RES/$name.json "$@") ;;
  esac
  if [[ -n "$tz" ]]; then TZ="$tz" "${cmd[@]}" > $RES/$name.stdout 2>> $L; else "${cmd[@]}" > $RES/$name.stdout 2>> $L; fi
  echo "rc=$? end $(date -Iseconds)" >> $L
}
run rd-A0      rd --config eval/research/corrections-off.toml
run rd-CORR5   rd --config eval/research/corrections-on.toml
run rd-default rd
run v7-A0      v7 --config eval/research/corrections-off.toml
run v7-CORR5   v7 --config eval/research/corrections-on.toml
run v7-default v7
run dev2-A0      dev2 --config eval/research/corrections-off.toml
run dev2-CORR5   dev2 --config eval/research/corrections-on.toml
run dev2-default dev2
echo "verify done $(date -Iseconds)" >> $L
