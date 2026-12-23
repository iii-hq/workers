# Changelog

## Unreleased

### Added

- **Piper reads on Linux without anything installed by hand.** The first voice
  brings the program that reads it, from its authors' release, in one yes to the
  whole size (90 MB for a medium voice). `parts` of the option says what the size
  is made of, with the license and the page of each; `voice::voices::list` has
  `download_bytes`, `needs_program` and `program`, and `voice::models::list` has
  `program_bytes`. An installed Piper, or a command that you named, comes first.
  12 of the 176 voices need a later Piper and say so before any download.
- **`voice::choices::remove` with `engine:piper`** deletes that program, 53 MB, and
  leaves the voices.
- **`agreed`: a call brings the yeses of its person.** `voice::dictation::start`
  and `stop`, `voice::transcribe`, `voice::speak` and `voice::call::start` take
  the ids of the services the person said yes to. Any other is refused with
  `not_agreed` before anything is sent, and in `stop` the words come as they were
  said, with `cleanup_problem`. Without the field all is as before.

### Changed

- **The text of a dictation that a step of `fp::pipe` or `fp::batch` opened or
  ends is not sent to a chat model outside the engine.** It stays as it was said,
  and `cleanup_error` says why. A model on the engine's own machine tidies it as
  before.
- **A dictation in which no word was understood says so.** `text` is empty as
  before, and `voice::dictation::stop` now answers `problem` with the code
  `no_words`. A quick tap without speech stays silent.
- **A pipe no longer reads aloud, transcribes or starts a dictation through a
  service or another address.** `voice::speak`, `voice::transcribe` and
  `voice::dictation::start` are refused as steps of `fp::pipe` and `fp::batch`
  while `tts.backend` (reading) or `stt.backend` (listening) is `router` or
  `openai`, a server of your own included: with a yes to the pipe, the text or
  the sound went there without a question, and may be charged. A routine that
  did this stops with an error that says so. To go on, call the function by
  itself, as the target of the schedule or of the observer instead of a step, or
  choose a voice or a model on this engine: with those nothing changes.
- **`voice::models::download` asks for the size outside the ADE and the iii
  app.** From an agent, `iii call` or another worker it takes `id` and
  `size` (`iii call voice::models::download id=whisper-tiny size="78 MB"`), as
  `voice::models::list` has it in `download_size`. Without them it brings
  nothing and says what to repeat. A script that downloads a model needs the new
  field.
- **Models are not downloaded or removed by a step** of `fp::pipe` or
  `fp::batch`: call `voice::models::download` and `voice::models::remove` by
  themselves.

### Fixed

- **A yes can be given to a server with a long address.** The refusal of a call with
  `agreed` could name the service "agreed" in the place of its id.
- **A dictation starts and stops at once for a caller without a name**, a client
  without an SDK. It waited 5 seconds at each to learn who calls; now only a text
  that would go to a service waits.
- **The settings can be saved after the engine alone starts again.** The engine
  keeps the settings and not their schema, so it refused every change until
  Voice was started again too. Voice brings the schema as soon as it is back,
  and reads the settings again.
- **A cleaned dictation keeps its numbers.** "Um vírgula cinco por cento" could
  come back as "15%", and half an hour, May, two weeks, the day after tomorrow or
  next month as another time or date. What can't be told goes as it was said.
  The README lists what still gets through.
