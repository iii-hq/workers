#!/usr/bin/env bash
# End-to-end test of `directory::mine::list` against a real engine with iii's
# released `memory`, `configuration` and `secrets`: who is asked, in which
# namespace, and what their answers look like. Failures that cannot be made on
# demand are in src/functions/mine_tests.rs.
#
#   cargo build && tests/e2e/my-setup.sh       # from iii-directory/
#   III=~/.local/bin/iii PORT=27710 tests/e2e/my-setup.sh
#
# Everything it makes is in a folder of its own, its home folder too, and goes
# at the end.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
III="${III:-$(command -v iii || echo "$HOME/.local/bin/iii")}"; PORT="${PORT:-27710}"
PROGRAM="${PROGRAM:-$HERE/target/debug/iii-directory}"
command -v jq >/dev/null || { echo "jq is required"; exit 1; }
[ -x "$III" ] && [ -x "$PROGRAM" ] || { echo "no engine ($III) or no worker ($PROGRAM)"; exit 1; }

T="$(mktemp -d)"; S="$T/project"; export HOME="$T/home" III_TELEMETRY_ENABLED=false
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME III_URL III_ENGINE_WS_URL III_NAMESPACE
COMPOSE=""
teardown() {
  [ -z "$COMPOSE" ] || { kill -INT "$COMPOSE" 2>/dev/null || true; wait "$COMPOSE" 2>/dev/null || true; }
  rm -rf -- "$T"
}
trap teardown EXIT

skill() { mkdir -p "$1"; printf -- '---\nname: %s\ndescription: Made up.\n---\n\nzebra\n' "$(basename "$1")" > "$1/SKILL.md"; }
skill "$HOME/.agents/skills/mine"; skill "$S/.agents/skills/theirs"
mkdir -p "$S/worker" "$HOME/.iii/agents"; cp "$PROGRAM" "$S/worker/iii-directory"
printf -- '---\nname: reviewer\ndescription: Made up.\n---\n\nzebra\n' > "$HOME/.iii/agents/reviewer.md"
cat > "$S/worker-compose.yaml" <<YAML
namespace: default
startup_timeout: 300s
stop_timeout: 5s
engine: { url: "ws://127.0.0.1:$PORT" }
containers:
  state: { worker: "package://state" }
  queue: { worker: "package://queue" }
  memory: { worker: "package://memory" }
  secrets: { worker: "package://secrets" }
  iii-directory:
    worker: path://./worker
    working_dir: .
    scripts: { run: worker/iii-directory }
    config_override: { registry_search: false, auto_download: false }
YAML

call() { timeout 15 "$III" call --engine "ws://127.0.0.1:$PORT" "$1" --json "$2"; }
(cd "$S" && exec "$III" compose --up -f worker-compose.yaml) >"$T/log" 2>&1 </dev/null & COMPOSE=$!
up() { call directory::mine::list '{}' && call memory::bank::list '{}' && call secrets::list '{}'; }
for _ in $(seq 180); do up >/dev/null 2>&1 && break; sleep 2; done
up >/dev/null || { tail -n 60 "$T/log"; echo "the workers did not come up"; exit 1; }

FAILED=0
right() { if jq -e "$2" <<<"$LIST" >/dev/null; then echo "ok   $1"; else echo "FAIL $1"; FAILED=1; fi; }
names() { echo "[.items[] | select(.kind == \"$1\") | .name]"; }

LIST="$(call directory::mine::list '{}')"
right "every worker was asked and answered" '.unread == []'
right "untouched settings are not listed" "$(names setting) == []"

call memory::rule::set '{"name":"keep-it-short","content":"zebra"}' >/dev/null
call memory::rule::set '{"name":"learned","content":"- zebra"}' >/dev/null
call memory::save '{"text":"zebra one"}' >/dev/null; call memory::save '{"text":"zebra two"}' >/dev/null
TOKEN="$(cat "$HOME/.config/iii/secrets/manager.token")"
call secrets::set "$(jq -n --arg t "$TOKEN" '{name:"DEMO_KEY",value:"made-up-zebra",manager_token:$t}')" >/dev/null
call configuration::get '{"id":"default-memory"}' > "$T/memory.json"
call configuration::set "$(jq '{id:"default-memory",value:(.value | .inject_memories |= not)}' "$T/memory.json")" >/dev/null

LIST="$(call directory::mine::list '{}')"
right "instructions" "$(names instruction) == [\"keep-it-short\"]"
right "what was learned stands apart" "$(names learned_instructions) == [\"learned\"]"
right "memories, as their number" '[.items[] | select(.kind == "memories") | .count] == [2]'
right "the person's skill, not the project's" "$(names skill) == [\"mine\"]"
right "the person's agent" "$(names agent) == [\"reviewer\"]"
right "the one changed setting" '[.items[] | select(.kind == "setting") | [.worker, .name, .entry]] == [["memory", "inject_memories", "default-memory"]]'
right "secrets by name" "$(names secret) == [\"DEMO_KEY\"]"
right "still everybody answers" '.unread == []'
right "no contents" '[tostring | contains("zebra")] == [false]'
exit "$FAILED"
