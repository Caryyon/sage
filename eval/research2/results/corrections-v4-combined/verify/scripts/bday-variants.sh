#!/usr/bin/env bash
# Which wordings of the newer birthday note does the HEAD build record against
# "Aunt Hester's birthday is on 9 March."? Two-note stores, one per wording.
set -uo pipefail
B=/tmp/sage-r5i-v/bin/sage-cli
S() { env -i PATH=/usr/bin:/bin HOME=$sb SAGE_HOME=$sb NO_COLOR=1 "$B" "$@"; }
while IFS= read -r v; do
  sb=/tmp/sage-r5i-v-bdv; rm -rf $sb; mkdir -p $sb; ln -s $sb $sb/.sage; cd $sb
  S remember "Aunt Hester's birthday is on 9 March." >/dev/null 2>&1; sleep 1.2
  S remember "$v" >/dev/null 2>&1
  r=$(S dream --list --json 2>/dev/null | python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
print('; '.join('%s cos %.3f cue %r@%s' % (r['status'], r['cosine'], r['cue'], r['cue_pos']) for r in d['records']) or 'no record')")
  printf '%-55s %s\n' "$v" "$r"
done <<'EOT'
Mum's birthday is now on 23 March.
Mum's birthday has changed to 23 March.
Mum's birthday is now 23 March.
Mum's birthday has moved to 23 March.
Correction: Mum's birthday is on 23 March.
Aunt Hester's birthday is now on 23 March.
Hester's birthday is now on 23 March.
Mum's birthday is on 23 March, not 9 March.
EOT
