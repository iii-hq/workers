# libstdc++ emits the regex scanner as weak symbols shared by both string
# ABIs. ONNX Runtime is built with a different libstdc++ version and expects
# its own scanner layout. Give Whisper's private scanner types unique names.
function(voice_isolate_whisper_regex)
    target_compile_definitions(whisper PRIVATE
        _Scanner=VoiceWhisperRegexScanner
        _ScannerBase=VoiceWhisperRegexScannerBase)
endfunction()

if(CMAKE_SYSTEM_NAME STREQUAL "Linux" AND NOT VOICE_WHISPER_REGEX_DEFERRED)
    set(VOICE_WHISPER_REGEX_DEFERRED TRUE)
    cmake_language(DEFER CALL voice_isolate_whisper_regex)
endif()
