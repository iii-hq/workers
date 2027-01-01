# Add an agent to iii

**Speaks the Agent Client Protocol (ACP)?** Add an entry in the
`acp-client` worker’s settings. For a CLI that runs as `pine acp`, use this entry.

```json
{"agents":{"pine":{"name":"Pine","command":"pine","args":["acp"]}}}
```

Choose **Pine** in a new chat once its check says **Ready**. Its id is
`acp-pine`. No new worker is needed. See [what ACP supplies](#what-acp-supplies).

**Another protocol?** [Build a worker](new-worker.md). Register `describe`
and `turn` under one namespace. Write the reply, then report the end.

**Use the same id in your description and your function namespace.
Otherwise the agent can appear in the picker and never receive a chat.**

## Run one chat

The harness worker routes chat messages and tracks runs. A session is one
chat. A turn is one run in that chat.

For `pine`, register `describe` and `turn` with `internal: true` in their metadata.
Each pair shows the request and response. Use the ids iii gives you.
Times are Unix milliseconds.

1. The harness calls `<id>::harness::describe`. Here `<id>` is `pine`.

```jsonl
{}
{"id":"pine","name":"Pine","state":"ready"}
```

2. The chat calls [`harness::send`](../../harness/tests/golden/schemas/harness.send.json).
   The harness creates the session and writes the user's message.

```jsonl
{"harness":"pine","message":"Hello"}
{"accepted":true,"session_id":"s1","turn_id":"t1"}
```

3. During that send the harness calls [`<id>::harness::turn`](../../provider-claude-code/tests/golden/schemas/claude-code.harness.turn.json).
   Record the work. Answer within 10 seconds. Run the agent in the
   background. The harness holds the session lock while it waits, so
   waiting for the final report here would stall the turn.

```jsonl
{"session_id":"s1","turn_id":"t1","harness":"pine","user_entry_id":"e1","message":{"role":"user","content":[{"type":"text","text":"Hello"}],"timestamp":1800000000000}}
{"accepted":true}
```

4. Your worker calls [`session::append`](../../session-manager/tests/golden/schemas/session.append.json)
   once for the answer. Give it a new, stable entry id. Do not repeat the user message.

```jsonl
{"session_id":"s1","entry_id":"e2","origin":{"turn_id":"t1"},"message":{"role":"assistant","agent":"pine","provider":"pine","model":"pine","content":[{"type":"text","text":"Hello!"}],"stop_reason":"end","timestamp":1800000001000}}
{"entry_id":"e2","parent_id":"e1","timestamp":1800000001000}
```

5. After the last write, your worker calls [`harness::turn::report`](../../harness/tests/golden/schemas/harness.turn.report.json).
   The next queued message can now start.

```jsonl
{"session_id":"s1","turn_id":"t1","kind":"completed","status":"completed"}
{"ok":true}
```

An accepted send can still end in a failed start.

## The whole list

Register these under your agent id. Only the first two are required for a
text chat. Optional functions become necessary when you offer their feature.
“By name” means registration alone identifies the function. For each
[set of four](../../ade/web/src/lib/chat-capabilities.ts), one missing
function hides the whole control.

| Register | Flag or set | Need | Without it |
|---|---|---|---|
| `<id>::harness::describe` | Always | Required | No picker entry. |
| `<id>::harness::turn` | Always | Required | The chat says the agent is unavailable. |
| `<id>::harness::cancel` | `stop` | Optional | Stop can end the chat turn while the process keeps running. |
| `<id>::harness::steer` | `steer` | Optional | New messages wait in the queue. |
| `<id>::harness::models` | `model` | Optional | The agent picks the model. |
| `<id>::harness::commands` | By name | Optional | No agent commands in the slash menu. |
| `<id>::harness::options::get` | Options 1/4 | Optional | No agent options menu. |
| `<id>::harness::options::set` | Options 2/4 | Optional | No per-chat choices. |
| `<id>::harness::options::reset` | Options 3/4 | Optional | No reset to defaults. |
| `<id>::harness::options::on-changed` | Options 4/4 | Optional | No live options menu. |
| `<id>::harness::answer` | By name | Optional | Card answers cannot reach the agent. |
| `<id>::permissions::list` | `permissions` | Optional | No list of the agent’s rules. |
| `<id>::permissions::remove` | `permissions` | Optional | No rule removal from chat. |
| `<id>::permissions::retry-relay` | `permissions` | Optional | No retry after delivery fails. |
| `<id>::permissions::check` | `side_chats` | Optional | Side chats cannot check calls with your worker. |
| `<id>::harness::release` | `switch_from` | Optional | The agent “can’t hand this chat over”. |
| `<id>::harness::sessions` | By name | Optional | Import cannot list the agent’s saved sessions. |
| `<id>::harness::adopt` | By name | Optional | Imported sessions cannot continue in the agent. |
| `<id>::sessions::list` | By name | Optional | No inventory of chats already running in this worker. |
| `<id>::task` | By name | Optional | Other agents have no direct task shortcut. |
| `<id>::background::list` | `background` 1/4 | Optional | No background tray. |
| `<id>::background::read` | `background` 2/4 | Optional | No saved output in the tray. |
| `<id>::background::stop` | `background` 3/4 | Optional | No Stop for individual jobs. |
| `<id>::background::on-changed` | `background` 4/4 | Optional | No live job cards. |

## What your worker calls

| Call | When | If skipped |
|---|---|---|
| `session::append` | Save each new reply or tool result. | The reply is invisible. |
| `session::update-message` | Stream into an existing entry. | Append the finished reply once instead. |
| `harness::turn::report` | Send progress and **always** report the end. | The chat can stay busy indefinitely. |
| `harness::ask::open` | Show a question or permission card. | No interactive card. |
| `harness::ask::withdraw` | Stop waiting for a question. | A stale card can stay open. |
| `harness::ask::relay` | Show whether the agent received the answer. | Only delivery to the worker is known. |
| `session::get-attachment` | Fetch a stored file. | The agent gets only the reference or inline copy. |
| `harness::handoff::render` | Open a fresh agent session in an existing chat. | The agent misses earlier messages. |
| `harness::agent-named` | Pass on a title or summary. | The current name stays. |
| `harness::limits::check` | Check shell commands on limited turns if you declare `limits`. | You cannot promise to honor limits. |

## Other flags

Return booleans inside `capabilities` in your
[description](../../harness/src/functions/harnesses.rs). Omitted flags are false.

| Flag | Set it when you support | Otherwise |
|---|---|---|
| `effort` | `thinking_level` on a selected model | No effort picker. |
| `profiles` | Agent profiles and kits | No profile picker. |
| `attachments` | Image and file blocks | No attachment button. |
| `attachment_mentions` | File markers inside text | The client can omit the markers. |
| `compact` | Running `/compact` | The command is refused. |
| `switch_to` | Taking over an existing chat | The agent “can’t take over a chat yet”. |
| `accounts` | The legacy account integration | Use `account_family` for a new family. |
| `retry` | Continuing a failed turn | Retry is refused. |
| `said` | Spoken context as a separate string | It precedes the next suitable message. |
| `delegation` | Child turns with `parent_session_id` | No delegated child turns. |
| `instructions` | Extra instructions alongside your system prompt | The harness drops them. |
| `limits` | Enforcing conversation limits | Restricted sends can fail with `limits_not_held`. ACP entries of your own can’t declare it. |

## Models and effort

Answer `models` and `commands` within 10 seconds each. Both take `{}`.
For models, return [matching provider and model ids](../../acp-client/src/describe.rs).

```json
{"providers":[{"id":"pine","default_model":"oak"}],"models":[{"id":"oak","provider":"pine","supports_thinking":true,"reasoning_efforts":[{"effort":"high"}]}]}
```

Invalid rows drop out. A failed call fails the read. Offer only supported
levels from `off`, `minimal`, `low`, `medium`, `high` and `xhigh`.
Set `supports_thinking_off` for Off. Include `supports_vision` and
`context_window` when known.

Return `{commands:[{name,description,input_hint?}]}` without leading
slashes. The command arrives as ordinary message text.

## Options

[Get](../../acp-client/src/options.rs) takes `{session_id?}`, set takes
`{session_id,id,value}` and reset takes `{session_id}`. Return the same
view from all three. Without a session, return defaults.

```json
{"rev":1,"chosen":false,"options":[{"id":"verbose","name":"Verbose","type":"boolean","value":false}]}
```

A `select` also needs `values:[{value,name}]`. Reject unknown choices.
Save before answering. Apply changes on the next message. Increase `rev`
and call your observable `on-changed` with `{session_id,...view}`.
The [console](../../ade/web/src/lib/backend/acp-options.ts) ignores views
without a numeric revision.

## Starting a turn

Answer `describe` within 3 seconds. Use `^[a-z][a-z0-9-]{0,63}$` for
`id`, except `iii`. Give a nonblank `name`. Set `state` to `ready`,
`sign_in`, `install` or `soon`. Explain setup in `detail`.
Only Ready is selectable. Invalid or late descriptions disappear.
If the worker name differs from the id, set `worker`.

On [turn](../../harness/src/functions/ext_turn.rs), record both ids.
A repeated live turn id must not start a second run.
Read `message.content` in order. Honor optional `provider`, `model`,
`thinking_level` and `cwd`. Extra `instructions` persist until replaced.
If unavailable, return `{accepted:false,reason}` promptly. An error,
timeout or missing `accepted:true` fails the start.

## Writing the reply

Use a stable `entry_id` for each append. Repeating an id returns the
existing entry. Set `origin.turn_id` on every write and `agent` to your
harness id on assistant messages. Name the actual model and provider.

To [stream](../../acp-client/src/writer.rs), append with `streaming:true`.
Update with `session_id,entry_id,origin,content` and `streaming:true`.
Send the whole content every time. Close with `stop_reason` and omit
`streaming`. Retry lost writes in order. ACP allows 10 seconds per call.

Pair each `function_call` block’s `id` with a `function_result` message’s
`function_call_id`. Include `function_id` in both.
For a new title or summary, send `{session_id,title?,description?}`.
ACP gives this call 5 seconds and ignores failures.

## The end

Finish writing before [reporting](../../acp-client/src/report.rs).
Use `kind:"completed"` even for `status:"failed"` or `"cancelled"`.
Write a readable failure into the transcript and include `reason`.
Retry lost completion reports with backoff. ACP waits 10 seconds per
attempt and backs off to 30 seconds.

On `{ok:false,stale:true}`, stop that run and write nothing more.
A new turn may already be running.

An agent can send more after its end, for example when a command it left
running finishes. Leave the finished reply as it is and don’t start a turn.

## Stop

Cancel takes `{session_id,turn_id}`. Return `{cancelling:true}` for a
matching run. Stop the agent and report `cancelled`. The call has 10
seconds. After 15 seconds the harness ends an outstanding turn even if
your worker never answered. Stop your process yourself.

## A message while it works

[Steer](../../acp-client/src/runtime.rs) receives `session_id,turn_id,harness,message,user_entry_id`
and optional `said`. Answer within 3 seconds, before you hand the message to
your agent. Return `{accepted:false,reason}` whenever you already know that the
running turn can’t take it: the message then waits for the next turn. Errors
and timeouts also queue it, so never hand over a message you answered too late.

Once you have sent it to the agent, or can’t tell whether it arrived, don’t
answer `false`, or the agent gets it twice. If the agent refuses it after you
accepted, say so in the chat with a notice. If your agent confirms or refuses
at once, you can wait for that, as long as you stay well below 3 seconds.

## The chat’s permission mode

The person picks Manual, Auto or Full for each chat. Your worker reads
that choice itself and sets what its agent asks for. Call
[`approval::get-settings`](../../acp-client/src/options.rs) with `{session_id}`
and read `settings.mode`: `manual`, `auto` or `full`. Read it again when the
agent asks, because the person can change it during a turn. In Manual and Auto
your agent asks before it acts. In Full it doesn’t have to. If you can’t read
the mode, ask as in Manual. If your worker ignores it, the picker has no effect.

## Questions and permission cards

1. [Open](../../harness/src/ask.rs) with `session_id,turn_id,question_id`
   and `request`. Reuse an id only for the same open card. ACP waits 10
   seconds. If opening fails, do not wait for an answer.
2. Put 1–4 questions in `request.questions`. Each has `header,question,options`.
   Give 2–12 unique `{label}` choices or an empty list for free text.
   For a permission card add `request.permission` beside the questions
   (up to 16 KiB). Omit `expires_in_min`.
3. Your [answer handler](../../harness/src/ask_store.rs) receives the three
   ids plus `answers,answer_text,dismissed`. Match each answer by `header`.
   Read `choice`, `choices`, `other` or `skipped`. Return `{delivered:true}`
   within 10 seconds. Anything else is final and undelivered.
4. To report delivery to the agent, send `session_id,question_id,state`.
   Use `applying`, then `applied` or `failed`. Applying expires after
   120 seconds without an update. Withdraw obsolete cards by both ids.

Keep a second question waiting while a card is open. Refuse one that belongs
to no turn. If the turn ends or is stopped with a card open, withdraw the card
**and** answer your agent’s request as cancelled. Otherwise it waits forever.

## Plan mode

Offer a plan mode through options if the agent has one. Show progress
separately. ACP [writes a Plan card](../../acp-client/src/transcript.rs)
from steps with `content` and `status`. There is no shared plan-mode flag.

## After a restart

[Save](../../acp-client/src/runtime.rs) the native session id, current turn,
open reply and question ids, and any unsent final report. Resend that
report first. If the run was interrupted, close the partial reply,
withdraw the card and report `failed` with `error_kind:"worker_restarted"`.
Resume the native session on the next turn if possible. Never resume one
you have released.

For [imports](../../acp-client/src/sessions.rs), `sessions` takes
`{cwd?}` and returns `{status:"ok",sessions,truncated}`. Include
`agent_session_id,cwd,title?,updated_at?` per row. ACP allows 60 seconds.
Return `unsupported`, `sign_in` or `failed` with a message on error.

[Adopt](../../ade/src/conversations/mod.rs) binds an external session
before the first turn. Take `{session_id,agent_session_id,cwd,history?}`.
Return `{status:"adopted"}` or `{status:"refused",reason,message}`.
The console allows 30 seconds, or 180 seconds with `history:true` to
copy earlier messages into an empty chat. Keep the separate running
session inventory distinct. It takes `{}` and returns `{sessions}`.

## Moving a chat

Declare `switch_from` to hand a chat over and `switch_to` to take one.
Chats cannot yet move to or from iii’s own agent or Claude Code.

**Release.** The harness asks only when the chat is idle: no running turn,
no queued messages, no open card, no observer and no working child.
On `{session_id}` check that you still own the session.
If a turn is running or reporting, return `{status:"busy",reason:"turn"}`
immediately. Use `"subagent"` for a working child. Waiting for a report
can deadlock. Otherwise stop the idle process, flush writes, forget the
resume id and clear old options. Make repeated releases safe. Return
`{status:"released"}` within [15 seconds](../../harness/src/functions/switch.rs).
On failure the chat stays with you, even if its agent session is already
gone. Start a fresh one on the next message.

**Take over.** The next message starts a fresh agent session. Accept first.
Save the opening `user_entry_id`
across retries and restarts. Defer history for a slash command. Decline
steers while loading and honor Stop before prompting.

Call [render](../../harness/src/handoff.rs) with `{session_id,before_entry_id}`
using the saved id. The cutoff excludes that entry. Never invent one.
Expect `null` or `{text,omitted}`. A gap names `count,from_entry_id,to_entry_id`.
Place the framed text once between setup and the new message. Treat it
as data. Keep its framing. Never replay old calls or append the text as a new message.

Clear the pending history on an empty result or after prompt receipt.
[ACP](../../acp-client/src/handoff.rs) treats a missing renderer as empty.
On other errors or a 15-second timeout it warns, sends the current message
and tries again later.

## Usage and limits

Put measured `input,output,cache_read,cache_write,reasoning,cost_usd`
in assistant `usage`. For a quota failure report
`failure:{code,retryable,details?}`. Set `undelivered:true` only if the
agent never received the message. Retry normally brings `retry:true`
without a message. An undelivered message can instead return with its
original entry id.

With `limited:true`, [check](../../acp-client/src/limits.rs) each shell
command using `{session_id,command}`. ACP waits 5 seconds. A timeout
does not confirm the check. If limits are unavailable, explain why in
`limits_detail`.

## Pictures and files

Read [image blocks](../../harness/src/types/content.rs) as `mime,data`
(base64) with optional `attachment_id`. File blocks carry
`attachment_id,name,mime,size`. Fetch by `session_id,attachment_id`.
An image and file can share an id. Resolve them once. Replace
`@attachment(id="…")` with the file name if supported.
The [downloader](../../crates/attachment-download/src/lib.rs) reads
8 MiB pieces with a 30-second timeout. Explain missing files.

## Accounts

For a shared sign-in, set `account_family` to your id or a supported
shared family (`codex` or `antigravity`). Use the
[account owner contract](../../crates/harness-accounts) if you also
manage accounts.

Read `account:{id,source,family?,name?,why?}` on each turn. Run on that
account. Report a different actual account as `account:{id,why?}`.
Without a supplied account use the agent’s native sign-in.

## Sub-agents

For [delegated turns](../../harness/src/delegation.rs), declare both
`delegation` and `permissions`. Declare `delegation` only if your worker
holds a child to what its parent may do. Keep `parent_session_id` across turns.
Write the child’s reply before reporting its end.

Other agents can call the separate [task shortcut](../../acp-client/src/task.rs).
It takes `{task,session_id?,parent_session_id?,cwd?,model?,display?}`
and returns `{session_id,started}`.

## Background commands

Declare `background`. [List](../../provider-claude-code/src/cli/surface.rs)
by `session_id`. Return `{items,now_ms}` with stable job ids.
Read by `{session_id,id,after?,limit?}`. Return shell text by byte offset
or monitor events by sequence, plus `next,more,truncated`.

Stop by `{session_id,id}`. Return `{id,state,via}`. Acknowledge
`stopping` promptly. Report `stopped` or expose `stop_error`.
Increase each item’s `rev` and emit `on-changed` with the item,
`session_id,change,now_ms`. Keep revisions increasing across restarts.

## Context meter and compaction

Report `kind:"progress"` with `context:{used,size}` in tokens and both
ids. Include the latest reading at completion. Without one, the meter
stays empty or shows its last reading.

With `compact`, run `/compact` as an ordinary turn. Compact the agent’s
own context and report the new size.

## What ACP supplies

[ACP](../../acp-client/src/functions.rs) registers your functions,
checks the CLI, writes replies, handles Stop and reports completion.
Settings handles sign-in when the agent offers a supported method.

Answer `initialize`, `session/new` and `session/prompt` over standard
input and output. Send text through `session/update` with
`agent_message_chunk`. Support `session/cancel` for Stop.
Advertise models, options, image prompts and resume or load to get those
features. Send `usage_update` for the meter and `available_commands_update`
for slash commands.

For an agent that speaks [ACP v2](../../acp-client/README.md#acp-version-2),
set `"protocol": 2` in its entry so a plain text message can reach it while it works.
With v1, the default for custom entries, the message waits for the next turn.
**There is no background tray** for ACP entries.

## Coming

[#3011](https://github.com/iii-hq/workers/pull/3011) lets iii's own agent and
Claude Code give a chat away and take one. A worker declares `follows_chat_mode`
when it asks as the chat's permission mode says; where the next agent may ask
less, the person confirms the move first. The new worker reports `earlier` with
`harness::turn::report`, so the chat can say how the move went.

iii’s own tools for the agent. A worker can already register a key per chat with
`harness::chat-key::register`, so that iii knows which chat a call comes from
([#2733](https://github.com/iii-hq/workers/pull/2733)). The key opens nothing yet.

## Check it

[Set up the test workers and a scripted agent](../../crates/agent-contract/README.md). Run
`agent-contract --worker "/path/to/worker --fixture" --id pine --script contract.json`.
A successful reply reads `PASS  reply  One message, one reply, one end.`
The [Pine script](../../crates/agent-contract/examples/pine.json) also shows
how to check plan updates, token counts, usage limits, effort, pictures,
restarts, moving a chat and registering its key.
