#!/usr/bin/env bash
# Builds what the control-plane e2e suite runs next to the control plane, and
# copies every binary into one folder:
#
#   control-plane/tests/e2e/build.sh <bin-dir>
#
# Then:  E2E_BIN_DIR=<bin-dir> cargo test --release --test e2e -- --test-threads=1
#
# The suite starts these binaries itself (no compose, no registry), so it runs
# the same on a developer machine, on the dev EC2 and in GitHub Actions. The
# UIs are never served, so each worker's embedded UI is a stub bundle.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
bin_dir=${1:?usage: build.sh <bin-dir>}
mkdir -p "$bin_dir"
bin_dir=$(cd "$bin_dir" && pwd)

# One target directory for every crate: they share most of their dependencies.
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$bin_dir/.target}
export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-0}
export CARGO_INCREMENTAL=${CARGO_INCREMENTAL:-0}
export SKIP_UI_BUILD=1
# `E2E_LOCKED=` lets a developer build with a lockfile that is out of date.
locked=${E2E_LOCKED---locked}

"$here/ui-stubs.sh"

# worker:bin, built in the dev profile (they are the subject's surroundings,
# not what the overhead run measures).
for entry in queue:queue state:state session-manager:session-manager \
  context-manager:context-manager harness:harness ide:ide workflow:workflow system:system; do
  worker=${entry%%:*}
  echo "[e2e-build] $worker"
  cargo build $locked --manifest-path "$repo/$worker/Cargo.toml" --bin "${entry##*:}"
  cp "$CARGO_TARGET_DIR/debug/${entry##*:}" "$bin_dir/"
done

echo "[e2e-build] fake_provider"
cargo build $locked --manifest-path "$repo/crates/activity/Cargo.toml" \
  --example fake_provider --features testing
cp "$CARGO_TARGET_DIR/debug/examples/fake_provider" "$bin_dir/"
echo "[e2e-build] done: $(ls "$bin_dir" | tr '\n' ' ')"
