#!/usr/bin/env bash
# list.sh SANDBOX OUT.json -- `sage dream --list --json` (read-only) in a kept sandbox; sha256 of the
# store files before and after, to show nothing was written. (A8's list.sh, combined binary.)
set -euo pipefail
sb="$1"; out="$2"
BIN=/tmp/sage-r5i-eval/bin/sage-cli
before=$(cd "$sb" && sha256sum $(find . -maxdepth 1 -type f ! -name '*.lock' | sort))
env -i PATH="$PATH" HOME="$sb" SAGE_HOME="$sb" XDG_CONFIG_HOME="$sb/.config" XDG_DATA_HOME="$sb/.local/share" \
  XDG_CACHE_HOME="$sb/.cache" HF_HOME="$sb/.cache/huggingface" NO_COLOR=1 \
  bash -c "cd '$sb' && '$BIN' dream --list --json" > "$out"
after=$(cd "$sb" && sha256sum $(find . -maxdepth 1 -type f ! -name '*.lock' | sort))
if [[ "$before" == "$after" ]]; then echo "store unchanged by the listing"; else echo "STORE CHANGED"; diff <(echo "$before") <(echo "$after"); fi
