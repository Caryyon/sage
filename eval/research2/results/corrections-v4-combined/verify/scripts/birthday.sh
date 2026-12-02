#!/usr/bin/env bash
# README claim: two birthday notes with a cue in the sentence could still be recorded.
set -uo pipefail
B=/tmp/sage-r5i-v/bin/sage-cli
S() { env -i PATH=/usr/bin:/bin HOME=$sb SAGE_HOME=$sb NO_COLOR=1 "$B" "$@"; }
for variant in "Mum's birthday is now on 23 March." "Mum's birthday is on 23 March."; do
  sb=/tmp/sage-r5i-v-bday; rm -rf $sb; mkdir -p $sb; ln -s $sb $sb/.sage; cd $sb
  echo "######## newer note: $variant"
  S remember "Aunt Hester's birthday is on 9 March." 2>&1 | tail -1; sleep 1.5
  S remember "$variant" 2>&1 | tail -2
  S dream --list --json 2>/dev/null | python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
print('records:', [(r['status'], r['old']['sentence'], r['new']['sentence'], round(r['cosine'],3), r['cue'], r['cue_pos']) for r in d['records']])"
  for q in "When is Aunt Hester's birthday?" "Whose birthday is in March?"; do
    echo "-- $q"; S search "$q" -n 2 2>/dev/null | grep -v '^$' | head -8
  done
done
