#!/usr/bin/env bash
# A8 dev runs, part 1: research dev and v0.7 dev with the note date of their frozen references
# (local date 2026-11-30), one at a time.
set -uo pipefail
S=/tmp/sage-r5c-eval/scripts
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
pick_tz() {
  if [[ "$(TZ='XXX+20' date +%F)" == 2026-11-30 ]]; then echo 'XXX+20'; else echo 'XXX+24'; fi
}
r() { local tz; tz=$(pick_tz); echo "$(date -Iseconds) start $1 TZ=$tz"; TZ="$tz" "$S/run.sh" "$@"; echo "$(date -Iseconds) end $1 rc=$?"; }
r rd-A0    rd --config eval/research/corrections-off.toml
r rd-CORR5 rd --config eval/research/corrections-on.toml --keep-sandbox
r rd-CORR6 rd --config eval/research2/corrections-v3.toml --keep-sandbox
r rd-CORR8 rd --config eval/research2/corrections-v4.toml --keep-sandbox
r v7-A0    v7 --config eval/research/corrections-off.toml
r v7-CORR5 v7 --config eval/research/corrections-on.toml
r v7-CORR8 v7 --config eval/research2/corrections-v4.toml --keep-sandbox
echo "phase1 done $(date -Iseconds)"
