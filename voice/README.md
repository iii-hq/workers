# voice

Speak to the console. The voice worker turns microphone audio into text,
transcribes recordings to timestamped segments, and reads replies aloud. You
choose who listens and who reads aloud, each on its own: a service with your own
key (ElevenLabs, Sarvam AI, a provider you wrote), a server of yours, a model
that runs on this engine, or nobody. Nothing is downloaded, and nothing leaves
the machine, before you choose it: see
[Who listens and who reads aloud](#who-listens-and-who-reads-aloud). One thing
is on beside your choice, a local model included: the text of a dictation then
goes to a chat model that tidies it, unless you turn the clean-up off.

A dictation can have two passes. With a small streaming model on this engine,
words show as you speak. Whoever you chose to listen then writes each finished
sentence, with punctuation and casing. Without the streaming model, each
sentence comes when it ends.

Three surfaces, one worker:

1. **A mic in every chat.** A `Dictate` button joins the composer toolbar
   beside attach (the chat header on consoles without that slot). Click to
   toggle or hold to talk; from the keyboard, **Ctrl+Shift+D** on a Mac and
   **Alt+Shift+D** elsewhere does the same, from the message box or anywhere
   in the chat: tap to start and tap to stop, or hold the chord while you
   talk and let go (the palette lists it as `Chat: Dictate`). While you
   speak the mic turns blue and glows with your voice; the cleaned-up text
   lands in the composer when you stop, ready to edit before sending. `As I said
   it`, right above the composer, puts the words you said in its place, and
   another click puts it back.
2. **Clean-up.** When you stop, the whole transcript goes once through a
   chat model via llm-router (`stt.cleanup`, on by default) that rewrites it
   into what you meant: grammar, punctuation and casing fixed, misheard words
   and pronouns corrected from context, fillers and false starts dropped.
   What you take back while you speak is left out, in any language: "agenda
   para as 10h, não, pra as 12h" comes as "Agenda para as 12h." What you list
   comes as a Markdown list, numbered when you say an order. A slow or missing
   model hands the raw text back, and `raw_text` keeps what you said, word for
   word, beside the text.
   The model is asked to change nothing else, and its reply is compared with
   what you said, [word by word](#what-the-clean-up-may-change).
   With the clean-up on, the text and the hints leave for that model; the
   sound never does. `cleanup: false` in `voice::dictation::stop` skips it for
   one dictation, and the switch under your choice on **Setup** turns it off.
   An app that has a dictated text already gets the same from
   [`voice::cleanup`](#a-text-you-already-have).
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

That installs the worker alone: no model comes with it, and none is downloaded
by itself. Open the `voice` page and choose on **Setup**. An engine that already
has its models goes on as it was.

## Who listens and who reads aloud

Listening and reading aloud are two choices. Each is one of:

| | Needs | Where it goes |
| --- | --- | --- |
| A service: every provider worker registered with llm-router that listens or reads, and those of the [worker registry](https://workers.iii.dev) with the tags `provider` and `stt` or `tts` | its worker and your key | to that service, under your account |
| Another address: a server of your own that speaks as OpenAI's does | the address, the id of a model, a key if it asks for one | to that address |
| A model on this engine | a download, with its size on the button | the sound, and a text read aloud, nowhere |
| Off | nothing | nowhere |

Whoever listens, the text of a dictation then goes to the chat model of the
clean-up while that is on, which is the default. `cleanup` beside the options
that listen says so and names the provider, and **Setup** draws it with its
switch right under "Where it goes".

`voice::choices::list` answers all of it, in sentences ready for a screen: what
each option still `needs`, in order, its size on disk and in memory, and
`goes_to`. A need of the kind `worker` with `installed: true` is one that comes
by itself: it is starting, or restarts, and there is nothing to add. One that
failed or that somebody stopped has `stopped: true`, and `compose::add` starts it
again. Voice knows this from Compose, and waits five minutes for one that comes:
then `voice::on-choice` says `options`, and the need has neither field and says
that the worker does not answer. Without Compose every worker that is not there
reads as one to add. `voice::choices::set` makes a choice:

```bash
iii call voice::choices::set for=reading option=service:elevenlabs
iii call voice::choices::set for=listening option=engine:parakeet-tdt-0.6b-v3 live_words=true download=true size="715 MB"
```

- **`download: true` is the yes to a size.** Without it a choice whose model is
  missing is refused with `model_missing` and the whole size, the graphics
  card's program included. With it the answer is `applied: false`: what was
  chosen before goes on working, and the new one takes its place when its files
  are here. `voice::choices::cancel` stops it. From anywhere but the person's
  own screens [the size is said](#functions) in the call too: the one the refusal
  names, which is more on a computer with a graphics card.
- **A provider you write appears by itself.** Register
  `provider::<id>::transcribe` or `provider::<id>::speak` with llm-router (see
  its README, "Speech providers") and it is among the options, with nothing to
  change here. `provider::<id>::voices` gives it a voice picker, and
  `provider::<id>::check` the check below, `provider::<id>::transcribe_live`
  [live words](#live-words).
- **No function of Voice takes a key.** The page sends it from your browser to
  the `secrets` worker, and llm-router reads it there. For a server of your own,
  `key_ref` names a secret (`secret://NAME`) that Voice reads when it calls, and
  never writes down. A key belongs to its address: `set` without `key_ref` keeps
  it while the address is the same and leaves it out when the address is another,
  and an empty `key_ref` removes it. An `api_key` you wrote in the settings by
  hand stays there, and the option says `key_kept` without showing it.
- **`voice::choices::check`** asks the service what the key may do, permission by
  permission: signs in, reads aloud, writes speech, lists voices, shows credits.
  It spends nothing; what cannot be known for free is `unknown`, and
  `spend: true` settles it with two characters and a second of silence. A key
  that misses the other half is still a choice.
- **`voice::voices::list`** lists the voices of a service by name, your own and
  cloned ones first, with a search. `sample.url` plays one for free; without it
  `voice::voices::sample` says a sentence, in the language you name or the
  voice's own, and answers its sound with the sentence in `text`; `sample.says`
  tells that it uses your account.
- **Service failures.** When a service fails, the error
  says what happened and the ways out (`ways_out`: another key, the account, try
  again, choose another). Voice only tries another service when a
  [speech preset](#speech-settings-and-presets) specifies a fallback chain.
- **`voice::choices::remove`** tells what goes and what stays when you take a
  service out. With `apply: true` it turns off the default choices that use it.
  **Language overrides and presets stay.** When a final transcription model
  or a non-device preset entry names the service or omits the provider,
  `stays` includes `speech_settings` in both the preview and the reply.
  These routes can still send audio or text to the service while it is
  available, for example when Chat keeps its worker and key.
  Check `voice::settings::get` and change those routes before removal.

`voice::on-choice` says when a choice was made, how a download goes, and when the
options changed because a provider came, went, or got its key, or because a model
was removed. A provider that restarts goes and comes: `needs` says so in between,
and `options` comes again when it is back or gives up.

### The country of the voice

"Portuguese, as in Brazil" is a choice of its own, one for each language:

```bash
iii call voice::choices::set --json '{"for": "reading", "accents": ["pt-BR"]}'
```

- What is read in Portuguese then sounds of Brazil, whether the caller says `pt`,
  `pt-PT` or `pt-BR`. A text in English stays as it is, with a country of its own
  if `en-GB` is in the list too.
- **How** depends on who reads. A model of ElevenLabs that takes directions (v3,
  v4) is told, so a voice you designed, which is from nowhere, has the accent as
  well. ElevenLabs charges for those words, some 30 characters, with each request:
  once for a message, and once for each sentence of a talk, where short sentences
  cost almost twice as much with them. With the other models, Piper and the
  computer's own voice, the voice alone decides: Piper and the computer read with
  one from there when it is here, unless the call names another. On a Mac that is
  the best one that was downloaded, never one of its joke voices.
  `voice::choices::list` says it by option (`accents`, `countries`) and by model
  (`accent`: `asked` or `voice`).
- **The caller says the `language`** of the text. Without one, as the ADE reads
  today, nobody knows which country to take, and none is.
- **A preset reads with its own voice and settings.** The country is for what no
  preset reads, so a default preset that takes a language without one of its own
  reads it without the country.
- **A region that only comes with a call asks for nothing**, and costs nothing:
  apps have always sent `pt-BR`. `voice::voices::sample` is the exception, there
  the region is the one to hear.
- `voice::voices::list` with a region has the voices from there first, and `from`
  on each whose country is known.
- An empty list goes back to each voice as it is.
- **Going back to a Voice from before this one** needs the countries and the
  summary cleared first: it refuses the settings it does not know, and does not
  start.

  ```bash
  iii call voice::choices::set --json '{"for": "reading", "accents": [],
    "summary": {"on": false, "model": "", "instructions": ""}}'
  ```

### A summary before a message is read

An answer with paths, tables and code is long to listen to. A chat model may
first tell it as a person would:

```bash
iii call voice::choices::set --json \
  '{"for": "reading", "summary": {"on": true, "model": "anthropic::<model>"}}'
iii call voice::speech::summarize --json \
  '{"text": "<the whole message>", "agreed": ["anthropic"]}'
```

- It is off, and nobody is chosen for you. `model` is one that llm-router lists:
  an account of Claude Code or Codex, or a provider with a key. **That one and
  nobody in its place**: when it fails the message is not sent to another.
- **The message is never lost.** `text` in the answer is always there to be read:
  the summary, or the message as it came with `summarized: false` and `why`
  (`off`, `short`, `too_long`, `nobody`, `not_agreed`, `stays_on_engine`,
  `timed_out`, `empty`, `longer`, `failed`). Past the time the question is taken
  back from the model as well. An error of the function means that
  the call itself was wrong.
- `instructions` is a prompt of your own, whole, in the place of Voice's; empty
  goes back to ours, which `voice::choices::list` shows in
  `summary.default_instructions`. Neither it nor `model` takes a `${NAME}`, also
  not from the settings: they are shown, and go to a model.
- **`agreed` is needed**, with the id of who summarizes: the yes of the person to
  that one, as [below](#who-the-person-said-yes-to). Without it only a model on
  the engine's own machine does it, and any other answers `not_agreed` with
  nothing sent. A step of a pipe has only a model of the engine, whatever it
  says. A summary that is remembered goes only to a call that could have asked
  for it.
- The app calls it once with the whole message and reads the answer. The last 32
  are kept in memory, so the same message is not paid for twice. A message under
  200 characters is read as it is.
- **Not in a [talk](#calls-the-live-side-chat)**, where the answer is read while it
  is still being written.

### Who the person said yes to

The choice is of the whole engine, and an app asks its own person: "Send what
you say to ElevenLabs?" Between that yes and the call somebody else may have
chosen another. So the call brings the yes along, in `agreed`, and Voice looks at
it where it knows who gets the sound:

```bash
iii call voice::speak --json '{"text": "Two runs passed.", "agreed": ["elevenlabs"]}'
```

- `agreed` is a list of ids: `provider` of an option in `voice::choices::list`,
  such as `elevenlabs`, or `address:<host>` for a server of the person's own.
  `voice::dictation::start`, `voice::transcribe`, `voice::speak` and
  `voice::call::start` take it. So do `voice::dictation::stop` and
  `voice::cleanup`, for who tidies the text: they refuse nothing, and answer the
  text as it was with a `cleanup_problem`.
- **Anybody else gets nothing.** The call is refused with `not_agreed`, the
  `service` that would have got it, and `ways_out: ["agree", "choose"]`: ask the
  person, then make the same call with that id in the list. A model on the
  engine (`engine:…`) needs no yes. A service does, whatever its address.
- **Nobody takes its place.** The router gives a model whose provider it does not
  know to whoever has one of that name, or to its default provider. A call with
  `agreed` names the provider beside the model, so it goes there or fails.
- **Language and preset choices.** With `agreed`, Voice checks the final
  recognizer selected for the language. A preset needs a qualified
  `provider::model` and agreement for every reachable provider, including
  fallbacks, before the first attempt. Side chats bypass presets.
- **What goes on stays with who has it.** A dictation keeps who it began with to
  its end, live words included. In a call each stretch and each sentence looks
  again: somebody chosen meanwhile gets it with a yes, and without one the call
  goes on as it was. A stretch ends when the app closes a sentence, with `done`
  or, muted, an empty chunk. Until then the sentences that a silence ends still
  go to who the stretch began with, and whoever was chosen meanwhile hears
  nothing: so it is in a hands-free talk that sends neither.
- **A call has two sides**, and a yes to read the answers is none to hear the
  person. `voice::call::start` takes a list for each, and goes by them through
  the whole call, and for the sentence of a call that it takes the place of:

  ```json
  { "agreed":     ["elevenlabs", "sarvam"],
    "agreed_for": { "listening": ["elevenlabs"], "reading": ["sarvam"] } }
  ```

  Both lists are needed, `[]` for no yes; `agreed` is not looked at then. An app
  sends both fields: a Voice of before ignores `agreed_for` and goes by `agreed`.
  With `agreed` alone, as apps of before send it, a yes counts for both sides:
  choose `sarvam` to listen in the middle of that call, and it gets what the
  person says next. The other functions do one thing each, so their `agreed` is
  for that.
- **Turning listening off** (including by removing the default listener)
  stops the call from sending audio. `push` is refused with `listening_off`.
  The unfinished sentence goes to nobody. Once another listener is
  chosen, start a new call. A dictation goes on to its end.
- **A yes taken back in the middle** ends the call or the dictation:
  `voice::call::stop` or `voice::dictation::stop`, with `discard: true`. Without
  it the last sentence still goes to who listens, to be written.
- **The clean-up has its own**, in `voice::dictation::stop`: `cleanup.provider`
  beside the options that listen is who tidies (`local: true` runs on the
  engine's own machine and needs no yes). Without it neither the text nor the
  `hints` go to them: `text` is what was said, and `cleanup_problem` says why.
  Its code `stays_on_engine` asks for no yes: a step of a pipe had a part in
  the dictation, or Voice could not tell who did, and no yes changes that.
  `stop` without `agreed` goes by the one of `start`. `voice::cleanup` takes it
  for its text, and answers the same.
- **Absent, nothing is refused**, and every caller of before works as it did.
  A Voice of before ignores the field: `provider` on the options of
  `voice::choices::list` tells that this one looks at it.

### Live words

The words of a dictation, or of a call, can be on the screen while they are
said. Two things write them:

- **The live model of this engine**: English only, and nothing leaves it.
- **The service that listens**, when its provider can (`live_from` of its option
  names it): in the languages it writes. **It charges for all the sound sent,
  silence too**, so it is off until you turn it on.

```bash
iii call voice::choices::set for=listening option=service:elevenlabs \
  live_words=true live_words_from=service:elevenlabs
```

That yes holds while that service listens and live words are on. Turn either
off, remove the service, or put another in its place, here, in a settings form or
on the llm-router's page, and it is over: when the service comes back it writes
nothing live until you say yes again, and only `voice::choices::set` takes it. A
yes that another screen writes into the settings does not count. What changes
while this worker is stopped is seen when it starts, by the settings alone: a
service that left and came back in between keeps its yes.

A language setting that selects a different final model sends whole
sentences to that model. It does not turn on paid live words for it.

With a service each sentence is one call of `router::transcribe_live`:

- **Only what you say is sent**, from a fifth of a second before the sentence to
  a third after it, pauses inside it included. A quiet room sends nothing,
  nor does a short knock. A loud noise of a fifth of a second or more is taken
  for speech until the service answers with nothing: about a second of sound,
  sent live and once more whole.
- **The answer is the final text.** The sentence is not sent, or paid, a second
  time, with three exceptions: one of less than 3 seconds that comes back empty
  (a service may need the first seconds to begin), the one in which the service
  fails, and one in which the microphone brings nothing for 8 seconds.
- **One sentence at a time.** The next goes live once the one before has its
  text, with what was said of it so far; one that ended by then goes whole. So a
  service that takes the sound and never answers is paid for one sentence more,
  not for all that you say in the 8 seconds in which Voice waits for it.
- **When it fails nothing is lost.** The sentence goes whole, as without live
  words, and so does the rest of the dictation. A `partial` with empty text and
  the problem `live_words_stopped` says it once, and `stop` repeats it. If
  the service cannot write the whole sentence either, the words you saw stand.
- **ElevenLabs begins to write after 2 seconds of sound**, so a shorter sentence
  shows no words before its final text.
- **`live_words` in the answer of `start` is what will happen**, not what the
  settings ask: `false` when the router or the provider is of before live words,
  the key is gone, or neither says so within 0.7 s. The sentences then go whole,
  with no notice.

## Memory

A model is loaded when it is first used and leaves memory after
`unload_after_minutes` without use (5; 0 keeps it), with the helper process of
the graphics card. The next sentence waits for it to load again. A page that
asks how Voice stands (`voice::doctor`, `voice::choices::list`) is not use.

| Model | Runs on | Takes | After it left | First sentence | The next ones | The first after it left |
| --- | --- | --- | --- | --- | --- | --- |
| Parakeet v3 | processor | 1,090 MB | 20 MB | 1.4 s | 0.08 s | 1.1 s |
| Parakeet v3 | graphics card | 230 MB | 0 | 0.6 s | 0.05 s | 0.2 s |
| Parakeet v2 | processor | 1,080 MB | 20 MB | 1.3 s | 0.1 s | 1.1 s |
| Parakeet v2 | graphics card | 180 MB | 0 | 0.2 s | 0.04 s | 0.6 s |
| Whisper base | processor | 390 MB | 6 MB | 4.4 s | 4.9 s | 4.1 s |
| Whisper tiny | processor | 250 MB | 6 MB | 2.2 s | 2.2 s | 2.2 s |
| Whisper base | graphics card | 110 MB | 80 MB | 0.3 s | 0.1 s | 0.1 s |
| Zipformer (live words) | processor | 90 MB | 20 MB | listens after 0.3 s | after 3 ms | after 0.2 s |
| Piper | processor | 160 MB (x-low), 170 MB (low), 200 MB (medium) or 270 MB (high) while it reads, 0 between sentences | 0 | 0.5 s | 0.3 s | 0.3 s |

The worker alone takes 55 MB. Measured on Linux, on a Ryzen 7 9800X3D with a
Radeon RX 9070 series card and the default 2 threads, with 2.3 seconds of
speech. "Takes" is what the worker and its helper grew by; the graphics card's
own memory is not in it. Whisper's program for the graphics card stays once it
was used. The option of a model says it when the machine has less free than the
model takes on the processor.

## Hardware acceleration for Parakeet and Orukeet

Choose a model in **Voice → Setup**. The program that uses the graphics card is
part of the download, and its size is on the button. Without it the model runs
on the processor, and `faster` in the option offers it later. On Linux x86-64,
Voice tries CUDA for Parakeet and Orukeet when an NVIDIA GPU, its driver, CUDA 12
or 13, and cuDNN 9 are available to the worker. It checks the matching ONNX
Runtime from the sherpa-onnx release and keeps it under `data/voice/runtime`
for offline reuse.

On Windows x64, Voice tries CUDA first when the NVIDIA driver reports a device
and CUDA 12 runtime and cuBLAS DLLs are on `PATH`. It loads a checksum-pinned
`transcribe.cpp` CUDA runtime and GGUF weights in a separate process. No CUDA
toolkit is needed to build Voice or use its CPU fallback.

On Windows or Linux x86-64 with a Vulkan GPU, when CUDA is unavailable or fails, Voice uses
`transcribe.cpp` for Parakeet v2, Parakeet v3, and Orukeet, with the model's
verified Q8 GGUF weights. The ONNX weights remain available for CPU fallback. The selected model ID stays the
same for file transcription and dictation.

On macOS 15.5 or newer, Voice prefers Core ML when a Metal device is available.
It uses the matching shared runtime from the same release. Core ML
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
iii call voice::models::download id=whisper-tiny size="78 MB"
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

A link that is written out is said by its site, and the path of a file by its
last name: `https://github.com/acme/shop/pull/7` is "github.com", and
`src/sync/retry.ts` is "retry.ts". `and/or`, `km/h`, `allow/deny` and dates stay whole. The
rule and its examples are in
[spoken-examples.json](./tests/fixtures/spoken-examples.json).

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

The Voice page opens **Setup** while nobody listens, and **Overview** after that.
You can reopen Setup from the first item in the sidebar. It begins with the two
choices of [Who listens and who reads aloud](#who-listens-and-who-reads-aloud).

Below them, **Find a model for your language** listens to a sentence and tells
which models of this engine know it. Telling the language takes Whisper tiny
(78 MB): the button says so while it is not here.

Review the detected language and choose a transcription model. It recommends
Parakeet TDT 0.6B v2 for English and Parakeet v3 for the other languages it
supports, else Whisper base, with compatible alternatives, their sizes and
whether they are installed. Select **Download selected models** to get the
transcription model and the live one, with progress. When Piper is available it
also recommends a read-aloud voice for the detected language, of your browser's
region when that matches. The settings change after the downloads finish. You can
change the speech model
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

- **Which preset reads.** An explicit `preset` selects that preset. An
  explicit `voice` bypasses presets. Supplying both is an error.
  Otherwise, a supplied `language` selects its matching preset or the
  preset of `default_language` if there is no match.
  With no language or `language: auto`, **a single configured language
  with a preset reads all text**, even text in another language or just
  digits. This can send text to a provider even with a local default engine.
  With several such languages, Voice detects the language among them
  using character trigrams without downloading a model. When several
  tags match a confident detection, the default wins if it matches.
  Otherwise the first matching tag in key order wins. A weak guess yields
  to the default preset if there is one. If detection has no guess, Voice
  tries the default preset. When no preset is selected, `tts.backend` reads.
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
  Manual playback sends `if_speech_version` and `max_attempts` to `voice::speak`.
  When reading is unavailable, the visible page and chat controls also
  recheck on focus, a pointer press or a key press, at most once every
  30 seconds per view. An idle page waits for an event or a refresh.
  Queued chat also limits attempts. It checks the worker instance and
  reading route so a speed edit can take effect without interrupting a reply.
  Queued chat sets `require_provider: true`. When the router default
  can read and `tts.router.model` is empty or a bare ID, `voice::doctor` asks
  `router::speech::target` which provider would get the text. The lookup
  sends no text.
  With older routers that lack this function, Voice checks the catalog.
  An empty model selects the first registered TTS provider by ID and leaves
  the model up to that provider. A bare ID needs one TTS owner. For a qualified
  `provider::model`, Voice reports the named provider even if the catalog
  omits the model. A default that no chat text can reach is left out.
  The chat row shows the router default provider before playback. Each
  chunk echoes `chat_router_provider` as `if_router_provider`. Voice checks it against
  the last reported choice for that route and sends the provider explicitly
  without looking it up again. If the lookup fails or times out, Voice
  keeps the last provider for the same reading settings. If the router
  picks a different provider or can no longer pick one, Voice advances
  `tts_revision` and stops the old queue even if the provider returns later. An older
  overlapping check cannot replace a newer report.
  If Voice cannot identify a provider, the button is
  disabled and `chat_problem` explains why. Choose `provider::model` to
  specify the destination. Each automatic preset needs a worker voice and
  qualified IDs for all reachable attempts, including fallbacks.
  Manual playback still accepts bare IDs without provider settings.
  A report showing only Host or Piper sets `local_only: true`, which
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
  so those ids must be router models there. Voice stores `transcribe.live`
  and `transcribe.cleanup` for clients. Use the listening choices for live
  words and `stt.cleanup` for dictation clean-up. `voice::doctor` reports the
  target for a new session as `stt.dictation_model`. Stop open sessions
  before changing providers. A session keeps its original second-pass
  settings until stopped. Its `model` names the requested models.
  In `voice::dictation::list` and `voice::dictation::stop`, `final_models`
  lists the distinct provider and model IDs reported by the router for
  whole-sentence second passes that returned text. It excludes sentences
  finalized by live transcription, failed attempts and timeouts.
- **The Voices page.** The voice page's Voices section lists the presets with
  a Preview that sends the sample to the preset's providers for playback
  in this browser. Without a text of your own the sample is a short sentence
  in a language the preset is assigned to (the default language first), else in
  the only language the router lists for its voice, else in English.
  Providers may charge for these requests. Preview requires
  `provider::model` for every voice the worker can try, including fallbacks.
  Edit bare IDs first. Device-only entries are skipped. With fallback set
  to `fail`, only the first worker voice needs a provider. The editor
  lets you change a preset's voices
  (models from `router::models::list`, voices from `router::voices::list`
  as suggestions, with any voice ID accepted as input), its fallback
  and tag. You can add or remove languages, assign their presets, pick the
  language for unclear text and set the default speed. It follows
  `voice::on-settings-changed` and refreshes on reconnect, when the tab
  becomes visible and when it comes back online while visible. If the
  subscription fails to start or you suspect a missed event, press Refresh.
  Refresh also accepts a lower version after a restore and restart.
  If Voice restarts while you edit a preset, the draft stays visible
  and Save is disabled. Copy any edits you want to keep, press Refresh,
  then cancel and reopen the editor to review the restored preset.
- **Changes are live and announced.** `voice::settings::set` replaces the
  record and `voice::presets::set` / `remove` edit one preset; a write that
  changes something raises `version`, takes effect on the next call with no
  restart, and emits `voice::on-settings-changed { version }`. Pass
  `if_version` to refuse a write when the record changed since you read it.
  A restore can reuse a version. For a guard across restarts also request
  `with_instance: true` from `voice::settings::get`. Take `worker_instance`
  out of the reply and pass it as `if_instance` alongside `if_version`
  on edits, or alongside `if_speech_version` on `voice::speak`.
  `voice::doctor` also returns the instance and a separate `tts_revision`.
  For routes that can send text to a provider, the console passes
  `if_tts_revision` to reject queued text after a change to the reading
  engine, reported router default, language settings or presets.
  Local-only playback can switch
  between local engines. The instance changes on every restart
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
  function. For a broken speech record with the Voice name and wrapper,
  startup restores its schema without replacing the value. Repair the named
  entry with `configuration::set` and restart Voice. If the name or wrapper
  is damaged, restore the entry from a known good backup. Starting with
  defaults could route audio or text to a different provider. If the
  hashed entry is absent, Voice imports a preview build's
  `<deployment id>-speech` entry named `Voice speech settings` if present,
  then checks for inline `speech`, then uses a YAML seed or defaults.
  Only the first available record is imported. A broken import stops
  startup. If a registered entry at the preview ID has a missing or blank
  name, verify ownership and restore the name before retrying. After an
  engine restart the name remains even if the schema is absent.
  Compose can supply a value before registration. In that case
  `configuration::schema` returns `NOT_FOUND` and Voice leaves the value
  for its own deployment. Once the configuration observer is
  active, Voice checks storage again for a speech edit missed during startup.
  A missing or invalid `--config` file warns and allows a restart
  only when the engine already has both the deployment and separate speech
  record. Voice will not seed either entry from defaults in this case.
  For a first installation or import, fix the file or omit the option.
- **Upgrades and rollback.** Before the first upgrade, fix or remove a
  stale `--config`. Earlier versions ignored a broken seed. This version
  stops with a broken seed if the speech record is missing, even if inline or
  preview settings exist. Voice chat can still use an empty or bare
  router default when the router identifies a provider. If it cannot,
  choose `provider::model` or use manual reading.
  The inline and preview imports are for
  people who ran preview builds of speech settings before their first
  release. A deployment upgrading from a version without speech settings
  has no presets to migrate.
  The separate record wins over obsolete inline settings at boot and on
  reload. The engine still expands environment references across the
  deployment, so remove any unresolved ones.

  1. A version without a [country and a summary](#the-country-of-the-voice)
     does not start while they are set. Before going back to one, note
     them and clear them while Voice still runs. Then, before each switch,
     pause speech traffic and stop the old worker.
     Back up the raw deployment and its actual speech entries before
     upgrading or rolling back. Verify ownership first if a preview
     deployment shared an ID with a speech entry. A deployment cannot
     reuse an ID occupied by a speech record.
  2. Check the preview build as well as the deployment ID. The earliest
     previews kept `speech` in the deployment. The first builds with a
     separate record used `<deployment id>-speech` for IDs up to 57 ASCII
     characters and the hashed entry for longer IDs. Later previews use
     the hashed entry for every ID. If the preview used the hashed entry,
     both builds write the same record and there is no separate rollback
     copy. This version imports a suffix or inline record only when the
     hashed entry is absent.
  3. Before starting a preview again, restore or reconcile the settings
     in the entry it reads and check compatibility with that build.
     Before starting a version that predates presets, verify the separate
     backup and remove inline `speech` from the deployment.
  4. On the next upgrade, reconcile any edits made during rollback with
     the hashed record. An existing record takes precedence even if the
     preview or inline settings changed. Start only the intended worker
     and check the active providers, presets and language assignments
     with `voice::settings::get` and `voice::doctor` before resuming traffic.

The example assumes the YAML above seeded both presets and language
mappings, with real voice IDs. The first command replaces only `english`.
The second uses the existing `de` mapping to select `deutsch`.

```bash
iii call voice::presets::set id=english 'preset={"chain":[{"model":"elevenlabs::eleven_v3","voice":"<voice id>"}]}'
iii call voice::speak language=de text="Guten Morgen, alles ist bereit."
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

`seq` counts the chunks, one by one. Chunks that overtake each other on the way
are put back in order, but one that comes more than 250 ms after its place is
refused, and its sound is lost. To lose nothing, send one push at a time, with
all that was recorded since the last one (at most 64 KiB, two seconds), and send
the same chunk again when no answer came: refused then, it had arrived. No size
loses a word, but chunks of a second or more can join two sentences into one
`final`. A sentence whose second pass hears nothing is dropped, whatever the
live words were.

`language` names what is spoken, as a BCP-47 tag (`en`, `pt-BR`). The live
model writes English only, so in any other language `live_words` answers
`false`, unless [the service that listens](#live-words) shows them: the volume closes each sentence after `stt.silence_after_speech_secs`
of silence, and it arrives whole, written by the second-pass model. In English,
a short sentence the live model wrote nothing of arrives that way too, when
`language` is given. When no installed model writes the language, `start` is
refused with the one to download, as a JSON object in the error's message. The
same goes for English and for a call without `language`:

```json
{ "code": "model_missing", "message": "…", "for": "listening", "language": "pt-BR",
  "model": { "id": "parakeet-tdt-0.6b-v3", "name": "…", "size_bytes": 670576784 },
  "size_bytes": 1410085360, "ways_out": ["download", "choose"] }
```

A service that fails answers the same shape, with `service` in place of `model`:
`key_missing`, `key_refused`, `key_permission`, `plan_denied`, `credits_over`, `rate_limited`,
`offline`, `service_failed`, `voice_gone`, and `not_agreed` before anything is
sent. `worker_missing` is a worker to install. `worker_away` is one that is not
there now, and `ways_out` says what helps: `again` for one that is starting,
`install` for one that failed or was stopped, which adding it again starts, and
both, `again` first, where Voice cannot tell or has waited five minutes for it.
Voice asks Compose. In a dictation `problem` carries it in
the event of that sentence and in the answer of `stop`; the rest of the dictation
goes on. `live_words_stopped`, in a `partial` with no text, loses nothing: show
its sentence.

`stop` takes three fields for that dictation alone: [`agreed`](#who-the-person-said-yes-to), `hints`, up to 40 names and
terms of up to 80 characters the person may have said, which the clean-up uses
to spell them, and `cleanup`, which runs or skips the clean-up whatever the
settings say. The `hints` go to the model of the clean-up and to nobody else, not
to who listens. `cleanup_error` says why a clean-up that was wanted did not run,
and `error` why part of the speech has no text. A dictation that heard sound, or
lasted three seconds, and has no word in it answers an empty `text` and a
`problem` with the code `no_words`, for the person to hear of it: "Voice heard no
words. Speak closer to the microphone, or where it is quieter."

`voice::speak` takes a `language` too. On Piper the configured voice reads when
it speaks the language, else an installed one that does; without one the
request is refused with the voice to download. `voice` names an installed voice
by its catalog id. The answer has `duration_secs`, the length of the audio.

### A text you already have

`voice::cleanup` is the clean-up alone, for a text that something else wrote: a
dictation app, a phone, a gateway.

```bash
iii call voice::cleanup text="um send it to Ana I mean to Paul today"
```

```json
{ "text": "Send it to Paul today.", "raw_text": "um send it to Ana I mean to Paul today",
  "cleanup_model": "provider::model" }
```

`hints`, `cleanup` and `agreed` are those of `stop`, and so is the answer, with
the same settings, model and [comparison](#what-the-clean-up-may-change). `text`
can always be used: when the clean-up is off, fails, takes too long or is
refused, and for fewer than four words, it is the text you sent. A text of over
5952 characters or 3000 words ("5%" is two) is not sent, because its rewrite
could be cut: `cleanup_error` says so, and you send it in parts. In Chinese,
Japanese and Thai each character counts as a word, and a model may need more
room for it: send shorter parts when `cleanup_error` says that the reply was
cut. A step of `fp::pipe` or `fp::batch` gets a model on the engine's own
machine only.

## Calls: the live side chat

A call is a [side chat](../harness/README.md#side-chats) spoken aloud. The app
has the microphone, the speaker and the screen; this worker runs the loop:

```text
push audio ──▶ words ──▶ harness::send ──▶ the reply, as it is written
     ▲                                          │ sentence by sentence
     └── playing: how far it was heard ◀── sound ┘
```

```bash
iii call voice::call::start session_id=s_… output_function_id=my::call language=en
iii call voice::call::push call_id=c_… call_token=… seq=1 pcm16_base64=…
iii call voice::call::stop call_id=c_… call_token=…
```

- `start` checks the side chat, the harness, a model that writes the
  language and a voice that speaks it. Calls use the reading backend and
  bypass speech presets, even when no voice is named. Its refusals are
  JSON objects with a `code`: `not_a_side_chat`, `harness_missing`,
  `voice_unavailable`, `too_many_calls` (`max_sessions` at a time), and the ones
  of dictation. `voice_unavailable` has a `problem`: an object as those of a
  dictation, with what the person can do for the answers to be read aloud. A side
  chat has one call; a second `start` ends the first.
- What fails later comes in an event, and the call goes on: `error`, one
  sentence, and `problem` beside it when there is something the person can do.
  When an answer could not be read aloud, `entry_id` is its message in the side
  chat, and the rest of it is not read either.
- `start` answers a `call_token`, and `push`, `cut` and `stop` ask for it:
  observers of `voice::on-call` learn the `call_id`, and only the app that
  started the call may use it. No worker can observe the functions that carry
  the token or the sound (`voice::call::*`, `voice::dictation::push`,
  `voice::speak`, `voice::transcribe`).
- `push` carries a chunk of audio, `playing: { sentence, ms }` while the
  speaker plays, and `done: true` to close the person's sentence at once. A
  muted microphone pushes an empty chunk every 5 seconds or less.
- Every step goes to `output_function_id`: `state` (`listening`, `hearing`,
  `thinking`, `tool`, `speaking`, `needs-approval`, `ended`) and what came with
  it. A `sentence` has its sound, its exact text, and in `refs` the places in
  the code the agent named in brackets, which the voice skips. Order the events
  by `seq`: deliveries may overtake each other. A sentence is read once it is
  whole, while the rest is still being written: a mark that may be Markdown
  (`[`, `*`, `` ` ``, `<`) holds back its own sentence at most.
- **Talking over the agent.** The first word (or volume, without live words)
  sends `interrupts`: pause the speaker. A noise sends `resume`. Words send
  `discard`: the rest is thrown away, the turn is stopped, and the next message
  tells the agent how far it was heard. A function that is running is left
  alone, and the words join its turn. `voice::call::cut` does the same from a
  button, and stops a running function's turn too. It counts from the moment
  the words are said: a turn they have yet to start is stopped as it starts.
  The speaker stops with `discard`, at once; `cut` answers when the turn has
  stopped, so that a message typed right after it starts a turn of its own.
  `stopped: false` says that it has not: it did not stop within 12 seconds, or
  something in it waits for a tap. A message joins it then, and no stop asked
  for by this `cut` follows; `cut` again tries again.
- **An approval is never given by voice.** What waits for the person comes in
  `approval`, an item of `harness::needs-you::list`, and is answered by touch.
  Until then nothing said reaches the agent: the words come back without an
  `entry_id`, with `not_sent: "waited-for-tap"`. So do those the agent had yet
  to read when it began to wait (`takes_back` names the message that is gone),
  and those that began before the tap and were written after it. Nobody sends them later; the app shows them, and the person
  may send them by hand, as a typed message. No
  `voice::*` function answers an approval or a question. The call says so aloud,
  once an approval: "This one needs your answer on the screen.", in the call's
  language (English, Portuguese, Spanish, French, German, Italian and Dutch; in
  another one the state alone says it).
- **A forgotten call ends by itself** (`reason`): after 120 seconds in which
  nobody spoke and the agent had nothing to do (`silence`; 5 minutes while an
  approval waits, since a person reading it is only quiet), 15 seconds without a
  push (`app-gone`), or an hour (`time-limit`). If the worker itself breaks
  (`failed`), the turns so far are still there.
  Every end stops the turn that runs, so it spends no more tokens, except one
  that waits for the person: it spends nothing and stays answerable in the side
  chat.
- **A call that ends in the middle of a sentence** writes it, for 3 seconds at
  most, and does not send it. It comes just before `ended`, as `words` with
  `final: true`, no `entry_id` and `not_sent: "call-ended"`, for the person to
  send by hand; so do whole sentences that were still being written, or whose
  turn to be sent had not come (`takes_back` names the message such a one had
  been given). That goes for every end but `failed`. The agent stops at once,
  and `duration_secs` counts until the end was asked for.
- **`stop` with `discard: true` drops that sentence instead**: from then on none
  of its sound goes to who listens, and it is not in `turns`. It also works while
  another `stop` still waits for the last words. A sentence that ended just
  before may be on its way: a request through the router can't be called back,
  so the service may still get that one, and its text is dropped. One that goes
  while it is said is given up halfway, and the connection to a server of your
  own is closed. If the connection to ElevenLabs is still opening, none of such a
  sentence is sent, also when it has just ended; `provider-elevenlabs` up to
  0.2.6 sends it once the connection is open. A second `start` in the same side
  chat drops the first call's sentence if the new listening list
  (`agreed_for.listening`, or `agreed` for older apps) excludes its listener.
  Voice checks the first call's actual listener, including the language
  override, and pins the approved router provider for the last sentence.
- `stop` returns the call's `turns`, who said or did what, when and for how
  long, and answers the same for ten minutes after the end.
  `harness::side-chat::summarize { session_id, items: true }` then says what
  came of it. What the person said has one of these:
  - `entry_id`: its message in the side chat. The harness took it.
  - `not_sent`: the agent did not get it, and why, as in `words`.
  - neither: it may have arrived or not. Its send failed, a timeout included, or
    was not answered before the call ended, which waits 3 seconds for that.
- **`complete: true`**, in the answer of `stop` and in `ended`, says that every
  message that was sent is in `turns`: words that are not there did not reach
  the agent. That includes last words that were said and could not be written in
  time: they are not in `turns`, and were not sent. It is `false` when the call
  broke, and when it had not told its end within 12 seconds, with `turns` empty
  then: ask `stop` again. It does not say that each message arrived: a turn with
  neither of the two is there with `complete: true` too. Nor does the account
  change once the call has ended: a message that the harness gives back as it
  ends or later, because something began to wait before the agent read it, may
  keep its `entry_id`.

Only the app's own function gets the sound. Observers of `voice::on-call` get
the same events without it.

## Talks: a side chat in real time

The side chat of a Claude Code conversation is a session of iii that
[consults it](../harness/README.md#side-chats). A talk speaks in it through a
model that hears and speaks at the same time, OpenAI's GPT-Live, over
[`router::talk`](../llm-router/README.md). It knows how the conversation began and
its last messages. What it cannot answer it hands over, and the side chat's own
agent looks it up, under the conversation's permissions:

```text
push audio ──▶ router::talk ──▶ its voice, as it comes ──▶ the app
                 │      ▲
       "look it up"    the answer, from its first sentence
                 ▼      │
     the person's words ──▶ harness::send
```

```bash
iii call voice::talk::options session_id=s_…
iii call voice::talk::start --json '{ "session_id": "s_…", "output_function_id": "my::talk",
  "language": "pt-BR", "agreed": { "talk": ["openai"], "consult": ["openai"] } }'
iii call voice::talk::push talk_id=k_… talk_token=… seq=1 pcm16_base64=…
iii call voice::talk::stop talk_id=k_… talk_token=…
```

### In a conversation of the person's own

A talk can also be in a conversation itself, whoever runs it: Home's chat of the iii app is one. `options` and `start`
then take `conversation`, which is all the worker knows of it:

```json
{ "send": { "session_id": "home-…", "harness": "claude-code", "options": {} },
  "brief": "Home, revision 12. …", "about": "what Home shows",
  "name": "Home", "harness_name": "Claude Code", "acts_alone": false }
```

`send` goes with every request to `harness::send`, with the person's words and a key; `brief` (8 KB at most) and the last
12 messages are what the voice knows; `about` says in the question what `brief` tells, and with `acts_alone` the question
says that whoever is near the microphone can ask for things. `consult` asks for no yes, as the agent has the conversation
already. What differs from a side chat:

- **Only the person starts it**, on a screen of theirs: anybody else gets `only_the_person`. No agent calls
  `voice::talk::*`, in either kind.

- **Nothing goes before the words are whole.** There is no reading in advance and nothing to take back: a request waits
  for a second without speaking. What the person says while the agent works joins its turn as another message.
- **A request that comes back** because a card opened is said to be so (`not_delivered`); it is not sent again after the
  tap.
- **What comes after the tap is told as any other answer**, also where it is another turn: Claude Code's ends as its card
  opens, and iii's when its agent asks something. Until then the voice only says, once, that it waits.
- The conversation need not be there yet: the first request makes it, or the first words that are only written.
- `pause_after_secs` of `start` (10 to 600) is how long nobody speaks before it ends, in place of the setting.

It needs the harness of this release (`own` of `harness::side-chat::said`), and does not look for it: with an older one
the words that were no request are written nowhere, and a request may go past a card that waits. `home::chat::talk` does
look, and says which worker to update.

### How a talk goes

- **It is charged by the minute**, silence included, on the person's own key,
  from `start` to `ended`. The key stays in the provider: this worker never gets
  it. `options` is free. It says whether a talk can start, or what is missing
  (`talk_no_provider`, `talk_no_key`, `talk_key_refused`, `talk_no_model`,
  `talk_unknown`, `side_chat_no_model`) with the `ways_out`. Nobody takes the
  place of a service or a model that cannot.
- **One talk at a time on an engine.** A new one ends the one that is open, in
  whatever side chat and app (`replaced`): each is paid by the minute.
- **Nothing leaves without a yes.** `agreed.talk` names who may hear the person
  and get the conversation's beginning, last messages and news, and the side
  chat's own messages; `agreed.consult`
  whose model may read the conversation, when it is not the one that has it.
  `question` in `options` is what to ask, with who gets what, word for word and
  unasked, and the price, and what a yes puts in `agreed`. Show it as it is. `start` refuses
  `not_agreed` before a link opens or the conversation is read. The yeses of a
  dictation or a call do not count here.
- Every step goes to `output_function_id`, and to nobody else: `state`
  (`connecting`, `listening`, `looking-up`, `speaking`, `needs-tap`, `ended`) and
  what came with it. `sound_base64` goes at the end of the speaker's queue. A
  `line` has the words of one of the two so far; the same `id` comes again with
  more. `look_up` says that a request went to the agent, was taken back, was
  answered or failed. Order the events by `seq`.
- **A phrase that goes on is one request.** "At 10… no, at 12": nothing that acts
  runs, and no card opens, until the person said nothing for a second. What
  the first half began is taken back, and the whole phrase goes.
- **Nothing said approves anything.** While something waits for a tap (`approval`)
  the words reach nobody (`not_delivered`), and the voice only says that it
  waits.
- `hush` silences the voice: empty the speaker first, then drop the sound of the
  events up to `through_seq`. What the agent still writes of that answer is not told,
  and is on the screen; the look-up goes on. Talking over the voice stops it too.
- **It ends by itself**: after a minute with nobody speaking and nothing looked up, or
  five without a sign of the agent that looks it up, whose work goes on without the talk
  (`idle`), at `talk.limit_minutes`, 30 at first (`time-limit`; `ends_in_secs` comes 5
  minutes before, and from then on a push with `more: true`, once, gives as long
  again), and 15 seconds without a push
  (`app-gone`). `start` with `continues` goes on from there, and its time and
  price go on adding up. A connection that breaks after a minute or more is
  opened again with what was said; one that breaks sooner ends the talk (`lost`).
- `bill` has the seconds and the price. The last one, with `settled: true`, is
  the service's own count; it comes with the answer of `stop`, or in a second
  `ended`.
- What both said is in the side chat, as text. No sound is kept.

## What leaves the machine

The local backends send nothing: recognition and Piper run here. The clean-up of
a dictation is apart from them, and sends its text while it is on. Audio pushed
to a dictation or a call stays in memory and is never written to disk, to a log
or to a trace; local synthesis and an external Whisper command use a private
temporary file that is deleted at once.

What it sends is below, and what the engine's traces keep of it is in
[What the traces keep](#what-the-traces-keep).

- **The clean-up sends text, never sound.** With `stt.cleanup.enabled` on (or
  `cleanup: true`), the transcript and the `hints` go to the chat model in
  `stt.cleanup.model`, through llm-router. A call has no clean-up. The text of a
  dictation that a step of `fp::pipe` or `fp::batch` opened or ends goes to a
  model on the engine's own machine only, whatever the step says. `voice::cleanup`
  sends its `text` and `hints` to the model in `stt.cleanup.model` too, and when a
  step calls it, only to one on the engine's own machine.
- **A summary sends the whole message**, with `tts.summary` on, to the chat model
  in `tts.summary.model`, through llm-router. It is off by default, and a model
  outside the engine gets it only with that provider in `agreed`. As `text`
  goes to `voice::speech::summarize` and comes back, the engine's traces keep it,
  as they keep the message in the conversation.
- **A call's words go to the agent**, as messages of the side chat, on the model
  its conversation runs on.
- **A matching speech preset can send text through the router** even
  with a local reading default. Pass `local_only: true` to `voice::speak`
  to refuse such a route. With router transcription a language can also
  name a different final model. Check the speech settings before changing
  providers and stop open sessions to end their previous route.
- **A talk in a conversation of its own** sends the person's voice, silence included, the `brief` that the caller
  gave, the last 12 messages and the text of the answers, those to what is typed there meanwhile too, to the service
  that talks. The agent gets what the person asks for, and what was said and not asked beside its next message.
- **A talk in a side chat sends more**: the person's voice, silence included, the title of the
  conversation, how it began and its last messages word for word with their
  commands (up to 18 KB), what is new in it about every 20 seconds, the side chat's
  own last 12 messages, and the text of the answers, those to what is typed there
  meanwhile too, all to the service that talks. The harness masks secrets of a known
  shape in what it gives, which is a help and not a promise. The model that looks
  things up gets the conversation word for word, the path of its folder, and what
  the side chat's agent reads to answer. `voice::talk::start` needs
  [a yes to each](#talks-a-side-chat-in-real-time).
- **A service or an address you chose gets what it is for**: the sound of a
  dictation, or the text to read aloud. `goes_to` of `voice::choices::list` says
  it before you choose, and [`agreed`](#who-the-person-said-yes-to) holds a call
  to it.
- **The list of options asks the worker registry** which providers there are,
  with nothing about you in the request. Without the network the last answer
  stands.

## Configuration

Stored in the `configuration` worker under `voice` and editable in the
console's Settings; every field takes effect on the next call, and a model or
endpointing change reloads the recognizer on next use.

| Field | Default | Meaning |
| --- | --- | --- |
| `models_dir` | `data/voice/models` | Where models live (relative to the project directory). |
| `unload_after_minutes` | `5` | Minutes without use after which a model leaves [memory](#memory). `0` keeps it. |
| `added` | empty | What Voice's own page put on the engine (workers, names of keys), so that taking a service out knows what is its to remove. Never a key. |
| `stt.backend` | `local` | `local` (bundled recognizer), `whisper_cpp` (embedded Whisper), `openai` (any `/v1/audio/transcriptions` server), `router` (any speech provider registered with llm-router), or `off`. |
| `stt.live_words` | `true` | Words as they are said, whoever writes the final text, when the streaming model is installed. |
| `stt.live_words_from` | empty | Who shows them: empty for the streaming model, `service:<provider>` for [the service that listens](#live-words), which charges for the sound it hears. |
| `stt.chosen`, `tts.chosen` | `false` | Somebody chose this engine. Until then a new engine with no model of its own has [nobody chosen](#who-listens-and-who-reads-aloud). |
| `stt.model` | `zipformer-en-20m` | Streaming model for live words and sentence boundaries: `zipformer-en-20m` (44 MB, fastest) or `zipformer-en-large` (73 MB, fewer misheard words in the preview). |
| `stt.final_model` | `parakeet-tdt-0.6b-v2` | Second-pass model that re-decodes each utterance for the final text. While it is not installed the streaming text stands. Empty disables the second pass. |
| `stt.num_threads` | `2` | Decoder threads. |
| `stt.silence_after_speech_secs` | `0.8` | Trailing silence that commits an utterance. |
| `stt.silence_without_speech_secs` | `2.4` | Trailing silence that ends an empty segment. |
| `stt.max_utterance_secs` | `20` | Longest utterance, from its first word, before a forced commit. |
| `stt.openai.base_url`, `api_key`, `model`, `language` | OpenAI defaults | The remote transcription endpoint. `api_key` accepts `${OPENAI_API_KEY}`. |
| `stt.router.model`, `language` | empty | Router model (`provider::model`) for `voice::transcribe` and for the second pass of every dictated sentence; empty lets the router pick. Keys live in the router's Settings, not here. |
| `stt.cleanup.enabled` | `true` | Rewrite a finished dictation of four words or more through a chat model (`router::complete`) before `voice::dictation::stop` returns it, and the text that `voice::cleanup` is given: grammar, punctuation, misheard words, fillers, self-corrections. Off returns the text as it came. The `cleanup` field of either function overrides it. |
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
| `tts.accents` | `[]` | [The country](#the-country-of-the-voice) to read each language with, such as `pt-BR`. One for each language, 12 at most. |
| `tts.summary.enabled`, `model`, `instructions` | `false`, empty, empty | [A summary](#a-summary-before-a-message-is-read) before a message is read: the chat model (`provider::model`) and a prompt of your own (8,000 characters at most, without `${`). |
| `tts.summary.min_chars`, `timeout_ms` | `200`, `30000` | A message that is shorter to read stays as it is; past the time it is read as it was written. |
| `tts.max_speak_chars` | `4000` | Longest text one `voice::speak` call reads. |
| `tts.chat_controls` | `false` | Show `Read aloud`, `Read selection` and `Voice chat` above the chat composer. The voice page reads aloud either way. |
| `tts.openai.base_url`, `api_key`, `model`, `voice` | OpenAI defaults | The remote speech endpoint. |
| `tts.router.model`, `voice`, `voice_name`, `format` | empty, empty, empty, `mp3` | Router model, voice id or name, what a screen calls that voice, and container for `voice::speak`. Voice chat pins the reported provider for an empty or bare default. A call's `language` and `speed` go to the router with the text. |
| `talk.provider`, `talk.model`, `talk.voice` | `openai`, empty, empty | Who [talks](#talks-a-side-chat-in-real-time). Empty: the provider's own model, and a voice of the person's language. |
| `talk.pause_after_secs`, `talk.limit_minutes` | `60`, `30` | When a talk ends by itself: seconds with nobody speaking and nothing looked up (10 to 600), and minutes in all (1 to 55). |
| `max_audio_bytes` | `10485760` | Largest inline (`audio_base64`) file for `voice::transcribe`. |
| `max_sessions` | `8` | Open dictation sessions across all callers, and open calls. |
| `session_idle_secs` | `120` | Idle time before a session is closed. |
| `speech` (seed only) | empty | The speech settings record: presets, each language's preset and transcription models, default speed. See [Speech settings and presets](#speech-settings-and-presets). |

A local whisper server (whisper.cpp `server`, speaches, and similar) works as
the `openai` backend with an empty `api_key`.

## Functions

| Function | What it does |
| --- | --- |
| `voice::transcribe` | A WAV file (path or base64) to text with segments. |
| `voice::dictation::start` / `push` / `stop` / `list` | Live sessions. `stop` returns the cleaned `text` plus `raw_text` and `cleanup_model` when the clean-up changed it. |
| `voice::cleanup` | The clean-up of a dictation, for [a text you already have](#a-text-you-already-have). |
| `voice::call::start` / `push` / `cut` / `stop` | A side chat spoken aloud: see [Calls](#calls-the-live-side-chat). |
| `voice::talk::options` / `start` / `push` / `hush` / `stop` | A side chat in real time, through a service: see [Talks](#talks-a-side-chat-in-real-time). |
| `voice::speak` | Generate audio for the requesting client to play. The reply includes the duration when known. Without a preset, `language` chooses an installed Piper voice and [the country](#the-country-of-the-voice) that was chosen for it. With presets set, reads with the named or the language's preset; `words: true` asks the router for word timings, where it returns them. On the `router` backend and with presets, `language` (BCP-47) and `speed` (0.25 to 4.0, 1.0 is the voice's own pace) reach the provider. |
| `voice::speech::prepare` | Prepare a growing Markdown snapshot without audio; returns plain text and the chunk character cap. |
| `voice::speech::summarize` | [A message as a person would tell it](#a-summary-before-a-message-is-read), by the model that was chosen; else the message as it came, and why. |
| `voice::speak::stop` | Legacy compatibility: returns `stopped: 0`; browser playback is stopped locally. |
| `voice::choices::list` / `set` / `check` / `cancel` / `remove` | [Who listens and who reads aloud](#who-listens-and-who-reads-aloud): the options, the choice, and what a key may do. |
| `voice::voices::list` / `voice::voices::sample` | The voices of an option, by name, and one short sentence with one of them. |
| `voice::models::list` / `voice::models::download` / `voice::models::remove` | Local model catalog, install, delete. |
| `voice::models::inspect_custom` | Check a custom Whisper GGML file on the worker and return its name and size. |
| `voice::doctor` | Backends, model state, the clean-up model, open sessions, and what the engine's traces [keep](#what-the-traces-keep) of a dictation. |
| `voice::settings::get` / `voice::settings::set` | Read or replace the speech settings record. |
| `voice::presets::list` / `get` / `set` / `remove` | Read or edit one speech preset; `remove` is refused while a language reads with it. |

An agent may call `voice::choices::list`, `voice::voices::list` and `voice::doctor`
freely. The rest waits for the person's yes, as any function does. `voice::choices::check`
and `voice::voices::sample` can spend from their account, so the rules of
[iii-permissions.yaml](./iii-permissions.yaml) refuse them to an agent; the engine does
not read that file by itself, and without its rules they wait for a yes too. A talk is
charged by the minute and hears the person: the harness refuses all of `voice::talk::*`
to its agents, whatever the rules say.

**Whoever asks for a download says its size**, so that the question the person
gets about the call holds the model and what it weighs. The person's own screens
have it on the button and ask nothing more: Voice knows them by the name of
their connection, `browser:` for the ADE's page and `ide-android-`, `ide-apple-` and `iii-desktop-` for
the iii app. Everybody else gives `voice::models::download` the `id` and the
`size` (`download_size` in `voice::models::list`), and `voice::choices::set` the
`size` with `download: true`: an agent, the `iii` command, which agents use too,
another worker, another machine over the mesh, and a call the engine doesn't say
whose it is. Without it, or with another size, the call brings nothing and
answers `size_not_said` with what to repeat. `voice::setup::detect_language`
brings its model for a screen only. The first call of a screen can come before
the engine keeps its name. Voice then looks for it in `engine::workers::list`,
for a quarter of a second at most: a connection still not in it, which leaves
out who gives no process id, is a phone or a browser. Known limit: a name is
what a connection says of itself, so this holds back whoever asks without
thinking of the size, not a program that passes itself off as a screen.

**A step of `fp::pipe` or `fp::batch` runs as `fp`** and not as the agent, so a
yes to the pipe would cover whatever is in it. This worker refuses these as
steps, whatever the version of `fp`:

- `voice::choices::set`, `remove` and `check`, `voice::voices::sample`,
  `voice::models::download` and `remove`, `voice::call::start`, and all
  `voice::settings::*` and `voice::presets::*` functions, always;
- `voice::setup::detect_language` with `download: true`, when its model isn't
  there;
- `voice::speak`, `voice::transcribe` and `voice::dictation::start` when a
  service or another address reads or listens, because the text or the sound
  would go there and may be charged. This includes presets even with a
  local default. Local routes still run as steps.

Called by itself, each works as before. Voice goes by the connection the call
came through and what that one has registered, not by a name, which a step can
change. A connection may still be getting its functions when it calls, so the
first of these calls on it takes about 60 ms longer, and more when the engine is
slow to answer or many connect at the same moment. Known limit: an `fp` whose
functions come later than that can get a call through. It takes a step that
breaks the connection of `fp` on purpose while some 60 MB or more wait to be
sent. When the engine can't say who calls, because it doesn't answer, the caller
is gone or hasn't said its name within 5 seconds, the call does nothing and
answers an error that says to try again. Every SDK says the name
(`engine::workers::register`); a client of your own that never does is always
refused. An engine listener with access rules has to let this worker call
`engine::workers::info`, `engine::workers::list` and `engine::functions::list`,
and observe `engine::on-workers-changed`. A step that comes over the mesh from
another machine comes as the mesh: only that machine's `fp` can refuse it, which
every version after 0.4.15 does for the first group but `voice::call::start`.

## What the clean-up may change

The person asked for commas, lists and corrections, and for nothing else to
change. So each difference between the reply and what was said needs a reason,
or the dictation goes as it was said:

- **What may go:** fillers, repeats, articles and prepositions, and what you
  took back ("Tuesday, no, Wednesday"), which is near the correction unless you
  start again ("actually, let me do it"). Besides those, one word for each eight
  said.
- **What may come:** a word written right, an article or a preposition, a name
  or term from `hints`, and digits and signs for what you said: "R$ 250", "10%",
  "12:30", "1,5 GB", "23/12". No other new word.
- **Numbers, amounts, dates and times** are compared with the ones you said,
  with their fraction and their unit: "um vírgula cinco por cento" is "1,5%" and
  not "15%", "quarter to nine" is "8:45", and half an hour, two thirds, March,
  Thursday or eight in the morning become no other. Nor does the day after
  tomorrow become tomorrow, or next month this one. What cannot be told, like
  "três e cinquenta" for "3,50" without the currency, goes as you said it. This
  too has holes, and they are below.
- **What must stay:** every path, flag and identifier, the order of the
  words, and the question when it was one. So must a "no" that you did not take
  back, "nobody", "never", "without", "stop", "avoid", "maybe", "almost" and
  their opposites, and none of them may appear that you did not say: "nobody
  approved it" does not become "somebody approved it", nor "disable" "enable".
- **Fewer than four words are not cleaned at all.** There is nothing to compare
  a rewrite of "delete it" with.

It compares words and does not understand them: it is a net, and a net has
holes. What it is known to let through:

- the opposite, by a word that is not on its lists: "passou" where you said
  "falhou", "permitido" where you said "proibido", "release" where you said
  "hold the release", or "larga de" and "chega de" left out;
- how sure or how many: "I guess", "parece que", "at least", "no máximo", "mal",
  "só" or "just" left out, "it is" where you said "it might be", "muitos" where
  you said "poucos";
- how often, how much and until when, in words: "on Friday" where you said "by
  Friday" or "after Friday", "on Monday" where you said "every Monday", "every
  week" where you said "every other week", "the thirtieth" where you said "the
  twentieth", "9:10" where you said "from nine to ten", and "twice", "half of",
  "a dozen", "the second" or the end of "the week after next" left out;
- two things that change places: "cancel order two and keep order one" where you
  said "cancel order one and keep order two", or this week's work and the next
  one's;
- a name or a word that looks like yours: "Marcelo" where you said "Marcos",
  "Juliana" where you said "Júlia", "a Paula" where you said "o Paulo",
  "assassinado" where you said "assinado", "commits" where you said "commit";
- who does it, when nothing else changes: "we should call them" where you said
  "they should call us", "you will" where you said "I will", "devemos à Norte"
  where you said "a Norte nos deve";
- "will send" where you said "already sent";
- a request turned into a heading: "Resumo do contrato em duas linhas" where you
  said "faz um resumo do contrato em duas linhas";
- a word changed or a few left out in a long dictation, and something lost near
  a correction, all of which may have been taken back.

"As I said it" is there for these. The words it
reasons with are Portuguese, English and Spanish; in other languages a good
reply is refused more often. A reply cut by the model's limit is refused whole.

## What the traces keep

iii's workers record what their functions get and answer on their trace spans,
which the engine keeps on its machine, for 30 days unless `iii-observability`
says otherwise. This worker never records them, whatever
`III_DISABLE_TRACE_PAYLOADS` says. Its spans keep names, times and errors, so an
error names the field it refuses instead of repeating it, and of a speech
service's error it keeps the status, type, code and field, not the message,
which may repeat the text. What a speech command prints is left out as soon as a
word of its input is in it; the error then names the setting it ran with
(`voice`, the model) and the command to run by hand on this machine.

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

With [live words by the service](#live-words) the sound goes in a stream, which
no trace keeps; `sound` stays `true`, for a sentence that goes whole. The words
are in llm-router's answer either way.

`cleanup` in `voice::dictation::stop` turns the clean-up on or off for that
dictation alone, whatever `keeps` says. `keeps` speaks of dictations alone; the
text of `voice::cleanup` goes through llm-router, which records it, each time it
is cleaned up, and so does the message of `voice::speech::summarize`. With
`tts.backend: router` or a matching speech preset, llm-router gets the text to
read aloud and answers its sound. A preset can match even with a local default.
A worker that observes `voice::on-transcript` records the words itself,
and the harness labels every span of an agent's turn with the start of its
message. Without `keeps`, the worker is older than the field, and its traces
keep both.

A call is not a dictation, and more workers handle it:

- **Its words** are messages of a conversation, kept like any that is typed: in
  the conversation, and in the traces of the workers a turn goes through (the
  harness, session-manager, `state`, `context-manager`, `queue`,
  `approval-gate` and llm-router).
- **Its sound**, what the voice reads, goes to the function that gets the
  `voice::call::*` events, and that is somebody else's: a worker on an iii SDK
  records their `audio_base64` unless it sets `III_DISABLE_TRACE_PAYLOADS=1`.
  Who observes `voice::on-call` gets the words, without the sound.

## Events

Functions that carry sound or the token of a call cannot be observed, nor can
`voice::cleanup`, which carries a person's words, or `voice::settings::*` and
`voice::presets::*`, which can carry provider settings; the events tell what
comes of the others, and `voice::on-settings-changed` of a changed setting.

The worker provides eight event functions. Each is private (only the voice
worker calls it; anyone may observe it), takes no args, and returns the event
it is called with, so observers observe the event. The worker calls them only
while something observes them. Select events with filters on the event's
fields.

| Function | Args | Filter on | Event |
| --- | --- | --- | --- |
| `voice::on-transcript` | none | `input.session_id`, `input.kind` | `TranscriptEvent { session_id, seq, kind: partial \| final \| closed \| error, text, segment, timestamp_ms, reason? }` |
| `voice::on-session-started` | none | `input.session_id` | `SessionStartedEvent { session_id, model, timestamp_ms }` |
| `voice::on-session-stopped` | none | `input.session_id` | `SessionStoppedEvent { session_id, reason: stopped \| discarded \| idle \| shutdown, timestamp_ms }` |
| `voice::on-call` | none | `input.session_id` (the side chat), `input.call_id`, `input.state` | `CallEvent { call_id, session_id, seq, state, timestamp_ms, words?, interrupts?, resume?, discard?, sentence?, tool?, approval?, more_approvals?, error?, problem?, entry_id?, reason?, duration_secs?, turns?, complete? }`, without the sound |
| `voice::on-model-progress` | none | `input.id`, `input.done` | `Progress { id, file, received_bytes, total_bytes, done, error? }` |
| `voice::on-choice` | none | `input.for`, `input.state` | `ChoiceEvent { for?, option?, state: getting \| chosen \| failed \| cancelled \| options, received_bytes?, total_bytes?, problem?, timestamp_ms }` |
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

While a call runs, the worker observes its side chat: `session::on-message-added`,
`session::on-message-updated`, `session::on-deleted`, `harness::on-turn-started`,
`harness::on-turn-completed`, `harness::on-message-returned` (filters on
`input.session_id`) and `harness::on-needs-you` (`input.root_session_id`).

The worker observes `configuration::on-updated` (filters on `input.id` and
`input.event_type`) to hot-reload its settings, and `ade::ui::asset`
(through the shared console UI crate) to serve its console page. It observes
`router::on-ready`, `router::provider::on-changed` and `router::models::on-changed`
to know when a provider came or went. The console
page observes `voice::on-settings-changed`, `voice::on-choice`, `voice::on-model-progress` and
`voice::on-hotkey`, and
`harness::on-turn-started`, `harness::on-turn-completed` and
`session::on-message-*` with filters on `input.session_id`.

## Limits

- Without live words of this engine (every language but English) the volume tells one sentence
  from the next. In loud, constant noise sentences a few seconds apart arrive
  as one, once the noise ends or after `stt.max_utterance_secs`.
- Whisper makes up a sentence for a hiss ("Thank you for watching."). A steady
  noise of three seconds or more is not given to it, what the built-in one holds
  to be no speech is left out, and a dictation or a call leaves out the sounds it
  names too ("[Music]"). Under a hum, an air conditioner or held music a voice is
  still given to it when it is 15 dB fainter. Speech fainter than the noise around
  it is written wrong, by any model, and where the noise itself is too low for the
  volume to notice, such a voice is not heard at all.
- In a file, a voice far from the microphone is written also when another is
  near. The segments of a far voice may hold more than one sentence.
- Who listens and who reads is one choice for the whole engine. A call cannot ask
  for another one for itself, so a person who says no to the service that was
  chosen changes it for everybody, or types.
- The options do not tell a provider that you made from one of the registry, nor
  since when it is there.
- "On the engine's own machine", for the clean-up, is what llm-router says of a
  provider's address. A program there that passes the text on to a service looks
  the same.
- A call works in side chats of the harness only, needs harness and
  session-manager up to date, and relies on the app for echo cancellation:
  without it the agent hears itself.
- Live words can miss the first sound of a sentence ("Ve tries" for "Why five
  tries"), depending on where it falls in the live model's window of a third of
  a second. With a second-pass model, as by default, the final text has it.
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

The worker is Apache-2.0. [THIRD_PARTY_NOTICES.md](./THIRD_PARTY_NOTICES.md) lists bundled components and the documented child-process and service integrations with their licenses and sources. If you configure a custom child-process command or model, review that artifact and its license separately. In short: sherpa-onnx and its Kaldi-derived libraries are Apache-2.0, ONNX Runtime is MIT, KISS FFT is BSD-3-Clause; the streaming Zipformer model is Apache-2.0 and Parakeet TDT 0.6B v2 is NVIDIA's under CC BY 4.0, with the attribution text in the notices file. The build links the no-TTS archives and drops espeak-ng and its `ucd` tables (GPL-3.0), so no GPL code is in the binary; on Linux, read-aloud runs `espeak-ng` as a separate program when it is installed. Models are downloaded on the worker machine from Hugging Face (each only after an explicit download), and `voice::models::list` reports each model's license, author and source.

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
