#!/usr/bin/env bash
# Behavioural checks of the two P fixes with the HEAD binary, in throw-away sandboxes.
set -uo pipefail
B=/tmp/sage-r5i-v/bin/sage-cli
show() { python3 -I -c "
import json,sys; t=sys.stdin.read(); d=json.loads(t[t.find('{'):])
print('confidence', d['confidence'])
for h in d['hits']: print(' ', h['rank'], h['source'].split('/')[-1], 'cid', h['chunk_id'], 'score', round(h['score'],4), repr(h['title']), h['text'][:70].replace(chr(10),' '), 'SUPERSEDED_BY %s' % h['superseded_by']['chunk_id'] if h.get('superseded_by') else '')"; }
S() { env -i PATH=/usr/bin:/bin HOME=$sb SAGE_HOME=$sb NO_COLOR=1 ${TZX:+TZ=$TZX} "$B" "$@"; }

echo "################ fix 1: newer edition wins near-duplicate ties across sources"
sb=/tmp/sage-r5i-v-ed; rm -rf $sb; mkdir -p $sb/corpus; ln -s $sb $sb/.sage; cd $sb
for y in 2026 2027; do p=$([[ $y == 2026 ]] && echo 4.20 || echo 4.60)
cat > corpus/bakery-prices-$y.md <<EOT
# Hollyhock Bakery price list $y

Our sourdough loaf costs £$p and the seeded rye costs £3.80. Cinnamon buns are £2.90 each and a box of six scones is £7.50. Prices include VAT and are valid in all three shops.
EOT
done
S learn corpus/bakery-prices-2026.md >/dev/null 2>&1; sleep 1.5; S learn corpus/bakery-prices-2027.md 2>&1 | tail -2
echo "-- 2026 learned first, 2027 second:"; S search "How much is a sourdough loaf at Hollyhock?" --json -n 5 2>/dev/null | show
echo "-- the same with corrections off:"; printf '[memory]\ncorrections = false\n' > config.toml; S search "How much is a sourdough loaf at Hollyhock?" --json -n 5 2>/dev/null | show; rm config.toml
sleep 1.5; printf '\n' >> corpus/bakery-prices-2026.md; S learn corpus/bakery-prices-2026.md 2>&1 | tail -2
echo "-- after re-learning the (changed) 2026 file, it is the newer memory:"; S search "How much is a sourdough loaf at Hollyhock?" --json -n 5 2>/dev/null | show

echo "################ fix 2: a note's date is not embedded or indexed"
sb=/tmp/sage-r5i-v-note; rm -rf $sb; mkdir -p $sb; ln -s $sb $sb/.sage; cd $sb
S remember "The Wrenfield allotment gate code is 5521." 2>&1 | tail -1
S remember "Choir practice moved to the church hall." 2>&1 | tail -1
echo "-- stored strings in knowledge.bin containing 'Note':"; grep -a -o 'Note[ a-z0-9()-]\{0,24\}' knowledge.bin | sort | uniq -c
echo "-- today's date strings anywhere in the store files:"; for f in *.bin; do printf '%s: ' "$f"; grep -a -c "$(date +%F)" "$f"; done
echo "-- shown title:"; S search "allotment gate code" --json -n 2 2>/dev/null | show
echo "-- a search for today's date and for 'Note from':"; S search "$(date +%F)" --json -n 3 2>/dev/null | show; S search "Note from $(date +%F)" --json -n 3 2>/dev/null | show
echo "-- the same store read with local date 2026-12-02 (TZ=Pacific/Kiritimati): shown day changes, list does not"
TZX=Pacific/Kiritimati S search "allotment gate code" --json -n 2 2>/dev/null | show
echo "-- status line:"; S status 2>/dev/null | grep -i -E 'knowledge|note|correction'
