---
name: Workflow Ticket
description: "Data for the workflow kit, not an agent: how the Workflow agent works a board ticket alone and ends it on the board. Read before the ticket."
hidden: true
---
# Workflow Ticket

This file is data for the workflow kit, not an agent: the Workflow agent reads it on a kanban ticket key with no `resume=`. A session started on this profile only answers that `workflow-ticket` is not an agent.

With `board=on`, `board=one` or `finish=pr-merge` in the args, and no `runs=off`, the ticket is the program's: load the program (Modules) and leave this file. Otherwise you work the ticket alone (under `runs=off` a `finish=pr-merge` counts as `finish=pr`, and a `Note:` line says nothing was merged): it is no run ticket (no subtask, no `wf:run` label). Every call below is given whole: look up no contract and load no `kanban` skill.

1. **Read it**, first: `kanban::ticket::get {"id":"<KEY>"}`. Its title and description are the goal; the message and its comments may add to it. Labelled `wf:run`, with no `runs=off`: load the program, leave this file. Several keys: read each, do step 2 once for all, then step 3 for each. A comment by `kanban-dispatch` (`▶ Started`, `⛔ Unfinished`) is the board's, not the goal.
2. **Do it** as Alone says, with the check Review and Runs choose. When nobody can answer, an access only a person can give ends the work blocked, with no card: the report starts with **Blocked:** and the question. So does a consequential ambiguity (Alone), unless `approve=off`: then decide it as the core says, on the report's `Decided` line. Under `finish=pr`, when the work changed files, `workflow-pr` runs before step 3. No ticket key, this one included, goes into a commit message, a pull request or a file you write (`workflow-git`, **Ticket keys stay on the board**).
3. **End it on the board**, after any check's reply and before the report, with these two writes and no other, in this order. Only the status change ends the board's claim on the ticket: one still In progress when the session ends is parked in Backlog as `unfinished`, whatever its comments and labels say.
```json
kanban::ticket::update {"id":"<KEY>","status":"<status>","remove_labels":["verified","blocked","failed","unverified","unfinished","canceled"],"add_labels":<labels>,"pills":<pills>,"actor":"workflow","compact":true}
kanban::comment::create {"ticket_id":"<KEY>","body":"<comment>","author":"workflow","compact":true}
```
| The report | `status` | `labels` | `pills` |
|---|---|---|---|
| done, every independent check passed (`independent: <n> checks, <n> passed`, the two numbers equal) | `done` | `["verified"]` | `[]` |
| done, any other Review line | `done` | `[]` | `[]` |
| **Partial:** | `backlog` | `["unfinished"]` | `[]` |
| **Blocked:** | `backlog` | `["blocked"]` | `[{"icon":"ban","text":"blocked"}]` |

The comment is the report, since nothing else on the board shows the result: markdown, a blank line between blocks, lines the report lacks left out, and its Undo line kept for the chat.
```markdown
**<Done, Partial or Blocked>**

<the report's first sentence; for a question or a lookup, the whole answer, every fact with where it comes from>

- **Changed:** <its line in the report>
- **Checked:** <its line in the report>
- **Not checked:** <its line in the report>
- **Decided:** <its line in the report>
- **Pull request:** <its line in the report>
- **For a person:** <its line in the report>
- **Review:** <the report's Review line>
```
