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

# whisper-rs-sys reuses its private source tree on reconfigure. Recognize both
# the pinned upstream text and our replacement; fail loudly on source drift.
function(voice_patch text before after)
    string(FIND "${${text}}" "${after}" patched)
    if(patched EQUAL -1)
        string(FIND "${${text}}" "${before}" offset)
        if(offset EQUAL -1)
            message(FATAL_ERROR "Review the whisper.cpp integration; missing: ${before}")
        endif()
        string(REPLACE "${before}" "${after}" result "${${text}}")
        set(${text} "${result}" PARENT_SCOPE)
    endif()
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
    if(MSVC)
        # whisper-rs-sys passes vulkan-1.lib to link.exe. Without references no
        # import object is pulled in. Forbid direct Vulkan calls at compile time.
        target_compile_definitions(ggml-vulkan PRIVATE VK_NO_PROTOTYPES VULKAN_HPP_ENABLE_DYNAMIC_LOADER_TOOL=0)
        # cmake-rs supplies CMAKE_CXX_FLAGS. Keep C++ stack unwinding enabled
        # for the native fallback paths and allow large Vulkan-Hpp objects.
        foreach(target IN ITEMS whisper ggml ggml-vulkan)
            target_compile_options(${target} PRIVATE "$<$<COMPILE_LANGUAGE:CXX>:/EHsc>")
        endforeach()
        target_compile_options(ggml-vulkan PRIVATE /bigobj)

        # The generator quotes its input/output paths but not the executable
        # when building the CreateProcessA command line for glslc.
        set(generator "${vulkan_dir}/vulkan-shaders/vulkan-shaders-gen.cpp")
        file(READ "${generator}" gen)
        set(original_gen "${gen}")
        voice_patch(gen [=[GLSLC = args["--glslc"];]=] [=[GLSLC = "\"" + args["--glslc"] + "\"";]=])
        if(NOT gen STREQUAL original_gen)
            file(WRITE "${generator}" "${gen}")
        endif()
        set(loader [=[
    static const auto loader = LoadLibraryExW(L"vulkan-1.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const auto get_proc = loader ? reinterpret_cast<PFN_vkGetInstanceProcAddr>(
        GetProcAddress(loader, "vkGetInstanceProcAddr")) : nullptr;]=])
    else()
        voice_patch(code "#include <vulkan/vulkan.hpp>" "#include <vulkan/vulkan.hpp>\n#include <dlfcn.h>")
        set(loader [=[
    static const auto loader = dlopen("libvulkan.so.1", RTLD_LOCAL | RTLD_NOW);
    const auto get_proc = loader ? reinterpret_cast<PFN_vkGetInstanceProcAddr>(
        dlsym(loader, "vkGetInstanceProcAddr")) : nullptr;]=])
    endif()
    string(FIND "${code}" "${loader}" patched_offset)
    if(patched_offset EQUAL -1)
        string(REPLACE "vkGetInstanceProcAddr(" "ggml_vk_default_dispatcher().vkGetInstanceProcAddr(" code "${code}")
        set(upstream "ggml_vk_default_dispatcher_instance.init(vkGetInstanceProcAddr);")
        voice_patch(code "${upstream}" "${loader}
    if (!get_proc || !get_proc(nullptr, \"vkEnumerateInstanceVersion\")) {
        throw std::runtime_error(\"Vulkan loader cannot report its API version\");
    }
    ggml_vk_default_dispatcher_instance.init(get_proc);")
    endif()
    foreach(entry IN ITEMS vkCmdCopyBuffer vkGetPhysicalDeviceFeatures2)
        string(REPLACE " ${entry}(" " ggml_vk_default_dispatcher().${entry}(" code "${code}")
    endforeach()
    if(MSVC)
        # ggml labels non-integrated devices as GPUs, even a software ICD
        # included via GGML_VK_VISIBLE_DEVICES or the upstream fallback.
        set(anchor "    GGML_LOG_DEBUG(\"ggml_vulkan: Found %zu Vulkan devices:")
        set(filter [=[
    auto & indices = vk_instance.device_indices;
    indices.erase(std::remove_if(indices.begin(), indices.end(), [&](size_t i) {
        const auto type = devices[i].getProperties().deviceType;
        return (type != vk::PhysicalDeviceType::eDiscreteGpu && type != vk::PhysicalDeviceType::eIntegratedGpu)
            || !ggml_vk_device_is_supported(devices[i]);
    }), indices.end());
]=])
        voice_patch(code "${anchor}" "${filter}${anchor}")
    endif()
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
        if(MSVC)
            # On early GPU init failure whisper_free_state frees the batch
            # before whisper_batch_init. Its raw pointers must start null.
            voice_patch(code "    whisper_batch batch;" "    whisper_batch batch{};")
        endif()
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
    endif()
    if(WIN32 AND MSVC AND GGML_VULKAN)
        # Keep vulkan-shaders-gen's compiler probes and manifest paths short enough
        # for cl.exe and rc.exe, even inside a target-specific Cargo release build.
        set_property(DIRECTORY PROPERTY EP_BASE "${CMAKE_BINARY_DIR}/ep")
    endif()
    # Only the Windows x64 MSVC Cargo dependency enables GGML_VULKAN.
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux" OR (WIN32 AND MSVC AND GGML_VULKAN))
        cmake_language(DEFER CALL voice_configure_whisper_vulkan)
    endif()
endif()
