#!/bin/sh
# Runs the tests in flow.iii: `with` stands in only for functions that are in a mesh/ folder, and a build must not see these.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
there=$(mktemp -d)
trap 'rm -rf "$there"' EXIT
mkdir "$there/context"
cp -r "$here/iii.worker.yaml" "$here/src" "$here/dist" "$here/prompts" "$here/tests/mesh" "$there/context"
cp "$here/tests/flow.iii" "$there/context/src"
# More orders than these make the two ends of a stream in one process turn for ever.
"${IIIC:-iiic}" test "$there/context" --orders=1 "$@"
