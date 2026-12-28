#!/bin/bash
# usage: build.sh full <arch> <sha> <test> | build.sh launcher <arch> <sha>
# The reference job builds only the base launcher; the candidate job builds all.
set -euo pipefail
phase=40
trap 'rc=$?; if (( rc != 0 )); then exit "$phase"; fi' EXIT
umask 077
cd /work
export CARGO_HOME=/work/cargo RUSTUP_HOME=/work/rustup RUSTUP_TOOLCHAIN=1.97.1 XDG_RUNTIME_DIR=/work/runtime XDG_CACHE_HOME=/work/cache CARGO_TARGET_DIR=/work/target
# The release form of a signed-door adapter: no dev self-sign, so only the
# signature files beside it admit its payloads (no effect on a v1 product).
export III_RELEASE_BUILD=1
[[ $(id -u) != 0 && $(id -un) == r7build ]]
[[ ( $# == 4 && $1 == full ) || ( $# == 3 && $1 == launcher ) ]]
mode=$1
shift
mkdir -m 700 "$XDG_RUNTIME_DIR"
phase=41
getent ahosts static.rust-lang.org >/dev/null
phase=42
curl --proto '=https' -fsS https://sh.rustup.rs -o rustup-init.sh
phase=43
bash rustup-init.sh -y --no-modify-path --profile minimal --default-toolchain "$RUSTUP_TOOLCHAIN" --target "$1-unknown-linux-musl"
export PATH="$CARGO_HOME/bin:$PATH"
phase=44
git init -q repo
cd repo
phase=45
git -c safe.directory=/source fetch --depth=1 /source "$2"
phase=46
git checkout -q --detach "$2"
[[ $(git rev-parse HEAD) == "$2" ]]
cd sandbox-libkrun
f=embed-init,integration-jail
[[ $1 != x86_64 ]] || f=embed-init,embed-libkrunfw,integration-vm
phase=47
cargo fetch --locked
phase=48
BUILD_TARGET="$1-unknown-linux-gnu" bash scripts/build-init.sh
# A signed-door product: its door, whose install is the root step, and EPOCH.
door() {
  if [[ -f crates/iii-door/EPOCH && ! -L crates/iii-door/EPOCH ]]; then
    install "$CARGO_TARGET_DIR/$1-unknown-linux-musl/release/iii-door" /out/iii-door
    install -m 0644 crates/iii-door/EPOCH /out/EPOCH
  fi
}
if [[ $mode == launcher ]]; then
  phase=55
  install "$CARGO_TARGET_DIR/$1-unknown-linux-musl/release/iii-jail" /out/iii-jail
  door "$1"
  exit 0
fi
phase=49
cargo build --locked --offline --features "$f" --bin sandbox-libkrun
phase=50
install "$CARGO_TARGET_DIR/debug/sandbox-libkrun" /out/adapter
phase=51
cargo test --locked --offline --features "$f" --lib --no-run --message-format=json > /work/test.json
phase=52
bin=$(jq -ser '[.[]|select(.reason=="compiler-artifact" and .target.name=="sandbox_libkrun" and .profile.test and .executable)|.executable]|if length==1 then first else error("ambiguous harness") end' /work/test.json)
phase=53
install "$bin" /out/harness
# Inventory only. This unit must be gone before the acceptance identity's
# runtime, placement and descriptors are created, let alone passed to the test.
phase=54
/out/harness --list --ignored --exact "$3" | grep -Fx "$3: test"
phase=55
install "$CARGO_TARGET_DIR/$1-unknown-linux-musl/release/iii-jail" /out/iii-jail
door "$1"
