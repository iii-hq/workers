#!/usr/bin/env bash
# One agent and a local gateway, in an empty home on the runner.
set -euo pipefail
cd "$(dirname "$0")/.."
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9 III_ENGINE_URL=ws://127.0.0.1:9
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
case "$2" in
  qwen) package=@qwen-code/qwen-code version=0.31.1 ;;
  kimi) package=@moonshot-ai/kimi-code version=2.11.0 ;;
  cline) package=cline version=3.0.77 ;;
  *) exit 2 ;;
esac
case "$1" in
  latest) version=latest ;;
  pinned) ;;
  *) exit 2 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/tmp"
npm install --no-audit --no-fund --prefix "$work/npm" "$package@$version"
npm ls --prefix "$work/npm" --depth 0
export HOME="$work" TMPDIR="$work/tmp" PATH="$work/npm/node_modules/.bin:$PATH"
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.local/share" XDG_STATE_HOME="$work/.local/state" XDG_CACHE_HOME="$work/.cache"
export REAL_AGENT="$2" TOLD_GATEWAY_KEY=test-gateway-only ACP_TEST_PATIENCE_S=120
cargo test --locked --all-features --test real_agents gateway::profiles::gateway_profile -- --ignored --exact --nocapture
