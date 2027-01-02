#!/bin/sh
# Builds the worker: its page first (`../ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../.. && pnpm --filter @iii-workers/onboarding-ui... install --frozen-lockfile && pnpm --filter @iii-workers/onboarding-ui run build)
mkdir -p dist
cp ../ui/dist/page.js ../ui/dist/styles.css dist/
exec "${IIIC:-iiic}" build . "$@"
