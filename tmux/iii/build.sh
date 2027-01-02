#!/bin/sh
# Builds the worker: its page first (`../ui`, when it is not built yet), and then the program.
set -e
cd "$(dirname "$0")"
[ -d ../ui/dist ] || (cd ../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p dist
cp ../ui/dist/styles.css ../ui/dist/xterm.js dist/
# The output of a terminal comes straight from the worker `shell`, which calls the terminal `session_id` and not `terminal_id`.
sed 's/if(\([A-Za-z_$][A-Za-z0-9_$]*\)||typeof \([A-Za-z_$][A-Za-z0-9_$]*\)?\.terminal_id!="string")return;/\2=\2\&\&{...\2,terminal_id:\2.terminal_id??\2.session_id};&/' ../ui/dist/page.js > dist/page.js
grep -q 'terminal_id??' dist/page.js || { echo "build.sh: the page reads its output in another way now; see README.md" >&2; exit 1; }
[ "$1" = --page ] && exit 0
exec "${IIIC:-iiic}" build . "$@"
