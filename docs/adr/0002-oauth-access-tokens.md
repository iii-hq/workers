# ADR 0002: `oauth`: who gets an access token, and how

## Status
Proposed with the `oauth` worker. Accepted when it is merged.

## Context
`email` and `tailscale` already ask `auth::get_token` for a token and expect the
token itself in the answer. Credentials don't go into function results
otherwise, so this is an exception with limits of its own.

## Decisions

| Question | Decision | Limits |
|---|---|---|
| Whom does `auth::get_token` answer? | A worker in `oauth`'s own namespace, by the name it gives itself, when that token's `readers` in the settings name it. | Only for short-lived access tokens. The list keeps honest workers apart and stops no dishonest one. |
| May a function's result hold a credential? | `auth::get_token`'s may hold the access token. | Only the access token, only for a worker that token's `readers` name, and never for a call an agent makes. The renewal token and the app's secret never leave the worker. The function can't be observed, and `oauth` keeps payloads out of its traces. |
| And an ID token? | `auth::get_id_token` may answer one, for a token with `openid` among its scopes. | The same readers and refusals. Alone it doesn't show who sends it: `auth::sign_in_for` ties it to a key of the worker that asks. A token for `identity-…` has a client id of its own. |

## Consequences
- `email` and `tailscale` work with `oauth` unchanged.
