#!/usr/bin/env bash
# The chat tools on a running engine with a made-up model. See README.md.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
worker=$(cd "$here/../.." && pwd)
engine_port=${E2E_PORT:-24710}
model_port=$((engine_port + 1))
http_port=$((engine_port + 2))
build=1 keep=0
for arg in "$@"; do
  case $arg in
    --no-build) build=0 ;;
    --keep) keep=1 ;;
    *) echo "usage: $0 [--no-build] [--keep]" >&2; exit 2 ;;
  esac
done

for port in "$engine_port" "$model_port" "$http_port"; do
  if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
    echo "port $port is taken; set E2E_PORT" >&2
    exit 1
  fi
done
if ((build)); then (cd "$worker" && cargo build --locked --bin mcp-server); fi

run=$here/run
rm -rf "$run"
mkdir -p "$run"/{mcp-server,home,agents,skills,garden}
cp "$worker/target/debug/mcp-server" "$run/mcp-server/"
sed -e "s/__ENGINE_PORT__/$engine_port/" -e "s/__MODEL_PORT__/$model_port/" \
  -e "s/__HTTP_PORT__/$http_port/" "$here/worker-compose.yaml" > "$run/worker-compose.yaml"
cd "$run"

pids=()
stop() {
  local status=$?
  if ((status)); then tail -n 60 compose.log model.log || true; fi
  if ((keep)); then echo "left running: ${pids[*]}"; return; fi
  if ((${#pids[@]})); then
    kill "${pids[@]}" 2>/dev/null || true
    wait "${pids[@]}" 2>/dev/null || true
  fi
}
trap stop EXIT

node "$here/fake-model.mjs" "$model_port" > model.log 2>&1 &
pids+=($!)
env HOME="$run/home" III_TELEMETRY_ENABLED=false \
  iii compose --up -f worker-compose.yaml > compose.log 2>&1 &
pids+=($!)

containers=$(sed -n '/^containers:/,$p' worker-compose.yaml | grep -cE '^  [a-z-]+:')
deadline=$((SECONDS + 300))
until grep -qF "Containers Running ($containers/$containers)" compose.log; do
  if ! kill -0 "${pids[1]}" 2>/dev/null || ((SECONDS > deadline)); then
    echo "the stack did not start" >&2
    exit 1
  fi
  sleep 1
done
node "$here/chats.mjs" "http://127.0.0.1:$http_port/mcp" "$run/garden"
echo "all passed"
