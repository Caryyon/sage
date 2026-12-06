#!/usr/bin/env bash
# det.sh SRC_SANDBOX LABEL -- rule 1(e): copy a CORR6 store's knowledge.bin, cube.index.bin and
# config.toml into two fresh sandboxes A and B; `sage dream --json` twice in A, once in B with no
# network (unshare -rn); compare every file's sha256 after each dream, and knowledge.bin /
# cube.index.bin against the source.
set -uo pipefail
src="$1"; label="$2"
BIN=/tmp/sage-r5c-eval/bin/sage-cli
OUT=/tmp/sage-r5c-eval/det/$label
rm -rf "$OUT"; mkdir -p "$OUT"
mk() {
  local d=/tmp/sage-r5c-det-$label-$1
  rm -rf "$d"; mkdir -p "$d"; ln -s "$d" "$d/.sage"
  cp "$src/knowledge.bin" "$src/cube.index.bin" "$src/config.toml" "$d/"
  echo "$d"
}
envrun() {
  local d="$1"; shift
  env -i PATH="$PATH" HOME="$d" SAGE_HOME="$d" XDG_CONFIG_HOME="$d/.config" XDG_DATA_HOME="$d/.local/share" \
    XDG_CACHE_HOME="$d/.cache" HF_HOME="$d/.cache/huggingface" NO_COLOR=1 "$@"
}
hashes() { (cd "$1" && find . -maxdepth 1 -type f ! -name '*.lock' | sort | xargs sha256sum); }
A=$(mk a); B=$(mk b)
echo "source:" > "$OUT/hashes.txt"; (cd "$src" && sha256sum knowledge.bin cube.index.bin) >> "$OUT/hashes.txt"
for i in 1 2; do
  (cd "$A" && envrun "$A" "$BIN" dream --json > "$OUT/a-dream$i.json" 2> "$OUT/a-dream$i.err"); echo "A dream $i rc=$?" >> "$OUT/hashes.txt"
  echo "A after dream $i:" >> "$OUT/hashes.txt"; hashes "$A" >> "$OUT/hashes.txt"
  cp "$A/cube.bin" "$OUT/a-cube$i.bin" 2>/dev/null
  envrun "$A" bash -c "cd '$A' && '$BIN' dream --list --json" > "$OUT/a-list$i.json"
done
(cd "$B" && unshare -rn sh -c 'ip link set lo up 2>/dev/null; exec "$@"' sh env -i PATH="$PATH" HOME="$B" SAGE_HOME="$B" \
   XDG_CONFIG_HOME="$B/.config" XDG_DATA_HOME="$B/.local/share" XDG_CACHE_HOME="$B/.cache" HF_HOME="$B/.cache/huggingface" \
   NO_COLOR=1 "$BIN" dream --json > "$OUT/b-dream1.json" 2> "$OUT/b-dream1.err"); echo "B dream 1 (no network) rc=$?" >> "$OUT/hashes.txt"
echo "B after dream 1:" >> "$OUT/hashes.txt"; hashes "$B" >> "$OUT/hashes.txt"
cp "$B/cube.bin" "$OUT/b-cube1.bin" 2>/dev/null
cat "$OUT/hashes.txt"
