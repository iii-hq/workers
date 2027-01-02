# Gaps of voice

## The worker `voice-models`

It is sherpa-onnx, whisper.cpp and nothing else: no limits, no settings, no texts for people. This is a proposal: nothing of it exists.
`voice/iii/src/native.iii` calls it, one function for each. Sound is 16-bit PCM, 16 kHz, one channel, in base64. Every function that
takes sound is `unobservable`. `dir` is the folder of a model and `files` the names in it: `{ encoder, decoder, joiner, tokens }`.
A model is loaded with its first use and kept until `models::unload`.

The live model (sherpa-onnx, `OnlineRecognizer`; `engine.rs`: `Loaded`, `Stream`)
- `voice-models::live::open { model, dir, files, threads, silence_without_speech_secs, silence_after_speech_secs, max_utterance_secs }` -> `{ stream_id }`
- `voice-models::live::feed { stream_id, pcm16_base64 }` -> `{ partial?, finals: [{ segment, text, start_secs?, end_secs? }], has_words, segment }`. In order for each stream.
- `voice-models::live::finish { stream_id }` -> the same: the last words
- `voice-models::live::forget { stream_id }`: drops the words of the sentence in progress
- `voice-models::live::close { stream_id }`. A stream that gets no sound for ten minutes closes by itself.

The second pass (sherpa-onnx, `OfflineRecognizer`, with Vulkan, CUDA or CoreML; `engine.rs`: `FinalLoaded::refine`)
- `voice-models::final::write { model, dir, files, threads, pcm16_base64 }` -> `{ text }`. It adds the silent tail (`with_tail`) and falls back to the CPU.

Whisper (`whisper_cpp.rs`)
- `voice-models::whisper::write { file, device: auto|cpu, language, threads, timeout_ms, pcm16_base64 }` -> `{ text, segments, detected_language? }`. Steady noise gives no text (`nothing_said`, `is_said`).

The rest
- `voice-models::sound::convert { wav_base64 }` -> `{ pcm16_base64 }`: any WAV file, mixed to one channel and resampled (`audio.rs`)
- `voice-models::models::unload {}`: all leave memory

Needed by what is not written yet
- `voice-models::whisper::detect { file, pcm16_base64 }` -> `{ language, sure }` for `setup::detect_language`
- `voice-models::models::loaded {}` -> what is in memory, on which device and after how many ms, for `doctor`
- `voice-models::accelerator::missing_bytes { model, dir }` and `accelerator::prepare { model, dir }` for `faster_bytes` and the download
- `voice-models::on-hotkey { action: down|up|chord }`, the fn key of macOS, for `voice::on-hotkey`

## The library

1. **A Markdown parser.** `speech_text.rs` reads a message aloud through CommonMark, with tables, footnotes and task lists:
   `text.markdown()` as a list of events with their place in the text. Smallest example: `"a *b* [c](d)"` is read as "a b c".
   Meanwhile `markdown_text` in `read.iii` refuses a text with any mark in it.

## The language

1. **A record as the default of a field in a type.** `type A = { b: B = B {} }` is refused, while `config { b: B = B {} }` works.
   Meanwhile the field is optional and a small function gives the defaults (`stt_openai()`), so the schema shows no default.
2. **A variant that has the name of one of the library.** With `enum TextFormat { Plain "plain" }` in a worker, `i.kind == FileKind::Plain`
   of a file is read as the worker's `Plain`. Meanwhile mine is called `AsWritten "plain"`.

## Looked at in the original

No fault found. Not read: `call/`, `talk/`, `choices.rs`, `rewrite.rs`, `cleanup.rs`, `live.rs`, `compose.rs`, `hotkey.rs`, `host_voices.rs`, `doctor.rs`.
