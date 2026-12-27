# kanban

A file-backed kanban board for an iii project. Tickets, threaded comments,
an activity timeline, agent assignment, subtasks, releases and projects live
in one `board.json` on your machine, and a [team](#team-board) can share a
second board next to it; every mutation is a `kanban::*` function, and three
event functions (`kanban::on-change`, `kanban::on-comment`,
`kanban::on-notice`) let agents and pages observe what happens to a ticket
instead of polling. The worker injects a board page, a ticket screen
and the Releases and Projects pages into the console, and ships five agent
profiles — Product Manager, Tech Lead, Backend Engineer, Frontend Engineer,
iii ADE Worker Designer — that plan, dispatch, build and review work as
tickets on this board.

## Table of contents

- [Install](#install)
- [Quickstart](#quickstart)
- [Configuration](#configuration)
- [Team board](#team-board)
- [Claims, edits and the inbox](#claims-edits-and-the-inbox)
- [Backups](#backups)
- [Subtasks, releases and projects](#subtasks-releases-and-projects)
- [Questions and decisions](#questions-and-decisions)
- [Board dispatch](#board-dispatch)
- [Event functions](#event-functions)
- [Console pages](#console-pages)
- [Native app](#native-app)
- [Chat mentions](#chat-mentions)
- [Agent profiles](#agent-profiles)
- [Skills](#skills)
- [Development](#development)

## Install

```bash
iii call compose::add worker=kanban
```

`iii call compose::add` declares the worker in `worker-compose.yaml` and
starts it as part of the Compose project. The `configuration` worker (built
into the engine) stores the board settings; `iii-directory` is optional and
supplies the agent profiles the board can assign to.

## Quickstart

Create a ticket, claim it, comment, and hand it off. Every ticket has an
internal uuid and a human key (`KAN-1`); both work everywhere a ticket is
addressed, case-insensitively.

```bash
iii call kanban::ticket::create title="Search filters persist" priority=high
iii call kanban::ticket::update id=KAN-1 assignee=backend-engineer status=in_progress actor=backend-engineer
iii call kanban::comment::create ticket_id=KAN-1 body="Pushed the fix; ready for review." author=backend-engineer
iii call kanban::ticket::move id=KAN-1 status=in_review actor=backend-engineer
iii call kanban::ticket::get id=kan-1
```

Break a ticket into subtasks with `parent` (a key or uuid); the new ticket is
`KAN-2`, and `KAN-1` now reports `children` and a `progress` count:

```bash
iii call kanban::ticket::create parent=KAN-1 title="Persist filters in the URL" actor=backend-engineer
iii call kanban::ticket::get id=KAN-1
```

From a worker, the same calls go through the SDK:

```rust
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let ticket = iii
        .call(CallRequest {
            function_id: "kanban::ticket::create".into(),
            payload: json!({ "title": "Search filters persist", "priority": "high" }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await?;
    println!("{}", ticket["key"]); // KAN-1

    let board = iii
        .call(CallRequest {
            function_id: "kanban::board::get".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await?;
    println!("{}", board["columns"]);
    Ok(())
}
```

`kanban::ticket::get` returns the ticket with its `comments` and `activity`
inline; `kanban::board::get` returns every configured column with its ticket
summaries (no description or thread). Both list reads take `updated_since`
and `compact`, and the board takes `statuses` and a per-column `limit`, so an
agent reads the active lanes in one small call and the `done` column only for
what changed. `offset` pages a long column (per column on the board), and the
board's columns and the list carry `total`, the matches before `offset` and
`limit`. A board read also says `as_of`, the newest write it holds: a client
that keeps the board live replays the events stamped after it:

```bash
iii call kanban::board::get --json '{"statuses":["todo","in_progress","in_review"],"compact":true}'
iii call kanban::ticket::list --json '{"status":"done","updated_since":"2026-09-10T00:00:00.000Z","compact":true}'
iii call kanban::ticket::list --json '{"status":"done","offset":100,"limit":100}'
```

The writes (`kanban::ticket::create`, `kanban::ticket::update`,
`kanban::ticket::move`, `kanban::comment::create`) return the whole ticket,
comments and activity included. An agent that writes in a loop passes
`"compact": true` to get back only the compact row instead:

```bash
iii call kanban::ticket::move --json '{"id":"KAN-1","status":"in_review","actor":"backend-engineer","compact":true}'
```

`kanban::ticket::links` returns the tickets a ticket mentions and the
tickets that mention it, found by key (`KAN-12`) in titles, descriptions and
comments.

`kanban::ticket::lookup` confirms many keys in one call, as a chat does for
every `KAN-n` in a reply: up to 100 keys, any case, answer the tickets that
exist (canonical key, id, title, `status` and its column's `status_label`,
priority, assignee, `created_at`) in the order first asked, each once, and
the keys that name none in `missing`, exactly as asked (a blank one too). A
ticket's id is accepted as a key. A deleted
ticket is `missing` unless `include_deleted`, which answers it with
`deleted_at`. More than 100 keys is `invalid_request`:

```bash
iii call kanban::ticket::lookup --json '{"keys":["kan-1","KAN-2","KAN-9"]}'
```

```json
{"tickets": [
  {"key": "KAN-1", "id": "…", "title": "Warehouse retry policy", "status": "backlog",
   "status_label": "Backlog", "priority": "high", "created_at": "2026-12-08T10:00:00.000Z"},
  {"key": "KAN-2", "id": "…", "title": "deliverWithRetry respects retryable()", "status": "in_progress",
   "status_label": "In progress", "priority": "medium", "assignee": "backend-engineer",
   "created_at": "2026-12-08T10:00:00.000Z"}
 ],
 "missing": ["KAN-9"]}
```

`kanban::activity::list` takes optional `ticket_id`, `types`, `since` and
`limit`. With a ticket it returns that ticket's history oldest first. Without
`ticket_id` it returns activity across the whole board newest first, which is
the catch-up feed for the control plane.

Every change also records **which agent session made it**. The harness runs
each agent turn with `iii.session.id` (and the turn id, `iii.message.id`) in
the call's baggage; the activity entry a write appends carries them as
`session_id` and `turn_id`. A change made outside an agent turn — a person on
the console board, cron, a workflow — carries neither.
`kanban::sessions::links` turns that into one row per ticket and session
(first and latest change, how many, the latest kind, actor and turn),
filtered by `project_id` (id or name; `""` = no project), `ticket_id`,
`session_id`, or `session_ids` (up to 50 sessions at once, such as a
conversation and its subagents; each row names its `session_id`). The
console's Tree view uses it to put every session that worked a ticket under
that ticket, whatever the session is called:

```bash
iii call kanban::sessions::links project_id="Usage-based billing"
iii call kanban::sessions::links ticket_id=KAN-45
iii call kanban::sessions::links --json '{"session_ids":["chat-7f3a","chat-7f3a-sub-1"]}'
```

 Pass `actor` on writes and `author` on comments: the timeline
reads honestly, and the comment filters key on exactly that string. Deleting
a ticket (`kanban::ticket::delete`) is a soft delete — the row stays in the
board file with `deleted_at` set and `kanban::ticket::restore` undoes it —
and it is reserved for a person on the console's ticket screen; agents move
a finished ticket to `in_review` or `done` instead. Calls that change nothing
(deleting a deleted ticket, restoring a live one, moving a ticket to where it
already is, an update with no effect) record no activity and call no event function;
a deleted ticket cannot be moved (nor have its status changed by an update;
its other fields can still be edited). To change labels without overwriting a
concurrent edit, `kanban::ticket::update` takes `add_labels` and
`remove_labels` besides the whole-set `labels`.

The full function list is in
[`skills/SKILL.md`](skills/SKILL.md); request and response schemas come from
`engine::functions::info`.

## Configuration

Settings live in the `configuration` worker under the id `kanban` and are
edited from the console's Kanban settings form (columns, priorities, prefix,
paths) or by writing the YAML file the configuration worker persists. The
worker hot-reloads on `configuration:updated`; no restart is needed.

```yaml
data_path: data/kanban        # folder holding board.json; relative to III_COMPOSE_DIR (or the process cwd)
id_prefix: KAN                # human keys become KAN-1, KAN-2, …  (^[A-Z][A-Z0-9]*$)
default_status: backlog       # column a new ticket lands in when none is given
done_status: done             # the column that counts as done: progress, release status, ship; default = the last column that is not canceled
canceled_status: canceled     # the column that counts as canceled: out of progress and release totals; null = none
columns:                      # left to right; `id` is what tickets store, `label` is what the board shows
  - { id: backlog, label: Backlog }
  - { id: todo, label: To do }
  - { id: in_progress, label: In progress }
  - { id: in_review, label: In review }
  - { id: done, label: Done }
  - { id: canceled, label: Canceled }
priorities: [low, medium, high, urgent]   # offered on a ticket, lowest first; the first one is the default
agents_path: agents           # fallback folder of <id>.md agent profiles when iii-directory is not installed
backups: 14                   # daily copies of the board to keep; 0 = none
# backup_path: …              # their folder; default: backups/ next to board.json
team: false                   # the team may use this board: see Team board
# remote: { server: … }       # the team's board, next to this one: see Team board
```

A stored value is repaired rather than refused: an unknown `default_status`
falls to the first column, an unknown `done_status` falls to the last column
that is not the canceled one, an unknown `canceled_status` (or one equal to
`done_status`) means none,
an invalid prefix falls back to `KAN`, duplicate column ids collapse, and an
empty list falls back to the default. Pass
`--config <file>.yaml` to seed the entry on first boot only; afterwards the
configuration worker is the source of truth. `kanban::config::info` prints
the resolved absolute paths, `done_status` and `canceled_status`;
`kanban::board::get` returns both too. The settings form picks them as the
**Done column** and the **Canceled column** (None for no canceled column).

A ticket in the canceled column is canceled: it stays on the board and in its
column count, but leaves `progress`, project and release totals, and shipping
never treats it as open. New boards get the Canceled column; a stored board
without one keeps its columns (add it in the settings form), and a stored board
that already has a `canceled` column picks it up.

A ticket also carries `pills`: small icon-and-text badges another worker pins
on it (`[{ "icon": "calendar", "text": "Fri 17:00" }]`, `icon` a lucide icon
name), set whole on `ticket::create` and `ticket::update` and drawn on the card
and the ticket page.

`board.json` is now version 3. The first write that upgrades an older file
keeps the original beside it as `board.v<N>.json`; upgrading version 2 creates
`board.v2.json`. A version 2 worker refuses a version 3 file, so it cannot
silently drop question, answer or repository fields.

## Team board

Your board is a file on your machine, and nobody else sees it. A team works on
another one: the board of a machine that everybody reaches. The pages show both,
one at a time, with a switch in the header, and each keeps its own columns,
projects and ticket keys.

```
your machine                                        the server
board.json ◀─ kanban ─ wss:// ─▶ rbac-proxy ─▶ kanban ─▶ board.json
pages, agents ─▲                                    ▲─ its own pages and agents
```

Who is on the team is kept by the
[`identity`](https://github.com/iii-hq/workers/tree/main/identity) worker, on
every machine: `iii call compose::add worker=identity`. One invite lets a person
into everything the team shares on that engine, such as its chat, and removing
them closes all of it. Without that worker only the team is missing.

### Join a team

Somebody on the team sends you an invite, `wss://team.example.com#…`. In the
console or the iii app, open Kanban, choose **Team…** in its menu and paste it.
Or:

```bash
iii call kanban::team::join invite='wss://team.example.com#…'
```

Where an `identity-<provider>` worker vouches for the accounts of the team, the
address alone is enough. Your own board stays as it is. **Close board** (`kanban::team::leave`) takes the
team's off this machine and keeps you on the team, so `kanban::team::join
server=team.example.com` opens it again with no invite.

### Share a board

On a machine that stays on, open **Team…** and fill in **Share the board of
this machine**: what the others call you, and the address they reach this engine
at. Or:

```bash
iii call kanban::team::setup name=clara url=wss://team.example.com
iii call kanban::member::invite name=ana        # admin=true: may invite and remove others
```

Give a new person a name of their own. An invite with the name of somebody on the
team lets its reader in as them, on one more machine; the answer then has
`existing: true`.

Everybody on the team sees and edits every ticket of that board. To keep your
own tickets to yourself, share the board of a server and join it from your
machine.

Never expose the engine itself. Put an
[`rbac-proxy`](https://github.com/iii-hq/workers/tree/main/rbac-proxy) in front
of it, behind TLS; its whole configuration for this is

```yaml
rbac:
  auth_function_id: identity::authenticate
```

A member's machine then reaches two functions, `kanban::team::hello` and
`kanban::team::call`, which run the board functions for it and nothing else. Its
token is checked when it connects and its membership on every call, so
`kanban::member::remove who=ana` works at once.

Every kanban starts numbering at `KAN-1`, and a key has to say which board it is
on. Sharing a board renames its tickets to `TEAM-…` (or `prefix=…`), and
`kanban::board::rekey` renames your own if both use one prefix. An old key still
finds its ticket.

### Who is who

- **You** are `user` on both boards. Your team reads your name, and reads
  theirs in yours: the server translates `actor`, `author`, `assignee`, `lead`
  and the other fields that hold a name.
- **Your agents** keep their profile id, and the team board adds whose they are
  (`owner`, `assignee_owner`): "Tech Lead · Ana". Two people can both have one.
- **Nobody writes as somebody else.** A write that carries a teammate's name is
  refused with `NOT_YOU`.
- **Assign to people**, not only to agents. **Assigned to me** in the board's
  tabs lists yours.

An agent cannot share a board, join or close one, invite, remove, move work to
the team, re-key, copy or restore a board, or mark the inbox read: kanban
refuses that in an agent's turn with `PERSON_ONLY`, whatever its chat allows. A
command the agent runs in a shell carries no such mark, so an agent with a shell
is not stopped by it.

### Which board a call is about

| Call | Board |
|---|---|
| Names a ticket, project or release | Where that is. `TEAM-7` goes to the server |
| Names none | Yours |
| `board: "team"` or `board: "local"` | That one |
| `project::list`, `release::list`, `sessions::links`, `inbox::list`, `ticket::lookup` with no `board` | Both; what is the team's carries `board: "team"` |

So an agent files its work on your board, and works on a team ticket it was
given with the calls it knows. A ticket is on the same board as its parent,
project and release (`DIFFERENT_BOARDS`).

**Moving work to the team.** **Move to the team board…** on a project or a
ticket (`kanban::team::share { project | tickets, dry_run? }`) takes the tickets
with their subtasks, comments and history. They get a team key, texts that cite
them are rewritten, and the old keys lead there. It does not go the other way.

### When the server is away

Calls on the team board fail with `TEAM_BOARD_UNAVAILABLE`, the pages keep what
they show and say why, and your own board works on. Nothing is queued. A write
that timed out may have been saved: read the ticket before you repeat it.
`kanban::config::info` has the connection as `remote: { server, host, user,
admin, connected, error, code }`, `null` without a team board.

| Code | Means |
|---|---|
| `NO_IDENTITY_WORKER` | Add the `identity` worker on this engine |
| `NO_TEAM_BOARD` | This machine opened none |
| `BOARD_NOT_SHARED` | You are on the team; its board is not open yet |
| `NOT_A_MEMBER` | You were removed. A new invite brings you back |
| `NOT_ALLOWED` | Only an admin may, or it is not a function of the team board |
| `PERSON_ONLY` | An agent asked for what only a person does |
| `KEY_PREFIX_TAKEN` | Both boards number alike: `kanban::board::rekey` |

Two versions that do not speak the same contract say so instead of connecting.

### What stays on each machine

The agent profiles, the harness, backups and [board dispatch](#board-dispatch).
An agent's question shows on the team's card, and only the machine it runs on
can answer it (`ASKED_ELSEWHERE` names it). The server's dispatch rules start
its own agents: for a member's moves and for agents a member assigned, name the
member in the rule's `actors`, e.g. `actors: [user, ana]`.

## Claims, edits and the inbox

**Taking a ticket.** `kanban::ticket::claim { id, actor }` makes you its
assignee and moves it to In progress in one write, so of two agents that ask at
once one gets it. The other is refused with `ALREADY_CLAIMED`, which says who
has it, since when and in which session; `take_over: true` takes it when that
work has stopped. `TICKET_CLOSED`: it is done, canceled or deleted. A claim ends
when the ticket is closed, goes back a column or gets another assignee.

**Editing a text.** Pass `if_unchanged_since`, the `updated_at` you read, to
`kanban::ticket::update`. When somebody changed one of the same fields after
that, the call is refused with `EDIT_CONFLICT` and writes nothing. The ticket
page then shows both texts and asks which one stays.

**The inbox.** What waits for you on either board: a ticket assigned to you, a
question, an `@name`, a reply in your thread, a comment on your ticket. It is
the bell in the console, which can also notify you through the browser, and the
Inbox of the iii app. `kanban::inbox::list` and `kanban::inbox::read` are its
functions, and `kanban::on-notice` is called for each new notice, for a worker
that passes them on.

## Backups

The worker copies `board.json` once a day before the first write and keeps 14
copies in `backups/` (`backups`, `backup_path`). The settings form lists them,
makes one now and restores one; what a restore replaces is kept as a copy too.
The functions are `kanban::backup::list`, `kanban::backup::create` and
`kanban::backup::restore`. They are about the board of the machine they run on:
the team's is copied on its server.

## Subtasks, releases and projects

A ticket has at most one parent, one project and one release. The three are
independent: nothing is inherited, and progress counts only the `done_status`
column (In review is not done) over the tickets that are not canceled. `kanban::ticket::create` and
`kanban::ticket::update` take `parent` (a key or uuid), `project` and `release`
(an id or a name); a string sets, `null` clears, and leaving the field out
changes nothing. The ticket a write or `kanban::ticket::get` returns carries
its `parent`, its live `children` and `progress: { done, total }`; board and
list rows carry `parent_id`, `project_id` and `release_id`.

```bash
iii call kanban::ticket::update id=KAN-2 parent=KAN-1 release="Phase 2" project="iii cloud"
iii call kanban::ticket::update --json '{"id":"KAN-2","parent":null}'
iii call kanban::ticket::list --json '{"release_id":"","compact":true}'
```

**Subtasks.** A subtask is a ticket with a `parent`, and the hierarchy is one
level deep: the parent must exist, be live and have no parent of its own, a
ticket cannot be its own parent, and a ticket with live children cannot get
one. A child's status changes never touch the parent. `progress` is the
children in `done_status` over the live children that are not canceled
(deleted ones are not counted either), so a parent moved to Done with open children shows a warning in the
console. Deleting a parent leaves its children; each then shows the parent as
deleted. A deleted ticket can't become a subtask (restore it first), and
restoring a subtask whose parent is gone, deleted or now a subtask itself
detaches it, with an activity line on both. Attaching or detaching writes an activity line on both tickets and
calls `kanban::on-change` for both. Creating a ticket with a `parent` does not copy
the parent's project or release; the console prefills them when you add a
subtask from the parent, and you can change them.

**Projects.** A project has a name, description, optional lead (an agent
profile or `user`), color and `repos: ["owner/name"]`. Repositories are
optional and `kanban::project::update` accepts `null` to clear them. The project is
`active` or `archived`; an archived
project refuses new references but keeps its tickets, and `restore` brings it
back. `kanban::project::list` returns each project with `total`, `done`,
`open_questions` and a count per column.

**Releases.** A release has a name, description and one optional target date
(`YYYY-MM-DD`). Its status is derived, never set: `released` once `released_at`
is set, `active` when some live ticket in it is outside the first column,
`planned` otherwise. The board sorts releases by target date (undated last),
then by name with numbers in order (Phase 2 before Phase 10). A release does
not belong to a project; `kanban::release::list` breaks each one down by
project instead. The release and each project breakdown include
`open_questions`. Shipping closes the release: when tickets are not done,
`kanban::release::ship` fails with "N tickets are not done; choose where they go
(move_open_to)" until you pass `move_open_to`, either another release (which
must exist, differ from this one and not be released) or `null` to take them out
of any release. The response lists the `moved` tickets. A released release
still accepts tickets; a ticket in it that is not done counts as `reopened`.
`reopen` clears `released_at` (moved tickets stay where they went). A release
can be deleted only when no ticket, live or deleted, references it.

```bash
iii call kanban::release::create name="Phase 2" target_at=2026-10-30
iii call kanban::release::ship --json '{"id":"Phase 2","move_open_to":"Phase 3"}'
```

Names are unique per kind, ignoring case and surrounding spaces, and every
function that takes a project or release accepts its id or its name.

**Create from a label.** `kanban::label::convert` turns the tickets carrying a
label (case-insensitive) into a project or a release, either a new one (`name`)
or an existing one (`id`, or a `name` that already exists, which adds to it).
It reports the tickets by key in four buckets: `added`, `already_here`,
`in_other` (in another entity of the same kind; kept unless `replace` is set)
and `deleted` (skipped). `dry_run` computes the buckets without writing
anything. `remove_label` drops the label from the tickets that end up in the
entity, and for a release `mark_released_if_done` sets `released_at` when every
live ticket in it is done. Each changed ticket gets an activity line and a
`ticket.updated` event, and running it twice adds nothing.

```bash
iii call kanban::label::convert --json '{"label":"phase-2","into":"release","name":"Phase 2","dry_run":true}'
```

| Function | What it does | Agents |
|---|---|---|
| `kanban::project::list` | Projects with status, totals, `open_questions`, repositories and column counts; `include_archived` adds archived ones. | allowed |
| `kanban::release::list` | Releases with derived status, totals, `open_questions`, `reopened` and the per-project breakdown. | allowed |
| `kanban::project::create` | Create a project. | denied, except a create whose `lead` is `deepwork` or `workflow` (the deepwork and workflow kits file each run under its own project) |
| `kanban::project::update` / `archive` / `restore` | Manage a project. | denied |
| `kanban::release::create` / `update` / `ship` / `reopen` / `delete` | Manage a release. | denied |
| `kanban::label::convert` | Put the tickets with a label into a project or release. | denied |
| `kanban::question::list` | Read mirrored questions and recorded choices. | allowed |
| `kanban::question::record` | Record a material choice the calling agent made alone. | allowed |
| `kanban::question::answer` | Forward a person's answer to the harness. | denied |

`kanban::ticket::list` and `kanban::board::get` also filter by `parent_id`,
`project_id` and `release_id` (an empty string means none), and the board
returns `projects` and `releases` next to its columns. Agents read projects and
releases and can set `parent`, `project` and `release` on tickets; planning
them is a human's call in the console, which `iii-permissions.yaml` enforces
(the one exception: a deepwork or workflow run creates its own project).

## Questions and decisions

The harness owns live question state. Kanban observes `harness::on-ask` and
`harness::on-ask-settled` and mirrors a linked ask into append-only comments.
The root comment carries `question: { session_id, question_id, questions,
about, asked_at }`, with `asked_at` as Unix epoch milliseconds. Its answer
reply carries `answer: { answer_text, by, outcome }`. A withdrawal has no human
answer in the harness: its text says "Withdrawn by the asker." and `by` is
`null` when attribution is absent. Outcomes are `answered`,
`dismissed`, `withdrawn`, `expired_default` and `not_delivered`. The question
body begins with `⛔ Needs you` and includes its options as plain text for
agents and older clients. The mirror writes no question pill; ticket, project
and release views derive `open_questions` from questions without an answer
reply.

`kanban::question::answer { ticket_id, comment_id, answers | dismissed,
user }` validates that the comment is the ticket's mirrored question, then
forwards it to `harness::ask::answer` with
`by: { channel: "kanban", user }`. `answers` is the harness's structured list:
each item has `header` and the appropriate `choice`, `choices`, `other` or
`skipped` field. This is a person-only action; harness delivery and settlement
remain authoritative.

`kanban::question::list { state?, project?, release?, limit?, cursor? }`
returns `{ questions: [{ comment, state, answer }], count, cursor }`, newest
first. Stored states are `open`, the five outcome names above, and `recorded`.
The UI merges this decision log with `harness::ask::list`; transient harness
states such as `answering` and `expired` win while the ask is live.

Ask from a root session with `harness::ask`, including `about.ticket`,
`about.why` and the recommended option when the work is on a card. A sub-agent
reports its question as blocked to its parent, which asks the person. Keep
working where the answer is not needed, and withdraw an obsolete question with
`harness::ask::withdraw`. A run-health problem that prevents progress calls for
a `run_health` question with an expiry default instead of ending blocked.

An agent records a material choice it made without asking with
`kanban::question::record { ticket_id, questions, answer_text, recorded_by,
session_id?, about? }`. It appends the question and answer together and marks
the row `recorded`; it does not answer a harness ask. Use your profile id as
`recorded_by`. A pull request for a card names the card key in its title or
branch so the control plane can link it.

Question mirror and record writes emit the existing `kanban::on-comment` and
`kanban::on-change` events in comment order. There are no separate public kanban
question events; the two internal observer sinks are
`kanban::question::on-ask` and `kanban::question::on-ask-settled`.
Observers stay pending while the harness is absent. After configuration loads,
boot reconciliation pages through `harness::ask::list`, retrying every five
seconds until the full replay succeeds. Question and answer comment timestamps
retain `asked_at` and `settled_at`; ticket/activity timestamps mark the mirror
write.

## Board dispatch

Off by default. With `dispatch` rules in the configuration, moving a card to
To do starts the agent it is assigned to, with no chat: the kanban worker calls
`harness::send` itself. Only a person edits the configuration (agents are
denied `configuration::set`), so the rules decide which projects run agents,
in which repository, on which model and how many at once.

```yaml
dispatch:
  - assignee: deepwork               # cards assigned to this profile id start a session
    agent: deepwork                  # the session's agent profile (default: the assignee)
    model: claude-code/claude-sonnet-5-5   # required: the deepwork profile pins none
    args: finish=pr                  # extra args for the first message (optional)
    actors: [user]                   # whose move, assignment or create starts a card (default [user])
    max_total_tokens: 3000000        # hard token budget of the whole session tree (optional)
    projects:
      - project: Assistente DevOps   # project id or name
        root: /home/me/src/iii-cloud # absolute repository root the session works in
        max_running: 1               # cards of this rule In progress at once (default 1)
```

A card starts when it is top-level (not a subtask), in `todo`, assigned to the
rule's `assignee` (or its `agent`: deepwork rewrites its run ticket's assignee), in one of its projects, and its newest create, move to To do
or assignment was written by one of its `actors`. The dispatcher claims it
(moves it to In progress with the `starting` pill, as actor `kanban-dispatch`)
and sends its first message: the card key, then
`args: project=<its project> <args>` (`resume=<KEY>` first when the
card carries `dw:run` or `wf:run`, so dragging a finished or stopped deepwork
or workflow run back to To do resumes it, and the card gets `▶ Resumed …`). The session is an `automation` session titled
`<KEY> · <title>`, rooted at the project's `root`, with every function allowed
as in a console session; the card gets `▶ Started deepwork — session …`.

- **Queue.** A card past `max_running` stays in To do with the `queued` pill
  and starts, in board order, when a running card of the same root leaves In
  progress.
- **A session that stops.** When a dispatched session's final turn ends
  (`harness::on-turn-completed` with `terminal: true`) and its card is still In
  progress under the same claim (failed, cancelled, out of budget, or ended
  without moving it), the card stays In progress if `open_asks > 0`: questions
  use `harness::ask` and the board derives its `needs you` mark from
  `open_questions`. Otherwise the card moves to Backlog with the `unfinished`
  label and pill and a comment naming the session and the cause. Nothing
  restarts on its own: move the card to To do to resume it. A claim ends when
  anyone moves the card afterwards, and a run ticket whose
  `Orchestrator session:` names another session (a resume from the chat) is
  that session's, so neither is parked.
- **A send that fails.** The dispatcher asks `harness::status` about the session
  first: a send that timed out may have started it anyway, and then the card
  keeps running. A refusal parks the card with a `blocked` label and pill.
- **Restarts and missed events.** Session ids are `dispatch-<key>-<claim seq>`
  and double as the send's idempotency key. At boot and every five minutes the
  worker asks `harness::status` about every card it still claims: a claim whose
  session the harness never saw is sent again without starting a second
  session, a session that ended with no open asks parks its card, and a running
  or question-waiting one loses the `starting` pill. A harness that does not
  answer is asked again at the next pass.
- **Trust.** On a [team board](#team-board) the server signs what a member
  writes. On your own, `actors` compares the activity `actor`, which callers set
  themselves: it keeps agents' writes from starting runs by accident, not an
  agent that pretends to be `user`. Map only projects whose cards you would run.

A rule may name `workflow` as its `assignee` (and `agent`) instead. A
workflow run ticket (`wf:run`) dragged back to To do resumes like a deepwork
one, with `resume=<KEY>`. The workflow kit writes the same plain
`Orchestrator session:` line on its run ticket.

A rule takes effect from the next board write. Rules that cannot run (no
assignee or model, no project with an absolute root) are dropped on load.

## Event functions

The worker hosts three private functions and calls them when a board
changes: observe them; only the kanban worker calls them.

| Function | Args | Called | Event (what each target receives) |
|---|---|---|---|
| `kanban::on-change` | `{ ticket_id?, parent_id?, release_id?, events?, ticket?, board? }` | After every mutation, once per ticket the write touched (an attach or detach also calls it for the old and new parent), and after a configuration reload. | `{ event, ticket_id, ticket_key, ticket, comment, activity, at }` — `event` is one of `ticket.created`, `ticket.updated`, `ticket.moved`, `ticket.deleted`, `ticket.restored`, `comment.created`, `config.updated`. `config.updated` carries only `{ event, at }`: the configuration (columns, statuses, priorities) was reloaded. |
| `kanban::on-comment` | `{ ticket_id \| parent_id, author?, exclude_author?, root_only?, ticket? }` | Once per comment created. | `{ event: "comment.created", ticket_id, ticket_key, ticket, comment, author, at }` |
| `kanban::on-notice` | `{ kinds?, board? }` | For each change that asks for the attention of the person of this machine. | `{ id, kind, ticket_id, ticket_key, ticket_title, text, by, owner?, comment_id?, at, read, board? }` — `kind` is one of `assigned`, `question`, `mention`, `reply`, `comment`. |

The args choose which calls reach an observer:

- `ticket_id` (uuid or key, any case) keeps one ticket; `parent_id` keeps that
  ticket and every subtask of it, including subtasks attached later;
  `release_id` (`kanban::on-change` only; id or name) keeps the tickets in
  that release and the write that moved one out of it; `events` keeps those
  event names. An unknown reference matches nothing; no args keep every call.
- `config.updated` reaches only the observers of `kanban::on-change` without
  `ticket_id`, `parent_id` or `release_id`.
- `kanban::on-comment` needs `ticket_id` or `parent_id`: an observer with
  neither is rejected with `TICKET_OR_PARENT_REQUIRED`. `author` keeps one
  author, `exclude_author` drops one (your own id), `root_only` ignores
  replies.
- `ticket` is `full` (default: the ticket with comments and activity inline)
  or `summary` (the board-card fields only). An agent that re-reads the
  ticket when its observer fires passes `summary`, so each notification costs a
  card, not a thread.
- Changes on the [team board](#team-board) are called on your machine too, with
  `board: "team"` in the event. `board` (`local` or `team`; `kanban::on-change`
  and `kanban::on-notice`) keeps one board.

They deliver themselves: for each call the worker picks the
observers whose args keep it, applies their filters (on the event as
`input`), and calls each target through its observer, fire-and-forget, with
the event or its summary. The target receives the event itself, so `capture`
does not apply. Observer metadata reaches the target as its
metadata sidecar. An unknown arg is refused by the engine (`INVALID_ARGS`).

A worker observes them with `iii.observe`:

```rust
use iii_sdk::{ObserverOptions, Source};
use serde_json::json;

iii.observe_with(
    Source::function("kanban::on-comment")
        .args(json!({ "ticket_id": "KAN-7", "exclude_author": "reviewer", "ticket": "summary" })),
    "reviewer::on-kanban-comment",
    ObserverOptions::default().metadata(json!({ "team": "backend" })),
);
```

```ts
iii.observe(
  { function_id: 'kanban::on-change', args: { parent_id: 'KAN-1', events: ['ticket.moved'] } },
  'dashboard::on-ticket-moved',
)
```

`kanban::on-change` has no author arg, so a feedback loop that must not be
notified of its own comments observes `kanban::on-comment` with `exclude_author`. An
agent observes it through the harness:

```json
harness::observe {
  "function_id": "kanban::on-comment",
  "args": { "ticket_id": "KAN-7", "exclude_author": "backend-engineer", "ticket": "summary" },
  "once": false,
  "lifecycle": { "max_fires": 20, "expires_in_ms": 3600000 }
}
```

A feature ticket with subtasks needs one observer, not one per child:
`parent_id` covers the parent and every child.

```json
harness::observe {
  "function_id": "kanban::on-comment",
  "args": { "parent_id": "KAN-1", "exclude_author": "tech-lead", "ticket": "summary" },
  "once": false,
  "lifecycle": { "max_fires": 50, "expires_in_ms": 3600000 }
}
```

Observers live in the engine: while the worker is down they are pending, and
they are active again once it registers the functions. `kanban::config::info`
reports how many `kanban::on-change` and `kanban::on-comment` have under `observers`. Pair a standing observer
with a `cron::on-tick` check-in over `kanban::comment::list`, which takes
`ticket_id`, the author filters and `since` (no `parent_id`; list the parent
and each child).

## Console pages

While the worker is connected it injects four pages into the console:

- **Kanban** (page `kanban-board`) — the board: one lane per configured
  column, drag and drop between lanes, a new-ticket dialog, and a lane picker
  when the pane is narrow. A filter bar narrows it by key or title, labels
  (any or all of them), assignee, priority and last update, with a count per
  option; a dot marks tickets changed since your last visit. Filters can be
  saved as views (tabs above the bar), kept in this browser only. Project
  and Release filters list each option with its count and a "No project" /
  "No release" choice. **Group** splits the board into swimlanes by release,
  project or parent ticket (saved with the view); a subtask's card carries a
  plain "Subtask of KAN-57" line and a parent's card shows its progress, with
  a warning dot when it is Done with open subtasks. A **List**
  layout shows the same tickets grouped by status, sortable, with bulk
  status, priority, label, assignee and delete edits. Clicking a card opens
  the ticket in place of the board; the card's corner **Open in a pane**
  action opens it beside the board instead (the console reuses any tab that
  already shows a ticket pane), and the inline view offers **Open in its own
  pane** too. The card's status is a picker: pick a column and the card
  moves there.
- **Ticket** (page `kanban-ticket`) — one ticket: status, priority,
  assignee (from `kanban::agent::list`), Project, Release, Parent and editable
  labels, a Markdown description with an editor, linked tickets (from
  `kanban::ticket::links`; ticket keys in the text become links), and the
  activity timeline with threaded comments, filterable to comments or changes.
  A parent has a **Subtasks** section with its progress, an Open / All switch,
  **Add existing ticket…** and a new-subtask action that starts in Backlog with
  the parent's project and release; a Done parent with open subtasks shows a
  warning with the ways out (move it back to In review, close the subtasks, or
  detach them). A subtask shows a parent strip above its title. Delete and
  restore live here, behind a confirmation.
- **Releases** (page `kanban-releases`) — every release with its derived
  status, target date and progress, sorted by target date. A release page lists
  its not-done and done tickets, the per-project breakdown and its details;
  **Mark as released…** asks where the not-done tickets go, **Reopen…**
  undoes it, and a release created from a label offers to add the tickets that
  carry the label but are not in it yet. **New release** and **Create from a
  label…** live here.
- **Projects** (page `kanban-projects`) — every project with its progress, lead,
  color, releases and most used labels; rename, **Archive…** (it confirms
  when tickets are open) and restore from here. **New project** and **Create
  from a label…** live here too. **Create from a label…** previews the
  buckets (will be added, already here, in another release or project, deleted)
  before anything is written, can run a batch for several labels at once, and
  keeps the label unless you ask to remove it.

With a [team board](#team-board) open, the header says which board a page shows
and switches to the other, tickets say whose agent wrote, and **Team…** in the
menu has the people. The bell is the [inbox](#claims-edits-and-the-inbox).

The pages stay live by observing `kanban::on-change`, and the Kanban
settings form edits the configuration above. Chat renders `kanban::*`
results as ticket cards, and the activity of observers of
`kanban::on-change` and `kanban::on-comment` with the ticket and comment it
carried. Command palette rows: New ticket, Refresh board, Clear
filters, Refresh ticket, Edit description, Write a comment, Back to the board.

## Native app

The worker also publishes a native app for the iii app, `kanban::native-ui`:
a bundle built from [`native-ui/`](native-ui) by `build.rs` (next to the
console UI), embedded in the binary and served by its hash. It needs
catalogue 2 of the app's components (an older iii app says it needs a newer
one). The phone is for following and answering the agents; planning stays
in the console:

- **The board**: one column at a time under tabs with their counts on a
  phone, the columns side by side on a wide screen. A card shows what the
  console card shows (parent, labels, pills, priority, the "changed since
  your last visit" dot, subtasks, comments, the assignee in the agent's
  color). Drag a card to another column or place, or long-press it for
  Move to, Assign, Priority, Copy key and Share. Long columns load a page at
  a time (`offset`, `total`).
- **A ticket**: its chips (status, priority, assignee, project, release,
  labels), the description in Markdown (ticket keys are links), subtasks,
  linked tickets, and the activity with the comments threaded; comment and
  reply as `user`, edit the title and description, delete and restore
  behind a confirmation, and the Done-with-open-subtasks warning.
- **New ticket**, **filters** (text, assignee, priority, labels, project,
  release, updated; kept on the device) and the **releases** and
  **projects** to read, each a tap away from its tickets on the board.

- **The team**: the menu goes from one board to the other and has the **inbox**
  and **Team**, to join with an invite, see who is on it, invite and remove.
  Sharing this machine's board and moving projects to the team stay in the
  console.

The app follows the board live by observing `kanban::on-change` (args
`{ "ticket": "summary" }`) while it is on screen. For hot reload, run `pnpm --dir kanban/native-ui watch` and
start the worker with `III_KANBAN_NATIVE_UI_WATCH=1`. How a worker ships such
an app is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Chat mentions

Tickets can be mentioned in a chat as `@kanban(id="<uuid>")`. In the
console composer, type `@kanban`, press Tab and search by key (`KAN-12`,
`12`) or title words; the ticket shows as a pill that previews on hover as
its ticket card (the one ticket function results show) and opens the ticket
screen on click.
Agents get the ticket's one-line summary with the message and read the whole
ticket through `kanban::ticket::get`.

Two internal functions provide this (see
[`crates/mention-contract`](../crates/mention-contract/README.md)):
`kanban::mention::search` (live tickets ranked by key, then title, then
description and labels) and `kanban::mention::get` (the view, including a
soft-deleted ticket marked as such), which declares the provider.

## Agent profiles

`agents/` ships five profiles. Each is a system prompt with preloaded
`skills` and `functions`; the harness freezes both into every session that
runs as that profile, and the board is the only channel between them. All
five are `hidden: true`: the chat's new-conversation gallery does not list
them, but they stay selectable by id, assignable on the board, and shown by
`directory::agents::list` (with `hidden: true`). To put one in the gallery,
drop `hidden: true` from its frontmatter (the file in `agents/`, the ADE's
profile editor, or `directory::agents::update { id, content }`).

| Profile id | Role | Preloaded skills |
|---|---|---|
| `product-manager` | Interviews the user, writes tickets whose descriptions carry observable acceptance criteria, and gates `in_review` → `done` (any caveat goes back to `in_progress`). | `kanban/tickets/feature-planning`, `kanban/tickets/acceptance-review`, `kanban/tickets/kanban-tickets` |
| `tech-lead` | Splits one feature on the seam between backend and frontend, dispatches each ticket with `harness::spawn`, stays reachable through comment observers, verifies the seam. | `kanban/tickets/ticket-orchestration`, `kanban/tickets/kanban-tickets`, `kanban/tickets/acceptance-review` |
| `backend-engineer` | Builds workers, functions, observers and configuration; verifies with a real call; reports on the ticket. | `kanban/iii-node/index`, `kanban/iii-node/configuration`, `kanban/tickets/ticket-worker` |
| `frontend-engineer` | Builds the browser app (Vite, React, TanStack, iii-browser-sdk); verifies in a real browser; reports with screenshots on the ticket. | `kanban/frontend/iii-browser-sdk`, `kanban/frontend/react`, `kanban/frontend/vite`, `kanban/frontend/tanstack-router`, `kanban/frontend/tanstack-query`, `kanban/frontend/web-accessibility`, `kanban/frontend/web-performance`, `kanban/frontend/frontend-testing`, `kanban/tickets/ticket-worker` |
| `ade-worker-designer` | Designs and builds the UI a worker injects into the ADE console — pages, renderers, configuration forms, scoped styles — against `@iii-dev/console-ui` and the iii Schematic design system; verifies in the running console. | `kanban/ade-worker-design/index`, `kanban/ade-worker-design/console-injectable-ui`, `kanban/ade-worker-design/patterns`, `kanban/ade-worker-design/console-design`, `kanban/iii-node/configuration`, `kanban/tickets/ticket-worker` |

All four extend the bundled `iii-minimal` identity and use their profile id
as `actor` / `author` / `exclude_author`, so the loop in
[`skills/tickets/kanban-tickets.md`](skills/tickets/kanban-tickets.md) closes.

### Where they land

- **Registry install.** `iii call compose::add worker=kanban` publishes
  the profiles into `<agents_folder>/<id>.md` and the skills under
  `<skills_folder>/kanban/…`, which is why the skill ids above are prefixed
  `kanban/`.
- **Local `path://` install.** Copy `agents/*.md` into the project's
  `agents/` folder and `skills/**` into `skills/kanban/` (keeping the same
  relative layout) so the ids the profiles preload resolve.

`directory::agents::list` shows them; `kanban::agent::list` is what the board
assigns from.

### Picking a model per profile

The profiles ship without a `model`, so each session takes the model of the
send (the console's model picker or `harness::send { options: { model } }`).
To pin one, add `model` and optionally `reasoning_effort` to the
frontmatter as `provider::model`. `router::models::list` prints the catalog
for the providers you installed (its ids read `provider/model`; the profile
spells the same key with `::`). The examples below use the `claude-code`
provider; with the API-key provider the same models are `anthropic::…`.

```yaml
---
name: Tech Lead
model: claude-code::claude-fable-5-1
reasoning_effort: high
extends: iii-minimal
---
```

`model` inherits through `extends`, so setting it on a shared base profile
pins every child. A useful split, from most to least demanding:

| Profile | What the work needs | Pick |
|---|---|---|
| `tech-lead` | Decomposition, contract design, judging a seam that "passes" but does not work; the costliest mistakes happen here. | The strongest model you run: `claude-code::claude-fable-5-1` (or `claude-code::claude-opus-5`) with `reasoning_effort: high`. |
| `product-manager` | Interviewing, writing precise acceptance criteria, refusing caveats at the gate. Long context, careful language, few calls. | `claude-code::claude-opus-5` at medium effort; `claude-code::claude-sonnet-5` is the economy choice. |
| `backend-engineer` | Many function calls, real verification, Rust/Node code. Gains more from a strong coder than from deep deliberation. | `claude-code::claude-sonnet-5` (or an `openai-codex::…` model if Codex is your coding provider); raise to Opus for protocol or migration work. |
| `frontend-engineer` | Same shape as backend plus browser verification and screenshots; visual judgement matters. | `claude-code::claude-sonnet-5`; Opus when the ticket is a design pass. |
| `ade-worker-designer` | Long design-system and contract skills preloaded (about 40k tokens), visual judgement against screenshots, strict adherence to `index.d.ts`. | `claude-code::claude-opus-5`; Sonnet for small renderer or form tickets. |

Edit the file in `agents/` (or `directory::agents::update { id, … }`) and
the next session that runs as that profile picks it up; sessions already
running keep the model they started with.

## Skills

`skills/SKILL.md` is the worker overview agents read first. The rest is the
working doctrine the profiles preload, one folder per concern (each folder's
`index.md` maps its files):

- `tickets/` — how work moves through the board: `kanban-tickets` (the
  shared loop, the comment observer, subtasks, review vs done, never delete),
  `feature-planning` and `acceptance-review` (the Product Manager's halves),
  `ticket-orchestration` and `ticket-worker` (the dispatcher's and the
  dispatched engineer's halves; the feature ticket is the parent of the
  tickets it dispatches).
- `iii-node/` — building a Node worker (package shape, functions, observers,
  asset delivery, compose wiring) with its bundled `configuration` reference.
- `ade-worker-design/` — the designer's half: the injectable UI contract
  (`console-injectable-ui`), the iii Schematic design system
  (`console-design`) and the record-shaped interaction recipes (`patterns`).
- `frontend/` — the Frontend Engineer's browser stack: `iii-browser-sdk`,
  `react`, `vite`, `tanstack-router`, `tanstack-query`, `web-accessibility`,
  `web-performance`, `frontend-testing`.

Fetch any of them with `directory::skills::get { "id": "kanban/<folder>/<name>" }`.

## Development

```bash
# UI (esbuild; react and @iii-dev/console-ui stay external)
pnpm --dir kanban/ui build
# native app (TSX over @iii-dev/native-ui; its tests run the bundle in QuickJS)
pnpm --dir kanban/native-ui build
pnpm --dir kanban/native-ui typecheck
pnpm --dir kanban/native-ui test
# worker
cd kanban
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
# the event functions' hooks against a throwaway engine (`iii --config` with
# only iii-worker-manager, on a free port): they create tickets and register
# kanban and harness ids there, so never point them at an engine that runs a
# real kanban. No default URL: unset, they skip.
III_ENGINE_WS_URL=ws://127.0.0.1:<port> III_E2E_REQUIRE=1 cargo test --test e2e_events
# the team board, the same way, with a stand-in for the identity worker;
# III_RBAC_PROXY_BIN (a built rbac-proxy) adds the test that connects through one
III_ENGINE_WS_URL=ws://127.0.0.1:<port> III_E2E_REQUIRE=1 cargo test --test e2e_remote
```

`build.rs` runs both builds when `ui/dist` or `native-ui/dist` is missing or
stale; set `SKIP_UI_BUILD=1` to embed the existing output. For the
hot-reload loop run `pnpm --dir kanban/ui watch` in one terminal and
`III_KANBAN_UI_WATCH=1 cargo run --bin kanban` in another; every open
console tab swaps the asset on rebuild (the native app's loop is the same
with `kanban/native-ui` and `III_KANBAN_NATIVE_UI_WATCH=1`). The worker connects to `III_URL`
(default `ws://127.0.0.1:49134`) and resolves `data_path` and `agents_path`
against `III_COMPOSE_DIR`.
