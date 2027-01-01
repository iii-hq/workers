# provider-elevenlabs

ElevenLabs speech behind [llm-router](https://github.com/iii-hq/workers/tree/main/llm-router): speech to text with
Scribe and text to speech with the Eleven voices. The worker implements the
speech half of the provider protocol, `provider::elevenlabs::transcribe`,
`provider::elevenlabs::transcribe_live`, `provider::elevenlabs::speak`,
`provider::elevenlabs::voices` and `provider::elevenlabs::check`, so
`router::transcribe`, `router::transcribe_live`, `router::speak`,
`router::voices::list` and `router::provider::check` reach ElevenLabs without
any caller knowing its API. The voice worker uses them with `stt.backend: router` / `tts.backend: router`.

There is no chat surface: the provider declares only speech models, so
chat routing never lands here and chat pickers never list its models.

## Install

```bash
iii call compose::add worker=provider-elevenlabs
```

Then put the key where the router reads it: `ELEVENLABS_API_KEY` in the
router's environment, or paste it into the `elevenlabs` block of the
llm-router entry in the console's Settings. The catalog fills the moment a
key lands.

New ElevenLabs keys carry no permission until it is given. Text to Speech lets
this worker speak, Speech to Text lets it write, Voices (read) lists the
account's voices and User shows the credits. Each works without the others.
Without Models, the catalog holds the models known to this worker instead of
the live list.

## Models

| Family | Ids | Notes |
|---|---|---|
| Speech to text | `scribe_v3` (default), `scribe_v2`, `scribe_v1`, `scribe_v1_experimental` | 90+ languages, detected automatically; word timings become sentence segments. ElevenLabs deprecated the `scribe_v1` ids and answers them with `scribe_v3`, at its price: they stay listed for settings that name them. |
| Text to speech | every model `GET /v1/models` marks `can_do_text_to_speech` (`eleven_multilingual_v2`, `eleven_flash_v2_5`, `eleven_v3`, ...) | Each carries the language ids it speaks. `eleven_multilingual_v2` is the default, and the one marked `trait: "better"`; `eleven_flash_v2_5` is `"faster"`. |

`router::models::list` with `modality: "stt"` or `"tts"` lists them;
`router::models::supports` answers `stt`, `tts` and `streaming`: whether
`transcribe_live` writes with that model, which the speech-to-text ones do.

## Surfaces

| Function | Request | Response |
|---|---|---|
| `provider::elevenlabs::transcribe` | `{model?, audio_base64, mime?, language?}` | `{model, text, segments[{text, start_secs, end_secs}], language, duration_secs}` |
| `provider::elevenlabs::transcribe_live` | `{model?, audio, sample_rate?, partials, language?}` | the same, without segments |
| `provider::elevenlabs::speak` | `{model?, text, voice?, format?, language?, speed?, words?, voice_settings?}` | `{model, audio_base64, mime, voice, duration_secs?, words?[{text, start, end}], characters_billed?}` |
| `provider::elevenlabs::voices` | `{model?, language?, search?}` | `{voices[{id, name, languages[], gender?, description?, preview_url?, own?, category?}], searched?, more?}` |
| `provider::elevenlabs::accents` | `{models?}` | `{accents[{tag, words}], told[]}` |
| `provider::elevenlabs::check` | `{spend?}` | `{checks[{id, name, state, says, how?, proof?}], credits?{left, limit, resets_at_ms?}, manage_url, sample?{audio_base64, mime}}` |
| `provider::elevenlabs::refresh_models` | `{}` | `{ok, count}` |

- `transcribe_live` writes speech while it is said, on their realtime
  WebSocket, one connection a call. It writes with the realtime model of the
  version asked for: `scribe_v3_live`, or `scribe_v2_realtime` for
  `scribe_v2`. ElevenLabs bills all the sound sent, silence too, and starts
  writing after two seconds of it. The text is asked for at a pause after 20
  seconds, or after 30, and at the end: they settle it by themselves at 36.
  Sound that stops for 15 seconds without ending makes them close. The
  connection does not go through an HTTP proxy. It is left, with an error, when
  they do not begin in 10 seconds, stop taking the sound for 10, do not write
  the last text in 15, or write more than anybody says (256 KiB); and after 30
  minutes, whatever still comes.
- Sound that its caller gives up is not sent any more, and no text is asked
  for, also while the connection still opens: the call ends with
  `provider/cancelled`. While the sound comes, that is an abort of `audio`. Up to
  20 seconds are kept until they begin; with that much waiting, some goes before
  the abort is heard.
- **Keep `partials` open until the reply**: once `audio` ended, a reader that
  closes it in the first minute of the call, with sound still to go, gives the
  rest up, and the call ends with `provider/cancelled`. A reader that is slow, or
  that never opened it, gives nothing up. It is looked at before each piece, so a
  close at the end of that minute, while a piece still leaves, may go unheard. The
  bus has no other way to take back a sentence that has ended.
- `voice` is a voice id or the name of a voice on the account (`George`,
  `Sarah`); names resolve through `GET /v1/voices`. Omitted, George speaks.
- `voice_settings` is ElevenLabs' own (`stability`, `similarity_boost`, `style`,
  `speed`, `use_speaker_boost`) and one of this worker: `accent`, a country to
  read with, such as `pt-BR`. On a model that reads audio tags (v3 and later) the
  text goes out with `[Brazilian Portuguese accent]` before it, which nobody
  hears, which is not among the `words`, and which **ElevenLabs charges for**. It
  is left out when `language` is another one, on the other models, which would
  read it aloud, and when the voice is itself from there: that is asked once,
  `GET /v1/voices/{id}`, and kept for ten minutes. A region in `language` asks for
  no accent.
- `accents` says which countries there are, and which of `models` are told. It
  calls nobody.
- `voices` lists the account's voices, the person's own and cloned ones
  (`own`, `category`) among them, from `GET /v2/voices`: up to 1,000, then
  `more: true`, and `search` looks through all of them. `preview_url` is a
  recorded sample and spends no credits. Names and descriptions come as one
  line, 80 and 300 characters at most. The first of `languages` is where the
  voice is from (`pt-BR`), when ElevenLabs says it. A gateway without the `v2` list
  answers through `GET /v1/voices`. The key needs ElevenLabs' permission to
  read voices.
- `check` asks ElevenLabs what the key may do, one line each: `signs_in`,
  `reads_aloud`, `writes_speech`, `lists_voices`, `shows_credits`. No request
  reads a key's permissions back, so it lists what can be listed and sends two
  requests that cannot be carried out: speech without a text, a transcript
  without a recording. A missing permission, or a plan without it, is a `no`.
  Any other refusal is
  `unknown`, because ElevenLabs does not document that the permission is looked
  at first; `spend: true` then says the word "Hi" and transcribes one second of
  silence, and the line becomes `yes` or `no`; the word it read is in `sample`.
  An answer that is not one of ElevenLabs' (a web page at a mistyped address)
  is `unknown`, never a `yes`.
- `format` is `mp3` (default, `audio/mpeg`), `wav` (16 kHz PCM wrapped in a
  WAV container, `audio/wav`), `pcm16` (`audio/pcm`) or `opus` (`audio/ogg`, also `ogg`).
  MP3 comes at 128 kbps, or at 64 when the text may be read for longer than
  about 50 minutes. The engine carries 64 MiB a message, so a text that a slow
  voice would read for longer than about 25 minutes as WAV or PCM, or 100 as
  MP3 or Opus, is refused before it is paid for (`provider/invalid_input`),
  with the characters that fit.
- On `elevenlabs.io` and its subdomains, `words: true` selects the
  `/with-timestamps` endpoint. Each whitespace-separated
  word of the input gets a start and end in seconds when alignment is available.
  The word list excludes audio tags such as `[whispers]` on Eleven v3 and
  later, and SSML pauses like `<break time="1.5s" />` on earlier models.
  On `eleven_flash_v2` and `eleven_turbo_v2`, it keeps the word inside
  `<phoneme>` without the tags. Timings are proportional estimates if
  normalization changes the character count.
- Other servers get one ordinary speech request even with `words: true`.
  The reply omits word times so the player can estimate them. If your server
  supports `/with-timestamps`, set `word_times: true` in the `provider-elevenlabs`
  configuration entry to request exact timings when `words: true`.
  If the timestamped endpoint refuses the request, the provider returns
  the error without trying the ordinary endpoint. A second request can
  incur another charge, even if the first response contained no audio or
  billing information.
- Both endpoints allow 47 MiB of audio before WAV wrapping. The timestamped
  JSON reply can be up to 72 MiB including base64 audio and both alignments.
  If the encoded audio and word list together exceed 63 MiB, the provider
  omits the words to leave room for the rest of the engine message.
  Each alignment has separate limits based on
  input length, up to 4 MiB of JSON and 200,000 aligned characters.
  Invalid or oversized alignments are skipped without retrying synthesis.
  Input over 100,000 characters skips timing extraction entirely.
- `duration_secs` comes from the audio. If measurement fails, only requests
  with `words: true` can fall back to an alignment end. The field is
  omitted when neither is available.
  `characters_billed` reports a whole-number charge from the `character-cost` header.
- Send `settings` to `router::speak` or `voice_settings` directly to the provider.
  It accepts `stability`, `similarity_boost`, `style`, `use_speaker_boost` and
  `speed`. A nested speed takes precedence over the top-level speed.
  The chosen speed must be between 0.7 and 1.2 inclusive. The provider
  refuses unknown settings or an out-of-range speed with `provider/invalid_input`
  before estimating the audio size or contacting ElevenLabs.
- `language` on transcribe is an ISO 639-1 or 639-3 hint; on speak it is
  only sent to models that accept one. A tag with a region is taken too, and
  goes out without it (`pt-BR` as `pt`), as ElevenLabs refuses the region.
- Errors carry stable prefixes: `provider/not_configured`,
  `provider/auth_expired`, `provider/permission_denied` (the key lacks the
  permission for this), `provider/plan_denied` (the key is fine; the account's
  plan does not include this, or it has no access to that voice or model),
  `provider/quota_exceeded` (no credits left),
  `provider/voice_not_found`, `provider/rate_limited`,
  `provider/invalid_input`, `provider/upstream_transient`,
  `provider/bad_response` (not what was asked for, or larger than an answer may
  be), `provider/cancelled` (the caller gave the sound up). When the service
  repeats the key in what it says, it is taken out of the error.

## Configuration

The `provider-elevenlabs` configuration entry controls `word_times` (default
`false`) for compatible servers. If the setting cannot be read within one
second, the provider requests ordinary speech. The credential and `api_url`
(default `https://api.elevenlabs.io/v1`; the EU, India and Singapore
residency hosts work too) resolve per request through
`router::provider::resolve`.

## Tests

```bash
cargo test                      # unit tests + wire-schema goldens
UPDATE_GOLDENS=1 cargo test     # regenerate tests/golden after a surface change
```

## Running

```bash
cargo run -- --url ws://127.0.0.1:49134
```
