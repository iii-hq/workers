# provider-command-code, in iii

The `provider-command-code` worker written in the iii language: the same functions, requests, limits, error codes and registration token as the Rust worker in the folder above, which stays the one that
is released.

```bash
iiic build .
iiic test .     # its own tests
```

Nothing is missing.

`provider-base` speaks with Command Code. Only its models, its two formats, its address and its setting for zero data retention are here.

What differs:

- A key that is refused leaves the last list of models as it is, and the router shows why. The Rust worker empties the list.
- The machines that it may reach are set at `http-client`, with `HTTP_CLIENT_REACHES`.
- It has no `--manifest` and no `--config`, and it follows no redirects.

Compared with the Rust worker by random calls on two engines, in `provider-base/iii/tests/rust/tests/messages.rs`.
