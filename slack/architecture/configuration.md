# slack — configuration

All fields hot-reload through the `configuration` worker and render as a form in
the console (Configuration → Workers → slack). The schema is registered at boot;
nothing is committed as a static `config.yaml` (defaults live in
`WorkerConfig::default()` and appear as the schema `example`).

| Field | Description |
|---|---|
| `bot_token` | Slack bot token (`xoxb-`). Required unless `user_token` is set; the bridge needs it. Env-expandable: `"${SLACK_BOT_TOKEN}"`, or `secret://NAME` / `env://NAME`. |
| `user_token` | Slack user token (`xoxp-`). Required unless `bot_token` is set. Used by `slack::search::messages`, by calls with `use_user_token: true` (`as_user` on `slack::call`), and by every call when there is no bot token. Accepts `secret://NAME` / `env://NAME`. |
| `observe_as_person` | Lets observers of `slack::on-message` read with the `user_token` what the bot cannot. Default `false`; needless without a `bot_token`. |
| `app_token` | Optional app-level token (`xapp-`); turns on Socket Mode. Accepts `secret://NAME` / `env://NAME`. |
| `signing_secret` | Required to enable the inbound bridge (HMAC verify). Accepts `secret://NAME` / `env://NAME`. |
| `api_base_url` | Slack Web API root: `https://slack.com/api` (default) or `https://slack-gov.com/api`; `http://` on a loopback host only when the process sets `SLACK_ALLOW_LOOPBACK_API=1` (a local stand-in for tests; no configuration value can allow it). Takes `${VAR}` templates; the result is checked. Anything else is refused at boot and on reload, so a resolved token cannot be sent to another host. |
| `public_base_url` | Public iii engine root; Slack posts to `{public_base_url}/slack/events`. Required for the bridge. |
| `workspaces` | Optional map `{ <name>: { bot_token?, user_token?, observe_as_person?, api_base_url? } }` of more workspaces; names `^[a-z0-9][a-z0-9_-]{0,63}$`; each needs at least one token; tokens accept `secret://NAME` and `${VAR}` templates (expanded against the worker's environment like the top-level fields); `api_base_url` defaults to the top-level one. |
| `default_workspace` | Optional name of a `workspaces` entry to use as the default instead of the top-level tokens, which must then be empty; `SLACK_BOT_TOKEN` and `SLACK_USER_TOKEN` are then not used for the top level. |
| `default_channel` | Optional default channel id for proactive sends. |
| `allowed_channels` | Optional allowlist of channel ids the bridge responds in (empty = all). |
| `allowed_teams` | Optional allowlist of team ids accepted (empty = all). |
| `internal_only` | Answer only full members of the bot's own workspace, in conversations no other organization is in; guests and outside people get a short refusal only they see, and their approval clicks do nothing. Read from Slack on every message (`users.info`, `conversations.info`), so it follows people and channels as they change. What cannot be read is refused: the app needs `users:read` and `channels:read`, `groups:read`, `im:read`, `mpim:read`. Default false. |
| `require_mention` | Channels fire a turn only on `@bot` mention. DMs always run a turn. Default true. |
| `backfill_thread` | Pull prior thread replies into the session on first mention. Default true. |
| `backfill_max_messages` | Cap on backfilled/pending context messages. Default 50. |
| `default_model` | Optional `{provider,id}`, validated against `router::models::list`. Provider-agnostic. |
| `system_prompt` | Optional system prompt appended to every harness send. |
| `functions_allow` | Globs for `harness::send` `options.functions.allow`. Default `["slack::*"]`. It limits function ids only, not credentials or arguments: with a `user_token` or `workspaces` configured, an allowed typed function still takes `use_user_token` and `workspace`. Run the bridge from an instance on its own engine or namespace (one namespace has one owner per `slack::*` id), with only a bot token and no `SLACK_USER_TOKEN` in its environment, to isolate it. |
| `timeout_ms` | Slack Web API and engine RPC timeout (ms). Default 10000. Also bounds each request of a file download. |
| `max_download_bytes` | Largest file `slack::files::download` returns (bytes). Default 10485760 (10 MiB), at most 33554432 (32 MiB): the content returns base64-encoded in one engine message, which the SDK caps at 64 MiB. A call's `max_bytes` may lower it, never raise it. |

## Identity is discovered, not configured

The workspace, team id, bot user id, and org (enterprise) id are resolved at boot
via `auth.test` and reported by `slack::config-status`. Channel ids are per-call
parameters / arrive in events; channel names are never stored (resolve via
`conversations.list`/`info`).

## Secrets

Config reads expand `${VAR}` against the live engine environment (falling back
to a raw read expanded against the worker's own process environment when the
engine lacks the variable), and blank credential fields (`bot_token`,
`user_token`, `app_token`, `signing_secret`) fall back to `SLACK_BOT_TOKEN`,
`SLACK_USER_TOKEN`, `SLACK_APP_TOKEN`, and `SLACK_SIGNING_SECRET` in the
worker's process environment. Explicit non-empty values in configuration always
take precedence. Token values are never logged, including on rotation.

A token field may instead hold `secret://NAME` or `env://NAME` (`src/secrets.rs`,
modelled on `crates/judge-provider/src/secrets.rs` and `database/src/secrets.rs`). It counts as set for validation and is
resolved through `secrets::resolve` when used: each Web API call, each signature
check, each Socket Mode connect. Resolved values are cached by reference (5 min; failures
10 s). During a secrets-worker outage the last good value is served for at most
`STALE_LIMIT` (30 min) after its last successful resolution, which an outage
never renews; `signing_secret` fails closed once its 5-minute TTL has passed
without a successful refresh. Values are evicted by `slack::on-secret-change`
when `secrets::on-changed` names them (its `ref`, else `name` as a vault secret;
a fetch in flight during the eviction does not store what it read), redacted in `Debug` and wiped on drop. A
failed reference is an error naming the field and the reference, never a value, and
never falls back to another token; a malformed reference (or one whose name
looks like a pasted token) is not echoed. The secret must list `slack` among its
consumers.

## Which token a call sends

A typed function or `slack::call` sends the bot token, or the user token when it
is called with `use_user_token: true` (on `slack::call`: `as_user: true`) or no
bot token is configured
(`clients::slack::choose`). The bridge's own calls always send the bot token.
`validate()` (boot and every reload) requires at least one of the two.

## Workspaces

`src/workspaces.rs` resolves a call's `workspace` argument to a `Workspace` view
(tokens + API root). Absent or `default` is the default workspace: the
`default_workspace` entry when set, else the top-level tokens (so a
top-level-only configuration behaves exactly as before). An unknown name is an
error listing the configured names. `validate()` checks names, that every entry
has a token, that `default_workspace` names an entry and is not combined with
top-level tokens, and that an entry named `default` is the default. The bridge
and `has_bot()` follow the default workspace; `app_token` and `signing_secret`
stay top-level and belong to the default workspace's Slack app.

## Bridge enablement and reload

`bridge_enabled()` is true only when a bot token is set and either `app_token`
or both `signing_secret` and `public_base_url` are set. A transport configured
without a bot token is reported by `bridge_blocked()`: logged on boot and reload,
and returned by `slack::config-status` as `bridge_disabled_reason`. Toggling `public_base_url` observes `http::on-request` for the HTTP
routes, or disposes those observers, on reload (`ingress::apply`); all other
fields are read from the live snapshot per call. `ingress::apply` holds a lock
while it refreshes the identity with `auth.test` and then reconciles the
transports from the configuration as it is at that point, so an apply that
started before a reload can neither undo its transports nor store an older
identity over a newer one. A failed `auth.test` keeps the cached identity only
while it is the same bot's (same default workspace, API root and configured bot
token); otherwise the old bot's identity is cleared rather than used for the new
workspace's events. The Socket Mode connection is reconciled by identity,
not by an on/off flag: the default workspace's name, a fingerprint of the
configured `app_token` (the literal or its reference, never logged) and the
default workspace's API root (`ingress::SocketIdentity`). An unchanged identity
keeps the connection; a changed one (the default workspace moved, the app token
or API root changed) closes the old connection at once, with a close frame, and
opens the new one, so the bridge never receives one workspace's events while
its outbound calls go to another. Two limits: the fingerprint is of the
configured value, so an `app_token` given as `secret://NAME` whose secret is
rotated to another app's token keeps the open connection until Slack drops it
(the next connect uses the new value); and an event already being dispatched
when the default moves finishes under the new configuration. Without a bot token the bridge observers
return at once and drop the session's stream state, without calling Slack.
