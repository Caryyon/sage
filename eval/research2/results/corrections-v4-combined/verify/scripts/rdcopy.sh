#!/usr/bin/env bash
# On copies of the kept research-dev CORR8 store: (1) `sage dream` (README example);
# (2) the README's birthday claim in that store's context: forget the plain "Mum's birthday" note,
# remember it with a cue ("is now on"), list records, search.
set -uo pipefail
B=/tmp/sage-r5i-v/bin/sage-cli
src=$(grep -o 'sandbox kept: [^ ]*' /tmp/sage-r5i-v/logs/rd-CORR8.log | awk '{print $3}')
echo "source sandbox: $src"
S() { env -i PATH=/usr/bin:/bin HOME=$sb SAGE_HOME=$sb NO_COLOR=1 "$B" "$@"; }
cp_sb() { rm -rf "$1"; mkdir -p "$1"; (cd "$src" && tar cf - --exclude=.sage .) | (cd "$1" && tar xf -); ln -s "$1" "$1/.sage"; }
if [[ -z "${SKIP_DREAM:-}" ]]; then sb=/tmp/sage-r5i-v-dream-rd; cp_sb $sb; cd $sb
echo "######## sage dream on a copy of the research-dev CORR8 store"; S dream 2>&1; fi
sb=/tmp/sage-r5i-v-bday-rd; cp_sb $sb; cd $sb
echo "######## birthday claim in the research-dev store"
mum=$(S search "Mum's birthday 23 March" --json -n 10 2>/dev/null | python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
print(next(h['source'] for h in d['hits'] if h['text'].strip()==\"Mum's birthday is on 23 March.\"))")
echo "plain Mum note: $mum"
S forget "$mum" --yes 2>&1 | tail -2; sleep 1.5
S remember "Mum's birthday is now on 23 March." --important 2>&1 | tail -2
S dream --list --json 2>/dev/null | python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
for r in d['records']:
    if 'birthday' in r['old']['sentence'] or 'birthday' in r['new']['sentence']:
        print('RECORD', r['status'], r['old']['sentence'], '<-', r['new']['sentence'], round(r['cosine'],3), r['cue'], r['cue_pos'])
print('records total', len(d['records']))"
for q in "When is Aunt Hester's birthday?" "Whose birthday is in March?"; do echo "-- $q"; S search "$q" -n 3 2>/dev/null | grep -v '^$' | head -12; done
