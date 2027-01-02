# The harness in iii

The harness worker, designed anew in the iii language. It is not finished: the turn loop is here, and today's harness stays in
use until the rest is. The design says what comes next.

What is here: `harness::send`, `status`, `stop`, `edit_queued`, `unqueue`, `todo`, `agent::extend`, `system-prompt::get`, the internal `harness::turn`, and the events `on-ready`,
`on-turn-started`, `on-turn-completed` and `on-message-queued`. Options of `send` that belong to later parts are not read yet.
17 of the 58 integration scenarios pass: INT-001, 002, 003, 010, 012, 022, 023, 027, 028, 033, 034, 036, 039, 040, 043, 050 and 056.

How it holds together:

- `src/next.iii` decides what a turn does next, from its record and nothing else. An ordinary step, a stop and a restart take the
  same path.
- The `queue` worker keeps the steps of a conversation in order, and the `state` worker holds the record. Each write replaces only
  what was read (`state::compare-and-set`), and each run of a step signs the record. So two harness processes can overlap: the one
  that lost a step can write nothing more.
- What is written twice has the same id, so a crash in the middle repeats a write and changes nothing. A call that may have run is
  closed as interrupted.
- The worker `effects` says which calls of a step can run side by side and which may run twice. Results keep the order of the calls.
  A call that only looks runs again after a crash. Without that worker every call runs alone and once, as today.
- The engine holds a call to the limits of the conversation. A refusal tells the model what the limits lack, and which functions work
  on the same things within them.
- A conversation takes its agent profile when it begins and keeps it (`src/agents.iii`). `functions_policy` is a ceiling: every later send is
  held to it. A pattern that can't be held, such as one with `{a,b}`, allows nothing.
- The system prompt has what all conversations of a profile share in front (`src/prompt.iii`), and is never rewritten, apart from
  `harness::agent::extend`. When a preloaded contract (`src/preload.iii`) or a skill (`src/skills.iii`) changes, a notice says so once.
- Locks and mailboxes inside the process only save waiting. Nothing relies on them for order.

`sh build.sh` builds it, and `iiic test .` runs the tests of the parts. `node tests/limits.mjs <engine> <workers>` tests what a
conversation may touch on a real engine. `node tests/swap.mjs <engine> <workers>` replaces the harness in the middle of a turn on a real engine: while the model answers, while a call runs, with a stop, and with the old one killed.
`node tests/agents.mjs <engine> <workers>` tests agent profiles, their prompt, and what a conversation hears when something in it changes.
`src/language.iii` finds the language of a text. It is the port of the `whatlang` library from `harness/iii`, with its data.
