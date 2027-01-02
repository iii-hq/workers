#!/usr/bin/env bash
# Runner only. Use the same made-up model as real-agents.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-pinned}" in
  pinned) version=2.6.7 ;;
  latest) version=latest ;;
  *) exit 2 ;;
esac
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9 III_ENGINE_URL=ws://127.0.0.1:9
export TOLD_MODEL_PORT="${TOLD_MODEL_PORT:-18080}"
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
mkdir "$home/tmp"
npm install --silent --no-audit --no-fund --prefix "$home/npm" "@opencode/cli@$version"
npm ls --prefix "$home/npm" --depth 0
cargo test --locked --all-features --test real_opencode_server --no-run

node tests/fixtures/told-model.mjs &
model=$!
trap 'kill "$model" 2>/dev/null || true; rm -rf "$home"' EXIT
for _ in $(seq 50); do
  curl -fs "http://127.0.0.1:$TOLD_MODEL_PORT/v1/models" >/dev/null && break
  sleep 0.1
done
kill -0 "$model"
XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" \
  XDG_STATE_HOME="$home/.local/state" XDG_CACHE_HOME="$home/.cache" \
  HOME="$home" TMPDIR="$home/tmp" PATH="$home/npm/node_modules/.bin:$PATH" \
  ACP_TEST_PATIENCE_S=90 cargo test --locked --all-features --test real_opencode_server -- --ignored --nocapture --test-threads=1

# Check binary stores too. Keep the temporary home and all matches private.
status=0
LC_ALL=C grep -raF 'made-up-open-code-sample-32918' "$home" >/dev/null || status=$?
case "$status" in
  1) echo 'temporary home checked' ;;
  0) echo 'the temporary home retained the sample value' >&2; exit 1 ;;
  *) exit "$status" ;;
esac
