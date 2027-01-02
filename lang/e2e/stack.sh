#!/bin/bash
# stack.sh published|iii <folder> <port>: starts a stack for harness-e2e with the scripted model, and stays until it is stopped.
# FOLDERS: workers from somewhere else, as in "harness=/x/harness/iii-next effects=/x/effects"; each is <folder>/build/<worker>.
# III: the engine (`iii`). PYTHON: one with `iii-sdk`. BINS: the folder with the built iii workers, each named as its worker.
set -e; kind=$1 dir=$(mkdir -p "$2"; cd "$2"; pwd) port=$3 here=$(cd "$(dirname "$0")"; pwd) repo=$(cd "$(dirname "$0")/../.."; pwd)
: "${III:=iii}" "${PYTHON:=python3}"; export III_TELEMETRY_ENABLED=false; url=ws://127.0.0.1:$port
all="state queue session-manager llm-router context-manager iii-directory cron ide fp database $EXTRA harness"
declare -A own; for f in $FOLDERS; do own[${f%%=*}]=${f#*=}; [[ " $all " == *" ${f%%=*} "* ]] || all="${f%%=*} $all"; done
# There is no `ide` in iii, and the `database` in iii opens no SQLite: these are the published ones in both stacks.
published=" ide database $PUBLISHED "
after(){ case $1 in llm-router) echo state;; context-manager) echo llm-router;; harness) echo ${all% harness} | sed 's/ /, /g';; esac; }
{ printf 'namespace: e2e\nstartup_timeout: 300s\nstop_timeout: 20s\nengine:\n  url: %s\ncontainers:\n' "$url"
  for w in $all; do
    echo "  $w:"
    if [ -n "${own[$w]}" ]; then printf '    worker: path://%s\n    scripts: {run: %s/build/%s}\n' "${own[$w]}" "${own[$w]}" "$w"
    elif [ "$kind" = iii ] && [[ "$published" != *" $w "* ]]; then printf '    worker: path://%s/%s/iii\n    scripts: {run: %s/%s}\n' "$repo" "$w" "${BINS:?}" "$w"
    else printf '    worker: package://%s\n    version: latest\n' "$w"; fi
    a=$(after "$w"); [ -z "$a" ] || echo "    start_after: [$a]"
  done; } > "$dir/worker-compose.yaml"
trap 'kill $(jobs -p) 2>/dev/null; wait' EXIT; trap 'exit 0' INT TERM
(cd "$dir"; mkdir -p home; HOME=$dir/home III_COMPOSE_STATE_DIR=$dir/.state exec "$III" compose --up) &
III_NAMESPACE=e2e III_URL=$url "$PYTHON" "$here/subject.py" "$dir/model" &
wait -n
