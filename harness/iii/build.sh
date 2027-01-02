#!/bin/sh
# Builds the worker: its console page first (`../ui`, when it is not built yet), then its default prompt, and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css dist/
cp ../prompts/default.txt dist/default-prompt.txt
printf %s "${GIT_SHA:-$(git describe --always --dirty --exclude "*" --abbrev=40 2>/dev/null || echo unknown)}" > dist/commit.txt
exec "${IIIC:-iiic}" build . "$@"
