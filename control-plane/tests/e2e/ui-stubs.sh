#!/usr/bin/env bash
# Stub bundles for the UIs the workers embed (nothing in the suite serves
# them), so `SKIP_UI_BUILD=1` builds find their assets. Existing files stay.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
stub() { # stub <dir> <file>...
  local dir=$1
  shift
  mkdir -p "$repo/$dir/dist"
  for file in "$@"; do
    [ -e "$repo/$dir/dist/$file" ] && continue
    case $file in
      *.json) echo '[]' ;; # an empty list of widget declarations
      *) echo 'export default {};' ;;
    esac >"$repo/$dir/dist/$file"
  done
}
for worker in harness workflow state context-manager control-plane; do
  stub "$worker/ui" page.js styles.css
done
stub ide/ui page.js styles.css xterm.js
# The native app for the iii app of each worker of the stack that has one.
for worker in queue state session-manager context-manager harness ide workflow system; do
  if [ -d "$repo/$worker/native-ui" ]; then
    stub "$worker/native-ui" native.js native.widgets.json
  fi
done

