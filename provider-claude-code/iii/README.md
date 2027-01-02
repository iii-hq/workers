# provider-claude-code in iii

This worker is only begun. It offers no function yet, so it can not take the place of the original.

What is there:

- `settings.iii`: the `harness` block, its defaults, its files, and what turns the harness off.
- `credentials.iii`: the sign-in from the vault, from `~/.claude/.credentials.json` or from the macOS Keychain, the import into an empty vault, and where a call goes.
- `errors.iii`: the kinds of errors, their codes and texts.
- `host.iii`, `background.iii`, `launch.iii`: starting, listing, stopping and forgetting the background sessions of Claude Code (`claude --bg`).

What is missing:

- All of `provider::claude-code::*`: the Messages API, the list of models, token counting, the router.
- All of `claude-code::*`: turns, hooks, the stream proxy, permissions, accounts, background tasks, terminals.
- Answering Claude Code's question whether to trust a folder. `start_session` says `NotTrusted`.

What is different:

- The settings are in the configuration `provider-claude-code`, under `harness`. The original reads them from its `config.yaml`.
- Claude Code runs, and its files are read, where the `shell` functions are.

Nothing of it ran with an engine or a real Claude Code. The tests cover the parts that only work on values. The shell scripts ran on Linux with a stand-in for `claude`.
