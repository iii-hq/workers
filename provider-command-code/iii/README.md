# provider-command-code, in iii

The `provider-command-code` worker written in the iii language: the same functions, requests, limits, error codes and registration token as the Rust worker in the folder above, which stays the one that
is released.

```bash
iiic build .
iiic test .     # its own tests
```

Nothing is missing.

What differs:

- `PROVIDER_COMMAND_CODE_HOSTS` (default: every host) limits which machines it may connect to, for example
  `api.commandcode.ai:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection and of JSON that cannot be read are its own, and not those of the Rust libraries.
- It speaks HTTP/1.1 only.
- It has no `--manifest` and no `--config`.
- It follows no redirects.
- With `"reasoning": null` in a piece of an answer it looks at `reasoning_content` too.
- A piece of arguments that is empty is not told to the router.

`chat`, `http`, `rows` and `salvage` in `src` are copies of the files of `provider-openai/iii`. `line`, `router` and `reading`
are changed copies: this provider has its own name in its texts, its own scope for the token, the setting for zero data
retention, and a second format of answers, Claude's.
