---
name: slack
description: >-
  Drive Slack from iii — expose the Slack Web API as slack::* functions
  (post messages, manage channels, reactions, files, users, views, search,
  assistant threads), configurable from the console. Anything the Slack API
  can do, this worker can do.
---

# slack

The slack worker exposes the Slack Web API as `slack::*` iii functions, callable
by an agent or from the console. It owns no opinion about what you do with Slack:
it is a faithful, typed surface over the API plus a generic `slack::call` escape
hatch for any method without a typed wrapper.

Reach for it to let an agent (or an operator) post messages, read history, react,
upload files, look up users, open modals, publish App Home, or search — as the
configured bot, or, with `use_user_token: true` or a user token alone, as the person who
authorized the user token.

## When to Use

- Post or edit messages, ephemeral messages, or scheduled messages in a channel,
  DM, or thread (`slack::chat::*`).
- List/inspect conversations and read history or thread replies
  (`slack::conversations::*`).
- React, pin, bookmark, upload or download files, look up users, or open
  Block Kit modals / App Home views.
- List the conversations a person or the bot is in
  (`slack::users::conversations`; pass `types` to include private channels and
  DMs, which Slack otherwise leaves out), and read a shared file's content
  (`slack::files::download`, base64, up to a size limit).
- Search messages (with a configured user token).
- Call any other Slack method via `slack::call { method, params }`.
- Act in Slack as a person rather than a bot: pass `use_user_token: true` to any
  typed function (`as_user: true` to `slack::call`; `slack::search::messages`
  always uses the user token), or configure only a `user_token`.
- Work across several Slack workspaces from one worker: pass `workspace: <name>`
  to any Web API function (not `slack::notify` or `slack::config-status`);
  `slack::config-status` lists the configured names.

## Boundaries

- The bridge serves the default workspace only; other workspaces are reachable
  through the functions, not through inbound events.
- A bridge turn may call whatever `functions_allow` matches (default
  `slack::*`), with any arguments. With a `user_token` or extra `workspaces`
  configured, that lets anyone who mentions the bot act with the user token or
  in another workspace. Narrowing `functions_allow` does not stop it: every
  typed function accepts `use_user_token` and `workspace`. Isolate the bridge in
  an instance on its own engine or namespace, configured with only a bot token
  and no `SLACK_USER_TOKEN` in its environment.
- The **bridge** (inbound `app_mention`/DM → `harness::send`, streamed replies,
  approvals) activates only when a `bot_token` and `signing_secret` +
  `public_base_url` (or an `app_token`) are set and the harness stack is
  connected. Without them the worker is API-surface-only. With only a user token
  no ingress starts, the bridge observers return without acting, and
  `slack::notify` fails with a "no bot token configured" error.
- In channels the bridge acts only on an explicit @mention; DMs always run a turn.
  Untagged messages are captured as context, never acted on alone.
- Identity (team, workspace, bot user) is discovered via `auth.test`, never
  configured. Models/providers come from `router::models::list` — no vendor names
  are baked in.
- A person may be asked before a message, an answer or a reaction goes out, and
  reads the names, not the ids. While `slack::config-status` answers
  `only_described: true`, every one of them asks, every single time: say what you
  are about to send, make the call, and wait. Name a conversation by its id (`C…`,
  `D…`, `G…`), never by its name. To write to somebody directly, take the `D…` id of
  your conversation with them from `slack::conversations::list` with `types: "im"`,
  where it stands beside their `user` id: where a person is asked, a `U…` id is
  refused. When there is no such conversation yet, the person has to write to them in
  Slack first.
- `changed`, `not_described`, `refused` and `limited` mean that nothing was sent. After
  `changed` (something is not as the person read it) read the conversation again and
  make the call anew. After `not_described` (the worker restarted since they were
  asked, or their yes was used already) make the same call again. Either way they
  are asked again. After `refused` correct the call first: the error says what is
  wrong. After `limited` wait as long as it says, then make the same call again.
- `outcome_unknown` means that it may have gone out: look before you send it again.
- `slack::search::messages` needs a `user_token` (`xoxp-`); bot tokens cannot
  search.
- `slack::files::download` sends the token only to Slack's own file host
  (following redirects to other Slack hosts without it) and refuses
  files above `max_download_bytes` (at most 32 MiB); it is not for large media,
  and it refuses GovSlack workspaces, whose file host is not documented.

## Configuration

Set `bot_token`, `user_token`, or both (at least one; search needs the user
token) in the console
**Configuration → Workers → slack**, seed from env (`${SLACK_BOT_TOKEN}`), or
reference the secrets worker (`secret://SLACK_BOT_TOKEN` or `env://SLACK_BOT_TOKEN`,
with `slack` among the secret's consumers). A reference is resolved on each use
and never falls back. `api_base_url` may be GovSlack's API root; no other host is
accepted. More workspaces go under `workspaces: { <name>: { bot_token?,
user_token?, api_base_url? } }`; `default_workspace` may make one of them the
default.
Run `slack::config-status` to see which tokens are set and the identity of each.
All fields hot-reload.

## Functions

Each typed function names the common Slack parameters and passes any extra
parameters through (Slack's own `as_user` included), and takes
`use_user_token` to send with the user token and
`workspace` to pick a configured workspace; the full Slack response payload is
returned. See the
[README](https://github.com/iii-hq/workers/blob/main/slack/README.md) for the full list. Use `slack::call` for anything not yet
typed.
