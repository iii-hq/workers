#!/bin/bash
# The archives for all four machines, from one Linux machine:
#   all.sh <out folder> <lang folder of the iii repository>
# LLVM comes from conda-forge (scripts/llvm.py of that folder), and is a part of the compiler. zig only makes the
# compiler: it comes from PyPI, by version and hash. What a Mac's linker asks for of the system are only names (stubs.py).
set -euo pipefail
out=$(realpath -m "$1") iii=$(realpath "$2"); here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; export III_TOOLCHAIN=$work/tools CARGO_INCREMENTAL=0; dir=${CARGO_TARGET_DIR:-$here/../target}
wheel() { # platform, folder
  python3 -m pip download -q --no-deps --only-binary=:all: --platform "$1" -d "$work/w$2" --require-hashes -r <(grep -- "$1" "$here/zig.txt" | sed 's/ *# .*//')
  mkdir -p "$work/$2"; python3 -I -m zipfile -e "$work/w$2"/*.whl "$work/$2"; chmod +x "$work/$2/ziglang/zig"; rm -r "$work/w$2"
}
wheel manylinux2014_x86_64 host
zig=$work/host/ziglang/zig; export III_ZIG=$zig
bash "$iii/scripts/toolchain.sh" "$work/host/ziglang" "$work/tools"
# What is there stays: III_LLVMS can name a folder that is kept.
llvm=${III_LLVMS:-$work/llvm}; mkdir -p "$llvm"
for m in linux-x64 linux-arm64 macos-arm64 macos-x64; do [ -e "$llvm/$m/libiiillvm.a" ] || python3 "$iii/scripts/llvm.py" "$m" "$llvm/$m"; done
# cc of a target: without what only gcc has
cat > "$work/cc" <<C
#!/bin/bash
a=(); for x in "\$@"; do case "\$x" in --target=*|-Wl,--fix-cortex-a53-843419) ;; -lgcc_s|-lgcc_eh) a+=(-lunwind);; *) a+=("\$x");; esac; done
exec $zig cc -target \$ZT "\${a[@]}"
C
chmod +x "$work/cc"
one() { # triple, its name here, zig's name of it, more flags for the linker
  local u=${1//-/_}
  env "III_LLVM=$llvm/$2" "ZT=$3" "CC_$u=$work/cc" "CARGO_TARGET_${u^^}_LINKER=$work/cc" RUSTFLAGS="${4:-}" cargo build --release --manifest-path "$here/../Cargo.toml" --target "$1" --target-dir "$dir"
}
rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin
one x86_64-unknown-linux-gnu linux-x64 x86_64-linux-gnu.2.28
one aarch64-unknown-linux-gnu linux-arm64 aarch64-linux-gnu.2.28
python3 "$here/stubs.py" "$work/fw"; fw="-Clink-arg=-F$work/fw -Clink-arg=-L$work/fw"
one aarch64-apple-darwin macos-arm64 aarch64-macos.12.0 "$fw"
one x86_64-apple-darwin macos-x64 x86_64-macos.12.0 "$fw"
for t in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin; do "$here/package.sh" "$dir/$t/release/lang" "$t" "$out"; done
sed "s#@FROM@#${III_LANG_FROM:-.}#" "$here/install.sh" > "$out/install.sh"
