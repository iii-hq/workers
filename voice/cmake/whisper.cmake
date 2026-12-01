# Voice supplies neither prompt text nor token-suppression regexes. Omit these
# native paths to keep libstdc++ regex template symbols out of libwhisper.
function(voice_remove_whisper_regex)
    set(source "${CMAKE_CURRENT_SOURCE_DIR}/src/whisper.cpp")
    file(READ "${source}" code)
    if(code MATCHES "Voice omits regex")
        return()
    endif()

    set(tokenizer "static std::vector<whisper_vocab::id> tokenize(")
    set(after_tokenizer "\n//\n// interface implementation\n")
    string(FIND "${code}" "${tokenizer}" start)
    string(FIND "${code}" "${after_tokenizer}" end)
    if(start EQUAL -1 OR end LESS start)
        message(FATAL_ERROR "Review the Whisper tokenizer integration for this whisper.cpp version")
    endif()
    math(EXPR length "${end} - ${start}")
    string(SUBSTRING "${code}" ${start} ${length} old_tokenizer)
    string(REPLACE "${old_tokenizer}" [=[
// Voice omits regex and does not provide a text prompt.
static std::vector<whisper_vocab::id> tokenize(const whisper_vocab &, const std::string &) {
    return {};
}
]=] code "${code}")

    string(FIND "${code}" "        // suppress any tokens matching a regular expression" start)
    string(FIND "${code}" "        // suppress non-speech tokens" end)
    if(start EQUAL -1 OR end LESS start)
        message(FATAL_ERROR "Review Whisper regex suppression for this whisper.cpp version")
    endif()
    math(EXPR length "${end} - ${start}")
    string(SUBSTRING "${code}" ${start} ${length} suppression)
    string(REPLACE "${suppression}" "" code "${code}")
    string(REPLACE "#include <regex>\n" "" code "${code}")
    file(WRITE "${source}" "${code}")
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
        throw std::runtime_error("Vulkan loader cannot report its API version");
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

    # Keep CPU requests away from the Vulkan driver. Rust calls this only
    # when an embedded request prefers automatic device selection.
    set(registry "${CMAKE_CURRENT_SOURCE_DIR}/ggml/src/ggml-backend-reg.cpp")
    file(READ "${registry}" code)
    if(NOT code MATCHES "voice_whisper_register_vulkan")
        set(upstream "        register_backend(ggml_backend_vk_reg());")
        string(FIND "${code}" "${upstream}" registry_offset)
        if(registry_offset EQUAL -1)
            message(FATAL_ERROR "Review Vulkan registry initialization for this ggml version")
        endif()
        string(REPLACE "${upstream}" "" code "${code}")
        string(APPEND code [=[

extern "C" void voice_whisper_register_vulkan() {
    static const bool initialized = [] {
        try {
            ggml_backend_register(ggml_backend_vk_reg());
            return true;
        } catch (const std::exception & error) {
            GGML_LOG_WARN("Whisper Vulkan registration failed: %s\n", error.what());
            return false;
        }
    }();
    (void) initialized;
}
]=])
        file(WRITE "${registry}" "${code}")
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

if(NOT VOICE_WHISPER_CONFIGURED)
    set(VOICE_WHISPER_CONFIGURED TRUE)
    # Keep the same CPU target with or without SOURCE_DATE_EPOCH.
    set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
    set(voice_x86_simd OFF)
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND CMAKE_SYSTEM_PROCESSOR MATCHES "^(x86_64|amd64|AMD64)$")
        set(voice_x86_simd ON)
    endif()
    foreach(feature IN ITEMS SSE42 AVX AVX2 FMA F16C BMI2)
        set(GGML_${feature} ${voice_x86_simd} CACHE BOOL "" FORCE)
    endforeach()

    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        cmake_language(DEFER CALL voice_remove_whisper_regex)
        cmake_language(DEFER CALL voice_configure_whisper_vulkan)
    endif()
endif()
