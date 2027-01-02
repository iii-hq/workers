#!/bin/sh
# Builds the worker: its settings page first (`../ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css dist/
cp ../model-manifest.json .
exec "${IIIC:-iiic}" build . "$@"
