# Changelog

## Unreleased

### Added

- **The project beside its conversation.** `kanban::sessions::project { session_id }`
  says which project a conversation works on, by what it wrote, on this machine's
  board or the team's, and `kanban::sessions::on-project-changed` when to ask again.
  The iii app shows it in the Context of the conversation, with catalogue 10.
- **A change says whether its conversation is known.** `session_known` in the activity
  and in a plan: the harness told it. A `session_id` that a call says is the caller's
  word, and doesn't count for the project of a conversation that has known ones.
- **`team-sessions.json`** in the data folder, on a machine with a team's board open:
  the ids of the conversations that wrote there from this machine, and nothing else of
  them, so that the team's board is asked about no other. It keeps the last 2,000, of
  the team that is open. Deleting a conversation doesn't take its id out, as it doesn't
  from the history of the tickets.
