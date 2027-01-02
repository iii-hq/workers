# identity, in iii

The `identity` worker written in the iii language: the same 12 functions, event, settings and files as the Rust worker in the
folder above, which stays the one that is released.

**It does not start yet.** `start` refuses, with an error that says what is missing, because without these it could not keep a
team safe:

- Functions that nobody can observe. Through `rbac-proxy` a member may observe what they may call, so every member could read
  the tokens of all from `identity::team::call`.
- The baggage of a call. `PERSON_ONLY` refuses an agent that calls through another worker by it. The mark in the metadata
  (`__harness_session`) is looked at already.

What else is not there yet:

- The call to a team on another engine, `call_server` in `src/others.iii`. So `join`, `leave`, and `server` in the other
  functions answer with an error that says so, and change nothing.
- `--config` for the first settings.

What differs:

- A change of `data_path` takes effect at the next start.
- `identity::team::call` and the events say less in their schemas: the answer is any JSON, and not one of five records.
- An error about a request that does not fit, or a file that does not read, does not say at which place.
- A `team.json` that somebody wrote by hand has to have `members`, `invites`, and `admin` and `machines` of each member. The
  Rust worker always writes them.

```bash
iiic check .
iiic test .
```
