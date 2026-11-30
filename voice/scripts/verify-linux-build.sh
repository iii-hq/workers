#!/bin/sh
set -eu

binary=$1
profile=$(dirname "$binary")
dependencies=$(readelf -d "$binary")
case "$dependencies" in
    *libvulkan.so*) echo "Voice must start without the Vulkan loader" >&2; exit 1 ;;
    *libonnxruntime.so*|*libcuda.so*|*libcudnn.so*) echo "Voice must start without CUDA or a shared ONNX Runtime" >&2; exit 1 ;;
esac

set -- "$profile"/build/whisper-rs-sys-*/out/lib/libwhisper.a
test "$#" -eq 1 && test -f "$1" || {
    echo "Expected one Whisper archive. Clean whisper-rs-sys and rebuild Voice." >&2
    exit 1
}
archive=$1
cache="$(dirname "$(dirname "$archive")")/build/CMakeCache.txt"
grep -Fx 'GGML_NATIVE:BOOL=OFF' "$cache"
for feature in SSE42 AVX AVX2 FMA F16C BMI2; do
    grep -Fx "GGML_$feature:BOOL=ON" "$cache"
done

symbols=$(nm -C --defined-only "$archive")
if printf '%s\n' "$symbols" | grep -E 'basic_regex|regex_(traits|iterator|match|search|error)|std::__detail::_(Scanner|Compiler|Executor)'; then
    echo "Whisper must not link libstdc++ regex templates into Voice" >&2
    exit 1
fi
