# provider-xai, in iii

The `provider-xai` worker written in the iii language: the same functions, requests, limits, error codes and registration token as the Rust worker in the folder above, which stays the one that
is released.

```bash
iiic build .
iiic test .     # its own tests
```

Nothing is missing.

What differs:

- `PROVIDER_XAI_HOSTS` (default: every host) limits which machines it may connect to, for example
  `api.x.ai:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries.
- It speaks HTTP/1.1 only, and follows no redirects.
- It has no `--manifest` and no `--config`.
- Which event of the Responses route it is, it reads from `type` in the data, and not from the `event:` line.

`chat`, `counting`, `http`, `line`, `reading`, `router`, `rows` and `salvage` in `src` are copies of the files of `provider-openai/iii`.
