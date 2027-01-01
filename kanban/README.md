# kanban

A file-backed kanban board for an iii project. Tickets, threaded comments,
an activity timeline, agent assignment, subtasks, releases, projects and their
milestones live in one `board.json` on your machine, what the agents plan and
do now in `plans.json` beside it, and a [team](#team-board) can share a second
board next to it; every mutation is a `kanban::*` function, and three event
functions (`kanban::on-change`, `kanban::on-comment`, `kanban::on-notice`) let
agents and pages observe what happens to a ticket instead of polling. The
worker injects a board page, a ticket screen
and the Releases and Projects pages into the console, and ships five agent
profiles — Product Manager, Tech Lead, Backend Engineer, Frontend Engineer,
iii ADE Worker Designer — that plan, dispatch, build and review work as
tickets on this board.

## Table of contents

- [Install](#install)
- [Quickstart](#quickstart)
- [Configuration](#configuration)
- [The board's files](#the-boards-files)
- [Team board](#team-board)
- [Claims, edits and the inbox](#claims-edits-and-the-inbox)
- [Backups](#backups)
- [Subtasks, releases and projects](#subtasks-releases-and-projects)
- [Milestones](#milestones)
- [Criteria and plans](#criteria-and-plans)
- [Pace, landing and who works](#pace-landing-and-who-works)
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
`session_id` and `turn_id`, with `session_known: true`. A change made outside an
agent turn — a person on the console board, cron, a workflow — carries neither.

An agent that runs outside iii (Claude Code, Codex) calls with the `iii`
command, which says nothing of its turn: it gives its conversation in
`session_id`, what `printenv III_SESSION_ID` prints. What an agent writes takes
it: `kanban::ticket::create`, `update`, `claim`, `move`, `criterion` and `plan`,
`kanban::comment::create`, `kanban::question::record`,
`kanban::milestone::create` and `update`. The session of the turn wins when
both are there. What a call says is the caller's word, also when what runs the
agent filled it in (`III_CALL_DEFAULTS`): such an entry has no `session_known`.
An agent has no word for `turn_id` or `session_known`, by a call through the
harness or by `iii call`. A program that connects to the engine by itself can
pass for the harness, as it can for any worker.

A conversation that iii runs (Claude Code or Codex in the Chat) shows as working
on the ticket while its turn runs. One that iii doesn't know (an agent in a
terminal of its own) is only linked, and never shows as working:

```bash
iii call kanban::ticket::plan --json '{"id":"KAN-64","doing":"Reading the header","actor":"frontend-engineer","session_id":"<what printenv III_SESSION_ID prints>"}'
```

In a conversation that iii runs, `iii call` (0.27 or later) gives it by itself:
these functions say in their metadata which field takes the caller's own
conversation (`caller_session_field`), and what runs the agent fills it
([crates/caller-session](../crates/caller-session/README.md)). A call from that
shell is the agent's then, also for what only a person does with a milestone.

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

`kanban::sessions::project { session_id }` says which project a conversation
works on: the one of the ticket it wrote on last, on this machine's board or
the team's. It answers `null`, or `{ params, line, quiet?, pip? }`, as the iii
app asks of a worker with a widget in the Context of a conversation
(`packages/native-ui/README.md`): `params.project` has the milestones with
their counts, when it is due and the ticket the conversation is on,
`params.more` the projects it changed before, `line` the same in a few words.
Only what the conversation wrote counts: not what a person or another agent
did, nor its subagents, which have a session of their own. Any agent can say
any `session_id`, so once a write of the conversation is known to be its own
(the harness told it) only such writes count; a conversation that only ever said
who it is has the last one. The team's board is asked only about a conversation
that wrote there from this machine (`team-sessions.json`, below).
`kanban::sessions::on-project-changed { session_id }` is called when the answer
for a conversation asked about may be another one.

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
data_path: data/kanban        # folder holding board.json and plans.json; relative to III_COMPOSE_DIR (or the process cwd)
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

Each column has a **stage**, what it means to the counts, the landing and the
screens: `todo`, `doing`, `review`, `done` or `canceled`. Say it with `stage`
in a column (`- { id: qa, label: QA, stage: review }`), or leave it to be
worked out: `done_status` is `done` and `canceled_status` is `canceled`; the
first column and one named `todo` are `todo`; the last one before `done` is
`review` when it is named so or when two or more stand between `todo` and
`done`; the rest is `doing`. `kanban::config::info` and `kanban::board::get`
return every column with its stage. Naming another done column rewrites no
ticket: when each one was done is read again from its moves.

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

## The board's files

`data_path` holds the board, and beside it what goes with it:

- **`board.json`** (version 4): projects, releases, milestones and tickets with
  their criteria, comments and activity.
- **`plans.json`** (version 1): the plan of each ticket an agent planned. It is
  apart because a plan may change every minute and the board is a large file to
  write. It comes with the first plan.
- **`team-sessions.json`**, on a machine with a team's board open: the ids of
  the conversations that wrote there from this machine, under the team's name,
  and nothing else of them. Only those are asked about on the team's board. It
  keeps the last 2,000 and only the team that is open. The id of a conversation
  that was deleted stays until then, as it does in the history of the tickets it
  changed. Without the file a conversation is known again from its next write.

A write goes to a file beside the old one, is put on the disk, and then takes
its place: a crash or a power cut leaves the old file or the new one, whole.
Where the system can put a folder on the disk (Linux, macOS), a write that was
answered is there to stay; elsewhere (Windows, some network disks) a power cut
right after it may bring the old file back. A write that fails leaves the old
file and nothing beside it.
Fields a newer worker added are kept, and an edit by hand is seen at the next
read.

**Update.** The first write over an older file keeps the original beside it as
`board.v<N>.json` (`board.v3.json` for version 3); reading changes nothing.
When each ticket was started and done is read back from its own activity.

**Going back to an older worker.** It refuses a version 4 file and leaves it
untouched, so it cannot silently drop what it doesn't know. Read `version` in
`board.json` first. Below 4, nothing was written since the update: skip steps 3
and 4, no file moves. At 4, the board to go back to is the `board.v<N>.json`
with the highest number: `board.v3.json`, or `board.v2.json` when it went from
version 2 straight to 4. With no such copy the board began at version 4, and an
older worker can only start an empty one. Then:

1. Take every `stage` out of the columns in the configuration. An older worker
   refuses the whole entry over one: until it is out, it opens an empty board in
   the default `data/kanban` instead of yours, and writes there.
2. If `dispatch` rules start agents, let the ones at work end, or stop them. The
   older board doesn't know those started since the update, and could start a
   second agent on the same ticket.
3. Stop the worker, move `board.json` away and rename the copy to `board.json`.
   Rename it rather than copy it: a copy that is there is never replaced, so the
   next update would keep none of what the older worker wrote.
4. If `dispatch` rules start agents, set `next_number` in the file you put back
   to what the one you moved away has: a new ticket would otherwise take a key
   whose session the harness already ran, and no agent would start on it.
5. Stop the worker if it still runs, and start the older one.

The board is as it was at the update, without what was written since. The
configuration is not: a number of agents changed since stays. An older worker
doesn't look at `plans.json`; after the next update, the plans of tickets the
board no longer has go with the first plan written.

With `dispatch` rules, two kinds of card stop in Backlog as `unfinished`: one
whose agent was working at the update and has ended since, as soon as the older
worker starts; and one started since the update, which may find that old session,
already over, when it is moved to To do, and is stopped at the next five-minute
pass. Move the card to To do again and an agent starts.

**Backup.** The worker [copies `board.json`](#backups) once a day. To keep the plans
too, copy both files. `board.json` alone brings back everything but the
plans: a ticket then shows no steps and nothing it is doing until its agent
plans again. The two need not be of the same moment. A `plans.json` that cannot
be read, or of a newer version, hides the plans and nothing else, and is never
written over: a plan is refused, saying which file, until a person puts it
right or moves it away.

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
every machine; it comes with kanban. One invite lets a person into everything
the team shares on that engine, such as its chat, and removing them closes all
of it.

### Join a team

Open the link somebody on the team sent you, on the computer your iii runs on.
It takes you to your own Kanban, which asks what the team calls you: press
**Join** and the team's board is there.

In the iii app, or where your console is not at `localhost:3113`, open Kanban,
choose **Team…** in its menu and paste the link. Or:

```bash
iii call kanban::team::join invite='https://team.example.com/#…' name=ana
```

Where the team knows accounts, such as those of iii cloud, its **team link** has
no secret in it and asks for no name: sign in here with your account, and it
lets you in if that server does.

Your own board stays as it is. **Close board** (`kanban::team::leave`) takes the
team's off this machine and keeps you on the team, so `kanban::team::join
server=team.example.com` opens it again with no invite.

### Share a board

On a machine that stays on, open **Team…** and fill in **Share the board of
this machine**: what the others call you, and the address they reach this engine
at. Or:

```bash
iii call kanban::team::setup name=clara url=wss://team.example.com
iii call kanban::member::invite                 # one link for the whole team
iii call kanban::member::invite name=ana        # for one person; admin=true: may invite and remove others
```

**Create an invite link** in **Team…** does the first. Post the link where only
your team reads it: whoever has it can join, under a new name, for a week or
until you turn it off there. Removing somebody turns it off too, since they may
still have it.

Where the `provider` of `identity` vouches for accounts, **Team…** also has the
**team link**, for everybody on the team to pass on. An address of iii cloud
lets in accounts only, so invites need a door of their own there, below.

An invite with a name works once. With the name of somebody on the team it lets
its reader in as them, on one more machine; the answer then has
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
  session_max_age_ms: 3600000   # ask again who is there every hour
page_function_id: identity::invite-page   # what a browser sees that opens an invite
```

and `invite_door: https://team.example.com` in the settings of `identity`, which
[also works through a tunnel](https://github.com/iii-hq/workers/tree/main/identity#a-link-to-click).
Without a door the link opens the reader's Kanban directly, with no page in
between that helps who has none yet.

A member's machine then reaches two functions, `kanban::team::hello` and
`kanban::team::call`, which run the board functions for it and nothing else.
Nobody can observe them, so no member reads what another sends, and the traces of
this worker say which function ran, when and how it ended, but not what it was
given or answered. Its token is checked when it connects and its membership on
every call, so `kanban::member::remove who=ana` works at once.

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
| Names a ticket, project, release or milestone | Where that is. `TEAM-7` goes to the server |
| Names none | Yours |
| `board: "team"` or `board: "local"` | That one |
| `project::list`, `release::list`, `milestone::list`, `sessions::links`, `inbox::list`, `ticket::lookup` with no `board` | Both; what is the team's carries `board: "team"` |

So an agent files its work on your board, and works on a team ticket it was
given with the calls it knows. A ticket is on the same board as its parent,
project, release and milestones, and as the ones it comes after
(`DIFFERENT_BOARDS`).

**Moving work to the team.** **Move to the team board…** on a project or a
ticket (`kanban::team::share { project | tickets, dry_run? }`) takes the tickets
with their subtasks, criteria, plans, comments and history, and a project with
its milestones. They get a team key, texts that cite them are rewritten, and the
old keys lead there. A ticket still comes after the ones that are there too; the
answer names in `untied` the ones that lost one, in `detached` the subtasks
whose parent stays. It does not go the other way.

**What waits for you, and who works.** `kanban::overview::get` with `board:
"team"` is the same read for everybody but for `for_you` (and `needs_you` in a
list), which is of the one who asks: the questions of their own agents, what
they or their agents have in review, and their own tickets that are due. Each
machine tells the server which of its agents' sessions run, so everybody sees
who works on what, and whose agent it is (`owner`).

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
member in the rule's `actors`, e.g. `actors: [user, ana]`. How many of them work
on a project (`kanban::project::agents`) is changed there too.

## Claims, edits and the inbox

**Taking a ticket.** `kanban::ticket::claim { id, actor }` makes you its
assignee and moves it to In progress in one write, so of two agents that ask at
once one gets it. The other is refused with `ALREADY_CLAIMED`, which says who
has it, since when and in which session; `take_over: true` takes it when that
work has stopped. `TICKET_CLOSED`: it is done, canceled or deleted. A claim ends
when the ticket is closed, goes back a column or gets another assignee.

**Editing a text.** Pass `if_unchanged_since`, the `updated_at` you read, to
`kanban::ticket::update`. When somebody changed one of the same fields after
that, the call is refused with `EDIT_CONFLICT` and writes nothing. It covers the
criteria, the milestones and the due day too. The ticket page then shows both
texts and asks which one stays.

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
the team's is copied on its server. `plans.json` is not in them: a restored
board shows the plans there are now.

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

**What comes after what.** A ticket can say that it comes after others.
`after` on `kanban::ticket::create` and `kanban::ticket::update` is the whole
list, by key or uuid, at most 10, of any project; `[]` empties it. On an update,
`remove_after` and `add_after` change some of it, so that two writers at once
undo nothing of each other's; what is added goes last. **It only informs**: a
card says what it waits for, and nothing is held back. Dispatch, the agents, the
pace, the day a project lands and every order are the same with it and without
it.

```bash
iii call kanban::ticket::update --json '{"id":"KAN-67","add_after":["KAN-58"]}'
```

- Refused, saying why: a ticket that isn't there or is deleted, the ticket
  itself, one that already comes after it (through others too), a blank entry,
  and more than 10. `remove_after` takes out a deleted ticket too, skips one that
  isn't in the list, and refuses a blank entry and one that names no ticket.
- A whole ticket lists them in `after`, each `{ id, key, title, done, status,
  stage }`; a card and a milestone's ticket in `kanban::overview::get` have
  `{ id, key, title, done }`, and leave an empty list out. `done` means that
  nobody waits for it any more: its column's stage is `done` or `canceled`.
  Moved back, it is waited for again.
- `kanban::ticket::get` also says who comes after the ticket, in `waited_by`: the
  same fields, by number, at most 50, and `waited_by_total` when there are more.
- A deleted ticket is in neither list, and is there again once restored, even
  when that makes 11. A new `after` leaves in place the deleted ones it doesn't
  name; `remove_after` or `[]` takes them out. If another was meanwhile put where
  the restored one would close a circle, the restored one leaves that one out of
  its list, with an activity line.
- A card carries `after_ids` too: every id, the deleted ones included. When the
  ticket waited for changes, only its own event is sent, none for the tickets
  that wait: a view finds by `after_ids` the cards that event is about.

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
label (case-insensitive) into a project, a release or a milestone, either a new
one (`name`) or an existing one (`id`, or a `name` that already exists, which
adds to it). A milestone's `name` needs its `project`.
It reports the tickets by key in four buckets: `added`, `already_here`,
`in_other` (in another entity of the same kind; kept unless `replace` is set)
and `deleted` (skipped). A ticket may be in several milestones of its project,
so for one `in_other` lists the tickets of another project; one of no project
gets the milestone's. `dry_run` computes the buckets without writing
anything. `remove_label` drops the label from the tickets that end up in the
entity, and for a release `mark_released_if_done` sets `released_at` when every
live ticket in it is done. Each changed ticket gets an activity line and a
`ticket.updated` event, and running it twice adds nothing.

```bash
iii call kanban::label::convert --json '{"label":"phase-2","into":"release","name":"Phase 2","dry_run":true}'
iii call kanban::label::convert --json '{"label":"signing","into":"milestone","project":"Webhooks v2","name":"Signed payloads","dry_run":true}'
```

| Function | What it does | Agents |
|---|---|---|
| `kanban::project::list` | Projects with status, totals, `open_questions`, repositories and column counts; `include_archived` adds archived ones. | allowed |
| `kanban::release::list` | Releases with derived status, totals, `open_questions`, `reopened` and the per-project breakdown. | allowed |
| `kanban::project::create` | Create a project. | denied, except a create whose `lead` is `deepwork` or `workflow` (the deepwork and workflow kits file each run under its own project) |
| `kanban::project::update` / `archive` / `restore` | Manage a project. | denied |
| `kanban::project::agents` | How many agents work on a project at once. | denied |
| `kanban::overview::get` | How the projects go: pace, landing, what waits for a person, who works, what was done. | allowed |
| `kanban::milestone::list` / `get` | Milestones with their counts, state and dates; `get` adds the tickets. | allowed |
| `kanban::milestone::create` / `update` | Create a milestone; change its name, dates or place. | allowed |
| `kanban::milestone::complete` / `reopen` / `delete` | Say a milestone is over, open it again, remove it. | denied |
| `kanban::project::options` / `kanban::milestone::options` | The same as the choices of a widget's form in the iii app: `{ options: [{ value, label, detail? }] }`, at most 64, `any` first. | denied |
| `kanban::ticket::criterion` | Say a criterion is met, with the proof, or take it back. | allowed |
| `kanban::ticket::plan` | The steps an agent will take on a ticket and what it is doing now. | allowed |
| `kanban::release::create` / `update` / `ship` / `reopen` / `delete` | Manage a release. | denied |
| `kanban::label::convert` | Put the tickets with a label into a project, a release or a milestone. | denied |
| `kanban::question::list` | Read mirrored questions and recorded choices. | allowed |
| `kanban::question::record` | Record a material choice the calling agent made alone. | allowed |
| `kanban::question::answer` | Forward a person's answer to the harness. | denied |

`kanban::ticket::list` and `kanban::board::get` also filter by `parent_id`,
`project_id`, `release_id` and `milestone_id` (an empty string means none), and
the board returns `projects`, `releases` and `milestones` next to its columns.
The list also takes `statuses`, `stages`, `assignees`, `needs_you` and `sort`
(`board`, `updated`, `priority` or `needs_you`). Agents read projects and
releases and can set `parent`, `project`, `release` and milestones on tickets;
planning projects and releases is a human's call in the console, which
`iii-permissions.yaml` enforces (the one exception: a deepwork or workflow run
creates its own project).

## Milestones

A milestone is a step of one project, in order, with the day it is due
(`target_at`) and, when it doesn't simply follow the one before, the day it
starts (`start_at`). Its name says what will be true when it is over: at most
120 characters, unique in its project. A function takes its id, or its name
with `project`.

```bash
iii call kanban::milestone::create project="Webhooks v2" name="Signed payloads" target_at=2026-12-20
iii call kanban::ticket::update --json '{"id":"KAN-62","add_milestones":["Signed payloads"]}'
iii call kanban::milestone::list project="Webhooks v2" zone=America/Sao_Paulo
```

- A ticket is in none, one or several milestones **of its project**
  (`milestones` sets them all; `add_milestones` and `remove_milestones` change
  some). A ticket without a project gets the milestone's; one of another project
  is refused with `MILESTONE_OTHER_PROJECT`. A ticket that changes project
  leaves its milestones, and the answer lists them in `left_milestones`.
- A subtask counts in the milestones it is in itself; `add_subtasks: true` on
  the parent's write adds them too.
- Its state is worked out, never stored: `planned` (nothing started), `active`,
  `ready` (every ticket done), `completed`. A completed one whose ticket comes
  back says how many in `reopened`.
- Only a person completes, reopens or deletes one: inside an agent's turn, and
  in a call that gives a `session_id`, these fail with `MILESTONE_PERSON_ONLY`,
  whatever its permissions. With tickets not
  done, `complete` fails, saying how many, until `move_open_to` names another
  open milestone of the project or `null`. Delete takes its tickets out of it.
  A call that names no session is taken for a person's: the engine can't tell
  an agent outside iii that keeps it to itself from you.

## Criteria and plans

**Criteria** are what done means, one line each, on the ticket itself
(`criteria` on create and update, up to 50). `kanban::ticket::criterion` marks
one met with its proof, a few words and an optional link, by its id or its
words. Only a person's tick goes without a proof: `"actor": "user"`, in a call
that names no session:

```bash
iii call kanban::ticket::criterion --json '{"id":"KAN-62","criterion":"Two keys can be active at once","met":true,"proof":"7 tests","actor":"backend-engineer"}'
```

`criteria` on an update replaces the whole list. An entry with the words of one
already there (case and spaces apart) keeps whether it is met and its proof;
with other words it is a new criterion, not met, whatever its id. The activity
names each criterion that left the list and whether it was met.

**A plan** is the steps an agent says it will take and, in `doing`, what it is
doing now (up to 140 characters). `steps` sets them all, `doing` alone changes
the words; a step has a `state`: `todo`, `doing` or `done`. It writes no
activity.

```bash
iii call kanban::ticket::plan --json '{"id":"KAN-64","steps":["Read the header","Verify the raw body","Run the tests"],"doing":"Reading the header","actor":"frontend-engineer"}'
iii call kanban::ticket::plan --json '{"id":"KAN-64","doing":"Running the tests, 61 of 96","actor":"frontend-engineer"}'
```

Both call `kanban::on-change` with `ticket.progress`. Board and list rows carry
`criteria: { met, total }` and `plan: { done, total, doing }`.

## Pace, landing and who works

`kanban::overview::get` is one read of how the projects go, for a screen, a
widget or an agent asked about the work. With `project` it adds every ticket of
its milestones and `burn`, the chart by day. Its days are those of `zone` (an
IANA name; UTC when missing).

A reader that knows no timezones can still write an answer's days and hours:
with `zone`, `kanban::overview::get`, `kanban::board::get`,
`kanban::ticket::list`, `kanban::milestone::list` and `kanban::milestone::get`
also answer `offsets`, the zone's clock as `[from_ms, minutes]`. From that
instant on (epoch ms), clocks are that many minutes ahead of UTC: -180 in São
Paulo, 345 in Kathmandu. The first entry holds at the oldest instant of the
answer, then comes one for each change of clock, up to a year after now or after
the newest instant of the answer. New York, asked in December 2026:

```json
"offsets": [[1797344760000, -300], [1805007600000, -240], [1825567200000, -300]]
```

- **Pace**: tickets done a week, over the last 28 days, or since the first one
  was done (at least 7 days) in a younger project. `per_week` is what was done,
  whoever did it, so another number of agents doesn't change it; only in a trial
  (`agents`) is it what it would be with as many.
- **Landing**: the day the open tickets are done, milestone after milestone, at
  that pace with the agents there are now: times their number over the mean
  there was while the pace was made. So the day a trial says (`agents`) is the
  day there is once the number is changed, all that day; then each day more of
  the pace is of the new number, and after 28 days all of it. `low` and `high`
  are the same at 0.8 and 1.25 of the pace. Canceled tickets count nowhere.
- **State**: `late`, `early` or `on_time` against the last milestone with a date
  and tickets left; `done`; `quiet`, when nothing moved in 5 days; else `none`
  with `why`: `no_pace`, `no_milestones`, `no_due`, `no_open_milestone` or
  `empty_milestone`. A project with tickets left that is quiet or has no pace
  has no landing.
- **`for_you`**: open questions, tickets in review with every criterion met and
  nobody on them, and the person's own that are due within 7 days or late. On a
  [team board](#team-board) each person has their own.
- **`working`**: the agent sessions whose turn runs, each on the ticket it wrote
  on last or was started for by the [dispatch](#board-dispatch), with the words
  of its plan. `since` is null for a turn that was already running when the
  worker started. Nothing of a session's text is told. It follows the
  session-manager and the harness; without them nobody works, and that is no
  error.

`kanban::project::agents { project, agents, dry_run? }` changes how many agents
work on a project at once: the sum of `max_running` of the dispatch rules that
name it (a rule after another that takes all its cards starts no agent, and
doesn't count). One more goes to the rule with the longest queue, one less comes from
the one with the fewest running, and each keeps one. `kanban::overview::get`
with `agents` shows first when the project would land. It writes the `kanban`
entry of the configuration, which only a person does: an agent's call fails
with `PROJECT_PERSON_ONLY`. The configuration worker
cannot write only over what was read, so the entry is read right before it is
written: an edit made to it in that instant, from the settings form or a file,
is lost, and has to be made again.

Each project keeps, in `board.json`, when its number of agents changed, from how
many and to how many, for the days a pace is measured over (`agents_changes`; no
answer has it). A number changed by hand in the configuration counts too, while
the worker runs, and so does a rule added or taken away while another one names
the project. Not known are a change made while the worker was stopped, and the
first rule of a project or its last one going: when the last change kept doesn't
end at the number there is now, or none is kept, the landing goes by the measured
pace alone.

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
user, from? }` validates that the comment is the ticket's mirrored question, then
forwards it to `harness::ask::answer` with
`by: { channel: "kanban", user }` and `from`, the device the person answers on.
`answers` is the harness's structured list:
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
| `kanban::on-change` | `{ ticket_id?, parent_id?, release_id?, project_id?, events?, ticket?, board? }` | After every mutation, once per ticket the write touched (an attach or detach also calls it for the old and new parent), after a write to a project, a release or a milestone, when who works changes, and after a configuration reload. | `{ event, ticket_id, ticket_key, ticket, comment, activity, at }` — `event` is one of `ticket.created`, `ticket.updated`, `ticket.moved`, `ticket.deleted`, `ticket.restored`, `ticket.progress`, `comment.created`, `config.updated`, `plan.updated`, `working.updated`. `ticket.progress` (a plan or a criterion changed) always carries the ticket's summary. Three name no ticket: `config.updated` is `{ event, at }`, the configuration (columns, statuses, priorities) was reloaded; `plan.updated` is `{ event, kind, id, project_id?, at }`, with `kind` `project`, `release` or `milestone`; `working.updated` is `{ event, project_ids, at }`. One of the [team board](#team-board) has `board: "team"`. |
| `kanban::on-comment` | `{ ticket_id \| parent_id, author?, exclude_author?, root_only?, ticket? }` | Once per comment created. | `{ event: "comment.created", ticket_id, ticket_key, ticket, comment, author, at }` |
| `kanban::on-notice` | `{ kinds?, board? }` | For each change that asks for the attention of the person of this machine. | `{ id, kind, ticket_id, ticket_key, ticket_title, text, by, owner?, comment_id?, at, read, board? }` — `kind` is one of `assigned`, `question`, `mention`, `reply`, `comment`. |

The args choose which calls reach an observer:

- `ticket_id` (uuid or key, any case) keeps one ticket; `parent_id` keeps that
  ticket and every subtask of it, including subtasks attached later;
  `release_id` and `project_id` (`kanban::on-change` only; id or name) keep the
  tickets in that release or project and the write that moved one out of it;
  `events` keeps those event names. An unknown reference matches nothing.
- `ticket.progress`, `plan.updated` and `working.updated` reach only an observer
  whose `events` names them: the first may come every minute, also from the agent
  that is observing. Without `events`, every other event does.
- `config.updated`, `plan.updated` and `working.updated` never reach an observer
  with `ticket_id` or `parent_id`. With `project_id` the last two reach it when
  they are of that project; with `release_id`, only a `plan.updated` of that
  release does.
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
catalogue 8 of the app's components (an older iii app says it needs a newer
one). It is for following the agents and answering them, on a phone, a tablet
or a computer:

- **Pulse** is where it opens. Of every project: what waits for you, a ring for
  each project with how far it is, its next milestone and whether it lands in
  time, who is working on what, what just happened, and the tickets done week
  by week. Of one project: its ring by milestone, a card for each milestone
  with a block per ticket, the tickets done each week, and when it lands.
  − and + show when it would land with fewer or more agents at once; nothing
  changes until the button that says the number is touched and the rules it
  changes are read. Everything on it is one `kanban::overview::get`, read
  again after a change; with a worker that lacks that function the app says to
  update it, and the board and the list still work.
- **Timeline** is the same work in time. On a wide screen each project is a
  lane, over a month or a quarter, with a capsule for each milestone: how much
  of it is done, the diamond of the day it is due, and a dashed tail to the day
  it lands when that is later. A touch on one opens its project, where each
  milestone is a lane of blocks, one a ticket, and the milestone picked shows
  its tickets by state under the lanes. On a phone it is a line down the page:
  what is over, today, what waits for you, then each milestone at its day.
- **What waits for you**: a ticket whose agent asked something is amber, with
  the question. One question with up to three short answers is answered on the
  card itself; any other, or one whose answers don't fit there whole, opens the
  ticket. On a phone these are the first tab,
  and on a wide screen "Go through" takes them one after the other. An answer
  given somewhere else, or a question taken back, closes the card. When the
  agent had stopped waiting, the answer stays on the ticket and the app says
  that the agent didn't get it.
- **The board**: one column at a time under tabs with their counts on a phone,
  the columns side by side on a wide screen, where the backlog and what was
  canceled stand aside until they are asked for. A card shows its title, who
  has it, its key, and its priority only when it is high or urgent; where
  nothing else is said of it, what it comes after ("After KAN-58"), as its row in
  the list, on the Timeline and on Home does. Drag a card
  to another column or place, or long-press it for Move to, Assign, Priority,
  Copy key and Share. Long columns load a page at a time (`offset`, `total`).
  With one project on screen its milestones stand over the columns (a touch on
  one shows only its tickets), and the columns can be its milestones, or the
  people, in place of the states: a card dropped on a milestone is put in it.
- **The list**: a sentence says what it shows, and each part of it opens its
  choice ("Show open tickets of Webhooks v2, with anyone, by what needs me.").
  On a wide screen a mark over each column divides its tickets, and a touch on
  a part keeps those; J and K move, X chooses, Enter opens. By milestone, each
  one stands over its tickets with how it goes. Several chosen
  tickets are moved, assigned, labelled or deleted at once.
- **The search**: a word narrows what is shown; a ticket's number and Enter
  open that ticket, wherever it is, on the other board too.
- **A ticket**: its state in a sentence whose parts open their choices, what
  it asks with each option's words, the description in Markdown (ticket keys
  are links), what done means with the proof of each line that is met (or the
  checklist of the description, `- [ ]` and `- [x]`, when nothing else says
  it), a ring with both, the plan of the agent on it, the milestones it is in
  and the day it is due, subtasks, tied tickets, and the conversation, with the
  changes between two comments on one line. Among the tied tickets are the ones
  it comes after, each with a check once it is done, and the ones that wait for
  it; "+ After" chooses them, several at once, and × takes one away. A ticket whose lines are all met is
  approved, or sent back with a word, right under its title. Write a comment or a reply as `user`, edit
  the title and the description, delete and restore behind a confirmation. On a
  wide screen the other tickets stand on one side and what this one belongs to
  on the other; both can be closed.
- **A ticket on its own**: the iii app can open the `ticket` page (params
  `{ "key": "KAN-12", "alone": true }`) in a tab, with no board under it. It
  then reads what it needs by itself, has no arrows, no shortcuts to the next
  ticket and no list of the others, and what is touched there opens over it: a
  parent, a subtask or a tied ticket as `ticket`, its project or a milestone as
  `project` (params `{ "project", "milestone"?, "alone": true }`), the project's
  own page. `alone` is said by whoever makes the tab; a page opened with no root
  mounted is alone as well.
- **In the Chat**: where an agent made or moved a ticket
  (`kanban::ticket::create`, `move`; also `iii call` in a shell), the Chat shows
  it in its column instead of the call, with what has to be true for it to be
  done. It follows the ticket; a press on another column moves it and a box
  ticks a line, as `user`, and its key opens it. Several of one answer are a
  list. Giving it to an agent is on the ticket's page: that may start one. The
  Chat shows it in an app with catalogue 10.
- **A milestone** is made and edited on a page of its own: its name, what it
  is, the day it is due and its place among the others. Completing one asks
  where its open tickets go; deleting one leaves its tickets where they are.
- **The team**: with a [team board](#team-board), the button at the start of the
  header goes from one board to the other, and each keeps its own filters and
  columns. Pulse and the Timeline are of the board on screen, and say whose
  agent works on what; how many agents work at once on a team's project is
  changed on the machine that has its board. A card says whose agent has it,
  and is amber only when the question is of an agent of yours. A ticket opened
  from anywhere brings the board it is on. The menu has the **Inbox** and **Team**, to join with
  an invite, see who is on it, invite and remove. Sharing this machine's board
  and moving projects to the team stay in the console.
- **New ticket**, **new project**, **filters** (text, assignee, priority,
  labels, project, milestone, release, updated) and the **releases** and **projects** to
  read, each a tap away from its tickets. The runs of the agent kits stand
  apart in the project's menu, under Agent runs. The view, the project, the
  filters and the closed sides are kept on the device.

Six widgets go on the app's Home, each about one project or every project of
this machine's board, as its form says:

| Widget | Sizes | What it shows |
|---|---|---|
| Waits for you | S, M, L | How many wait; the first question with its answers, given right there; the others with the way to each. |
| How far it is | S, M, L | The project's ring with its milestones and whether they are late, or a ring for each project. |
| When it lands | M, L, XL | What is due next, with its day; in the widest, the timeline. |
| A milestone | S, M, L | A block for each ticket, the day it is due and the day it lands, and its open tickets. Its form asks for the milestone; without one it is the next to land. |
| Tickets done | M | The ones of this week against the last, and each day of 16 weeks. |
| Working now | M, L | What each agent is doing, on which ticket, how far its plan is, and since when. |

To add one, choose Widget on Home (on a phone, Edit Home and then Add widget).
A touch on a widget opens the app where it says (the project, its view, the
milestone, the ticket) as if it had been chosen there, on this machine's board
also when the app was on the team's; when that project or milestone is gone it
shows every project, with a line that says so. They read the same
`kanban::overview::get` as the pages, once for all the widgets about the same
thing, at most every five seconds and only while Home is seen; when it can't be
read they keep what they had and say how old it is.

Amber only means that something waits for you or is late, and green that it
lands in time, so a project or an agent whose color is amber or green is drawn
in another one.

The app follows the board live by observing `kanban::on-change` (args
`{ "ticket": "summary" }`) while it is on screen; an open ticket takes what
each event carries and is read again only when it missed one. For hot reload,
run `pnpm --dir kanban/native-ui watch` and start the worker with
`III_KANBAN_NATIVE_UI_WATCH=1`. How a worker ships such
an app is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Chat mentions

Tickets can be mentioned in a chat as `@kanban(id="<uuid>")`. In the
console composer, type `@kanban`, press Tab and search by key (`KAN-12`,
`12`) or title words; the ticket shows as a pill that previews on hover as
its ticket card (the one ticket function results show) and opens the ticket
screen on click.
Agents get the ticket's one-line summary with the message and read the whole
ticket through `kanban::ticket::get`.

Projects and milestones are mentioned the same way, as
`@kanban-project(id="…")` and `@kanban-milestone(id="…")`, by name. Agents get
one line with the state, the counts and the days, and read the rest through
`kanban::overview::get` and `kanban::milestone::get`.

Two internal functions provide each of the three (see
[`crates/mention-contract`](../crates/mention-contract/README.md)):
`kanban::mention::search` (live tickets ranked by key, then title, then
description and labels) and `kanban::mention::get` (the view, including a
soft-deleted ticket marked as such), which declares the provider; then
`kanban::mention::project::search` and `::get`, and
`kanban::mention::milestone::search` and `::get`.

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
| `product-manager` | Interviews the user, creates the milestones, writes tickets with observable acceptance criteria, and gates `in_review` → `done` (any caveat goes back to `in_progress`). | `kanban/tickets/feature-planning`, `kanban/tickets/acceptance-review`, `kanban/tickets/kanban-tickets` |
| `tech-lead` | Splits one feature on the seam between backend and frontend, puts each ticket in its milestone, dispatches each ticket with `harness::spawn`, stays reachable through comment observers, verifies the seam. | `kanban/tickets/ticket-orchestration`, `kanban/tickets/kanban-tickets`, `kanban/tickets/acceptance-review` |
| `backend-engineer` | Builds workers, functions, observers and configuration; verifies with a real call; keeps its plan and marks each criterion with its proof on the ticket. | `kanban/iii-node/index`, `kanban/iii-node/configuration`, `kanban/tickets/ticket-worker` |
| `frontend-engineer` | Builds the browser app (Vite, React, TanStack, iii-browser-sdk); verifies in a real browser; keeps its plan and marks each criterion with its proof, screenshots included. | `kanban/frontend/iii-browser-sdk`, `kanban/frontend/react`, `kanban/frontend/vite`, `kanban/frontend/tanstack-router`, `kanban/frontend/tanstack-query`, `kanban/frontend/web-accessibility`, `kanban/frontend/web-performance`, `kanban/frontend/frontend-testing`, `kanban/tickets/ticket-worker` |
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
  shared loop, criteria and plans, milestones, the comment observer, subtasks, review vs done, never delete),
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
