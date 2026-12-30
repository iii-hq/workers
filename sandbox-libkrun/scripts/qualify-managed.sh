#!/usr/bin/env bash
# No standalone runner: only the reviewed base provisions the peer and verifier.
printf '%s\n' 'This test requires the pinned base workflow; see .github/platform-ci/README.md.' >&2
exit 1
