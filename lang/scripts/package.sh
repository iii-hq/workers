#!/bin/bash
# One archive with the compiler and all that it needs, as a worker for the registry and as a command:
#   package.sh <iiic> <toolchain of that machine> <target triple> <out folder>
set -euo pipefail
exe=$1 tools=$2 target=$3 out=$(realpath -m "$4"); here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; mkdir -p "$work/lang" "$out"
cp "$exe" "$work/lang/lang"; cp "$here/iii.worker.yaml" "$work/lang/"
cp -r "$tools" "$work/lang/toolchain"; chmod -R u+w "$work/lang"; chmod 755 "$work/lang/lang" "$work/lang/toolchain/zig/zig"
# Same input, same bytes.
tar -C "$work/lang" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - . | gzip -9n > "$out/lang-$target.tar.gz"
(cd "$out" && sha256sum "lang-$target.tar.gz" > "lang-$target.sha256"); ls -sh "$out/lang-$target.tar.gz"
