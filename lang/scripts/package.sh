#!/bin/bash
# One archive with the compiler, which is one file, as a worker for the registry and as a command:
#   package.sh <iiic> <target triple> <out folder>
set -euo pipefail
exe=$1 target=$2 out=$(realpath -m "$3"); here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; mkdir -p "$work/lang" "$out"
cp "$exe" "$work/lang/lang"; cp "$here/iii.worker.yaml" "$work/lang/"
chmod 755 "$work/lang/lang"
# Same input, same bytes.
tar -C "$work/lang" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - . | gzip -9n > "$out/lang-$target.tar.gz"
(cd "$out" && sha256sum "lang-$target.tar.gz" > "lang-$target.sha256"); ls -sh "$out/lang-$target.tar.gz"
