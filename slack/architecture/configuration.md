# slack — configuration

All fields hot-reload through the `configuration` worker and render as a form in
the console (Configuration → Workers → slack). The schema is registered at boot;
nothing is committed as a static `config.yaml` (defaults live in
`WorkerConfig::default()` and appear as the schema `example`).

| Field | Description |
|---|---|
| `bot_token` | **Required.** Slack bot token (`xoxb-`). Env-expandable: `"${SLACK_BOT_TOKEN}"`, or `secret://NAME` / `env://NAME`. |
| `user_token` | Optional user token (`xoxp-`); required only by `slack::search::messages`. Accepts `secret://NAME` / `env://NAME`. |
| `app_token` | Optional app-level token (`xapp-`); turns on Socket Mode. Accepts `secret://NAME` / `env://NAME`. |
| `signing_secret` | Required to enable the inbound bridge (HMAC verify). Accepts `secret://NAME` / `env://NAME`. |
| `api_base_url` | Slack Web API root: `https://slack.com/api` (default) or `https://slack-gov.com/api`; `http://` on a loopback host only when the process sets `SLACK_ALLOW_LOOPBACK_API=1` (a local stand-in for tests; no configuration value can allow it). Takes `${VAR}` templates; the result is checked. Anything else is refused at boot and on reload, so a resolved token cannot be sent to another host. |
| `public_base_url` | Public iii engine root; Slack posts to `{public_base_url}/slack/events`. Required for the bridge. |
| `default_channel` | Optional default channel id for proactive sends. |
| `allowed_channels` | Optional allowlist of channel ids the bridge responds in (empty = all). |
| `allowed_teams` | Optional allowlist of team ids accepted (empty = all). |
| `require_mention` | Channels fire a turn only on `@bot` mention. DMs always run a turn. Default true. |
| `backfill_thread` | Pull prior thread replies into the session on first mention. Default true. |
| `backfill_max_messages` | Cap on backfilled/pending context messages. Default 50. |
| `default_model` | Optional `{provider,id}`, validated against `router::models::list`. Provider-agnostic. |
| `system_prompt` | Optional system prompt appended to every harness send. |
| `functions_allow` | Globs for `harness::send` `options.functions.allow`. Default `["slack::*"]`. |
| `timeout_ms` | Slack Web API and engine RPC timeout (ms). Default 10000. |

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

## Bridge enablement and reload

`bridge_enabled()` is true only when both `signing_secret` and `public_base_url`
are set. Toggling `public_base_url` observes `http::on-request` for the HTTP
routes, or disposes those observers, on reload (`ingress::apply`); all other
fields are read from the live snapshot per call.
