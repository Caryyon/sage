#!/usr/bin/env bash
# A8 §22.7 rule 4: sealed2, once. A0, then CORR8 and CORR5 with --reference A0, one at a time, quiet.
# Results and harness output stay under ~/sage-eval-sealed; only counts leave it.
set -uo pipefail
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
S="$HOME/sage-eval-sealed/research2-test"; O="$S/results/a8-r5c"; BIN=/tmp/sage-r5c-eval/bin/sage-cli
L=/tmp/sage-r5c-eval/logs/sealed.txt
[[ "$(sha256sum $BIN | cut -d' ' -f1)" == c988e13f7bf85f81b67a676c194e036f385a985282f2991efb09d5d3fd72a203 ]] || { echo "binary sha256 mismatch" >> $L; exit 2; }
mkdir -p "$O"; chmod 700 "$O"
unset TZ
run() {
  local name="$1"; shift
  echo "== $name $(date -Iseconds) local date $(date +%F); uptime: $(uptime)" >> $L
  echo "gpu: $(nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader 2>/dev/null)" >> $L
  python3 eval/research2/run_eval2.py --split-dir "$S" --sage-bin "$BIN" --no-model-cache --sandbox-prefix sage-r5c-sealed- \
    --out "$O/$name.json" "$@" > "$O/$name.stdout" 2> "$O/$name.stderr"
  echo "rc=$? end $(date -Iseconds); uptime: $(uptime)" >> $L
}
run A0    --config eval/research/corrections-off.toml
run CORR8 --config eval/research2/corrections-v4.toml --reference "$O/A0.json" --keep-sandbox
run CORR5 --config eval/research/corrections-on.toml  --reference "$O/A0.json" --keep-sandbox
# Confirmed-record counts from the kept sandboxes (counts only), then the sandboxes are deleted.
for n in CORR8 CORR5; do
  sb=$(grep -o 'sandbox kept: [^ ]*' "$O/$n.stderr" "$O/$n.stdout" 2>/dev/null | head -1 | awk '{print $NF}')
  if [[ -n "$sb" && -d "$sb" ]]; then
    cnt=$(env -i PATH="$PATH" HOME="$sb" SAGE_HOME="$sb" NO_COLOR=1 bash -c "cd '$sb' && '$BIN' dream --list --json" \
      | python3 -I -c 'import json,sys; d=json.load(sys.stdin); r=d["records"]; print(sum(1 for x in r if x["status"]=="confirmed"), len(r), sum(len(x.get("slots") or []) for x in r if x["status"]=="confirmed"))')
    echo "$n confirmed/records/slots: $cnt" >> $L
    echo "$cnt" > "$O/$n.count"
    rm -rf "$sb"
  else
    echo "$n: kept sandbox not found" >> $L
  fi
done
echo "sealed done $(date -Iseconds)" >> $L
