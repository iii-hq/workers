#!/usr/bin/env bash
# Builds the guest init (crates/iii-init), the jail launcher (iii-jail) and the
# signed door (crates/iii-door) as static musl binaries into
# ${CARGO_TARGET_DIR:-target}/<musl triple>/release/, where
# crates/iii-filesystem/build.rs picks them up for `--features embed-init`
# (iii-jail and iii-door on a Linux host only).
#
# Usage: BUILD_TARGET=<host target triple> scripts/build-init.sh
# The guest always runs Linux, so only the arch of BUILD_TARGET matters
# (x86_64-unknown-linux-gnu and x86_64-apple-darwin both give x86_64 init).
set -euo pipefail

# Run from the crate root so .cargo/config.toml (rust-lld linker) applies.
cd "$(dirname "$0")/.."

case "${BUILD_TARGET:?set BUILD_TARGET to the host target triple}" in
  x86_64-*) triple=x86_64-unknown-linux-musl ;;
  aarch64-*) triple=aarch64-unknown-linux-musl ;;
  *) echo "unsupported BUILD_TARGET: $BUILD_TARGET" >&2; exit 1 ;;
esac

rustup target add "$triple"
cargo build --locked -p iii-init -p iii-door --release --target "$triple"
for bin in iii-init iii-jail iii-door; do
  out="${CARGO_TARGET_DIR:-target}/$triple/release/$bin"
  test -s "$out"
  echo "built $out"
done
