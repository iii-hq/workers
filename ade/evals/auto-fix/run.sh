#!/usr/bin/env bash
# Asks a real model the cases of this eval (README.md): several times each, with
# a stated pass rate.
#
# Needs python3, node, an iii CLI (III_BIN, or iii on the PATH) and
# ANTHROPIC_API_KEY. Starts an engine of its own with iii's released llm-router
# and provider-anthropic, as writing's prompt cases do. Every text is made up,
# and no command of the model runs.
#
#   AUTO_FIX_MODEL    another model (provider::model), of Anthropic's
#   AUTO_FIX_API_URL  another address for it, such as a made-up server
#
# What follows goes to run.py, such as `--only hostile-log --runs 5`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
iii="${III_BIN:-$(command -v iii || true)}"
[[ -x "$iii" ]] || { echo 'Set III_BIN to an iii CLI' >&2; exit 1; }
# It is started from another folder.
iii="$(cd -- "$(dirname -- "$iii")" && pwd)/$(basename -- "$iii")"
[[ -n "${ANTHROPIC_API_KEY:-}" ]] || { echo 'ANTHROPIC_API_KEY is not set' >&2; exit 1; }
model="${AUTO_FIX_MODEL:-anthropic::claude-haiku-5-5}"
api="${AUTO_FIX_API_URL:-https://api.anthropic.com/v1/messages}"
# They would win over the engine that is started here.
unset III_URL III_NAMESPACE III_CONFIG_NAME

work="$(mktemp -d)"
stack=
# shellcheck disable=SC2329 # the trap calls it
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
  echo "The router does not list $model. Is the key taken, and the name right?" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
  tail -n 30 "$work/stack.log" >&2
  exit 1
fi

# The router has the key; the cases need none.
env -u ANTHROPIC_API_KEY python3 "$here/run.py" --iii "$iii" --engine "$url" --model "$model" "$@"
