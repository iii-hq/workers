#!/usr/bin/env bash
# Runs tests/real on the real @cursor/sdk: no account, a made-up key, and no
# network once npm has brought the library. Linux only.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n "s/^export const SDK_VERSION = '\(.*\)'$/\1/p" src/library.ts)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
npm install --ignore-scripts --no-audit --no-fund --loglevel=error --prefix "$work/sdk" "@cursor/sdk@$version"
node build.mjs
run=(env "REAL_CURSOR_SDK=$work/sdk" "HOME=$work" "TMPDIR=$work" "PATH=$PATH" "$(command -v node)" node_modules/vitest/vitest.mjs run --config tests/real/vitest.config.ts)
# A network of its own, which has none. Where a user may not make one, as root.
if unshare -rn true 2> /dev/null; then
  unshare -rn "${run[@]}"
else
  sudo unshare -n -- sudo -u "$(id -un)" "${run[@]}"
fi
