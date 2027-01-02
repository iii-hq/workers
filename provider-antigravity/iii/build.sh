#!/bin/sh
# Builds the worker: its page is written by hand (`../assets`), so it is only copied.
set -e
cd "$(dirname "$0")"
mkdir -p dist
cp ../assets/page.js ../assets/styles.css dist/
exec "${IIIC:-iiic}" build . "$@"
