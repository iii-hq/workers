# Chat harnesses

Status: part 1, milestone M1 (the harness contract), built on 2026-12-02.
Decisions H1–H12 below; the product decisions (D1–D12) are the app's, in
`projects/chat-harnesses` of the app repository (`iii-hq/app`). Design canvas:
<https://claude.ai/artifact/RGa5ujRzVK9kXNt2Tef4a8> ("Chat multi-harness — ADE e
App").

Base: workers `main` at `5504e7e1f`.

## Why

The Chat, in the ADE and in the apps, runs every conversation in one loop: the
`harness` worker. Claude Code and Codex reach it only as model providers of
`llm-router`. Meanwhile the agent workers (`claude-code`, `codex`, `pi`,
`opencode`, `cursor`, `devin`) each run their own loop, with their own tools,
sign-in and sessions, and some already open sessions for one another
(`claude::task`, `pi::task`).

The Chat becomes a wrapper of harnesses. A harness is what runs a
conversation: the agent loop, its tools and its sign-in. A new conversation
asks which harness runs it (iii by default), every screen says which one does,
and iii stays in the middle: the session record, the approvals and the
orchestration between agents go through the engine.

This document is the contract that makes that possible without the ADE or the
apps knowing any harness by name: a session says which harness runs it, a
catalogue lists the harnesses with what each one can do, each harness lists
its own models, and `harness::send` refuses what it cannot run. Part 1 ships it with iii as the only harness. Part
2 adds Claude Code on top of it (the `claude-code` worker describing itself as
a harness, Anderson's change); part 3 the other agents and the delegation
between them.

## Goals and non-goals

Goals (part 1, M1):

- A session records its harness, fixed at creation, and `session::list`
  filters on it, old sessions included.
- One catalogue of harnesses, with a state and the composer controls each
  supports, that any agent worker can join by describing itself.
- The model list belongs to the harness: the Chat's model picker reads the
  harness's list, never llm-router directly.
- `harness::send` names the harness it runs, and refuses any other.
- Children an agent worker opens for another session are sub-agents in the
  list, like the harness's own.
- The model provider "Claude Code (subscription)" stops reading as a harness.

Non-goals (later parts):

- Running a conversation in another harness through `harness::send` (routing
  to `<namespace>::start`).
- One shared `AgentEvent` package with text and thinking deltas, permission
  requests and usage.
- Delegation rules between harnesses, child permissions answered in the
  parent, Take over (app milestone M5 for iii's children; part 3 across
  harnesses).
- An `acp-client` worker.

## What exists today

- `harness::send`, `harness::spawn`, `harness::stop`,
  `harness::on-turn-completed`: the iii loop. Sessions it creates carry
  `metadata.agent_profile`, children `metadata.parent_session_id` and
  `metadata.spawned_by: "agent"`.
- session-manager's `SessionMeta` has `kind` (fixed at creation) and free
  `metadata`; `session::list` filters on `status`, `kinds`, `roots` (no
  `metadata.spawned_by`) and a `metadata` subset.
- The assistant message stores `model`, `provider` and an optional `agent`,
  "the agent worker that produced this turn", absent on the harness's own
  turns.
- Agent workers mark the sessions they create with `metadata.agent`
  (`claude-code`, `pi`, `devin`). Their delegated children carry
  `parent_session_id` but no `spawned_by`, so `roots: true` lists them as
  top-level conversations.
- The informal agent contract: `<ns>::run`, `::start`, `::task`, `::stop`,
  `::status`, `::sessions::list`, and the feeds `<ns>::on-agent-event` /
  `<ns>::on-raw-event` (`message_complete`, `function_execution_start|end`,
  `turn_end`, `agent_end`), copied by each worker, without deltas or
  permission frames.
- `acp` is an ACP server only (editors into iii); the only ACP client is
  inside `cursor/src/cli.ts`.
- The Chat's model picker (the ADE's `models-catalog.ts` and
  `model-picker-catalog.ts`, the app's `RouterApi.kt`) reads llm-router
  directly: `router::provider::list` for the groups, `router::models::list`
  for the models (name, context window, efforts, vision, …), and observes
  `router::models::on-changed` and `router::provider::on-changed`. llm-router
  is the iii loop's model layer, so the picker only fits the iii harness.

## Decisions

| # | Decision | Why |
|---|---|---|
| H1 | A session's harness is a top-level `SessionMeta.harness` (a string), set by `session::create` / `session::ensure` only when they create the session, copied by `fork`, never changed. | Like `kind`: what runs a conversation cannot change under it (app D5), and a typed field is what `session::list` can filter on. |
| H2 | A session without `harness` runs in the harness its `metadata.agent` names, else in `iii`. session-manager, the harness and every client read it the same way. | Every session written before the field is iii's, except those the agent workers wrote, which already say which worker they are. Nothing migrates. |
| H3 | A harness id is a worker name: lowercase ASCII letters, digits and `-`, starting with a letter, at most 64 characters. `iii` is the harness worker's own loop. An agent worker uses the id it writes as `metadata.agent` (`claude-code`, not `claude`). | One id across the session, the catalogue and the message; display names live in the catalogue. |
| H4 | An answer's harness is its session's. The assistant message's existing `agent` field names the agent worker that produced it (absent on iii's turns); `model` and `provider` stay as they are. No new per-message stamp. | A conversation runs in one harness (H1), so a stamp per message would only repeat it. The footer "iii · Claude Opus 5.5" is the session's harness and the message's model. |
| H5 | The catalogue is `harness::harnesses::list` (internal), hosted by the harness worker: `iii` built in and first, then each harness an agent worker describes with `<namespace>::harness::describe`. | The harness worker is the one the Chat already talks to; a describe function per worker lets a harness join or leave with its worker, with no central list. |
| H6 | A harness's state is `ready`, `sign_in`, `install` or `soon`; only `ready` can start a conversation; a state the catalogue does not know reads as `soon`. | The four states the selector draws (canvas, Main board). A newer state never makes an older client offer something it cannot run. |
| H7 | A harness's capabilities are the composer controls it supports, each a boolean: `model`, `effort`, `profiles`, `attachments`, `compact`, `stop`. A control not named is not supported. | The composer is drawn from data (app D10): a new harness needs no client change, and a new control never shows on a harness that does not say it supports it. Where the models come from is not a capability: it is always the harness (H11). |
| H8 | `harness::send` takes `harness`. Only `iii` runs: another id is `unsupported_harness`, and `iii` for a session another harness runs is `harness_mismatch` (both `harness/rejected`). A send without it runs as before. | Part 1 changes no behaviour for today's callers, and a client that names the harness gets a clear error instead of iii's loop running inside another agent's session. |
| H9 | Every session the harness worker creates records `harness: "iii"`. Clients that create the session themselves before the first send (the ADE's draft) pass `harness` to `session::ensure`. | `ensure` applies fields only on creation (H1), so the creator is the one that can record it. |
| H10 | Agent workers mark a delegated child with `metadata.spawned_by: "agent"` next to `parent_session_id` (`claude-code`, `pi`, `devin`). | `roots: true` then leaves them out of the top-level conversations, like the harness's own sub-agents. |
| H11 | The model list belongs to the harness: `harness::harnesses::models { harness }` (internal) answers `{ harness, providers, models }` in the shape of llm-router's catalogue. `iii`'s is llm-router's, rows passed through; another harness answers `<namespace>::harness::models`. `harness::send` takes a row's `id` and `provider` as they are. | llm-router is iii's model layer, not the Chat's: a client that reads it directly only fits iii. The router's shape (groups, then models with their context window, efforts and vision) already carries what the picker draws, fits an any-provider harness (Pi, OpenCode) as well as a one-provider one, and keeps the clients' parsers; passing iii's rows through keeps every field the router adds. |
| H12 | `harness::harnesses::on-models-changed { harness, provider? }` tells a client to read a harness's list again. For `iii`, the harness worker forwards llm-router's `router::models::on-changed` and `router::provider::on-changed`. | The picker stays live (a provider signs in, a key is stored, a worker comes or goes) without observing llm-router. |

The provider rename: `provider-claude-code`'s display name is "Claude
(subscription)" (app D9). In the Chat, Claude Code is a harness; the provider
only serves Claude models on the subscription's sign-in. Its id stays
`claude-code`.

## Design

### 1. The session's harness (session-manager 1.4.0)

```typescript
type SessionMeta = {
  // …
  kind: SessionKind;
  harness?: string;   // "iii", "claude-code"; fixed at creation (H1)
  metadata?: Record<string, unknown>;
};

// session::create / session::ensure
{ …, harness? }          // a worker name (H3), else session/invalid_request

// session::list
{ …, harnesses?: string[] }   // harness ?? metadata.agent ?? "iii" (H2); [] matches nothing

// session::on-created
{ …, harness? }
```

`ensure` checks the id before it looks the session up, so a malformed one
fails the same way whether or not the session exists. An existing session
keeps its harness whatever a later `ensure` names.

### 2. The catalogue (harness 1.14.0)

```typescript
// harness::harnesses::list (internal)
{} -> {
  default: "iii",
  harnesses: Array<{
    id: string;            // H3
    name: string;          // on screen, at most 48 characters
    description: string;   // one line, at most 160
    worker: string;        // the worker that runs it
    state: "ready" | "sign_in" | "install" | "soon";
    detail?: string;       // what to do about the state, at most 200
    capabilities: {
      model: boolean;      // the model picker, from harness::harnesses::models
      effort: boolean; profiles: boolean; attachments: boolean;
      compact: boolean; stop: boolean;
    };
  }>;
}
```

`iii` answers `ready` and every control. The described
harnesses come after it, `ready` first, then `sign_in`, `install` and `soon`,
each by name. The list reads the registry snapshot the harness keeps
(`engine::on-functions-changed`), so a worker that registers or drops its
describe function shows or leaves on the next call.

### 3. Describing a harness (agent workers)

An agent worker that can run Chat conversations registers, as an internal
function:

```typescript
// <namespace>::harness::describe, e.g. claude::harness::describe
{} -> {
  id: string;              // H3; what its sessions record as `harness`
  name: string;            // "Claude Code"
  description?: string;    // "Its own loop, tools and subagents; your Claude sign-in"
  worker?: string;         // defaults to the namespace
  state: "ready" | "sign_in" | "install" | "soon";
  detail?: string;         // "Run claude login on this computer"
  capabilities?: { … };    // as in §2; missing controls are unsupported
}
```

It answers within 3 s and cheaply: the catalogue calls every describe function
each time the selector opens. One that fails, times out, names a malformed id,
`iii`, or an id another describe function already gave is left out (logged by
the harness).

A harness with `capabilities.model` also registers, in the same namespace:

```typescript
// <namespace>::harness::models, e.g. claude::harness::models
{} -> { providers: ModelGroup[]; models: ModelRow[] }   // as in §5
```

within 10 s. A harness with one provider answers one group (Claude Code:
`{ id: "anthropic", display_name: "Anthropic" }` and the models its CLI
takes); an any-provider harness (Pi, OpenCode) answers each provider it is
signed in to.

What a harness does with its sessions, for part 2 (the list grows with it):

- Runs a conversation on the `model` and `provider` a send names, as its own
  models list gave them.

- Records its sessions with `session::ensure { harness: "<id>" }`, and keeps
  writing `metadata.agent: "<id>"` while older session-managers run.
- Appends its answers with `agent: "<id>"`, `model` and `provider` on the
  assistant message (H4), and keeps `session::set-status` current.
- Links a child it opens for another session with `parent_session_id` and
  `spawned_by: "agent"` (H10).

### 4. Sending (harness 1.14.0)

```typescript
// harness::send
{ …, harness?: "iii" }
// harness/rejected {"code":"unsupported_harness","harness":"codex","supported":["iii"]}
// harness/rejected {"code":"harness_mismatch","session_id","harness":"claude-code","requested":"iii"}
```

The check on `harness` runs before anything is written, `/compact` included.
The mismatch is read from the `session::ensure` answer of a send that names
its session (a send with `options.require_existing_session` does not ensure,
and is not checked).

`model` and `provider` are a row of the harness's model list (§5), passed as
they are: the client never reads into them.

### 5. The model list (harness 1.14.0)

```typescript
// harness::harnesses::models (internal)
{ harness?: string } -> {        // iii when omitted
  harness: string;
  providers: Array<{             // ModelGroup: the picker's groups
    id: string;                  // what a model names as provider
    display_name?: string;
    available?: boolean;         // false: shown disabled (its worker is away)
    configured?: boolean;        // false: shown as a setup row
    default_model?: string;      // where a new chat starts
    default_thinking_level?: string;
    icon_svg?: string;           // a monochrome <svg>
    // …every other field of the row, passed through
  }>;
  models: Array<{                // ModelRow
    id: string;                  // harness::send's model
    provider: string;            // harness::send's provider
    display_name?: string;
    context_window?: number;     // the context meter's limit
    supports_thinking?: boolean;
    supports_thinking_off?: boolean;
    reasoning_efforts?: Array<{ effort: string; description?: string }>;
    supports_vision?: boolean;   // whether images can be attached
    // …every other field of the row, passed through
  }>;
}
// harness/rejected {"code":"unknown_harness","harness":"codex"}   not in the catalogue
// harness/dependency                                            the list failed or took over 10 s

// harness::harnesses::on-models-changed (event; filter on input.harness)
{ harness: string; provider?: string }
```

For `iii`: `router::provider::list {}` and `router::models::list {}` (chat
models), in the router's order (its best model first), every field kept, so
the ADE's and the app's parsers read them as they read the router's today.
For another harness: the catalogue finds the describe function that claims the
id, and calls `<namespace>::harness::models {}`; without `capabilities.model`
the list is empty. Rows without an `id`, or models without a `provider`, are
left out.

What stays on llm-router: the provider screens (keys, sign-ins, accounts)
configure iii's model layer, so the app files them under the iii harness
(app D15); the context meter's usage and autocompact read the router for iii
turns, as today. Another harness reports its window in its rows and its usage
in its events (part 2).

## Milestones

The app's project page holds the five milestones of part 1: M1 (this
contract), M2 (the ADE), M3 (Android), M4 (Apple), M5 (child sessions). Each is
tested on the ultracode engine, the Z Fold7 or the Mac mini before its pull
request.

## Validation

- session-manager: `cargo test` (unit tests for the reading and the id; BDD
  scenarios for `create`, `ensure`, `list { harnesses }` and `fork`; the
  schema goldens).
- harness: `cargo test --all-features` (the catalogue's order, states,
  clipping and refusals; the model list's rows, pass-through and lookup; the
  router events' provider; the send checks; `init_payload` naming `iii`; the
  `ensure` answer's harness; the schema goldens).
- claude-code, pi, devin: the child's `spawned_by` in their tests.
- On the ultracode engine: `harness::harnesses::list` answers iii alone; a
  new chat's session records `harness: "iii"`; `session::list { harnesses:
  ["iii"] }` lists the old chats too; `harness::harnesses::models {}` answers
  the router's providers and models, row for row.
- On a throwaway engine: a fake worker with a describe function shows in the
  list in each of the four states; its `<namespace>::harness::models` answers
  through `harness::harnesses::models`; a change in llm-router reaches an
  observer of `harness::harnesses::on-models-changed`.

## Open decisions

- Q1 (app): does the app get Settings › Harnesses in part 1, or only the
  selector?
- Q2 (app): does part 1's selector list the harnesses to come, greyed under
  "Coming soon", which would need catalogue entries for workers that are not
  installed (registry knowledge), or iii alone?
- Part 2: does `harness::send` route a conversation of another harness to
  `<namespace>::start`, so the clients keep one API, or do the clients call
  the agent worker? The canvas assumes the first.
- Part 2: another harness's model changes. The harness worker would observe
  each described worker's `<namespace>::harness::on-models-changed` and
  forward it; until then a client reads the list again when the picker opens.
