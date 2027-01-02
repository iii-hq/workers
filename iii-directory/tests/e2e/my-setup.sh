#!/usr/bin/env bash
# End-to-end test of `directory::mine::*` against a real engine with iii's
# released `memory`, `configuration` and `secrets`: who is asked, in which
# namespace, what their answers look like, and what they hold after a file was
# saved, taken over and taken back. Failures that cannot be made on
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
  if [ -n "$COMPOSE" ] && kill -INT "$COMPOSE" 2>/dev/null; then
    for _ in $(seq 60); do kill -0 "$COMPOSE" 2>/dev/null || break; sleep 0.5; done
    kill -KILL "$COMPOSE" 2>/dev/null && echo "the project did not stop within 30 s" >&2 || true
  fi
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
  # memory needs the first four.
  state: { worker: "package://state", version: "0.24.6" }
  queue: { worker: "package://queue", version: "0.22.11" }
  session-manager: { worker: "package://session-manager", version: "1.7.6" }
  llm-router: { worker: "package://llm-router", version: "1.8.0" }
  memory: { worker: "package://memory", version: "0.3.36" }
  secrets: { worker: "package://secrets", version: "0.2.9" }
  iii-directory:
    worker: path://./worker
    working_dir: .
    scripts: { run: worker/iii-directory }
    config_override: { registry_search: false, auto_download: false }
YAML

call() { timeout "${WITHIN:-15}" "$III" call --engine "ws://127.0.0.1:$PORT" "$1" --json "$2" || { echo "$1 gave no answer" >&2; return 1; }; }
(cd "$S" && exec "$III" compose --up -f worker-compose.yaml) >"$T/log" 2>&1 </dev/null & COMPOSE=$!
# The first time it downloads the workers.
up() { WITHIN=4 call "$1" '{}' >/dev/null 2>&1; }
missing() { for f in directory::mine::list memory::bank::list secrets::list configuration::list; do up "$f" || { echo "$f"; return; }; done; }
SECONDS=0; WAITS="$(missing)"
while [ -n "$WAITS" ]; do
  if [ "$SECONDS" -gt 240 ] || ! kill -0 "$COMPOSE" 2>/dev/null; then
    tail -n 60 "$T/log"; echo "after $SECONDS s still no answer from $WAITS"; exit 1
  fi
  sleep 1; WAITS="$(missing)"
done
echo "up after $SECONDS s"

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

# What the workers and the disk hold, by the words in it.
holds() {
  jq -n --argjson rules "$(call memory::rule::list '{}')" --argjson memories "$(call memory::list '{}')" \
    --argjson settings "$(call configuration::get '{"id":"default-memory"}')" \
    --arg skill "$(cat "$HOME/.agents/skills/mine/SKILL.md" 2>/dev/null)" --arg agent "$(cat "$HOME/.iii/agents/reviewer.md" 2>/dev/null)" \
    '{rules: ($rules.rules | map({(.name): .content}) | add), memories: ($memories.memories | map(.text) | sort),
      inject: $settings.value.inject_memories, skill: $skill, agent: $agent}'
}
PASSWORD="made up for this test"
SAVED="$(holds)"
LIST="$(call directory::mine::save "$(jq -n --argjson list "$LIST" --arg p "$PASSWORD" '{ids: [$list.items[].id], password: $p}')")"
right "everything comes into the file" '.items == 8 and .left_out == []'
FILE="$(jq -r .file <<<"$LIST")"
with_file() { jq -n --arg f "$FILE" --arg p "$PASSWORD" "{file: \$f, password: \$p} + ($1)"; }

# Another iii: one thing changed, the others gone.
call memory::rule::set '{"name":"keep-it-short","content":"lion","expected":"zebra"}' >/dev/null
call memory::rule::set '{"name":"learned","content":"","expected":"- zebra"}' >/dev/null
ONE="$(call memory::list '{}' | jq -r '.memories[] | select(.text == "zebra one") | .id')"
call memory::delete "$(jq -n --arg id "$ONE" '{id: $id}')" >/dev/null
call configuration::set "$(jq '{id:"default-memory",value}' "$T/memory.json")" >/dev/null
rm -r "$HOME/.agents/skills/mine" "$HOME/.iii/agents/reviewer.md"
BEFORE="$(holds)"

LIST="$(call directory::mine::look "$(with_file '{}')")"
states() { echo "[.rows[] | select(.state == \"$1\") | .id] | sort"; }
right "what is missing is new" "($(states new)) == [\"agent:reviewer\", \"learned_instructions\", \"memory:zebra one\", \"setting:memory:inject_memories\", \"skill:mine\"]"
right "what has other words differs" "($(states differs)) == [\"instruction:keep-it-short\"]"
right "what is here is the same" "($(states same)) == [\"memory:zebra two\"]"
LOOKED="$LIST"; LIST="$(jq -n --argjson a "$BEFORE" --argjson b "$(holds)" '$a == $b')"
right "a look changes nothing" '.'

LIST="$(call directory::mine::take "$(with_file "$(jq '{ids: [.rows[].id], sum}' <<<"$LOOKED")")")"
right "all six are taken" '.taken == 6 and .left == []'
BACK="$(jq -c '{id: .way_back}' <<<"$LIST")"
LIST="$(jq -n --argjson a "$SAVED" --argjson b "$(holds)" '[$a, $b]')"
right "the workers hold what was saved" '.[0] == .[1]'

LIST="$(call directory::mine::back "$BACK")"
right "all six are taken back" '.taken == 6 and .left == []'
LIST="$(jq -n --argjson a "$BEFORE" --argjson b "$(holds)" '[$a, $b]')"
right "the workers hold what was there before" '.[0] == .[1]'
exit "$FAILED"
