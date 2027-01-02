# tmux in iii

Sessions, windows, panes, what runs in them, the ports, the live feed and the page with its terminal, as in `../`. What each function
does is in `../README.md`. It was never run against an engine. `sh build.sh` builds it, with the page out of `../ui`.

## Not there yet

Each of these says so when it is called, with an error. Nothing is made up.

- **The accounts of Claude Code and Codex**: all of `tmux::accounts::*`, and `tmux::panes::account`. So `claude` and `codex` of
  `windows::create` and `sessions::create` are refused. `command: "claude"` works, on the account that is signed in.
- **Usage**: `tmux::usage::*`. The feed has no `usage`, and a pane no `claude`, which are both optional.
- **Installing tmux**: `tmux::install` and `tmux::install::status`. `installable` is always false.
- **Sub-agents**: `tmux::subagents::transcript`. `agent.subagents` is **always empty**, and `agent.state` comes from the screen alone. An
  agent whose own turn is over, while its sub-agents work, shows as idle.
- macOS: ports and processes are read from `/proc`.
- `--config`, `--manifest`, `--install-tmux`, and `III_CONFIG_NAME`.

## What differs

- All programs run through the worker `shell`, which has to be on the same machine: tmux, `sh`, `find` with `-printf` (GNU), `base64`. The
  variables, the `PATH` and the limits are those of `shell`, and a console terminal is one of its PTY sessions.
- Output of a terminal goes from `shell` to the page without a stop here. `terminal_id` is the session of `shell`. The page reads
  `terminal_id` in that output and `shell` says `session_id`, so `build.sh` changes one line of the built page, and stops when it does not find it.
- That the client of a terminal ended by itself is seen here within five seconds. The page hears it at once.
- The worker looks for `claude`, and for a tmux that is missing, every 15 seconds.
- `tmux_binary` that names this worker is not told apart by its path. It ends at once when it is asked for its version, and so is no tmux.
