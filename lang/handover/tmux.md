# Gaps met by `tmux`

Nothing of these stops the worker. What is missing is in its README, and is work and not a gap, but for the accounts (see `provider-claude-code.md`).

1. **Reading a link**: `readlink` of `/proc/<pid>/cwd` and `/proc/<pid>/fd/<n>` (`socket:[123]`), for who owns a port. `File.real()` wants a
   file that is there, inside of the folder. The smallest example: `Proc.at("1/fd/3").target()`. A program that the system holds to its
   places may not read these, nor `environ`, of other processes either. Now: `scripts/links.sh` through `shell::program::run`.
2. **A program without some variables of the environment**: `shell::program::run` and `shell::pty::open` only add some. A tmux server hands
   its environment to every pane, and `III_URL` there misleads `iii compose`. Now: `CLEAN` in `src/machine.iii`, a line of `sh` that unsets
   them, as acp-client has one too. `env_remove: ["III_*"]` in `shell` would do.
3. **The output of `shell::pty` names the session `session_id`**, and the page of tmux reads `terminal_id` (`ui/src/lib/output-router.ts`,
   line 34). `shell` rightly calls only the handler of a page, so nothing here can stand between. Now: `build.sh` changes the built page.
   Better: `const id = event?.terminal_id ?? event?.session_id` in that file.
4. **The path of the own program**, so that `tmux_binary` never runs this worker. Now: a variable that ends it.
5. A failure in `Err(e)` is no value of its enum (`mcp-client.md` 5): helpers take `e.code` and `e.message`.

## Faults of the original
- tmux takes a `;` at the end of an argument for the end of the command. Names and commands of callers are passed as they are
  (`functions/sessions.rs`, `windows.rs`, `panes.rs`), though `arg_literal` is there and used for the marks. So renaming to `a;` makes `a`,
  and the answer says `a;`. Kept.
