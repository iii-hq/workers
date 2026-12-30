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
bridge_users: []             # Slack user ids besides the person that may use the bridge; ["*"] = all
backfill_thread: true        # pull prior thread replies into the session on first mention
default_model: null          # optional; else the first model from router::models::list
functions_allow: ["slack::*"]
internal_only: false         # true: no guests, no shared channels (see below)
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

**Who can start one:** everybody who can write to the bot, guests and people of
other organizations in shared channels included. Set `internal_only: true` to
answer only full members of the workspace, outside shared channels. Do it before
you allow more than `slack::*`. A member can still bring outside text into a
turn, for example by asking about a page or a pull request.

**Files:** a picture sent with a message goes to the model as a picture, and a
small text file or a PDF as text (a PDF needs the `pdf` worker; of a scanned one
the model sees the first page). A picture over 1 MB or in a format models do
not take, such as a phone's HEIC, goes as Slack's preview of it. Of any other
file, and of those said earlier in the thread, the model gets the name and the
id, and opens it with `slack::files::read`.

**Examples to start from:** Slack shows up to four prompts at the top of the
bot's DM; a click sends one as the person's message. They are in the app's own
manifest, not in this worker:

```json
"features": { "agent_view": {
  "agent_description": "Calls your iii functions",
  "suggested_prompts": [{ "title": "What can you do?", "message": "What can you do here?" }]
} }
```

**Who uses it:** when a turn ends, its tokens and cost (sub-agents included) are
added to the person whose message started it. `slack::usage
{ days? }` returns them per person, the most expensive first. Whoever may have
the bot call it sees everybody's.

**Approving a call:** with the `approval-gate` worker connected, a call it holds
is a card in the thread: what the call does and to what, in one line that
approval-gate writes from the arguments ("Delete shop/dist, with everything in
it"), the function, and **Approve**, **Reject** and **Always in this thread**
(that function, in that session; not offered for one the person is asked about
every time). The arguments are under the line when it does not tell all of the
call. The card keeps the call and says who decided; only a decision approval-gate
took is said to be one. A sub-agent's call is asked for in the thread of the
session it works for. Who decides is whoever the channel posts to (see
[Where it posts](#attention-channel)), and everybody who may start a turn while it
posts nowhere, so use `internal_only` with it. Everybody in the conversation reads
the card: approval-gate masks the fields it knows to be secret, not a password
written inside a command. What is held is approval-gate's configuration, not this
worker's.

**Stopping a turn:** a message that is only `stop`, `cancel`, `para`, `pare` or
`cancela` stops the turn that runs in its thread, in a channel without a mention
too, from whoever may talk to the agent. Written to the bot outside a thread, it stops what the person has running in
that conversation. While a turn runs, the thread shows
the step it is at and, past a minute, for how long.

## Functions

Messaging — `slack::chat::post-message` · `update` · `delete` · `post-ephemeral`
· `schedule-message` · `get-permalink`

Conversations — `slack::conversations::list` · `info` · `history` · `replies` ·
`create` · `invite` · `join` · `members` · `open` · `set-topic` · `set-purpose` ·
`archive`

Reactions — `slack::reactions::add` · `remove` · `get`

Files — `slack::files::upload` (reserve URL → upload bytes → finalize) · `info` ·
`list` · `download` · `read`

Users — `slack::users::list` · `conversations` · `info` · `lookup-by-email` ·
`profile-get`

`slack::users::conversations` lists the conversations a user is in (Slack's
`users.conversations`): the token's own user by default. Slack lists only
public channels unless `types` says otherwise, so to get the channels, DMs and
group DMs of the person who authorized the user token, call it with
`use_user_token: true` and `types: "public_channel,private_channel,im,mpim"`.

`slack::files::read { file, workspace?, offset? }` returns `{ content }`, blocks a
model can use: the text of a text file or a PDF, 60 KB at a time (`offset` goes
on), or a picture of at most 95 KB, else Slack's largest preview that fits.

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

Usage — `slack::usage { days? }` (see "Who uses it" above)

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
channel manifest (`slack`, "Slack", pairing `config`) in the first one's metadata.

- **Where it posts.** The app being installed is enough: no code. The worker
  calls `control-plane::channels::pair` with `{channel: "slack", sender: {id:
  <channel id>, label}}`, where the channel is the configured `default_channel`
  (label `#name`), else the DM of the person who installed the app (the owner of
  the configured `user_token`; label `@name`). It says so at start and whenever
  `default_channel`, `bot_token` or `user_token` change, trying again while the
  control plane is not up yet, and confirms in that channel, naming the machine,
  the first time a target is said. With a bot token alone nobody is known as the
  installer: the first person who writes to the bot in a DM makes that DM the
  place it posts to.
- **Another place.** Once it posts somewhere, only the person changes it, in the
  Console. `start` in another DM, or a setting that now names another channel,
  asks them; the DM hears "The owner of this machine has to accept this chat
  first." When the person accepts it, or writes a channel's or a member's id in
  the Console, `slack::attention::connect {sends_to}` moves the channel at once.
- **Disconnect and Connect.** `slack::attention::connect {connected}`: on
  `false` the worker forgets where it posts, at once, and neither starting again
  nor a message brings it back: only the person's Connect. Until then nobody
  answers an approval in Slack. With no channel and no user token configured, the
  bot also stops talking to the agent for everybody `bridge_users` does not list:
  what they write is a message for the person, and `start` hears the line above.
  On `true` it says again where it posts or, with nothing configured, the next
  direct message to the bot does.
- **Delivery.** `deliver` posts the item in that channel with Block Kit buttons
  whose value is the item's opaque `item_ref`. The message shows the machine, the
  project (or "Other work"), the kind's label, the function id of an approval, and
  every question's text and options. A question's options are buttons; free text
  is a reply in the message's thread. Every project goes to the channel.
- **Answers.** A click or a thread reply (in a DM or a channel) goes to
  `control-plane::channels::reply` with the sender of the signed payload (HMAC or
  Socket Mode), `verified: true` and a `label` (`@display name`), and the channel
  it was given in. Only where the worker posts now answers (anybody there, in a
  channel), also on an old message. A refusal is told in a short note that names
  nothing of the item: a place that can't answer it, already closed, an option that does not exist, an answer the item does not
  take, or a failure.
- **Withdrawal.** `withdraw` edits the message to "Approved in the Console.",
  "Answered in Slack.", and so on, and takes the buttons away.
- **Session threads.** The approval buttons in the threads of harness sessions
  accept only the place the worker posts to (when it is a DM, the person of that
  DM, in any thread), once there is one; a thread where nobody can answer gets no
  buttons. An answer the gate did not take is told so, and the buttons stay. An
  approval resolved somewhere else also loses
  its buttons in the thread.
- **Status, link and more kinds.** `slack::attention::status` answers
  `{ready, account}` (the workspace name); `slack::origin::link {ref}` answers the
  `url` of the thread or conversation that started a session (no url for an
  unknown ref; it never leaves the machine). Both are declared in the manifest as
  `status` and `link`. `terminal_wait` and `test` items are drawn without buttons.
  A message ends "Approved by @ana", "@ana answered <answer>" or "Answered on <where>".
  A fix that asks to be sent to GitHub is shown as what it does and changes, not as the function's name.
- **Where sessions come from.** The `harness::send` that opens a session for a
  thread carries `iii.started_from=slack` and `iii.started_from.ref`, the first
  16 bytes of the SHA-256 of the thread key as 32 hex characters.

## Messages for the person

With the control plane running, the worker also reports what is addressed to the
person (the owner of `user_token`, else whoever the channel is linked to) with
`control-plane::messages::received`, and sends the person's answer with
`slack::inbound::reply` (callable only by the control plane). None of these
messages reaches the agent: a DM between Bob and the person never starts a turn
or gets an answer from the bot. Until the worker knows the person, nothing here
applies and the bridge works as before.

- **What is reported.** A DM or group DM the bot is not in (`why: dm`; the test
  is `conversations.info` with the bot's token, which answers
  `channel_not_found`, remembered per channel); a message with `<@person>` in a
  channel (`mention`); a reply by somebody else in a thread already reported
  (`reply`); and the person's own message in a thread already reported (`from.me`,
  how an answer given in Slack closes the item). The first report of a thread
  carries up to ten earlier messages of it. The thread is `team:channel:thread_ts`,
  or `team:channel` for a DM without a thread. A channel's label is `#name`; a
  sender's, the name `users.info` gives. A message with files (`file_share`) is reported like any other, its files named in `attachments` (name, else title; kind from the mimetype).
- **What others say to the bot.** A DM to the bot or a mention of the bot by
  anybody but the person is reported as `why: bot`, and starts no turn. To let
  a team talk to the agent through the bot, list Slack user ids in
  `bridge_users` (`["U123", "U456"]`, or `["*"]` for everybody). The person's
  own DM to the bot and mentions of the bot go to the agent as before.
- **Answering.** With `user_token`, `slack::inbound::reply` posts as the person
  in the thread (`chat.postMessage`, `thread_ts`); the manifest says
  `sends_as: person`. Without one the bot posts in the thread with the person's
  name on the first line (`sends_as: bot`) and cannot answer in a DM it is not
  in (`no_user_token`). Slack's `not_in_channel`, `channel_not_found` and
  `restricted_*` come back as `not_allowed`, anything else as `failed`. The
  manifest is read as the worker starts, so a change to `user_token` is declared
  at the next start.
- **Slack app setup.** For DMs and group DMs the bot is not in, the app
  subscribes to events on behalf of users: `message.im`, `message.mpim`,
  `message.channels` and `message.groups`, with the user scopes `im:history`,
  `mpim:history`, `channels:history`, `groups:history`, `chat:write` and
  `users:read`. To read what was said while the machine was off, both tokens also
  list their conversations: `im:read`, `mpim:read`, `channels:read` and
  `groups:read`, and the bot reads them with its own `*:history` scopes. With only a bot token the app sees what the bot sees: mentions of
  the person in its channels, and what others write to the bot.

## What arrives while the machine is off

Slack does not send an event again. Once a control plane took something from the
worker, the state keeps the last message handled (`inbound:read`), and on each
Socket Mode connection (at start, with the HTTP bridge) the worker reads the
history since then: the conversations the bot and the person are in, direct
messages first, and the threads that were reported, belong to an open item or to
a session of the agent (the last 30 days). Each message is handled as if it had
just arrived, and once, whether its event or the history brings it first. The
agent does not start on a request more than a day old, and what a channel said
without naming anybody starts nothing. A report nobody took is made again when
the control plane is back.

Above 40 conversations the reading slows down to stay under Slack's limit for
each method. A conversation the app may not list or read is left out, and the
status then has no `read_since`: the control plane tells the person to check
Slack. Without a control plane no history is read.

## Observers

The bridge observes other workers' functions; each observer stays `pending`
until that worker registers the function.

| Observed function | Args / filters | Target | Target receives |
|---|---|---|---|
| `http::on-request` | args `{ method: "POST", path: "/slack/events" }` | `slack::events` | the HTTP request; streams the response |
| `http::on-request` | args `{ method: "POST", path: "/slack/interactions" }` | `slack::interactions` | the HTTP request; streams the response |
| `session::on-message-added` | filters `{ "input.message.role": { "$in": ["assistant"] } }` | `slack::on-message-added` | `MessageAddedEvent` (envelope `output`, `capture: [output]`) |
| `session::on-message-updated` | filters as above | `slack::on-message-updated` | `MessageUpdatedEvent` (envelope `output`, `capture: [output]`) |
| `harness::on-turn-started` | none | `slack::on-turn-started` | `TurnStartedEvent` (envelope `output`, `capture: [output]`) |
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
