#!/bin/sh
# The guide and the pages come from the original worker: build its `ui` and `native-ui` first.
set -e
cd "$(dirname "$0")"
mkdir -p skills dist
cp ../skills/plan-codes.md skills/plan-codes.md
for p in ui native-ui; do [ -d "../$p/dist" ] && mkdir -p "dist/$p" && cp -R "../$p/dist/." "dist/$p/"; done
