#!/usr/bin/env bash
# End to end: a Needs-you item in the harness → push-client → a real push
# relay → push's mock (nothing reaches Apple or Google). See
# tests/e2e_relay.rs for what it checks.
#
# Needs the relay's dev compose running (iii-hq/push-relay):
#   III_BIN=~/.local/bin/iiii PUSH_WORKER_DIR=<workers>/push scripts/dev.sh
# (engine ws://127.0.0.1:49665, API http://127.0.0.1:49666, push in mock mode).
#
# Starts its own engine (iii 0.28) on 127.0.0.1:$E2E_PORT (default 49663)
# with state, queue and session-manager from the registry cache
# (~/.iii/compose/packages), and this checkout's harness and push-client
# (debug builds), every process with HOME in a temp folder. Stops them by
# pid and deletes the folder on exit, also on failure.
#
#   E2E_PORT        the test engine's port (default 49663)
#   III_BIN         iii 0.28 (default ~/.local/bin/iiii)
#   RELAY_ENGINE    default ws://127.0.0.1:49665
#   RELAY_HTTP      default http://127.0.0.1:49666
set -euo pipefail
for v in $(compgen -e | grep '^III_' | grep -v '^III_BIN$' || true); do unset "$v"; done
unset TMUX TMUX_PANE

HERE=$(cd "$(dirname "$0")/.." && pwd)
WORKERS=$(cd "$HERE/.." && pwd)
PORT=${E2E_PORT:-49663}
III=${III_BIN:-$HOME/.local/bin/iiii}
RELAY_ENGINE=${RELAY_ENGINE:-ws://127.0.0.1:49665}
RELAY_HTTP=${RELAY_HTTP:-http://127.0.0.1:49666}
PACKAGES=$HOME/.iii/compose/packages
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}

die() { echo "e2e-relay: $*" >&2; exit 2; }
note() { echo "[e2e-relay] $*" >&2; }
pkg() { ls -d "$PACKAGES/$1"-*-x86_64-unknown-linux-gnu-* 2>/dev/null | grep -v '\.lock$' | sort -V | tail -1; }

case " 49134 49135 49660 49661 49662 49665 49666 49667 49668 " in *" $PORT "*) die "port $PORT is not this test's" ;; esac
[ -x "$III" ] || die "no iii at $III"
"$III" --version | grep -Eq '(^| )v?0\.28\.' || die "$III is not iii 0.28: $("$III" --version)"
[ -z "$(ss -ltnH "sport = :$PORT" 2>/dev/null)" ] || die "port $PORT is taken"
curl -sf -m 5 "$RELAY_HTTP/v1/health" >/dev/null || die "no relay at $RELAY_HTTP (start push-relay's scripts/dev.sh)"
STATE_BIN=$(pkg state)/state
QUEUE_BIN=$(pkg queue)/queue
SM_BIN=$(pkg session-manager)/session-manager
for b in "$STATE_BIN" "$QUEUE_BIN" "$SM_BIN"; do [ -x "$b" ] || die "no $b in the registry cache"; done

note "building the harness and push-client"
(cd "$WORKERS/harness" && cargo build --locked --bin harness 2>&1 | tail -n 1) >&2
(cd "$HERE" && cargo build --locked --bin push-client 2>&1 | tail -n 1) >&2
(cd "$HERE" && cargo test --locked --test e2e_relay --no-run 2>&1 | tail -n 1) >&2

DIR=$(mktemp -d "${TMPDIR:-/tmp}/push-client-e2e.XXXXXX")
PIDS=()
cleanup() {
  local p
  for p in "${PIDS[@]}"; do kill -TERM "$p" 2>/dev/null || true; done
  for _ in $(seq 1 50); do
    local alive=0
    for p in "${PIDS[@]}"; do kill -0 "$p" 2>/dev/null && alive=1; done
    [ $alive = 0 ] && break
    sleep 0.2
  done
  for p in "${PIDS[@]}"; do kill -KILL "$p" 2>/dev/null || true; done
  if [ "${E2E_KEEP:-}" = 1 ]; then note "kept $DIR"; else rm -rf "$DIR"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM
mkdir -p "$DIR/home" "$DIR/logs"

start() { # name command...
  local name=$1; shift
  mkdir -p "$DIR/$name"
  (cd "$DIR/$name" && exec env -i HOME="$DIR/home" PATH=/usr/local/bin:/usr/bin:/bin LANG=C.UTF-8 \
    III_URL="ws://127.0.0.1:$PORT" III_TELEMETRY_ENABLED=false RUST_LOG=info \
    setsid "$@" >>"$DIR/logs/$name.log" 2>&1 </dev/null) &
  PIDS+=($!)
}
call() { (cd / && "$III" call --engine "ws://127.0.0.1:$PORT" "$@"); }

printf 'workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: %s\n' "$PORT" >"$DIR/engine.yaml"
note "iii $("$III" --version | awk '{print $NF}') on ws://127.0.0.1:$PORT, folder $DIR"
start engine "$III" --no-update-check --config "$DIR/engine.yaml"
for _ in $(seq 1 100); do call --timeout-ms 1000 engine::health::check --json '{}' >/dev/null 2>&1 && break; sleep 0.2; done
call --timeout-ms 2000 engine::health::check --json '{}' >/dev/null || die "the engine did not start"

relay_host=${RELAY_HTTP#http://}
relay_host=${relay_host%%/*}
printf 'allowed_relay_hosts:\n  - "%s"\nrequest_timeout_ms: 10000\n' "$relay_host" >"$DIR/push-client.yaml"
start state "$STATE_BIN" --config "$WORKERS/state/config.yaml"
start queue "$QUEUE_BIN" --config "$WORKERS/queue/config.yaml"
start session-manager "$SM_BIN"
sleep 2
start harness "$WORKERS/harness/target/debug/harness"
start push-client "$HERE/target/debug/push-client" --config "$DIR/push-client.yaml"

deadline=$(($(date +%s) + 120))
has() { local out; out=$(call --timeout-ms 5000 engine::functions::list --json '{"include_internal":true}' 2>/dev/null || true); [[ $out == *"\"$1\""* ]]; }
for f in push-client::send harness::needs-you::list queue::define; do
  until has "$f"; do
    [ "$(date +%s)" -lt "$deadline" ] || die "$f not registered after 120 s (logs in $DIR/logs; E2E_KEEP=1 keeps them)"
    sleep 1
  done
done
note "engine ready"

SECRETS=$DIR/secrets
(cd "$HERE" && PUSH_CLIENT_E2E_ENGINE="ws://127.0.0.1:$PORT" PUSH_CLIENT_E2E_RELAY_ENGINE="$RELAY_ENGINE" \
  PUSH_CLIENT_E2E_RELAY_HTTP="$RELAY_HTTP" PUSH_CLIENT_E2E_SECRETS_FILE="$SECRETS" \
  cargo test --locked --test e2e_relay -- --ignored --nocapture)

# No token, secret or key in any log of this engine's workers.
[ -s "$SECRETS" ] || die "the test wrote no secrets file"
while IFS= read -r secret; do
  [ -n "$secret" ] || continue
  if grep -rqF -- "$secret" "$DIR/logs"; then die "a token, secret or key is in the logs"; fi
done <"$SECRETS"
note "logs: no token, secret or key in $(ls "$DIR/logs" | wc -l) logs"
if grep -rqF "does not take idempotency_key" "$DIR/logs"; then
  note "relay: refused idempotency_key (400 invalid); push-client posted without it"
else
  note "relay: took idempotency_key"
fi
note "e2e ok"
