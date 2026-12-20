# telegram-bot

A Telegram bridge to the harness agent stack. The worker owns Telegram UX — commands, inline keyboards, live message edits, and approval prompts — and delegates turns, streaming, and durability to `harness`, `session-manager`, and `approval-gate`.

Update ingress uses a session-manager-style `updates` adapter: **polling** (default, no public URL) or **webhook** (HTTPS production).

## Install

```bash
iii call compose::add worker=harness worker=session-manager worker=llm-router \
  worker=context-manager worker=approval-gate worker=telegram-bot
```

## Quickstart (polling — default)

1. Set configuration (configuration id `telegram-bot`):

```yaml
bot_token: "${TELEGRAM_BOT_TOKEN}"
verbosity: minimal
default_model:
  provider: anthropic
  id: claude-sonnet-4
functions_allow:
  - "shell::*"
```

2. Message the bot on Telegram. The worker long-polls `getUpdates` in the background; user text is sent to `harness::send` with update-id idempotency; assistant output streams back via `session::on-message-updated` edits.

Commands: `/start` (new session + model picker or default model), `/stop` (cancel turn), `/model` (re-pick model), `/help`, `/thinking` (reasoning depth), `/verbosity` (transcript detail), `/settings`.

Each `/start` clears the chat's active harness session. The next message after model selection creates a fresh session (harness-assigned ID); later messages continue that session until the next `/start`.

Assistant output streams via `sendMessageDraft` when available (Bot API 9.3+), with `editMessageText` fallback. Model thinking blocks stream via `sendRichMessageDraft` (`RichBlockThinking`). Drafts are finalized to persistent messages on turn completion.

The worker does not send a `sendChatAction(typing)` indicator: Telegram has no stop-typing API and each action lingers ~5s on clients, leaving the indicator visible for seconds after the answer arrives. Progress is shown by streamed thinking/answer drafts (draft transport) or the streamed message bubble (edit transport) instead.

When a tool call needs approval, the bot posts an inline keyboard: **Approve**, **Reject**, and **Approve always** (per-session grant via `approval::approve-always`).

## Webhook mode (production)

```yaml
bot_token: "${TELEGRAM_BOT_TOKEN}"
updates:
  name: webhook
  config:
    base_url: "https://your-engine.example"   # iii engine root only
    secret: "your-webhook-secret"             # recommended
```

`base_url` is the **public root of your iii engine** — the bot appends its own
path (`/telegram-bot/webhook`) to build the URL handed to Telegram, so operators
never repeat the path. Selecting the `webhook` adapter (at boot or via
hot-reload) does everything automatically, with no restart:

1. observes `http::on-request` with the `POST /telegram-bot/webhook` route
   (waiting up to 10 s for the http worker to accept it), then
2. calls Telegram `setWebhook` with `{base_url}/telegram-bot/webhook`.

Switching back to `polling` reverses both — it calls `deleteWebhook` and then
disposes the route's observer. No manual step is required.

> The legacy full-URL form (`url: https://…/telegram-bot/webhook`) is still
> accepted for backward compatibility. A `secret` is strongly recommended:
> without it, anyone who learns the URL can inject forged updates.

`POST /telegram-bot/set-webhook` remains available to manually re-arm Telegram
(e.g. if it dropped the webhook) without changing configuration.

## Configuration

All fields hot-reload through the `configuration` worker — no restart required, including `bot_token` and `updates` adapter swaps.

| Field | Description |
|---|---|
| `bot_token` | **Required.** Telegram Bot API token (`${TELEGRAM_BOT_TOKEN}`) |
| `updates` | Ingress adapter: `polling` (default) or `webhook` — see below |
| `default_model` | Skip model picker when set (`provider` + `id`) |
| `verbosity` | `none` \| `minimal` \| `high` \| `debug` — controls transcript mirroring |
| `default_thinking_level` | Optional harness reasoning depth: `minimal` \| `low` \| `medium` \| `high` \| `xhigh` |
| `streaming` | Draft streaming — `transport` (`auto`/`draft`/`edit`), `draft_id_seed`, `draft_throttle_ms`, `create_settle_ms` |
| `steering_mode` | `steering` (default, harness merge) or `fifo` (local queue) |
| `functions_allow` | Globs for `harness::send` `options.functions.allow` |
| `system_prompt` | Optional system prompt on every send |
| `system_prompt_mode` | `override` (default, replaces the harness prompt) or `enrich` (appends `system_prompt` to it) |
| `channel_context` | `auto` (default, injects the built-in Telegram channel-context prompt) or `off` |
| `timeout_ms` | Timeout for harness, approval, state, and configuration RPCs (default `10000`) |

### Telegram channel awareness

By default (`channel_context: auto`) the bot layers a built-in **channel-context
prompt** onto every send, telling the agent that it is talking to a Telegram
user: its reply text is the only thing the user sees (no visible console — so
"log a reminder" reaches no one), how to format for Telegram, and how to reach
the user *later* (reminders/schedules) by targeting this session. The prompt
carries the live `chat_id` and `session_id`.

The agent reaches the user out-of-band via **`telegram-bot::notify`**
(`{ session_id, text, parse_mode? }`) — a session-scoped send that delivers only
to the chat bound to that session. For reminders the agent observes a time
source (`harness::on-timer` or `cron::on-tick`, through `harness::observe`) with
`telegram-bot::notify` (fixed text) or `harness::send` (generated reply)
targeting this session.

Composition with `system_prompt_mode`: `enrich` layers `[channel context] +
[system_prompt]` on top of the harness's built-in prompt; `override` uses
`[channel context] + [system_prompt]` alone. Set `channel_context: off` to drop
the channel layer entirely.

### `updates` adapter

**Polling** (default):

```yaml
updates:
  name: polling
  config:
    timeout_seconds: 50   # optional, Telegram max 50
```

**Webhook**:

```yaml
updates:
  name: webhook
  config:
    base_url: "https://your-engine.example"   # iii engine root; required
    secret: "your-webhook-secret"             # recommended
```

The bot derives the Telegram webhook URL as `{base_url}/telegram-bot/webhook`
and observes `http::on-request` for the route, or disposes that observer, as
the adapter is switched to/from
`webhook` — see [Webhook mode](#webhook-mode-production).

Verbosity levels:

- `none` — final assistant text, errors, approvals only (thinking still shown via native rich draft)
- `minimal` — same as `none` for transcript mirroring; thinking uses RichBlockThinking regardless
- `high` — also mirrors function call blocks
- `debug` — also mirrors function result entries

Persisted at `./data/configuration/telegram-bot.yaml` when using the default fs adapter.

Final assistant messages are rendered as Telegram HTML (LLM markdown converted to bold, code, links, lists). Live streaming edits stay plain text until finalization to avoid broken partial markup.

## Attention channel

The worker is a channel for the control plane's "needs you" (an approval or a
question that waits for the person). It registers
`telegram-bot::attention::deliver` and `telegram-bot::attention::withdraw`
(callable only by the control plane), with the channel manifest in the first
one's metadata. The channel id is `telegram` (label "Telegram", pairing by
private message): that is the id the control plane, `started_from` and the
Console use, while the functions keep this worker's `telegram-bot::` prefix.

- **Pairing.** The person asks the control plane for a code (`iii-XXXX-XXXX`) and
  sends it to the bot in a private chat. A private message that carries a code is
  never a harness turn: the worker calls `control-plane::channels::pair` with the
  sender Telegram reported, `from.id`, and a label (`@username`, else the first
  name), and answers with the machine's name, or says the code did not work and
  where to get another. A code in a group is not a pairing.
- **Delivery.** `deliver` sends a message to the private chat with the paired
  person (the chat id is their `from.id`), with an inline keyboard whose
  `callback_data` is `i:<action>:<item_ref>` (`a` approve, `d` deny, `x` dismiss,
  `o<n>` the question's n-th option). Telegram caps `callback_data` at 64 bytes:
  an item whose reference does not fit is refused with `item_ref_too_long`, never
  cut. The message shows only what the control plane's item carries: the machine,
  the project (or "Other work"), the kind's label, the function id of an approval,
  and the question's text and options when the channel is set to answer.
- **Answers.** A button press, or a text message that replies to the item's
  message (`reply_to_message`), goes to `control-plane::channels::reply` with the
  sender's `from.id` and `verified: true`. When it is refused, the person gets a
  short note that names nothing of the item.
- **Withdrawal.** `withdraw` edits the message to "Approved in the Console.",
  "Answered in Slack.", and so on, and takes the keyboard away.
- **Webhook needs its secret.** `from.id` proves who wrote only when the update
  came from Telegram. With the `webhook` adapter, `updates.webhook.config.secret`
  is mandatory for the channel: without it `deliver` answers
  `webhook_secret_required`, a pairing code is not read (the bot says why) and a
  press on an item's button is not an answer. Long polling needs nothing more.
- **Session chats.** Once a person is paired, the approval buttons in the chats of
  harness sessions (`a:`, `d:`, `w:`) accept only that person (the sender of the
  last accepted pairing, refreshed by every `deliver`); unpaired, they accept
  anyone, as before. Unpairing in the Console does not reach the worker, so the
  buttons stay tied to the last paired person until a new pairing. An approval
  resolved somewhere else already edits its prompt and removes its buttons.
- **Status, link and more kinds.** `telegram-bot::attention::status` answers
  `{ready, account}` (the bot's @name); `telegram-bot::origin::link {ref}` answers the
  `url` of the thread or conversation that started a session (no url for an
  unknown ref; it never leaves the machine). Both are declared in the manifest as
  `status` and `link`. `terminal_wait` and `test` items are drawn without buttons.
  A question at the default `notify` level arrives with no text and no buttons
  ("... asks you something. Answer it on <machine> or in iii cloud."); a reply to
  it is told how to turn answers on. A message ends "Approved by you", "You
  answered <answer>" or "Answered on <where>". Every refusal of someone else reads
  "Only the owner of this machine can answer. Nothing was approved."
- **Where sessions come from.** The `harness::send` that opens a session carries
  `iii.started_from=telegram` and `iii.started_from.ref`, the first 16 bytes of
  the SHA-256 of `chat:{id}` as 32 hex characters.

## Trace correlation

Telegram ingress and the observer handlers share OpenTelemetry baggage so the console can group traces by session and turn:

- **`iii.session.id`** — harness session id (or `pending-{chat_id}` before the first send in a chat)
- **`iii.message.id`** — `tg-{update_id}` at ingress; harness `turn_id` after `harness::send` returns and in the observer handlers

`harness::send` receives `options.metadata` with `{ session_id, message_id, surface: "telegram" }` for engine passthrough. Polling mode stamps baggage per update in the poller; webhook mode stamps it in the HTTP handler.

## Local development & testing

```bash
cargo run --release -- --url ws://127.0.0.1:49134 --config ./tests/fixtures/config.yaml
cargo test
UPDATE_GOLDENS=1 cargo test   # after schema changes
```

`tests/integration.rs` starts an engine-only `iii` on an ephemeral port and the
worker binary against it. It uses `III_ENGINE_BIN`, or `iii` on PATH, and skips
without one; `III_E2E_REQUIRE=1` turns the skip into a failure.

HTTP endpoints (http worker default `http://127.0.0.1:3000`), each an
`http::on-request` observer:

- `POST /telegram-bot/webhook` — Telegram update ingress. Observed **only while the `webhook` adapter is active**; disposed in polling mode.
- `POST /telegram-bot/set-webhook` — manually (re-)register the Telegram webhook from config. Always available.

## Observers

The worker provides no observable event functions of its own. It observes
other workers' functions; each observer stays `pending` until that worker
registers the function.

| Observed function | Args / filters | Target | Target receives |
|---|---|---|---|
| `http::on-request` | args `{ method: "POST", path: "/telegram-bot/webhook" }` (webhook adapter only) | `telegram-bot::webhook` | the HTTP request; returns `{ ok }` |
| `http::on-request` | args `{ method: "POST", path: "/telegram-bot/set-webhook" }` | `telegram-bot::set-webhook` | the HTTP request |
| `session::on-message-added` | filters `{ "input.message.role": { "$in": ["assistant", "function_result"] } }` | `telegram-bot::on-message-added` | `MessageAddedEvent` (envelope `output`, `capture: [output]`) |
| `session::on-message-updated` | filters `{ "input.message.role": { "$in": ["assistant"] } }` | `telegram-bot::on-message-updated` | `MessageUpdatedEvent` (envelope `output`, `capture: [output]`) |
| `session::on-status-changed` | none | `telegram-bot::on-status-changed` | `StatusChangedEvent` (envelope `output`, `capture: [output]`) |
| `harness::on-turn-completed` | none | `telegram-bot::on-turn-completed` | `TurnCompletedEvent` (envelope `output`, `capture: [output]`) |
| `approval::on-pending-created` | none | `telegram-bot::on-pending-created` | `PendingApprovalRecord` (envelope `output`, `capture: [output]`) |
| `approval::on-pending-resolved` | none | `telegram-bot::on-pending-resolved` | `PendingResolvedEvent` (envelope `output`, `capture: [output]`) |
| `engine::on-workers-changed` | filters `{ "input.event": { "$in": ["worker_connected", "worker_metadata_updated", "worker_disconnected"] } }` | `telegram-bot::__on-approval-gate-worker` | the event; re-reads `engine::workers::list` to track approval-gate presence |
| `configuration::on-updated` | filters `{ "input.id": { "$eq": "<config id>" }, "input.event_type": { "$eq": "configuration:updated" } }` | `telegram-bot::on-config-change` | the configuration event (envelope `output`, `capture: [output]`) |

The approval observers exist from boot, so an approval-gate that connects
later is observed with no extra step. In code, a session observer is:

```rust
iii.observe(
    Source::function("session::on-message-updated")
        .filters(json!({ "input.message.role": { "$in": ["assistant"] } }))
        .capture([Capture::Output]),
    "telegram-bot::on-message-updated",
);
```
