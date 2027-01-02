#!/bin/sh
# Runs the tests in flow.iii: `with` stands in only for functions that are in a mesh/ folder, and a build must not see these.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
there=$(mktemp -d)
trap 'rm -rf "$there"' EXIT
mkdir "$there/copilot"
cp -r "$here/iii.worker.yaml" "$here/src" "$here/icon.svg" "$here/tests/mesh" "$there/copilot"
cp "$here/tests/flow.iii" "$there/copilot/src"
"${IIIC:-iiic}" test "$there/copilot" "$@"
