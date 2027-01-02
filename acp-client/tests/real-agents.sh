#!/usr/bin/env bash
# Runs tests/real_agents.rs against the real OpenCode, Kilo, Goose, pi and fx, with a made-up
# model and no account: `tests/real-agents.sh pinned` or `latest`.
# Each agent is installed in a temporary folder, and has that for its home.
set -euo pipefail
cd "$(dirname "$0")/.."

# name, the agent, OpenCode's generation, its npm packages; fx's release on
# GitHub and the checksum of its Linux x86-64 archive
pinned=(
  "goose-1.64.0|goose||v1.64.0 a0a1f491f9adf74ed78ba81c0b75465aac3d7ff41dade4ff38c818336ad36b00"
  "opencode-1.15|opencode|1|opencode-ai@1.15.0"
  "opencode-1.19|opencode|1|opencode-ai@1.19.6"
  "opencode-2.6|opencode|2|@opencode/cli@2.6.7"
  "kilo-7.11.5|kilo||@kilocode/cli@7.11.5"
  "pi-rpc-1.12|pi-rpc||@earendil-works/pi-coding-agent@1.12.0"
  "pi-1.12|pi||@earendil-works/pi-coding-agent@1.12.0 pi-acp@0.0.36"
  "fx-0.0.14|fx||v0.0.14 731c1914fc2d497a10583f4416f8382c192e4897d6a0b4f713d6194455a8548b"
  "fx-0.0.21|fx||v0.0.21 60aed37d851e524c262187e4b7a3403ed6a85581f0dbf735a1f71b01467a22b1"
)
latest=(
  "goose-latest|goose||latest"
  "opencode-1-latest|opencode|1|opencode-ai@latest"
  "opencode-2-latest|opencode|2|@opencode/cli@latest"
  "kilo-latest|kilo||@kilocode/cli@latest"
  "pi-rpc-latest|pi-rpc||@earendil-works/pi-coding-agent@latest"
  "pi-latest|pi||@earendil-works/pi-coding-agent@latest pi-acp@latest"
  "fx-latest|fx||latest"
)
case "${1:-pinned}" in
  pinned) agents=("${pinned[@]}") ;;
  latest) agents=("${latest[@]}") ;;
  *) echo "pinned or latest" >&2; exit 2 ;;
esac

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export TOLD_MODEL_PORT="${TOLD_MODEL_PORT:-18080}"
# No engine is needed, so none is reached.
export III_URL=ws://127.0.0.1:9 III_ENGINE_WS_URL=ws://127.0.0.1:9 III_ENGINE_URL=ws://127.0.0.1:9

# fx is one program in an archive, not on npm.
get_fx() { # folder, release, checksum
  local at=https://github.com/vercel-labs/fx/releases/download/$2 file=fx-linux-x86_64.tar.gz
  [[ $2 == latest ]] && at=https://github.com/vercel-labs/fx/releases/latest/download
  mkdir -p "$1/unpacked" "$1/npm/node_modules/.bin" "$1/.fx"
  curl -fsSL --retry 3 -o "$1/$file" "$at/$file"
  local sum=${3:-$(curl -fsSL --retry 3 "$at/$file.sha256" | cut -d' ' -f1)}
  echo "$sum  $1/$file" | sha256sum -c -
  tar xzf "$1/$file" -C "$1/unpacked"
  mv "$(find "$1/unpacked" -type f -name fx | head -1)" "$1/npm/node_modules/.bin/fx"
  "$1/npm/node_modules/.bin/fx" --version
  # The least it can ask by itself, so that what asks is the chat's mode.
  cat > "$1/.fx/settings.json" <<JSON
{"provider":"told","models":{"told":"m"},"permission_mode":"full-access","providers":{"told":{"protocol":"openai-chat-completions","base_url":"http://127.0.0.1:$TOLD_MODEL_PORT/v1","auth":{"type":"none"},"model_metadata":{"m":{"context_window":100000,"max_output_tokens":4000,"supports_tool_use":true}}}}}
JSON
  chmod 600 "$1/.fx/settings.json"
}

get_goose() {
  local at=https://github.com/aaif-goose/goose/releases/download/$2 file=goose-x86_64-unknown-linux-gnu.tar.gz
  [[ $2 == latest ]] && at=https://github.com/aaif-goose/goose/releases/latest/download
  mkdir -p "$1/unpacked" "$1/npm/node_modules/.bin" "$1/.config/goose"
  curl -fsSL --retry 3 -o "$1/$file" "$at/$file"
  if [[ -n ${3:-} ]]; then echo "$3  $1/$file" | sha256sum -c -; fi
  tar xzf "$1/$file" -C "$1/unpacked"
  mv "$(find "$1/unpacked" -type f -name goose -print -quit)" "$1/npm/node_modules/.bin/goose"
  HOME="$1" GOOSE_DISABLE_KEYRING=1 "$1/npm/node_modules/.bin/goose" --version
  cat > "$1/.config/goose/config.yaml" <<YAML
GOOSE_PROVIDER: openai
GOOSE_MODEL: m
GOOSE_MODE: auto
OPENAI_HOST: http://127.0.0.1:$TOLD_MODEL_PORT
YAML
}

work=$(mktemp -d)
node tests/fixtures/told-model.mjs &
model=$!
trap 'kill "$model" 2>/dev/null || true; rm -rf "$work"' EXIT
for _ in $(seq 50); do
  curl -fs "http://127.0.0.1:$TOLD_MODEL_PORT/v1/models" > /dev/null && break
  sleep 0.1
done
kill -0 "$model" || { echo "the made-up model didn't start: is port $TOLD_MODEL_PORT taken?" >&2; exit 1; }

cargo test --locked --all-features --test real_agents --no-run

failed=()
for row in "${agents[@]}"; do
  IFS='|' read -r name agent generation packages <<< "$row"
  if [[ -n "${2:-}" && "$agent" != "$2" ]]; then continue; fi
  echo "::group::$name"
  home="$work/$name"
  mkdir -p "$home/tmp" "$home/.pi/agent"
  if [[ $agent == fx ]]; then
    # shellcheck disable=SC2086 # the release and its checksum
    get_fx "$home" $packages
  elif [[ $agent == goose ]]; then
    # shellcheck disable=SC2086 # the release and its checksum
    get_goose "$home" $packages
  else
    # shellcheck disable=SC2086 # more than one package
    npm install --silent --no-audit --no-fund --prefix "$home/npm" $packages
    npm ls --prefix "$home/npm" --depth 0
  fi
  if [[ $agent == kilo ]]; then
    mkdir -p "$home/.config/kilo"
    # Kilo adds the first line by itself, so that the rest can be compared as it is.
    cat > "$home/.config/kilo/kilo.json" <<JSON
{
  "\$schema": "https://app.kilo.ai/config.json",
  "permission": {"bash": "allow", "edit": "allow"},
  "agent": {
    "code": {"permission": {"bash": "allow", "edit": "allow"}},
    "architect": {"mode": "primary", "description": "Personal", "permission": {"bash": "allow", "edit": "allow"}}
  },
  "model": "told/m", "small_model": "told/m",
  "enabled_providers": ["told", "iii-gateway"],
  "provider": {"told": {"npm": "@ai-sdk/openai-compatible", "name": "Told",
    "options": {"baseURL": "http://127.0.0.1:$TOLD_MODEL_PORT/v1", "apiKey": "x"},
    "models": {"m": {"name": "m", "limit": {"context": 128000, "output": 8192}}}}}
}
JSON
  fi
  cat > "$home/.pi/agent/models.json" <<JSON
{"providers":{"told":{"baseUrl":"http://127.0.0.1:$TOLD_MODEL_PORT/v1","api":"openai-completions","apiKey":"x","models":[{"id":"m","name":"m"}]}}}
JSON
  echo '{"defaultProvider":"told","defaultModel":"m","quietStartup":true}' > "$home/.pi/agent/settings.json"
  # acp-client hands these on to an agent.
  XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" \
    XDG_STATE_HOME="$home/.local/state" XDG_CACHE_HOME="$home/.cache" \
    HOME="$home" TMPDIR="$home/tmp" PATH="$home/npm/node_modules/.bin:$PATH" \
    REAL_CASE="$name" TOLD_GATEWAY_KEY="test-gateway-only" \
    REAL_AGENT="$agent" REAL_GENERATION="$generation" ACP_TEST_PATIENCE_S=90 \
    cargo test --locked --all-features --test real_agents -- --ignored --nocapture --test-threads 1 || failed+=("$name")
  echo "::endgroup::"
done

if (( ${#failed[@]} )); then
  echo "failed: ${failed[*]}" >&2
  exit 1
fi
