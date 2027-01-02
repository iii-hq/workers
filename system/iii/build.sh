#!/bin/sh
# Builds the worker: its native app first (`../native-ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../native-ui/dist ] || (cd ../native-ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../native-ui/dist/native.js ../native-ui/dist/native.widgets.json dist/
exec "${IIIC:-iiic}" build . "$@"
