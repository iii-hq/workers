#!/bin/sh
# Checks the proofs, and that the real code does what the proven model does.
# LEAN is the program of Lean 4.27, or of a later one.
set -eu
cd "$(dirname "$0")"
lean=${LEAN:-lean}
out=$(mktemp -d)
trap 'rm -r "$out"' EXIT
"$lean" -DwarningAsError=true -o "$out/Queue.olean" Queue.lean
LEAN_PATH=$out "$lean" --run Check.lean queue.trace
