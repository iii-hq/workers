# iii-activity

The shared crate of the **activity provider contract** of the local control plane. Every Rust
provider (harness, workflow, ide, browser, cron) and the `control-plane` worker depend on it by path:

```toml
iii-activity = { path = "../crates/activity" }   # from a worker folder
```

**The JSON is the contract, not this crate.** A Node (or any) worker becomes a provider by
registering the same functions and producing the same JSON by hand; the crate is the Rust way to do it.

## What a provider registers (prefix `<p>` = `manifest.provider`)

| Function | Required | Notes |
| --- | --- | --- |
| `<p>::activities::snapshot` | yes | carries the manifest in its `metadata` under `iii.activity_provider` |
| `<p>::activities::on-changed` | yes | **private** event function; its handler returns the event it is called with |
| `<p>::activities::command` | if any activity has an action | `stop`, `pause`, ..., `admit` (with `lease_id`) |
| `<p>::activities::respond` | if it publishes attention items with actions | |
| `<p>::activities::inspect` | no | local details only |
| `<p>::activities::start` | if a kind declares `start_input` | `{kind, project?, external_id?, input, order_id, by}`; `project` is absent for a conversation about the whole machine |
| `<p>::activities::message` | if an activity has the `message` capability | `{external_id, message_id, text, by}` -> `{status: completed\|refused, reason?}`; `message_id` is the idempotency key |
| `<p>::activities::transcript` | no | `{external_id, after?, limit?, newest?, before?}` -> `{messages: [{id, role: person\|agent, text, at, calls?}], cursor?, earlier?}`; never arguments or results. With `newest`, the last messages or the ones just before `before`; `earlier` is the next `before`, null at the beginning, absent from a provider that only reads forward |

`command`, `respond`, `inspect`, `start`, `message` and `transcript` refuse every caller that is not the worker registering
`control-plane::status` (`CallerCheck`, same check as the harness's `is_registrant`), with `FORBIDDEN`.

The control plane finds providers with `engine::functions::list` (metadata key `iii.activity_provider`,
`contract: 1`), **observes `on-changed` first** (`capture: [input]`, so the event arrives as
`{"input": <event>}`), then calls `snapshot`.

## The JSON

* `ActivityRecord`: `id = "<namespace>:<provider>:<kind>:<external_id>"` minted by the provider
  (`activity_id`), free-text `kind` and `capabilities`, `observed_state`, `process {pid, start_time, pgid?}`,
  `revision`, ms timestamps. Names and attributes hold only safe parts: never argv, env, URL, prompt, path.
* Event (`ProviderEvent`): `{instance_id, instance_started_at, seq, at, op, activity?, attention?, attention_id?,
  activity_id?}`; `op` is `upsert | attention_set | attention_clear | attention_approved | attention_denied |
  attention_answered | attention_left | attention_dismissed`, or
  `file_changed_by_the_fix | sent_by_the_fix`: what a fix did in `activity_id` with nobody asked: its press covers it, or a
  rule, a mode or a policy let it. That is
  one entry of the activity's history and changes nothing else; it never says which file. `seq` is +1 per event from 1 per instance and
  `activity.revision == seq`. Emit **after** committing your own state, and only if someone observes.
  `attention_approved` and `attention_denied` carry the `attention_id` alone: a person answered it, wherever they
  did. Send it when you know what they said, never for an item that a rule let through or that just ended.
  `attention_answered` and `attention_dismissed` say the same of a question, never what the answer was. Without one of
  the four, before the clear or after it, the item is shown as closed on its own. `attention_left` comes right before
  `attention_answered` when every question was left to the agent: an older control plane reads the second alone.
* Snapshot: request `{since_ms?, cursor?, limit?}`, response `{instance_id, instance_started_at, as_of_seq,
  activities, attention, cursor}`; `as_of_seq` is read before the page is built. `since_ms` only adds the
  activities that ended after it: every active one and every open attention item are always there, and the control
  plane closes an open item that a complete snapshot leaves out (it opens again if the provider sets it again).
* Command: `{command_id, activity_id, external_id, kind, action, args, keep_external_ids?, lease_id?, authority}`
  -> `{status: completed|accepted|refused|failed, reason?, message?}`.
* Respond: `{attention_id, action_id, input?, by: {origin, actor}}` -> `{status, reason?, message?, standing?}`.
  `standing` goes with the reason `not_open`: the decision that came first (`approved`, `ran` or `denied`), when it is
  known; `channel::decided_before` has its words. Inspect: `{activity_id, external_id, kind}` -> `{details}`.
* `origin` is `local`, `agent`, `cloud` or `channel` (the person answering in a paired channel: approvals and
  questions only).
* A kind may say `adoptable: false` (shown, never adopted: an agent open in a terminal). An attention action may
  carry `open: {page_id, context}`: the Console opens that page, and nobody calls `respond` for it.

## Execution Context

`ExecutionContext` is the baggage of W3C (`iii.activity.id`, `iii.activity.root`, `iii.project.id`,
`iii.session.id`, `iii.message.id`, `iii.workflow.run`, `iii.workflow.node`, `iii.started_from`,
`iii.started_from.ref`). `started_from` says where the work came from (`console`, `chat`, `terminal`, `slack`,
`telegram`, `email`, `whatsapp`, `kanban`, `cron`, `cloud`); only the provider that creates a root writes it in the
record (`context.started_from`), and the control plane gives children the value of their root. The `ref` is an
opaque id (a truncated SHA-256 of a channel's thread key, a ticket's activity id, an order id): never text. `current()` reads it,
`with_context(&ctx, fut)` sets it for `fut`, `spawn(fut)` keeps it (and the invocation scope) across
`tokio::spawn`, `ctx.child(activity_id)` acts as another activity. Work that outlives the invocation
must store the context in the provider's own record and restore it with `with_context`.

## Who wrote it

The harness writes in a chat too, as `user` messages, because the model has to read them. `harness_wrote(origin)`
tells them from the person's, by the origin of the entry in session-manager or in the harness's queue. Ask it wherever
the question is "did the person write?", and give a new note of the harness one of the marks in `src/notes.rs`.
`answer_entry_id(session, question)` is the entry that brings the answer to a `harness::ask`: `harness::ask::list` says
whether it was one of the options or the person's own words.

## Attention channels

`channel` is the contract of a messaging worker that carries "needs you" (Slack, Telegram, WhatsApp, e-mail).
`channel::register(iii, &ChannelManifest::new("slack", "Slack", "dm"), deliver, withdraw)` registers
`<c>::attention::deliver` (manifest under `iii.attention_channel` in its metadata) and `<c>::attention::withdraw`,
both for the control plane only. The control plane sends a `ChannelItem` (a closed list of keys: machine, project,
kind, severity, the kind's label, the function id of an approval, what a fix that asks to be sent to GitHub says of
itself (`asks`: the files only of a project whose names are shared, the agent's words only with Conversations on), a question's text only when the channel is set to
`answer`, actions). The worker calls `channel::pair` with a pairing code (`find_pairing_code`) that arrived through
the platform's authenticated entry, and `channel::reply` with what the person answered and who they are, as the
platform proved it. An answer refused as `item_closed` brings the same `standing`, when it is known.

`pair` says why (`by`): the worker's configuration (`config`), a message that came while it knew of nowhere to send
(`message`) or somebody asking (`request`: `/start`, or Connect in the Console). The person's Connect and Disconnect
reach the worker through the manifest's optional `connect` (`channel::register_connect`, `{connected}`): on
`false` it forgets where it sends at once, and until the next `true` nobody is who the channel sends to: it takes no
decision, and what anybody writes is a message for the person. On `true` a worker whose configuration says where calls
`pair` with `request`, and any other waits for a message, as a new channel. After a Disconnect the control plane takes
no `pair` until that Connect: it answers `paired: false` and no `sends_to`, which the worker reads as a Disconnect, and
`channels::destination` answers `disconnected: true`. `text` is the message that connects the channel, when nothing
else takes it.

Once a channel sends somewhere, no `pair` changes it: only the person does, in the Console. The answer is then
`paired: false` with `sends_to`, which the worker keeps as where it sends. A `request`, and a `config` that names a new
place, also ask the person: `pending: true`, and the worker answers that chat `channel::ACCEPT_FIRST` and nothing else.
When the person accepts it, or says another place, `connect` carries `sends_to`: the worker sends there from then on.
With `check` it is what the person typed: the worker answers the place it names, or `channel::unknown_destination`. With
`machine_name` it is news to that place, which hears it once.

`reply` says in `given_in` where the answer was given, by the id the channel sends to; without it, it is `sender.id`.
From anywhere but where the channel sends now it is refused as `not_destination` (`channel::CANNOT_ANSWER`), also for an
old message. `withdraw` with the outcome `moved` takes an item back from the old place without a word about it. A worker
that decides something by itself in a chat (an approval in an agent's thread) asks `channel::destination(iii, channel)`
who may.

What arrives while the machine, or only its control plane, is off is not lost: a worker confirms a message to its
platform (or moves its own mark) only when somebody took it. `channel::unreachable(&error)` says that a call never
reached the control plane, and `channel::report_again(&error)` that a report is to be made again (a control plane that
has just started answers `forbidden` for a few seconds). Reporting the same `message_ref` twice is safe. The worker's
`status` says in `read_since` (Unix ms) since when nothing is missing; without it, or when it is later than the moment
the machine went off, the control plane tells the person "Off from … to …" and names the channel.

## Admission

`admission::request(iii, AdmissionRequest)` asks `control-plane::resources::request` (1000 ms default)
and returns `Decision::Unavailable` when the function is missing, errors or times out: the provider then
proceeds and records `admission: "unavailable"`. `admission::release(iii, lease_id)` is best effort.
`command_parts(argv)` gives `basename(argv[0])` and `argv[1]` only when it is a plain word.

## Testing

`--features testing` adds `testing::FakeProvider` (N in-memory activities; `add`, `update`, `finish`,
`remove`; every update stamps `attributes.emitted_at_ms`). As a process:

```
cargo run --example fake_provider --features testing -- --url ws://127.0.0.1:49134 --provider fake --count 100
```

reads `add <n>`, `update <i|id>`, `finish <i|id>`, `remove <i|id>`, `list`, `quit` on stdin.
`tests/engine.rs` runs the contract against a live engine (`III_ENGINE_WS_URL`, `III_E2E_REQUIRE=1`).

## Hidden from agent catalogs

Every function `ProviderRuntime::register` creates (`snapshot`, `on-changed`,
`command`, `respond`, `inspect`, `start`) carries `metadata.internal = true`
(on `snapshot` next to the manifest), so the default `engine::functions::list`
does not offer them to agents. A reader that discovers providers lists with
`include_internal: true`.
