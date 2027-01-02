# provider-elevenlabs, in iii

The `provider-elevenlabs` worker written in the iii language: the same functions, requests to ElevenLabs, limits, error texts
and registration token as the Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .     # its own tests, one of them with a service on this machine
```

What is NOT there yet:

- `provider::elevenlabs::transcribe_live` refuses each call with `provider/not_available`, before it connects, so nothing is
  paid for. iii cannot yet read a stream of plain bytes, read one with a time limit, or handle one that was given up. The rest
  of it is written, in `src/live.iii`; only `next_sound` is missing. That part was never run.

What differs:

- `PROVIDER_ELEVENLABS_HOSTS` (default: every host) limits which machines it may connect to, for example
  `api.elevenlabs.io:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries.
- `audio_base64` may use the alphabet of URLs too.
- It speaks HTTP/1.1 only.
- The list of models is given up after 60 seconds. The Rust worker sets no limit.
- It has no `--manifest` and no `--config`.
