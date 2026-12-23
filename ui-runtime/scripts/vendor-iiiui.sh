#!/usr/bin/env bash
# Copies the VM's C code from the iii app's checkout into vendor/, byte for byte, and writes
# vendor/MANIFEST.sha256 (the app's commit, then one "sha256  path" line per file).
#
#   scripts/vendor-iiiui.sh <app-checkout>
#
# The app's native/ is the canonical copy (projects/worker-ui-on-engine D2 in the app repository): never
# edit vendor/ by hand; change native/ in the app, then run this. `cargo test` checks the files against the
# manifest (tests/vendor_manifest.rs).
set -euo pipefail

app=${1:?usage: $0 <app-checkout>}
native=$app/native
[ -f "$native/iiiui/iiiui.h" ] || { echo "error: $native/iiiui/iiiui.h not found" >&2; exit 2; }
here=$(cd "$(dirname "$0")/.." && pwd)
out=$here/vendor

rm -rf "$out/iiiui" "$out/quickjs" "$out/windows"
mkdir -p "$out/iiiui" "$out/quickjs" "$out/windows/sys"
cp "$native"/iiiui/iiiui.c "$native"/iiiui/iiiui_host.c "$native"/iiiui/iiiui_bin.c \
   "$native"/iiiui/iiiui.h "$native"/iiiui/iiiui_internal.h "$out/iiiui/"
# Every file of the engine's folder: the five sources native/Package.swift compiles, their headers, the
# license, the version and the changelog.
cp "$native"/third_party/quickjs/* "$out/quickjs/"
# The pthread.h and sys/time.h QuickJS takes from a Unix, for a Windows build (build.rs).
cp "$native"/windows/pthread.h "$out/windows/"
cp "$native"/windows/sys/time.h "$out/windows/sys/"

commit=$(git -C "$app" rev-parse HEAD)
# Dirty when the files copied are not the commit's: one changed, staged, untracked or ignored, or one of the
# commit's that the copy lacks (deleted: the engine's folder is copied whole; a missing iiiui file stops cp).
copied=$(cd "$out" && find iiiui quickjs windows -type f | sed -e 's|^iiiui/|native/iiiui/|' \
  -e 's|^quickjs/|native/third_party/quickjs/|' -e 's|^windows/|native/windows/|')
committed=$(git -C "$app" ls-tree --name-only HEAD native/third_party/quickjs/)
# shellcheck disable=SC2086 # one path per word: the names have no spaces
dirty=$(git -C "$app" status --porcelain --ignored --untracked-files=all -- $copied $committed)
[ -z "$dirty" ] || commit="$commit+dirty"
{
  echo "# app $commit (native/iiiui, native/third_party/quickjs, native/windows)"
  (cd "$out" && find iiiui quickjs windows -type f | LC_ALL=C sort | xargs sha256sum)
} > "$out/MANIFEST.sha256"
echo "vendored $(grep -vc '^#' "$out/MANIFEST.sha256") files from the app at $commit"
