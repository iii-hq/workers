#!/usr/bin/env bash
# Evidence only, not host setup. The existing CI invocation (architecture alone)
# exercises the no-grant baseline. On an explicitly trusted runner, from this crate:
#   bash scripts/qualify-managed.sh x86_64 --live-folder
# This selects ONLY the same-instance publisher grant. A successful baseline,
# ordinary VM/jail boot or compile is not evidence for it. No fallback or skips.
# Both lanes: non-root with matching IDs, no capabilities, pre-delegated cgroup v2
# cpu/memory/pids (writable sibling leaves, memory.swap.max and cgroup.kill).
# x86_64: accessible KVM and permitted unprivileged user/mount namespace setup.
# arm64: tun, namespaces, overlayfs and the matching profiled jail launcher.
# Live: use a disposable, trusted, non-root service identity. The provider
# checks a private / and sole /iii-note-project tmpfs mount (root of that fs,
# rw,nodev,noexec,nosuid; mode 0711 owned by service UID:GID), no aliases or
# unexpected submounts, and private /iii-note-state (0700; fresh for this test).
# Requires statx unique mount IDs, /usr/bin/fusermount3 with authorized
# allow_other, /dev/fuse, and pinned system pyfuse3 3.4.0/trio 0.27.0.
# Do not provision, reset an existing store, or attest a mount here. The private
# manager must return real start and stop receipts and exit after issuer drain;
# versions that only return placement and refuse start intentionally fail.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
die() { printf '%s\n' "$*" >&2; exit 1; }
bundle=
if [[ $# == 3 && $2 == --build-live-bundle ]]; then
  bundle=$3
  [[ $bundle == /* && ! -e $bundle && ! -L $bundle ]] || die 'expected a fresh bundle destination'
  set -- "$1" --live-folder
fi
[[ $# == 1 || ( $# == 2 && $2 == --live-folder ) ]] || die 'usage: qualify-managed.sh ARCH [--live-folder | --build-live-bundle ABSOLUTE_DEST]'
[[ $(uname -s) == Linux && $(uname -m) == "$1" && $EUID != 0 ]] || die 'expected a matching non-root Linux runner'
case "$1" in
  x86_64) features=embed-init,embed-libkrunfw,integration-vm ;;
  aarch64) features=embed-init,integration-jail ;;
  *) die 'unsupported runner architecture' ;;
esac
scenario=selected_managed_lifecycle
if [[ $# == 2 ]]; then scenario=selected_managed_live_folder; fi
scratch=$(mktemp -d)
# Never descend into a possibly active provisioned mount, even after a timeout.
trap 'rc=$?; if (( rc == 0 )); then rm -rf --one-file-system -- "$scratch"; else printf "Qualification failed; retained private scratch: %s\n" "$scratch" >&2; fi' EXIT
mkdir -m 700 "$scratch"/{home,cache,config,data,state,runtime,tmp}
clean=(env -i PATH=/usr/bin:/bin HOME="$scratch/home" TMPDIR="$scratch/tmp" XDG_RUNTIME_DIR="$scratch/runtime" XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data")
# Use the CI job's prebuilt musl init/jail and verified firmware. Build scripts
# check dep-info freshness and SHA256SUMS. Do not build substitutes or install targets.
build=("${clean[@]}" PATH="$PATH" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}")
if [[ -n ${RUSTUP_TOOLCHAIN:-} ]]; then build+=(RUSTUP_TOOLCHAIN="$RUSTUP_TOOLCHAIN"); fi
"${build[@]}" rustc --edition=2024 --target "$1-unknown-linux-musl" -C linker=rust-lld -C opt-level=s tests/fixtures/sealed_peer.rs -o "$scratch/peer"
"${build[@]}" cargo build --locked --offline --features "$features" --bin sandbox-libkrun --message-format=json > "$scratch/bin.jsonl"
adapter=$(jq -ser 'map(select(.reason == "compiler-artifact" and .target.name == "sandbox-libkrun" and .target.kind == ["bin"] and .executable != null)) | if length == 1 then .[0].executable else error("expected one adapter binary") end' "$scratch/bin.jsonl")
"${build[@]}" cargo test --locked --offline --features "$features" --lib --no-run --message-format=json > "$scratch/build.jsonl"
test_bin=$(jq -ser 'map(select(.reason == "compiler-artifact" and .target.name == "sandbox_libkrun" and .profile.test and .executable != null)) | if length == 1 then .[0].executable else error("expected one library test artifact") end' "$scratch/build.jsonl")
case_name="worker_vm::sealed_start::platform_tests::$scenario"
run=("${clean[@]}" SEALED_TEST_ADAPTER="$adapter" SEALED_TEST_PEER="$scratch/peer")
"${run[@]}" "$test_bin" --ignored --exact "$case_name" --list | grep -Fx "$case_name: test"
if [[ -n $bundle ]]; then
  mkdir -m 700 -- "$bundle"
  install -m 755 "$adapter" "$bundle/adapter"
  install -m 755 "$test_bin" "$bundle/harness"
  install -m 755 "$scratch/peer" "$bundle/peer"
  install -m 755 "${CARGO_TARGET_DIR:-$PWD/target}/$1-unknown-linux-musl/release/iii-jail" "$bundle/iii-jail"
  exit 0
fi
"${run[@]}" timeout -k 5s 110s "$test_bin" --ignored --exact "$case_name" --test-threads 1
