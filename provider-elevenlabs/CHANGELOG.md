# Changelog

## Unreleased

### Added

- **A country to read with.** `voice_settings.accent` (`pt-BR`) tells v3, v4 and
  v4 Turbo before the text, unless the voice is itself from there.
  `provider::elevenlabs::accents` lists the countries and says which models are
  told. ElevenLabs charges for the words that say it.
- **Eleven v4 and v4 Turbo** for a key that may not list models.
- `voices` has the country of a voice first in its `languages`.
- **Word times on a compatible server are opt-in.** A non-ElevenLabs address is asked for ordinary speech even with `words: true` (the player estimates the times); set `word_times: true` in the `provider-elevenlabs` configuration entry to ask a compatible server that has `/with-timestamps` for exact timings. ElevenLabs' own hosts are unchanged — a server that gave exact times before now needs the setting.

### Changed

- **`provider::elevenlabs::transcribe_live` stops with `provider/cancelled` when
  its reader closes `partials`** in the first minute of a call whose `audio` has
  ended, with sound still to go. Whoever calls it directly keeps `partials` open
  until the reply. A reader that is slow, or never opened it, changes nothing.

### Fixed

- **`speak` and `transcribe` take a language with a region.** `pt-BR` went to
  ElevenLabs as it came, which refuses it (HTTP 400): nothing was read aloud
  with Flash v2.5 or v3, nor written down. Now `pt` goes, as in
  `transcribe_live`.

- **Sound that is given up while the connection to ElevenLabs opens stays
  here.** An aborted `audio` was noticed only once the connection was open, after
  what had been said was sent. Now nothing of it is sent, and the connection is
  dropped. That holds for the 20 seconds that are kept until they begin.
