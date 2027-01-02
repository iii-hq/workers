# slack, in iii

The `slack` worker written in the iii language: the same functions, settings, stored keys and messages as the Rust worker in
the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .
```

## What differs

- The `slack::*` functions take the arguments that the Rust worker describes, and refuse others. There, any other argument went
  on to Slack. `slack::call` takes every method with every argument.
- The answers of Slack are typed as JSON, and not as `ok` with more fields beside it.
- A WebSocket for other settings closes within a second.
- The worker reaches Slack's hosts only, through the proxy of its environment if there is one. `SLACK_HOSTS` names others. Where a token may go is decided
  here: to Slack's addresses, and to a stand-in on this machine only with `SLACK_ALLOW_LOOPBACK_API=1`.
- Slack does not hear the id of the worker that called. The Rust worker sends it along as `_caller_worker_id`.
- `tests/beside.py` compares both on a stand-in for Slack: `scripts/beside/calls.py slack`.

## What is not there

- `--manifest`.
- A `${NAME}` in the settings that the engine can not fill in from its own environment. The Rust worker then looks into its own.
  A field that is left blank is read from the worker's environment, as there.
- A test against a stand-in for Slack. The tests here are of the rules alone.
