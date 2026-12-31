# harness architecture

Reference documentation for the `harness` worker — the durable, resumable
agent turn loop specified in
[tech-specs/2026-06-agentic/harness.md](../../tech-specs/2026-06-agentic/harness.md).
These documents are written to be sufficient on their own: a reader (human or
LLM) should be able to integrate against the harness without opening the
source. The golden schemas under
[../tests/golden/schemas/](../tests/golden/schemas) are the wire truth; this
prose explains how to use them.

## Document map

| Document | Audience | Read it when |
|---|---|---|
| [reactive-observers.md](reactive-observers.md) | Anyone wiring an event to an agent | An agent observes a function with `harness::observe`. Covers the full payload, args and filters, conditions, lifecycle, the timer, and why the harness intercepts the call. |
| [observer-bindings.md](observer-bindings.md) | Anyone changing the delivery path | You are touching `functions/observe.rs`, `functions/observer_deliver.rs`, `bindings/*`, or the spawn/send seam — the binding record, the delivery order, restarts and stored records. |

The worker [README](../README.md) is the operator how-to (install, config,
quickstart). The spec
[harness.md](../../tech-specs/2026-06-agentic/harness.md) is the design of
record — deeper on the loop mechanics (durability, idempotency, steering,
hooks) than the integration contract needs to be.

## The system in one paragraph

The harness is the thin worker that wires the other three into an agent loop:
take an incoming message, persist it, assemble a context, stream a completion,
run any function calls the model requests, and repeat until the turn stops —
all as durable, enqueued steps so a crash or restart resumes mid-turn. It owns
sequencing and nothing else. Consumers are deliberately thin: they **kick off**
a turn (`harness::send` / `harness::run`), **render** the conversation by
observing `session-manager`'s transcript events, and **react** to boundaries
(`harness::on-turn-completed`) and human-gated calls (approval-gate's
`approval::*` events). There is no `agent::events` firehose — the transcript
is the stream, and turn lifecycle rides discrete observable functions.

## The system in one diagram

```mermaid
flowchart LR
  consumer["consumer<br/>(chat UI / bridge / cron)"]
  subgraph harness [harness]
    entry["send / run / spawn"]
    loopStep["turn (durable step)"]
    events["on-turn-started / on-turn-completed"]
    hooks["hook::on-* (sync)"]
  end
  session["session-manager"]
  ctx["context-manager"]
  router["llm-router"]
  gate["approval-gate"]
  fns["iii functions"]

  consumer -->|"call harness::send / run"| entry
  entry --> loopStep
  loopStep -->|"append / update-message"| session
  loopStep -->|"assemble"| ctx
  loopStep -->|"chat"| router
  loopStep -->|"dispatch (agent_call)"| fns
  loopStep --> events
  loopStep -.->|"pre-call hold"| hooks
  hooks -.-> gate
  session -.->|"message-* / status-changed"| consumer
  events -.->|"on-turn-completed"| consumer
  gate -.->|"pending-created / resolved"| consumer
```

## Vocabulary

| Term | Meaning |
|---|---|
| **Turn** | One run of the loop for a session: one or more generate steps until the model stops, with a coarse `TurnStatus` (`running` / `awaiting_functions` / `completed` / `cancelled` / `failed`). |
| **Step** | One durable, enqueued `harness::turn` iteration: assemble → generate → dispatch. Re-enqueued until the turn finalises. |
| **Steering / merge** | A `harness::send` for a session that already has a running turn folds the new message into it instead of starting a second turn (the response carries `merged: true`). A person's message sent with `options.after_turn` waits for the end of the turn instead and gets one of its own; `harness::send_queued` sends it at once after all. It runs on the model it was sent with, or, sent with `options.model_follows`, on the one the person picked since (`harness::repick_queued`). |
| **Stop** | `harness::stop` ends the running turn and starts no other. In iii's own loop a message that already waited in the queue is held when its client can show that (`options.hold_on_restart`), else it goes to the transcript without an answer, and so does an agent's or an observer's, whenever it came. In a chat another harness runs, all that waits is held, whoever sent it and with or without that option, because the end of the turn would start the next message; only what the harness's own worker sent goes on. A person's message that comes after the stop gets the next turn, unless another stop follows it. One that came before is stopped too, also when its send has not started its turn yet: that turn starts stopped. |
| **Held in the queue** | A queued message no turn reads (not the `held_message` card, which is another session's message waiting for approval). A message sent with `options.hold_on_restart` is held when the harness starts again, or its turn is stopped, while it still waits. In a chat another harness runs, every stop holds what waits, also without the option, and so does an agent stopped in its own terminal, or one that ends its turn at the person's no, when its worker reports `stopped_by: "person"`. `harness::resume_queued` or the person's next message releases it. One the agent did not confirm (`harness::send_queued`) is held until the person sends it again, and one the person has open to edit (`harness::hold_queued`) until they are done. |
| **Dispatch policy** | The fail-closed `options.functions.allow` / `deny` globs deciding which functions the model may call. Absent or empty `allow` → a plain chat loop. Ask-mode turns are additionally capped at the configured default policy (`default_functions`). |
| **Exposure mode** | How allowed functions reach the model: one generic `agent_call` schema (default) or one schema per allowed function (`native`). |
| **Output contract** | The turn's deliverable: free `text` (default) or `json` validated against a schema; the result rides `harness::on-turn-completed` and `harness::run`. |
| **Hook** | A synchronous extension point (`harness::hook::on-*`) a sibling observes to veto / hold / mutate in-path. Hook *logic* lives in the sibling, never the harness. |
| **Pending / parked** | An approval/hook hold checkpoints `pending`; the turn parks and `harness::function::resolve` resumes it later. Delegation never parks; approvals still can. |
| **Sub-agent** | A child turn in a child session, started fire-and-forget by `harness::spawn` from a parent turn. Its end notifies the parent through a harness-owned child report (`harness::child-report`): its final reply, or only a failure when the parent observed for itself in that turn. Workers observe its `harness::on-turn-completed`. |
| **Terminal turn** | `harness::on-turn-completed` carries `terminal: bool` — `false` while the session is still observing (it owns a one-shot observer that notifies it), meaning a later turn in the same session carries the real outcome. A turn that was then stopped completes a second time with `terminal: true` when its last observer is gone, because no later turn will. Consumers finalize a logical exchange only on `terminal: true`. |
