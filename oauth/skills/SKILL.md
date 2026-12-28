---
name: oauth
description: >-
  Signs in to OAuth providers (Google, Microsoft, Tailscale and others) and
  keeps access tokens fresh for other workers. Read it when a worker such as
  email or tailscale says that a token is missing or a sign-in has ended, or
  when you write a worker that needs an access token.
---

# oauth

The oauth worker holds the sign-ins of this iii installation. Workers ask
`auth::get_token` for a short-lived access token; the worker renews it when it
is about to end. Its settings say which providers and tokens there are, and
which workers may read each token. A person signs in with a browser, or a
provider gives the app a token without one (client credentials).

An agent gets no token and can't sign anybody in or out: the worker refuses
every call that an agent's chat makes. Tell the person what to do instead.

## When to Use

- `email`, `tailscale` or another worker fails with `NEEDS_SIGN_IN`: ask the
  person to run `iii call oauth::sign_in::start token=<name>` and to open the
  address it answers.
- A worker fails with `TOKEN_FORBIDDEN`: it isn't among the token's `readers`.
  Only the person changes that list, in the settings of `oauth`.
- A worker fails with `PROVIDER_UNREACHABLE`: the provider doesn't answer. The
  sign-in is kept, so nobody has to sign in again.
- `SETTINGS_INVALID`: something in the settings of `oauth` doesn't hold.
  `iii call oauth::tokens::list` says what.
- `APP_SECRET_MISSING`: the provider's `client_secret` isn't in `secrets`, or
  `oauth` isn't its consumer.
- You write a worker that calls a service with OAuth, and it should hold no
  key of its own.

## Boundaries

- Never ask a person to paste a token, a client secret or the address of a
  sign-in into the chat.
- Never work around a refusal with `fp`, a queue, a schedule or code of your
  own: those callers are refused as well.
- For keys that aren't OAuth, use the `secrets` worker. MCP servers sign in
  through `mcp-client`.
- `oauth` doesn't know who the person is, and doesn't issue tokens to others.

## Observing events

Observe `oauth::on-changed` when a worker keeps something open with a token, and
should connect again after a new sign-in or stop after a removal, without
asking all the time. It is called with the token's name after a sign-in, after
a sign-in has ended, and after a removal. A renewal calls nothing:
`auth::get_token` renews a token before it ends, so ask it before each use.
