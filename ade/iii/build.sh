#!/bin/sh
# Builds the worker: the console (`../web`) and its own pages (`../ui`) first, when they are not built yet, and then the program.
# The console stays a folder beside the program, `dist/web`: see the README.
set -e
cd "$(dirname "$0")"
for app in web ui; do
  [ -d "../$app/dist" ] || (cd "../$app" && pnpm install --frozen-lockfile && pnpm build)
done
mkdir -p dist
cp ../ui/dist/config-form.js ../ui/dist/catalog-page.js ../ui/dist/workspace-proposal.js ../ui/dist/styles.css dist/
rm -rf dist/web
cp -R ../web/dist dist/web
exec "${IIIC:-iiic}" build . "$@"
