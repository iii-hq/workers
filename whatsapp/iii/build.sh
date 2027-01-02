#!/bin/sh
# Builds the worker. Its page is in `../assets`, built from `../ui` with `make ui`.
set -e
cd "$(dirname "$0")"
mkdir -p dist
cp ../assets/page.js ../assets/styles.css dist/
exec "${IIIC:-iiic}" build . "$@"
