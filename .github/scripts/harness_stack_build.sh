#!/usr/bin/env bash
# Build the worker binaries the cache did not have: the harness stack's, or any
# others named.
#
#   harness_stack_build.sh --profile ci|release --bin-dir DIR BINARY...
#
# Profile `ci` is the release profile without LTO and with sixteen codegen
# units: the same optimization level and code paths, four to five times faster
# to compile. `release` is what ships. Both keep one entry per binary.
set -euo pipefail

profile='' bin_dir='' build=()
while (($#)); do
  case "$1" in
    --profile) profile=${2:?}; shift 2 ;;
    --bin-dir) bin_dir=${2:?}; shift 2 ;;
    -*) echo "unknown argument: $1" >&2; exit 2 ;;
    *) build+=("$1"); shift ;;
  esac
done
[[ -n "$bin_dir" ]] || { echo '--bin-dir is required' >&2; exit 2; }
case "$profile" in
  ci) export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 ;;
  release) ;;
  *) echo '--profile must be ci or release' >&2; exit 2 ;;
esac
((${#build[@]})) || { echo 'every binary is prebuilt'; exit 0; }

cd "$(git rev-parse --show-toplevel)"
mkdir -p "$bin_dir"
bin_dir=$(realpath "$bin_dir")

# The frontends each binary embeds, its own and those of the workers it is
# built on (fp embeds harness/ui), are already among the inputs of its key.
mapfile -t needs < <(
  python3 .github/scripts/ci_cache.py key --profile "$profile" "${build[@]}" \
    | jq -r '.worker as $binary | .inputs | keys[] | select(test("^(?!crates/|packages/)[^/]+/(web|ui|native-ui)$")) | "\($binary):\(.)"'
)
# The whole workspace: ade/web also type-checks sources of other workers' UIs,
# which no filter by dependency installs.
if ((${#needs[@]})); then
  pnpm install --frozen-lockfile
fi

# With sccache each worker has its own target directory and they compile at
# once, sharing dependencies through the cache. Without it, one directory is
# faster than compiling every shared dependency once per worker.
shared=1
[[ "${RUSTC_WRAPPER:-}" != sccache ]] || shared=''
# BUILD_JOBS comes from outside: this file is part of every binary's key, and how
# many compile at once changes none of them.
make --no-print-directory --jobs "${BUILD_JOBS:-$(nproc)}" --output-sync=target \
  --file .github/scripts/harness_stack.mk \
  BUILD="${build[*]}" NEEDS="${needs[*]-}" BIN_DIR="$bin_dir" SHARED="$shared" \
  TARGET="$PWD/target/integration-build"
