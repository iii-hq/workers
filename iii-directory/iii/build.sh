#!/bin/sh
# Builds the worker: its page first (`../ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css ../prompts/iii-minimal.md ../prompts/iii.md dist/
cp ../../kits/base/agents/default.md dist/default.md
exec "${IIIC:-iiic}" build . "$@"
