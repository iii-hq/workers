# iii's tools in every harness

Status: contract, draft 11. Built in the pull requests that follow it.

An agent that iii starts (Claude Code, Codex, any ACP agent) gets iii's
functions as MCP tools, tied to its chat. Its calls pass the same function
policy and the same approval gate as the calls of iii's own agent.

## Rules

1. **A key opens the tools below and nothing else.** A call that reaches a
   function directly through a listener never meets the approval gate: the gate
   observes the harness's pre-call hook. So no key grants a function by its id.
2. **The key itself never crosses the engine.** Whoever makes it sends only its
   SHA-256. Payloads are kept in traces.
3. **The chat comes from the key,** never from an argument, `III_SESSION_ID` or
   a worker's name.
4. **A digest is not a key.** Digests cross the engine, so knowing one opens
   nothing.
5. **No answer is no permission.** Unknown key, no running turn, harness or gate
   not answering: refused.

## The key

- `iii_chat_` and 64 lowercase hex characters (32 random bytes).
- Made by the worker that starts the agent. It gives the key to the agent and
  its digest to the harness.
- One per chat. Registering another replaces it, and the old one is refused at
  once. A registration names the turn its agent is started for, so that an agent
  slow to start can't replace the key of a later turn. A sub-agent's chat has a key of its own.
- It ends when it is replaced or revoked, when the chat is deleted, and when the
  chat moves to another harness.
- It only works while a turn of its chat runs. Between turns, a valid key gets
  `chat_key.no_turn`, which says so: a background job that outlives its turn
  should not look like a broken key.
- It proves which key was used, not who holds it. Agents that can read each
  other's files or processes can use each other's keys.

## Functions of the harness

All are internal and `observable: false`, and the harness records no input or
output of theirs in its own traces: `observable: false` alone does not keep the
SDK from copying both into a span. `digest` is the SHA-256 of the whole key, in
lowercase hex.

| Function | Input | Answer |
|---|---|---|
| `harness::chat-key::register` | `session_id`, `digest`, `turn_id` | `{ ok, gated }`. `turn_id` is the turn the agent is started for; one that is not the chat's running turn is refused (`chat_key.other_turn`). `gated` says that the approval gate is bound; see below. Only for the connection that registers `<namespace>::harness::turn` of that chat's harness, checked by the engine's caller id as in `harness::ask::relay` |
| `harness::chat-key::revoke` | `session_id` | `{ ok }`. The same caller |
| `harness::chat-key::check` | `digest` | `{ session_id, harness, turn_id }`, `turn_id` null between turns. An unknown, replaced or revoked digest is always the same `chat_key.refused` |
| `harness::tools::search` | proof, `query`, `limit?` | `{ functions, servers? }`: ids and descriptions this chat may call. An empty `query` answers no functions but `servers`, the names of the MCP servers in `mcp-client` that this chat may use, for the endpoint's instructions |
| `harness::tools::describe` | proof, `function_ids`, `namespace?` | their contracts |
| `harness::tools::call` | proof, `function_id`, `namespace?`, `arguments`, `description`, `call_id`, `wait_ms?` | see below |
| `harness::tools::result` | proof, `call_id`, `wait_ms?` | the same answer, for a call that was still waiting |

**`gated`** lets an adapter spare the person a second question: when it is true,
the agent's own permission prompt for these tools may be switched off. The
harness remembers it with the key, and refuses every call of such a key while no
gate is bound. A key registered without a gate says `gated: false`, and then the
agent goes on asking.

**The proof** is one of two. A call that has both is refused, and so is one that
has neither.

- **From a listener:** `caller.context` with `session_id` and `key`, which the
  engine fills in from the connection's own sign-in. `key` is the first 16 hex
  characters of the SHA-256 of the digest, taken as its 64 characters of text.
  The harness compares it with the chat's present key at every call, because a
  connection keeps its context for life and must not outlive a replaced key.
- **From `mcp-server`:** `key_digest` in the input. Accepted only from the
  connection that registered `mcp-server::chat::endpoint`, checked by the
  engine's caller id. A worker's name is not enough: on the engine's open port a
  worker chooses its own.

**A call** answers one of:

- `{ status: "done", content, is_error, details }`
- `{ status: "denied", reason }`
- `{ status: "waiting", call_id }`: a person has not decided yet, or the function
  is still running, after `wait_ms`. Ask `harness::tools::result`. Some clients
  give up on a tool after a minute, so a held call must not depend on one request.

A call that waited is checked against the chat's policy once more when it is
released: what was allowed when it was asked may be switched off by then.

`wait_ms` is 25 s by default and at most 50 s; give the call itself a longer time
limit. A refusal arrives as iii's error with the code above in its data, which a
worker's SDK may hand on inside the message: unwrap it.

The same `call_id` again never runs the function twice, and one that is reused
with other arguments is refused. A turn that ends or is
stopped withdraws its waiting calls.

**What a call may name**
- The gate gets the real function, its real input and the namespace it runs in,
  never `harness::tools::call`. A yes counts for that one `call_id`.
- `never` and `always_ask` hold in every mode, as for iii's own agent, because it
  is the same gate at the same place.
- `approval::*`, `harness::tools::*`, `harness::chat-key::*` and every function of
  the harness that is not opened by name are refused before the gate, in every
  namespace.
- `fp::pipe` and `fp::batch` are refused too. They call others with their own
  rights, and neither the policy nor the gate sees those inner calls. The agent
  calls each function itself.
- An observer of the chat gets no function, as its target or in a condition, that
  the agent may not call itself.
- Other functions that run code or start something, such as a workflow or a
  schedule, are judged by the gate as the one call they are.

**An unknown `call_id`,** another chat's and one that is forgotten get the same
answer in the same words: `tools.unknown_call`, "This chat made no call with this
call_id."

**A stop** closes the key at once, before the agent has ended. Waiting calls are
withdrawn, and background commands of the shell that were started through
`harness::tools::call` are ended. A function that is already running cannot be
called back: it goes on, and nobody gets its answer. The key works again with the
chat's next turn, also for a process that outlived the stop.

A held call shows the card the chat shows for iii's own agent, and
`approval::resolve` settles it through `harness::function::resolve` as today. A
sub-agent never gets more than its parent.
A chat that moves to another harness keeps its function policy: a switch never
gives it more than it had.

## The MCP endpoint

`mcp-server` serves chats on a loopback listener of its own, not through the
`http` worker, whose traces would hold the key. It is the only worker that sees
a key, and it records no payloads.

- `mcp-server::chat::endpoint {}` answers `{ url }`. Not registered, or an error:
  start the agent without the tools, as before.
- **The address stays the same over a restart,** because a running agent keeps the
  one it was started with. A port that is taken is an error in the log, not a
  reason to move silently.
- **It runs without `/mcp`.** `mcp-server` serves `/mcp` only behind `rbac-proxy`.
  The endpoint for chats grants nothing by itself, so it runs in either case.
- It turns iii's content blocks into MCP's. Images differ: iii says `mime`, MCP
  `mimeType`.
- The client sends `Authorization: Bearer <key>` on every request. Every request
  is checked again, so a revoked key stops at once.

## What a harness adapter does

1. Ask `mcp-server::chat::endpoint`.
2. Make a key, register its digest, and wait for the answer.
3. Give the agent the MCP server `iii-chat`, type `http`, with that URL and the
   `Authorization` header. Never on a command line: other users can read those.
   An agent that takes no HTTP servers starts without it. The name is not `iii`,
   because iii's own README tells people to add a server with that name, and then
   the agent would use theirs, without the chat's key.
4. Keep the key only in memory or in a file only its user can read. An agent that
   outlives the adapter keeps its key.
5. Revoke it when the agent's session ends for good. Not in
   `<namespace>::harness::release`: the harness holds the chat's lock while it
   waits for that answer, and ends the key itself when a chat moves or is
   deleted.

## The listener for a shell

Optional, for `iii call` and the SDKs in the agent's shell. It needs an engine
that passes `caller_context` on.

- `III_TOKEN` is the key and `III_URL` the listener. Both send it by themselves.
- The auth function answers `allowed_functions` with the four
  `harness::tools::*` ids, `allow_function_registration: false`, and
  `caller_context: { "session_id": "<chat>", "key": "<as above>" }`. No fixed
  `function_registration_prefix`: simultaneous `iii call` would collide. No
  middleware: the function would see the middleware as its caller.
- An auth function of one's own hashes the bearer and asks
  `harness::chat-key::check`. The prefix `iii_chat_` tells a chat's key from
  other keys.

### iii's own agent (built last, on top of the harness part)

iii's own agent has a shell too, in `ide`. An engine can have two of them: one
behind a wall for agents, in a namespace of its own, and one outside it for the
person.

**One setting decides,** `III_HARNESS_SHELL_NAMESPACE`: the namespace of the
`ide` that serves the chats of iii's own agent, sub-agents included. The harness
reads it at start from its environment, so no worker can change it while it runs.
Not set: everything is as today, and these chats get no key.

When it is set:

- **The harness fills the namespace in** for `shell::*` and `coder::*`, before the
  policy, the hooks and the approval gate see the call. They then judge the call
  that really runs.
- **A call that names another namespace is refused,** before the gate is asked.
  The function an observer calls follows the same two rules.
- **`fp::*` is refused.** It runs its steps outside the wall, with its own rights.
- **The harness writes the chat's id on `shell::exec`,** over anything the agent
  sent, as it already does on `shell::exec_bg`.
- **`ide` makes the key,** one per chat, at the chat's first command, and registers
  its digest. It gives the key to that command as `III_TOKEN` and keeps it in
  memory only. The key never crosses the engine.
- **A command gets an address of its own,** `ide`'s start option `--command-url`
  (`III_COMMAND_URL`), as `III_URL`. It is never the address of `ide`'s own
  connection, which may lead through a way that signs in as `ide`. Without the
  option `ide` makes no keys, so that a key is never sent to whatever engine a
  command happens to find.
- **`ide`'s own `III_TOKEN` never reaches a command,** whatever its settings say
  about the environment.
- **`register` takes the connection that registers `shell::exec` in exactly this
  namespace,** for chats of the harness `iii` only. The function's name alone is
  not enough.

The rules hold for every way a chat of iii's own agent makes a call,
`harness::tools::call` included. Other functions that start programs, such as
`compose::add`, stay a matter of the function policy.

**What this key is worth:** it keeps chats from being mixed up. It is no wall
between them. All their commands run in one box as one user, so a command of one
chat can read another chat's key. A held call made with it shows its card in that
other chat, and the person would decide it there. Only a box per chat ends that.

This is a wall only where the agent cannot reach the engine's open port. Without
that, an agent with a shell can go around it, and no text may claim otherwise.
