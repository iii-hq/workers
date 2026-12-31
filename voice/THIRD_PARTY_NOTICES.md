# Third-party notices

The voice worker itself is Apache-2.0 (see the repository `LICENSE`). This file lists everything the worker links into its binary, downloads at build time or run time, or starts as a separate process, with the license each one carries and where it comes from. No GPL, LGPL or AGPL code is linked into the binary.

## Linked into the binary

The build downloads the `-static-no-tts-lib` archives from the sherpa-onnx GitHub releases, checks each against a SHA-256 pinned in the vendored build script, and links these static libraries. The vendored `vendor/sherpa-onnx-sys` crate (Apache-2.0, license file kept) is the upstream `sherpa-onnx-sys` 1.13.7 crate with one change: its link list omits `espeak-ng`, `piper_phonemize` and `ucd`, so the GPL-3.0 text-to-speech pieces that ship in the full archives are never linked.

The optional Vulkan accelerator (and CUDA accelerator on Windows) downloads the MIT-licensed [transcribe.cpp 0.4.1 native runtime](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.4.1). Its GGUF weights are conversions of [Parakeet v2](https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v2-gguf), [Parakeet v3](https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf), and [Orukeet](https://huggingface.co/handy-computer/orukeet-gguf), with the model licenses listed below.

| Component | License | Source | Role |
| --- | --- | --- | --- |
| sherpa-onnx (`sherpa-onnx-c-api`, `sherpa-onnx-core`, `sherpa-onnx-fst`, `sherpa-onnx-fstfar`, `sherpa-onnx-kaldifst-core`) and the `sherpa-onnx` Rust crate | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx | Speech recognition runtime |
| kaldi-decoder | Apache-2.0 | https://github.com/k2-fsa/kaldi-decoder | Transducer decoding |
| kaldifst / OpenFst | Apache-2.0 | https://github.com/k2-fsa/kaldifst | FST utilities used by the decoder |
| kaldi-native-fbank | Apache-2.0 | https://github.com/csukuangfj/kaldi-native-fbank | Filterbank features |
| KISS FFT | BSD-3-Clause | https://github.com/mborgerding/kissfft | FFT inside the feature extractor |
| ONNX Runtime | MIT | https://github.com/microsoft/onnxruntime | Model inference |
| whisper-rs and whisper-rs-sys | Unlicense | https://codeberg.org/tazz4843/whisper-rs | Rust bindings for embedded Whisper |
| whisper.cpp and ggml | MIT | https://github.com/ggml-org/whisper.cpp | CPU transcription and tensor operations |
| Symphonia (`symphonia` and the `symphonia-*` crates it brings) | MPL-2.0 | https://github.com/pdeljanov/Symphonia | Reading M4A, MP3 and FLAC, and the OGG and WebM containers. Used unchanged; its source is at that address and on crates.io |
| `symphonia-adapter-libopus` | MIT or Apache-2.0 | https://github.com/aschey/symphonia-adapters | Hands Symphonia's packets to libopus |
| libopus, with the `opusic-sys` bindings | BSD-3-Clause | https://opus-codec.org, https://github.com/DoumanAsh/opusic-sys | Reading Opus |
| simple-sentencepiece (`ssentencepiece_core`) | Apache-2.0 | https://github.com/pkufool/simple-sentencepiece | Token handling |

Except for Symphonia (above), every Rust crate the worker depends on is under a permissive license (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0, Unlicense or a choice that includes one of those). Run `cargo metadata` in `voice/` for the license metadata.

## Models downloaded at run time

The worker never redistributes model files. On first use (bundled ONNX models) or explicit download (Whisper and Piper voices) it downloads them on the user's machine from the pages below, verifies each file's SHA-256, and stores them under `models_dir`. `voice::models::list` reports the license, author and source of every model so the console can show them.

| Model | Author | License | Source | Changes |
| --- | --- | --- | --- | --- |
| Zipformer streaming 20M (`zipformer-en-20m`) | k2-fsa, trained with icefall on LibriSpeech | Apache-2.0 | https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-20M-2023-02-17 | int8 ONNX export published by the sherpa-onnx project |
| Parakeet TDT 0.6B v2 (`parakeet-tdt-0.6b-v2`) | NVIDIA | CC BY 4.0 | https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8 (export of https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) | int8 ONNX export published by the sherpa-onnx project; the worker makes no further changes |
| Parakeet TDT 0.6B v3 (`parakeet-tdt-0.6b-v3`) | NVIDIA | CC BY 4.0 | https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8 (export of https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) | int8 ONNX export published by the sherpa-onnx project, downloaded unchanged |
| Orukeet (`orukeet`) | Oruk AI, based on NVIDIA Parakeet TDT v3 | CC BY-SA 4.0 | https://huggingface.co/oruk/orukeet | Oruk AI's sherpa-onnx int8 export, downloaded unchanged with the publisher's license and notice |
| Whisper tiny, base, small, medium, large-v3-turbo (`whisper-*`) | OpenAI; GGML conversion by whisper.cpp | MIT | https://huggingface.co/ggerganov/whisper.cpp (original models: https://github.com/openai/whisper) | Published multilingual GGML files, downloaded unchanged and SHA-256 verified |

Attribution for the CC BY 4.0 models, to keep with copies of their files:

> "Parakeet TDT 0.6B v2" and "Parakeet TDT 0.6B v3" by NVIDIA, https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2 and https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3, licensed under CC BY 4.0, https://creativecommons.org/licenses/by/4.0/. Converted to ONNX and quantized to int8 by the sherpa-onnx project.

CC BY 4.0 covers the model weights. Text these models produce is not covered by the weights' license.

## Started as separate processes

Read-aloud with the `host` engine and Whisper with a custom external command run programs already installed on the machine as child processes. Whisper model weights are downloaded separately as documented above.

| Program | License | Note |
| --- | --- | --- |
| `say` (macOS) | Part of macOS | Used through its command line |
| `espeak-ng` (Linux) | GPL-3.0-or-later | Only used when the user has installed it; invoked as a separate program, never linked, so its license does not extend to the worker |
| Documented `whisper-cli` integration (whisper.cpp) | MIT | Optional speech-to-text process supplied by the user. Custom command replacements and GGML models require separate license review. |

## Piper neural synthesis

The optional `piper` TTS backend invokes the user's `piper-tts` installation
as a separate process (https://github.com/OHF-Voice/piper1-gpl, GPL-3.0); it is
not linked into or shipped with the worker. Piper Faber pt-BR medium is
downloaded separately from
https://huggingface.co/rhasspy/piper-voices/tree/main/pt/pt_BR/faber/medium.
Its model card identifies the training dataset as CC0 and notes fine-tuning
from Lessac medium. The catalog downloads and preserves that card alongside
the original ONNX/config files; consult it before redistributing weights.
The CC0 label describes the dataset, not a blanket license grant for derived
weights.

### Other Piper voices

The expanded catalog imports 176 entries from the upstream Piper voices index
at commit `1162a9173d0ce503555aed757976b7a9912eae4c`. It embeds metadata only;
weights and model cards are downloaded solely on explicit user request. There
is no blanket CC0 license assertion for these voices: each entry links to its
own pinned MODEL_CARD, downloaded unchanged alongside ONNX and configuration.
The importer pins SHA-256 for every file, using LFS metadata for weights and
Git-blob-verified downloads for small metadata. Review the individual card and
dataset terms before redistribution or use.

## Console UI code

The dictation waveform (`ui/src/lib/live-waveform.tsx`) is adapted from the `LiveWaveform` component of ElevenLabs UI, https://github.com/elevenlabs/ui, under the MIT License, Copyright (c) 2025 Eleven Labs Inc. It keeps the scrolling bars, edge fade and finishing wave, and drops the component's own microphone in favour of the dictation capture's analyser. The MIT terms require this notice to stay with the code:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions: The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

Which Escape is the dictation's (`ui/src/lib/escape.ts`) follows T3 Code, https://github.com/pingdotgg/t3code, commit `80e9d12fb79`, under the same MIT terms, Copyright (c) 2026 T3 Tools Inc.

The watch over a microphone that is muted or unplugged and the kept sound of a dictation that failed (`ui/src/lib/mic-watch.ts`, `ui/src/lib/kept-sound.ts`) follow T3 Code, https://github.com/pingdotgg/t3code, commit `80e9d12fb79`, under the same MIT terms, Copyright (c) 2026 T3 Tools Inc.

## Markdown speech preparation

The worker uses `pulldown-cmark` 0.13 (MIT) to extract spoken prose from
CommonMark/GFM input. This is a parser only: no Markdown HTML is rendered, no
scripts are executed and no linked resources are fetched.
Source: https://github.com/pulldown-cmark/pulldown-cmark.

## Optional network services

With `stt.backend: openai` or `tts.backend: openai` the worker sends audio or text to the endpoint the user configures (OpenAI or any compatible server) under that service's own terms. Nothing is sent unless the user selects that engine.
