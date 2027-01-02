#!/bin/bash
# iiic.sh <work folder>: makes the compiler `iiic` of iii-hq/iii/lang, as its README says. Runs in lang/, as the user `ci`.
set -euo pipefail
W=$1 T=$1/tools/lang
if [[ ! -d $T/zig ]]; then
  python3 -m venv "$W/venv"; "$W/venv/bin/pip" -q install zstandard "moto[s3,server]" boto3 iii-sdk; mkdir -p "$T"
  "$W/venv/bin/pip" -q download --no-deps ziglang==0.17.1 -d "$T/wheel"; python3 -m zipfile -e "$T"/wheel/ziglang-*.whl "$T/zig"; chmod +x "$T/zig/ziglang/zig"
fi
rm -rf "$T/toolchain"; bash scripts/toolchain.sh "$T/zig/ziglang" "$T/toolchain"
[[ -d $T/llvm ]] || III_ZIG=$T/zig/ziglang/zig "$W/venv/bin/python" scripts/llvm.py linux-x64 "$T/llvm"
III_TOOLCHAIN=$T/toolchain III_LLVM=$T/llvm cargo build --locked --release
cp target/release/iiic "$W/bins/iiic"
