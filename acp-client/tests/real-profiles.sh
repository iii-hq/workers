#!/usr/bin/env bash
# One agent and a local gateway, in an empty home on the runner.
set -euo pipefail
cd "$(dirname "$0")/.."
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9 III_ENGINE_URL=ws://127.0.0.1:9
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
case "$2" in
  copilot) package=@github/copilot version=1.0.129 ;;
  omp) package=@oh-my-pi/pi-coding-agent version=19.9.2 ;;
  fast-agent) package=fast-agent-mcp version=0.11.10 ;;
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
if [[ "$2" == fast-agent ]]; then
  python3 -m venv "$work/python"
  export PATH="$work/python/bin:$PATH"
  if [[ "$version" == latest ]]; then
    python3 -m pip install --quiet "$package"
  else
    python3 -m pip install --quiet "$package==$version"
  fi
  python3 -m pip show "$package"
else
  npm install --no-audit --no-fund --prefix "$work/npm" "$package@$version"
  npm ls --prefix "$work/npm" --depth 0
fi
export HOME="$work" TMPDIR="$work/tmp" PATH="$work/npm/node_modules/.bin:$PATH"
export XDG_CONFIG_HOME="$work/.config" XDG_DATA_HOME="$work/.local/share" XDG_STATE_HOME="$work/.local/state" XDG_CACHE_HOME="$work/.cache"
export REAL_AGENT="$2" TOLD_GATEWAY_KEY=test-gateway-only ACP_TEST_PATIENCE_S=120
export COPILOT_OFFLINE=true OTEL_SDK_DISABLED=true
cargo test --locked --all-features --test real_agents gateway::profiles::gateway_profile -- --ignored --exact --nocapture
