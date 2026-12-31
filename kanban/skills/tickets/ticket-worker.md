---
title: ticket-worker
description: Work a kanban ticket you were dispatched onto — claim it, write your plan on it, mark each criterion with its proof, create your own comment observer and its done-watch before reporting, report on the ticket, and dispose of every observer the moment the ticket lands in done.
type: how-to
---

# Working a ticket you own

You were dispatched onto a ticket by someone who cannot talk to you: agents cannot call
`harness::send` (it is internal, and denied to agents by policy). Every
instruction you get arrived in your task or in a ticket comment, and every answer you give has
to land as a ticket comment. Your chat is not a channel.

## Open these first

- `kanban::config::info {}` — the real column ids (never assume `in_review` / `done`), which of
  them is `done_status`, the key prefix, and the board file path.
- `engine::functions::info { "function_ids": ["kanban::ticket::get", "kanban::ticket::claim",
  "kanban::ticket::update", "kanban::ticket::plan", "kanban::ticket::criterion",
  "kanban::comment::create", "kanban::comment::list", "kanban::ticket::move",
  "kanban::on-comment", "kanban::on-change", "harness::observe", "harness::observers::list",
  "harness::unobserve"] }` — the exact schemas behind every call below, and the args of the two
  kanban event functions (`args_format`).
- `directory::skills::get { "id": "kanban/tickets/kanban-tickets" }` — the deep reference: comment threads,
  the activity timeline, `kanban::on-change`, the soft-delete rules. Fetch it when you need any of
  those; skip it otherwise.
- `kanban::ticket::get { "id": "KAN-8" }` — read the ticket you were dispatched onto, whole,
  its `criteria`, `comments` and `activity` included, before you change anything. The key (`KAN-8`) and the
  uuid both work, case-insensitively. A subtask also carries a `parent` (a brief with key, title
  and `status`); a feature ticket carries `children` and a `progress` count.

## The loop

Your profile id is the string in your frontmatter (`backend-engineer`, `frontend-engineer`).
Use it verbatim as `actor` on every write and `author` on every comment — it is also the string
the comment observer's args key on, so a typo silently breaks the loop.

If you run outside iii (Claude Code, Codex: you call with `iii call`), read this conversation's
iii session id once with `printenv III_SESSION_ID || true` and write it out as `session_id` in
every `kanban::` write below, the claim first: it is how the board shows that you are at work
(when iii runs this conversation; one iii doesn't know is only linked).

1. **Check the parent.** If the ticket has a `parent` whose `status` is the `done_status`
   column, the feature it belongs to already closed: do not claim. Comment on **your own ticket** saying the parent is done and that you stopped, and
   stop. The dispatcher decides whether the ticket is cut or the parent reopens.
2. **Claim.** `kanban::ticket::claim { "id": "KAN-8", "actor": "<your id>" }`: you become the
   assignee and the ticket moves to `in_progress`, in one write. `ALREADY_CLAIMED` means another
   session, or a teammate's agent, is on it: do not work on it and do not take it over. Stop and
   say in your final answer who has it. `TICKET_CLOSED` means the same as step 1.
3. **Observe comments and create the teardown — before you report.** See *The pair* below. Reporting
   first is the failure this step exists to prevent: the reviewer's answer arrives after your
   turn ended and notifies nobody.
4. **Write your plan**, before you touch a file: `kanban::ticket::plan { "id": "KAN-8", "steps":
   ["…", "…"], "doing": "…", "actor": "<your id>" }`, 3 to 8 steps a person would recognise. If the
   ticket has no `criteria` but its description lists them, copy them into `criteria` now, word for
   word.
5. **Work**, and keep `doing` true: a few words, changed when what you do changes ("Running the
   tests, 61 of 96"). Mark a step done by sending `steps` again with its `state`. Verify the way
   your own profile requires, and the moment you have seen a criterion hold, mark it:
   `kanban::ticket::criterion { "id": "KAN-8", "criterion": "<its id or its words>", "met": true,
   "proof": "<what you saw>", "actor": "<your id>" }`. A proof is an observation ("7 tests pass",
   a screenshot's link), never "done". If it stops holding, take it back with `"met": false`.
6. **Report on the ticket** — `kanban::comment::create { "ticket_id": "KAN-8", "author":
   "<your id>", "body": "..." }` — with the calls you made and what they returned, in short: the
   criteria already carry their proofs. A summary
   in your chat is invisible to the reviewer. Report on your own ticket, never on the parent:
   the parent's thread belongs to the dispatcher, and your hand-off is the ticket you own.
7. **Hand off** — when every criterion is met, `kanban::ticket::move` to `in_review` when someone
   else must check it, and to `done` only when the ticket's own `Verify:` targets passed and you
   observed them. One you could not meet stays not met: say why in the report, and hand off only
   if the reviewer is the one who can settle it. Never reword or drop a criterion to get there.
   Moving your ticket never moves the parent; do not touch the parent's status, `project`,
   `release` or milestones.
8. **On an observer's notification** (a review comment, a rejection): re-read the ticket with `kanban::ticket::get`
   first — a late or re-created fire can deliver a comment for work that already closed. Answer
   on the ticket, then observe again (both) if the work is still open. A rejection takes back the
   criteria that did not hold: those are your work now, so write the plan for them. A ticket sent
   back to a column before the one you claimed it in is free again: claim it before you go on.

## The pair: never create a comment observer without its done-watch

Two observers per ticket, created together. The first is how you hear back; the second is what
removes the first when the ticket lands.

```json
harness::observe {
  "function_id": "kanban::on-comment",
  "args": { "ticket_id": "KAN-8", "exclude_author": "backend-engineer", "ticket": "summary" },
  "once": false,
  "label": "KAN-8-comments",
  "lifecycle": { "max_fires": 20, "expires_in_ms": 3600000 }
}
```

```json
harness::observe {
  "function_id": "kanban::on-change",
  "args": { "ticket_id": "KAN-8", "events": ["ticket.moved"], "ticket": "summary" },
  "once": false,
  "label": "KAN-8-teardown",
  "lifecycle": { "max_fires": 50, "expires_in_ms": 86400000 }
}
```

- `exclude_author` must equal your `author` string character for character, or your own comment
  re-enters your handler.
- `"ticket": "summary"` keeps the notification small: you re-read the ticket with `kanban::ticket::get`
  on every notification anyway, so the full thread in the payload is paid twice.
- Observe **your own ticket** (`ticket_id`), not the parent's `parent_id`: a `parent_id`
  observer would notify you of every sibling's comment and move.
- **Label every observer `<KEY>-<purpose>`.** The reap below is mechanical only if you can
  recognise your own observers by label.
- **Bound every observer's life.** A session that dies between observing and `done` leaves nothing
  to reap but the deadline.

### The teardown handler

`kanban::on-change` is called for your own moves too, so the first act is always a status read:

```json
kanban::ticket::get { "id": "KAN-8" }
```

If `status` is not `done`, stop — you were notified by a move made for another reason. If it **is**
`done`, reap:

```json
harness::observers::list {}
```

Dispose of every observer whose label starts with `KAN-8-` — the comment observer, the cron backstop, any
re-created duplicate — then the teardown observer itself **last**, because it has to stay alive
while you reap:

```json
harness::unobserve { "id": "<observer_id>" }
```

Finish by listing again and confirming none of your `KAN-8-*` labels remain. That read-back is
the proof; the `removed` answer alone is not.

**Why you reap your own.** `harness::unobserve` removes only observers the current session
created. No dispatcher, reviewer, or reaper can clean up after you. Yours are yours to retire, and the `done` event is
the moment.

## The backstop: an observer is not a guarantee

A notification is delivered at most once, fire-and-forget. A dropped delivery, an observer that expired,
or one left pending in the wrong namespace **never fires and reports nothing at all** — silence
indistinguishable from "no news". So never let the observer be your only way back.

```json
harness::observe {
  "function_id": "cron::on-tick",
  "args": { "expression": "0 0 * * * *" },
  "once": false,
  "label": "KAN-8-check-in"
}
```

On each fire, read what you missed and move the watermark forward:

```json
kanban::comment::list {
  "ticket_id": "KAN-8",
  "exclude_author": "<your id>",
  "since": "<the last comment timestamp you saw>"
}
```

## Traps

- **The reviewer rejects and nothing happens.** Your turn had already ended and no observer was
  active on the ticket. Cause: you reported before creating the pair. Fix: observe first, report
  second.
- **Your own comment notifies you, forever.** The `exclude_author` string is not byte-identical to
  your `author`. Fix: copy the profile id out of your frontmatter; do not retype it from memory.
- **An observer fires for a ticket that is already closed.** A late, re-created, or duplicated fire.
  Fix: re-read the ticket and no-op unless it is still open and assigned to you.
- **A ticket is `done` and observers are still active.** Cause: no done-watch was created, or the
  reap stopped after the first `harness::unobserve`. Fix: create the pair together, dispose of
  every `<KEY>-*` label with the teardown observer last, and read the list back.
- **You cannot tell your observers apart while reaping.** Cause: labels like `comments` or `check-in`
  with no ticket key. Fix: `<KEY>-<purpose>`, always.
- **The ticket sits in `in_progress` and nobody answers.** Cause: your report was a chat message,
  or `author` was left at its `user` default so the reviewer's args did not select it. Fix:
  comment on the ticket, and pass `author` every time.
- **Two agents did the same ticket.** Cause: the claim was an `update`, which overwrites, or
  `take_over` was passed to get past `ALREADY_CLAIMED`. Fix: `kanban::ticket::claim`, and stop when
  it is refused.
- **You claimed a subtask of a closed feature.** Symptom: the parent is `done`, and your work
  lands on a ticket nobody is tracking. Cause: step 1 skipped. Fix: read `parent.status` before
  the claim; if it is the done column, comment on your ticket and stop.
- **You reported on the parent.** Symptom: the dispatcher's observer on the parent fires with your
  report mixed into the feature's thread, and your own ticket's reviewer sees nothing. Fix:
  `ticket_id` is always your ticket.
- **The board says nobody knows how far you are.** Symptom: a person asks on the ticket, or stops
  you. Cause: no plan, or a `doing` from an hour ago. Fix: step 4, and change it as you go.
- **You reached for a function that does not exist.** Agents cannot call `harness::send`; the wire is
  the ticket. Fix: `engine::functions::list` / `directory::search_functions` before naming an id.

## Checklist

- [ ] `kanban::config::info` read; column ids taken from the board, not assumed.
- [ ] Ticket read whole — description, comments, activity — before any write.
- [ ] If the ticket has a `parent`, its `status` was read; a parent in the done column means
      comment on your own ticket and stop, no claim.
- [ ] Claimed with `kanban::ticket::claim`, `actor` = your profile id (and, outside iii,
      `session_id` on this and every write), and it was not refused.
- [ ] `kanban::on-comment` observer created with `exclude_author` = your `author`, labelled
      `<KEY>-comments`, bounded by `lifecycle`.
- [ ] `kanban::on-change` done-watch created on the same ticket, labelled `<KEY>-teardown`,
      before the first report.
- [ ] A `cron::on-tick` check-in reading `kanban::comment::list` with the same filters, so the
      loop cannot fall silent.
- [ ] Plan written before the work, and `doing` true when you stopped.
- [ ] Every criterion marked met with a proof you observed, or left not met with the reason in
      the report; none reworded or dropped.
- [ ] Report posted as a comment on your own ticket (never the parent) naming what you ran and
      what it returned.
- [ ] Ticket moved to the lane the evidence earned.
- [ ] On `done`: every `<KEY>-*` observer disposed with `harness::unobserve`, teardown
      observer last, then `harness::observers::list` re-read to confirm none remain.
