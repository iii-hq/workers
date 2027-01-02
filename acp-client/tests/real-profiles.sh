#!/usr/bin/env bash
# One agent and a local gateway, in an empty home on the runner.
set -euo pipefail
cd "$(dirname "$0")/.."
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9 III_ENGINE_URL=ws://127.0.0.1:9
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
case "$2" in
  qwen) package=@qwen-code/qwen-code version=0.31.1 ;;
  kimi) package=@moonshot-ai/kimi-code version=2.11.0 ;;
  vibe) version=3.2.8 ;;
  gemini) package=@google/gemini-cli version=0.74.1 ;;
  cline) package=cline version=3.0.77 ;;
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
cleanup_work() {
  chmod -R u+w "$work"
  rm -rf "$work"
}
trap cleanup_work EXIT
mkdir -p "$work/tmp"
if [[ $2 == vibe ]]; then
  if [[ $version == latest ]]; then
    version=$(curl -fsSL --retry 3 https://api.github.com/repos/mistralai/mistral-vibe/releases/latest | jq -er '.tag_name | ltrimstr("v")')
  fi
  [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
  archive=vibe-acp-linux-x86_64-$version.tar.gz
  curl -fsSL --retry 3 "https://github.com/mistralai/mistral-vibe/releases/download/v$version/$archive" -o "$work/vibe.tgz"
  if [[ $1 == pinned ]]; then
    echo "4a07c2ac9741ba27055e121c6d52bc4786944f114f3b75e4092f856d36b8283e  $work/vibe.tgz" | sha256sum -c -
  fi
  mkdir -p "$work/npm/node_modules/.bin"
  tar xzf "$work/vibe.tgz" -C "$work/npm/node_modules/.bin"
elif [[ "$2" == fast-agent ]]; then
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
case "${3:-models}" in
  models) cargo test --locked --all-features --test real_agents gateway::profiles::gateway_profile -- --ignored --exact --nocapture ;;
  ask|ask-and-models)
    [[ $2 != gemini ]]
    export TOLD_MODEL_PORT=18080
    node tests/fixtures/told-model.mjs &
    model=$!
    cleanup_model() {
      if ps -o pid,ppid,args -p "$model" | grep -q 'node tests/fixtures/told-model.mjs'; then
        kill "$model"
        wait "$model" || true
      fi
      cleanup_work
    }
    trap cleanup_model EXIT
    curl -fsS --retry 6 --retry-connrefused "http://127.0.0.1:$TOLD_MODEL_PORT/v1/models" >/dev/null
    filters=(gateway::asking::)
    if [[ $3 == ask-and-models ]]; then
      filters+=(gateway::profiles::gateway_profile)
    fi
    cargo test --locked --all-features --test real_agents -- --ignored --nocapture --test-threads 1 "${filters[@]}" ;;
  *) exit 2 ;;
esac
