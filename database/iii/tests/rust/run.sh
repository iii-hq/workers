#!/bin/sh
# The tests of the Rust worker, as they are, against the worker in iii on a live engine:  III_TEST_ENGINE_URL=ws://.. ./run.sh [cargo test's own]
# Build `../../build/database` and `sqlite` first. Its answers are only ever written in Rust, and here they have to be read
# too, so `real` is a copy of the Rust worker in which every type goes both ways.
set -e
cd "$(dirname "$0")"
rm -rf real.new; mkdir -p real.new; cp -r ../../../src ../../../Cargo.toml real.new/
sed -i '/^\[workspace\]/d' real.new/Cargo.toml
sed -i -E 's#path = "\.\./crates#path = "../../../../../crates#' real.new/Cargo.toml
find real.new/src/handlers real.new/src/transaction.rs real.new/src/handle.rs real.new/src/connector.rs real.new/src/ssh.rs real.new/src/driver/mod.rs real.new/src/pool/mod.rs real.new/src/row_changes -name '*.rs' | while read -r f; do
  sed -i -E '/^#\[derive\(/{/Serialize/{/Deserialize/b;s/Serialize/Serialize, serde::Deserialize/;b};/Deserialize/s/Deserialize/serde::Serialize, Deserialize/}' "$f"
done
rm -rf real; mv real.new real
ln -sfn ../../../../crates crates
[ -e ../../../ui/dist ] || (cd ../../../ui && pnpm install --frozen-lockfile && pnpm build)
mkdir -p real/ui && cp -r ../../../ui/dist real/ui/
sed -i "s/^version = .*/$(grep -m1 ^version real\/Cargo.toml)/" Cargo.toml # `health` tells it
exec cargo test "$@"
