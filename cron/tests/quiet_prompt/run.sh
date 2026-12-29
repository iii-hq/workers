#!/usr/bin/env bash
# The quiet run's instruction with a real model.
#
# Needs cargo, node, an iii CLI (III_BIN, or iii on the PATH) and
# ANTHROPIC_API_KEY. Starts an engine of its own with iii's released llm-router
# and provider-anthropic. 60 short calls; every text is made up.
#
#   QUIET_MODEL       another model (provider::model), of Anthropic's
#   QUIET_API_URL     another address for it, such as a made-up server
#   QUIET_PROMPT_BIN  the test, already built
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
iii="${III_BIN:-$(command -v iii || true)}"
[[ -x "$iii" ]] || { echo 'Set III_BIN to an iii CLI' >&2; exit 1; }
[[ -n "${ANTHROPIC_API_KEY:-}" ]] || { echo 'ANTHROPIC_API_KEY is not set' >&2; exit 1; }
model="${QUIET_MODEL:-anthropic::claude-haiku-5-5}"
api="${QUIET_API_URL:-https://api.anthropic.com/v1/messages}"
# They would win over the engine that is started here.
unset III_URL III_NAMESPACE III_CONFIG_NAME

summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
work="$(mktemp -d)"
stack=
# shellcheck disable=SC2317,SC2329 # only the trap below calls it; older versions say it by line
finish() {
  if [[ -n "$stack" ]] && kill -TERM "$stack" 2>/dev/null; then
    wait "$stack" || true
  fi
  rm -rf -- "$work"
}
trap finish EXIT

port="$(node -e 'const s = require("net").createServer().listen(0, "127.0.0.1", () => { console.log(s.address().port); s.close() })')"
# The key stays in the environment: this file never has it.
cat > "$work/worker-compose.yaml" <<YAML
namespace: default
startup_timeout: 180s
stop_timeout: 10s
engine:
  url: ws://127.0.0.1:$port
containers:
  state:
    worker: package://state
    version: "0.23.5"
  llm-router:
    worker: package://llm-router
    version: "1.7.4"
    start_after: [state]
    config_override:
      providers:
        anthropic:
          api_url: $api
  provider-anthropic:
    worker: package://provider-anthropic
    version: "1.4.4"
    start_after: [llm-router, state]
YAML
(cd "$work" && exec "$iii" compose --up -f worker-compose.yaml) > "$work/stack.log" 2>&1 &
stack=$!
url="ws://127.0.0.1:$port"
for _ in $(seq 180); do
  kill -0 "$stack" 2>/dev/null || break
  listed="$("$iii" call --engine "$url" router::models::list --json '{}' 2>/dev/null || true)"
  if [[ "$listed" == *"\"${model#*::}\""* ]]; then
    ready=1
    break
  fi
  sleep 1
done
if [[ -z "${ready:-}" ]]; then
  echo "The router does not list $model. Is the key taken, and the name right?" | tee -a "$summary"
  tail -n 30 "$work/stack.log" >&2
  exit 1
fi

run=(cargo test --locked --manifest-path "$here/../../Cargo.toml" --test quiet_prompt --)
[[ -z "${QUIET_PROMPT_BIN:-}" ]] || run=("$QUIET_PROMPT_BIN")
result=0
# The router has the key; the test needs none.
env -u ANTHROPIC_API_KEY III_URL="$url" III_NAMESPACE=default QUIET_MODEL="$model" \
  "${run[@]}" --ignored --nocapture 2>&1 | tee "$work/said.txt" || result=1
# No count, no result, however the test ended.
grep -q 'findings were lost$' "$work/said.txt" || result=1
{
  echo '## A quiet scheduled run with a real model'
  grep 'findings were lost$' "$work/said.txt" || echo 'It says nothing: the run stopped, or not every call was answered.'
  sed -En 's/^(LOST|NOT QUIET|NOT ANSWERED|LOOKS FURTHER) ([^:]*).*/- \2: \1/p' "$work/said.txt" | sort | uniq -c
} | tee -a "$summary"
exit "$result"
