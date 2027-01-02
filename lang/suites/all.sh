#!/bin/bash
# Every suite of both repositories, in both states, from a bare machine to the two RESULTS.md. As root:
#
#   III=<clone of iii-hq/iii> WORKERS=<clone of iii-hq/workers> bash all.sh
#
# Done once, a later commit takes the same command. What failed beside others runs again alone, so that a busy machine is not a fault.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bash "$here/setup.sh" || exit
for state in original iii; do
  python3 "$here/run.py" --state $state
  python3 "$here/run.py" --state $state --failed -j 1
  echo "${SUITES_WORK:-/work}/results/$state/RESULTS.md"
done
