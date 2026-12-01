#!/usr/bin/env bash
# A8 dev runs, part 2: DEV2 with the real date (2026-12-01 local), in §22.5's order, one at a time.
set -uo pipefail
S=/tmp/sage-r5c-eval/scripts
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
unset TZ
if [[ "$(date +%F)" != 2026-12-01 ]]; then echo "local date is not 2026-12-01: stop"; exit 3; fi
R=/tmp/sage-r5c-eval/res/dev2-A0-r1.json
r() { echo "$(date -Iseconds) start $1"; "$S/run.sh" "$@"; echo "$(date -Iseconds) end $1 rc=$?"; }
r dev2-A0-r1    dev2 --config eval/research/corrections-off.toml
r dev2-CORR8-r1 dev2 --config eval/research2/corrections-v4.toml --reference $R --keep-sandbox
r dev2-CORR5    dev2 --config eval/research/corrections-on.toml  --reference $R --keep-sandbox
r dev2-CORR6    dev2 --config eval/research2/corrections-v3.toml --reference $R --keep-sandbox
r dev2-CORR8-r2 dev2 --config eval/research2/corrections-v4.toml --reference $R --keep-sandbox
r dev2-A0-r2    dev2 --config eval/research/corrections-off.toml
r dev2-CORR8-p0 dev2 --config eval/research2/corrections-v4.toml --reference $R --pause 0 --keep-sandbox
echo "phase2 done $(date -Iseconds)"
