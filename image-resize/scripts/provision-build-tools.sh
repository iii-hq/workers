#!/bin/sh
# What a CI runner lacks to compile image-resize's libjpeg-turbo: cmake, and
# NASM, the assembler of its x86-64 SIMD. The build fails without NASM instead
# of producing a codec without SIMD. The ARM targets need the C compiler alone.
set -eu

case "$(uname -s)" in
    Linux)
        sudo apt-get update -qq
        sudo apt-get install -y -qq --no-install-recommends cmake nasm
        ;;
    Darwin)
        command -v cmake >/dev/null || brew install cmake
        command -v nasm >/dev/null || brew install nasm
        ;;
    MINGW* | MSYS*)
        # The hosted Windows image ships cmake. Chocolatey leaves nasm.exe off PATH.
        choco install nasm -y --no-progress
        echo 'C:\Program Files\NASM' >> "$GITHUB_PATH"
        ;;
    *)
        echo "image-resize: no build tools known for $(uname -s)" >&2
        exit 1
        ;;
esac
