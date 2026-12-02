#!/usr/bin/env bash
# After runs.sh: detector v2 (CORR5) on DEV2 and research dev (reproduce R5's post-fix runs), and
# detector v3 (CORR6) on DEV2 (selectable and working). Same driver as runs.sh.
set -uo pipefail
while ! grep -q 'all done' /tmp/sage-r5i-v/logs/runs-all.txt; do sleep 20; done
V=/tmp/sage-r5i-v; S=$V/scripts
source <(sed -n '/^V=/,/^}$/p' $S/runs.sh)
ON=$WT/eval/research/corrections-on.toml; V3=$WT/eval/research2/corrections-v3.toml
run dev2-CORR5 dev2 "" --config "$ON" --reference "$RES/dev2-A0.json"
run rd-CORR5   rd   "" --config "$ON"
run dev2-CORR6 dev2 "" --config "$V3" --reference "$RES/dev2-A0.json"
echo "runs2 done $(date -Iseconds)"
