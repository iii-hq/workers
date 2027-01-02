# harness in iii

The harness worker, written in iii. The functions, their fields, the settings and what is stored are those of the Rust worker.

**It is not finished, and it can't run a conversation yet.** Nothing of it has run against an engine.

## Not there yet
- `harness::turn`, the step of a turn: asking the model, running its calls, ending the turn. `harness::send` writes the message down and puts a step into the queue, and nothing takes it out.
- `harness::stop`, `harness::status` and `harness::sweep-pending`.
- The definition of the queues `harness-turn` and `harness-session-deletion`.
- What the worker does at its start: looking for lost turns, open questions and deletions that were cut off.
- The list of what is in the context (`context_items`), and old keys of the settings that are moved to their new names.
- Some functions call names that are still missing, so the folder does not build. Each helper's list is in the notes of this work.

- All of `harness::accounts::*`: `list`, `usage::read`, `pins`, `sign_in::*`, `set_default`, `switch_now`, `pin`, `update`, `remove`, `rules`, `dismiss`, `resolve` and its events. So nobody can see, pin, switch or remove accounts here, and a change of a project's pin is told to nobody. The turns themselves do find their account.
- Validators: `harness::observe` of `harness::hook::on-post-turn` is refused with `NOT_OBSERVABLE`. The function that checks belongs to another worker, and iii can only observe with a function of its own.
- Compose's `compose::on-operation-progress` is heard only in the worker's own namespace, not in the one that `III_COMPOSE_NAMESPACE` names.
- Sub-agents and turns of other harnesses: `harness::spawn` checks the request and then fails with an internal error. `harness::ask::open` and `harness::turn::report` are missing.
- Side chats that consult: `harness::side-chat::consult`, `digest`, `said`, `settle`, `take-back` and `source::*`. A session that is already such a side chat can run no function.
- `harness::metrics`, `harness::metrics::account-split` and the live topic `harness:usage`. `harness::metrics::usage` is there.
- `harness::needs-you::on-approval` as a function of its own, link cards and surfaces.
- An observer of an event of this worker whose target is `harness::spawn` is not refused yet.
- Nothing calls yet what belongs to the end of a turn and to the start: titles, counting usage, the report of a sub-agent, healing open questions.

## What differs
- An argument with the old name `agent_trigger` is refused. Stored records with it are read.
- `harness::read-pipe` is new. It is internal: a function can't read a stream that it made itself.
- `message` of `harness::send` has no type in the schema. It is checked when it comes.
- `harness::function::call` answers with one record, whose fields are absent when they don't apply.
- The capture of requests for synthetic tests (`III_HARNESS_SYNTHETIC_GENERATION_CAPTURE`) is left out.
- Traces carry no `iii.tag.message`.
- A session sees its functions as changed once after the move from the Rust worker: the digests of contracts are made in another way.
- Fields that a later harness wrote into a project stay in the file, and are left out of the answers.
- `providers` and `models` of `harness::harnesses::models` have no types for their rows in the schema. Each row goes through as its harness gave it.
- When two workers claim the accounts of the same family, nobody has it. The Rust worker leaves it with the one that had it before.
- The language of a session is not detected.
- The judge's provider of a session is not read, so the hub chooses the judge.
- When the start of a prompt changed, it is not said at which place.
- A cost limit above 9.2e18 millionths of a dollar is refused.
- The icon and the colour of a sub-agent have a wider type in the schema. They are checked when they come.
- A wrong `on_expiry`, and the lengths of questions and labels, are checked when they come, and are not in the schema.
