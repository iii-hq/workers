# Changelog

## Unreleased

### Added

- **What can be chosen for a model, as one list.** A row of
  `router::models::list` carries `option_descriptors`: the effort, the speed
  and whatever comes later, each a choice or a switch with its label and
  default. `legacy: true` marks an older model, also one that a gateway or a
  subscription lists. `router::models::older` (internal) tells it for any ids.
- **A model's own effort is marked.** One of its `reasoning_efforts` may carry
  `default: true`: the level the model runs at when a request names none. The
  model file has it for the Claude models, from Anthropic's documentation.
- **The model file is downloaded every hour,** so a new model gets its effort
  choices without a new router. The last good copy is kept for the next start
  and the built-in one covers a machine that was never online.
  `settings.model_manifest_url` points the download elsewhere; `""` turns it
  off.
- **Reasoning efforts for models whose provider does not list them.** The
  router ships a model file (`model-manifest.json`) and fills
  `reasoning_efforts`, `supports_xhigh` and `supports_thinking_off` from it
  where a provider's row leaves them open, so a Claude model behind a gateway
  that sends ids and limits only has its effort choices again. What a provider
  reports always wins. Update
  `provider-anthropic` and this worker together: an older provider ignores a
  chosen `max` without a warning, and with an older router the new provider
  sends `off` as `low` on Sonnet 5, Sonnet 5.5, Opus 5 and Haiku 5.5 when they
  are listed without `capabilities`.
- **The GPT models' own reasoning efforts.** The model file lists them too, from
  OpenAI's model pages, so a picker offers each model its levels, `max` included,
  instead of one list for all. Models without a published list stay as they were.
  Update `provider-openai` and this worker together: an older provider ignores a
  chosen `max` without a warning. A newer provider with an older router keeps Off
  and the levels it had. It now sends `minimal` as `low`, not `none`, to models
  without `minimal`, and `off` as the lowest level to models that always reason.
- **`router::transcribe_live` writes speech while it is said.** It resolves the
  provider as `router::transcribe` does and passes the caller's two streams on
  to `provider::<id>::transcribe_live`: the sound to read, and the text so far
  to write as `{text}` messages. The reply, once the sound ends, is
  `router::transcribe`'s. `provider-elevenlabs` serves it; a provider without
  the function answers `router/no_speech_provider`.
- **`router::talk`: talk with a model that hears and speaks at once.** It passes
  the caller's two streams on to `provider::<id>::talk`, the sound and the
  events both ways, and answers with the seconds billed. The provider must be
  named: the person agreed to one service, and no other takes its place.
  `router::talk::options` lists those that talk with their models, prices a
  minute and voices, and whether each can start now. `provider-openai` serves
  both, with GPT-Live.
- **`router::speak` always reports a duration it can measure.** When a
  provider leaves out `duration_secs`, the router reads it from the returned
  audio's container headers for PCM or float WAV, single-track Ogg Opus
  (chained streams add up), MP3 (whole audio frames with LAME trim), and
  raw PCM whose `mime` carries `rate`. A positive numeric duration from
  the provider still wins. When neither source gives a duration the
  router returns the audio unchanged without one.
- **Word timings on `router::speak`.** `words: true` is passed to the
  provider (and sent only then), and its `words: [{text, start, end}]`
  come back to a caller that asked: the input text's words split on
  whitespace, markup tags left out, seconds from the start of the audio. A
  `words` or `characters_billed` in another shape is dropped, not fatal.
- **`characters_billed` on `router::speak`**, passed through when the
  provider reports what its upstream charged; absent means unknown.
- **Voice settings on `router::speak`.** The router passes a nonempty
  `settings` object to `provider::<id>::speak` as `voice_settings`, keeping
  its fields separate from the rest of the request.
- **`router::voices::list {provider?, model?, language?}`** lists the voices
  `router::speak` can use: `{voices: [{provider, model?, id, name,
  languages, gender?, description?}], errors?}`. It asks every connected
  provider whose declaration says `supports_voice_listing: true` through
  `provider::<id>::voices`, merges, filters by model and language, and
  sorts. Providers declared without the new flag are asked only when named,
  so existing providers and callers are unchanged. Rust code that builds a
  `ProviderDeclaration` field by field adds `supports_voice_listing: None`
  (every provider in this repository does).
- **What a voice picker needs from `router::voices::list`.** Voices may carry
  `preview_url` (an `https` sample that spends no credits), `own` and
  `category`; the request takes `search`, applied by the provider when it can
  (`searched: true`) and by the router otherwise; `more` names providers with
  more voices than they listed. All optional: a provider that answers as
  before is listed as before, and gets `search` only when a caller sent one.
- **`router::provider::check`: what a provider's key may do**, one line per
  permission (`yes`, `no` with how to fix it, or `unknown`), the credits left
  when the key may show them, and the page where keys are edited. Answered by
  the new optional `provider::<id>::check`; a provider without it is
  `supported: false`. It spends nothing unless `spend: true` asks to settle an
  `unknown` with the smallest real request.

### Changed

- **Default is the model's own effort** with `provider-anthropic`,
  `provider-openai` and `provider-openai-codex`. They no longer declare
  `default_thinking_level: minimal`, which the harness gave to every new chat
  that named no level. Most Claude models then think at medium or high instead
  of low, and GPT-5.5 and later at medium instead of low or not at all: better
  answers, more tokens. Conversations that exist keep their level. To have the
  old one, choose Low on a Claude model. On a GPT model choose Off where it can
  be turned off, which is what `minimal` became there, else Minimal if it is
  offered (GPT-5), else Low.

## 1.7.0

### Added

- **Pricing tiers.** Model `pricing` may carry `tiers`, the prices past a
  prompt size: `[{above_prompt_tokens, input?, output?, cache_read?,
  cache_write?}]`, USD per million tokens like the base card, lowest threshold
  first. `router::models::list` and `router::models::get` return them as the
  provider published them; a speed tier's scaled card scales them too. The
  field is written only when present, so a card without tiers reads and writes
  as before. The router still fills a missing `cost_usd` from the base card.

### Changed

- **No `max_tokens` default in the provider schema.** The default provider
  slice's `max_tokens` has no `default` (a settings form used to pre-fill the
  provider's 8192, and a saved value caps every request): empty means the
  model's maximum. Its description says so. A provider's declared value is
  still the runtime fallback under `output_token_max` for a model whose
  ceiling is unknown.

## 1.6.0

An account's usage limit is told apart from a busy moment. Earlier versions were
published from `main` without a changelog.

### Added

- **`error_details` on errors.** The assistant message (`AssistantMessage`, so
  the `error` frame and `router::complete`'s `message`) and the router's
  `ErrorShape` carry an optional `error_details: {usage_limit, window?,
  resets_at_ms?}`: `usage_limit` is true when the account's usage limit is
  reached, `window` is `five_hour` or `week` when the provider said which, and
  `resets_at_ms` is when that limit resets. `error_kind` stays `rate_limited`
  and `ErrorKind` keeps its five values. The field is written only when
  present, so a message without it reads and writes as before, and an older
  reader ignores it. Each field is read on its own: a `window` this version
  does not know, or a malformed `window` or `resets_at_ms`, reads as absent
  without costing `usage_limit`, and details that are not an object never drop
  the frame.

### Changed

- **A usage limit is never retried.** The router's retry policy skips a
  `rate_limited` terminal whose `error_details.usage_limit` is true: the
  provider is called once and the error reaches the caller with
  `retryable: false`, code `router/provider_rate_limited` and a message that
  says the account reached its usage limit. The details pass through on the
  response's `error`, on the streamed `error` frame and on the message.
  Other `rate_limited` errors keep their retries.
