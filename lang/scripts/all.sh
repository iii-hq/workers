#!/bin/bash
# The archives for all four machines, from one Linux machine:
#   all.sh <toolchain of this machine> <tcc source> <out folder> <lang folder of the iii repository>
# The toolchain is what scripts/toolchain.sh of that folder makes.
# zig comes from PyPI, by version and hash. What a Mac's linker asks for of the system are only names (stubs.py).
set -euo pipefail
tools=$(realpath "$1") tcc=$(realpath "$2") out=$(realpath -m "$3") iii=$(realpath "$4"); here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; export III_TOOLCHAIN=$tools CARGO_INCREMENTAL=0; dir=${CARGO_TARGET_DIR:-$here/../target}
wheel() { # platform, folder
  python3 -m pip download -q --no-deps --only-binary=:all: --platform "$1" -d "$work/w$2" --require-hashes -r <(grep -- "$1" "$here/zig.txt" | sed 's/ *# .*//')
  mkdir -p "$work/$2"; python3 -I -m zipfile -e "$work/w$2"/*.whl "$work/$2"; chmod +x "$work/$2/ziglang/zig"; rm -r "$work/w$2"
}
wheel manylinux2014_x86_64 host & wheel manylinux2014_aarch64 larm & wheel macosx_13_0_arm64 marm & wheel macosx_13_0_x86_64 mx64 & wait
for m in host larm marm mx64; do [ -x "$work/$m/ziglang/zig" ] || { echo "error: zig for $m is not there" >&2; exit 1; }; done
zig=$work/host/ziglang/zig
# cc of a target: without what only gcc has
cat > "$work/cc" <<C
#!/bin/bash
a=(); for x in "\$@"; do case "\$x" in --target=*|-Wl,--fix-cortex-a53-843419) ;; -lgcc_s|-lgcc_eh) a+=(-lunwind);; *) a+=("\$x");; esac; done
exec $zig cc -target \$ZT "\${a[@]}"
C
chmod +x "$work/cc"
one() { # triple, zig's name of it, more flags for the linker
  local u=${1//-/_}
  env "ZT=$2" "CC_$u=$work/cc" "CARGO_TARGET_${u^^}_LINKER=$work/cc" RUSTFLAGS="${3:-}" cargo build --release --manifest-path "$here/../Cargo.toml" --target "$1" --target-dir "$dir"
}
rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin
one x86_64-unknown-linux-gnu x86_64-linux-gnu.2.28
one aarch64-unknown-linux-gnu aarch64-linux-gnu.2.28
python3 "$here/stubs.py" "$work/fw"; fw="-Clink-arg=-F$work/fw -Clink-arg=-L$work/fw"
one aarch64-apple-darwin aarch64-macos.12.0 "$fw"
one x86_64-apple-darwin x86_64-macos.12.0 "$fw"
# tcc for arm64, and its little library, which a tcc of this machine makes
cp -r "$tcc" "$work/tcc"; python3 "$iii/scripts/tcc-arm64.py" "$work/tcc"; cp -r "$work/tcc" "$work/cross"
(cd "$work/cross" && ./configure --extra-cflags="-O2 -w" > /dev/null && make -s cross-arm64) > "$work/said" 2>&1 || { tail -20 "$work/said"; exit 1; }
(cd "$work/tcc" && { ./configure --cpu=aarch64 --cc="$zig cc -target aarch64-linux-musl -O2" --extra-cflags=-w --config-musl=no || true; } > /dev/null 2>&1; make -s tcc) > "$work/said" 2>&1 || { tail -20 "$work/said"; exit 1; }
for m in larm marm mx64; do mkdir -p "$work/t$m"; cp -r "$tools"/linux-* "$tools/zig" "$work/t$m/"; cp "$work/$m/ziglang/zig" "$work/t$m/zig/zig"; done
mkdir "$work/tlarm/tcc"; cp "$work/tcc/tcc" "$work/tcc/COPYING" "$work/tlarm/tcc/"; cp "$work/cross/arm64-libtcc1.a" "$work/tlarm/tcc/libtcc1.a"; cp -r "$work/tcc/include" "$work/tlarm/tcc/"
pack() { "$here/package.sh" "$dir/$1/release/lang" "$2" "$1" "$out"; }
pack x86_64-unknown-linux-gnu "$tools"; pack aarch64-unknown-linux-gnu "$work/tlarm"; pack aarch64-apple-darwin "$work/tmarm"; pack x86_64-apple-darwin "$work/tmx64"
sed "s#@FROM@#${III_LANG_FROM:-.}#" "$here/install.sh" > "$out/install.sh"
