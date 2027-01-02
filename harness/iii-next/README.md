# The harness in iii

The harness worker, designed anew in the iii language. It is not finished: the turn loop is here, and today's harness stays in
use until the rest is. The design says what comes next.

What is here: `harness::send`, `status`, `stop`, `edit_queued`, `unqueue`, `todo`, `ask` with `answer`, `dismiss`, `withdraw` and `list`,
`function::resolve`, `limits::get`, `always` and `forget`, `hooks::list`, the internal `harness::turn`, the six hook points, and the events
`on-ready`, `on-turn-started`, `on-turn-completed`, `on-message-queued`, `on-ask` and `on-ask-settled`. Options of `send` that belong to later parts are not read yet.
18 of the 58 integration scenarios pass: INT-001, 002, 003, 010, 012, 022, 023, 033, 034, 036, 037, 038, 039, 040, 043, 047, 056 and 081.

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
- What waits on a person is a card (`src/ask.iii`). An open card is in the record of its conversation, so an answer and what follows from it,
  the next message or the release of a held call, are one write. The scope `harness_ask` shows all cards, also those that are over.
- A call passes the hooks first and then the limits that ask (`src/approve.iii`). Whoever held a call once is not asked about it again.
  A policy without `ask` or `ask_each`, and no hook that holds: nothing waits for a person. What is beyond `allowed_effects` is refused
  by the engine, without a card.
- A call that makes others (`fp::pipe`, a schedule, a command that uses `iii`) counts as the strictest of them. What can't be read asks.
- No call that comes from a turn through the mesh can answer a card: the turn's id goes along with every call as baggage. A shell command
  that starts `iii` itself has none, so such a command asks the person where limits ask. The record is in a public scope of `state`, and
  only under limits that ask does the harness keep agents from writing there.
- Locks and mailboxes inside the process only save waiting. Nothing relies on them for order.

`sh build.sh` builds it, and `iiic test .` runs the tests of the parts. `node tests/limits.mjs <engine> <workers>` tests what a
conversation may touch on a real engine. `node tests/swap.mjs <engine> <workers>` replaces the harness in the middle of a turn on a real engine: while the model answers, while a call runs, with a stop, and with the old one killed.
`node tests/cards.mjs <engine> <workers>` tests cards and hooks there, also with the harness killed while a card is open.

Not here yet, of cards and hooks: `ask::open` and `ask::relay` for the cards of other harnesses, `limits::check` for their shells, the Needs-you
index, `function::call`, the move of the working folder by a `post_call` hook, and the folder grants of `function::resolve`, which are
not read.

`src/language.iii` finds the language of a text. It is the port of the `whatlang` library from `harness/iii`, with its data.
