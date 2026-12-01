#!/usr/bin/env bash
# Re-run of the research-dev part of verify-default.sh: TZ='XXX+24' made chrono panic in `sage
# remember` ("No such local time"), so the notes were missing. 'XXX+23' gives the local date
# 2026-11-30 until 17:00 CST and chrono accepts it.
set -uo pipefail
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
BIN=/tmp/sage-r5c-eval/bin/sage-cli-default
RES=/tmp/sage-r5c-eval/res-default
L=/tmp/sage-r5c-eval/logs/verify-default.txt
[[ "$(TZ='XXX+23' date +%F)" == 2026-11-30 ]] || { echo "XXX+23 no longer gives 2026-11-30" >> $L; exit 3; }
for arm in A0:eval/research/corrections-off.toml CORR5:eval/research/corrections-on.toml default:; do
  name=rd-${arm%%:*}; cfg=${arm#*:}
  echo "== $name (rerun) $(date -Iseconds) TZ=XXX+23 uptime: $(uptime)" >> $L
  args=(--split-dir eval/research/dev --sage-bin $BIN --no-model-cache --out $RES/$name.json)
  [[ -n "$cfg" ]] && args+=(--config "$cfg")
  TZ='XXX+23' python3 eval/research/run_research_eval.py "${args[@]}" > $RES/$name.stdout 2>> $L
  echo "rc=$? end $(date -Iseconds)" >> $L
done
echo "verify-rd done $(date -Iseconds)" >> $L
