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
max_download_bytes: 10485760      # slack::files::download size limit (10 MiB; at most 32 MiB)
```

### Acting as a person

Every typed function takes `use_user_token` (default `false`) and `workspace`
(see below). With `use_user_token: true` the call is sent with the user token, so
Slack sees the person who authorized it, not the bot: a message is posted under
their name, a list shows the conversations they are in. `use_user_token` itself
is never sent to Slack. Slack's own `as_user` parameter (on `chat.postMessage`,
`chat.update`, `chat.delete` and the like) is a method parameter and passes
through unchanged. `slack::call` chooses the token with its `as_user` field,
since its Slack parameters sit in `params`. `slack::search::messages` always
uses the user token and takes no `use_user_token`, only `workspace`.

For people who use Slack through agents as themselves, the worker can run on a
user token alone: leave `bot_token` empty and every call uses the user token.
The bridge acts as the bot, so without a bot token: the HTTP routes and Socket
Mode are not started (the worker logs why at boot and on every reload, and
`slack::config-status` reports it as `bridge_disabled_reason`); the session,
harness and approval observers still receive events but return at once, with
one debug line each; and `slack::notify` fails with a "no bot token configured"
error.

### Several workspaces

One worker can serve more than one Slack workspace. The top-level tokens stay
the default workspace, so an existing configuration is unchanged; `workspaces`
adds named ones, each with a `bot_token`, a `user_token` or both, and optionally
its own `api_base_url` (else the top-level one):

```yaml
bot_token: "${SLACK_BOT_TOKEN}"     # the default workspace
workspaces:
  partner:                          # ^[a-z0-9][a-z0-9_-]{0,63}$
    user_token: secret://PARTNER_SLACK_USER_TOKEN
  gov:
    bot_token: secret://GOV_SLACK_BOT_TOKEN
    api_base_url: https://slack-gov.com/api
```

Every Web API function (the typed ones, `slack::call`,
`slack::search::messages`, `slack::auth::test`, `slack::files::upload`,
`slack::files::download`) takes an optional `workspace`; `slack::notify` and
`slack::config-status` do not; absent, or `default`, means the default
workspace, and the argument is never sent to Slack. An unknown name fails with
the list of configured ones. To make one of the entries the default instead of
the top-level tokens, set `default_workspace: <name>` and leave the top-level
`bot_token` and `user_token` empty; `SLACK_BOT_TOKEN` and `SLACK_USER_TOKEN` in
the worker's environment are then not used for the top level. The bridge serves
the default workspace only, but a bridge turn can call functions for any
workspace (see "What a bridge turn can reach" below). `slack::config-status`
lists every workspace with the tokens it has and the identity of each.

### Tokens from the secrets worker

Every token field (`bot_token`, `user_token`, `app_token`, `signing_secret`,
and the tokens of each entry in `workspaces`) also accepts a reference the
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

**What a bridge turn can reach:** the turn may call every function
`functions_allow` matches, by default `slack::*`, with any arguments. With a
`user_token` or extra `workspaces` configured, anyone who can mention the bot
can have the turn act with the user token or in another workspace, for example
to read the person's DMs. Narrowing `functions_allow` to fewer function ids
does NOT prevent this: every typed function accepts `use_user_token` and
`workspace`, and the credentials are the instance's, not the function's. To
isolate the bridge, run it from a separate instance of this worker on its own
engine or namespace (two `slack` workers on one namespace register the same
`slack::*` function ids, so a turn's call could reach the other one), with its
own `III_CONFIG_NAME`, whose configuration has only a bot token: no
`user_token`, no `workspaces`, and no `SLACK_USER_TOKEN` in its environment
(the env fallback would fill the blank `user_token`).

## Functions

Messaging — `slack::chat::post-message` · `update` · `delete` · `post-ephemeral`
· `schedule-message` · `get-permalink`

Conversations — `slack::conversations::list` · `info` · `history` · `replies` ·
`create` · `invite` · `join` · `members` · `open` · `set-topic` · `set-purpose` ·
`archive`

Reactions — `slack::reactions::add` · `remove` · `get`

Files — `slack::files::upload` (reserve URL → upload bytes → finalize) · `info` ·
`list` · `download`

Users — `slack::users::list` · `conversations` · `info` · `lookup-by-email` ·
`profile-get`

`slack::users::conversations` lists the conversations a user is in (Slack's
`users.conversations`): the token's own user by default. Slack lists only
public channels unless `types` says otherwise, so to get the channels, DMs and
group DMs of the person who authorized the user token, call it with
`use_user_token: true` and `types: "public_channel,private_channel,im,mpim"`.

`slack::files::download { file, workspace?, use_user_token?, max_bytes? }` returns
`{ name, mimetype, size, content_base64 }`. It reads the file's
`url_private_download` from `files.info` and fetches it with the token, which is
sent only to Slack's file host for the API root in use: `files.slack.com`, over
https, for `slack.com` (a loopback stand-in's own origin in tests). GovSlack's
file host is not documented, so downloads in a `slack-gov.com` workspace are
refused rather than sending the token to a guessed host. A file whose URL points
elsewhere (a remote file can point anywhere) is refused. Redirects are followed
by hand: within that origin with the token; to another https host of Slack's
(`slack.com`, `*.slack.com`, `*.slack-edge.com`) without the `Authorization`
header or any other credential, and the rest of the chain then stays without
it; anywhere else, or over http, not at all. Slack is reported to answer
downloads with a 302 to `files-origin.slack.com`, which this follows, while the
token never leaves the origin it was meant for. The redirect limit (5) and the
size limit hold across the whole chain. A file above `max_bytes` (default and ceiling:
the `max_download_bytes` setting, 10 MiB) is refused without reading past the
limit. `max_download_bytes` itself may be at most 32 MiB: the content comes back
base64-encoded (a third larger) in one engine message, which the SDK caps at
64 MiB. When Slack answers with its HTML sign-in page instead of the file (an
expired or revoked token, or one without `files:read`), the download fails with
that reason rather than returning the page; a real HTML file is returned. For an
uploaded file (`mode: hosted`, or no mode given), when `files.info` states its
`size` the body must be exactly that many bytes, whatever its type, or the
download fails ("the download is not the file", with both lengths). It is a
heuristic: it refuses a sign-in page served at the file's own path unless that
page happens to have the file's exact length. It is skipped without a stated
size, and for Slack's own kinds (snippets, posts, canvases), which may download
in another form than `size` counts; the byte cap still applies to them.

Views — `slack::views::open` · `publish` · `update` · `push`

Pins / bookmarks — `slack::pins::add` · `list` · `slack::bookmarks::add`

Search — `slack::search::messages` (requires `user_token`)

Assistant — `slack::assistant::set-status` · `set-title` · `set-suggested-prompts`

Admin — `slack::auth::test` (bot identity, or the user's with `use_user_token`) ·
`slack::config-status`

Escape hatch — `slack::call { method, params, as_user?, workspace? }` calls any Slack Web API
method by name, so every method is reachable even before it has a typed wrapper;
its `as_user` sends the user token.

Bridge — `slack::notify { session_id, text|blocks }` reaches the Slack thread
bound to a session out-of-band (e.g. a scheduled reminder). `slack::events` and
`slack::interactions` are the HMAC-verified HTTP ingress endpoints; the
`slack::on-*` functions are observer targets that stream harness output and post
approvals.

The worker provides no observable event functions of its own.

## Attention channel

The worker is a channel for the control plane's "needs you" (an approval or a
question that waits for the person). It registers `slack::attention::deliver`
and `slack::attention::withdraw` (callable only by the control plane), with the
channel manifest (`slack`, "Slack", pairing by DM) in the first one's metadata.

- **Pairing.** The person asks the control plane for a code (`iii-XXXX-XXXX`) and
  sends it to the bot in a DM. A message that carries a code is never a harness
  turn: the worker calls `control-plane::channels::pair` with the sender Slack
  proved, `"<team_id>:<user_id>"`, and a label (`@<display name>`), and answers
  in the DM with the machine's name, or says the code did not work and where to
  get another.
- **Delivery.** `deliver` opens a DM with the paired person (`conversations.open`)
  and posts the item with Block Kit buttons whose value is the item's opaque
  `item_ref`. The message shows only what the control plane's item carries: the
  machine, the project (or "Other work"), the kind's label, the function id of
  an approval, and the question's text and options when the channel is set to
  answer. A question's options are buttons; free text is a reply in the message's
  thread.
- **Answers.** A click or a thread reply goes to `control-plane::channels::reply`
  with the sender of the signed payload (HMAC or Socket Mode) and `verified: true`.
  When it is refused, the person gets a short note that names nothing of the item.
- **Withdrawal.** `withdraw` edits the message to "Approved in the Console.",
  "Answered in Slack.", and so on, and takes the buttons away.
- **Session threads.** Once a person is paired, the approval buttons in the
  threads of harness sessions accept only that person (the sender of the last
  accepted pairing, refreshed by every `deliver`); unpaired, they accept anyone,
  as before. Unpairing in the Console does not reach the worker, so the buttons
  stay tied to the last paired person until a new pairing. An approval resolved
  somewhere else also loses its buttons in the thread.
- **Status, link and more kinds.** `slack::attention::status` answers
  `{ready, account}` (the workspace name); `slack::origin::link {ref}` answers the
  `url` of the thread or conversation that started a session (no url for an
  unknown ref; it never leaves the machine). Both are declared in the manifest as
  `status` and `link`. `terminal_wait` and `test` items are drawn without buttons.
  A question at the default `notify` level arrives with no text and no buttons
  ("... asks you something. Answer it on <machine> or in iii cloud."); a reply to
  it is told how to turn answers on. A message ends "Approved by you", "You
  answered <answer>" or "Answered on <where>". Every refusal of someone else reads
  "Only the owner of this machine can answer. Nothing was approved."
- **Where sessions come from.** The `harness::send` that opens a session for a
  thread carries `iii.started_from=slack` and `iii.started_from.ref`, the first
  16 bytes of the SHA-256 of the thread key as 32 hex characters.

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
`use_user_token` and `workspace`, which choose the token and are not passed
through. Each returns the full Slack response payload.

## Local development

```bash
cargo run -- --url ws://127.0.0.1:49134 --config ./config.collect.yaml
cargo test
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```
