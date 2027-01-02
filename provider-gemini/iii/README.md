# provider-gemini, in iii

The `provider-gemini` worker written in the iii language: the same functions, requests to Google, frames to the router,
prices, error codes and registration token as the Rust worker in the folder above, which stays the one that is released.
Either one can take the place of the other.

```bash
iiic build .
iiic test .     # its own tests
```

Nothing is missing.

`provider-base` speaks Google's Interactions. Only the models, their prices, what each can think and the address are here.

What differs:

- The machines that it may reach are set at `http-client`, with `HTTP_CLIENT_REACHES`.
- The texts of a broken connection are its own, and not those of the Rust HTTP library.
- It has no `--manifest` and no `--config`, and it follows no redirects.

Compared with the Rust worker by random calls on two engines, in `provider-base/iii/tests/rust/tests/messages.rs`. What
Google really said is in `provider-base/iii/tests/fixtures/google`, for the tests of `provider-base`.
