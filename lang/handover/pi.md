# pi

1. **Baggage for what one call does here**: 1 in `claude-code.md`, the same. `pi::run`, `pi::task` and each event of the terminal put
   `iii.session.id`, `iii.message.id`, `iii.tag.kind`, `iii.tag.message`, `iii.tag.display_name` on all that they call. Now: no marks.
2. `run`, `start` and `task` have the same arguments, written out three times: see `codex.md`.
3. Waking a loop: see `codex.md`. `ask_live` in `talk.iii` looks every 20 ms for an answer.

## Needed of ide (shell::program)
- The input stays open until `end: true`, and a `write` for a program that has ended fails.
- The answer of `shell::program::status` is read as `{ running: Bool }`, and an unknown program as an error whose code holds `not_found`.

## Looks like a fault in the original
- `total_cost_usd += stats.cost`: pi counts the cost of the whole session, earlier turns too, so a second turn adds the first again. Kept.
- `AuthStorage.create(agentDir)` takes the path of a file, and gets a folder: with `defaults.agent_dir` set no login is found.
- After a turn the record holds the model without its provider. The next turn warns that it is not "provider/modelId" and passes none.
