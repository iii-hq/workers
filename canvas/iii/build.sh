#!/bin/sh
# Builds the worker: its screens first (`../native-ui`, when they are not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../native-ui/dist ] || (cd ../native-ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../native-ui/dist/native.js ../native-ui/dist/native.widgets.json ../src/check/measure.js ../src/check/tools.js dist/
exec "${IIIC:-iiic}" build . "$@"
