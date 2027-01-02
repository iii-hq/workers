#!/bin/bash
# in-iii.sh <work folder> [worker..]: builds the workers written in iii, in an order in which each finds what it imports. Runs in the
# workers repository, as the user `ci`. What does not build is named, and the rest goes on.
set -uo pipefail
W=$1; shift; export IIIC=$W/bins/iiic PATH=$W/bins:$PATH; out=$W/bins/in-iii; mkdir -p "$out/stack" "$W/logs/in-iii"
[[ $# -gt 0 ]] && list=("$@") || mapfile -t list < <(ls -d */iii/iii.worker.yaml | cut -d/ -f1)
one() { rm -rf "$1/iii/build/$1"; { if [[ -f $1/iii/build.sh ]]; then sh "$1/iii/build.sh" || return; fi; [[ -x $1/iii/build/$1 ]] || "$IIIC" build "$1/iii"; } > "$W/logs/in-iii/$1.log" 2>&1 && cp "$1/iii/build/$1" "$out/$1" && echo "built $1"; }
export -f one; export W out
printf '%s\n' "${list[@]}" | xargs -P 3 -I{} bash -c 'one {} || echo "does not build: {}"'
for t in */iii/tests/*/iii.worker.yaml; do t=${t%/iii.worker.yaml}; "$IIIC" build "$t" > "$W/logs/in-iii/$(echo "$t" | tr / _).log" 2>&1 || echo "does not build: $t"; done
# The harness stack, as `make -C harness integration-run` wants it: the workers in iii, and the program that plays the scenarios.
for w in queue iii-directory session-manager context-manager cron state harness; do cp "$out/$w" "$out/stack/" || echo "the stack lacks $w"; done
# Two scenarios keep their rows in SQLite, which the database in iii does not open.
cp "$W/bins/database" "$W/bins/harness-integration" "$out/stack/"
