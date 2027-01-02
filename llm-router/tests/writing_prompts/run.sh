#!/usr/bin/env bash
# The prompt cases with a real model, once with the editorial rules and once
# without them. The first run has to pass and the second has to fail: if it
# passes too, the cases don't notice the rules. Then the verdicts on a goal, once.
#
# Needs cargo, node, an iii CLI (III_BIN, or iii on the PATH) and
# ANTHROPIC_API_KEY. Starts an engine of its own with iii's released llm-router
# and provider-anthropic. About 390 short calls; every text is made up.
#
#   WRITING_MODEL        another model (provider::model), of Anthropic's
#   WRITING_API_URL      another address for it, such as a made-up server
#   WRITING_PROMPTS_BIN  the test, already built
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
iii="${III_BIN:-$(command -v iii || true)}"
[[ -x "$iii" ]] || { echo 'Set III_BIN to an iii CLI' >&2; exit 1; }
[[ -n "${ANTHROPIC_API_KEY:-}" ]] || { echo 'ANTHROPIC_API_KEY is not set' >&2; exit 1; }
model="${WRITING_MODEL:-anthropic::claude-haiku-5-5}"
# They would win over the engine that is started here.
unset III_URL III_NAMESPACE III_CONFIG_NAME
api="${WRITING_API_URL:-https://api.anthropic.com/v1/messages}"

summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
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
  echo "The router does not list $model. Is the key taken, and the name right?" | tee -a "$summary"
  tail -n 30 "$work/stack.log" >&2
  exit 1
fi

cases() { # cases NAME TEST [VARIABLE=VALUE]: writes what it says to NAME.txt
  local name="$1" test="$2"
  shift 2
  local run=(cargo test --locked --manifest-path "$here/../../Cargo.toml" --test writing_prompts \
    --no-default-features --)
  [[ -z "${WRITING_PROMPTS_BIN:-}" ]] || run=("$WRITING_PROMPTS_BIN")
  # The router has the key; the test needs none.
  env -u ANTHROPIC_API_KEY "$@" III_URL="$url" III_NAMESPACE=default WRITING_MODEL="$model" \
    "${run[@]}" "$test" --ignored --nocapture 2>&1 | tee "$work/$name.txt"
}
result=0
cases with real_models_pass_the_cases WRITING_WITHOUT_RULES=0 || { result=1; echo 'The prompts do not hold.' >&2; }
if cases without real_models_pass_the_cases WRITING_WITHOUT_RULES=1; then
  result=1
  echo 'It passes without the rules too: the cases do not notice them.' >&2
fi
cases verdicts real_models_judge_the_cases WRITING_WITHOUT_RULES=0 || { result=1; echo 'The verdicts on a goal do not hold.' >&2; }
# Where a run stopped, or the model didn't answer each time, nothing is known
# about the rules, and a failure is no sign that the cases notice them.
for name in with without; do
  grep -q 'texts passed$' "$work/$name.txt" || { result=1; echo "The run $name the rules says nothing." >&2; }
done
grep -q 'verdicts right$' "$work/verdicts.txt" || { result=1; echo 'The run of the verdicts says nothing.' >&2; }

failed() { # failed NAME: how often each case of that run failed
  sed -n 's/.*FAILED \([^:]*\): .*/- \1/p' "$work/$1.txt" | sort | uniq -c | sed 's/^ *\([0-9]*\) - \(.*\)/- \2: \1 of 3 failed/'
}
{
  echo '## The writing prompts with a real model'
  for name in with without; do
    echo
    grep -h 'texts passed$' "$work/$name.txt" || echo "The run $name the rules says nothing: it stopped, or not every text was written."
    failed "$name"
  done
  echo
  grep -h 'verdicts right$' "$work/verdicts.txt" || echo 'The run of the verdicts says nothing: it stopped, or not every verdict was given.'
  failed verdicts
} | tee -a "$summary"
exit "$result"
