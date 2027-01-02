# The harness in iii

The harness worker, designed anew in the iii language. It is not finished: the turn loop is here, and today's harness stays in
use until the rest is. The design says what comes next.

What is here: `harness::send`, `status`, `stop`, `edit_queued`, `unqueue`, the internal `harness::turn`, and the events `on-ready`,
`on-turn-started`, `on-turn-completed` and `on-message-queued`. Options of `send` that belong to later parts are not read yet.
Functions reach the model each as a tool of its own; the single `agent_call` comes with the next part.

How it holds together:

- `src/next.iii` decides what a turn does next, from its record and nothing else. An ordinary step, a stop and a restart take the
  same path.
- The `queue` worker keeps the steps of a conversation in order, and the `state` worker holds the record. Each write replaces only
  what was read (`state::compare-and-set`), and each run of a step signs the record. So two harness processes can overlap: the one
  that lost a step can write nothing more.
- What is written twice has the same id, so a crash in the middle repeats a write and changes nothing. A call that may have run is
  closed as interrupted.
- Locks and mailboxes inside the process only save waiting. Nothing relies on them for order.

`sh build.sh` builds it, and `iiic test .` runs the tests of the parts. `node tests/swap.mjs <engine> <workers>` replaces the harness
in the middle of a turn on a real engine: while the model answers, while a call runs, with a stop, and with the old one killed.
`src/language.iii` finds the language of a text. It is the port of the `whatlang` library from `harness/iii`, with its data.
