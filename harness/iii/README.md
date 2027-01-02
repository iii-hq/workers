# harness in iii

The harness worker, written in iii. The functions, their fields, the settings and what is stored are those of the Rust worker.

**Nothing of it has run against an engine yet.** The whole folder checks clean and its own tests pass. Calls to other workers were written and never made.

It needs an `iiic` in which `observe(.., to: some_text)` can name a function of another worker. An older one stops at `observers.iii`.

## Not there
- The live topic `harness:usage`, its rows in `harness_usage`, and the setting-up of both. `harness::metrics`, `harness::metrics::usage` and `harness::metrics::account-split` are there.
- Old keys of the settings (`provider_identity_prompt`, `permissions`, `providers`, `expose: agent_trigger`, a `router_timeout_ms` of 620000) are not moved to their new names. The settings are read before any function of this worker runs, and a name that is not known ends the worker. Bring the settings up to date with the Rust worker first.
- The capture of requests for synthetic tests (`III_HARNESS_SYNTHETIC_GENERATION_CAPTURE`).
- The language of a session is not detected.
- The `build` of the worker that answered is not written into the origin of a reply.
- The guard of a deletion asks for the record each time. The Rust worker remembers for two seconds that a session lives.

## What differs
- An argument with the old name `agent_trigger` is refused. Stored records with it are read.
- `harness::read-pipe` is new. It is internal: it reads the stream that a reply comes in.
- `message` of `harness::send` has no type in the schema. It is checked when it comes.
- `harness::function::call` answers with one record, whose fields are absent when they don't apply.
- Traces get `iii.session.id`, `iii.message.id` and the `iii.tag.*` of a step as baggage. The span of the step itself does not carry them as its own attributes.
- A session sees its functions as changed once after the move from the Rust worker: the digests of contracts are made in another way.
- Fields that a later harness wrote into a project stay in the file, and are left out of the answers.
- `providers` and `models` of `harness::harnesses::models` have no types for their rows in the schema. Each row goes through as its harness gave it.
- When two workers claim the accounts of the same family, nobody has it. The Rust worker leaves it with the one that had it before.
- When the start of a prompt changed, it is not said at which place.
- A cost limit above 9.2e18 millionths of a dollar is refused.
- The icon and the colour of a sub-agent have a wider type in the schema. They are checked when they come.
- A wrong `on_expiry`, and the lengths of questions and labels, are checked when they come, and are not in the schema.
