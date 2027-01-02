#!/bin/sh
# Builds the worker: its console page first (`../ui`, when it is not built yet), then its default prompt, and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css dist/
cp ../prompts/default.txt dist/default-prompt.txt
exec "${IIIC:-iiic}" build . "$@"
