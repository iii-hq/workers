#!/usr/bin/env bash
# Runs tests/real_agents.rs against the real OpenCode and pi, with a made-up
# model and no account: `tests/real-agents.sh pinned` or `latest`.
# Each agent is installed in a temporary folder, and has that for its home.
set -euo pipefail
cd "$(dirname "$0")/.."

# name, the agent, OpenCode's generation, its npm packages
pinned=(
  "opencode-1.15|opencode|1|opencode-ai@1.15.0"
  "opencode-1.19|opencode|1|opencode-ai@1.19.6"
  "opencode-2.6|opencode|2|@opencode/cli@2.6.7"
  "pi-1.12|pi||@earendil-works/pi-coding-agent@1.12.0 pi-acp@0.0.36"
)
latest=(
  "opencode-1-latest|opencode|1|opencode-ai@latest"
  "opencode-2-latest|opencode|2|@opencode/cli@latest"
  "pi-latest|pi||@earendil-works/pi-coding-agent@latest pi-acp@latest"
)
case "${1:-pinned}" in
  pinned) agents=("${pinned[@]}") ;;
  latest) agents=("${latest[@]}") ;;
  *) echo "pinned or latest" >&2; exit 2 ;;
esac

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export TOLD_MODEL_PORT="${TOLD_MODEL_PORT:-18080}"
# No engine is needed, so none is reached.
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9

work=$(mktemp -d)
node tests/fixtures/told-model.mjs &
model=$!
trap 'kill "$model"; rm -rf "$work"' EXIT

cargo test --locked --all-features --test real_agents --no-run

failed=()
for row in "${agents[@]}"; do
  IFS='|' read -r name agent generation packages <<< "$row"
  echo "::group::$name"
  home="$work/$name"
  mkdir -p "$home/tmp" "$home/.pi/agent"
  # shellcheck disable=SC2086 # more than one package
  npm install --silent --no-audit --no-fund --prefix "$home/npm" $packages
  npm ls --prefix "$home/npm" --depth 0
  cat > "$home/.pi/agent/models.json" <<JSON
{"providers":{"told":{"baseUrl":"http://127.0.0.1:$TOLD_MODEL_PORT/v1","api":"openai-completions","apiKey":"x","models":[{"id":"m","name":"m"}]}}}
JSON
  echo '{"defaultProvider":"told","defaultModel":"m","quietStartup":true}' > "$home/.pi/agent/settings.json"
  HOME="$home" TMPDIR="$home/tmp" PATH="$home/npm/node_modules/.bin:$PATH" \
    REAL_AGENT="$agent" REAL_GENERATION="$generation" ACP_TEST_PATIENCE_S=90 \
    cargo test --locked --all-features --test real_agents -- --ignored --nocapture --test-threads 1 || failed+=("$name")
  echo "::endgroup::"
done

if (( ${#failed[@]} )); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
