#!/usr/bin/env bash
set -euo pipefail

# Builds the workers of the stack and runs the tests against them.
#   ./run-tests.sh             build, then test
#   ./run-tests.sh --no-build  test what the last run built

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
workers=(queue state iii-directory session-manager context-manager cron harness provider-claude-code)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$repo/target/claude-code-e2e"}
engine=${III_BIN:-$(command -v iii || true)}
[ -x "$engine" ] || { echo "no iii engine: put it on PATH or name it in III_BIN" >&2; exit 2; }
# Links lead to both, from other folders.
engine=$(cd "$(dirname "$engine")" && pwd)/$(basename "$engine")
mkdir -p "$CARGO_TARGET_DIR" && CARGO_TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd)

if [ "${1:-}" != --no-build ]; then
  for worker in "${workers[@]}"; do
    cargo build --locked --manifest-path "$repo/$worker/Cargo.toml" --bin "$worker"
  done
fi

bin="$CARGO_TARGET_DIR/claude-code-e2e-bin"
mkdir -p "$bin"
for worker in "${workers[@]}"; do ln -sf "$CARGO_TARGET_DIR/debug/$worker" "$bin/$worker"; done
ln -sf "$engine" "$bin/iii"

cd "$here"
[ -d node_modules ] || npm ci --no-audit --no-fund
# npm 12 skips install scripts; this one puts Claude Code's program in place.
node node_modules/@anthropic-ai/claude-code/install.cjs
E2E_BIN="$bin" npm test
