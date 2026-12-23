# voice

Speak to the console. The voice worker turns microphone audio into text as
you talk, transcribes recordings to timestamped segments, and reads replies
aloud. Speech-to-text can use bundled English models or embedded
Whisper with a multilingual GGML model. Audio stays on the worker host
unless you select a remote backend.

Dictation is two passes. A small streaming model produces words as you speak
and decides where utterances end. The final pass can use the bundled Parakeet
TDT 0.6B v2 model, embedded Whisper, or a remote speech backend.
The selected final pass re-decodes each finished utterance with punctuation and
casing; until it answers, the streaming text remains visible.

Three surfaces, one worker:

1. **A mic in every chat.** A `Dictate` button joins the composer toolbar
   beside attach (the chat header on consoles without that slot). Click to
   toggle or hold to talk; from the keyboard, **Ctrl+Shift+D** on a Mac and
   **Alt+Shift+D** elsewhere does the same, from the message box or anywhere
   in the chat: tap to start and tap to stop, or hold the chord while you
   talk and let go (the palette lists it as `Chat: Dictate`). While you
   speak the mic turns blue and glows with your voice; the cleaned-up text
   lands in the composer when you stop, ready to edit before sending.
2. **Clean-up.** When you stop, the whole transcript goes once through a
   chat model via llm-router (`stt.cleanup`, on by default) that rewrites it
   into what you meant: grammar, punctuation and casing fixed, misheard words
   and pronouns corrected from context, fillers and false starts dropped,
   spoken self-corrections applied. Your words, meaning and language stay;
   nothing is added. A slow or missing model hands the raw text back.
3. **Read aloud.** The voice page reads any text; with `tts.chat_controls`
   on, every chat also gets `Read aloud`, `Read selection` and `Voice chat`
   controls above the composer (off by default).
4. **A voice page.** The `voice` page shows the engine state, downloads the
   model, transcribes a WAV file with per-segment timestamps, and runs a
   dictation test.

Agents get the same through `voice::*` functions and by observing
`voice::on-transcript`.

## Install

```bash
iii call compose::add worker=voice
```

The first dictation or transcription downloads the streaming model (about
44 MB) into `data/voice/models` under the project directory and loads it in
well under a second; the second-pass model (about 660 MB, CC-BY-4.0) follows
in the background. `voice::models::download id=parakeet-tdt-0.6b-v2` fetches
it ahead of time.

### Hardware acceleration for Parakeet and Orukeet

Choose a model in **Voice → Setup**. On Linux x86-64, Voice tries CUDA for
Parakeet and Orukeet when an NVIDIA GPU, its driver, CUDA 12 or 13, and cuDNN 9
are available to the worker. Voice downloads and checks the matching ONNX
Runtime from the sherpa-onnx release and keeps it under `data/voice/runtime`
for offline reuse. During dictation startup, Voice uses an installed runtime
or its bundled CPU runtime. Missing accelerator files download in the
background and Voice switches to acceleration when the recognizer is ready.

On Windows x64, Voice tries CUDA first when the NVIDIA driver reports a device
and CUDA 12 runtime and cuBLAS DLLs are on `PATH`. It loads a checksum-pinned
`transcribe.cpp` CUDA runtime and GGUF weights in a separate process. No CUDA
toolkit is needed to build Voice or use its CPU fallback.

On Windows or Linux x86-64 with a Vulkan GPU, when CUDA is unavailable or fails, Voice uses
`transcribe.cpp` for Parakeet v2, Parakeet v3, and Orukeet. Voice downloads the
runtime and the model's verified Q8 GGUF weights automatically. The ONNX
weights remain available for CPU fallback. The selected model ID stays the
same for file transcription and dictation.

On macOS 15.5 or newer, Voice prefers Core ML when a Metal device is available.
Voice downloads the matching shared runtime from the same release. Core ML
decides which operations use the GPU, Neural Engine, or CPU. If the runtime
cannot load or a decode fails, Voice retries with its bundled CPU runtime.
Both providers use the same ONNX model files. Older macOS versions use CPU.

After the model loads, **Overview → Compute device** and
`voice::doctor` (`stt.final_device`) report `cuda`, `vulkan`, `coreml`, or `cpu`.
GPU runtimes can still assign operations to CPU. Zipformer live words use CPU.
Whisper selects its own compute device as described below.

## Embedded Whisper

On **Voice → Overview**, select **whisper.cpp on this machine**, choose a
Whisper model, then click **Download** when it is missing. Tiny, base, small,
medium, and large-v3-turbo are multilingual choices; the UI shows download
sizes, installation state, progress, and errors. The **Models** section also
lets you select a model with **Use**, even before downloading it. Model
selection does not start a download. Settings offers the same picker and
keeps a **Custom GGML file path** option for existing files.

Downloads are stored under `models_dir/<model-id>/` and checked against
pinned SHA-256 digests. Save changes to the models directory before downloading
from Settings; download actions use the saved directory, not the form draft.
The live streaming model can also be selected and downloaded on Overview,
regardless of the final transcription backend.

Set `stt.backend` to `whisper_cpp` to use Whisper for file transcription and
the final dictation pass. The prebuilt worker includes whisper.cpp and
processes 16 kHz mono audio in memory. The default `device: auto` prefers
Metal on macOS or Vulkan on Linux or Windows x64. Voice uses CPU when the GPU is unavailable
or fails to initialize. Set `device: cpu` to force CPU. On Linux and Windows, that setting
skips Vulkan driver initialization. Vulkan acceleration requires a driver and
a Vulkan 1.2 or newer loader on the worker host.
Embedded Whisper on Linux x86-64 requires AVX, AVX2, FMA, F16C, BMI2 and SSE4.2.
On older CPUs, configure an external Whisper executable built for that CPU.
For remote clients, install the model on the worker host. Once downloaded,
the model works offline.

```yaml
stt:
  backend: whisper_cpp
  model: zipformer-en-20m       # live dictation preview and boundaries
  num_threads: 4
  whisper_cpp:
    device: auto
    model: whisper-tiny          # or /models/ggml-tiny.bin
    language: auto
    timeout_secs: 300
```

Download a catalog model before the first transcription:

```bash
iii call voice::models::download id=whisper-tiny
iii call voice::doctor
iii call voice::transcribe path=./portuguese.wav
```

Use a multilingual GGML model for Portuguese. `.en` models only recognize
English. `voice::doctor` reports whether the model is installed and whether it
has been loaded into memory. It also reports missing or unreadable models.
After the embedded model loads, `stt.whisper_device` reports `metal`, `vulkan`, or `cpu`.
`voice::transcribe` includes `detected_language` when embedded Whisper identifies
the language from audio in automatic mode. Set `language: pt` on a request to
force Portuguese and override the configured language. A forced language
omits `detected_language`.

**Upgrading from the external CLI:** An empty `stt.whisper_cpp.command` and the
legacy stock value `whisper-cli` both select embedded Whisper. To keep using a
CUDA-enabled or otherwise customized CLI, set the field to a
custom command on `PATH` or an explicit path such as `/usr/local/bin/whisper-cli`.
The worker calls that program directly with a temporary WAV and reads its
timestamped JSON. In this mode, `voice::doctor` also checks for the executable.

Whisper processes one request at a time. The transcription timeout includes
time in the queue. The final dictation pass has an additional 30-second limit
and keeps the streaming text if Whisper fails or times out.

## Quickstart

Transcribe a recording:

```bash
iii call voice::transcribe path=./meeting.wav
```

```json
{
  "text": "The quick brown fox jumps over the lazy dog.",
  "segments": [
    { "segment": 0, "text": "The quick brown fox jumps over the lazy dog.", "start_secs": 0.3, "end_secs": 2.9 }
  ],
  "duration_secs": 5.5,
  "model": "zipformer-en-20m",
  "backend": "local"
}
```

Generate speech on the server and play it in the requesting browser:

- **Voice → Read aloud → Local synthesis → this browser** uses `espeak-ng`
  (Linux) or `say` (macOS) in WAV file-output mode. No sound plays on the server.
- `voice::speak` returns `audio_base64`, `mime`, a unique `speech_id`, and
  `played: false` for every enabled backend. The browser plays that response.
- Each request uses a private temporary file, removed after synthesis. Multiple
  clients can generate speech independently; there is no audio broadcast.
- **Stop** pauses and releases only this browser's audio. While generation is
  pending it discards the eventual response; it does not cancel other clients'
  requests or stop them globally. Generation may continue until completion or
  the local 60-second synthesis timeout.
- `espeak-ng` is needed only on the worker machine, not on each client. A server
  audio device is not needed. For Brazilian Portuguese set `tts.voice: pt-br`.
- Audio is returned after synthesis completes, not streamed. Local output is
  capped at 64 MiB in addition to `tts.max_speak_chars`.

For an API caller, generate audio (this command alone does **not** play it):

```bash
iii call voice::speak text="Build finished, three tests failed."
```

Check what the worker can do right now:

```bash
iii call voice::doctor
```

## Natural local voice and voice chat

### Read words, not Markdown markers

Read aloud and Voice chat convert Markdown to prose on the worker, before any
TTS backend runs. `**bold**`, `*italic*`, headings, list bullets, checkboxes and
table separators are not pronounced. Links keep their visible label, not the
hidden URL; image descriptions and inline-code text are kept. Fenced/indented
code blocks, raw HTML blocks and footnote bodies are omitted. No HTML is
rendered and no link is fetched during conversion.

For example, `Use **Piper** para *ler*` becomes `Use Piper para ler`. Literal
punctuation and symbols are preserved rather than deleting all asterisks or
underscores: `2 * 3`, `snake_case` and escaped markers remain literal.

The `voice::speak` request accepts `text_format: "markdown"` (default) or
`text_format: "plain"` to preserve text literally. The chat's selected-passage
button uses `plain` because it receives already-rendered text; full replies,
automatic reading and the Voice text area use `markdown`. Conversion affects
only the speech input, never the saved message. `tts.max_speak_chars` is checked
against the converted text; if no readable prose remains, the request reports
an empty-text error instead of generating audio for formatting symbols.

### Listening and reading model configuration

The Models page separates model selection and downloads into two independent
sections rather than a single Speech models list:

- **Listening models · Speech to text**: Zipformer (live dictation), Parakeet,
  Orukeet, and Whisper (final transcription). These process microphone or recorded audio
  into text; translation into another language is not configured on this page.
- **Reading models · Text to speech**: Piper voices used by Read aloud and
  Voice chat to speak text in the requesting browser. The language filter is
  scoped to this section only; it never hides listening models.

Each section has its own installed count. Selection buttons explicitly say
**Use for live dictation**, **Use for transcription**, or **Use for read aloud**.
Choosing a listening model preserves the configured reading voice and vice versa.
Download, progress, error and removal controls remain available in both groups.
This is a model-configuration layout change, not a new microphone/playback mode.

### Set up Voice with the microphone

The Voice page opens **Setup** until you finish it. After that it opens
**Overview**. You can reopen Setup from the first item in the sidebar. Start
the microphone and speak a full sentence. The worker
downloads Whisper tiny if needed and detects the spoken language locally.

Review the detected language and choose a transcription model. Setup recommends
Parakeet TDT 0.6B v2 for English and Parakeet v3 for the other languages it
supports. For other languages, Setup recommends Whisper base. It also
shows compatible alternatives with their sizes and installed status. Voice
selects the embedded recognizer when you choose a model. Select
**Download selected models** to see
progress for the chosen transcription model and the live dictation model.
When Piper is available, Setup recommends a read-aloud voice for the detected
language and prefers your browser's region when it matches the language. Setup
applies the settings after the downloads finish. You can change the speech model
later in **Voice → Overview → Transcription model**.

### Find and add transcription models

In **Voice → Models**, search by language name or code under **Listening models**
and choose a language to see compatible models. Select **Setup suggestions only** to see the same
recommendation and alternatives as the microphone setup for that language.

Under **Custom transcription models**, enter the path to a Whisper GGML file
on the worker and select **Add custom model**. Paths can be absolute or relative
to the Compose project directory. The worker checks that it can read the file
and that it has a GGML header. Choose **Use for transcription** to activate the
saved model. **Remove saved path** clears its entry and keeps the file on disk.

### Choose a read-aloud voice manually

Piper is not limited to Brazilian Portuguese. In Overview → Neural voice,
Settings → Read aloud, or Models, the **What language do you speak?** field
filters the available voices. Type a language name (`português`, `English`,
`español`) or a regional code (`pt-BR`, `pt-PT`, `en-US`). Suggestions show the
language/region and number of voices. Language names are searchable in English,
Portuguese, the browser's locale and the language's native name.

Choose a matching voice and explicitly click **Download**. Names, quality,
download size and installed status help distinguish the choices. A language
without matches shows an empty-state explanation; it never falls back silently
to Portuguese. Filtering does not change the configured voice, download files,
or delete installed voices. On Models, installed Piper voices remain visible
for management until a language filter is entered.

The bundled snapshot contains **176 voices across 57 language/region variants**
from `rhasspy/piper-voices` at commit
`1162a9173d0ce503555aed757976b7a9912eae4c`. Only metadata is embedded, not model
weights. Catalog browsing works offline; a requested download needs network
access. Each additional voice's ONNX, configuration and model card use pinned
URLs and SHA-256 digests. The existing Faber id and installed directory remain
compatible. Availability in this catalog is not a claim that every voice has
been synthesis-tested; licenses and quality vary by voice, so consult its card.

Maintainers can refresh a reviewed snapshot with
`python3 voice/scripts/import_piper_catalog.py --revision <40-character-commit> --output <new-snapshot.json>`.
The importer reads upstream metadata, verifies small files against Git blob
ids and derives their SHA-256, and takes weight hashes from LFS metadata. It
does not download weights and refuses to overwrite an existing destination.
Catalog updates require a worker build; browsing does not fetch a mutable
remote index at runtime.

### GPU preferred, CPU fallback

`tts.piper.device` defaults to `auto`: the worker requests Piper's `--cuda`
mode (NVIDIA CUDA). ONNX Runtime may transparently use CPU when that provider
is unavailable. If the CUDA-preferred process fails or times out, the worker
retries once without `--cuda`, with the same model and text, on CPU. Auto uses
up to 30 seconds per attempt, within the existing 60-second synthesis budget.
If both attempts fail, both errors are reported. Files are private to each
attempt and the CPU attempt never consumes partial GPU output.

Choose **Settings → Read aloud → Processing device → CPU only** to skip GPU
and allow a single CPU attempt up to 60 seconds. This option changes Piper TTS
only, not Whisper, listening models or the browser playback destination.

```yaml
tts:
  backend: piper
  piper:
    device: auto # prefer GPU; use cpu to force CPU
```

GPU acceleration requires a compatible NVIDIA GPU/driver, CUDA/cuDNN libraries
and the GPU build of ONNX Runtime (`onnxruntime-gpu`) **inside the same Python
environment/container as Piper**. The regular `piper-tts` install uses CPU
ONNX Runtime. Do not treat a GPU physically present on the host as sufficient,
or install CPU and GPU ONNX Runtime packages side by side (they share the same
Python module). Match package/library versions using ONNX Runtime's CUDA
requirements. The worker installs no GPU runtime or drivers automatically.
This CUDA path does not enable Apple Metal or AMD acceleration.

Doctor/Overview show the requested policy, not the actual provider used. The
CLI does not report its effective provider in the speech response; successful
auto synthesis alone is not proof of GPU usage. Model quality and voice do
not change between CPU and GPU, and GPU is not guaranteed to be faster for
short requests because Piper currently loads the model per request.

### Install and use Piper

For a more natural voice than eSpeak, select **Piper · natural local voice** in
Voice → Overview or Settings. Install `piper-tts==1.8.0` separately on the worker
(for example with `uv tool install piper-tts==1.8.0 --python 3.12`). The executable
must be on the worker's PATH, or set `tts.piper.command` to its absolute path.
Piper is invoked as a separate process, not linked into the worker.

For example, filter by `pt-BR`, download **Piper Faber · Brazilian Portuguese**
in Models (~63 MB), then choose **Use model**. Other languages use the same flow. ONNX weights, configuration and the model card are SHA-256 verified.
This changes TTS only: your Whisper/dictation configuration is preserved. No
model downloads happen implicitly during speech generation, and missing Piper
or weights produce an actionable error rather than silently using eSpeak.

```yaml
tts:
  backend: piper
  piper:
    command: piper
    model: piper-pt-br-faber-medium
```

The chat footer has three independent controls:

- **Read aloud** reads the last final assistant reply.
- **Read selection** appears when you highlight a passage in this conversation's
  messages. It reads only that passage, not selections in other panes or forms.
  The Voice → Read aloud text area also supports selecting only a passage.
- **Voice chat** explicitly enables incremental reading in this browser/conversation.
  As assistant text arrives, complete sentences enter a local audio queue; long
  sentences use phrases of at most 240 characters (or the configured speech cap,
  whichever is smaller). It does not wait for the turn to finish. Visible progress
  text is included; thinking blocks, tool arguments and tool results are not read.
  It does not open the microphone or send a draft automatically. Enabling it does
  not fetch or replay chat history; enabled mid-turn, the next live snapshot can
  include text already generated in that current message.
  Duplicate/out-of-order message revisions are ignored. Completion flushes only
  the unread tail, not the full response again. A new turn or cancellation clears
  the old queue. **Stop** also turns automatic reading off. Switching chats,
  closing the view, or a playback error disables it; other clients are unaffected.

Streaming speech still synthesizes on the worker, one short text request
at a time, with at most one next clip prepared ahead of the current audio. It is not
sample-level TTS streaming: first-audio latency depends on receiving a complete
sentence/phrase and the selected backend's synthesis speed. Snapshot preparation
is coalesced over 120 ms; no history polling is used. The same CommonMark parser
prepares the full growing message, preserving code-fence/link context; incomplete
inline syntax (and ambiguous literal markers) may be held until more text or the
final flush. A message rewrite that changes already-queued speech stops automatic
reading with an error rather than repeating/replacing words already heard.

`voice::speech::prepare` is stateless and returns plain text plus the configured
chunk cap without generating audio. The browser then queues `voice::speak` with
`text_format: plain`. Queue overflow (128 waiting clips), oversized messages
(256 KiB), or more than 128 message entries in one turn stops with an actionable
error. Stopping discards local pending work and late audio; it cannot cancel an
already-dispatched server synthesis request. No model/config changes or automatic
downloads are needed.

Stop/Cancel finishes even if the microphone permission prompt remains unanswered.
The browser cannot abort that prompt; if permission is granted later, the obsolete
capture is immediately released without reviving dictation. Cancel during Stop
clears and suppresses the result; if the remote Stop request was already sent,
it cannot be retroactively changed, but its returned text is not delivered.

Chat reading controls validate the current configuration on each attempt rather
than staying disabled from an old availability snapshot. After installing a voice
or fixing its executable, retry Read aloud without reloading the conversation.

The browser may block automatic playback according to its autoplay policy; errors
are shown rather than claiming playback succeeded. Piper loads its model per
request and returns the completed WAV, so there is a generation delay. The
configured `tts.max_speak_chars` still applies; select a shorter passage if needed.

## Speech settings and presets

One record in the voice configuration says which voice reads each language
and which models transcribe it, so every caller of `voice::speak`, and every
client that reads the record, follows the same choices. It lives under
`speech` in a separate configuration entry. Its id is `voice-speech-`
followed by the first 48 lowercase hex digits of the SHA-256 digest of
the deployment configuration id. Voice reserves that exact form for
speech records. The entry description names the deployment. A preset
save never writes the deployment entry, so a simultaneous change to the
engine or microphone survives.
Keep provider credentials in the provider. The speech record accepts
neither environment references nor secret references.

```yaml
speech:
  version: 3                    # raised by every write through the functions below
  speed: 1.0                    # default speaking rate, 0.25 to 4.0
  default_language: en          # for text whose language cannot be told
  languages:
    en: { speak: english, transcribe: { final: openai::whisper-1 } }
    de: { speak: deutsch, transcribe: { final: elevenlabs::scribe_v2 } }
  presets:
    english:
      label: English
      chain:                    # tried in order through router::speak
        - { model: elevenlabs::eleven_v3, voice: <voice id> }
        - { model: elevenlabs::eleven_flash_v2_5, voice: <voice id> }
        - { model: say, voice: Samantha, where: device }
      fallback: chain           # chain: try the next entry; fail: never another voice
    deutsch:
      chain: [ { model: elevenlabs::eleven_v3, voice: <voice id>, settings: { stability: 0.6 } } ]
      fallback: fail
      tags: { tag: "[calm]", placement: sentence }
  cleanup: {}                   # clean-up profiles for clients; not applied by this worker yet
  modes: []                     # dictation modes for clients; not applied by this worker yet
```

- **Which preset reads.** `voice::speak` uses `preset` when the call names
  one. Otherwise, once any preset exists, it uses the preset of the call's
  `language`; with no `language` it detects the text's language among the
  configured languages that have a preset (character trigrams, no model
  download). When several tags match a confidently detected language,
  the default wins if it is one of those tags. Otherwise the first matching
  tag in key order wins. Text too short or mixed to tell reads with `default_language`'s
  preset, or with the detector's best guess when there is no default; a
  `language` without a preset of its own reads with `default_language`'s. A
  call that names a `voice` and no preset, a record without presets, and text
  with nothing to go on and no default read on `tts.backend` exactly as
  before.
- **The chain.** Each entry is a `router::speak` model and voice (the
  provider's default voice when absent); `settings` are sent along as
  `router::speak`'s `settings` and take effect where the router forwards them
  to the provider. For nonempty settings use `provider::model`. Voice
  sends the provider explicitly so another catalog owner cannot inherit
  those settings. A bare model with settings fails that chain attempt.
  Without settings a bare model follows its current catalog owner.
  Entries marked `where: device` are for clients that render
  the model themselves and are skipped by the worker. With `fallback: chain`
  a failed entry hands over to the next; with `fail` the first entry the
  worker renders is the only one tried. Each entry may take up to the
  router's speak timeout. The reply adds `preset`, `fell_back`, `language`,
  and the router's `provider`, `model`, `voice` and `duration_secs`, plus
  `words` (asked with `words: true`) and `characters_billed` where the router
  returns them.
- **Read aloud and chat.** `voice::doctor` reports `speech_version` and,
  when language presets are configured, `tts.presets.renderable_languages`
  and `max_attempts`. A mix of device-only and worker-rendered presets
  shows partial availability. If the router lists no models or its catalog
  cannot be checked, Read aloud still lets you try a worker-rendered
  preset. A registered provider can accept a qualified model id without
  listing it. The console allows 120 seconds per possible
  router attempt in the longest automatic chain, plus ten seconds for the
  reply. Device entries are skipped. A strict chain gets one attempt.
  The console sends `if_speech_version` and `max_attempts` to `voice::speak`.
  A report showing only Host or Piper also sets `local_only: true`, which
  refuses provider synthesis even if the version is unchanged. The worker
  checks these optional fields against the snapshot used for synthesis.
  Review a changed route before retrying. Failed text is never replayed
  automatically.
- **Tags** go before every sentence (`sentence`) or clause (`clause`) of the
  text sent to the first entry the worker renders, for providers that read
  bracketed directions; a fallback voice gets the text without them.
- **Transcription.** On the `router` backend, `voice::transcribe` and the
  second pass of dictated sentences use the `transcribe.final` model of the
  call's language (or `stt.router.language`) in place of `stt.router.model`,
  so those ids must be router models there. `voice::doctor` reports the
  target for a new session as `stt.dictation_model`. Stop open sessions
  before changing providers. A session keeps its original second-pass
  settings until stopped. Its `model` names the requested models.
  `voice::dictation::list` and `voice::dictation::stop` also include
  `final_models` when the router returned text. These are distinct
  provider and model ids for successful answers, so they cannot tell
  you about failed attempts or timeouts.
- **The Voices page.** The voice page's Voices section lists the presets with
  a Preview that reads a sample in this browser, edits a preset's voices
  (models from `router::models::list`, voices from `router::voices::list`
  when the router offers one for the model, typed otherwise), its fallback
  and tag, adds and removes languages and assigns each its preset, picks the
  language for unclear text, and sets the default speed. It follows
  `voice::on-settings-changed` and refreshes on reconnect, when the tab
  becomes visible and when it comes back online while visible. If the
  subscription fails to start or you suspect a missed event, press Refresh.
  Refresh also accepts a lower version after a restore and restart.
- **Changes are live and announced.** `voice::settings::set` replaces the
  record and `voice::presets::set` / `remove` edit one preset; a write that
  changes something raises `version`, takes effect on the next call with no
  restart, and emits `voice::on-settings-changed { version }`. Pass
  `if_version` to refuse a write when the record changed since you read it.
  A restore can reuse a version. For a guard across restarts also request
  `with_instance: true` from `voice::settings::get`. Take `worker_instance`
  out of the reply and pass it as `if_instance` alongside `if_version`
  on edits, or alongside `if_speech_version` on `voice::speak`.
  `voice::doctor` also returns the instance. It changes on every restart
  and never goes in the stored settings. Older clients that omit this
  check should close stale editors and stop playback before restoring.
  Use one active Voice writer per deployment. Events are best effort.
  After reconnecting or a failed reload, call `voice::settings::get` with
  `refresh: true` to reconcile storage under the same lock as a save.
  This can repair a version and announce a change. A plain `{}` still
  reads the live snapshot during a conflict or storage outage.
  Agent reads and writes require approval by default.
- **Direct edits.** Use the Voice functions for concurrent edits. A reload
  raises the version of a same-version edit. A lower version is repaired
  only when the rest of the record matches. If it differs, Voice keeps its
  live copy and refuses saves without overwriting the stored edit. Compare
  `voice::settings::get` with the raw speech entry before restarting. Save
  the intended content in that entry with a version above the live version.
  Restarting loads the stored version.
- **Concurrent writers.** Voice checks the stored value again before
  replacing it. The engine has no conditional `configuration::set`. If a
  direct writer changes the entry in the remaining window, Voice reports a
  conflict and tries to put back the previous value returned by the engine,
  stopping if another write is already visible. This is best effort. Others
  may see the replacement, and a crash, repeated races or a lost reply can
  prevent recovery. Inspect storage before retrying. Edits to files the
  engine has not yet loaded are outside this check.
- **Startup.** Voice needs a valid speech record before serving any
  function. If the stored record is invalid, repair or restore it through
  configuration. Starting with defaults could route audio or text to
  a different provider. On first use, Voice imports a preview build's
  `<deployment id>-speech` entry named `Voice speech settings` if present,
  then checks for inline `speech`, then uses a YAML seed or defaults.
  Only the first available record is imported. A broken import stops
  startup. A supplied YAML file must itself be valid.
- **Upgrades and rollback.** Stop preview workers before upgrading.
  The separate record wins over obsolete inline settings at boot and on
  reload. The engine still expands environment references across the
  deployment, so remove any unresolved ones. The old preview entry stays
  in place and receives no further updates. Back it up and reconcile any
  changes before rolling back. A deployment cannot reuse an id still
  occupied by a preview speech record. If a preview deployment and a
  speech record already shared an id, verify ownership and restore the
  intended settings before upgrading. Back up the raw deployment, verify
  the separate record and remove inline `speech` before starting a binary
  that predates presets.

```bash
iii call voice::presets::set id=english 'preset={"chain":[{"model":"elevenlabs::eleven_v3","voice":"<voice id>"}]}'
iii call voice::speak text="Guten Morgen, alles ist bereit."   # detected as German, read by its preset
```

## Dictation over the bus

A dictation session is a live recognizer stream. The caller names a function
that receives transcript events, then pushes 16 kHz mono 16-bit PCM in ~100 ms
chunks:

```bash
iii call voice::dictation::start output_function_id=my::transcript
iii call voice::dictation::push session_id=d_… seq=1 pcm16_base64=…
iii call voice::dictation::stop session_id=d_…
```

Events carry `kind` (`partial` replaces the in-progress text, `final` commits
a segment, `closed` ends the session), `seq`, `segment`, and `text`. The worker
also calls `voice::on-transcript` with each event, so any observer receives
them; filter on `input.session_id` to follow one session.
Sessions idle for `session_idle_secs` are closed by the worker.

## Configuration

Stored in the `configuration` worker under `voice` and editable in the
console's Settings; every field takes effect on the next call, and a model or
endpointing change reloads the recognizer on next use.

| Field | Default | Meaning |
| --- | --- | --- |
| `models_dir` | `data/voice/models` | Where models live (relative to the project directory). |
| `stt.backend` | `local` | `local` (bundled recognizer), `whisper_cpp` (embedded Whisper), `openai` (any `/v1/audio/transcriptions` server), or `router` (any speech provider registered with llm-router). |
| `stt.model` | `zipformer-en-20m` | Streaming model for live words and sentence boundaries: `zipformer-en-20m` (44 MB, fastest) or `zipformer-en-large` (73 MB, fewer misheard words in the preview). |
| `stt.final_model` | `parakeet-tdt-0.6b-v2` | Second-pass model that re-decodes each utterance for the final text. Empty disables the second pass. |
| `stt.num_threads` | `2` | Decoder threads. |
| `stt.silence_after_speech_secs` | `0.8` | Trailing silence that commits an utterance. |
| `stt.silence_without_speech_secs` | `2.4` | Trailing silence that ends an empty segment. |
| `stt.max_utterance_secs` | `20` | Longest utterance before a forced commit. |
| `stt.openai.base_url`, `api_key`, `model`, `language` | OpenAI defaults | The remote transcription endpoint. `api_key` accepts `${OPENAI_API_KEY}`. |
| `stt.router.model`, `language` | empty | Router model (`provider::model`) for `voice::transcribe` and for the second pass of every dictated sentence; empty lets the router pick. Keys live in the router's Settings, not here. |
| `stt.cleanup.enabled` | `true` | Rewrite a finished dictation through a chat model (`router::complete`) before `voice::dictation::stop` returns it: grammar, punctuation, misheard words, fillers, self-corrections. Off returns the recognizer's text. |
| `stt.cleanup.model` | empty | Chat model as llm-router lists it (`provider::model`). Empty uses the default model of the first configured provider. |
| `stt.cleanup.timeout_ms` | `12000` | Longest the clean-up may take; past it the raw transcript is returned. |
| `stt.cleanup.instructions` | empty | Extra guidance for the clean-up: names, product terms, spellings, style. |
| `stt.whisper_cpp.command` | empty | Empty or `whisper-cli` uses embedded Whisper. An explicit path or custom command name selects an external program. |
| `stt.whisper_cpp.device` | `auto` | Embedded Whisper compute device. `auto` prefers Metal on macOS or Vulkan on Linux or Windows x64 and falls back to CPU. `cpu` forces CPU. |
| `stt.whisper_cpp.model` | `whisper-large-v3-turbo` | Catalog id (`whisper-tiny`, `whisper-base`, `whisper-small`, `whisper-medium`, `whisper-large-v3-turbo`) or a custom GGML file path. Download catalog models from the Voice page or `voice::models::download`; custom paths remain user-managed. |
| `stt.whisper_cpp.custom_models` | `[]` | Saved local GGML paths shown under Custom transcription models. |
| `stt.whisper_cpp.language`, `timeout_secs` | `auto`, `300` | ISO 639-1 language hint (`pt`) or automatic detection, and the transcription timeout in seconds. |
| `tts.backend` | `host` | `piper` (natural local neural voice), `host` (local WAV synthesis with `say` on macOS or `espeak-ng` on Linux, returned to the browser), `openai` (`/v1/audio/speech`, audio returned to the caller), `router` (llm-router's `router::speak`, any registered speech provider, audio returned to the caller), or `off`. |
| `tts.piper.device` | `auto` | Prefer NVIDIA CUDA, with CPU fallback; `cpu` forces CPU. Requires GPU dependencies in the Piper environment to accelerate. |
| `tts.piper.command`, `tts.piper.model` | `piper`, `piper-pt-br-faber-medium` | Local neural TTS executable and downloaded voice catalog id. Audio plays in the browser. |
| `tts.voice`, `tts.rate_wpm` | system default | Host voice and speaking rate. |
| `tts.max_speak_chars` | `4000` | Longest text one `voice::speak` call reads. |
| `tts.chat_controls` | `false` | Show `Read aloud`, `Read selection` and `Voice chat` above the chat composer. The voice page reads aloud either way. |
| `tts.openai.base_url`, `api_key`, `model`, `voice` | OpenAI defaults | The remote speech endpoint. |
| `tts.router.model`, `voice`, `format` | empty, empty, `mp3` | Router model, voice id or name, and container for `voice::speak`. A call's `language` and `speed` go to the router with the text. |
| `max_audio_bytes` | `10485760` | Largest inline (`audio_base64`) file for `voice::transcribe`. |
| `max_sessions` | `8` | Open dictation sessions across all callers. |
| `session_idle_secs` | `120` | Idle time before a session is closed. |
| `speech` (seed only) | empty | The speech settings record: presets, each language's preset and transcription models, default speed. See [Speech settings and presets](#speech-settings-and-presets). |

A local whisper server (whisper.cpp `server`, speaches, and similar) works as
the `openai` backend with an empty `api_key`.

## Functions

| Function | What it does |
| --- | --- |
| `voice::transcribe` | A WAV file (path or base64) to text with segments. |
| `voice::dictation::start` / `push` / `stop` / `list` | Live sessions. `stop` returns the cleaned `text` plus `raw_text` and `cleanup_model` when the clean-up changed it. |
| `voice::speak` | Generate audio for the requesting client to play. With presets set, reads with the named or the language's preset; `words: true` asks the router for word timings, where it returns them. On the `router` backend and with presets, `language` (BCP-47) and `speed` (0.25 to 4.0, 1.0 is the voice's own pace) reach the provider. |
| `voice::speech::prepare` | Prepare a growing Markdown snapshot without audio; returns plain text and the chunk character cap. |
| `voice::speak::stop` | Legacy compatibility: returns `stopped: 0`; browser playback is stopped locally. |
| `voice::models::list` / `voice::models::download` / `voice::models::remove` | Local model catalog, install, delete. |
| `voice::models::inspect_custom` | Check a custom Whisper GGML file on the worker and return its name and size. |
| `voice::doctor` | Backends, model state, the clean-up model, open sessions, and what the engine's traces [keep](#what-the-traces-keep) of a dictation. |
| `voice::settings::get` / `voice::settings::set` | Read or replace the speech settings record. |
| `voice::presets::list` / `get` / `set` / `remove` | Read or edit one speech preset; `remove` is refused while a language reads with it. |

## What the traces keep

iii's workers record what their functions get and answer on their trace spans,
which the engine keeps on its machine, for 30 days unless `iii-observability`
says otherwise. This worker never records them, whatever
`III_DISABLE_TRACE_PAYLOADS` says. Its spans keep names, times and errors, so an
error names the field it refuses instead of repeating it, and of a speech
service's error it keeps the status, type, code and field, not the message,
which may repeat the text.

Other workers still record what this one sends them. `voice::doctor` says what
that comes to for a dictation, as the worker is configured now:

```json
"keeps": { "sound": false, "words": true }
```

| | `sound` is `true` | `words` is `true` |
| --- | --- | --- |
| `stt.backend: router` | yes: llm-router gets the audio | yes |
| `stt.cleanup.enabled` (the default) | no: the clean-up sends text only | yes: llm-router gets the transcript |
| Neither | no | no |

It speaks of dictations alone. With `tts.backend: router` or a matching
speech preset, llm-router gets the text to read aloud and answers its
sound. This includes presets used with a local default engine. A worker that observes
`voice::on-transcript` records the words itself, and the harness labels every
span of an agent's turn with the start of its message. Without `keeps`, the
worker is older than the field, and its traces keep both.

## Events

The worker provides six event functions. Each is private (only the voice
worker calls it; anyone may observe it), takes no args, and returns the event
it is called with, so observers observe the event. The worker calls them only
while something observes them. Select events with filters on the event's
fields.

| Function | Args | Filter on | Event |
| --- | --- | --- | --- |
| `voice::on-transcript` | none | `input.session_id`, `input.kind` | `TranscriptEvent { session_id, seq, kind: partial \| final \| closed \| error, text, segment, timestamp_ms, reason? }` |
| `voice::on-session-started` | none | `input.session_id` | `SessionStartedEvent { session_id, model, timestamp_ms }` |
| `voice::on-session-stopped` | none | `input.session_id` | `SessionStoppedEvent { session_id, reason: stopped \| discarded \| idle \| shutdown, timestamp_ms }` |
| `voice::on-model-progress` | none | `input.id`, `input.done` | `Progress { id, file, received_bytes, total_bytes, done, error? }` |
| `voice::on-hotkey` | none | `input.action` | `HotkeyEvent { key: fn, action: down \| up \| chord, timestamp_ms }`; macOS only, with Input Monitoring for the app running iii (`voice::doctor` reports `fn_key`) |
| `voice::on-settings-changed` | none | `input.version` | `SettingsChangedEvent { version, timestamp_ms }`: the speech settings record changed |

Follow one dictation session's transcript:

```ts
iii.observe(
  { function_id: 'voice::on-transcript', filters: { 'input.session_id': { $eq: sessionId } }, capture: ['output'] },
  'my::transcript',
)
```

The session's own `output_function_id` receives every event with a plain
call, whether or not anything observes `voice::on-transcript`.

The worker observes `configuration::on-updated` (filters on `input.id` and
`input.event_type`) to hot-reload its settings, and `ade::ui::asset`
(through the shared console UI crate) to serve its console page. The console
page observes `voice::on-model-progress` and `voice::on-hotkey`, and
`harness::on-turn-started`, `harness::on-turn-completed` and
`session::on-message-*` with filters on `input.session_id`.

## Limits

- Zipformer live words and Parakeet v2 are English-only. Parakeet v3 and Orukeet
  produce final transcripts in 25 European languages, including Portuguese.
  Whisper and remote backends offer additional transcription languages. Piper
  reading voices cover the languages listed in the catalog.
- WAV is the only container decoded. Convert other formats first, for
  example `ffmpeg -i in.m4a -ac 1 -ar 16000 out.wav`.
- Every read-aloud backend returns audio to the requesting browser; nothing
  plays on the worker machine. Local synthesis returns a complete WAV, not a stream.
- Prebuilt binaries cover macOS (Intel and Apple silicon), Windows x64 (MSVC), and
  x86_64 glibc Linux. The speech engine publishes no static no-TTS archive for Linux on
  aarch64, musl or 32-bit ARM, and the build only accepts archives whose
  SHA-256 it pins.

## Licenses

The worker is Apache-2.0. [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) lists bundled components and the documented child-process and service integrations with their licenses and sources. If you configure a custom child-process command or model, review that artifact and its license separately. In short: sherpa-onnx and its Kaldi-derived libraries are Apache-2.0, ONNX Runtime is MIT, KISS FFT is BSD-3-Clause; the streaming Zipformer model is Apache-2.0 and Parakeet TDT 0.6B v2 is NVIDIA's under CC BY 4.0, with the attribution text in the notices file. The build links the no-TTS archives and drops espeak-ng and its `ucd` tables (GPL-3.0), so no GPL code is in the binary; on Linux, read-aloud runs `espeak-ng` as a separate program when it is installed. Models are downloaded on the worker machine from Hugging Face (ONNX transcription models may download on first use; Whisper and Piper require an explicit download), and `voice::models::list` reports each model's license, author and source.

## Development

Building Voice requires CMake 3.19 or later and a C++ compiler. Install libclang to generate Whisper bindings for the host ABI. On Linux,\n`WHISPER_DONT_GENERATE_BINDINGS=1` can use the bindings shipped with\n`whisper-rs-sys` instead. Do not set this on Windows: those bindings use glibc layouts.
Windows x64 builds need the MSVC C++ tools and the Vulkan SDK (`VULKAN_SDK`
set, `glslc` on `PATH`). Build from the repository with:

```powershell
cargo build --locked --release --manifest-path voice/Cargo.toml
```

The SDK is not needed to run Voice.
Linux builds also need the Vulkan development headers and `glslc` to compile
the embedded GPU backend. Build from the Workers checkout so Cargo reads the
Whisper CMake hook in the root `.cargo/config.toml`. After a change to that
hook, run `cargo clean -p whisper-rs-sys` in the Voice crate before rebuilding
against an existing target directory.

The Linux build omits Whisper's unused text-prompt tokenizer and regex token
suppression. Whisper built with GCC 15.2 and the pinned ONNX Runtime archive
built with GCC 11.2 emitted incompatible libstdc++ regex scanner symbols.
The release check verifies that the Whisper archive contributes no regex
symbols.

```bash
cd voice
cargo build                 # builds ui/ with pnpm first
cargo test
III_VOICE_UI_WATCH=1 cargo run   # hot-reloads the console UI from ui/dist
```

Run `III_ENGINE_BIN=/path/to/iii cargo test --locked --test speech_configuration`
with iii 0.28.0, Python 3 and Node 22 as in CI. This checks concurrent
configuration writes and starts Voice on fresh engines to verify inline
and preview imports. It observes a preset save, checks the stored record,
tries a stale edit, changes the speed and removes the preset. No speech
models, microphone or provider account are needed.

Run the recognizer against real audio with the model on disk:

```bash
VOICE_TEST_DOWNLOAD=1 VOICE_TEST_WAV=./clip.wav cargo test --test engine_live -- --nocapture
```

For the embedded Whisper smoke test, keep `whisper-cli` off `PATH`. Supply a
Portuguese WAV and a directory containing `whisper-tiny/ggml-tiny.bin`. Set
`VOICE_TEST_WHISPER_EXPECT` to text from the clip. For example, use
`2932522176903992902.wav` from the `pt_br` test split of [Google FLEURS](https://huggingface.co/datasets/google/fleurs)
(CC BY 4.0), converted to 16-bit PCM WAV.

```bash
VOICE_TEST_WHISPER_MODELS_DIR=/path/to/models VOICE_TEST_WAV=./portuguese.wav \
  VOICE_TEST_WHISPER_EXPECT=governador cargo test --locked --test engine_live \
  embedded_whisper_transcribes_portuguese_without_cli -- --nocapture
```
