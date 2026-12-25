#!/usr/bin/env bash
# Run from web/ with the iii CLI on PATH and the `state` worker built. Use a
# separate home, config and ephemeral port so the tests never register functions
# on a developer's engine.
set -euo pipefail

engine=$(command -v iii) || { echo "Put the iii CLI on PATH." >&2; exit 1; }
state=${III_STATE_BIN:-$PWD/../state/target/debug/state}
[[ -x "$state" ]] || { echo "Build the state worker, or set III_STATE_BIN." >&2; exit 1; }
scratch=$(mktemp -d)
pid=
state_pid=
trap '
  for running in ${state_pid:-} ${pid:-}; do
    kill "$running" 2>/dev/null || true
    wait "$running" 2>/dev/null || true
  done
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

    # Watches are kept in `state`. These take some three minutes: a watch looks
    # again after a time of its own.
    printf '{"adapter":{"name":"kv","config":{"store_method":"file_based","file_path":"%s/state"}}}' \
      "$scratch" > "$scratch/state.yaml"
    (
      cd "$scratch"
      export HOME="$scratch" III_TELEMETRY_ENABLED=false
      exec "$state" --config "$scratch/state.yaml" --url "$url"
    ) > "$scratch/state.log" 2>&1 &
    state_pid=$!
    sleep 3 # to connect and register
    kill -0 "$state_pid" 2>/dev/null || { cat "$scratch/state.log" >&2; exit 1; }
    if ! III_TEST_ENGINE_URL="$url" cargo test --locked --all-features --test page_watch_engine; then
      cat "$scratch/engine.log" "$scratch/state.log" >&2
      exit 1
    fi
    exit 0
  fi
  sleep 0.2
done

cat "$scratch/engine.log" >&2
echo 'The dedicated Web test engine did not start.' >&2
exit 1
