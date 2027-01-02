#!/bin/sh
# Builds the worker: the page out of `../src/lib/ui.mjs`, where it stands between two backticks, and then the program.
set -e
cd "$(dirname "$0")"
mkdir -p dist
sed -n '/^export const INDEX_HTML = String.raw`/,$p' ../src/lib/ui.mjs | sed -e '1s/^[^`]*`//' -e '$s/`;$//' > dist/index.html
exec "${IIIC:-iiic}" build . "$@"
