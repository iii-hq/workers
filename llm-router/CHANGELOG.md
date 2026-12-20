# Changelog

## Unreleased

### Added

- **`router::speak` always reports a duration it can measure.** When a
  provider leaves out `duration_secs`, the router reads it from the returned
  audio's container headers: WAV, Ogg Opus and Vorbis (chained streams add
  up), MP3 (audio frames counted, the LAME delay and padding of an index
  frame at the very start trimmed), and raw PCM whose `mime` carries
  `rate`. A provider's own figure still wins. Audio the router cannot read
  is returned unchanged with no duration, as before.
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
