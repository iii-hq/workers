#!/bin/bash
# run.sh <port> <out folder> <jobs> <scenario>..: each scenario by itself, `jobs` at a time. T: the most seconds that one may take.
# RUNNER: the binary of harness-e2e. III: the engine (`iii`).
export PORT=$1 OUT=$2 III_NAMESPACE=e2e III_TELEMETRY_ENABLED=false RUNNER=${RUNNER:-harness-e2e}; J=$3; shift 3; mkdir -p "$OUT"
one(){ timeout "${T:-170}" "$RUNNER" run --url ws://127.0.0.1:$PORT --provider scripted --model subject --scenario $1 --output "$OUT/$1" > "$OUT/$1.log" 2>&1; rc=$?
 echo "$1 rc=$rc $(sed 's/\x1b\[[0-9;]*m//g' "$OUT/$1.log" | grep -E '^  run|criterion')"; }
# The default prompt comes with a download at the first start. A chat that begins before it keeps another prompt, and the runner marks that.
for _ in $(seq 120); do "${III:-iii}" call --engine ws://127.0.0.1:$PORT -n e2e --no-follow directory::system-prompts::get --json '{"name":"default"}' >/dev/null 2>&1 && break; sleep .5; done
export -f one; printf '%s\n' "$@" | xargs -P $J -I{} bash -c 'one {}'
