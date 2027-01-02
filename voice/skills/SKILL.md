---
name: voice
description: Speech in and out for iii — transcribe audio files to timestamped text, run live dictation sessions fed with microphone audio, and read text aloud.
---

# voice

Speech-to-text and read-aloud on the iii bus. Who listens and who reads aloud are two choices of the person: a service with their own key (any speech provider registered with llm-router), an OpenAI-compatible server of theirs, a model on this engine, or off. Nothing is downloaded and nothing leaves the machine before they choose. Beside that choice, and on by default: the text of a dictation goes to a chat model that tidies it, also when a model on this engine listens.

## When to Use

- A user attached or named a WAV recording and wants its text: `voice::transcribe`.
- A surface streams microphone audio and wants live text: `voice::dictation::*`.
- An app has a dictated text from somewhere else and wants it tidied: `voice::cleanup`.
- A reply should be spoken: `voice::speak`.
- An app wants a person and an agent to talk in a side chat: `voice::call::*`. It is for apps with a microphone and a speaker, not for agents.
- An app wants a real-time talk about a Claude Code conversation, in the side chat that consults it: `voice::talk::*`. A service charges for it by the minute, and only the person starts one.

## Boundaries

- Audio in is 16 kHz mono 16-bit PCM for dictation; WAV files of any rate for `voice::transcribe`. No other container is decoded.
- Never download a model, install a provider or change who listens or reads aloud without the person's yes. `voice::choices::list` has the size (`needs`, `download_bytes`) and where the sound or the text goes (`goes_to.says`): say both first, and for listening `cleanup.says` too. `download: true` in `voice::choices::set` is that yes.
- Never ask for a key, and never pass one to a `voice::*` function: none takes it. The person types it in Voice's setup.
- In a step of `fp::pipe` or `fp::batch`, choosing, checking, samples, downloads and calls are refused, and `voice::speak`, `voice::transcribe` and `voice::dictation::start` are when a service or another address reads or listens. Call them by themselves.
- `agreed` in `voice::dictation::start` and `stop`, `voice::cleanup`, `voice::transcribe`, `voice::speak` and `voice::call::start` is for apps that asked their person: the ids they said yes to (`provider` in `voice::choices::list`). Never fill it in yourself: `not_agreed` is a question for the person. `agreed_for` in `voice::call::start` is the same with a list for each side, `listening` and `reading`.
- The text of a dictation that a step opened or ends, or sends to `voice::cleanup`, is tidied by a model on the engine's own machine only; else it stays as it was said, and `cleanup_problem` has the code `stays_on_engine`.
- A refusal is a JSON object with `code`, `message` and `ways_out`. Tell the person the `message`; do not switch to another service or model by yourself.
- A model that was not used for a few minutes loads again on the next call: the first answer may take a second or two more.
- The default models are English. Name another language in `voice::dictation::start` (`language: "pt-BR"`): sentences then arrive whole, without live words, from `parakeet-tdt-0.6b-v3` or a multilingual Whisper model. Without one installed the call is refused with a JSON object whose `model.id` is the one to download.
- With the clean-up on, the text and the hints of a dictation go to its chat model; the sound never does. Never say that a local model keeps everything on the engine without saying this.
- An approval or a question of the agent is never answered by voice, and no `voice::*` function answers one.
- For natural local read-aloud, install `piper-tts`, enter your language in Voice's Piper language filter, choose a matching voice from the bundled multilingual catalog, explicitly download it, and select `tts.backend: piper`. `piper-pt-br-faber-medium` remains available for Brazilian Portuguese. Filtering does not download or change the active voice. `tts.piper.command` is an executable path, not a shell command. No fallback to robotic eSpeak occurs if Piper is unavailable.
- `tts.piper.device` defaults to `auto` (request NVIDIA CUDA, allow ONNX Runtime CPU fallback; retry once on CPU if the GPU-preferred process fails). `cpu` forces CPU. Auto allocates 30 seconds per attempt; CPU-only gets 60 seconds. GPU requires compatible onnxruntime-gpu/CUDA/cuDNN in Piper's own environment. No drivers are auto-installed; doctor reports policy, not verified GPU usage.
- In Console, Read selection speaks only highlighted text in that chat. Voice chat is opt-in per browser/conversation and reads live assistant text in sentence/phrase chunks before the turn ends (including visible progress, never thinking/tool arguments). It deduplicates snapshots and flushes only the unread tail at completion; it does not send messages or keep the microphone open. Stop disables automatic reading.
- `voice::speak` accepts `text_format: markdown` (default) to read prose without Markdown markers, hidden link URLs or block code; `plain` preserves literal text. Chat selections use plain because they are already rendered. The character cap applies after conversion. No messages are modified and no remote links are fetched.
- Every `voice::speak` backend returns `audio_base64` and `mime` to the caller. `host` generates WAV using say/espeak in file-output mode, never server playback. The requesting browser plays/stops its own audio; other clients are unaffected.
- Dictation sessions idle past `session_idle_secs` are closed by the worker.
- Leave the choice of `dictionary.worker` to the person in Voice settings. Warn them that it can change dictated text in any app, including terminals, and what a voice call sends to the agent.

## Functions

- `voice::transcribe` — a WAV file (path or base64) to text with timestamped segments.
- `voice::dictation::start` — open a session; transcript events go to `output_function_id`. `language` is a BCP-47 tag; `live_words` says whether `partial` events come.
- `voice::dictation::push` — feed one base64 PCM chunk. `seq` starts at 1 and counts one by one: a chunk after a skipped number waits 250 ms for it. Send one push at a time and nothing is lost: a chunk that arrives behind its place is refused, its sound is lost and the session goes on. When no answer came, send the same chunk again; refused then, it had arrived.
- `voice::dictation::stop` — close a session and return its transcript (`discard` to drop it); with no word in it, `problem.code` is `no_words`. `hints` (names and terms) and `cleanup` (run it or not) apply to this dictation alone; with `stt.listen_for_names` on, the clean-up model may receive dictionary words. Project names go only to local models unless the person enables `stt.names_may_leave`. Projects under `stt.names_leave_out` are always omitted. `cleanup_problem` says what a person can do when it was not tidied.
- `voice::dictation::list` — open sessions.
- `voice::cleanup` — the clean-up of a dictation, for a `text` you have. It goes to a chat model that may be paid.
- `voice::call::start` / `push` / `cut` / `stop` — a side chat of the harness, spoken: what the person says is sent, the reply is read aloud while it is written. Ends by itself after two minutes of silence (five while something waits for a tap), 15 seconds without audio, or an hour. `start` answers the `call_token` the others ask for. `stop` has the last words written; with `discard: true` they are dropped, and their sound goes to nobody.
- `voice::speak` — read text aloud; returns the audio and `duration_secs`. `voice` and `language` choose the voice. Name the `language` of the text (`pt`) in every call: without it no country of `accents` is used. On the `router` backend it passes `language` and `speed` to the provider.
- `voice::speech::prepare` — stateless Markdown snapshot preparation (`text`, `complete`); returns plain text and `max_chunk_chars`. Withhold unfinished syntax, then queue plain-text `voice::speak` clips in the requesting browser.
- `voice::speech::summarize` — a whole message as a person would tell it, by the chat model the person chose (`tts.summary`, off by default). `text` in the answer is always what to read; with `summarized: false`, `why` says what happened. `agreed` is needed for a model outside the engine, and is the person's yes: without it the answer is `not_agreed` and nothing is sent. It sends the message to that model's provider: do not call it by yourself.
- `voice::speak::stop` — legacy compatibility, returns `stopped: 0`. Stop browser audio locally.
- `voice::choices::list` — who may listen and who may read aloud, what each option still needs, and which is chosen.
- `voice::choices::set` — choose (`for`, `option`, and `model`, `voice`, `live_words`, `download` as they apply). `live_words_from: service:<provider>` shows words by the service itself, which charges for the sound it hears: tell the person its `charges` first. With `for: reading` it also takes `accents` (`["pt-BR"]`, the country to read each language with) and `summary` (`on`, `model` as `provider::model`, `instructions`), with or without `option`. With `download: true` give `size` too: the refusal without a download says it.
- `voice::choices::check` — what the key of a service may do. `spend: true` uses a little of the person's account, so it is for them to press: send the person to Voice's setup. Called by an agent it is refused, or waits for their yes.
- `voice::choices::cancel` / `voice::choices::remove` — stop a download; tell what goes and what stays when a service is taken out, and let go of it with `apply: true`.
- `voice::voices::list` / `voice::voices::sample` — voices by name, with `search`; hear one. A sample whose offer has `spends: true` uses the person's account: leave it to them, as with `check`.
- `voice::models::list` — local models, whether each is installed, and each one's license, author and source (Parakeet TDT 0.6B v2 is CC BY 4.0: keep the attribution if you copy its files elsewhere).
- `voice::models::download` — install a local model, checksum-verified. Always give `id` and `size`, the `download_size` of `voice::models::list` ("78 MB"): it is what the person reads when asked to allow the call. Without them it is refused.
- `voice::models::remove` — delete a downloaded model.
- `voice::doctor` — backends, model state, open sessions, and `keeps: { sound, words }`: whether the engine's traces keep the sound or the words of a dictation, as configured now. `words` is `true` while the clean-up is on; without `keeps` the worker is older and its traces keep both.

## Events to observe

Each takes no args; select events with filters on the event's fields.

- `voice::on-transcript` — partial, final, closed and error events of dictation sessions (filter `input.session_id`).
- `voice::on-session-started`, `voice::on-session-stopped` — session lifecycle (filter `input.session_id`).
- `voice::on-call` — every step of a call, without its sound (filter `input.session_id`, the side chat, or `input.call_id`).
- `voice::on-choice` — a choice made, its download, or the options changed (filter `input.for`, `input.state`).
- `voice::on-model-progress` — download progress, one event per megabyte and a final `done` (filter `input.id`).
