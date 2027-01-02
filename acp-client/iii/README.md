# acp-client in iii

Runs agents that speak the Agent Client Protocol as harnesses of the chat. Each enabled agent has its functions under `acp-<agent>::harness::*` and `acp-<agent>::task`, and `acp-client::agents::*` lists and checks them. Settings, ids, texts, limits and what is stored are those of the Rust worker, so both read each other's state.

The agents run through `shell::program::*`, on the computer of the shell worker. Files and folders are looked at there as well. The pages come from `ui/`: `build.sh` copies what `ui` builds.

## What is missing

- A stop waits for `harness::handoff::render` to answer, 15 seconds at most.
- Windows.

## What is different

- A stop that comes while attached files are fetched takes hold when all of them are there or given up, and not between two pieces.
- The name of an attached file goes into the text as it is stored. The original composes its accents first (NFC).
- Attached files are written by the shell worker, in the cache folder of its user.
- A path with a control character in it is never in the folder of the level `edits`: the person is asked.
- The shell worker runs 64 programs at once, for all workers together. An agent that is started past that fails with a message that says so.
- Whole numbers in a form are exact up to 64 bits, and the bounds are compared as floating point numbers.

## Tests

`iiic test` runs its own tests. `python3 ../../scripts/beside/calls.py acp-client` makes the same calls to the Rust worker and to this one, each on an engine of its own with the released state and session workers, and compares every answer, what the harness is told, what is stored and what the agent receives. The agent is `fake-acp-agent`, which plays scripts. It has not run with a real agent.
