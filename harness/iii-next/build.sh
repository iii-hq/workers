#!/bin/sh
# Builds the worker, with the prompt and the commit that go into the program.
set -e
cd "$(dirname "$0")"
mkdir -p dist
cp ../prompts/default.txt dist/default-prompt.txt
printf %s "${GIT_SHA:-$(git describe --always --dirty --exclude "*" --abbrev=40 2>/dev/null || echo unknown)}" > dist/commit.txt
exec "${IIIC:-iiic}" build "$@" .
