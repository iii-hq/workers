# The harness in iii

The harness worker, designed anew in the iii language. It is not finished: the turn loop is here, and today's harness stays in
use until the rest is. The design says what comes next.

What is here: `harness::send`, `status`, `stop`, `edit_queued`, `unqueue`, `todo`, `set-description`, `compact`, `chat-settings::get` and `set`,
`autocompact::log` and `models`, the internal `harness::turn`, and the events `on-ready`,
`on-turn-started`, `on-turn-completed`, `on-message-queued` and `on-compaction`. Options of `send` that belong to later parts are not read yet.
22 of the 58 integration scenarios pass: INT-001, 002, 003, 010, 012, 022, 023, 033, 034, 035, 036, 039, 040, 043, 045, 049, 056, 057, 058, 059,
079 and 080.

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
- A long conversation goes on from a summary of its older part. `src/window.iii` reads from the latest summary on and nothing before it.
  `src/compact.iii` makes one: when somebody asks (`/compact`), when a turn ends past its threshold, or in a step that would not fit. Once the
  reply is there, nothing that goes wrong with a summary fails the turn, and a stop ends only the summary.
- The names of attached files, the list of steps and the description stay when their messages are summarised.
- Locks and mailboxes inside the process only save waiting. Nothing relies on them for order.

`sh build.sh` builds it, and `iiic test .` runs the tests of the parts. `node tests/limits.mjs <engine> <workers>` tests what a
conversation may touch on a real engine. `node tests/swap.mjs <engine> <workers>` replaces the harness in the middle of a turn on a real engine: while the model answers, while a call runs, with a stop, and with the old one killed.
`node tests/compact.mjs <engine> <workers>` tests compaction there: on command, stopped, with the harness killed, with a summary that fails, and in
the middle of a turn. These three need `effects/build/effects`.
Not here yet: the autocompact setting of a project (the conversation's own and the global one are), titles that the harness gives after the first
turn, and the exact token counts of a provider for each part of the context (the total that decides is the billed one).
`src/language.iii` finds the language of a text. It is the port of the `whatlang` library from `harness/iii`, with its data.
