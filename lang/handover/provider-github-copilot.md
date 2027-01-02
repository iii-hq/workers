# provider-github-copilot

## A function that nobody may observe (security)
The same as in `llm-router.md`. What for: `login::start` gives GitHub's device code and `login::poll` takes it, and it can be
turned into the GitHub token. The Rust SDK has `.observable(false)`.

    export fn login_start as "login::start"(): Device unobservable { .. }

Meanwhile: the code stays in the worker, and the caller gets a name for it (`Devices` in `src/login.iii`).

## A folder inside of a folder from the environment
The same as in `provider-openai-codex.md`. What for: `$HOME/.config/github-copilot` and `$HOME/.pi/agent`.
Meanwhile: the worker may read all of `HOME`.

## The shared files of `provider-openai/iii`
- `declare()` in `router.iii` does not see the failure of its call: see `provider-openai-codex.md`. Here `declare()` catches it
  at the call and gives what is wrong.
- `line.iii` has no limit for a line that never ends its event. The worker in Rust stops at 1 MiB with `upstream sent no SSE
  frame boundary within 1 MiB`.
