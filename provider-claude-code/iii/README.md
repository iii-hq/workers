# provider-claude-code in iii

The Messages API half is whole: models, streaming, token counting, the router and the accounts of `tmux`. Of the Chat harness only the functions that need no turn are there, so the worker can not take the place of the original for the harness yet.

## What is there

- `provider::claude-code::*`, on `provider-base`, which speaks Anthropic's Messages for it. Only what is Claude Code's own is here: the sign-in, how a call has to look, the models and how they think. The sign-in comes from the accounts of `tmux`, or else from the vault, from `~/.claude/.credentials.json` or from the macOS Keychain.
- `claude-code::harness::models` and `::commands`, `claude-code::terminal::needs`, `claude-code::inbox::get` and `::set`. The worker offers them when it starts, and not when `harness.enabled` is false.
- Starting, listing, stopping and forgetting the background sessions of Claude Code (`claude --bg`), for the parts that are missing. No function uses it yet.

## What is missing

- Every other `claude-code::*` function: `harness::describe`, turns, steering, cancelling, answers, permissions and their rules, switching accounts, background tasks, sub-agents, terminals, attached files. They are not offered, so a call answers that there is no such function. Without `describe` the Chat does not list Claude Code as a harness.
- `terminal::needs` reads the file that the original writes. Nothing here writes it.
- Answering Claude Code's question whether to trust a folder. `start_session` says `NotTrusted`.
- Windows.

## What is different

- The settings are in the configuration `provider-claude-code`, under `harness`. The original reads them from its `config.yaml`.
- Claude Code runs, and its files are read and written, where the `shell` functions are.
- A count that fails has the code `provider/not_counted`. No pings go to the router while the sign-in is asked for.
- `refresh_models` also says how the look at the list went, in `discovery`. A conversation with nothing left to send is refused here, and not by Anthropic.
- `inbox::set` gives up on a settings file that is larger than one environment variable may be, and says that it could not be written. Nothing is changed then.
- The start of a skill or a command, 64 KiB, is read for its description, and not the whole file.

The provider is compared with the Rust worker by random calls on two engines, in `provider-base/iii/tests/rust/tests/messages.rs`. The harness has its own tests only: nothing ran with a real Claude Code or Anthropic.
