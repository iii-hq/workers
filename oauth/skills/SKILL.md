---
name: oauth
description: >-
  Signs in to OAuth providers (Google, Microsoft, Tailscale and others) and
  keeps access tokens fresh for other workers. Read it when a worker such as
  email or tailscale says that a token is missing or a sign-in has ended, or
  when you write a worker that needs an access token.
---

# oauth

An agent gets no token and can't sign anybody in or out: the worker refuses
every call that an agent's chat makes. So you never fix a sign-in yourself. You
tell the person what to do, in the words of the error.

## When to Use

- Another worker fails because a token is missing or a sign-in has ended. Give
  the person the whole command, `iii call oauth::sign_in::start token=<name>`,
  and say that they open the address it answers in their own browser.
- A worker isn't among a token's `readers`. That list is the person's: say which
  worker asks and what for, and let them decide.
- You write a worker that calls a service with OAuth, and it should hold no key
  of its own.

## Boundaries

- Never ask a person to paste a token, a client secret or the address of a
  sign-in into the chat.
- Never work around a refusal with `fp`, a queue, a schedule or code of your
  own: those callers are refused as well.
- For keys that aren't OAuth, use the `secrets` worker. MCP servers sign in
  through `mcp-client`.

## Observing events

Only a worker that keeps a connection open with a token needs
`oauth::on-changed`. Every other one asks `auth::get_token` before each use.
