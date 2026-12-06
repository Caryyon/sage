#!/usr/bin/env bash
# After the DEV2 runs: the read-only listings of every kept sandbox, the determinism test (rule 1(e)),
# then the bulk runs (phase3.sh).
set -uo pipefail
S=/tmp/sage-r5c-eval/scripts
cd /tmp/sage-r5c-eval
for n in dev2-CORR8-r1 dev2-CORR8-r2 dev2-CORR8-p0 dev2-CORR6 dev2-CORR5; do
  sb=$(grep -o 'sandbox kept: [^ ]*' logs/$n.log | awk '{print $3}')
  echo "$n: $sb"; $S/list.sh "$sb" lists/$n.json
done
sb=$(grep -o 'sandbox kept: [^ ]*' logs/rd-CORR5.log | awk '{print $3}'); echo "rd-CORR5: $sb"; $S/list.sh "$sb" lists/rd-CORR5.json
$S/det.sh "$(grep -o 'sandbox kept: [^ ]*' logs/dev2-CORR8-r1.log | awk '{print $3}')" dev2
$S/det.sh "$(grep -o 'sandbox kept: [^ ]*' logs/rd-CORR8.log | awk '{print $3}')" rd
echo "post2 done $(date -Iseconds)"
$S/phase3.sh > logs/bulk.txt 2>&1
echo "phase3 done $(date -Iseconds) rc=$?"
