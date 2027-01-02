# Gaps: provider-claude-code

1. Claude Code's hooks run a command, which the original answers with a subcommand of its own binary that talks to a unix socket (`hooks.rs`). A worker in iii has neither a subcommand nor a socket.
   Needed for: every turn, as the permission check is a hook. Smallest example: `claude --settings '{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"<worker> hook"}]}]}}'`.
   Meanwhile: no turn is offered. This blocks the rest of the harness. To look at: whether `iii trigger` can be that command, and how it gets its key without showing it in the arguments.
2. The stream proxy is an HTTPS server with its own certificates between Claude Code and Anthropic (`proxy.rs`). Not tried. A turn may work without it, with text that comes in whole messages.
3. Trusting a folder reads the screen of a terminal. `shell::pty::*` gives bytes, and a screen has to be made of them. Not tried.
4. Functions under a second front (`claude-code::*` beside `provider::claude-code::*`) need `offer` in `start()`, as `functions:` takes one. So `interface.json` does not have them.
5. A list has no `filter_map`. Meanwhile: a loop with `push`, or `.map(f).compact()`.
6. A test has no `fail("why")`.
7. A `const` at the top can not say its type, so a list of records with fields that may be missing has to be a function.

Faults in the original: none found in the files read.
