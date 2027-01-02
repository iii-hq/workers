# provider-gemini, in iii

The `provider-gemini` worker written in the iii language: the same functions, requests to Google, frames to the router,
prices, error codes and registration token as the Rust worker in the folder above, which stays the one that is released.
Either one can take the place of the other.

```bash
iiic build .
iiic test .     # its own tests, with streams and errors recorded from Google
```

What differs:

- `PROVIDER_GEMINI_HOSTS` (default: every host) limits which machines it may connect to, for example
  `generativelanguage.googleapis.com:443`. A proxy or a gateway has to be in it too.
- The texts of a broken connection are its own, and not those of the Rust HTTP library.
- It speaks HTTP/1.1 only.
- A failure of the router during `refresh_models` has the code `provider/router_failed`.
- It has no `--manifest` and no `--config`. The Rust worker ignores the second one with a warning.

Nothing else is missing.
