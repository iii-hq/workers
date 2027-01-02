# provider-openai-codex in iii

Chats, pictures, models and the provider's own ChatGPT sign-in, with the same fields, errors and limits as the worker in Rust
beside it. The session is kept in the same secret and the registration token at the same place in `state`, so it can take its
place. What belongs to the accounts on this computer is only partly there: see below.

`sh tests/run.sh` also runs the tests with a vault and a router that are made up.

## What differs

- `PROVIDER_OPENAI_CODEX_HOSTS` can name the machines it may reach. `auth.openai.com:443` has to be among them for signing in.
  Without it every one is allowed, as before.
- Redirects are not followed.
- It reads `HOME`, `CODEX_HOME`, `III_CODEX_ACCOUNTS_DIR` and `XDG_DATA_HOME`, and writes into none of them.
- Pictures are in `data/provider-openai-codex/images` of `III_COMPOSE_DIR`, and the worker may reach the whole folder of that
  project. The size of a picture is read from its first bytes.
- The function that serves the page for the console is `provider::openai-codex::provider-openai-codex::ui-content`. Only its
  observers call it.
- When the router does not take the list of models, the error is `invocation_failed`, with the router's own code in its text.
- The list of models is not fetched at once when another account becomes the default one, but with the next turn of three minutes.

## Not there yet

- All of `provider::openai-codex::accounts::*`: `describe`, `list`, `usage::read`, `sign_in::start`, `sign_in::status`,
  `sign_in::input`, `sign_in::cancel`, `set_default`, `add`, `update`, `remove`, `on-changed` and `home`. They run the Codex CLI
  in a terminal and share a locked file with it, and none of that is written. Accounts that are there already work: a turn runs on the one it names in
  `provider_options.account`, or on the default one.
- Renewing the sign-in of the CLI or of an added account. The CLI has to do that, and only while
  no other Codex runs on that account, or the sign-in is lost. That can not be seen from here, so it is not started. Once such
  a token is over or refused, a turn fails with `auth_expired`, and its text says to run Codex once. The provider's own sign-in
  renews itself.
- `count_tokens` says `provider/not_supported`: the vocabularies are missing. It gives no estimate.
- A preview of a picture. `image::read` without `variant: "full"` says `provider/bad_image`, so the card in the console shows no
  picture, and `inline: "preview"` says in its line that there is none.
