#!/bin/sh
# Entrypoint of the SAGE Observatory image (Dockerfile.observatory, docs/observatory.md).
#
# Runs `sage observe` with the container's defaults, then whatever the container was given
# (`docker run IMAGE --feed-interval 1h`, Kubernetes `args:`); a flag given again wins.
#
# - Listens on 0.0.0.0:8090 inside the container: the published port, or the Kubernetes
#   Service / Ingress, is the only way in. (`sage observe` itself defaults to 127.0.0.1.)
# - Routes under /live; the brain lives in the /data volume.
# - Seeds from /seed when the image was built with seed books in it (or a directory of
#   pg<id>.txt books is mounted there); otherwise the first start downloads them.
set -eu

seed=""
for book in /seed/pg*.txt; do
    if [ -f "$book" ]; then
        seed="--seed-corpus /seed"
    fi
    break
done

# shellcheck disable=SC2086 # $seed is empty or two words on purpose
exec sage observe --data-dir /data --bind 0.0.0.0:8090 --base-path /live --feed-interval 2h $seed "$@"
