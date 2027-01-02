#!/bin/sh
# Builds the worker: its page and the client for the code of others first (`../ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -f ../ui/dist/iii-sdk-guest.mjs ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css ../ui/dist/iii-sdk-guest.mjs ../ui/dist/iii-sdk-guest-package.json dist/
exec "${IIIC:-iiic}" build . "$@"
