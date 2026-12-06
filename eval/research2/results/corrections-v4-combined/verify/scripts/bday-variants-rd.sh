#!/usr/bin/env bash
# The same wordings in the research-dev CORR8 store (a copy; the plain "Mum's birthday" note forgotten first).
set -uo pipefail
B=/tmp/sage-r5i-v/bin/sage-cli
src=$(grep -o 'sandbox kept: [^ ]*' /tmp/sage-r5i-v/logs/rd-CORR8.log | awk '{print $3}')
S() { env -i PATH=/usr/bin:/bin HOME=$sb SAGE_HOME=$sb NO_COLOR=1 "$B" "$@"; }
while IFS= read -r v; do
  sb=/tmp/sage-r5i-v-bdv-rd; rm -rf $sb; mkdir -p $sb; (cd "$src" && tar cf - --exclude=.sage .) | (cd $sb && tar xf -); ln -s $sb $sb/.sage; cd $sb
  S forget note:5a7dea484d73 --yes >/dev/null 2>&1; sleep 1.2
  S remember "$v" --important >/dev/null 2>&1
  r=$(S dream --list --json 2>/dev/null | python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
b=[r for r in d['records'] if 'birthday' in r['old']['sentence']+r['new']['sentence']]
print(('%d records; ' % len(d['records'])) + ('; '.join('%s %s <- %s cos %.3f cue %r@%s' % (r['status'], r['old']['sentence'], r['new']['sentence'], r['cosine'], r['cue'], r['cue_pos']) for r in b) or 'no birthday record'))")
  printf '%-48s %s\n' "$v" "$r"
done <<'EOT'
Mum's birthday is now on 23 March.
Mum's birthday has changed to 23 March.
Mum's birthday is now 23 March.
Mum's birthday has moved to 23 March.
Correction: Mum's birthday is on 23 March.
Hester's birthday is now on 23 March.
EOT
