# identity, in iii

The `identity` worker written in the iii language: the same 12 functions, event, settings and files as the Rust worker in the
folder above, which stays the one that is released.

What is not there yet:

- `--config` for the first settings.

What differs:

- A change of `data_path` takes effect at the next start.
- A call to a team on another engine goes over a connection of its own (`src/engine.iii`), which speaks the protocol of a worker.
  It may go to any machine; `III_IDENTITY_TEAM_HOSTS` narrows that to the ones named in it. A code of the other side that this
  worker does not know comes back as `invocation_failed`, with that code in its text.
- `identity::team::call` and the events say less in their schemas: the answer is any JSON, and not one of five records.
- An error about a request that does not fit, or a file that does not read, does not say at which place.
- A `team.json` that somebody wrote by hand has to have `members`, `invites`, and `admin` and `machines` of each member. The
  Rust worker always writes them.

```bash
iiic check .
iiic test .
```
