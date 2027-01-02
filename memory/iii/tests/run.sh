#!/bin/sh
# Runs the tests in flow.iii: `with` stands in only for functions that are in a mesh/ folder, and a build must not see these.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
there=$(mktemp -d)
trap 'rm -rf "$there"' EXIT
mkdir "$there/it"
cp -r "$here/iii.worker.yaml" "$here/src" "$here/dist" "$here/tests/mesh" "$there/it"
cp "$here/tests/flow.iii" "$there/it/src"
"${IIIC:-iiic}" test "$there/it" "$@"
