# Chat harnesses

Status: part 1, milestone M1 (the harness contract), built on 2026-12-02.
Part 2 (running a turn in another harness, harness 1.15.0), built on
2026-12-03 with the `acp-client` worker as its first harness. Decisions
H1–H19 below (H13–H19 in Part 2); the product decisions (D1–D12) are the
app's, in `projects/chat-harnesses` of the app repository (`iii-hq/app`).
Design canvas: <https://claude.ai/artifact/RGa5ujRzVK9kXNt2Tef4a8> ("Chat
multi-harness — ADE e App").

Base: workers `main` at `5504e7e1f` (part 1), `c1075d0bc` (part 2).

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
its own models, and `harness::send` refuses what it cannot run. Part 1 ships
it with iii as the only harness. Part 2 runs a turn in another harness through
`harness::send`, with the `acp-client` worker as the first one; Claude Code
and the other agent workers join the same way (section 10). Part 7 adds the
delegation between harnesses: an iii agent's sub-agent in another harness. Part 8
gives a conversation in Claude Code a side chat, typed or spoken in real time.

## Goals and non-goals

Goals (part 1, M1):

- A session records its harness, set at creation and changed only by
  `harness::switch` (H1), and `session::list` filters on it, old sessions
  included.
- One catalogue of harnesses, with a state and the composer controls each
  supports, that any agent worker can join by describing itself.
- The model list belongs to the harness: the Chat's model picker reads the
  harness's list, never llm-router directly.
- `harness::send` names the harness it runs, and refuses any other.
- Children an agent worker opens for another session are sub-agents in the
  list, like the harness's own.
- The model provider "Claude Code (subscription)" stops reading as a harness.

Non-goals (later parts):

- Running a conversation in another harness through `harness::send`. Part 2
  does it, through `<namespace>::harness::turn` (sections 6 to 9), not
  `<namespace>::start`.
- One shared `AgentEvent` package with text and thinking deltas, permission
  requests and usage.
- Delegation rules between harnesses, child permissions answered in the
  parent, Take over (app milestone M5 for iii's children; part 7 starts an
  iii agent's sub-agent in another harness, whose permission questions go to
  the person).
- An `acp-client` worker. Part 2 ships it.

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
| H1 | A session's harness is a top-level `SessionMeta.harness` (a string), set by `session::create` / `session::ensure` only when they create the session, copied by `fork`, and changed only by `session::set-harness`, which `harness::switch` calls between turns after the old agent released the chat. | A send never changes what runs a conversation (app D5); moving it is one explicit operation that first ends the old harness's turn state. A typed field is what `session::list` can filter on. |
| H2 | A session without `harness` runs in the harness its `metadata.agent` names, else in `iii`. session-manager, the harness and every client read it the same way. | Every session written before the field is iii's, except those the agent workers wrote, which already say which worker they are. Nothing migrates. |
| H3 | A harness id is a worker name: lowercase ASCII letters, digits and `-`, starting with a letter, at most 64 characters. `iii` is the harness worker's own loop. An agent worker uses the id it writes as `metadata.agent` (`claude-code`, not `claude`). | One id across the session, the catalogue and the message; display names live in the catalogue. |
| H4 | An answer's harness is the one that wrote it. The assistant message's existing `agent` field names the agent worker that produced it (absent on iii's turns); `model` and `provider` stay as they are. No new per-message stamp. | After `harness::switch` a chat holds replies of more than one harness, and `agent` already tells them apart; a reply whose `agent` differs from the chat's harness names that harness in its footer. |
| H5 | The catalogue is `harness::harnesses::list` (internal), hosted by the harness worker: `iii` built in and first, then each harness an agent worker describes with `<namespace>::harness::describe`. | The harness worker is the one the Chat already talks to; a describe function per worker lets a harness join or leave with its worker, with no central list. |
| H6 | A harness's state is `ready`, `sign_in`, `install` or `soon`; only `ready` can start a conversation; a state the catalogue does not know reads as `soon`. | The four states the selector draws (canvas, Main board). A newer state never makes an older client offer something it cannot run. |
| H7 | A harness's capabilities are the composer controls it supports, each a boolean: `model`, `effort`, `profiles`, `attachments`, `compact`, `stop`. A control not named is not supported. `switch_from` and `switch_to` (`harness::switch`: a chat can leave or enter the harness between turns) are capabilities too, not composer controls. | The composer is drawn from data (app D10): a new harness needs no client change, and a new control never shows on a harness that does not say it supports it. Where the models come from is not a capability: it is always the harness (H11). |
| H8 | *Superseded by H13–H14 (Part 2): another harness now runs when it is routable.* `harness::send` takes `harness`. Only `iii` runs: another id is `unsupported_harness`, and `iii` for a session another harness runs is `harness_mismatch` (both `harness/rejected`). A send without it runs as before. | Part 1 changes no behaviour for today's callers, and a client that names the harness gets a clear error instead of iii's loop running inside another agent's session. |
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
  harness?: string;   // "iii", "claude-code"; set at creation, changed only by harness::switch (H1)
  // the harnesses that ran it before, each once, last run last, at most 8; written by set-harness
  earlier_harnesses?: { harness: string; message_count: number }[];
  metadata?: Record<string, unknown>;
};

// session::create / session::ensure
{ …, harness? }          // a worker name (H3), else session/invalid_request

// session::list
{ …, harnesses?: string[] }   // harness ?? metadata.agent ?? "iii" (H2); [] matches nothing

// session::on-created
{ …, harness? }

// session::set-harness (internal)
{ session_id, harness, unset?: string[] } -> { meta }   // harness::switch calls it (H1)

// session::on-meta-updated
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
    mark?: string;         // the provider mark that stands for it, by provider id (H20)
    icon_svg?: string;     // its own mark: one monochrome <svg>, at most 32 KiB (H20)
    capabilities: {
      model: boolean;      // the model picker, from harness::harnesses::models
      effort: boolean; profiles: boolean; attachments: boolean;
      compact: boolean;    // /compact; a foreign harness gets it as the turn's message (H21)
      stop: boolean;
      switch_from: boolean; switch_to: boolean;  // harness::switch (H7)
      accounts: boolean; retry: boolean;         // H22, H23
      steer: boolean;      // a send while a turn runs goes into that turn (H24)
      background: boolean; // <id>::background::* lists its background shells and monitors (H26)
      permissions: boolean; // permission cards v2 and <id>::permissions::* (H27–H31)
      delegation: boolean;  // its worker runs an iii agent's sub-agent clamped (H32); iii: false
      side_chats: boolean;  // its conversations have side chats, by <id>::permissions::check (H34, H38)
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
  mark?: string;           // "claude-code": the provider whose agent it runs (H20)
  icon_svg?: string;       // its own monochrome <svg>, when the apps carry no mark for it (H20)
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
its session; a send with `options.require_existing_session` does not ensure,
and instead re-reads the stored harness under the session lock, so a send that
lost a race with `harness::switch` is refused.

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

## Part 2: running a turn in another harness (harness 1.15.0)

A conversation now runs in the harness its session records. The harness
worker keeps the turn (its record, idempotency, the queue, the status, the
turn events, `status` and `stop`); the worker that owns the harness runs the
agent and writes everything the agent says. The clients call `harness::send`,
`harness::stop` and `harness::status` as for iii and observe the same events.
The first such worker is `acp-client` (`acp-client/README.md`): each Agent
Client Protocol agent it is configured with is a harness `acp-<key>`.
Such an agent can call iii functions with the `iii` command line tool: the
worker sets `III_URL` to its engine in the agent's environment and, on the
first prompt of a new agent session, adds a note on how to use `iii call`,
which iii's transcript does not keep. There is no access policy on those
calls (H18 binds iii's own agents, not these): `iii_cli` and `III_URL` decide
only what the agent is told and which engine its shell addresses by default.
An agent with a shell on this machine can pass `--engine` or unset
`III_URL`, so it can reach any engine this machine can connect to; an
`rbac-proxy` address is a policy only where the agent cannot reach the
engine's own listener. A worker whose own engine URL may carry a credential
(userinfo, a path, a query or a fragment) sets no `III_URL` for its agents and sends no note.

| # | Decision | Why |
|---|---|---|
| H13 | The harness of a send is the request's `harness`, else the session's stored `SessionMeta.harness`, else iii. The stored field is read raw, without the `metadata.agent` fallback. | Closes the hole in section 3. Sessions that agent workers wrote before (`metadata.agent` only) keep today's behaviour until their worker joins. The harness's session client has no reader for the raw field today (`meta()` is private, `ensure()` answers it with the fallback applied, `clients/session.rs:424-464`, `:583-591`), so it gains one. Every path that starts an iii turn on an existing session refuses a foreign one explicitly: `send`, `send::inject` (`send.rs:971`, safe today only because it needs a `TurnRecord`) and `send::deliver` from spawn (`subagent.rs:836`). |
| H14 | A harness is routable when its describing namespace also registers `<ns>::harness::turn`, and only from the namespace its id names (`acp-<key>::` for `acp-<key>`). The harness worker keeps a map from harness id to namespace, filled by catalogue reads and dropped when the registry changes; a miss costs one catalogue read. A description of another namespace's id stays in the list, as in part 1, but is never routed: `claude::` describing `claude-code` is list-only, and when the self-named namespace also describes the id, the list shows that one. | A send never calls every describe function, and no other registrant can take a harness's conversations, Stop or card answers by describing its id. |
| H15 | The harness worker owns a foreign turn's record: idempotency, session creation, the user message, the turn id, the queue, `set-status`, the turn events, `status` and `stop`. The owning worker owns the agent and writes everything the agent says. | One implementation for every client and every harness. Two writers never append at the same time: the harness appends only between turns (and, since H24, the message a steerable worker took into its turn). |
| H16 | The owning worker reports the end of a turn with `harness::turn::report`. A turn the harness already finalized answers `stale`: the worker then cancels the agent's prompt, stops its process if the cancel is not honoured in 10 s, and writes nothing more for that turn. | The event functions are private to the harness, and a stopped turn must stay stopped. |
| H17 | A foreign turn always ends: by its report, by Stop (finalized by the harness after 15 s without a report), or by the harness when `<ns>::harness::turn` has been out of the registry for 30 s. | Goal 5. |
| H18 | A send from an iii agent to a foreign harness is refused, and agents cannot call `*::harness::turn`, `*::harness::cancel`, `*::harness::answer`, `*::harness::release`, `harness::turn::report`, `harness::ask::open`, `harness::switch`, `session::set-harness` or `harness::handoff::*`. Both are enforced where the harness dispatches an agent's call (`agent_call_forbidden` and its call sites, `observe.rs:297`, `:380`, `:447-475`, `:869`, `:1624`), not inside `send`: an agent's send to another session reaches the handler as an ordinary direct call, so `send` cannot tell it from a client's. The check gains suffix matches for the four worker functions, and for `harness::send` it reads the target session's stored harness and the request's `harness`. | An iii agent must not drive an agent that runs with its own permissions. Delegation is part 7: a sub-agent there (H32), which keeps this rule (the send's refusal points at it). |
| H19 | The owning worker opens a question card with `harness::ask::open`; the answer goes to `<ns>::harness::answer`, never into a new turn. | D2. A permission answer is a reply to a pending request, not a prompt. Claude Code does not take a hook's answer for a tool that asks the person each time (claude-artifacts' `read_all_comments`, 2.1.346): provider-claude-code then gives the person's answer in the terminal's dialog, never one of its own, and a denial's words become their next message. |
| H20 | A harness may name its icon in its description: `mark`, the id of a provider mark the clients carry (`claude-code` for a harness that runs Claude Code), and `icon_svg`, its own monochrome `<svg>` (llm-router's rule for a provider's: an `<svg>` document of at most 32 KiB). A client draws the mark it carries for `mark`, else its own map by harness id, else `icon_svg`, else its fallback; the brand colour follows the mark. The harness drops a malformed field and keeps the harness listed. | The composer is drawn from data (app D10): before this, each client picked a harness's mark from its own map by id, so a new harness (`claude-tmux`) showed the fallback until every app shipped a new map. A named mark keeps the brand colour a raw SVG cannot carry. |
| H21 | `/compact` sent to a foreign harness whose capabilities name `compact` goes to it as the turn's message, like any prompt; its agent compacts its own conversation. To a harness that does not name it, the send is refused with `unsupported_by_harness` as before. `harness::compact` (the function) stays iii's. | An agent with its own context (Claude Code's `/compact`) can be asked from the Chat's `/` menu and the apps' composer as in iii, and the capability means the same in every harness. |

The decisions are copied from the acp-client design, whose references they
keep: "the hole in section 3" is part 1's send without `harness` to a session
another harness runs, which ran iii's loop on it; "Goal 5" is that a foreign
turn always ends; "D2" is that no permission question goes to the approvals
screen, only to the Chat's question card. The file and line references are
the code as the design read it, before Part 2.

An ACP agent's permission request becomes that question card, unless
`acp-client` allows it by itself. By default the chat's permission mode decides
(`approval::get-settings`, read per request): on Full the request is allowed,
on Manual and Auto, or with no answer from approval-gate, it is a card. The
`acp-client` entry's `auto_allow` overrides that for every chat: `true` allows
each request, `"edits"` reads and file changes in the chat's folder, `false`
none, and a value it does not know reads as `false`. Where every request is
allowed, the worker answers each one made during a turn at once with its first `allow_once`
option, else its first `allow_always` option, and opens no card: the agent
then acts with no approval from iii, as in its own `auto` mode. The setting
is read per request, and a re-read of the entry that fails turns it off. A
request with no allow option takes the usual path: a card, or declined when
it cannot be one. A request that comes while a card is open waits for its
own. A request made while the worker
probes the agent or replays a loaded session is answered `cancelled`, as it
is with the setting off.

An agent's form question (ACP `elicitation/create`, form mode) becomes the
same question card, and `auto_allow` never answers it. A question the person
never sees (it cannot be a card, a card is already open, or the turn was
stopped) is answered `cancel`, and a dismissed card, or an answer that
skips a required choice, `decline`. The agent can
take a question or a permission request back with `$/cancel_request`, which
withdraws its card. The agent's `plan` updates show as one item per turn. An
agent that advertises `auth/status` is asked whether it is signed in when it
is probed. A first message that starts with `/` goes without the iii note.
Claude Code runs through its ACP adapter, documented in
`acp-client/README.md` (until 2026-12-13: see the note at the end of this
section).

An agent's command is looked up on the agent PATH: the worker's own `PATH`,
then the absolute folders the person's login shell adds (read once at boot
while `login_shell_path` is on, and again when it is turned off and on), then
the usual install folders that belong to the person or to root and that no
group or other account can write to. With `auto_detect` on (the default),
each agent CLI of the worker's table of known ones that is found on the agent
PATH is a harness `acp-<key>` too, started once to probe it and run by the absolute
path it was found at. The person's entry wins: one with the same key replaces
the built-in, and one that runs the same command under another key hides it.
Nothing is downloaded, with one exception. Claude Code speaks ACP through its
adapter, `claude-agent-acp`. With `claude` and `npx` on the agent PATH and no
adapter, the worker runs
`npx --prefix=<prefix> -y @agentclientprotocol/claude-agent-acp@0.114.0`
(a pinned version; `<prefix>` is the folder above `npx`'s, so npm reads no
project config from the working folder). At its first start npm downloads the
adapter and its own Claude CLI, with no question asked; the person's `claude`
only shows that Claude Code is installed. Installing the adapter, turning the
`claude` built-in off or `auto_detect: false` avoids it. For this form the
command that counts is `claude-agent-acp`, not `npx`: an entry that runs the
adapter (by that name or its earlier ones, by its package in `args`, or with
`CLAUDE_CODE_EXECUTABLE` in `env`) hides the built-in, and another `npx`
entry does not.
Detection never writes the configuration entry.
Every 5 minutes the worker applies its entry again, so the built-ins follow
the agent PATH (a CLI installed or removed since), and probes again each agent
that is not ready and has no running process or turn, except a built-in that
failed its probe and whose file has not changed (for Claude Code through
`npx`, the file of `claude`).

> **Note, 2026-12-13.** acp-client no longer runs Claude Code. The `claude`
> built-in, its `npx` fallback and the tracking of Claude Code's background
> shells and monitors (`acp-client::background::*`) are removed. An entry that
> runs Claude Code's ACP adapter is refused under any key, with a warning and
> an issue in `acp-client::agents::list`. Claude Code is now the `claude-code`
> harness of the provider-claude-code worker (H22, H23). The text above is kept
> as it was designed.

### 6. Sending to another harness

```typescript
// harness::send: same request and response
// harness/rejected {"code":"unsupported_harness","harness"}          nobody describes the id
// harness/rejected {"code":"harness_unavailable","harness"}          described, but <ns>::harness::turn is not
//                                                                    registered, or the session's worker is gone:
//                                                                    "Fake is not available: the fake worker is not running."
// harness/rejected {"code":"harness_mismatch","session_id","harness","requested"}
//                                                                    the request names another harness than the session's
// harness/rejected {"code":"unsupported_by_harness","harness","what":"compact"}   /compact on a foreign harness
//                                                                    whose capabilities do not name compact (H21)
// agent_send_unsupported                                             an iii agent's send to a foreign harness (H18),
//                                                                    refused where the harness dispatches the agent's call;
//                                                                    its message points at harness::spawn {harness} (H32)

// harness::stop, harness::status: answer a foreign turn from its record (§8)
// harness::compact, and harness::retry on a harness without `retry` (H23):
//   harness/rejected {"code":"unsupported_by_harness","harness","what"}
```

A foreign send uses `session_id`, `message`, `model`, `provider`,
`idempotency_key`, `session` (title, metadata, kind), `harness`,
`options.thinking_level`, `options.require_existing_session` and
`options.metadata.fs_scope.root`, and since Part 9 `options.system_prompt`
(where the harness declares `instructions`) and an `options.functions` that asks.
Every other option belongs to iii's loop and is ignored. The rejections reach
the person as the Chat's send-failure row, so their messages are written for a
person.

### 7. What the owning worker registers

Each function internal (`metadata.internal: true`), in the namespace of its
describe function:

```typescript
// <ns>::harness::turn: start one turn; answers within 10 s, runs the turn in the background
{ session_id, turn_id, harness,
  message?,           // the user AgentMessage the harness appended; absent on a retry
  user_entry_id?,     // absent on a retry
  retry?: true,       // harness::retry (H23): no new message, continue the conversation
  model?, provider?,  // a row of the harness's own model list, as the send named them
  thinking_level?,
  cwd?,               // options.metadata.fs_scope.root of the send, else the session's metadata.fs_scope.root,
                      // else the harness's default_filesystem_root; a session the send creates stores it
  account?: { id, source: "session" | "project" | "global" },
                      // a harness with `accounts` (H22): the tmux Claude Code account the turn runs on;
                      // absent when no tmux runs accounts
  skip_permissions?: { on, source: "project" | "global" | "unresolved" },
                      // the `claude-code` harness only, on every turn (on: false included): whether Claude
                      // Code skips its permission prompts. The conversation's project (a sub-agent's or a
                      // side chat's is its root conversation's) when its mode is on or off (an unknown
                      // mode is off), else the Chat settings' claude_code.skip_permissions; unresolved
                      // (on: false, a warning logged, the turn still starts) when the metadata or the
                      // projects cannot be read. Absent: an older harness
} -> { accepted: true }
// Answered once the worker has recorded the turn, before the agent starts. An error, a timeout or an
// answer without accepted: true means the turn did not start: the harness ends it as failed.

// <ns>::harness::cancel: stop the running turn; nobody waits on it
{ session_id, turn_id } -> { cancelling: boolean }

// <ns>::harness::answer: a question card's answer (H19), within 10 s
{ session_id, turn_id, question_id, answers, answer_text, dismissed } -> { delivered: boolean }
// answers is [] for a dismissal. Only delivered: true settles the card as answered; false, an error or a
// timeout settles it as not delivered. It never falls back to a send.

// <ns>::harness::steer: a harness with `steer` (H24): a send while the turn runs, into that turn; within 3 s
{ session_id, turn_id, harness,
  message,            // the user AgentMessage, as a turn gets it (attachments included)
  user_entry_id,      // the entry the harness appends for it once the worker takes it
} -> { accepted: boolean, reason?: string }
// Answered before the worker hands the message to its agent. Only accepted: true takes it: the harness
// then appends it and answers the send merged: true. false, an error or a timeout leaves it to the queue.

// <id>::background::list | read | stop | on-changed: a harness with `background` (H26): the
// conversation's background shells and monitors, with acp-client 0.1.9's wire (Part 5)

// <ns>::harness::release: give up the chat before harness::switch moves it, within 15 s; busy answers at once
{ session_id } -> { status: "released" } | { status: "busy", reason: "turn" | "subagent" }
```

### 8. What the harness worker registers

```typescript
// harness::turn::report (internal)
{ session_id, turn_id,
  kind: "progress" | "completed",
  status?: "completed" | "cancelled" | "failed",   // kind completed; absent means completed
  stopped_by?: "person" | "switch" | "agent",      // status cancelled without harness::stop: after "person" what
                                                   // waits is held; after "switch" (the worker moves the chat to
                                                   // another account), "agent" (it ended its turn by itself) and
                                                   // without the field the queue goes on
  reason?, result_error?,
  error_kind?: "auth_required" | "agent_exited" | "agent_stalled" | "worker_restarted",
  context?: { used: number, size: number },        // tokens in the window, the window
  failure?: { code, retryable, details? },         // status failed: what harness::status answers as the
                                                   // turn's failure (H22); the worker still writes its message
  undelivered?: boolean,                           // status failed: the worker failed before it handed the
                                                   // message to its agent; a retry hands it over again (H23)
} -> { ok: true } | { ok: false, stale: true, live_turn_id?: string }
// progress keeps the context window; completed ends the turn once (below).
// A turn that is not the session's running one, or a session that is gone, answers stale.
// harness/rejected {"code":"not_foreign_session","session_id"}    a session that runs in iii

// harness::ask::open (internal)
{ session_id, turn_id, question_id, request: AskRequest } -> AskResponse   // status "awaiting_answer"
// harness/invalid_request                                           the request is not a valid card, or names expires_in_min
// harness/rejected {"code":"stale_turn","session_id","turn_id"}     not the session's running turn
// harness/rejected {"code":"not_foreign_session","session_id"}      a session that runs in iii
// harness/rejected {"code":"ask.question_id_taken","session_id","question_id"}  the id is another card already
// harness/rejected {"code":"ask.question_closed","session_id","question_id"}    the same card again, no longer open
// The same open again (same turn, questions, about, object) answers the stored card while it is open.

// harness::handoff::render (internal)
{ session_id, before_entry_id } -> { text: string, omitted: { count, from_entry_id, to_entry_id } | null } | null
// null: nothing on the path before before_entry_id. count is rendered items; the ids are entry ids.
// No caller check (session::messages returns the same data) and no session lock.
// Fails only when session::messages fails; an unreadable ask store renders "no recorded answer".

// harness::switch (internal): move a chat to another harness between turns
{ session_id, harness } -> { session_id, from, to }   // target_unavailable, target_cannot_switch {session_id, to}; switch_refused {reason, session_id, from, to}
```

The engine gives no worker identity a function can trust
(`_caller_worker_id` is a connection id), so these two checks and H18 are the
whole guard. All four request types accept the keys the engine injects
(`_caller_worker_id`).

### 9. The turn record, and how a turn ends

One row per session in the state scope `harness_ext_turn`, written only by
compare-and-set:

```typescript
{ session_id, turn_id, harness, namespace,
  name, worker,                // as described, for messages a person reads
  status: "running" | "completed" | "cancelled" | "failed",
  stopping: boolean, started_at, last_report_at?,
  context?: { used, size },
  model?, provider?, thinking_level?, cwd?,   // the turn's inputs
  reason?, result_error?,
  accounts?, retry?, steer?,   // the harness declared them when the turn started (H22, H23, H24)
  account?: { id, source, project_id? },      // the turn's Claude Code account, or the pinned one that is gone
  skip_permissions?: { on, source },          // a claude-code turn's, as its payload carried it (verbose status)
  failure?: { code, retryable, details? } }   // a failed turn's failure: decided by the harness, or reported
```

The last turn's row stays after it ends, so `harness::status` answers between
turns. iii's `TurnRecord` and loop never see it.

A send, under the session's lock (taken before the idempotency read): a known
idempotency key answers the first response again; then `session::ensure` (or
`create`) with `harness: <id>`. While a turn runs, the message becomes a
durable queue row carrying its own model, provider, thinking level and
folder, `harness::on-message-queued` fires and the answer says
`queued: true`; nothing is appended. A turn whose harness declared `steer`
is offered the message first (H24). Otherwise the harness appends the user
message, writes the running record, sets the session `working` ("waiting for
<name>"), emits `harness::on-turn-started` and calls `<ns>::harness::turn`.

A turn ends once, under the same lock: by a `completed` report, by the Stop
deadline, by a failed start, or by the liveness check.

- The record takes its terminal status.
- `session::set-status`: `done` for completed, `done` with reason `stopped`
  for cancelled, `error` with the reason for failed.
- Cancelled: the stop notice `e_<turn>_stopped`, in iii's shape. A failure
  the worker did not write itself (failed start, worker gone): the error
  notice `e_<turn>_error` with the reason. An end without the worker also
  withdraws its open question cards.
- `harness::on-turn-completed`, with `terminal: false` while messages are
  queued, then the oldest queued message starts the next turn, one message per
  turn; `terminal: true` when none are.

`harness::status` answers from the record: `turn_id`, `status` (a turn being
stopped reads `running`), `open_asks`, `result_error`, `stop_reason`,
`failure` on a failed turn that has one, and when verbose `queued`, the
`account {id, source}` and a context snapshot with `total = used`,
`usable = size`, `free = size - used`. `harness::stop` reads the record first,
sets `stopping`, calls `<ns>::harness::cancel` without waiting, and arms the
Stop deadline. What waits in the queue then is held, whoever stopped the turn:
no message from before a stop runs by itself, except what the harness's own worker
queued, work its agent already runs. The person's next message takes
the held ones along, and so does `harness::resume_queued`.

The timers:

| What | How long |
|---|---|
| `<ns>::harness::turn` accepts a turn | 10 s, then the turn ends as failed |
| Stop deadline: a stopped turn without a report ends as cancelled | 15 s |
| `<ns>::harness::cancel` may take | 10 s (logged only) |
| `<ns>::harness::answer` may take | 10 s, then the card is not delivered |
| `<ns>::harness::steer` takes a send into the running turn (H24) | 3 s, then the message is queued |
| `<ns>::harness::turn` out of the registry before its running turns end as failed ("<name> stopped: the <worker> worker is not running.") | 30 s |
| The liveness pass | at boot, on every registry change and started foreign turn, and once a minute |

The liveness pass also settles a `working` foreign session that has no
running record: a terminal record's status is written again, and without a
record it ends as `error` ("This conversation's turn was lost: the harness
has no record of it."). The iii repair leaves foreign sessions alone.

### 10. What it costs another worker to join

`claude-code` registers `claude::harness::describe`, `::models`, `::turn` and
`::cancel` (wrapping its `start` and `stop`), describing the id `claude` (the
id must be the namespace, H14), keeps writing its assistant
transcript, stops appending the user prompt (`session-writer.ts:119`; the
harness now does) and calls `harness::turn::report` at the end. It gets
idempotency, the queue, status, events and stop from the harness.

## Part 3: Claude Code accounts in another harness (the harness release after 1.16.2)

The tmux worker holds the person's Claude Code accounts, and iii's loop runs
a `claude-code` turn on one of them (chat-projects phase 4): the
conversation's `metadata.claude_account`, else its project's pinned account,
else the account tmux makes global (D139). The Chat's account row, its usage
limit card and "Continue in" (`harness::retry`) are drawn for those
conversations. A worker that runs Claude Code itself as a harness
(provider-claude-code's `claude-code`, the interactive CLI in background
sessions) spends the same accounts, so it declares two more capabilities.

| # | Decision | Why |
|---|---|---|
| H22 | A harness that declares `capabilities.accounts` gets each turn's account in `<ns>::harness::turn` as `account {id, source}`, resolved by the harness exactly as D139 resolves a conversation's (sub-agents and side chats are iii's, so a foreign session is a plain conversation), on every turn that starts: a send, a queued message, a notification, a retry. With no tmux running accounts there is no `account`. A pin to an account tmux no longer has fails the turn before the worker is called, with the error notice `harness.unknown_account` (`details {account}`, not retryable, phase `pre_turn`); accounts tmux or the projects cannot answer for (asked twice, 500 ms apart) fail it with `harness.accounts_unavailable` (retryable). Both notices take the iii loop's shape. The record keeps the account, `harness::status` shows it (verbose) and `harness::on-turn-started` carries it. A worker that ends a turn on the account's usage limit reports `failure {code: "llm.usage_limit", details {usage_limit, window?, resets_at_ms?, account?}}` and writes the same error notice the iii loop writes, so the limit card reads it. | One resolution for every runner of Claude Code: the account controls the Chat already has apply to the new harness, and a pin never runs on another account's quota. |
| H23 | A harness that declares `capabilities.retry` takes `harness::retry`: when the session's last foreign turn failed, the harness starts a new turn with `retry: true`, no `message` and no `user_entry_id`, the failed turn's model, provider, thinking level and folder, and a newly resolved account (H22); nothing is appended to the transcript, since the worker continues the conversation itself. A turn the harness refused before its worker ran (H22), one its worker did not take, or one its worker reports `undelivered` (it failed before typing the message), never handed over the person's message: its retry hands that message over instead (`message` and `user_entry_id` of the entry already in the transcript, no `retry`), so the worker never continues a conversation that has not heard it. After such a refusal, or an `undelivered` end the worker reports with a `failure`, the session's later queued messages stay queued (the turn's completion is `terminal`) until the retry's turn ends, so they reach the worker in order. A send or a notification that arrives meanwhile is queued behind that turn too, as behind a running one (the send answers `queued`), and the harness starts the retry's turn itself, with the refused message, so it neither takes the turn record that keeps the refused message nor runs before it; that turn's end starts the queue in order. A start refused again holds the queue again and the new message stays queued: the harness starts the refused message once per send or notification, never again on its refusal. A refused message gone from the transcript holds nothing: the new message starts at once. A send from the harness's own worker (the engine's caller is the worker the harness's describe names: a prompt typed in its terminal, output its agent started by itself) also starts at once, since its agent already runs it; the held message then stays in the transcript with its error and is not handed over by itself. A failure with no `failure` (a start the worker did not take, say) goes on with the queue, since the Chat offers a retry only on the cards it draws for a failure's code. A running turn is `busy`; a last turn that did not fail, or none, is `nothing_to_retry`. Any other foreign harness still answers `unsupported_by_harness`. | "Continue in" after a usage limit moves the conversation to another account without a message the person did not write. |

iii's own entry in the catalogue declares both.

A harness that runs Claude Code itself has to run it signed in as that
account, not only sign its model requests: the transcript, `/status`,
`/usage`, the claude.ai connectors and every other request are Claude Code's
own (provider-claude-code 0.4.0 re-signed only the Messages API, and the rest
went out as the global account).

| # | Decision | Why |
|---|---|---|
| H25 | provider-claude-code runs each `claude-code` conversation's Claude Code in the folder of the turn's account (H22): a pinned account that is not the global one in the folder `tmux::accounts::list` names for it (`dir`, `CLAUDE_CONFIG_DIR`), anything else (the global account, a pin to the account that is global now, no account) in `~/.claude` with the variable unset, or the worker's `harness.config_dir`. The folder comes from tmux at each turn that types into Claude Code, not from the turn's payload: no contract change, and a switch of the global account moves sign-ins between turns. Every `claude` of the conversation (`--bg`, `agents`, `attach`, `stop`, `rm`, the trust run) goes through that folder, whose daemon is the only one that knows its background session, and the worker keeps the folder per conversation. A changed folder moves the idle session between turns; a session Claude Code is busy in (working, or waiting on the person) is never stopped, for a move or another model: the turn types into it and the change waits. A move checks the old session ended, then carries the transcript (unless shared; a copy there that holds more is kept, one that went another way is set aside, never overwritten), and only then do both daemons forget the session; it resumes under the same Claude session id with every flag, and a step that fails leaves the conversation where it was. A session another account started makes Claude Code ask, once it takes the first message there, whether to copy it to the account signed in there ("This session belongs to another account", then "Copy this session to …?"): the worker answers for the person (Copy to … and continue, Continue) when the session runs in the folder of the conversation's account, says so in the Chat, and follows the copy, which runs under a new Claude session id (taken from the first hook, stream request or listing that names it). A session held by that question started nothing and is not busy, so a turn that wants another folder moves it; a turn held by a question the worker does not answer fails and stops the session, so its message never runs ahead of the next one. Nothing is typed while a dialog shows at the bottom of the terminal (its Enter would choose in it): one the worker cannot answer fails the turn with its text and the `claude attach` command; a turn whose prompt never shows ends once its session no longer runs. An unknown or signed-out account fails the turn before Claude Code starts (`harness.unknown_account`, `harness.accounts_unavailable`). The stream proxy keeps signing a pinned conversation's Messages API requests with its account's token, a safety net for the moments the folder does not hold it. | The account the Chat shows is the account Claude Code uses, for everything, and no request ever goes out as another one. |

## Part 4: a message sent while another harness works (the harness release after 1.17.0)

In iii's own loop a message sent while a turn runs goes into that turn: the
loop reads it at its next step and the send answers `merged: true`. Claude
Code's terminal does the same: what is typed while it works is queued and
handed to the model at its next step. A conversation that runs in Claude Code
from the Chat (provider-claude-code's `claude-code`) queued the message in
the harness instead (H15, section 9), so it waited for the whole turn, often
minutes of tool calls.

| # | Decision | Why |
|---|---|---|
| H24 | A harness may declare `capabilities.steer`; the turn record keeps it from the turn's start, as `accounts` and `retry`. A `harness::send` for a session whose foreign turn runs (and ran before the send: not one the send itself starts, H23), whose record declared `steer`, which is not being stopped, with no message queued before it, and not sent by the harness's own worker (H23's caller check: its agent already runs that work), calls `<ns>::harness::steer {session_id, turn_id, harness, message, user_entry_id}` under the session's lock with a 3 s timeout, before anything is appended. `{accepted: true}`: the harness appends the message now (the same entry id a turn would get: `e_idem_<key>` or a new `e_<uuid>`, with no origin; a worker may write that row itself first, with the entry id it was given, before its agent has the message, which makes this append a no-op; that row carries the worker's `origin.turn_id`) and answers the send like iii's steering, `merged: true` with the running `turn_id`, with no event beyond the append (none fires for iii's merge either). `{accepted: false}`, an error or a timeout: the message is queued as before (`queued: true`, `harness::on-message-queued`). A repeat of the send's idempotency key answers the first response and steers nothing. Notifications (`inject`) are never steered: they wait for the turn. Agents cannot call `*::harness::steer` (H18's suffix list, in the harness and in code-runner). The worker answers before it hands the message to its agent, refuses whatever its agent cannot take now, and makes the agent's own copy of the message neither a second transcript row nor a turn. In provider-claude-code: the message is typed into the session at once (attachments as a turn types them); refused while the turn has not shown its own prompt, is being stopped, runs a slash command, while Claude Code starts or shows a dialog, for a sub-agent's conversation, and while a question card waits (its answer then arrives as a turn of its own, `Plan::Answer`, as the apps expect a card's answer to). Each message taken is kept until Claude Code's transcript shows it, matched by its text: a `queued_command` attachment (the model took it at a step), or a user entry when Claude Code's turn ended first and it runs the message as its next prompt; a `turn_duration` that finds one on its way holds the Chat turn once, so a message taken as Claude Code goes idle runs in the same turn, once. After a Stop Claude Code runs it after the interruption, as queued messages run after a Stop (Claude Code 2.1.346: `dequeue`, `[Request interrupted by user]`, then the message as a prompt), and a turn opens to follow it; one still on its way after an interruption holds no later turn end. Messages are typed one after another in the order taken; a prompt that has several of them, or some of them among lines typed in the terminal, is matched line by line (the other lines go on as a terminal prompt), and before the checks for Claude Code's own notes (a message may start like one). They are saved with the conversation (`sessions.json`): at the start, what Claude Code took or ran while the worker was away is matched in the skipped part of the transcript, and one never typed is said lost. One that can no longer reach Claude Code (a new or restarted session, an exit, an idle end) is said in the Chat. | Parity with iii's steering and with Claude Code's own terminal: the person corrects or adds to the work while it runs, and the agent reads it at its next step, not after the whole turn. The harness appends only what its worker took, after the worker answers, so a refused message never shows ahead of its turn, and the Chat transcript is still written by one side at a time for each entry (session-manager chains it after the worker's entries so far). |

The worker answers before its agent has the message, so the residual risks
are narrow: a worker that takes the message but answers after the 3 s (the
harness queued it meanwhile) hands it over twice (and shows it twice when
the worker wrote the row itself and the send had no idempotency key), and an append that fails
after the worker took it fails the send although the agent has the message.
A message Claude Code's transcript never shows (Claude Code restarted, the
typing failed) is said in the Chat ("did not reach it; send it again") and
given up at the next turn end or idle check.

## Part 5: background shells and monitors of another harness (the harness release after 1.18.0)

Claude Code leaves commands running in the background (a Bash call with
`run_in_background`, a command the person moves there with Ctrl+B) and
watches commands with its Monitor tool. acp-client 0.1.9 showed them in the
Chat's background tray (`acp-client::background::*`) for its built-in
Claude Code agent, which is gone; a `claude-code` conversation (the CLI
harness, Part 4's provider-claude-code) had no tray, and nothing in the Chat
could see or stop what kept running.

| # | Decision | Why |
|---|---|---|
| H26 | A harness may declare `capabilities.background`; the harness worker keeps it and `harness::harnesses::list` passes it on, as `steer` (iii's own entry declares `true` since the release after 1.29.1: H26 iii). A harness that declares it registers, internal, `<id>::background::list`, `::read`, `::stop` and `::on-changed` (`<id>` the catalogue row's `id`) with acp-client 0.1.9's wire: the same requests, items, answers, notices and rules (`rev` up on every change and never back, a restart included; output and events notices at most 4 a second per item; `list` by default what runs and what ended in the last minute; `session_id` the iii session: the conversation's, or a sub-agent's, whose transcript's items only `list`, `read` and `stop` then reach). The apps show the tray for a row with `background: true` whose four functions are listed, and build the ids from the row's `id`. `on-changed` is observable (only its worker calls it): observers filter on `input.session_id`, or `input.transcript_session_id` for a sub-agent's transcript, then call `list`. Agents cannot call `*::background::list|read|stop|on-changed` (H18's suffix list, in the harness and in code-runner; the root `iii-permissions.yaml` denies `claude-code::*` and `iii::background::*`). provider-claude-code declares it for `claude-code`: it follows each conversation's tasks from the transcript it mirrors (a Bash result's `toolUseResult.backgroundTaskId` and `backgroundOutputPath`, a Monitor result's `{taskId, timeoutMs, persistent}`, the call's command and description) and from the `.output` file Claude Code writes for each task (a shell's bytes, a monitor's lines as events); an item ends with Claude Code's `<task-notification>` (`completed`/`failed`: `exited` with the summary's or the file's exit code), a TaskStop result (`stopped`, `agent`), or the file's ending (`[exited with code N]`; `[killed]`, `timeout` near a monitor's deadline), and is `lost` when nothing writes a shell's file any more, the file is gone, a monitor's process is gone, or its deadline passed, with no ending. A sub-agent's calls are the conversation's items with the sub-agent's session as `transcript_session_id` and `subagent_session_id`. Items are saved with the conversation (`sessions.json`): after a restart the worker follows them on, reads a monitor's events again with the same `seq`s, and reads what started or ended while it was away in the part of the conversation's transcript it skips (a sub-agent's transcript is not read again), then sends a `state` notice for each item that changed once an observer is known (up to 3 s). | Parity with acp-client's tray for the harness that now runs Claude Code: the person sees what keeps running, reads its output and stops it, without asking the agent. One wire for every harness, so the apps and the ADE need no second client. Agents must not read or stop another agent's processes. |
| H26 `stop` | provider-claude-code stops an item itself: it signals the task's own process group, `SIGTERM`, then, 3 s later and only if that same group is still found, `SIGKILL`. A shell's group is the one whose leader holds the item's `.output` open for writing (Linux `/proc/*/fd` and the descriptor's flags; macOS `lsof`), or, with the leader gone, one whose writer leads its own session; a monitor's is a session leader (pid = group = session) whose command line runs Claude Code's `eval '<command>'`, whose stdout is not a task's `.output` (a background shell with the same command), and whose environment names the conversation's Claude session (`CLAUDE_CODE_SESSION_ID`, kept on the item from its start); two candidates are an error, not a guess. It never signals the worker's own group or a group ≤ 1. The answer comes at once, `{id, state: "stopping", via: "signal"}` (`via: "pending"` while one is on its way); the item reads `stopped`, `stopped_by: "user"`, when the group is gone (whatever Claude Code reports after), or `running` again with `stop_error` when no process was found or one survived `SIGKILL` (or a restart cut the stop short: 15 s). Claude Code then hands its model the task's notification, which reads as a failure ("failed with exit code 144"), and, if idle, runs a short turn about it, as for any task that ends by itself. So the background sessions' settings carry a UserPromptSubmit hook (10 s, never held through a worker restart): Claude Code runs it for that notification too, idle or between two steps of a turn, and when the notification is the ending (it has a `<status>`; a monitor's queued events get none) of an item stopped from the Chat (`stop_by_user`, or `stopped` by `user`) the worker answers `additionalContext`, once per task: the person stopped that task from the Chat, it did not fail, do not start it again unless asked. The model reads it as a system reminder; the screen does not show it. The Chat's wake line for that turn reads `Background command "<description>" was stopped from the Chat.` (`Monitor "…"` for a monitor) instead of Claude Code's summary. | No `claude` command or API stops one task (`claude stop` ends the whole session; Claude Code's own stop, which reports `killed` "was stopped by the user" and runs no turn, is the `x` key in its `/tasks` dialog, reachable only by typing into the person's terminal, with rows told apart by their command alone), and asking the model to call TaskStop (acp-client's steer) costs a model step, waits for a running tool call, and depends on the model's compliance. The hook's note was checked live with Claude Code 2.1.346 (Haiku), for a shell stopped while idle, a shell and a monitor stopped between two steps of a turn, and a monitor stopped while idle: with it the model answered that the person stopped the task from the Chat, that 144 was not an error, and that it would not restart it; without it, that the task failed with exit code 144. A signal to the group Claude Code started is immediate, works mid-turn and idle, and ends the command's children too. Finding the group by the file it writes, or by its exact command in its own Claude session, never reaches another conversation's or the owner's processes. |
| H26 iii | iii's own row declares `background`, and the harness worker registers the four as `iii::background::*`. The items are the jobs of `shell::exec_bg`, all `kind: "shell"`. The shell workers run them and answer, internal and refused to agents, `shell::background::list`, `::read`, `::stop` and `::on-changed` by the sessions the harness stamps on each call (`session_id`, and `function_call_id` for the item's `tool_call_id`). They believe that only when the call's metadata carries the harness's own stamp for the same session, so a job a script, a schedule or a queue started is in no conversation, whatever its payload says (a session the payload alone names only ends the job with it, `shell::kill-session-jobs`, as a harness older than the stamp expects); a `fp::pipe` or `fp::batch` step gets the session of its call and an observer's delivery its owner's. The harness puts a job in its conversation, numbers it and relays its notices. `command` is the line without its `sh -c`; `description` is `shell::exec_bg`'s own, optional. `stop` ends a host job's process group (`SIGTERM`, then `SIGKILL` once nothing runs in it, or 3 s later). An item runs while anything runs in that group: for the agent the job ends with its command, and what the command left running stays the person's to see and to stop. A sandbox job gets no signal: `via` is `pending`, the item stays `stopping`, and the command runs on in its microVM until it ends, its `timeout_ms` or `sandbox::stop`; its output comes when it ends, stdout and then stderr. `stopped_by` is `user` (also for a stopped session), `agent` (`shell::kill`) or `timeout` (the operator's `max_bg_timeout_ms`, a sandbox job's `timeout_ms`), and null when the shell worker itself was stopping. When the person stopped a job, `shell::status` and `shell::on-job-finished` carry a `note` that it did not fail and is not to be started again unless they ask. Jobs live in the shell worker's memory, so the harness keeps the known ones in its state: a running one that its shell answers without is `lost` at once, one whose shell does not answer is `lost` after 30 s, and each says so with a notice. The apps take no live news of an item that ended, so a job that was only away comes back as another item (`added`, the lost one's `id` with `~<ms>`, also once the lost one left the list). What ended stays listed for an hour with its shell gone, its output `truncated`, and then leaves the state; a deleted session leaves nothing there. Each change takes an item's `rev` to the harness's clock (ms), or one above the last, as provider-claude-code's, so a restart that lost what the apps saw does not take it back, and the state holds a mark above all that was told, for a clock that went back meanwhile; a shell's own `rev`, one for each write, only orders what that shell says. A shell worker too old for these, or none, is an empty list. Never sent: `ws_url`, `event_count`, `deadline_ms`, `stop_error`; `output_gen` is always 0. | The person sees and stops what an iii agent left running with the apps as they are, whichever harness the conversation runs in. `shell::list` leaves command lines out because one can hold a secret: these carry them, so they are the person's, through the harness only. An app drops nothing it once saw running, so an end nobody says is a clock that never stops. |

Deviations from acp-client 0.1.9's wire, all within its shapes, in
provider-claude-code: `stop`
answers `via: "signal"` (or `pending`), never `steering`, `turn` or
`after_call` (the apps only read whether the call succeeded); a stop that
cannot proceed (no file or command known, the item ended) is an error, and
one that finds nothing runs the item again with `stop_error` at once, not
after 2 minutes; `ws_url` is never set (Claude Code 2.1.346's Monitor runs
commands only); an item survives a worker restart and keeps its output
(acp-client marked it `lost`), and a monitor's events read again after a
restart carry the time they were read again as `at_ms`; `list` for a
conversation the worker does not run answers no items. Checked live with
Claude Code 2.1.346 on a throwaway engine: a Haiku conversation's
background shell and monitor were listed, read, followed across a restart of
the worker and stopped, with every `on-changed` notice observed.

## Part 6: permission cards, relay states and Needs you (the harness release after 1.18.0)

provider-claude-code asks the person for Claude Code's permission and trust
dialogs as question cards (`harness::ask::open`). A card could not say what
the agent wants to do (P4 of the ide project permission-requests: unknown
fields were dropped), whether the answer reached Claude Code, or why it was
withdrawn; and the apps counted what needs the person from two sources.

| # | Decision | Why |
|---|---|---|
| H27 | `harness::ask::open`'s `request` may carry one v2 object next to the question: `permission`, `trust` or `terminal`, a JSON object of at most 16 KiB (compact). The harness keeps it as given on the entry, so `harness::ask::list`, `harness::on-ask` and `harness::on-ask-settled` carry it, and returns it in the open's answer; it reads only what H30's index shows. A model's `harness::ask` keeps its schema: the objects are on `CardRequest`, `ask::open`'s request type, not on `AskRequest`. `<ns>::harness::answer` also gets `by` (`{channel, user?}`). | The apps draw the permission card from data the provider already has. A model cannot pose as a permission or trust card. |
| H28 | The worker an answered card's answer went to reports how it reached its agent with the internal `harness::ask::relay {session_id, question_id, state, choice?, attach?, detail?}` (`applying`, `applied`, `failed`). The entry keeps `relay {state, at_ms, choice, attach?, detail?}` and `harness::on-ask-relay {session_id, question_id, relay}` fires; `on-ask-settled` stays once per card. The caller must be the connection that registered `<deliver_to>::harness::answer`: the worker `engine::workers::info` finds under the engine-stamped `caller.worker_name` in the harness's namespace must have the stamped `caller.worker_id` and list the answer function; in its own call (no observer activation), for a card `answered` or `answering` with outcome `answered`; otherwise `harness/rejected` `ask.relay_not_owner`. `attach` is one line of at most 512 bytes with no control characters (`harness/invalid_request`). A relay state set during delivery survives the close. A relay left `applying` for 120 s with no other state becomes `failed` with `detail` `no update from the provider` and no `attach`; a card's relay write and that watch go one at a time, and a watch whose state read fails tries again (1 s doubling to 60 s). `harness::on-ask`, `on-ask-settled` and `on-ask-relay` carry `root_session_id`, the root of the asking session's tree (H30's tree, never a fallback from a failed lookup), declared in their formats; it is absent when the tree does not resolve. | The card shows "Applying…", the done row, or "Claude Code didn't take your answer" with the terminal to open, on every client. A worker name is unique per namespace only, so a name is no identity; the connection id iii 0.27+ stamps on the call is. A card must not spin forever when its worker never reports. An app observes one conversation's ask events with a server-side `input.root_session_id` filter instead of receiving every conversation's. |
| H29 | `harness::ask::withdraw` takes `reason` (`answered_in_terminal`, `turn_stopped`, `hook_gone`; an unknown reason is kept as `other`) and `detail` (≤ 2,048 bytes); the entry keeps `withdraw {reason, detail}`. A turn the harness ends withdraws that turn's open worker cards (another turn's stay open) with `hook_gone` when the liveness check found its worker gone (`harness_worker_gone`) and `turn_stopped` for any other end (Stop's deadline, a failed start, a refused account). | A withdrawn card says why; a newer worker's reason never leaves a card open. |
| H30 | The harness keeps the Needs-you index in memory: `harness::needs-you::list {root_session_id?, session_id?}` → `{items, revision}` (internal) and `harness::on-needs-you {item_id, root_session_id, op: set\|clear, revision}` (private, closed format, ids only). Items are open or answering cards (`permission`, `trust`, `terminal`, else `question`), answered cards whose relay `failed` (`relay_failed`, naming the agent by its catalogue name when known), and approval-gate's held calls (`approval`, from `approval::on-pending-created` until `on-pending-resolved`, matched by exact function id and observed through the internal target `harness::needs-you::on-approval`; high risk, since the gate marks no call ordinary). A `permission` item is `normal` only when its provider says `normal` and no mark is `outside_project`, `others_content`, `network`, `folder_trust` or `fresh_clone`; an open normal-risk card with one single-select question carries `quick`, two `harness::ask::answer` call templates the app completes with `by` (D34; none once its answer is reserved). Ids are `ny_q_<n>_<session>.<question>` and `ny_a_<n>_<session>.<function_call_id>` (`<n>` the session id's byte length). The index is rebuilt from the ask store before `harness::on-ready` (the harness is not ready without it) and reconciled with `approval::list-pending` at start, on every engine worker change and every 60 s; a gate that is not registered holds nothing, a list cut at its page cap clears nothing, and a resolved call keeps a late event out for 10 minutes. A tree a failed `session::get` gave is looked up again on the next write, and a card's note that could not finish (that lookup, or the entry's read) is tried again until it does; an item that moves to another tree fires `clear` for the root it left and `set` for the new one. `revision` starts at max(clock, the high-water mark kept in state + 1) and only grows: the mark is restored before the list is served (the harness does not start without it), never written lower, and kept ahead of any batch before it is visible; events may arrive out of revision order, and consumers re-read the list. Agents can call none of `ask::relay`, `needs-you::list` and the target. | One source for the apps' counts, rows and notifications, across sessions and the gate, with ids and a revision a client can keep. |
| H31 | provider-claude-code fills H27–H29 for Claude Code: a `PermissionRequest` card carries `permission` (v2) built from the hook's input, its Always choices echo `permission_suggestions` (all of them with destination `session`, the `addRules` ones with `localSettings`); the answer becomes the hook's decision; the relay goes `applying` → `applied` \| `failed` (attach: the one-line `claude attach` command, ≤ 512 bytes), with `claude-code::permissions::retry-relay`; a card answered in Claude Code's own dialog is withdrawn `answered_in_terminal`, a dialog with no card opens a `cc_term_` card, an ended turn withdraws `turn_stopped` (`hook_gone` when Claude Code exited or its hook went away). Conversation rules are kept in a ledger per conversation, with the tool they were allowed for, and armed again only for that tool with exactly the rule's entries, except "all edits" (accept edits, with the folders it added): armed again for any edit tool (Edit, Write, MultiEdit, NotebookEdit) on a file inside the folders it was approved in (resolved), also when Claude Code suggests nothing (a resumed session); a removed rule stays `removing` from the remove until Claude Code is known not to hold it, and meanwhile a PreToolUse gate (`hook --gate`, matcher `*`) answers `permissionDecision: "ask"` for every call it would still allow (a removed "accept edits": every edit and shell command), also while the worker is away, slow (3 s) or without the session (from `hook.removing.json` beside its socket; a remove fails until that file holds the rule). An Always taken only in the terminal is kept (a project rule written into `settings.local.json` by the provider). The terminal relay, Try again and the terminal card's Stop act only on the same dialog, compared whole; a dialog gone with no outcome is `closed_in_terminal`, and a relay's outcome is reported again, with a growing wait, up to 10 times (about 8 minutes) while the harness does not take it, and after that by the card's Try again. `claude-code::permissions::list` / `::remove` (internal) serve the rules screen, declared by `capabilities.permissions`. | Claude Code 2.1.346 shows its dialog while the hook waits and takes a terminal answer without the hook, and holds `session` rules in memory only: the provider sees both from outside. It honours a PreToolUse `ask` over an in-memory session rule (seen live on tier 2), which is how a removal takes effect before the restart. |

## Part 7: an agent's sub-agent in another harness (the harness release after 1.20.0)

An iii agent asked to run a sub-agent in Claude Code called `harness::send
{harness: "claude-code", …}` and got `agent_send_unsupported` (H18), and the
skill that teaches delegation still named `claude::task`, which no worker
registers any more. Part 7 gives the agent one way in, a sub-agent of the
other harness's, that keeps H18's reason: the other agent works with its own
permissions, so the person, never the agent, decides what it may do.

| # | Decision | Why |
|---|---|---|
| H32 | `harness::spawn` takes `harness`, an id of `harness::harnesses::list`; absent or `iii`, nothing changes. Another id starts the child as a session of that harness, from an agent's turn only (the turn-loop intercept and the approval release path); a direct call that names one is `delegation_outside_turn`. The child gets an iii child's linkage from the turn (`parent_session_id`, `parent_turn_id`, `function_call_id`, `depth`, `spawned_by`; a model's `parent_session_id` is ignored), the same depth and fan-out guards, the same answer `{child_session_id, child_turn_id, reused, report}` and the same report: the child's end notifies the parent with `[notification] child <name> finished: …` and the last text its agent wrote in the child's transcript (after the task's entry), quoted between `<sub_agent_reply>` lines and framed as the sub-agent's own output, not the person's words (the reply cannot close the quote early), or `child ended: … status=failed error=…`, in modes `all` and `failures`; a cancelled child is silent. That reply enters the parent's context as the child's output: a prompt-injection channel like any function's result (what the child read, a file or a page, can speak through it), which the parent weighs as data. A failure the harness holds for the person's retry (the worker never handed the task over: `holds_queue`) is no ending, neither for the report nor for `on-turn-completed`'s `terminal`: the parent is notified once, when the retried turn ends. The turn runs through part 2's contract: `<ns>::harness::turn` gets `parent_session_id` (kept on the turn record and on every later turn of that session, so the worker knows the conversation is delegated), the named `model`/`provider` (checked against `harness::harnesses::models {harness}`: `unknown_model`), `thinking_level` only when the harness declares `effort`, and `cwd`: the caller's folder, or `options.filesystem_root` only inside it (`outside_caller_root`), with its links resolved, so the path checked is the path used. Options that configure an iii agent are refused by name (`iii_only_options`), and so is `options.filesystem_root` on a re-task (the child keeps its folder). The child's agent runs with the person's own permissions in that harness. With approval-gate, each delegation needs the person's approval, whatever the caller's function policy allows: the gate holds every `harness::spawn` naming another harness for the person (part of its floor, after `never` and before `always_ask`: in every mode, past an allow rule, a trust entry, an "approve always" grant or the policy function's allow; a `never` pattern, a deny rule, or the policy's deny or failure still deny it), and while `approval::gate` observes the pre-call hook (the hook registry's view, no engine round trip) the harness starts one only on the release of that gate's hold (`delegation_needs_approval` otherwise: an older gate, or a binding that does not cover the call, so a gate that fails to hold it starts nothing). Without approval-gate, delegation follows the engine's trust like every other agent call: the spawn starts with no approval, and every other guard stands. An agent cannot release a held call itself (`harness::function::resolve` joins the calls an agent never makes). Its permission questions come to the person as cards. Before anything is read for it: a parent turn that is stopping starts none (`parent_stopping`, checked again just before the child's turn starts); a named `session_id` is letters, digits, `_` and `-`, at most 128 (`invalid_session_id`); and the task, typed into the agent's terminal, cannot start with a character Claude Code reads as a command (`!` shell mode, which runs with no permission question; `/` a command or skill; `&` a background or cloud task; `#` a memory entry before 2.0.70: `task_command_prefix`) nor hold a control character, which the terminal reads as a key (`task_control_character`). Only a harness that declares both `permissions` and `delegation` runs one (`unsupported_by_harness`, `what: "delegation"`). `delegation` is a catalogue capability like the others (absent reads `false`; iii declares `false`, its own sub-agents are not delegation): the worker says it runs a sub-agent's turn clamped, as below. The agent's only follow-up is a spawn naming the child's `session_id` again: allowed when the session's metadata names the caller as parent and the turn record shows a sub-agent since its first turn (`not_a_delegated_child`), and no card waits on the person (`child_waits_on_person`); it queues behind a running turn, never steers. Everything else of H18 stands: an agent's `harness::send` to the child, its turn controls, `harness::ask::answer`. The parent's Stop and a session-tree delete call `<ns>::harness::cancel` for each foreign member. provider-claude-code runs a delegated conversation (a turn with `parent_session_id`, saved as `delegated`) with no more permission than the person's own: `--dangerously-skip-permissions` and a `bypassPermissions` mode (args or settings) become `--permission-mode default`, its own settings file adds `permissions.disableBypassPermissionsMode`, the rules screen never shows bypass for it, its permission questions are the same Chat cards, a turn of it is refused while a card waits (the message would answer the card), and a delegated turn for a conversation the person already started is refused, before anything of the conversation changes; the person's `--settings` and `--setting-sources` are dropped from its arguments, so only its own settings apply; nothing typed into it starts with a command character or holds a control character (the turn fails instead); and it starts only in a folder that still resolves to itself (a link put on the way after the harness's check refuses the start); it declares `delegation: true`. | The reported call shape was the natural one, and the only working alternative (an MCP or `claude-code::*` call) is denied to agents. A sub-agent is what the agent asked for: linked, bounded, reported back, stopped with its parent. H18 forbade driving an agent that runs with its own permissions; with the person answering every permission question of the child (the cards land in the parent's tree, so Needs-you shows them there, H30), the agent only hands it a task, as a person would. ACP agents declare no `permissions`, so their questions could not reach the person: they stay out. `permissions` alone is not enough: provider-claude-code 0.7.0 declares it but ignores `parent_session_id`, and would run the child with the person's own flags, bypass included. With the worker's own `delegation`, any deploy order is safe: the feature starts once both the harness and the worker are new. Where approval-gate runs, the person's approval of each delegation is not the agent's policy to waive: the child acts with the person's rules, not the agent's. Where it does not (the person chose to run none), there is no one to ask: the engine already trusts every agent call, and delegation keeps that trust, with the child's permission questions still the person's cards. The task is typed where the person types, so what the person can do there by a first character (Claude Code's `!` runs a command unasked) must stay out of it. |
| H33 | A message another session sent that the harness's agent holds for the person is a card of its own: `harness::ask::open` takes `held_message` (with `permission`, `trust` and `terminal`, at most one), the Needs-you index lists it as `message` (`high`, no quick answer), and `harness::ask::withdraw` takes `expired`. provider-claude-code fills it for Claude Code's "Held message from another session": `cc_msg_` cards with the sender, the text and Deliver, Always deliver in this conversation (a ledger rule, `kind: peer_messages`), Always deliver in every conversation (Claude Code's `crossSessionInbound`, through `claude-code::inbox::get` and `::set`, internal), Decline; the relay's `detail` says what became of the message (`delivered`, `declined`, `dropped`, `expired`, `closed_in_terminal`). A message Claude read, held or not, is one `user` entry, `[notification] Message from <name>` and its text, with `origin.peer_message {v, msg_id, sender, how, question_id?}`: another session's words, so no title is made from it. |
| H34 | Every stop of a turn another harness runs, also one in the agent's own terminal when its worker reports it (`stopped_by`), holds what waits in its queue, whoever stops it, also for a sender that did not set `hold_on_restart` (in iii's own loop that option decides). A caller of `harness::stop` changes nothing: the call and its answer stay the same, and the person's next typed message sends what is held, unless it only answers a card. It counts as theirs when its client sends an `idempotency_key`; `harness::resume_queued` (internal) is the same for a client with a button. What the harness's own worker queued is not held. What a caller still wants done after a stop, it sends after the stop; so does a parent that stopped its sub-agent. | These agents take one message per turn, so the end of a stopped turn started the next message and the agent went on. A wrong hold costs one message, but one that was sent cannot be taken back. |

```typescript
// harness::spawn { task, harness?, model?, provider?, session_id?, display?,
//                  options?: { thinking_level?, filesystem_root? } }
// harness/rejected {"code":"unsupported_by_harness","harness","what":"delegation"}       not both `permissions`
//                                                                                     and `delegation`
// harness/rejected {"code":"unsupported_by_harness","harness","what":"thinking_level"}   no `effort`
// harness/rejected {"code":"iii_only_options","harness","options"}       agent, options.system_prompt,
//                  system_prompt_strategy, max_turns, max_output_tokens, output, max_validation_retries,
//                  functions, skills, orchestrator, max_children
// harness/rejected {"code":"outside_caller_root","filesystem_root","root"}
// harness/rejected {"code":"unknown_model","harness","model","models"}
// harness/rejected {"code":"not_a_delegated_child","session_id","harness"}
// harness/rejected {"code":"child_waits_on_person","session_id","harness","open_asks"}
// harness/rejected {"code":"delegation_outside_turn","harness"}          a direct call (a guest's code, a client)
// harness/rejected {"code":"delegation_needs_approval","harness"}        approval-gate runs and did not hold it
// harness/rejected {"code":"parent_stopping","turn_id"}
// harness/rejected {"code":"invalid_session_id","session_id"}
// harness/rejected {"code":"task_command_prefix","harness","prefix"}     ! / & #
// harness/rejected {"code":"task_control_character","harness","character"}
// harness/rejected {"code":"iii_only_options","harness","options":["options.filesystem_root"]}   on a re-task

// <ns>::harness::turn gains, for a sub-agent's turn:
//   parent_session_id: string    the iii session whose agent started it
```

## Part 8 (2026-12-25): the side chat of a Claude Code conversation is an iii session, spoken through GPT-Live

Asked for: a side chat to talk with in real time, as with GPT; an iii session,
never a Claude Code one, which consults the conversation; its permissions apply.
The person chose a real-time speech model over Claude's voice, and over a copy of
Claude Code's own session. Built against a stand-in for OpenAI written from its
documentation, and then tried with the real service on 26 December
([what it showed](#measured-with-the-real-service-2026-12-26)).

**In short:** GPT-Live listens and speaks. When it needs to look something up or
do something it hands the work over ("client delegation"), and iii's own loop
does it in the side chat's session, with a model that is a setting: the
**consulting model**, any one of the router. It also answers what is typed.
By default it is `gpt-6-luna`, on the key that talks (choice 1).

| # | Decision | Why |
|---|---|---|
| H34 | `harness::side-chat::open` on a conversation of a harness that declares `side_chats` creates an iii session: `harness: "iii"`, `side_chat_of`, no copied messages, no `side_chat_from`. Other harnesses answer `side_chat_unsupported`. iii's own conversations keep the fork, the lock and the cache they share. | Published voice talks in such a session (run); the three apps show its rows (read). |
| H35 | The source is session-manager's copy, only read: an **outline** (what the person and the agent said, one line per call, the last results in part, the newest 60 thousand tokens), a notice at each step of what was added, and `harness::side-chat::source::search` / `::read` for the rest. They take the conversation from the side chat's record, never from the model. | Nothing reaches Claude Code. Outline and search answered 5 of 5 with a quarter of the tokens (below). |
| H36 | **Who talks:** `gpt-live-1.2`, client delegation, `store: false`. **Who consults** and answers what is typed: the side chat's own model setting, any router model. The default is one constant, `CONSULT_MODEL`, now `openai/gpt-6-luna`, on the key that talks. Not available: `side_chat_no_model`, which names it; never another in its place. | GPT-Live starts with [8,192 tokens at most](https://developers.openai.com/api/docs/guides/live-conversations.md#seed-a-session-with-prior-conversation), so it cannot hold a conversation of 130 thousand; and only the harness can run tools under H38. |
| H37 | **What is left of "the account syncs":** nothing for the voice, billed to the person's own OpenAI key, nor for a consulting model of another provider. Only a `claude-code/` consulting model follows the conversation: it runs on the account of the conversation's next message, resolved per reply; one in progress ends on the account it began on. | A turn already keeps its account (`accounts.rs:589`). |
| H38 | The harness judges every call of the side chat by what the conversation may do at that moment (table below). Where approval-gate runs too, the stricter answer wins. | An engine may run no gate, and there an iii session runs `shell::exec` unasked. |
| H39 | The connection lives in **provider-openai**: `provider::openai::talk`, behind `router::talk`, over GPT-Live's WebSocket. The app sends its microphone to the voice worker (`voice::talk::*`), as in today's call; voice passes sound and text on. | The key is the one the OpenAI provider already has (`router::provider::resolve`, one set-up). It never enters voice, the app, a log or a trace. No app needs a WebRTC library. |
| H40 | Both sides are written to the session. Voice joins the fragments into stretches (`harness::side-chat::said`); GPT-Live marks no turns, and writes the person's last words down after it began to answer: words within 1.5 s of the last go on with it. | The side chat reads the same afterwards, spoken or typed, and "Bring back" works on it. |
| H41 | Nothing leaves before a yes, per device, engine and provider: `talk` for who talks, `consult` for a consulting model whose provider is not the conversation's own, typed side chats included. The three yeses voice has (sound, text, answers) count for neither. Without them `voice::talk::start` and the side chat's send refuse `not_agreed`. | Here the conversation's text goes too. |

**Closed as before:** the side chat never writes to the conversation, answers its
cards, steers or stops it, starts sub-agents, or changes a Claude Code rule.
`side_chat_functions` still limits only a decision's side chats.

### A talk

1. **Start.** Voice asks the harness for a digest (how the conversation began,
   its last messages word for word with their command lines, what it is doing
   now: cut from the outline without a model, at most 18 KB, framed as data and
   not as instructions) and opens the link with it, in `input`. One talk at a
   time on an engine: a new one ends the one that is open, in whatever side chat
   and app (`replaced`), before it opens its own link.
2. **Small things** (what was just said, the digest) GPT-Live answers itself.
3. **Look-ups.** `session.delegation.created` carries no text, only an id. Voice
   sends the words not yet delivered to the side chat (`harness::send`, marked
   spoken); the harness runs the turn. The answer goes back in pieces of at most
   500 tokens (`session.commentary.append`, same id) from its first sentence;
   progress goes silently (`session.thinking.append`).
4. **Speaking over it** stops the voice: GPT-Live hears while it speaks. A
   look-up goes on. "Stop talking" drops what is queued on the device at once,
   without waiting for anybody's answer.
5. **"At 10... no, at 12."** GPT-Live may hand over at the pause. Until the
   person has been quiet for 1 s (2.5 s when the microphone heard something
   whose words did not come yet) the turn may read, but nothing that acts runs
   and no card is opened. New words before that take the turn back and send the
   whole phrase: one text, one turn, no card from the dropped half. A space or a
   mark alone is no word: it takes nothing back and holds no link open.
6. **A card** (H38) shows in the sheet. The voice says that something waits for
   a tap and nothing more: a spoken "yes" is delivered to nobody while a card
   waits (`waits_for_person`, as today), and no function lets the model answer.
7. **What the conversation does meanwhile** reaches the voice as short silent
   notes, at most one every 20 s. So does what is typed in the side chat during a
   talk: its answer is read on the screen.
8. **The link drops:** one new link, seeded with the end of the talk; time and
   cost go on adding up. If that fails the talk ends and says why. Never another
   provider or voice in its place.

### What it costs

From [OpenAI's prices](https://developers.openai.com/api/docs/pricing.md#live-session-duration),
read on 25 December: **$0.05 a minute** for `gpt-live-1.2`, -1.1 and -1, billed by the
second, silence and a muted microphone included. No price per token is listed
for GPT-Live, so the text sent to it is in the minute. The look-ups are billed
[apart](https://developers.openai.com/api/docs/guides/voice-latency-cost.md?api=live).

| A talk, with 3 or 6 look-ups | 5 min | 10 min |
|---|---|---|
| GPT-Live | $0.25 | $0.50 |
| Consulting by `gpt-6-luna` (estimate, up to 34 thousand tokens of outline) | + $0.01 | + $0.02 |
| Consulting by `gpt-6.2-sol` (the same) | + $0.15 | + $0.25 |
| Consulting by Claude on a subscription (see the conflict below) | the plan's usage | same |
| For comparison, estimate: `gpt-realtime-2.1` with 8 to 34 thousand tokens of the conversation inside | $0.40–0.60 | $0.80–1.10 |
| `gpt-realtime-2.1-mini`, the same | $0.12–0.15 | $0.25–0.30 |

- **Running time** and its price are always in the sheet ("4:12 · US$ 0.21"),
  from the service's own count (`session.usage.updated`), which wins over ours.
- **Idle:** after 1 minute with nobody speaking and no look-up running, the link
  and the microphone close: "Paused. Nothing is charged." One tap goes on, with
  what was said. The WebSocket has no standby price, so a pause is a close. A card
  that waits does not hold the link open.
- **Limit:** 30 minutes a talk ($1.50), a notice at 25, a tap for more. Both
  numbers are voice's settings. A session also ends when OpenAI says
  (`expires_at`; the length is not published).
- Without audio for 15 s (app closed, network gone) the link closes, as today.

### Consent, key, data

First time on a device, before the microphone opens: **"Talk through OpenAI?"**
The text is the worker's (`question` of `voice::talk::options`), so that it
changes with what is sent and every app shows the same: who talks (GPT-Live, by
OpenAI), that it gets the conversation *without being asked for it* (its title, how
it began and its last messages word for word with their commands, up to 18 KB; then
what is new, about every 20 seconds), the last 12 messages of the side chat itself,
every looked-up answer and the answers to what is typed meanwhile; who looks things
up, and what that one reads, the path of the folder with it; the price. Buttons: "Start talking", "Not now".

| Who consults | To OpenAI | To the consulting provider |
|---|---|---|
| An OpenAI model | the voice, the digest, the notes of point 7, the side chat's last messages, the answers; and what is on the right | the outline, the passages and the results of functions: the same company, said apart all the same |
| Claude, or another provider | the voice, the digest, the notes of point 7, the side chat's last messages, the answers | the outline, the passages and the results of functions; Claude's company has the conversation already, any other is named in the question |

**Secrets of a known shape** (a private key, `sk-…`, `password=…`, a URL with a
password) are masked in all of it, `[masked]`, and in the results of the side
chat's own calls. That is a help and not a promise: one in another shape passes,
and what the person types or says to the side chat is not touched. No text on a
screen counts on it.

A typed side chat asks the `consult` question alone, and only when the model's
provider is not the conversation's own.

- API data is [not used for training; abuse logs are kept up to 30
  days](https://developers.openai.com/api/docs/guides/your-data.md); recordings only with `store: true`.
- **States, before any charge** (`voice::talk::options`): no OpenAI provider; no
  key; key refused; key without GPT-Live; ready. No credit shows only at the
  start. Each names its way out, and "no key" opens the OpenAI provider's screen
  that exists. The voice worker learns the state, never the key. A ChatGPT plan
  does not serve: the API is billed apart.

### The conflict in letting Claude consult

A `claude-code/` consulting model means that iii's loop, not Claude Code, calls
Claude on the person's subscription. [Anthropic's
page](https://code.claude.com/docs/en/legal-and-compliance) says, under
"Authentication and credential use": "Anthropic does not permit third-party
developers to offer Claude.ai login into their own applications, or to route
requests through Free, Pro, Max, or Ultra plan credentials on behalf of their
users." It may enforce this without notice. So that option goes against the page,
though iii has such a provider already; an Anthropic API key
(`provider-anthropic`) does not, is billed by the token, and does not follow the
conversation's account. The conversation itself runs in Claude Code and is not
in question.

### Permissions

New and read-only: `claude-code::permissions::check { session_id, tool, input }`
→ `allow | deny | ask`. The harness translates `shell::exec*` to `Bash`, the
reading `coder::*` and `shell::fs::*` to `Read`, a search to `Grep`, a listing (or a
search by names) to `Glob`, the writing ones to `Edit`, `web::fetch` to `WebFetch`. The order is [Claude Code's
own](https://code.claude.com/docs/en/permission-modes): deny, ask, allow, mode.

**What is judged is what runs, and what is not wholly understood is a card.**

- *Commands.* `shell::exec` has no shell. The harness splits the line once, the
  check gets the words (`argv`), and the function runs those same words
  (`command` and `args`). An operator outside quotes is refused, with how to do it.
  When the check answers with other words (`runs`), those run and are what the
  card shows. More than 500 words or 32 KB is a card at once, and so is what took
  three seconds to look at.
- *Reads.* The commands that run as a read are a short list, each with the options
  that are known to only read (`echo`, `pwd`, `date`, `ls`, `stat`, `du`, `cat`,
  `head`, `tail`, `wc`, `sort`, `sed -n N,Mp`, `jq`, `diff`, `grep`, `rg`, `find`,
  and ten subcommands of `git`). Any other program or option asks.
- *A read runs nothing that a file names.* A script of the project is a file like
  any other, and the side chat may have just written it. So git runs without its
  hooks, `fsmonitor`, index refresh, pager, external diff, `textconv` and gpg
  (`check/git.rs`), and `rg` without its settings file. A commit is written in one of
  git's own ways or with placeholders from a list: `%G?` in any form asks gpg. Git has no option against
  a `clean` or `process` filter, a hook in its settings, an object still to be
  fetched, or what a repository inside this one is set to: there it asks. Git
  LFS's own filter, as it installs itself, is let run. The folder of
  `core.hooksPath` is protected like `.git`.
- *A read has a bound* (`check/cost.rs`), for nothing holds the memory of what the ide
  runs. `jq` runs with a filter that is a way into the document and a choice of what
  is there, on up to 1 MiB; a pattern may ask for 250 copies of a part (`{n,m}`) and
  for no group again (`\1`); one of git's, whose memory grows with what it may match in
  more than one way, for few sets of places. In the background, where nothing stops it, no read runs
  without a question.
- *A denied file* is denied to every reader: a command that names it, has it as
  the value of an option, or goes through the folder it is in; what git keeps of
  it, under any name or id. A search runs without it (`leaves_out`, put in the
  search's own exclusions), and so do `grep -r`, `rg`, `diff -r`, `git diff`, `git
  show` and `git grep` (in `runs`). A program nobody knows asks when such a file is
  within its reach, also in `bypassPermissions`.
- *A Mac's names.* Its disk takes `.ENV` for `.env`, `ſ` for `s` and an accent in
  either way of writing it, runs `rm` for `RM`, and has more paths than one to
  each file. So a refusal compares names without case, `/System/Volumes/Data/x` is
  `/x`, and a path through `/.vol`, `/.nofollow` or `/.resolve`, which does not
  say which file it opens, asks. All of it on every system, so that both are
  tested; what allows still takes the very name.
- *What the system makes up.* `/proc/self/cwd`, `/dev/fd` and `/dev/stdin` are one
  thing to the command and another to the worker that judges it; `/proc/<pid>`
  (`cwd`, `root`, `fd`, `environ`) tells of another process, and a disk in `/dev` is
  every file on it. So all of `/proc`, and all of `/dev` but `null`, `zero`, `full`,
  `random`, `urandom` and `shm`, asks in every mode, whatever the rules allow: named
  to a function or in the words of a command, as the folder it runs in, or by a link
  on the way, followed here one by one. A search or a copy of the whole of `/` goes
  through them. What a rule refuses by that name, or by where it leads, stays
  refused. (Text that a program is given, as `python3 -c`, is not read for paths.)
- *Options come first.* macOS's `cat`, `stat`, `head`, `sed` and others take all that
  follows the first file for files: `stat a.ts -c .env` tells of `.env`. A read
  runs with its options before its files.
- *Deny or ask `Grep` and `Glob`* hold for searches and listings.
- *A whole folder* (`shell::fs::sed` with `path`, a removal, a move, a mode)
  asks, or is refused when something in it may not be touched.
- *The web.* Only GET and HEAD with nothing sent are judged by the address; a
  body, a header or another method is a card. Redirects are off: the next address is a
  call of its own.
- *Arguments* the translation does not know (`env`, `stdin`, another folder's
  worktree) are a card that shows all the function is given.
- *A yes on a card* is judged again at that moment: a deny written since wins.
- *A side chat without its record* runs nothing (`side_chat_no_record`). The record
  is deleted last, after the turn that it judges.

| In the conversation | In the side chat |
|---|---|
| deny, ask rule | refused; card |
| allow rule, any scope | runs if the command, and each one that it runs, is allowed or only reads; a protected path (`.git`, `.claude`) is a card |
| `default` | reads in its folders and commands that only read run; the rest is a card |
| `acceptEdits` | also edits in its folders |
| `auto` | as `acceptEdits`: its classifier cannot be asked from outside, so what it would judge is a card |
| `plan` / `dontAsk` | as `default`, but edits / all cards are refused |
| `bypassPermissions` | runs, except deny and ask rules and the removal of a critical path |
| no equivalent, a hook on that tool, or no answer from the check | card |

The card is today's permission card: allow once, allow in this side chat, deny.
"In this side chat" is offered for a rule Claude Code names, or for a function by its
name when it is one of twelve that only tell what their name says (`REMEMBERED` in
`judge.rs`: lists and views of cron, github and kanban). For any other, what a call
does is in what it is given, so it is asked each time. A yes for a function on
another machine names that machine and holds there alone.
Today's matcher is loose on purpose (`rules.rs:370`), so allowing needs a strict
one, and the check must also read managed settings and a mode changed in the
terminal, which `permissions::list` does not.

### The sheet

**Phone:** over the conversation, which stays in view. One line says who talks,
who looks things up and what it may do; under it, time and price. Words appear as
they are said; a looked-up answer opens its calls. Up is the full page, down puts
it away; "Bring back" puts a phrase in the conversation's field, unsent.
**Computer:** the same, beside the conversation. No key answers a request in
either conversation while a talk is on: only a click on the bar. New code starts
from today's main, on top of the rules of the decision bar already there.

### Where it is

| What | Where |
|---|---|
| The side chat's record, model, yes, outline, search, permissions | `harness/src/side_chat/consult/` (`translate.rs`: a call in Claude Code's words; `judge.rs`; `mask.rs`) |
| `harness::side-chat::{consult, digest, said, settle, take-back}`, for the apps and voice | the same |
| `claude-code::permissions::check` | `provider-claude-code/src/cli/check.rs` (`check/argv.rs`: the words; `check/reads.rs`: what only reads; `check/git.rs`: how git reads) |
| The calls that harness, provider-claude-code, ide and web are all tested on | `harness/tests/side-chat-corpus/` |
| `router::talk`, `router::talk::options`: any provider that answers `provider::<id>::talk` | `llm-router/src/talk.rs` |
| GPT-Live's link | `provider-openai/src/talk.rs` |
| `voice::talk::{options, start, push, hush, stop}`; the decisions apart from the wires | `voice/src/talk/machine.rs`, `driver.rs` |

- `voice::call` did not change; the two never run in the same session at once.
- What GPT-Live is told to say aloud (`commentary`) speaks to the person: the
  model reads it out, so an order to the model in it would be read out too.
- A phrase taken back takes the name it gave the side chat along.
- `voice::talk::options` reads the key afresh, so a key just added serves at once.
- **Versions:** an older app opens such a side chat and types in it, with no Talk;
  an app of now on an older voice shows no Talk either. Without `side_chats` in
  the harness nobody shows a side chat at all.

Measured before, with Haiku as the one who consults: the whole conversation in the
prompt 130 thousand tokens, 5 of 5 right; outline and search 34 thousand (22
with short ids), 5 of 5; the last 24 KB and search 13 thousand, 4 of 5. Haiku's
first word 0.95 s (0.59–1.66, 56 calls), iii's loop 0.2 s. Claude's own voice
answered in 1.6 s.

### What an independent review found

Read before a merge, by someone who had not written it, with proofs that ran.
All nine are mended, each with a test that fails without the mend:

| | Found | Now |
|---|---|---|
| 1 | The check read the command as a shell does and `shell::exec` runs no shell: `find . \| echo -maxdepth 0 -exec sh -c '…' ';'` was "a read", in `plan` too, and ran `sh`. | The words are split once, judged, and run. |
| 2 | `web::fetch` was judged by its address alone: a POST with a body was a read, and a redirect led to another, even a denied, site. | GET and HEAD with nothing sent; no redirects. |
| 3 | `shell::fs::sed` with a folder was judged by the folder and rewrote `.claude/settings.json` and git's hooks. The same for removals, moves and modes. | A card always, or every file is judged. |
| 4 | `deny Read` was passed by searches, `cut`, `git show`, `git blame`, `diff --from-file`, `grep -f`. | Denied to every reader; searches leave it out. |
| 5 | The question said "a summary"; the last messages go as they are, and news every 20 seconds. | It says so. Known secrets are masked. |
| 6 | A card allowed after a new deny rule still ran. | Judged again. |
| 7 | While a side chat was deleted, its last call was judged as an ordinary session's. | Refused without the record, which goes last. |
| 8 | An agent could call `consult`, `digest`, `said`, `settle` and `take-back`. | Denied in `iii-permissions.yaml`. |
| 9 | Two talks could be open, and paid, at once. | A new one ends the other. |

The second reading confirmed these and found more, mended the same way:

| | Found | Now |
|---|---|---|
| 1 | `git status` and `git diff` refresh the index and run `post-index-change` from `core.hooksPath`: a script changed, moved to `.githooks/`, and run by "a read". | Git runs with what it could run turned off. `--no-optional-locks` and an empty `core.hooksPath` were not enough: `fsmonitor` and `clean` filters still ran. |
| 2 | `git show --stat <id of a file>` prints the file; `git log -p -- '[.]env'` is a pattern. | Revisions run as `<it>^{commit}`, paths as literal ones. |
| 3 | "Always" on one machine held on every other. | The machine is in the key and in the words. |
| 4 | "Always" was offered for any function but a few. | For twelve, by name. |
| 5 | 30,000 words took 6 GB. | A card at once; a bound on time too. |
| 6 | The question left out the side chat's own messages and typed answers. | Named. |
| 7 | `PGPASS`, `DB_PWD`, `STRIPE_KEY`, `ENCRYPTION_KEY`, `pass`, `client_credentials` were not masked. | Masked, when they are given a value. |
| 8 | Deny `Grep` and `Glob` were not heard. | Heard. |
| 9 | A repository inside, with no `.gitmodules`, ran its own `fsmonitor`. | A card. |
| 10 | Of two "always" at once one was lost. | A record is changed one at a time. |

Then the check was attacked by its own tests: 394 written calls, 165 of them
harmful as written, are translated by the harness, judged by the provider and run by
`ide`'s and `web`'s own functions in a temporary folder; commands made at random are
judged and run; and sequences write a script and then read, in a repository set to run
scripts for all it can. Nothing allowed as a read ran a script, changed a file
(git's index among them), showed a denied one or left the folder. These found three
more: `git branch --sort=signature` runs gpg; `diff -r folder file` compares the
folder's file of that name, excluded or not; and an option's value that looked like
one of ours was dropped, and took the exclusion after it as its value.

**On a Mac**, 2026-12-26 (macOS 27.2, git 2.54 from Apple and 2.56.1): the same tests ran
there for the first time as a whole. `cat .ENV` was refused already, for the disk
says a file's own name. What was open: in every mode, a file whose rule was written in
other letters than the disk's, or with its accents the other way, and the size and dates
of a denied file by `stat`; in `bypassPermissions`, or under a rule that allows reading
anywhere, also another path to the file and a program in capitals (`RM`, `RG`). Of the calls, now 426, 185 are harmful as written: 10 only
with Linux's programs, 20 only on a Mac (`on` in `cases.json`).

A read leaves nothing behind that goes on in the folder: with git's file watcher on
(`core.fsmonitor`), an ordinary `git status` starts it and a side chat's does not. What does
go on is `git commit`'s `git maintenance`, which from git 2.55 holds a lock until after
the commit has answered; the tests' own commits run without it.

**How often it asks.** Of 53 commands that agents look around with (listed in
`check/tests.rs`), in a folder that Git LFS is set up on:

| | Before | Now |
|---|---|---|
| no rules | 40 (23 without LFS) | 5 |
| `deny: Read(.env), Read(secrets/**)` | 42 (30 without LFS) | 6 |

The five are `file`, `tree`, `git stash list`, `which` and `node --version`; the sixth is
`git log -p` over the whole past.

**Known limits.** A listing shows the *name* of a denied file, never what is in
it. What a command outside the list of reads runs, once a rule or the person allows
it, is that command as it stands: `git commit` runs the hooks. A filter that the
person set for all their repositories makes `git status` ask in each. An interpreter that the person allowed by a rule, or that `bypassPermissions`
runs, does what its code says and nobody reads that code; the check sees the files
it names. A `harness::hook::pre-trigger` hook of the person's own may still change
a call after it was judged. Between the check and the call a file can change
under both.

### Not chosen

- **WebRTC from the app**, which [OpenAI
  recommends](https://developers.openai.com/api/docs/guides/voice-webrtc.md?api=live): better on bad networks,
  standby at $0.02 a minute, and the key stays on the engine there too. It needs
  a native library on each platform, and the phone must reach OpenAI itself.
  Worth it if the measurements show the engine's hop. The rest would not change.
- **The Realtime API:** one model hears, thinks and calls tools, so the loop
  would be OpenAI's, not the harness's, and all the outline would go to it.

### Measured with the real service, 2026-12-26

Fourteen talks, 761 seconds, about $0.66 in all by our own count ($0.634 of
minutes, $0.022 of look-ups by `gpt-6-luna`; the bill itself was not seen). A test
engine with these workers, a made-up shop's conversation in Portuguese with three
made-up secrets in it, and a person played by recorded voices. The sound went in at
the pace of a microphone, from one machine, some 45 ms from the service.

| | Measures | Median | Range |
|---|---|---|---|
| End of speech → first sound, answered by itself | 27 | 1.6 s | 0.1–2.2 s |
| The same, when it looks something up ("I'll check how the payment was left") | 12 | 2.1 s | 1.8–2.4 s |
| End of speech → what was looked up is there | 12 | 4.1 s | 2.2–8.0 s |
| End of speech → it begins to say that | 9 | 4.2 s | 2.5–6.7 s |
| End of speech → the person's last word written down | 41 | 1.2 s | 0.9–1.6 s |
| Asking for a talk → it listens | 14 | 2.1 s | 1.7–3.1 s |

- **The engine's hop** adds about 1 ms (0.8 median, 1.1 at p95, measured without
  the service). Nearly all of the time is the model's.
- **It hands over when it should and invents nothing.** Ten questions whose answers
  are not in the opening, all looked up: the seven that the conversation answers were
  right, for the two that it does not the answer was that it does not say, and for a
  password that the harness had masked, "I can't recover it, it is masked in the
  history". What the opening has (what Claude Code does now, how many tests passed)
  it said by itself, right each time. While a card waited it answered none of five
  questions, and said that a tap is missing.
- **Portuguese** (`bossa`): a speech recogniser of another maker, run locally over
  eight talks, wrote 96% of the words that the service says it spoke. It heard every question right.
- **Speaking over it:** quiet 1.5 s after the person began, then the answer to what
  they said (one measure). Its sound came at most 0.3 s ahead of its pace, once 0.4,
  so next to nothing is queued.
- **"At ten... no, at twelve":** one card, for twelve. A spoken "yes, go ahead" ran
  nothing, and it said that a tap is still missing. The tap ran it.
- **The pause:** closed after 61 s of silence, and no connection was open then or
  10 s later. A tap went on, knowing what was talked about. No talk left one open.
- **Its own voice back into the microphone**, simulated 12 dB lower and 120 ms late:
  no word of it was taken for the person's, but the look-up waited 2.5 s instead of
  1, for a room that is never quiet. A real loudspeaker was not tried.
- **The conversation goes on meanwhile:** it knew what Claude Code had done in those
  23 seconds, and what was typed, and read neither out by itself.
- **What left:** the opening had none of the three made-up secrets. The bytes sent
  match the sound and the opening. The question did not name two things that go: the
  conversation's title, and the path of its folder, to the model that looks things
  up. Now it does.

It found two defects, both mended in voice, with what the service really sent as the
test: one exchange became five messages, because the person's last words come after
the voice began, and a space or a full stop alone took a line, could take a
request back and kept the link from going idle.

**Still not known:** an open loudspeaker in a room, other accents and noise, how long
OpenAI lets a session last, and its own bill against our count.

### Choices, settled on 2026-12-25

| | Choice | Settled |
|---|---|---|
| 1 | Who consults by default: an OpenAI model on the same key, or Claude on the conversation's account? Claude keeps the account in step, costs no more and sends OpenAI less, but goes against Anthropic's page. | `openai/gpt-6-luna`; the picker offers the rest. |
| 2 | Pause after 1 minute of silence, limit of 30 minutes a talk? | Yes, both changeable. |
| 3 | In `auto`, commands no rule allows: card, or run? | Card. |
| 4 | In `bypassPermissions`, does the side chat run everything too? Both can then change one folder at once. | Yes, as the conversation does; it is told not to carry on the conversation's work unasked. |
| 5 | Does a talk end when the side chat's page closes? | No: it goes on, with its clock in sight, until "End", the pause or the limit. |

## Part 9 (2026-12-26): a conversation that asks the person first

A client could give a conversation of iii's a list of functions to run and a
list to refuse (`options.functions`). It could not say "ask me about these",
and the list was the last send's: a chat opened in another client replaced it
with that client's `allow: ["*"]`. In another harness it had no list at all:
`options.functions` and `options.system_prompt` were dropped, and whatever its
agent called with `iii call` in a shell ran with the shell's rights.

Part 9 lets the client that starts a conversation say, once, what runs, what
waits for the person's yes and what is refused; keeps that with the
conversation in whichever client it goes on; and holds Claude Code and Codex to
it for what they do with iii. It also lets a client tell another harness's
agent what the conversation is for.

Its first user is the `home` worker of `2026-12-home-views`, which numbers its
decisions in the same row (H42 to H46, H50, H59 to H66, H69, H74 and H75 are
there).
Nothing here knows of it.

| # | Decision | Why |
|---|---|---|
| H47 | A harness that declares `capabilities.instructions` gets a send's `options.system_prompt` as the turn's `instructions`, beside its agent's own system prompt; the harness keeps the text (32 KB at most) for the conversation's later turns, whoever sends them, until a send brings another. provider-claude-code puts it after its iii note, acp-client at the end of its note, wherever that goes. | A send from another client, a notification or a queued message must not leave the agent without it. An undeclared one is dropped, as before. |
| H48 | `FunctionPolicy` gains `ask` and `ask_each`. A call is judged `deny`, `ask_each`, `allow`, `ask`, else refused. `ask_each` **grants nothing by itself**: it says which of the functions `allow` and `ask` reach are asked about at every call. | Two short lists instead of a mode per function. An older harness knows neither and refuses what only they reach. |
| H49 | A policy that has `ask` (an empty list too) or `ask_each` **stays with its conversation**: from the message that brings it on, for the running turn too, until another policy that asks replaces it. One that carries a number (`rev`) is not replaced by one with a lower number, or with none. No agent sends one (`limits_not_yours`). A sub-agent is held to its parent's. | The policy belongs to the conversation, not to the last client that wrote in it. A message sent just before the person tightened it, or a call that began before that and sends its policy with every sentence, would bring the old one back. |
| H51 | A call that asks waits for a permission card in the conversation, in Needs you too, answered on any device. Where nobody can be asked (`harness::function::call`, an observer's call, its conditions) it is refused. The harness's own tools about the turn (`harness::ask`, `todo`, `set-description`, `agent::extend`) ask nothing; `deny` takes them away. **What no agent may ever call is refused before a card**, since the dispatch refuses it whatever the answer. | One card, the one the clients draw. A yes that is worth nothing must not be asked for. |
| H70 | A call whose payload names other calls is judged as **the strictest of itself and of each of them**: the steps of `fp::pipe` and `fp::batch`, the target of `cron::schedules::create` and `::update`, what `queue::enqueue` and `bridge.invoke` name, what a command of `shell::exec` and `::exec_bg` does with the `iii` command line. The card names them; its "always" covers none of them; a step that can't be read asks. | They run as the worker's own calls, so nobody else asks: a step could write the limits' own record. |
| H52 | The `pre_call` hooks come first, and are told that the conversation has limits (`limited: true`). What approval-gate denies or holds is its own; a yes the person gave on its card is not asked for again; a call it lets through by a rule of its own is judged here as any. A call these limits held runs no hook again when it is released. | One yes is enough, and the stricter of the two wins. |
| H53 | A harness that declares `capabilities.limits` gets `limited: true` with each turn of such a conversation, never the lists, and asks `harness::limits::check` about each shell command. | One parser and one policy, in one worker; a change of policy holds from the next command. |
| H54 | `iii call x::y …`, alone on its line with every special character in quotes, counts as `x::y`. Any other way to write a call is denied, with how to write it; another subcommand, option or engine asks, and so does **a command whose name is known only when it runs** (`$TOOL x`, `… | sh`, or `timeout $T x`, where the variable may bring one), also in a text that another program may run (`awk 'BEGIN{system("$T ps")}'`), unless `call x::y` follows it in plain sight: that is another way to write a call. **A program that only reads or writes text runs nothing it is given** (H72). A command that does nothing with iii is the agent's own rules' business. | The person's card says what runs. A model writes it right the second time. |
| H72 | What a text says of iii depends on who gets it. A short list of programs only read or write text (`grep`, `rg`, `echo`, `cat`, `tee`, `jq`, `git commit`, `git log`, `gh pr` and the like): their arguments and here-documents are not read, unless an option of theirs runs something (`git -c`, `rg --pre`, `sort --compress-program`), what they write or keep goes to a program that is not on the list, or a shell runs something inside it (`$(…)`, a backtick, `<(…)`). **Any other program** given a text in which `iii`, whatever is glued before it, is followed by a subcommand, or by a word a shell could make one of, asks: `make -f -`, `python3 -c`, `awk`, `sed`. So does one in which a name that a shell puts in there (`$T`, `$(…)`, a backtick) is followed by a subcommand, written out; not `$1, $2`, nor what an option is given (`make -C $DIR build`). | Before it, one ordinary command in eight was asked about or refused for a commit message or a search that names `iii call`; and `git -c alias.x='!iii compose down' x` was not. |
| H55 | In Claude Code a conversation with limits runs in the mode `default`, never `auto`, never with a skip flag, and its PreToolUse gate blocks a command when it cannot run itself (`onFailure: "block"`, Claude Code 2.1.295). It does not start with the hooks off, in a version nobody can tell, or without the engine's address for its shell. | Its auto mode has no card. Without `III_URL` its `iii` follows a `worker-compose.yaml` of the folder. |
| H56 | In Codex it runs in `workspace-write` (or `read-only`), where a command has no network, so whatever calls iii must ask to leave the sandbox; the request goes to `check`, and `auto_allow` allows nothing. No card has an "always" of Codex's own, whatever it is about; without the engine's address the turn fails. Only the built-in `codex` declares `limits`, and **not while a rule of the person's own in Codex lets `iii`, or a program that runs whatever it is given, out of the sandbox with no request**: acp-client reads those rules for each description and when a turn starts, and says which rule, in which file (`limits_detail`). One it can't make sense of counts as such; one for another program (`git status`) changes nothing. | The sandbox holds what a parser cannot read. Codex keeps "commands that start with `bash -c`" and "allow this host" for every conversation, and "don't ask again for commands that start with `iii call`", picked in a terminal weeks ago, would undo the limits with nobody told. |
| H57 | Every other ACP agent, and a person's own `codex` entry, declares no `limits`. | Each decides what it asks about; most ask for nothing. A message under a policy that asks doesn't reach one (`limits_not_held`), whoever sends it, now or after it waited, a steer and a retry too: what the harness's worker declares then counts, not what it did when the conversation began. Unless the policy says `unheld: true`: its sender knows, because the person was told. The word is part of the policy, so it stays with the conversation as the rest does (H49), goes to the harness's worker with each turn, and is never a sub-agent's (H58). What the harness's own worker tells of, its agent has done already: it is taken. |
| H73 | A standing observer (`once: false`) of a conversation with limits is **not told of what that conversation did itself**: a call it or a sub-agent of its made, or a message, turn or other `session::*` event of its own. The delivery is recorded as `own-call`. An observer that fires once, and a sub-agent's report, come as before. | A chat that observes what it does notifies itself, for as long as nobody looks, and pays for each turn. |
| H58 | `harness::switch` refuses such a conversation (`not_switchable`), and an iii conversation with limits starts a sub-agent only in a harness that declares `limits` (`limits_not_held`), whatever `unheld` says. | The policy is in the record a switch drops. |
| H71 | In a conversation with limits the worker is told which messages **a person wrote** (`person: true`, by the rule that lets a message answer an iii card: not one said aloud). Any other one is typed as a message: never a command of the agent's (`!ls`, `/logout`), which is refused with the reason, and never the answer to an open card, which it waits behind. | A notification or another agent could otherwise run a shell line, or say "Allow once", as the person. |
| H67 | `approval::let-through {session_id, limits: true}` (approval-gate): the person says once that this conversation's own limits do the asking. The gate then holds no call that only its mode held, and that only while the harness says, with each call, that the conversation has limits. `never`, `always_ask`, the `rules`, a `policy` function and a sub-agent in another harness stay as they are. | In its default setting the gate asks about every call, and its card comes first: the one with "Always allow this here" was never seen. The grants it has (`approve-always`) go over the operator's own rules. |
| H68 | A card of `ask` offers **Always allow this here**: this conversation, this exact function and its machine, any device. Never for `ask_each`. It is kept apart from the policy, and `deny` and `ask_each` still win over it; neither a sub-agent nor a new conversation has it. | A person who meets the same card ten times stops reading cards. |

### The wire

```typescript
// options.functions of harness::send, kept by the conversation when it asks (H48, H49)
{ allow?: string[]; ask?: string[]; ask_each?: string[]; deny?: string[]; expose?;
  rev?: number;             // whole: one with a lower number, or none, never replaces the conversation's
  unheld?: true }           // the person knows that this harness may not hold it (H57)

// <ns>::harness::describe: capabilities gains
instructions?: boolean      // takes a turn's `instructions`
limits?: boolean            // holds what its agent runs to harness::limits::check
// <ns>::harness::describe, and an entry of harness::harnesses::list, gain
limits_detail?: string      // where `limits` is not set: why not now, for the person to read
// <ns>::harness::turn gains
instructions?: string       // at most 32 KB; only where declared
limited?: true              // the conversation's policy asks; sent whether or not `limits` is declared
unheld?: true               // with `limited`: the policy says so (H57)
person?: true               // with `limited`: a person wrote the message; <ns>::harness::steer gains it too
// and may answer why it takes no turn, for the person to read
{ accepted: false, reason?: string }

// harness::limits::* (internal, never an agent's)
check  { session_id, command } -> { calls_iii, decision: "allow" | "ask" | "deny",
                                    function_id?, namespace?, reason?, choice? }
always { session_id, function_id, namespace? } -> as get   // the person took `choice`
get    { session_id } -> { limited, always: string[] }
forget { session_id } -> { forgotten: number }

// harness::hook::on-pre-call input, and approval::evaluate, gain
limited?: true              // the conversation has limits: the harness judges the call by them too

// approval::let-through (approval-gate, human only)
{ session_id, limits: boolean } -> { settings }   // `settings.limits_ask`; `false` takes it back

// harness/rejected
{"code":"instructions_too_long","harness","max_bytes"}
{"code":"limits_not_yours"}          an agent's send with a policy that asks
{"code":"limits_not_held","harness"} a message under a policy that asks without `unheld`, or a sub-agent, in a
                                     harness that does not declare `limits`. Of a message that waited it is the
                                     `failure.code` of its turn, retryable: it goes first once it may. So it is
                                     of a turn whose worker sees only then that it can't (H56)
{"code":"not_limited","session_id"}  check, on a conversation without limits
{"code":"asked_every_time","function_id"}
```

- `calls_iii: false` leaves the command to the agent's own rules. `choice` is an
  entry of the card's `choices` (`id: "always_here"`); a client finds it by that
  id in `permission.choices`. On a card of Codex's, which carries no
  `permission` object, it is an option of the question, by its label.
- A **bare** id in a list reaches every namespace, `<namespace>/x::y` one.
  "Always here" holds for the one the call named.
- `rev` compares two policies that ask. Over one with a number, a lower number or
  none changes nothing: whoever sends none doesn't know that there is one. Any that
  asks replaces one without a number. It is **a small counter of whoever owns the
  policy, never a clock**: the owner counts from 1 on, with every send, and never
  starts again for the same conversation; a time in it would leave every other
  sender behind for good.
- `always` lives in the private scope `harness_limits`. In such a conversation no
  agent writes a `harness_*` or `approval_*` scope with `state::*`, whatever the
  policy allows.
- An observer set up before keeps what runs by itself in the policy the
  conversation has when it fires. When the conversation's turn can't be read then,
  one set up under a policy that asks calls nothing; any other goes on.
- The policy is in the conversation's turn record. If that is gone, so is the
  policy: the next send brings it again.
- A person's fork is an ordinary chat of its own, without limits.

**When it begins in the middle.** The first limits of a conversation that is
running hold iii's turn at once and another harness's from its next turn. A
Claude Code that began before them starts again, under the same session, when it
is idle; while it is busy the message fails and says so. Codex starts again too.
With the worker's hooks off a limited turn fails: nothing would hold it.

### Older workers

| Older | What happens |
|---|---|
| harness | It drops `ask`, `ask_each` and refuses what only they reach. The policy is the last send's. Other harnesses get neither field |
| provider-claude-code, acp-client | They declare neither; `limited: true` is ignored and `instructions` are not sent. Nothing holds the agent but its own rules, which `harness::harnesses::list` tells a client by the missing capability |
| approval-gate | No `let-through`: the gate asks as before. With a newer gate, an older harness does not say `limited`, and the gate asks too |
| the clients | The card is today's permission card; the new choice is one more of its `choices` |

### What it does not hold

Plainly, since a client may tell the person that a conversation is held:

- **A yes to a shell is a yes to everything the machine's user can do.** A command
  the person allows, or that `allow` or the agent's own rules run, can change the
  engine's files and the state worker's, so also this conversation's policy and its
  "always"; and a program that speaks to the engine as a client of the person's can
  answer a card, or send a message as the person. That holds for iii's `shell::exec`
  as for the shell of Claude Code and Codex. Nothing here stops it: the card is where
  the person does. **Nor is it this conversation's shell alone**: one of a conversation
  without limits is asked nothing, and what an agent runs there can steer this one
  (`iii call claude-code::harness::steer`), answer its cards or send it another policy.
- **A command that does not show what it calls** is not seen to call iii: a script
  file (`sh run.sh`, `make x`, `. env.sh`), an alias or function of the machine, a
  program that builds the name or the subcommand, or has it encoded
  (`perl -e 'exec "ii"."i"'`, `base64 -d`), a pattern in the name (`i*i ps`) in a text
  that a program runs, one that uses an SDK or a socket,
  a copy of iii or a link to it under another name (made in the same command too:
  `ln -s "$(command -v iii)" k && ./k ps`) whose arguments are not `call x::y`, a program this
  reader does not know that gets the bare word `iii`, or a variable, and runs it
  (`mytool iii`, `mytool $X`), one after an option of a program, where it is taken for the
  option's value (`mytool --fast $X ps`), or one that a program of another language puts in
  (`"%s ps" % name`). The agent's own
  rules judge those. Tried: with `Bash(*)` allowed in the person's Claude Code
  settings, a script that decodes `iii call …` ran it; without that rule Claude Code
  asked about the script, and the card shows its path, not what it does. In Codex such
  a script has no network until the person lets it out of the sandbox.
- **What one command writes and a later one runs.** A command is read by itself. A
  file, a commit message, a branch, a pull request's text or a setting that says
  `iii compose down` is written with no question, and the command that runs it
  (`sh notes.txt`, `git log -1 --format=%B | sh`, which asks as any `… | sh`) does not
  show it. In one command both are seen, and it asks.
- **approval-gate's own lists**: `never`, `always_ask` and the `rules` judge the call of a
  function, as before these limits. A command of a shell that names one
  (`iii call email::send`) is not that call: here the conversation's own lists judge it, and
  in a conversation without limits nothing does. What must never run is on `deny` too.
- **What the machine has the listed programs do** (H72): a hook of the repository, a
  pager, an editor or a filter in git's own settings, a configuration of `rg` or `gh`, or
  another program under the name `grep` (`PATH=/tmp/x grep …`). A variable of the same
  command that itself says what to run (`GIT_PAGER='iii ps' git log`) is read, and so are
  those that a `shell::exec` brings in `env`.
- **An observer the conversation set up before it had limits**, at a moment when the
  state can't be read three times in a row: it goes on as without them, since nothing at
  hand says that they came. One set up under limits calls nothing then.
- **A loop through somebody else.** H73 knows a call by the conversation's mark on it.
  What a worker does in answer to one has no mark: a chat that writes a key and observes
  `state::on-changed`, or observes the end of a schedule it runs, still notifies itself, and
  so do two chats that observe each other. It would take the SDKs (Rust, TypeScript,
  Python), or the engine, passing on the mark of the call a function is serving to the
  calls and events it makes meanwhile; the harness reads it already. Until then the yes to
  `harness::observe` is what stands before it, so whoever writes a policy puts that in
  `ask_each`.
- **What another client of the person's sends.** A policy that asks replaces the
  conversation's, also a wider one (`rev` holds only against one that is older in the same
  count, or has none), and after `let-through` the gate's mode does not ask in its place.
- **What asks though it does nothing with iii**, since a reader can't tell: a command whose name is in a variable, a
  substitution or a file (`$EDITOR f`, `bash "$SCRIPT"`, `curl … | sh`); one that runs
  another, with an unquoted variable before it (`timeout $T make`, `ssh $HOST ls`,
  `find $DIR`: in quotes they don't ask); a text that says `iii start` given to a program
  that is not on the list, or one that says `$NAME build` (`sed -i 's/iii start/iii compose up/' f`, a script on
  `python3`'s input that writes documentation, an alias of git's), or written to a file in
  the same command as one (`echo 'iii ps' >> README.md && make`); `pnpm --filter iii start`;
  any command that sets `III_URL`; a line nested more than 64 deep or longer than a million characters. None of
  them is refused. Of 400 commands an agent types in a day's work around iii (its commits,
  pull requests, searches, notes, builds), 2 asked and none was refused.
- **The person's own rules in the agent**: a `prefix_rule` of Codex's for a program that
  ends up calling iii by itself (a test, a build, `git push` with its hooks, a script), of
  which nothing tells before; one for `iii` or for what runs anything ends the limits
  aloud (H56), sometimes for a rule that would not have (`python3 -u x.py`). A
  `PermissionRequest` hook of the person's that says yes to Codex's requests.
  Claude Code's "Always allow in this project" on the card of a
  script, which is one of its rules from then on; "accept edits", or a mode changed in the terminal; a managed
  Claude Code policy that turns hooks off; `--bare` or `--safe-mode` in `claude_args`;
  a Claude Code before 2.1.295 whose gate cannot start, which goes on by its own rules.
- **MCP servers** of Claude Code and Codex, and any other ACP agent.
- **A function that runs others which its payload does not name** (H70 reads the ones
  that do): `code-runner::*` (a program with an SDK; its bridge refuses it
  `harness::limits::*`, `approval::let-through` and the answer to a card, as it does
  `voice::talk::*` and `home::chat::*`, but not what another worker calls for it later),
  `sandbox-code-runner::*` (a program on a connection of its own, which nothing stands before),
  `tmux::*` (keys typed into a shell), `workflow::start` (agents of its own),
  `cron::schedules::run` and `::resume` (a saved target), `queue::publish`,
  `iii::durable::publish` and the redrives (whoever listens),
  `sandbox::exec`; a database's and `compose::*`, which can change what runs; and one
  that sends what it reads to a function it is given (`output_function_id` of
  `tmux::terminal::open`, `voice::dictation::start`, `voice::call::start`). Whoever
  writes a policy puts these in `ask_each`; on `allow` they are the agent's to use as it
  likes. A third party's worker that calls what it is told is one of these too.
- **What a bridge calls** on another engine always asks: this policy speaks of this
  engine's functions.
- **Those who are not agents**: another worker or an operator can answer a card
  (`harness::ask::answer`, as the apps do), though not run the call past it with
  `harness::function::resolve`; and the terminal can open a conversation's Claude
  Code session after it was deleted here. What the person types in that terminal is
  the person's.
- A process outside Codex's sandbox that the person allowed and Codex later types
  into; the machine's unix-socket services, which its sandbox may reach (not tried).
- A side chat of a limited Claude Code conversation is judged by Claude Code's
  rules (H38), not by these lists.

How far the reader is to be trusted was measured, not argued: random command lines (three
generators, one of them the reviewer's: they nest quotes, patterns, assignments, `eval`,
`sh -c`, `xargs`, `env`, here-documents and options, and put texts that call iii into
programs that only write and into ones that run them) are run in bash and zsh with a
stand-in for `iii` that writes down what it was called with, and that is compared with
what the reader said. On 2026-12-26, 160,067 lines in both shells (seeds 90101 to 90106):
none was read as another call than the one that ran, and 8 that ran `iii` were read as
having nothing to do with it: an `awk` that joins `"iii"` and `" call …"` itself (5), and
`i*ii` and `ii*i` in a text that is run later in the line (3). Both are in the list above.
The reviewer's grid (44 ways to have a program run a text, by 29 ways to write iii) found one
more way, a variable that the shell inside opens, in 20 of 1,276 lines: none since. A
line nested 100,000 deep, in 19 ways, ends the reading and not the worker.

### Tried on the real agents, 2026-12-26

On an engine of its own (iii 0.28.1), with stand-ins for the models' APIs and no
account:

- **iii's loop**: a card outlives a restart of the harness and nothing runs
  meanwhile; of two answers at once one counts; another client's `allow: ["*"]` does
  not lift the limits; a sub-agent the person allowed waits at a card of its own;
  approval-gate in its default mode asked about `allow`ed functions until
  `let-through`, and its card is then the only one. With `fp::*` allowed, a pipe that
  writes `harness_limits` was refused, and one with a function that asks was a card that
  names it.
- **Who wrote it**, in Claude Code and Codex: `!…` and `/status` sent without a person's
  key failed with the reason and ran nothing, and an "Allow once" left the open card open;
  the same `!…` of the person ran.
- **Claude Code 2.1.358** through provider-claude-code, also with every `Bash`
  allowed, `bypassPermissions` as the default mode and `disableAllHooks` in the
  person's settings: allowed calls ran, the others asked or were refused, in each
  way of writing of H54. A hook's `ask` comes before an allow rule and the skip
  flag; its `allow` lifts no deny or ask rule; a hook that fails, times out or is gone
  lets the command go on unless it has `onFailure: "block"`; one that ends well and
  says nothing lets it go on even then. **The system prompt of a conversation's first request is
  kept until the conversation is compacted**, also on resume, so other
  `instructions` reach a running conversation only then.
- **Codex** (codex-acp 2.13.0) through acp-client: allowed calls ran with no card,
  the others asked; in the sandbox neither `iii call` nor a script reached the
  engine. Its refusal often ends the turn, and the agent is never told the
  reason. Its "don't ask again" writes a rule for every conversation, so no card has it.
- **A rule of the person's in Codex** (the CLI it bundles, 0.172, asked about invented
  ones). With `prefix_rule(pattern=["iii", "call"], decision="allow")` a call reached the
  engine with no request, 4 of 4 times. With H56: the description says `limits: false`
  and names the rule; a message fails with it, also the first after it was written; with
  the person's word it runs; with the rule gone the next turn is held again, in the same
  session. The same with the rule that Codex itself wrote for "don't ask again". The
  reader was compared with `codex execpolicy check` on 28 commands: it takes no allowed one
  for anything less, and says it can't read what Codex runs as a program (a variable, a
  loop, `"ba" + "sh"`).

Not tried: either agent on an account, with its real model.

### Not chosen

- The lists sent to each worker: two parsers of `iii call`, and a change of policy
  that waits for a restart.
- A list of functions in approval-gate that need no yes in the conversation, as H67 was
  first built: the gate's card still came first for every other one.
- Claude Code's own rules (`Bash(iii call x::y:*)`) in its settings: read at its start
  only, and a pipe or a variable slips by.
- Codex without the person's rules. `--ignore-rules` is of `codex exec` alone: its
  app-server (0.172) has no flag, setting or variable for it, and only the machine's
  administrator can add a stricter rule. A permission profile with one folder it may not
  read keeps an allowed command in the sandbox, but takes the network from the ones the
  person says yes to as well: no call would get through. A `PreToolUse` hook can't ask
  there. Another `CODEX_HOME` has no sign-in.
- The limits in a record of their own, set by the client's worker: a lost record
  would mean no limits, with nobody knowing.
- `--system-prompt-snapshot off`, by which other instructions would reach a running
  Claude Code: a client keeps what changes (the policy) out of the text.
- Reading or acting told by a function's name, or by a new key in every worker's
  registration.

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
- Part 6: `cargo test` (the v2 object's pass-through and limits, the relay's
  owner check, `attach` and states, a quiet relay failing, the close with a
  relay set, withdraw reasons by end and turn, the Needs-you kinds, derived
  risk, ids, revisions and the kept mark, filters, trees, rebuild and
  approval reconcile with a gone gate and a cut list, the schema goldens);
  `tests/ask_relay_engine.rs` on an iii 0.28 engine (`III_ENGINE_BIN_028`,
  or `iiii` on PATH): the provider's own relay is taken, a same-named worker
  of another namespace and a stranger are refused; on a throwaway engine, a
  fake harness worker opens a v2 card, relays `failed`, and `iii observe`
  sees `harness::on-ask-relay` and `harness::on-needs-you`.
- Part 9: `cargo test` in the four workers (each way of writing an `iii call`, a
  policy from another client, a steered and a queued message, a notification, an
  observer, a sub-agent, a restart with a card open, two answers at once, an
  older worker on either side; acp-client's `tests/limits.rs` against a fake
  Codex) and the run on the real agents that Part 9 tells of.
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
- ~~Part 2: does `harness::send` route a conversation of another harness to
  `<namespace>::start`, so the clients keep one API, or do the clients call
  the agent worker?~~ Closed by H13–H15: `harness::send` routes it to
  `<namespace>::harness::turn` and keeps the turn's record, so the clients
  keep one API.
- Part 2: another harness's model changes. The harness worker would observe
  each described worker's `<namespace>::harness::on-models-changed` and
  forward it; until then a client reads the list again when the picker opens.
