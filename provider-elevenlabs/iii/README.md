# provider-elevenlabs, in iii

The `provider-elevenlabs` worker written in the iii language: the same functions, requests to ElevenLabs, limits and errors as
the Rust worker in the folder above, which stays the one that is released.

It has only what is ElevenLabs' own. The key, the address and the router come through `provider-base`, and HTTP and the live
WebSocket through `http-client`, so no other worker needs to reach the network for it.

```bash
iiic build .
iiic test .
```

`provider-base/iii/tests/rust/tests/elevenlabs.rs` runs both side by side against a made-up ElevenLabs.

What differs:

- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries. Sound that
  breaks off is `provider/upstream`, not `provider/bad_response`.
- The key is asked for with each request, so a new one counts at once. The Rust worker remembers it for 30 seconds.
- `audio_base64` may use the alphabet of URLs too.
- It has no `--manifest` and no `--config`.
