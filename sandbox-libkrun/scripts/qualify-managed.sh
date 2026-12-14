#!/usr/bin/env bash
# No standalone runner: only the reviewed base provisions the peer and verifier.
printf '%s\n' 'R7 requires the pinned base workflow; see .github/r7-ci/README.md.' >&2
exit 1
