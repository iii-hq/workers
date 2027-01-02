# provider-sarvam, in iii

The `provider-sarvam` worker written in the iii language: the same functions, requests, limits, error codes and registration token as the Rust worker in the folder above, which stays the one that
is released.

```bash
iiic build .
iiic test .     # its own tests
```

What is NOT there yet:

- `provider::sarvam::count_tokens` renders the prompt, and then fails with `provider/not_supported`. iii cannot yet read the
  vocabulary of a model (`tokenizer.json` from Hugging Face, or o200k_base).

What differs:

- `PROVIDER_SARVAM_HOSTS` (default: every host) limits which machines it may connect to, for example
  `api.sarvam.ai:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries.
- It speaks HTTP/1.1 only, and follows no redirects.
- It has no `--manifest` and no `--config`.

`chat`, `counting`, `http`, `line`, `reading`, `router`, `rows` and `salvage` in `src` are copies of the files of `provider-openai/iii`.
