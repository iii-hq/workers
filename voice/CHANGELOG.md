# Changelog

## Unreleased

### Added

- **`voice::cleanup`: the clean-up of a dictation, for a text an app already
  has.** It takes `text`, and `hints`, `agreed` and `cleanup` as
  `voice::dictation::stop` does, and answers `text`, `raw_text`, `cleanup_model`,
  `cleanup_error` and `cleanup_problem` with the same meaning. The model, the
  settings and the comparison with what was said are the same. `text` can always
  be used: it is the one that was sent when nothing good comes of the clean-up.
  A text of over 5952 characters or 3000 words is not sent, and `cleanup_error`
  says so.
- **The clean-up follows the model chosen for texts.** While `stt.cleanup.model` is
  empty, a dictation is tidied by the model chosen for all texts in llm-router's
  `writing` settings. Without a choice there nothing changes, and the clean-up stays
  on Voice's own model. Only when the router names a choice but can't give it — or an
  invalid `writing` block answers `router/no_model` — does the text stay as it was
  heard and go to no other model. A router too old to carry that choice (its
  `router::kinds` answers without it), or without `router::kinds` at all, leaves the
  clean-up on Voice's own model.
- **One switch each for dictation, reading aloud and voice chat.** On Voice → Setup,
  and as `parts` in the configuration. What is off is gone from every screen: no mic,
  no key, no button under a reply. Its functions refuse to start, what runs of it
  ends with what was said so far, and no model is loaded for it. `voice::doctor` says
  what is on, and `voice::speak` takes `voice_chat` for an answer in a voice chat. Choosing **Off** under Who listens or
  Who reads aloud takes the mic or the buttons away too.
- **Set how you like to be read to.** On Voice → Read aloud, per person and kept in
  the browser: speed, volume, your own voice, language, reading new answers by
  themselves, and whether code, tables and web addresses are read.
  `voice::speech::prepare` takes `code`, `tables` and `links` for it.
- **A player for what is read aloud.** Pause, back to the word that is heard, how
  loud, how fast (0.75 to 2 times) and stop, above the message box of the chat
  that is read, and at the bottom of the screen while that chat is out of sight.
  Speed and volume change what is heard at once, on every voice, without making
  the sound again, and are kept in your browser. Dictating pauses the reading.
- **Pause and stop on the lock screen.** While a chat is read aloud, a phone's lock screen and a
  computer's media panel can pause it, go on and stop it. They say "Reading aloud", never what is read.
  The browser decides when it shows them: Chrome leaves out a clip of under about five seconds, so a
  short reply has none.
- **The word you hear lights up.** While a reply, a selection or a voice chat is
  read in the chat, its words light up one after another and the chat goes
  along; a click on a word reads on from there. A long reply is read in clips of
  whole sentences, so it starts sooner and `tts.max_speak_chars` no longer ends
  it.
- **Read aloud under every reply, and from any place in it.** A button beside Copy
  reads that reply, or from the text on that you marked in it. It needs an ADE that
  has a place for it, and shows while reading aloud is on and there is a voice.
- **`voice::speak` says when each word is said.** With `words: true` the answer
  has `words`, `{text, start, end}` in seconds, from the voices of the router
  that know it. Reading in the chat asks for it.
- **A side chat in real time: `voice::talk::*`.** In the side chat of a Claude
  Code conversation a model that hears and speaks at once (OpenAI's GPT-Live, over
  `router::talk`) talks with the person, and the side chat's own agent looks up what
  it asks for. `voice::talk::options` says for free whether it can start, and what to
  ask the person; `start` refuses `not_agreed` before anything leaves. A new talk
  ends the one that is open on the engine: only one is paid at a time. New
  settings: `talk.provider`, `talk.model`, `talk.voice`, `talk.pause_after_secs`
  and `talk.limit_minutes`. It needs llm-router, provider-openai and harness of
  the same release.
- **A talk in a conversation itself, not only in a side chat.** `voice::talk::options`
  and `start` take `conversation`: what to send with each request, what the voice knows
  as it begins and the names for the question. A request goes once the person has
  stopped speaking, as a message of theirs, whoever runs the conversation. `start`
  takes `pause_after_secs` for one talk, and with `conversation` it is only for the
  person's own screens (`only_the_person`).
- **What that changed in a side chat's talk**, which otherwise goes as it did
  (`src/talk/machine/side_chat.txt` is the same script of a talk, recorded before):
  - After "Stop talking" the rest of that answer isn't told: the agent went on writing
    it, and the voice began again.
  - `more: true` counts once the talk has said that it ends (`ends_in_secs`), once each
    time. A push that always asked for more kept a paid talk open for good.
  - Of two requests in one turn, the second isn't told as "came back without an answer"
    when the answer to the first was for both; a turn that ends to go on in another is
    waited for, up to 10 s; and a request that waits in the queue holds no link open.
  - What the agent does holds the link open for 5 minutes after its last sign, no longer:
    a harness that went away in the middle kept it open, and paid, until the limit.
  - Words that could not be written while a turn runs are tried again after 2 s, not at
    every step, and no more once the side chat was deleted.
- **The country of the voice that reads.** `voice::choices::set` takes `accents`
  (`["pt-BR"]`), one for each language, with a choice of who reads or alone. A
  model that takes directions is told, so that a voice of no country has the
  accent too; Piper and the computer read with a voice from there.
  `voice::choices::list` says where a country can be chosen, and which.
  `voice::voices::list` with a region has the voices from there first, with `from`.
  Without a choice nothing changes: a region that comes with a call still asks
  for no accent.
- **`voice::speech::summarize`: a message as a person would tell it**, by a chat
  model that the person chooses in `summary` of `voice::choices::set`, with their
  own prompt if they want. Off by default. The message comes back as it was, with
  `why`, whenever there is no summary; no other model takes the place of the one
  that was chosen. A model outside the engine gets it only with a yes in `agreed`.
- **Going back to 0.3.16 or older with a country or a summary set needs both
  cleared first** (`accents: []`, `summary: { "on": false, "model": "",
  "instructions": "" }`): a Voice from before refuses the settings it does not
  know and does not start.
- **`about` on the models of ElevenLabs** in `voice::choices::list`, a few words on
  what each is for.
- **`voice::call::stop` takes `discard`**, as `voice::dictation::stop` does, for a
  person who takes back their yes to who listens. What they were saying goes to
  nobody and is not in `turns`. Without it the last words are written as before,
  by the service that was listening.
- **`voice::call::start` takes `agreed_for`: a yes for each side of the call.**
  `{ "listening": [...], "reading": [...] }`, the ids of `agreed`. The one list
  did not say which side a yes is for, so a service with a yes to read the
  answers got what the person said once it was chosen to listen, also in the
  middle of a call. With `agreed_for` it does not. `agreed` alone works as before.
- **`voice::call::start` says what to do when nobody would read aloud.** The
  refusal `voice_unavailable` has a `problem` beside its `message`, as the events
  of a call and of a dictation have: `key_missing`, `worker_missing`,
  `worker_away`, `program_missing`, `reading_off`, `voice_gone` or
  `service_failed`, with the service and the ways out. `code` and `message` are as
  before.
- **A call says which answer was not read aloud.** The event has `entry_id`, the
  message in the side chat, beside `error` and `problem`. An app had to guess it
  when two answers came in a row. An `error` about anything else has none.
- **`worker_away`: a worker that does not answer now.** When the worker of a
  service, or llm-router, is not there, Voice asks Compose what became of it. For
  one that is starting or restarts the way out is to try again. For one that
  failed or was stopped it is `install`: Compose does not bring it back by itself,
  and adding it again starts it. `worker_missing` stays for one that was never
  added. Where nobody can tell there are both, to try again first. A model that
  nobody on the engine serves was `service_failed`.
- **The options know a worker that restarts from one that stopped.** In
  `voice::choices::list` the need of the first has `installed: true` and says that
  it is starting; that of the second has `stopped: true` and says that adding it
  again starts it. Both said "Adds provider-elevenlabs to the engine", and asked
  for a key that was there. Compose is asked only when some worker is not there.
  `voice::choices::set` and `voice::voices::sample` refuse with `worker_away`.
- **Nobody waits for a Compose that is busy.** It does not say how its workers are
  while it starts, adds or updates one. After 0.4 s Voice goes by what it said
  last, or takes the whole project as starting when it has not said anything yet,
  and `voice::on-choice` says `options` if Compose then tells something else.
- **A worker that is starting is waited for five minutes.** Then the options say
  that it does not answer, without `installed`, `voice::on-choice` says `options`,
  and `worker_away` offers to try again and to add it again.
- **What went wrong names the service that failed.** With no service in the
  settings llm-router picks one. When that one does not answer, it is the one that
  is named, and none is when llm-router does not say who it was. To find it out
  takes no longer than what is left of the limit of the call.
- **`voice::on-choice` says `options` when the worker of a service leaves, when it
  is back and when it gives up starting.** The router says nothing of a provider
  that it knew before, so a screen that was read during a restart stayed as it
  was. Only on an engine that Compose started.
- **`voice::voices::sample` answers `text`**, the sentence it reads, so that a
  screen can show the words as they are said.
- **`agreed`: a call brings the yeses of its person.** `voice::dictation::start`
  and `stop`, `voice::transcribe`, `voice::speak` and `voice::call::start` take
  the ids of the services the person said yes to. Any other is refused with
  `not_agreed` before anything is sent, and in `stop` the words come as they were
  said, with `cleanup_problem`. Without the field all is as before.

### Changed

- **Links and paths are read by their names.** `https://github.com/acme/shop/pull/7`
  is "github.com" and `src/sync/retry.ts` is "retry.ts", wherever Markdown is made
  ready to be read. `text_format: "plain"` reads what it gets, as before.
- **A dictation with a step of a pipe in it says why its text stays as it was
  said**: `cleanup_problem` has the code `stays_on_engine` and offers no yes, also
  when `agreed` names nobody. It said `not_agreed`, and a yes would have changed
  nothing. Its sentence says that a step "had a part in" the dictation, which is
  true of `voice::cleanup` too.
- **`voice::choices::list` with a `language` offers the voice of Piper that reads
  it**, with the sizes of that voice, while something else reads. It was the
  configured one, in Brazilian Portuguese at first. `voice::choices::set` keeps the
  configured voice when none is named, so send the one that was shown. Where
  several read the language as well, Amy, Thorsten and Siwis come first, also in
  the refusal of a missing voice.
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

- **A card in a talk that Claude Code has is said to wait, and what comes after the tap
  is spoken.** Its turn ends as the card opens, so the voice said "That ended without an
  answer" over a card that still waited, and nothing of the turn after it. The same when
  iii's agent asks the person something.
- **The question before a talk in a conversation itself says what is sent of what is
  typed there**: the answer, and not the message. It is spoken only where the
  message joined what was asked aloud.
- **Escape while dictating ends the recording and nothing else.** It stopped the
  running agent, and the microphone stayed open. An open dialog or menu still
  takes the key first.
- **A running recording is always in sight,** with its own Finish and Discard,
  also when another page or a dialog covers its chat.
- **Finish and Discard of a recording no longer lose a tap.** They cancelled the press,
  and WebKit then sends no click.
- **A capital letter no longer ends a dictation.** After the Dictate shortcut had
  started one, the next Shift, Ctrl, Alt or Cmd that was let go finished it, also a
  later one that was started with the mouse.
- **The clean-up works with a model that must think.** Some refuse a question
  without thinking, though their provider lists them as able to: they are asked
  once more, with little, and at once from then on.
- **A model that will not answer leaves the dictation as it was said.** The router
  tells a refusal as an end like any other, and its apology, or a piece cut by a
  filter, could be taken for the clean-up.
- **Dictating leaves the computer's microphone volume as it is.** Chrome turned the
  system's own input volume down for a loud voice, and it stayed down in every other
  app. Voice lifts a quiet voice by itself, only in the sound that it listens to.
- **A question that nobody waits for is taken back.** Past the time of the clean-up
  llm-router went on with it, and its provider charged for an answer that nobody
  read.
- `voice::choices::set` refuses `${` in `model` and `voice`: it stood for a variable
  of the engine.
- **What went wrong names only a service that there is.** llm-router hands on what
  a provider says as it is. One that wrote the router's own refusal around other
  words, such as what the person had said, got them into the `problem` and the log
  as the name of the service. Now that name has to be a provider that llm-router,
  the engine, its project or Voice knows. Otherwise the one in the settings is
  named, or none.
- **A call that takes the place of another doesn't have its last sentence written
  by a service that the new one has no yes to.** With `agreed` in the new `start`,
  that sentence is dropped.
- **A call doesn't go on with a service that was taken out, or with listening
  turned off.** From then on each `voice::call::push` is refused with
  `listening_off`, as the one that closes a sentence was, and what was being said
  goes to nobody.
- **A dictation stopped with `discard` sends nothing after it.** A chunk of sound
  still on its way in could close the sentence and have it written all the same.
- **A yes can be given to a server with a long address.** The refusal of a call with
  `agreed` could name the service "agreed" in the place of its id.
- **A dictation no longer makes a caller without a name wait 5 seconds** at its
  start and again at its end. Such a caller is a client without an SDK. Now it
  starts within a quarter of a second, and only a text that would go to a service
  waits at the end.
- **The end of a dictation is kept when the page is busy as it stops.** The last
  sound already waited in the browser, and was dropped after 300 ms.
- **The settings can be saved after the engine alone starts again.** The engine
  keeps the settings and not their schema, so it refused every change until
  Voice was started again too. Voice brings the schema as soon as it is back,
  and reads the settings again.
- **Two quick changes to the settings end with the newer one.** The answer to the
  first read could come last, and Voice then worked with the older settings until
  the next change.
- **A cleaned dictation keeps its numbers.** "Um vírgula cinco por cento" could
  come back as "15%", and half an hour, May, two weeks, the day after tomorrow or
  next month as another time or date. What can't be told goes as it was said.
  The README lists what still gets through.
