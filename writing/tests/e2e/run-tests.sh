#!/usr/bin/env bash
# Builds the real workers and runs the end-to-end test of writing on a real
# engine. Needs cargo, pnpm (the state worker embeds its pages) and an iii
# engine: III_ENGINE_BIN, or iii on the PATH. The model is made up, so no key.
set -euo pipefail

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
III_ENGINE_BIN="${III_ENGINE_BIN:-$(command -v iii || true)}"
if [[ "$III_ENGINE_BIN" != /* || ! -x "$III_ENGINE_BIN" ]]; then
  echo 'Set III_ENGINE_BIN to the absolute path of an iii engine' >&2
  exit 1
fi

# One target directory builds what the workers share once.
export CARGO_TARGET_DIR="$repo/target/writing-e2e"
bin="$CARGO_TARGET_DIR/debug"
export III_ENGINE_BIN
export III_STATE_BIN="$bin/state"
export LLM_ROUTER_BIN="$bin/llm-router"
export PROVIDER_OPENAI_BIN="$bin/provider-openai"
# The workers must not find a person's own key or project.
unset OPENAI_API_KEY III_URL III_NAMESPACE III_CONFIG_NAME III_COMPOSE_DIR

cargo build --locked --manifest-path "$repo/state/Cargo.toml" --bin state
for worker in llm-router provider-openai; do
  # Without their pages: nothing here opens one.
  cargo build --locked --manifest-path "$repo/$worker/Cargo.toml" --bin "$worker" \
    --no-default-features
done
cargo test --locked --manifest-path "$repo/writing/Cargo.toml" --test e2e -- --ignored --nocapture
