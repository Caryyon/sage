#!/usr/bin/env bash
# A8 dev, part 3: bulk learning in §22.5's order (v0.7, CORR8, CORR8, v0.7), one at a time.
set -uo pipefail
cd /home/cwolff/Code/sage-r4-wt/corrections-v3
S=/tmp/sage-r5c-eval/scripts
B=/tmp/sage-r5c-eval/bulk
V07=/tmp/sage-r4c-eval/bin/sage-cli-v07
echo "v0.7 sha256: $(sha256sum $V07)"
python3 $S/bulk.py --name v07-1 --bin $V07 --out $B/v07-1.json
python3 $S/bulk.py --name CORR8-1 --bin /tmp/sage-r5c-eval/bin/sage-cli --config eval/research2/corrections-v4.toml --out $B/CORR8-1.json --keep
python3 $S/bulk.py --name CORR8-2 --bin /tmp/sage-r5c-eval/bin/sage-cli --config eval/research2/corrections-v4.toml --out $B/CORR8-2.json
python3 $S/bulk.py --name v07-2 --bin $V07 --out $B/v07-2.json
echo "BULK EXIT $?"
