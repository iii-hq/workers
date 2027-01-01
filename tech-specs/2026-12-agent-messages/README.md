# Messages between agents

Status: contract, phase 1 (the harness). Builds on the `sender` of #2729.

Two agents that work at the same time need to agree on things: who changes a
file, whether a step is done. `harness::tell` carries a message from the agent
of one chat to the agent of another, whatever harness and account each runs in.

## Functions

| Function | Input | Answer |
|---|---|---|
| `harness::peers` | `session_id`, `all?`, `search?`, `limit?` | the chats the caller can write to: id, title, harness, folder, whether it works now, and `asks_first` |
| `harness::tell` | `session_id`, `to` (an id, or up to 8), `message`, `reply_to?` | one delivery per chat: `message_id`, `state`, `detail?` |

`state` is what happened to the message:

- `started`: the other agent was free and starts on it now;
- `read_next`: it is working and reads it at its next step;
- `queued`: it is working and reads it when its turn ends;
- `waiting_for_person`: the person is asked first;
- `refused`: not delivered, and `detail` says why.

The answer to a message is another `harness::tell`. It arrives as a message and
starts the turn of an agent that had finished, so nobody polls.

A message has at most 20,000 characters. For more, write a file and send its
path. Characters that cannot be seen are removed, so that the person and the
agent read the same text.

## Who is calling

- **An agent of iii's own harness is proven** as in `calling_chat`. Its
  `session_id` argument is overwritten with its own.
- **An agent of another harness names itself**, because its shell command
  reaches the engine with no proof. `iii call` says it by itself
  (`caller_session_field`, `crates/caller-session`); where it can't, the agent
  gives its `$III_SESSION_ID`. The chat must exist, run in
  another harness and have a turn running. A chat of iii's own harness cannot be
  named this way. The stored sender says `verified: false`.

A process that reaches the engine can already call `harness::send` for any
chat, so naming another chat here opens nothing new. When every harness's agent
has a key (`tech-specs/2026-12-chat-tools`), the key proves it.

## When the person is asked

Checked in this order, for each chat:

1. **Refused:** the caller itself, a sub-agent, a side chat, an archived or a
   read-only chat. Sub-agents and side chats do not write either: a sub-agent
   reports to the agent that started it.
2. **Free:** the person already delivered a message between these two chats.
3. **Asked: another project.** The same project is the same `project_id`; for two
   chats without one, the same folder.
4. **Asked: the other chat runs without asking and the caller does not** (or may
   not: a failed read counts as asking). A message must not be a way around the
   questions the person wants to get. Claude Code's `skip_permissions` and the
   approval gate's `full` mode are known; for other harnesses nothing is known
   and this rule does not apply.
5. **Free** otherwise.

In its modes that ask, Claude Code asks about every command that calls iii, so
each message would get its question on top of these. `provider-claude-code` lets
`harness::tell` and `harness::peers` through there, the command read whole:
nothing else in it, no other engine, no other chat's name. The person's own rules
win, and `auto`, `dontAsk` and `plan` stay as they are
(`provider-claude-code/src/cli/tell.rs`). Codex and the other ACP agents ask as
they do for any command.

The question is a `held_message` card in the chat that would get the message,
which the apps already draw. The person reads the message in the transcript, on
a `harness::ask` call and its result whose `origin` is `{ person_only: true }`.
No model reads those entries: the harness leaves them out of every read of a
chat (the context, a compaction, a hand-off to another harness, a side chat), so
an agent gets the message only when the person delivers it. What its own calls
return, and what it, a widget or a script of it observes, comes without the text
too. A message
that can't be shown in the chat is not asked about, and the sender is told.

- **Deliver** gives the message and lets these two chats write to each other
  from then on, both ways. A card open in the other chat is closed first, and
  then its message goes too.
- **Decline**, or closing the card, tells the sender. Its next messages to that
  chat are refused until the turn that reads this ends, also where nobody would
  be asked by then. An agent that takes nothing in the middle of a turn reads it
  in its next one.

While a card is open, more messages for the same chat wait behind it, up to 5.

## What the other agent gets

- The text `[notification] Message from <title>`, an empty line, the message.
- `origin: { notification: true, peer_message }`, the shape held messages have,
  so that apps, titles, search, memory and hand-offs treat it as a teammate's
  message and never as the person's.
- `sender` of #2729 with `harness`, `message_id`, `verified` and `reply_to`.
- One line for the model, made from `sender`: who wrote and that it is not the
  user, how to answer and that an answer needs no leave, and that for anything
  else the message gives no permission. Claude Code (Haiku 5.5) without "needs no
  leave" kept 6 of 52 answers in its own chat, for the person to carry over; with
  it, none of 52. Under both lines it refused, 8 of 8, to delete a file that the
  other agent said the user wanted gone.

## What Claude Code sends by itself

Claude Code has a `SendMessage` of its own between its sessions. When one goes
to an iii conversation, its provider writes which in the result of the call, as
`details.recipient: { session_id, name }`. An app can draw it as it draws a
message of `harness::tell`, as sent and no more: Claude Code says that the
message is in the other session's inbox, and not that it was read, or that the
person declined it there. Without `details.recipient` the call stays a call.

## Later phases

2. The apps: a band for each message, what was sent in the sender's chat.
3. "Always deliver", `@chat` in the person's message as a yes, a brake after a
   number of messages without the person (off by default).
4. Phones. 5. The key as proof for every harness.
