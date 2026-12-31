---
title: feature-planning
description: Turn a feature conversation into kanban tickets that stay the source of truth — interview first, write acceptance criteria as observable checks on the ticket, file them in milestones with a date, and edit the ticket in the same turn the plan changes.
type: how-to
---

# Planning a feature into tickets

## Open these first

- The `kanban-tickets` skill owns the write mechanics — actor, keys, columns, priorities, the comment loop. If it is not in your context: `directory::skills::get { "id": "kanban/tickets/kanban-tickets" }`.
- `kanban::config::info {}` — the live column ids, priorities and key prefix. Never assume a column id; read it.
- `kanban::board::get {}` — what is already planned, plus the board's projects, milestones and releases. A ticket you cannot see is a ticket you will duplicate.

The board is the authoritative record. The chat is a scratchpad that is thrown away when the session ends.

## The first move

`kanban::board::get {}` **before you say anything about the feature**. Then, for every ticket named, `kanban::ticket::get { "id": "KAN-7" }` — its description and comments are the context you are about to edit, and rewriting them from memory is how a decision somebody already made gets silently dropped.

## Interview before writing

Ask until you can answer all five in one sentence each. Those sentences become the ticket.

1. Who is this for, and what do they do today instead?
2. What changes for them when this ships — the observable difference?
3. What is explicitly NOT in this slice?
4. How will we know it works, in a way a person can check without reading the diff?
5. What must exist before this can start — other tickets, an API, a decision?

If the user says "just write the tickets", answer 1–4 yourself, mark each answer `Assumed:` in the description, and say the assumption out loud. Never ask a question you can answer by reading the board or the code.

## The ticket: a description and its criteria

Every description is this, headings verbatim, in this order. The acceptance criteria are not in it: they go in the ticket's `criteria`, where each is marked met by itself, with its proof.

```markdown
## Problem
<one paragraph: who is hurt today, and how>

## Outcome
<what is true after this ships, from the user's side>

## Out of scope
- <the thing a reasonable reader would assume is included, and is not>

## Notes
- Assumed: <anything you decided without confirmation>
```

```json
"criteria": [
  "<subject> <action> → <observable expected result>. Verify: <URL, command, or screen>.",
  "…"
]
```

The rules that make criteria usable:

- **One criterion per verifiable statement.** If it contains "and", it is probably two.
- **Name the actor and the observation.** "An operator sees the row in In review" beats "status updates correctly".
- **Every criterion carries a `Verify:`** — a URL, a command, a screen. A criterion nobody can check is a criterion that will pass on vibes.
- **Criteria describe behaviour, not implementation.** File paths, table names and module choices belong in `Notes` as constraints, never as criteria.
- **3–7 criteria.** More than that is two tickets.

## Split by outcome, not by layer

A ticket is a slice that can ship and be checked on its own.

- One ticket per observable outcome. "Add the search API and build the filter UI" is two outcomes, therefore two tickets.
- If two tickets must land together before either is checkable, they are one ticket.
- Ordering is the ticket's `after`, not a tenth criterion: `"after": ["KAN-4"]`, by key, at most 10. Its card then shows what it waits for. It only informs: nothing on the board stops the ticket from being started early.
- Infrastructure with no observable outcome is a `Notes` line inside the ticket that needs it — not a ticket.

## Milestones: the steps of a project, with a date

A project is planned in milestones, in order. A milestone's name says what is true when it is over ("Signed payloads", not "Phase 1"), and `target_at` is the day it is due. You create them, change them and put tickets in them; a person completes them.

```json
kanban::milestone::list { "project": "Webhooks v2" }
kanban::milestone::create { "project": "Webhooks v2", "name": "Signed payloads", "description": "Every delivery can be verified by who receives it.", "target_at": "2026-12-20" }
kanban::ticket::create { "title": "…", "description": "…", "criteria": ["…"], "project": "Webhooks v2", "milestones": ["Signed payloads"], "actor": "product-manager" }
```

- **Ask for the date.** It is the user's to give. Without one leave `target_at` out and say so: the project then has nothing to be late against.
- **A few per project, each worth a look.** Two to six. One that no person would check by itself is a parent ticket.
- **A ticket goes in the milestone it is needed for**, and may be in two. A ticket nobody needs for any stays in none; it doesn't move their dates.
- **A subtask counts only in the milestones it is in itself**: pass `milestones` on it, or `add_subtasks: true` on the parent's `kanban::ticket::update`.
- **When the date and the work disagree**, `kanban::overview::get { "project": "…" }` says when each lands at the pace of the last weeks. Tell the user and let them choose: fewer tickets in it, or another date. Never move the date by yourself.

## Group outcomes under a parent; file them under a project and release

When a feature is more than one outcome, keep one **feature ticket** (the Problem, the Outcome and the criteria that only hold once everything landed) and file each outcome as a **subtask** by creating it with `parent`:

```json
kanban::ticket::create {
  "title": "Filters survive a reload",
  "description": "<the template above>",
  "parent": "KAN-7",
  "project": "iii cloud",
  "release": "Phase 2",
  "actor": "product-manager"
}
```

- **One level.** The parent must be live and have no parent; a ticket that already has subtasks cannot become a subtask. Move an existing ticket under a feature with `kanban::ticket::update { "id": "KAN-9", "parent": "KAN-7" }` (`"parent": null` detaches).
- **A subtask is a full ticket.** It carries its own criteria, `Verify:` lines and `Out of scope`; the feature ticket's criteria cover only what no single subtask can show. Ordering between subtasks is `after`, on each one that waits.
- **Progress counts only the done column.** The parent's `progress` is `{ done, total }` over its live subtasks in `done_status`; a subtask in `in_review` is not done. The parent does not move when a subtask does, and a feature ticket moved to done with open subtasks is flagged in the console.
- **Nothing is inherited.** A subtask does not copy its parent's project or release; pass `project` and `release` on each one. Both take an id or a name.
- **Set them only if the user named them.** Read `kanban::project::list {}` and `kanban::release::list {}` and use what they return. A project or release that does not exist yet is the user's to create in the console (creating, shipping and converting them are not agent actions); ask, or leave the field empty and say so in the ticket's `Notes`.
- **A single-outcome ticket needs no parent.** Do not wrap one ticket in a feature ticket to look organised.

## The edit loop — the part that must not slip

A criterion that changes goes in `criteria` on the same call: the whole list, the untouched ones word for word, so they keep whether they are met. One with other words is a new one, not met.

The plan changes every few turns. Each change lands in the ticket **in the same turn it is agreed**:

```json
kanban::ticket::update {
  "id": "KAN-7",
  "description": "<the FULL new body>",
  "actor": "product-manager"
}
```

`description` **replaces** the body — read the ticket, edit it, write the whole thing back. Never a fragment.

Then report the change in prose — "criterion 3 now reads X, and I moved Y to out of scope" — and stop for confirmation. A plan the user has not seen written down is not agreed.

Creating a new one:

```json
kanban::ticket::create {
  "title": "Search filters persist across sessions",
  "description": "<the template above>",
  "criteria": ["A reload keeps the filters. Verify: /tickets?priority=high, reload", "…"],
  "status": "backlog",
  "priority": "medium",
  "labels": ["feature"],
  "actor": "product-manager"
}
```

`status` takes a configured column id (`backlog`, `todo`, `in_progress`, `in_review`, `done` by default — read them from `kanban::config::info`); `priority` is one of `low`, `medium`, `high`, `urgent`.

Assigning is a **separate decision**. Leave `assignee` null unless the user names who does the work; then use the profile id `kanban::agent::list {}` returned — `senior-software-engineer`, never the display name "Senior Software Engineer". A person can be named too: use their `id` from `kanban::member::list {}`.

## Traps

- **The plan lives in chat.** Symptom: the user comes back next session and the ticket still says what it said yesterday. Cause: you batched the update "for later". Fix: write it in the turn it is agreed, mid-conversation if need be.
- **You overwrote a description an engineer had started annotating.** Cause: `update` replaced a body that had grown comments. Fix: `kanban::ticket::get` first; if work is underway (a comment, a move to `in_progress`), post the change as a comment and get an answer before rewriting the body.
- **A ticket nobody can start.** Symptom: the engineer replies with three questions. Cause: criteria written as intentions, with no `Verify:` line, and nothing said about what comes first.
- **Two tickets that are really one.** Symptom: neither can be moved to `in_review` on its own.
- **Duplicate plan.** Symptom: two tickets with overlapping criteria. Cause: planning from memory instead of `kanban::board::get`.
- **You invented scope.** Symptom: the user reads the description and finds a feature they never asked for. Cause: filling a gap with a plausible product decision instead of asking. Fix: ask, or mark it `Assumed:`.

## Checklist

- [ ] `kanban::board::get {}` read this session before any planning.
- [ ] Every created or edited ticket read back with `kanban::ticket::get` and matches what you told the user.
- [ ] Every ticket has ≥3 acceptance criteria in `criteria` (not in the description), each with an observable result and a `Verify:` line.
- [ ] `Out of scope` is non-empty on every ticket.
- [ ] Every ticket that comes after another says so in `after`, and nowhere else.
- [ ] A multi-outcome feature has one feature ticket, and each outcome is a subtask created with `parent` (one level only).
- [ ] Each ticket of a project with milestones is in the one it is needed for, or in none on purpose; every milestone's date came from the user.
- [ ] `project` / `release` are set only to ids or names `kanban::project::list` / `kanban::release::list` returned, and passed on each subtask explicitly.
- [ ] `actor: "product-manager"` on every write; `assignee` only set to an id `kanban::agent::list` or `kanban::member::list` actually returned.
