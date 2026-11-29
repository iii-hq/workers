# libstdc++ emits the regex scanner as weak symbols shared by both string
# ABIs. ONNX Runtime is built with a different libstdc++ version and expects
# its own scanner layout. Give Whisper's private scanner types unique names.
function(voice_isolate_whisper_regex)
    target_compile_definitions(whisper PRIVATE
        _Scanner=VoiceWhisperRegexScanner
        _ScannerBase=VoiceWhisperRegexScannerBase)
endfunction()

function(voice_configure_whisper_vulkan)
    if(NOT TARGET ggml-vulkan)
        return()
    endif()

    # Patch the private build copy from whisper-rs-sys. Vulkan remains
    # available on machines with a loader and optional on CPU-only hosts.
    get_target_property(vulkan_dir ggml-vulkan SOURCE_DIR)
    set(source "${vulkan_dir}/ggml-vulkan.cpp")
    file(READ "${source}" code)
    set(original "${code}")
    string(FIND "${code}" "dlopen(\"libvulkan.so.1\"" patched_offset)
    if(patched_offset EQUAL -1)
        set(upstream "ggml_vk_default_dispatcher_instance.init(vkGetInstanceProcAddr);")
        string(FIND "${code}" "${upstream}" init_offset)
        if(init_offset EQUAL -1)
            message(FATAL_ERROR "Review the Vulkan loader integration for this whisper.cpp version")
        endif()
        string(REPLACE "#include <vulkan/vulkan.hpp>" "#include <vulkan/vulkan.hpp>\n#include <dlfcn.h>" code "${code}")
        string(REPLACE "vkGetInstanceProcAddr(" "ggml_vk_default_dispatcher().vkGetInstanceProcAddr(" code "${code}")
        string(REPLACE "${upstream}" [=[
    static const auto loader = dlopen("libvulkan.so.1", RTLD_LOCAL | RTLD_NOW);
    const auto get_proc = loader ? reinterpret_cast<PFN_vkGetInstanceProcAddr>(
        dlsym(loader, "vkGetInstanceProcAddr")) : nullptr;
    if (!get_proc || !get_proc(nullptr, "vkEnumerateInstanceVersion")) {
        throw std::runtime_error("Vulkan 1.2 loader unavailable");
    }
    ggml_vk_default_dispatcher_instance.init(get_proc);
]=] code "${code}")
    endif()
    foreach(entry IN ITEMS vkCmdCopyBuffer vkGetPhysicalDeviceFeatures2)
        string(REPLACE " ${entry}(" " ggml_vk_default_dispatcher().${entry}(" code "${code}")
    endforeach()
    if(NOT code STREQUAL original)
        file(WRITE "${source}" "${code}")
    endif()

    # Return a state initialization failure if Vulkan was selected but could
    # not start. The worker then reloads the context for CPU explicitly.
    set(source "${CMAKE_CURRENT_SOURCE_DIR}/src/whisper.cpp")
    file(READ "${source}" code)
    set(upstream "    ggml_backend_t backend_gpu = whisper_backend_init_gpu(params);")
    string(FIND "${code}" "if (params.use_gpu && !backend_gpu)" patched_offset)
    if(patched_offset EQUAL -1)
        string(FIND "${code}" "${upstream}" init_offset)
        if(init_offset EQUAL -1)
            message(FATAL_ERROR "Review Whisper state initialization for this whisper.cpp version")
        endif()
        string(REPLACE "${upstream}" [=[
    ggml_backend_t backend_gpu = nullptr;
    try {
        backend_gpu = whisper_backend_init_gpu(params);
    } catch (const std::exception & error) {
        WHISPER_LOG_WARN("%s: GPU initialization failed: %s\n", __func__, error.what());
    }
    if (params.use_gpu && !backend_gpu) {
        return {};
    }
]=] code "${code}")

        set(upstream "    if (!whisper_model_load(loader, *ctx)) {")
        string(FIND "${code}" "${upstream}" model_offset)
        if(model_offset EQUAL -1)
            message(FATAL_ERROR "Review Whisper model loading for this whisper.cpp version")
        endif()
        string(REPLACE "${upstream}" [=[
    bool model_loaded = false;
    try {
        model_loaded = whisper_model_load(loader, *ctx);
    } catch (const std::exception & error) {
        WHISPER_LOG_WARN("%s: model loading failed: %s\n", __func__, error.what());
    }
    if (!model_loaded) {
]=] code "${code}")
        file(WRITE "${source}" "${code}")
    endif()
endfunction()

if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND NOT VOICE_WHISPER_REGEX_DEFERRED)
    set(VOICE_WHISPER_REGEX_DEFERRED TRUE)
    cmake_language(DEFER CALL voice_isolate_whisper_regex)
    cmake_language(DEFER CALL voice_configure_whisper_vulkan)
endif()
