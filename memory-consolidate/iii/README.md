# memory-consolidate, in iii

The `memory-consolidate` worker written in the iii language: the same functions, settings, routes, prompts and entries in the
state worker as the Rust worker in the folder above, which stays the one that is released. All five tiers are there. Each of the
two goes on where the other stopped.

```bash
iiic build .
iiic test .
tests/run.sh    # whole passes, with a memory, a state and a router that only play their parts
```

What is not there yet:

- `--config` for the first settings, and `--manifest`.
- The log line that says whether the cron heartbeat is active. The look at each half hour is there, as in the other one.

What differs:

- An error about a reply of a model, a record or a request that does not fit has the words of iii, not those of serde.
- A reply of a judge with a `null` where a text or a list may be left out reads as left out.
- A model that gives no reason for an action loses that action. In the other one the whole batch is asked again.

It was never run against an engine or a model.
