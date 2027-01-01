---
name: kanban
description: >-
  File-backed kanban board: create, read, move and comment on tickets by key
  or uuid, assign agent profiles, and be notified of comments by observing
  kanban::on-comment instead of polling. Group tickets as subtasks, file
  them under projects, milestones and releases, write what done means as
  criteria, and show your plan while you work. Reach for it whenever work is
  planned, dispatched, reported or reviewed as tickets, and to see how a
  project goes and when it lands.
---

# kanban

The `kanban` worker owns one board file (`<data_path>/board.json`) holding
every ticket with its comments and activity timeline inline, and beside it
`plans.json` with the agents' plans. Every ticket
carries an internal uuid and a human key (`KAN-7`, case-insensitive); both
work everywhere a ticket is addressed. Columns, priorities, the key prefix and
the done column are configuration (`kanban::config::info` prints the live
values), and the default board is `backlog`, `todo`, `in_progress`,
`in_review`, `done`.

A ticket has at most one parent (a subtask), one project and one release,
independent of each other. A parent's `progress` counts only children in the
`done_status` column (read it from `kanban::config::info`; `in_review` is not done), over
the children not in the `canceled_status` column: move a ticket that will not be done there.
Ticket views and project and release lists expose the derived
`open_questions` count. Questions are append-only comments mirrored from the
harness through `Comment.question` and its answer reply's `Comment.answer`;
the worker never writes a `needs you` pill for them. Projects may carry
validated `repos` as `owner/name` strings.

A project has **milestones**: its steps, in order, each with the day it is
due. A ticket is in none, one or several milestones of its project. What done
means is the ticket's `criteria`, one line each, marked met one by one with a
proof. An agent at work keeps a **plan** on the ticket (the steps it will take,
and what it is doing now) so a person sees how far it is without asking.
A ticket can say that it comes **after** others, of any project: its card then
shows what it waits for.
A column has a **stage** (`todo`, `doing`, `review`, `done`, `canceled`), what
it means whatever its name; reads return it.

Tickets are never removed by an agent: a finished ticket is moved to
`in_review` or `done`, and a human soft-deletes from the console's ticket
screen (the row stays on disk with `deleted_at` set). Writes take an `actor`
and comments an `author`; pass your own agent-profile id in both, because the
comment filters below key on exactly that string. **If you run outside iii**
(Claude Code, Codex, any agent that calls with `iii call`), also pass
`session_id` on every write: this conversation's iii session id, which you read
once with `printenv III_SESSION_ID || true` and write out. By it a person sees
which conversation works on the ticket, and what it is doing, when iii runs that
conversation; one iii doesn't know is only linked. Don't put the
variable itself in the command: a command with one may ask the person every
time. It printed nothing: leave it out. Inside iii your turn already says it.
The worker also injects a
board, a ticket, a releases and a projects page into the console.

There can be a second board, a team's, on another engine (`remote` in
`kanban::config::info`). You work on the one of this machine unless a ticket is
on the team's: a call that names a ticket, project, release or milestone goes
where that is, one that names none is about this machine's board
(`kanban::overview::get` too), and `board: "team"` asks for the other. A ticket
of the team's carries `board: "team"`. There `user` is still the person you work
for, a teammate has a name (`kanban::member::list`),
and `owner` / `assignee_owner` say whose agent a profile id is: two people can
both have a `tech-lead`. Everybody on the team reads what you write there. File
work on the team's board only when the person asks for it; they move projects to
it. A call that fails with `TEAM_BOARD_UNAVAILABLE` was not queued: tell the
person, and read the ticket before you repeat a write.

## When to Use

- A feature is being planned, dispatched to other agent profiles, or reviewed,
  and the plan must outlive the chat session.
- You were dispatched onto a ticket and must claim it, report on it and hand
  it off where the reviewer will see it.
- You need to react to a human's or another agent's comment on one ticket
  without polling.
- You made a material choice without asking a person and need to preserve it
  in the card's decision log.
- The console should show a board or a ticket beside the conversation.
- Someone asks how a project goes, when it lands, what waits for a person or
  who works on what: `kanban::overview::get` answers it in one read.

Pills are small badges another worker pins on a ticket, shown on the card and
the ticket page: `pills: [{ "icon": "calendar", "text": "Fri 17:00" }]` on
`ticket::create` or `ticket::update` (`icon` is a lucide icon name; the list
replaces the set, `[]` clears it). Use them for what the board does not model
itself: an alarm, a source system. The day a ticket is due is its `due_at`.

## Boundaries

- Not a general task queue or a durable job store; use `queue` for work that
  must be executed, and the board for work that must be planned and reviewed.
- No author arg on `kanban::on-change`; observe `kanban::on-comment` with
  `exclude_author` for a feedback loop that must not be notified of your own posts.
- Deleting and restoring tickets is the human's action; agents move tickets.
- Creating, shipping or archiving projects and releases, and converting a
  label into one, are console actions; agents list them and file tickets under them.
  The one exception is the deepwork or workflow orchestrator, which creates its run's project.
- Agents create milestones, change them and put tickets in them. Completing,
  reopening or deleting one is a person's: say it is ready and stop. So is how
  many agents work on a project (`kanban::project::agents`).
- Agent profiles are resolved through `iii-directory` (with the configured
  agents folder as the fallback); this worker does not create profiles.
- The harness owns live question state. Agents ask from a root session with
  `harness::ask`; only a person calls `kanban::question::answer`, on the
  machine the asking agent runs on.

## Comment discipline

Treat comments as a decision and handoff log, not an execution trace. Comment
for a material scope/acceptance decision, a new actionable blocker, a review
rejection with evidence, or a consolidated final handoff. Ask a person through
`harness::ask`; its question and answer are mirrored here automatically.
Do not post each function call, dispatch, phase start/end, successful check or
internal retry. Keep technical progress in session traces, state results or
the evidence artifact; status changes already appear in activity.

Read existing comments before posting, deduplicate unchanged facts, and
consolidate same-turn facts with outcome, evidence reference and next action.
A blocker warrants another comment only when something material changes.
For delegated multi-phase work, leaves use the assigned result channel and
the ticket owner consolidates the handoff. Preserve required reports and
human decisions; fewer comments must not hide failures or open questions.

Ask from a root session with `harness::ask`, including `about.ticket`,
`about.why` and the recommended option when the work is on a card. A sub-agent
reports its question as blocked to its parent, which asks the person. Keep
working where the answer is not needed, and withdraw an obsolete question with
`harness::ask::withdraw`. A run-health problem that prevents progress calls for
a `run_health` question with an expiry default instead of ending blocked.

Record a material choice you made alone with `kanban::question::record`, using
your agent profile as `recorded_by`. Name the card key in the title or branch
of every pull request for that card so the control plane can link it.

## Functions

- `kanban::config::info` — resolved settings: board file path, columns, `done_status`, `canceled_status` (null when the board has none), priorities, key prefix, agents folder, and `remote`, the team board in use (null for the local one).
- `kanban::overview::get` — how the projects go: counts, pace, the day each is due and lands, its state (`late`, `early`, `on_time`, `quiet`), its milestones, what waits for a person, who works and what was done. `project` for one, with its tickets; `zone` for whose days; `agents` to see when it would land with that many.
- `kanban::board::get` — every column with its ticket summaries and their `total`, plus `done_status`, `projects`, `milestones` and `releases` with their counts; `statuses`, `updated_since`, `limit` and `compact` keep the read small, `offset` pages a long column, and `parent_id`, `project_id`, `release_id` and `milestone_id` narrow it (`""` means none).
- `kanban::ticket::create` — create a ticket (title, description, `criteria`, status, priority, assignee, labels, pills, `due_at`, actor); `parent`, `project`, `release` and `milestones` file it as a subtask or under a project, a release or milestones; `after` lists the tickets it comes after, by key.
- `kanban::ticket::get` — one ticket with comments and activity, by uuid or key, plus its `parent`, its `children` and a `progress` count, the tickets it comes `after` and the ones that come after it (`waited_by`), each with its `status`, its `stage` and `done` (nobody waits for it any more: done or canceled). The activity is bounded: all comment entries plus the newest 50 others (`activity_total` is the real count), and long changed texts (description edits) are cut with a `[truncated, N chars; ...]` marker; `kanban::activity::list` has the full history.
- `kanban::ticket::lookup` — confirm up to 100 keys in one call (case-insensitive): the tickets that exist with canonical key, title, column and its label, priority, assignee and `created_at`, and `missing` for the rest (a deleted ticket is missing unless `include_deleted`).
- `kanban::ticket::list` — ticket summaries in board order, narrowed by column, assignee, `updated_since`, `parent_id`, `project_id`, `release_id` or `milestone_id`, by `stages`, and by `needs_you` (what waits for a person); `sort` orders them; `offset` and `limit` page them (`total` counts every match); `compact` rows for catch-up reads.
- `kanban::ticket::links` — the tickets one ticket mentions and the tickets that mention it, by key in title, description or comments; summary rows, by uuid or key.
- `kanban::ticket::update` — change title, description, status, priority, assignee, labels, pills, `due_at`, `parent`, `project` or `release` (a string sets, `null` clears, absent leaves it); `milestones` sets them all, `add_milestones` / `remove_milestones` change some (`add_subtasks: true` takes its subtasks along); `after` sets the whole list of tickets it comes after (at most 10, `[]` empties it, a circle is refused), `add_after` / `remove_after` change some; `criteria` replaces the whole list, and one with other words is a new one, not met; `add_labels` / `remove_labels` edit the current labels (ASCII case ignored, applied after `labels`, remove before add) so concurrent label edits do not overwrite each other. A patch that changes nothing records and fires nothing. Pass `if_unchanged_since` (the `updated_at` you read) when you rewrite a title, a description or the criteria: `EDIT_CONFLICT` means somebody changed it after that and nothing was written; read it again and work from their text. A deleted ticket's other fields can be edited, but its status cannot be changed: restore it first.
- `kanban::ticket::claim` — take a ticket before you work on it: assignee and `in_progress` (or `status`) in one write. `ALREADY_CLAIMED` says who has it, since when and in which session: leave it to them, or pass `take_over` when that work has stopped. `TICKET_CLOSED`: it is done, canceled or deleted. Claiming what you hold changes nothing.
- `kanban::ticket::move` — move a ticket to a column and position (the board drag and drop); moving to where it already is changes nothing, and a deleted ticket cannot be moved.
- `kanban::ticket::criterion` — say one criterion is met, with the proof (`"12 tests pass"`, or `{ text, link }`), or take it back with `met: false`; by its id or its words.
- `kanban::ticket::plan` — `steps`, what you will take on this ticket, each with a `state` (`todo`, `doing`, `done`), and `doing`, what you are doing now in a few words; `doing` alone changes only the words.
- `kanban::ticket::delete` / `kanban::ticket::restore` — soft delete and undo; human actions. Deleting a deleted ticket or restoring a live one changes nothing.
- Writes (`ticket::create` / `update` / `move`, `comment::create`) return the whole ticket; pass `compact: true` to get only its compact row (key, title, status, priority, assignee, comment_count, open_questions) when you don't need the rest.
- `kanban::comment::create` — comment or reply (`parent_id`); replies stay one level deep.
- `kanban::comment::list` — comments filtered by author, excluded author, root only, or since a timestamp.
- `kanban::activity::list` — one ticket's timeline oldest first, or, without `ticket_id`, board-wide activity newest first; optionally narrowed by type or time.
- `kanban::question::answer` — forward a person's structured answer or dismissal to the harness question mirrored on a ticket.
- `kanban::question::list` — page question comments and their derived state, optionally narrowed by state, project or release.
- `kanban::question::record` — append a material question and its answer together when an agent made the choice without asking.
- `kanban::sessions::links` — which agent sessions changed which tickets (first and latest change, how many, the latest kind and turn), by project, ticket, session, or up to 50 sessions at once (`session_ids`: a conversation and its subagents). Each change records the session of the agent turn that made it.
- `kanban::sessions::project` — the project a conversation works on (the one of the ticket it wrote on last), with its milestones, the ticket it is on and `more`; `null` when it wrote on none. The iii app shows it beside the conversation: you have nothing to do for that but to write on your tickets as you work.
- `kanban::agent::list` — assignable agent profiles and their ids.
- `kanban::member::list` — who works on a board (`board: "team"` or `"local"`): the `id` to use as `assignee`, name, and whether they are connected. `team: false` means only the person of this machine.
- `kanban::inbox::list` — what waits for the person of this machine on either board: assignments, questions, mentions, replies, comments. What they have read is theirs to say (`kanban::inbox::read`).
- `kanban::backup::list` — the copies of this machine's board. Making and restoring one are human actions.
- `kanban::team::setup` / `kanban::team::join` / `kanban::team::leave` / `kanban::team::share`, `kanban::member::invite` / `kanban::member::remove`, `kanban::board::rekey` — sharing a board and moving work to it; human actions, refused with `PERSON_ONLY` in your turn, like making and restoring a backup. Ask the person; do not look for another way.
- `kanban::project::list` — projects with status, totals, `open_questions` and per-column counts; `include_archived` adds the archived ones.
- `kanban::milestone::list` / `kanban::milestone::get` — milestones with their counts, state (`planned`, `active`, `ready`, `completed`) and days (start, due, lands); `get` adds its tickets. By id, or by name with `project`.
- `kanban::milestone::create` / `kanban::milestone::update` — a new step of a project (`name`, `target_at`, `after`), or another name, date or place (`order`).
- `kanban::milestone::complete` / `kanban::milestone::reopen` / `kanban::milestone::delete` — human actions; `complete` needs `move_open_to` when tickets are not done.
- `kanban::project::agents` — how many agents work on a project at once; human action.
- `kanban::release::list` — releases with derived status (planned, active, released), totals, `open_questions`, counts and a per-project breakdown.
- `kanban::project::create` / `kanban::project::update` / `kanban::project::archive` / `kanban::project::restore` — manage projects, including optional `owner/name` repositories; human actions.
- `kanban::release::create` / `kanban::release::update` / `kanban::release::ship` / `kanban::release::reopen` / `kanban::release::delete` — manage releases; `ship` needs `move_open_to` when tickets are not done; human actions.
- `kanban::label::convert` — turn the tickets carrying a label into a project, a release or a milestone, with `dry_run` buckets; human action.

A subtask has one level: the parent must be live and have no parent, and a
ticket with live children cannot get one. Attaching or detaching writes an
activity line on both tickets. A subtask does not inherit its parent's project
or release; pass them. A project or release is addressed by id or name; an
archived project refuses new tickets, a released release still accepts them.
A milestone takes only tickets of its project: one of no project gets the
milestone's, and one that changes project leaves its milestones.

When you split work into tickets, say what comes after what with `after`, so a
person sees at a glance what can start and what waits:
`kanban::ticket::create { "title": "Refuse a payload older than 5 minutes", "after": ["KAN-58"], … }`.
It only informs: a ticket that waits can be moved, assigned and dispatched like
any other.

A user may mention a ticket in chat as `@kanban(id="<uuid>")`; the message
then arrives with a `<mentions>` block carrying the ticket's summary and the
pre-verified `kanban::ticket::get` call. To point the user at a ticket in a
reply, write `@kanban(id="<uuid>")` with the `id` a function returned — the
console renders it as a ticket pill. Projects and milestones work the same way:
`@kanban-project(id="<id>")` and `@kanban-milestone(id="<id>")`. (The
`kanban::mention::*` functions serve the composer and that block, and
`kanban::project::options` and `kanban::milestone::options` the form of a
widget in the iii app; they are internal.)

## Observing the board

Observe `kanban::on-comment` when a session or function should run every
time someone comments on one ticket — the reviewer's answer after a hand-off,
a human's reply, another agent's note — without re-reading the board.

Reach for it when:

- You reported on a ticket and moved it to `in_review`, and the rejection or
  acceptance must reach you after your turn ended.
- You dispatched a ticket to another profile and its report arrives as a
  comment.

If you only need the comment you just wrote, use the return value of
`kanban::comment::create`; observe only when a *different* author should notify
you. Mirrored and recorded questions use these same existing
`kanban::on-comment` and `kanban::on-change` events. `kanban::on-change` is the board-wide sibling: the worker calls it on
every event (`ticket.created`, `ticket.updated`, `ticket.moved`,
`ticket.deleted`, `ticket.restored`, `comment.created`) with the whole
ticket, selected by ticket and event name only, and it is the right function
for keeping a view in sync or for a done-watch on `ticket.moved`. Besides
`ticket_id` and `events` its args take `parent_id` (the parent and any of its
children), `release_id` and `project_id` (tickets in that release or project,
and the change that moves one out of it). No event is sent for a ticket when one
it comes after is done: observe that one. Three events come only when `events`
names them: `ticket.progress` (a plan or a criterion changed, as often as every
minute, always with the ticket's summary), and `plan.updated` (a project, release
or milestone changed) and `working.updated` (who works did), which name no ticket.

### How to observe

From an agent session, `harness::observe` creates the observer; omit `target` to be
notified in this session. A worker calls `iii.observe` with its own handler as
the target.

```json
harness::observe {
  "function_id": "kanban::on-comment",
  "args": { "ticket_id": "KAN-7", "exclude_author": "<your profile id>", "ticket": "summary" },
  "once": false,
  "lifecycle": { "max_fires": 20, "expires_in_ms": 3600000 }
}
```

The args belong to the kanban worker. `ticket_id` or `parent_id` is required
(an observer with neither is rejected with `TICKET_OR_PARENT_REQUIRED`) and
matches the uuid or the key; `parent_id` covers comments on the parent or any
of its children, so one observer replaces one per child. `author`,
`exclude_author` and `root_only` narrow further. `"ticket": "summary"` on
either function delivers the board-card fields instead of the whole ticket
with its thread — the right choice for an agent that re-reads the ticket on a
notification. Writes call the functions; reads do not. Pair a standing observer with a
`cron::on-tick` check-in over `kanban::comment::list`. For the args and the
event shape, call `engine::functions::info` on the function (`args_format`,
`response_format`).
