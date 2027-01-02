#!/bin/sh
# Builds the worker: its pages first (`../ui`, `../native-ui`, when they are not built yet), and then the program.
set -e
cd "$(dirname "$0")"
built() { [ -f "../$1/dist/$2" ] || (cd "../$1" && pnpm install --frozen-lockfile && pnpm build); }
built ui page.js
built native-ui native.js
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css ../native-ui/dist/native.js dist/
exec "${IIIC:-iiic}" build . "$@"
