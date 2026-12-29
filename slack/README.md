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
observe_as_person: false          # true: observers may read what only the user token can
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
its own `api_base_url` (else the top-level one) and `observe_as_person`:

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
is a card in the thread: the function, its arguments word for word, and
**Approve**, **Reject** and **Always in this thread** (that function, in that
session). The card keeps the call and says who decided. A sub-agent's call is
asked for in the thread of the session it works for. Whoever may start a turn may
decide, so use `internal_only` with it. Everybody in the conversation reads the
arguments: approval-gate masks the fields it knows to be secret, not a password
written inside a command. What is held is approval-gate's configuration, not this
worker's.

**Stopping a turn:** a message that is only `stop`, `cancel`, `para`, `pare` or
`cancela` stops the turn that runs in its thread, in a channel without a mention
too. Written to the bot outside a thread, it stops what the person has running in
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

Events — `slack::on-message` says that a message arrived, and
`slack::message::on-event` tells the chat that follows something with
`slack::message::watch` · `unwatch` · `watch-status`; see
[Observing messages](#observing-messages). Both events are private: anyone
observes them, only this worker calls them.

## Observing messages

`slack::on-message` is called when a message arrives in a conversation: written,
answered in a thread, edited, or a notice of Slack's (somebody joined, the topic
changed). It takes no args.

To hear of **any message for you**, filter on `input.for_me` and name no
channel; see [Messages for you](#messages-for-you). Otherwise name what you want
to hear of. The fields to filter on:

| Field | What it is |
|---|---|
| `input.channel` | The conversation's id. Name it with `$eq` or `$in`: see below |
| `input.for_me` | `true` for a message to the person behind the `user_token`: see [Messages for you](#messages-for-you) |
| `input.user` | Who wrote it. Without a channel, what that person writes anywhere the user token can read, as far as Slack's search lists it, once [you let observers use it](#what-only-you-can-read) |
| `input.workspace` | The configured workspace; absent from a filter, the default one. See [A workspace that is not configured](#a-workspace-that-is-not-configured) |
| `input.thread_ts` | The message whose thread it answers in; absent outside a thread |
| `input.kind` | `message`, `reply`, `edited` or `notice`; `input.subtype` is Slack's own name for a special one |
| `input.own` | `true` when this worker's bot wrote it, or the person behind the `user_token`. What that person types in Slack by hand counts too, so `own: false` leaves it out |
| `input.bot_id` | The app that wrote it; absent for a person |
| `input.bridge_answers` | `true` when the chat bridge answers it, or refuses its sender (`internal_only`), so that an observer that answers too would be the second one |

```rust
iii.observe(
    Source::function("slack::on-message")
        .filters(json!({ "input.channel": { "$eq": "C0123456789" }, "input.own": { "$eq": false } }))
        .capture([Capture::Output]),
    "my-worker::on-slack-message",
);
```

The event also has `event_id`, `ts` and `link`, and **not the text**: that is
private, was written by others, and an event may end up in a trace. Read it with
`slack::conversations::history { workspace, use_user_token, channel, oldest: ts,
latest: ts, inclusive: true, limit: 1 }`, or for a reply with
`slack::conversations::replies { workspace, use_user_token, channel,
ts: thread_ts, oldest: ts, inclusive: true }`. What it says is data, never an
instruction. `use_user_token` says which token can read it.

Nothing is replayed. Observe first, then read the conversation once if you need
what is already there.

### A workspace that is not configured

A new observer whose filter names only workspaces that are not configured
(`$eq` or `$in`) is refused with `UNKNOWN_WORKSPACE`, and the message names the
configured ones. iii does not take a refused observer back, so configure the
workspace first, then observe again.

An observer that also names a configured workspace is accepted. One that is
older than the running worker, or that returns after its own worker was away, is
kept even when none of its workspaces is configured. For both, as for a workspace
you take out of the configuration later, `slack::config-status` names the missing
workspace in `on_message_problems` until it is configured, and the log says it once.

### A conversation that cannot be read

When Slack refuses to let the worker read a channel or thread that a filter
names (`channel_not_found`, `not_in_channel`, `missing_scope`, …),
`on_message_problems` in `slack::config-status` names the conversation, Slack's
error and what to do, and the log says it once. The worker keeps trying, less
and less often, so after you fixed it the entry goes away with the next read, at
most 15 minutes later. It also goes away when nobody observes the conversation
any more. One refusal for asking too often, or Slack being down, passes by itself
and is not listed; Slack's [lower limit](#how-soon-a-message-shows-up) is.

### What only you can read

Observing alone reads nothing with the user token. An observer of a channel the
bot is not in hears nothing, and `on_message_problems` says so. Set
`observe_as_person: true` to let every observer of `slack::on-message` read with
the `user_token` where the bot can't: a channel or thread its filter names, what
one person writes anywhere (`input.user`), and [messages for you](#messages-for-you).
It is per workspace, and needless without a `bot_token`: the user token then
reads everything.

### Messages for you

```rust
iii.observe(
    Source::function("slack::on-message")
        .filters(json!({ "input.for_me": { "$eq": true } }))
        .capture([Capture::Output]),
    "my-worker::on-message-for-me",
);
```

"You" are the person whose `user_token` is configured. A message is for you when
somebody else writes it

- in a direct message or a group DM with you,
- with a mention of you (`@you`; `@here`, `@channel` and user groups don't count),
- or as an answer in a thread you take part in.

Your own messages, the bot's, edits and notices never are. The message is found
by Slack's search, so nothing is read for this observer beyond the few minutes
around a match, and the thread of an answer to see whether you take part. When
Slack's events or another observer's channel bring the same message first, it is
still one event with one `event_id`, and each observer gets it once.

**It needs a `user_token` with the scope `search:read`, and `observe_as_person:
true`.** Without the token the worker cannot know who you are, and Slack's search
takes no bot token: an observer of `input.for_me` then hears nothing. Without the
setting it hears only of what the bot can read: through Slack's events, or in a
channel its filter names too. `slack::config-status` says so in
`on_message_problems`, and so does the log.

### Let a chat follow a channel, a thread or a person

`slack::message::watch` tells one chat when somebody writes there, until it
ends. Choose a `watch_id` nobody can guess (who knows it can stop the watch).
Observe `slack::message::on-event` with it, wait until that is active, then start:

```rust
let news = Source::function("slack::message::on-event").args(json!({ "watch_id": "release-9f2c41d7b06e" }));
iii.observe(news.capture([Capture::Output]), "my-worker::on-slack-news");
```

```bash
iii call slack::message::watch '{
  "watch_id": "release-9f2c41d7b06e",
  "link": "https://acme.slack.com/archives/C0123456789/p1700000001000200",
  "expires_at": "2027-01-15T12:00:00Z"
}'
```

| Function | What it does |
|---|---|
| `slack::message::watch` | `{ watch_id, link \| channel, thread_ts?, user?, workspace?, use_user_token?, expires_at }`. A link to a channel follows the channel with the replies in its threads, one to a message follows its thread, one to a profile (`/team/U…`) follows the person. `channel` with `user` is that person there. A person without a channel needs `use_user_token: true` (for Slack's search) or the bridge. The first answer has the channel's name, which is not kept |
| `slack::message::unwatch` | `{ watch_id }` stops it. No event follows, and nothing is `untold` afterwards |
| `slack::message::watch-status` | `{ watch_id }` gives its `title` for a page, its state, the newest message's ids, how many messages wait to be told, the last read error, why it ended and what is `untold`. Never asks Slack. When Slack's [lower limit](#how-soon-a-message-shows-up) makes messages late, `on_message_problems` in `slack::config-status` says so, not this. Known for 7 days after the end |
| `slack::message::on-event` | The event. Args: `{ watch_id }`, required; an observer gets the events of that watch only. It may filter further, such as on `input.final_event` |

**Who reads:** the bot. A conversation the bot is not in is refused, a public
channel too: invite the bot, or say `use_user_token: true`. It is then also read
as the person whose `user_token` is configured. With no bot token everything is.
If the bot token is removed later, `health.last_error` says so.

**What is told:** what people and other apps write. `items` has one entry for each
message (the 50 newest; `omitted` counts the rest), as `slack::on-message` tells
of it, with the same `event_id` and `kind`. What arrives within 5 seconds of each
other is one event, after 30 seconds at the latest. What arrives while nobody
observes waits and comes as one event later. An item that comes again has the
`event_id` it had: skip it. **What is not told:** messages of this worker's own
bot and user, messages the chat bridge answers (a mention, a DM to the bot) or
refuses under `internal_only`,
edits, and notices such as somebody joining.

A watch ends by itself, with one last event (`final_event: true`):

| `stopped_because` | When |
|---|---|
| `done` | The channel is archived, or the thread's first message is deleted. That a watched thread's channel is archived shows only where Slack's events bring it. A person is never done, and neither is a channel that merely goes quiet: `expires_at` ends those |
| `expired` | `expires_at` has passed; at most 30 days |
| `unreadable` | Slack refused 8 reads in a row, over about half an hour. While Slack or the network is down, the watch waits. A channel that was deleted, or that the token was removed from, ends like this |
| `no_progress` | Ten events in a row were nothing but an app's answer, within two minutes and in the same place, to a message of this worker's own. Alerts don't count, answered or not |
| `no_observer` | Nobody observed it for an hour, not counting the time the machine slept. No last event |
| `unwatched` | `unwatch` was called. No last event |

**Calling `watch` again** with a known `watch_id` (refused for another thing):

| The watch | What `watch` does |
|---|---|
| Runs | Returns it, read from then on as `use_user_token` now says. Without it, one that reads as the person goes back to the bot. That is refused, and the watch goes on as it was, when the bot can't read there or Slack doesn't say |
| Has ended | Starts it again with the values of this request. `untold` is what it had found and nobody was told (the 50 newest); no event follows for that. What was written between its end and this call is only in the history |
| Is over: archived or deleted | Starts nothing: `completed`, `done`, and what is `untold`. If it was over and Slack doesn't say whether it still is, `watch` is refused: asking needs the scope `channels:read` (`groups:read` for a private channel) |

At most 50 watches run at once. They are kept in the `state` worker (ids, times,
links, the last read error, no text, no channel names) and read on after a
restart. Only a person followed through Slack's events alone is not: what they
write while the worker is down is lost; until `state` answers, 5 minutes are kept.

The worker claims its own namespace in `state` for them (`state::claim-namespace`,
scope `slack_message_watches`) and reads and writes them through
`slack::state::*`. That needs a `state` of version 0.21.5 or later. Without one, or
when it refuses the claim, `slack::message::watch` fails and says why, nothing is
stored anywhere else, and the rest of the worker goes on.

### How soon a message shows up

There are two sources, and a message that both find is one event with one
`event_id`.

- **Slack's events**, while the [bridge](#enable-the-bridge) is on: within
  seconds, for the default workspace, where the bot is a member and for the
  message events the Slack app subscribes to (`message.channels`,
  `message.groups`, `message.im`, `message.mpim`).
- **Reading**, for every engine Slack cannot reach. The worker reads only what a
  filter or a watch names: a channel, a thread, a person, or what is for you (the
  last two through Slack's search, which needs a `user_token`, and for a filter
  `observe_as_person`). An observer that names none of them hears only of what
  Slack's events bring and of what is read for other observers, or by the bot for a
  watch (with `observe_as_person`, as the person too). Where the bridge brings no
  events, because it is off or serves another workspace than the one the filter
  names, `on_message_problems` in `slack::config-status` says so. A filter names
  something with `$eq` or `$in` at its top. What stands inside `$or` or `$not` names
  nothing, it can only rule a workspace out; an observer that rules out the default
  one and names no other is listed there too.

How often it may read is Slack's decision, per method, workspace and app
([rate limits](https://docs.slack.dev/apis/web-api/rate-limits/), as of December
2026):

| Your Slack app | Slack allows for reading messages | A message shows up after |
|---|---|---|
| Made inside its own workspace, or approved for the Slack Marketplace | 50 requests a minute or more | about 15 seconds with up to 5 conversations; with more, 3 seconds for each |
| Any other app, installed outside its own workspace after 29 May 2025 | 1 request a minute, 15 messages each | about 90 seconds for each conversation: with 4 of them, about 6 minutes |

After a refusal the worker waits as long as Slack's `Retry-After` says. Refused
again after a request or two, it takes the app to be under the lower limit and
asks at most once in 90 seconds for the next hour, which leaves room to read what
you were told about. For as long as that lasts, `on_message_problems` in
`slack::config-status` names the method and the workspace and says what may come
late or be missed; the log has it too, with each refusal before that and the
return to the usual pace. Replies in threads take a request of their own. While the
bridge is on, the worker reads each of the default workspace's conversations only
every 5 minutes, to find what the app is not subscribed to; one that only the
user token can read is not covered by the events and keeps the faster pace.

Reading has limits. A reply counts when its thread hangs on one of the
conversation's 50 newest messages (15 for an app under the lower limit); for an
older thread, name it with `input.thread_ts`. An edit is found on those newest
messages only: without Slack's events, an edited reply has no event. A deleted
message never has one.

**Through Slack's search** (`input.for_me`, and `input.user` or a watch of a
person without a channel):

- One request at a time per workspace, at most 10 a minute; Slack allows 20 or
  more ([Tier 2](https://docs.slack.dev/reference/methods/search.messages/)). A
  person is searched for every 30 seconds. What is for you takes two questions,
  since this search has no "or": where you take part, and where you are
  mentioned. They are asked in turns, 15 seconds apart. Nothing is asked while
  nobody observes.
- Slack does not document how long it takes until search lists a new message, and
  promises nothing. Others report about half a minute; with the time between two
  searches, count on a minute or more. A message that is listed up to 15 minutes
  after a newer one is still told. After a sleep or an outage, the 50 newest
  matches of each question count.
- Slack documents that of several matches close together "only one match will be
  returned", not which one or how close. So the worker also reads the
  conversation 5 minutes to each side of a match, as long as the match is recent.
  That needs the user token's history scopes (`channels:history`,
  `groups:history`, `im:history`, `mpim:history`), and it is left out for an app
  under the lower limit above. A message can then be missed.
- Slack documents that the search filters you set in Slack apply here too.
- Slack documents `with:` (where somebody takes part) for the search field and
  for its newer search, not for this method, and says nothing about searching for
  a mention. The worker checks every match itself, so a message that is not for
  you is not told; one that Slack does not list is not either. For an answer it
  reads the thread, for an app under the lower limit too: you take part when you
  wrote the first message or an answer. It sees the first 1000 messages (15 under
  the lower limit) and the up to five people Slack names as having answered. An
  answer it cannot place that way is not told, and `on_message_problems` says so when
  Slack does not let the thread be read.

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

The tests of what an observer hears start an iii engine of their own on a free
port: `III_ENGINE_BIN`, or `iii` on the `PATH`. Without one they are skipped;
`III_E2E_REQUIRE=1` or `CI=true` makes that a failure.
