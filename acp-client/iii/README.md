# acp-client in iii

Runs agents that speak the Agent Client Protocol as harnesses of the chat. Each enabled agent has its functions under `acp-<agent>::harness::*` and `acp-<agent>::task`, and `acp-client::agents::*` lists and checks them. Settings, ids, texts, limits and what is stored are those of the Rust worker, so both read each other's state.

The agents run through `shell::program::*`, on the computer of the shell worker. Files and folders are looked at there as well. The pages come from `ui/`: `build.sh` copies what `ui` builds.

## What is missing

- Pictures in an agent's reply or in the result of a tool. A line names each of them.
- Cards of an agent's own sub-agents. The worker does not offer that capability, and drops what comes for other sessions.
- A conversation with limits (`limited`) does not run, as the worker does not read the agent's own rules yet, which could go past the limits. `describe` therefore has no `limits`. With `unheld` it runs, in the mode that asks.
- `sign_in::*` and `sign_out` fail. `can_sign_in` and `can_sign_out` are always false.
- A stop waits for `harness::handoff::render` to answer, 15 seconds at most.
- Windows.

## What is different

- A stop that comes while attached files are fetched takes hold when all of them are there or given up, and not between two pieces.
- The name of an attached file goes into the text as it is stored. The original composes its accents first (NFC).
- Attached files are written by the shell worker, in the cache folder of its user.
- A path with a control character in it is never in the folder of the level `edits`: the person is asked.
- Whole numbers in a form are exact up to 64 bits, and the bounds are compared as floating point numbers.

Checked and tested with its own tests. It has not run with an engine or with a real agent.
