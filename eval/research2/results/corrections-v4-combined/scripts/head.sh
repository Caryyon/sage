#!/usr/bin/env bash
# The release binary of the final HEAD (fc4c7d9; differs from 1b41dea's only by an allow attribute,
# which shifts line numbers in v3.rs): DEV2 and research dev with the default config.
set -uo pipefail
S=/tmp/sage-r5i-eval/scripts
export BIN=/tmp/sage-r5i-eval/bin/sage-cli-head
cd /home/cwolff/Code/sage-r4-wt/v08
r() { echo "$(date -Iseconds) start $1"; "$S/run-bin.sh" "$@"; echo "$(date -Iseconds) end $1 rc=$?"; }
r head-dev2-CORR8 dev2 --reference /tmp/sage-r5i-eval/res/dev2-A0-r1.json
r head-rd-CORR8   rd
echo "head done $(date -Iseconds)"
