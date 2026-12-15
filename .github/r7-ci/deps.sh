#!/bin/bash
# Trusted sources only; the candidate tree is not mounted in this service.
set -euo pipefail
phase=31
trap 'rc=$?; if (( rc != 0 )); then exit "$phase"; fi' EXIT
umask 022
[[ $(id -u) != 0 && $(id -un) == r7deps ]]
cd /deps
if [[ $1 == peer ]]; then
  phase=32
  /usr/bin/musl-gcc -std=c11 -D_POSIX_C_SOURCE=200809L -Wall -Wextra -Werror -O2 -static /infra/peer.c -o /deps/peer
  /usr/bin/musl-gcc -std=c11 -Wall -Wextra -Werror -O2 -static /infra/ns-reference.c -o /deps/ns-reference
  exit 0
fi
[[ $1 == live-folder ]]
mkdir -m 0700 tmp
export TMPDIR=/deps/tmp
if [[ $1 == live-folder ]]; then
  phase=33
  getent ahosts files.pythonhosted.org >/dev/null
  phase=34
  /usr/bin/python3 -I -m venv --system-site-packages /deps/env
  phase=35
  /deps/env/bin/python -I -m pip --isolated install --no-index --require-hashes \
    --no-build-isolation --no-deps --no-cache-dir --target /deps/site \
    --requirement /infra/python-requirements.txt
fi
