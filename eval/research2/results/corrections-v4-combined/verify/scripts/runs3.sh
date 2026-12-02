#!/usr/bin/env bash
# The frozen CORR8 binary (c988e13f, research/corrections-v3 at c9e9ec6) on DEV2, today (2026-12-01,
# the frozen DEV2 runs' date), to get the frozen lists with full chunk texts. Same driver.
set -uo pipefail
V=/tmp/sage-r5i-v; S=$V/scripts
source <(sed -n '/^V=/,/^}$/p' $S/runs.sh)
export BIN=$V/bin/sage-cli-frozen
V4=$WT/eval/research2/corrections-v4.toml
run fz-dev2-A0    dev2 "" --config "$OFF"
run fz-dev2-CORR8 dev2 "" --config "$V4" --reference "$RES/fz-dev2-A0.json"
echo "runs3 done $(date -Iseconds)"
