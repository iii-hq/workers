# provider-opencode-go, in iii

The `provider-opencode-go` worker written in the iii language: the same functions, requests, limits, error codes and registration token as the Rust worker in the folder above, which stays the one that
is released.

```bash
iiic build .
iiic test .     # its own tests
```

What is NOT there yet:

- `provider::opencode-go::count_tokens` fails with `router/no_token_counter` for the models that have a vocabulary too. iii
  cannot yet read one (`tokenizer.json` from Hugging Face, or o200k_base). The prompt of DeepSeek-V4 that is to be counted is not written
  either.

What differs:

- `PROVIDER_OPENCODE_GO_HOSTS` (default: every host) limits which machines it may connect to, for example
  `opencode.ai:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries.
- It speaks HTTP/1.1 only, and follows no redirects.
- It has no `--manifest` and no `--config`.

`chat`, `counting`, `http`, `line`, `reading`, `rows` and `salvage` in `src` are copies of the files of `provider-openai/iii`.
`router` is one with another scope for the registration token.
