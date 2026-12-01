#!/usr/bin/env bash
# The combined build on the three dev splits, one run at a time. A0 = corrections-off.toml;
# CORR8 = the default (no config: corrections on, detector v4, query-aware); CORR5 =
# corrections-on.toml (detector v2); CORR8-v4cfg = corrections-v4.toml (must equal the default).
set -uo pipefail
S=/tmp/sage-r5i-eval/scripts
cd /home/cwolff/Code/sage-r4-wt/v08
OFF=eval/research/corrections-off.toml; ON=eval/research/corrections-on.toml; V4=eval/research2/corrections-v4.toml
R=/tmp/sage-r5i-eval/res/dev2-A0-r1.json
r() { echo "$(date -Iseconds) start $1"; "$S/run.sh" "$@"; echo "$(date -Iseconds) end $1 rc=$?"; }
r dev2-A0-r1        dev2 --config $OFF
r dev2-CORR8-r1     dev2 --reference $R --keep-sandbox
r dev2-CORR5        dev2 --config $ON --reference $R --keep-sandbox
r rd-A0             rd --config $OFF
r rd-CORR8          rd --keep-sandbox
r rd-CORR5          rd --config $ON --keep-sandbox
r v7-A0             v7 --config $OFF
r v7-CORR8          v7 --keep-sandbox
r v7-CORR5          v7 --config $ON
r dev2-CORR8-v4cfg  dev2 --config $V4 --reference $R --keep-sandbox
cd /tmp/sage-r5i-eval
for n in dev2-CORR8-r1 dev2-CORR5 rd-CORR8 rd-CORR5 v7-CORR8 dev2-CORR8-v4cfg; do
  sb=$(grep -o 'sandbox kept: [^ ]*' logs/$n.log | awk '{print $3}')
  echo "$n: $sb"; [[ -n "$sb" ]] && $S/list.sh "$sb" lists/$n.json
done
echo "all done $(date -Iseconds)"
