#!/bin/bash
# Every gate of the workers that are written in iii, on their release builds. A change of the compiler passes this first:
# the Rust tests have found what no test in iii did.
#   III=<engine> IIIC=<compiler> RUST_BIN=<folder with the release builds of state, cron, provider-anthropic and llm-router> pilots.sh [worker..]
# The `state` tests need an engine that runs: III_ENGINE_WS_URL. All of it one after the other, since some share a port.
set -uo pipefail
top=$(cd "$(dirname "$0")/../.." && pwd); : "${III:?}" "${IIIC:?}" "${RUST_BIN:?}" "${III_ENGINE_WS_URL:?}"
export III IIIC III_TELEMETRY_ENABLED=false III_ENGINE_BIN=$III III_STATE_BIN=$RUST_BIN/state III_E2E_REQUIRE=1 STATE=$RUST_BIN/state ROUTER=$RUST_BIN/llm-router
# A test must not find another program under test than the one that was just built.
unset III_URL III_STATE_IN_III III_CRON_BIN III_PROVIDER_BIN; bad=0; log=$(mktemp -d)
say() { # name, command..: the line that counts
  local name=$1; shift
  if "$@" > "$log/$name" 2>&1; then echo "ok      $name: $(grep -E 'test result|[0-9]+ of [0-9]+' "$log/$name" | tail -1)"; else bad=$((bad + 1)); echo "FAILED  $name: $log/$name"; fi
}
[ $# -gt 0 ] || set -- state cron provider-anthropic
for w; do
  cd "$top/$w/iii"; rm -rf build; say "$w-build" "$IIIC" build .; say "$w-own" env III_RELEASE=1 "$IIIC" test .
  cd tests/rust
  for t in $(sed -n '/^\[\[test\]\]/,/^name/s/^name = "\(.*\)"/\1/p' Cargo.toml) $(ls tests | sed 's/\.rs$//'); do
    # It asks the Rust library for its functions; `functions` asks the worker.
    [ "$t" = e2e_state ] && skip=(--skip the_readme_lists_every_function_the_worker_registers) || skip=()
    say "$w-$t" cargo test --test "$t" -- "${skip[@]}"
  done
  cd ..; say "$w-live" env "RUST=$RUST_BIN/$w" python3 live.py
  if [ "$w" = state ]; then say "$w-contained" python3 contained.py; else for p in strict open; do say "$w-contained-$p" python3 contained.py "$p"; done; fi
done
echo "$bad failed"; [ "$bad" = 0 ]
