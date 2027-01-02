#!/bin/sh
# Builds the worker: its pages first (`../ui`, `../native-ui`, when they are not built yet), and then the program.
set -e
cd "$(dirname "$0")"
for app in ui native-ui; do
  [ -d "../$app/dist" ] || (cd "../$app" && pnpm install --frozen-lockfile && pnpm build)
done
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css ../native-ui/dist/native.js ../native-ui/dist/native.widgets.json dist/
exec "${IIIC:-iiic}" build . "$@"
