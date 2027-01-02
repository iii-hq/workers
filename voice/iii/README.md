# voice in iii

The dictation, file transcription and read-aloud of `voice`, in iii. It is a part of the worker: see what is missing.

`./build.sh` builds the page of `../ui`, copies the list of Piper voices and builds the worker. `models.json` holds the eleven models of `../src/models.rs`.

## What is there

- `voice::dictation::start`, `push`, `stop`, `list`, `voice::transcribe`, `voice::speak`, `voice::speak::stop`, `voice::speech::prepare`
- `voice::models::list`, `inspect_custom`, `download`, `remove`
- the page, the settings, and the events `on-transcript`, `on-session-started`, `on-session-stopped`, `on-model-progress`, `on-choice` (only `options`, when a model is removed)

## What is not there yet

These functions do not exist here:

- `voice::call::*`, `voice::talk::*`, `voice::choices::*`, `voice::voices::*`
- `voice::doctor`, `voice::setup::detect_language`, `voice::speech::summarize`
- the events `voice::on-call` and `voice::on-hotkey`

These work in part:

- **The models on the engine need the worker `voice-models`, which is not written.** Without it, `local` and `whisper_cpp` fail with an error that says so, and so does a WAV file that is not 16 kHz, 16 bit, one channel. Listening through `router` and `openai` does not need it.
- Markdown: `speak` and `speech::prepare` take only a text without any Markdown, link or path. Others fail with an error. `speak` with `text_format: plain` takes every text.
- The clean-up of a dictation does not run. `dictation::stop` gives the text as it was heard, and says so in `cleanup_error`.
- Live words of a service (`stt.live_words_from`) do not come. Each sentence comes when it ends, and `live_words` says `false`.
- An external `stt.whisper_cpp.command` is refused.
- A chosen country (`tts.accents`) picks a voice of Piper and goes along as the language. It does not pick a voice of the system, and a service is not told it as an accent.
- `models::list` never has `faster_bytes`, and a download brings no program for the graphics card.
- What an interrupted download left behind (`.tmp*.part`) is not swept away.
- The `--config` file to start with, and the hot reload of the page.

## What differs

- Settings that break a rule are refused by the configuration worker, with its own text. Not checked: that `tts.piper.model` is a voice of Piper (`speak` checks it), that `tts.accents` name one country for each language, and the least `timeout_ms` of 1000.
- A service whose worker is away is always told as `worker_away` or `worker_missing`. The original looks into the Compose project to say more.
- A dictation goes on with the service, address and key reference that it began with.
- A recording that is too long for its model's answer fails after 300 seconds a sentence.
- Error texts are checked for what was sent only where a program or a server writes them.
- The worker may reach every file (`models_dir` and `path` are anywhere) and every machine. `VOICE_HOSTS` names the machines instead.
