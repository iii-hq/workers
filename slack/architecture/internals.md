# slack — internals

## API surface

Each typed `slack::*` function serializes its request struct into Slack API
params and POSTs them to `{api_base_url}/<method>` (default
`https://slack.com/api`) with the bot token, or the user token for
`search.messages`, for a call with `use_user_token: true`, and for every call
when no bot token is configured, resolving a `secret://` token at that moment,
in the workspace the call names (default when absent). Slack's read methods
that accept nothing else go form-encoded (`requires_form_encoding` in
`clients/slack.rs`); the rest go as JSON. `use_user_token` and `workspace` are
stripped before the params go to Slack (`functions::Routed`,
`functions::InWorkspace`); Slack's own `as_user` parameter passes through. The
full Slack payload is returned wrapped in the
typed `SlackResponse { ok, ..data }`. `slack::call { method, params }` reaches any
method without a typed wrapper. A non-`ok` Slack response becomes a handler error.

## Inbound bridge

### Ingress (HTTP only)

The bridge serves two HTTP routes when `public_base_url` +
`signing_secret` are set:

- `slack/events` → `slack::events`
- `slack/interactions` → `slack::interactions`

Both are channel-based handlers: they read the **raw** request body from the
engine `request_body` read channel (`httpio::read_incoming`), verify the Slack v0
signature over those exact bytes (`signing::verify`, 5-minute replay window,
constant-time compare), then write the response on the paired write channel. The
raw body is required because the signature is computed over it; a re-serialized
parsed body would not match. Socket Mode is intentionally not used — the engine's
`http::on-request` routes are the public surface.

`slack::events` answers the `url_verification` challenge, acks `event_callback`
within Slack's 3-second window, and processes the event asynchronously.

### When a turn runs

`dispatch.rs` gates turns:

- `app_mention` (channel) or any `message.im` (DM) → run a turn.
- A channel `message` that does **not** mention the bot is captured into a
  per-thread pending buffer in `state` and never acted on alone.
- `event_id` dedupe guards Slack retries.

`turn.rs` builds the turn. On the first mention in a thread it backfills prior
replies (`conversations.replies`) plus the pending buffer into the session as
context, bounded by `backfill_max_messages`. Bot, app and integration messages are
not backfilled, an alert thread's bot-posted root included. The context rides
after the typed text in an `<attached-file path="slack-thread">` block, so
memory's learned-rule gate never counts thread lines as the user's words, the
asker's own earlier lines included. A `/compact` mention goes bare, with no
context, so the harness runs it as the command. The model comes from `default_model`
(validated against `router::models::list`) or the first available model — no
vendor names are baked in. The Slack channel-context prompt
(`prompts/channel-context.txt`) is layered onto the system prompt. The returned
`session_id` is mapped to the thread so streamed output knows where to go.

### Streaming back

`session::on-message-*` events for the bound session reach `stream.rs`, which opens
`chat.startStream` once per transcript entry, sends each text delta via
`chat.appendStream`, and closes with `chat.stopStream` when the turn's next entry
brings text or on `harness::on-turn-completed` (with a `chat.update` fallback for
workspaces without AI-app streaming). So the prose before and after a function call
are two messages in the thread. A message that was written before the session's
running turn began (`harness::on-turn-started`), or over a minute ago when no turn is
known, starts nothing: session-manager replays every stored entry when its storage
changes. So after a restart of this worker in the middle of a turn, a reply that was
begun over a minute before arrives when it is finished, not word by word. The
assistant-thread "thinking" status is set best-effort via
`assistant.threads.setStatus`.

### Approvals

When the optional `approval-gate` worker is present, `approval::on-pending-created`
posts a card (`approvals.rs`) with the line approval-gate writes of what the call
does (`words`), the function and Approve / Reject / Always buttons, and with the
arguments in a block of plain text when the line does not tell all of the call
(`words_cut`) or an older gate gives none; for a sub-agent's session it goes to the
thread of the session it works for. Where nobody may decide it is one sentence
without buttons. The `block_actions` interaction resolves the held call via
`approval::resolve`, which answers at once and says whether the decision counted,
and writes who decided in place of the buttons; `approval::on-pending-resolved` does
it for a call decided elsewhere or whose turn ended. A decision the gate did not take
leaves the card as it is, and the person is told. A click, the end of a hold and a
newer card of the same call wait for each other (`kv::alone_with_card`), and each
card answers only the hold it shows (`pending_at`).

### Steps and stop

The words the model gives each call (`agent_call`'s `description`) are the thread's
status while the call runs (`progress.rs`), sent again every minute because Slack
drops a status after two. A message that is only a word for stop calls
`harness::stop` instead of starting a turn (`turn.rs`); in a channel it needs no
mention while a turn runs in its thread.
