#!/usr/bin/env bash
# Run from web/ with the iii CLI on PATH. Use a separate home, config and
# ephemeral port so the test never registers functions on a developer's engine.
set -euo pipefail

engine=$(command -v iii) || { echo "Put the iii CLI on PATH." >&2; exit 1; }
scratch=$(mktemp -d)
pid=
trap '
  if [[ -n ${pid:-} ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$scratch"
' EXIT

command -v lsof >/dev/null
port=$(python3 - <<'PY'
import socket
with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    print(listener.getsockname()[1])
PY
)
url="ws://127.0.0.1:$port"
printf 'workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: %s\n' "$port" > "$scratch/engine.yaml"
(
  cd "$scratch"
  export HOME="$scratch" III_TELEMETRY_ENABLED=false
  exec "$engine" --config engine.yaml --no-update-check
) > "$scratch/engine.log" 2>&1 &
pid=$!

deadline=$((SECONDS + 30))
while (( SECONDS < deadline )) && kill -0 "$pid" 2>/dev/null; do
  # A different listener could have claimed the port after the probe.
  if lsof -nP -a -p "$pid" -iTCP:"$port" -sTCP:LISTEN >/dev/null; then
    WEB_PAGE_READER_ENGINE_URL="$url" cargo test --locked --all-features --test page_reader_engine -- --ignored
    exit 0
  fi
  sleep 0.2
done

cat "$scratch/engine.log" >&2
echo 'The dedicated Web test engine did not start.' >&2
exit 1
