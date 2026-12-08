# slack

Slack as an iii worker. Two surfaces in one worker:

1. **Slack Web API** as `slack::*` functions — agent-callable and
   console-callable, so anything you can do through the Slack API you can do
   through this worker. Needs a bot token or a user token; plain outbound
   HTTPS, no ingress.
2. **Harness bridge** — @mention the bot in Slack and it runs a `harness::send`
   turn, streaming the reply back into the thread using Slack's native streaming
   (`chat.startStream`/`appendStream`/`stopStream`), with inline Block Kit
   approvals. The bridge is additive: it activates only when a bot token and a
   public engine URL + signing secret (or an app token) are configured and the
   harness stack is connected.

## Install

```bash
# API surface only:
iii call compose::add worker=slack
# For the bridge, also install the harness stack and console:
iii call compose::add worker=harness worker=ade
```

## Configure

Set a bot token, a user token, or both in the console
**Configuration → Workers → slack**, export `SLACK_BOT_TOKEN` and/or
`SLACK_USER_TOKEN` (and optionally `SLACK_APP_TOKEN`, `SLACK_SIGNING_SECRET`) in
the worker's environment, or seed them from a config file:

```yaml
bot_token: "${SLACK_BOT_TOKEN}"   # xoxb-; required unless user_token is set
user_token: "${SLACK_USER_TOKEN}" # xoxp-; required unless bot_token is set
timeout_ms: 10000
```

### Acting as a person

Every typed function takes `use_user_token` (default `false`). With
`use_user_token: true` the call is sent with the user token, so Slack sees the
person who authorized it, not the bot: a message is posted under their name, a
list shows the conversations they are in. `use_user_token` itself is never sent
to Slack. Slack's own `as_user` parameter (on `chat.postMessage`, `chat.update`,
`chat.delete` and the like) is a method parameter and passes through unchanged.
`slack::call` chooses the token with its `as_user` field, since its Slack
parameters sit in `params`. `slack::search::messages` always uses the user
token.

For people who use Slack through agents as themselves, the worker can run on a
user token alone: leave `bot_token` empty and every call uses the user token.
The bridge acts as the bot, so without a bot token: the HTTP routes and Socket
Mode are not started (the worker logs why at boot and on every reload, and
`slack::config-status` reports it as `bridge_disabled_reason`); the session,
harness and approval observers still receive events but return at once, with
one debug line each; and `slack::notify` fails with a "no bot token configured"
error.

### Tokens from the secrets worker

Every token field (`bot_token`, `user_token`, `app_token`, `signing_secret`)
also accepts a reference the
[`secrets`](https://github.com/iii-hq/workers/tree/main/secrets) worker resolves:
`secret://NAME` (a value in its encrypted vault) or `env://NAME` (an environment
variable it reads, such as one in the project's `.env`). The configuration then
holds only the reference:

```yaml
bot_token: secret://SLACK_BOT_TOKEN
user_token: env://SLACK_USER_TOKEN
```

References need iii's `secrets` worker on the engine (literal tokens do not),
and the secret's `consumers` must list `slack`. The reference is resolved
through `secrets::resolve` each time the token is used (each Slack call, each
signature check, each Socket Mode connect), cached for up to five minutes, and
re-read at once when `secrets::on-changed` names it, so a rotated token is used
on the next call without a restart (a call whose lookup was already under way
when the change arrived still uses the value it fetched; it is not kept). An
open Socket Mode connection stays on the app token it was opened with until it
reconnects. While the secrets worker is unreachable, the last resolved value is
served for up to 30 minutes after it was last resolved (`signing_secret` not
beyond the five minutes: it fails closed), then calls fail. Any other error (the
secret missing, `slack` not a consumer, a vault or lookup failure) drops the
cached value at once. A reference that does not resolve fails the call with the
reason (reference missing, `slack` not a consumer, secrets worker not running)
and never falls back to another token; `slack::config-status` lists each one
under `secret_errors`. Other `scheme://` values are refused without echoing
them, and no token is ever logged or returned.

### Another Slack API root

`api_base_url` (default `https://slack.com/api`) is the root every Web API call
goes to. Set it to `https://slack-gov.com/api` for GovSlack. Nothing else is
accepted, at boot or on reload: tokens may come from the secrets worker, so
whoever can write the configuration must not be able to send a resolved token to
another host, a local service included. A loopback `http://127.0.0.1:<port>/api`
stand-in for tests is accepted only when the worker's process has
`SLACK_ALLOW_LOOPBACK_API=1` in its environment.

Identity (workspace, team id, bot user) is **not** configured — it is discovered
at boot via `auth.test` and reported by `slack::config-status`. All fields
hot-reload through the `configuration` worker; no restart.

Run `slack::config-status` to verify the tokens: it lists which token fields
are set (never their values) and the `auth.test` identity of the bot token and
of the user token.

### Enable the bridge

```yaml
signing_secret: "${SLACK_SIGNING_SECRET}"      # required for the bridge
public_base_url: "https://your-engine.example" # Slack posts events here
require_mention: true        # channels fire only on @bot mention (DMs always)
backfill_thread: true        # pull prior thread replies into the session on first mention
default_model: null          # optional; else the first model from router::models::list
functions_allow: ["slack::*"]
```

Point the Slack app's **Event Subscriptions** request URL at
`{public_base_url}/slack/events` and the **Interactivity** request URL at
`{public_base_url}/slack/interactions`. Subscribe to `app_mention`, `message.im`,
`message.channels`, and `assistant_thread_started`. Every inbound request is
HMAC-verified against `signing_secret`.

**When the bot acts:** in channels the bot acts only when explicitly @mentioned;
untagged messages are captured as thread context and folded into the next
mention. DMs always run a turn. Sessions are keyed per thread.

## Functions

Messaging — `slack::chat::post-message` · `update` · `delete` · `post-ephemeral`
· `schedule-message` · `get-permalink`

Conversations — `slack::conversations::list` · `info` · `history` · `replies` ·
`create` · `invite` · `join` · `members` · `open` · `set-topic` · `set-purpose` ·
`archive`

Reactions — `slack::reactions::add` · `remove` · `get`

Files — `slack::files::upload` (reserve URL → upload bytes → finalize) · `info` ·
`list`

Users — `slack::users::list` · `info` · `lookup-by-email` · `profile-get`

Views — `slack::views::open` · `publish` · `update` · `push`

Pins / bookmarks — `slack::pins::add` · `list` · `slack::bookmarks::add`

Search — `slack::search::messages` (requires `user_token`)

Assistant — `slack::assistant::set-status` · `set-title` · `set-suggested-prompts`

Admin — `slack::auth::test` (bot identity, or the user's with `use_user_token`) ·
`slack::config-status`

Escape hatch — `slack::call { method, params, as_user? }` calls any Slack Web API
method by name, so every method is reachable even before it has a typed wrapper;
its `as_user` sends the user token.

Bridge — `slack::notify { session_id, text|blocks }` reaches the Slack thread
bound to a session out-of-band (e.g. a scheduled reminder). `slack::events` and
`slack::interactions` are the HMAC-verified HTTP ingress endpoints; the
`slack::on-*` functions are observer targets that stream harness output and post
approvals.

The worker provides no observable event functions of its own.

## Observers

The bridge observes other workers' functions; each observer stays `pending`
until that worker registers the function.

| Observed function | Args / filters | Target | Target receives |
|---|---|---|---|
| `http::on-request` | args `{ method: "POST", path: "/slack/events" }` | `slack::events` | the HTTP request; streams the response |
| `http::on-request` | args `{ method: "POST", path: "/slack/interactions" }` | `slack::interactions` | the HTTP request; streams the response |
| `session::on-message-added` | filters `{ "input.message.role": { "$in": ["assistant"] } }` | `slack::on-message-added` | `MessageAddedEvent` (envelope `output`, `capture: [output]`) |
| `session::on-message-updated` | filters as above | `slack::on-message-updated` | `MessageUpdatedEvent` (envelope `output`, `capture: [output]`) |
| `harness::on-turn-completed` | none | `slack::on-turn-completed` | `TurnCompletedEvent` (envelope `output`, `capture: [output]`) |
| `approval::on-pending-created` | none | `slack::on-pending-created` | `PendingApprovalRecord` (envelope `output`, `capture: [output]`) |
| `approval::on-pending-resolved` | none | `slack::on-pending-resolved` | `PendingResolvedEvent` (envelope `output`, `capture: [output]`) |
| `secrets::on-changed` | none | `slack::on-secret-change` | the secret change event; evicts the cached value of a `secret://` or `env://` token (envelope `output`, `capture: [output]`) |
| `configuration::on-updated` | filters `{ "input.id": { "$eq": "<config id>" }, "input.event_type": { "$eq": "configuration:updated" } }` | `slack::on-config-change` | the configuration event (envelope `output`, `capture: [output]`) |

The session, harness and approval observers exist from boot, so an
approval-gate that connects later is observed with no extra step; each
`approval::on-pending-created` event posts an inline approval into the
session's thread. The two route observers exist while the HTTP bridge is
enabled; a config reload that disables it disposes them. The route observer is, in code:

```rust
iii.observe(
    Source::function("http::on-request")
        .args(json!({ "method": "POST", "path": "/slack/events" })),
    "slack::events",
);
```

Typed functions accept the well-known parameters explicitly and pass any
additional Slack parameters through (Slack's own `as_user` included), plus
`use_user_token`, which chooses the token and is not passed through. Each returns the full Slack response payload.

## Local development

```bash
cargo run -- --url ws://127.0.0.1:49134 --config ./config.collect.yaml
cargo test
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```
