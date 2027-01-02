# provider-openai-codex in iii

Chats, pictures, models and the provider's own ChatGPT sign-in, with the same fields, errors and limits as the worker in Rust
beside it. The session is kept in the same secret and the registration token at the same place in `state`, so it can take its
place. What all providers share is in [`provider-base`](../../provider-base/iii), which it calls: speaking with the backend, the
router, how much a GPT thinks for a level, and keeping pictures. What is here is this provider's own: whose sign-in a call runs
on, signing in, and its list of models. What belongs to the accounts on this computer is only partly there: see below.

`sh tests/run.sh` also runs the tests with a vault that is made up. `provider-base/iii/tests/rust/tests/codex.rs` has the Rust
worker and this one do the same side by side.

## What differs

- Redirects are not followed.
- It reads `HOME`, `CODEX_HOME`, `III_CODEX_ACCOUNTS_DIR` and `XDG_DATA_HOME`, and writes into none of them.
- A plan that is used up is `rate_limited` with `error_details`, which say when it starts again. It was `permanent`.
- An answer without its last event is cut off, and not a whole one. One that ends at the limit of the backend is an answer that
  stopped with `length`.
- `refresh_models` says how the look at the list went, as the other providers do, and the router hears it too. A list that could
  not be read stays as it was.
- The function that serves the page for the console is `provider::openai-codex::provider-openai-codex::ui-content`. Only its
  observers call it.
- The list of models is not fetched at once when another account becomes the default one, but with the next turn of three minutes.
- `provider::openai-codex::renew` is new. Only `provider-base` may call it, for a call whose token was refused.

## Not there yet

- All of `provider::openai-codex::accounts::*`: `describe`, `list`, `usage::read`, `sign_in::start`, `sign_in::status`,
  `sign_in::input`, `sign_in::cancel`, `set_default`, `add`, `update`, `remove`, `on-changed` and `home`. They run the Codex CLI
  in a terminal and share a locked file with it, and none of that is written. Accounts that are there already work: a turn runs on the one it names in
  `provider_options.account`, or on the default one.
- Renewing the sign-in of the CLI or of an added account. The CLI has to do that, and only while
  no other Codex runs on that account, or the sign-in is lost. That can not be seen from here, so it is not started. Once such
  a token is over or refused, a turn fails with `auth_expired`, and its text says to run Codex once. The provider's own sign-in
  renews itself.
