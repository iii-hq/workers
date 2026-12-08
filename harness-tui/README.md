# harness-tui

A terminal client for the iii agent harness: chat with an agent, follow its
sub-agents, answer its questions, approve its calls and read the engine's
traces without leaving the terminal.

![harness-tui: a turn that reads a file, edits it and runs the tests](docs/images/chat.png)

The TUI is one more iii worker. It sends turns with `harness::send`, renders
sessions from session-manager reads and events, and reads traces from the
engine: the same contract the web console uses. The console and the TUI can
follow the same conversation at the same time, and a conversation started in
one shows up live in the other.

## Run

```bash
cargo run --release -- --engine-url ws://127.0.0.1:49134
# or install it
cargo install --path harness-tui
harness-tui
```

The harness stack must be up (for example `iii compose --up` in
`template/harness`).

| Flag | Default | What it does |
| --- | --- | --- |
| `--engine-url` | `III_URL`, then `engine.url` of the nearest `worker-compose.yaml`, then `ws://127.0.0.1:49134` | Engine WebSocket |
| `--session`, `-s` | the last conversation in this folder | Open an existing session; wins over `--new` |
| `--new`, `-n` | off | Start a new conversation instead of reopening the folder's last one |
| `--cwd` | the current directory | The agent's filesystem scope (`fs_scope.root`) |
| `--model`, `-m` | the agent profile's model | `provider::model` for the next sends |
| `--agent`, `-a` | `default` | Agent profile of new conversations |
| `--no-vim` | off | Plain editing keys instead of the vim bindings |
| `--no-mouse` | off | Leave the mouse to the terminal: native selection, no wheel scrolling |

A conversation belongs to the folder it was started in (its
`fs_scope.root`), so running `harness-tui` in a folder reopens that folder's
most recent conversation, the console's conversations in that folder
included; `--new` or `Ctrl-N` starts a new one.

## Keys

Vim bindings are on by default; `--no-vim` keeps a plain editor where `Esc`
stops the turn. `F1` or `:help` lists every shortcut.

| Where | Keys |
| --- | --- |
| Everywhere | `Ctrl-S` sessions · `Ctrl-O` expand every call and thought · `Shift-Tab` permission mode (ask · auto · full) · `:` command line (`:q`, `:new`, `:model`, `:e <session>`, `:compact`, `:rename <title>`, `:perm <mode>` (`:perm off` clears the choice), `:traces this`, Tab completes) · `Ctrl-K` palette · `Ctrl-N` new conversation · `Ctrl-P` model · `Ctrl-G` sub-agents · `Ctrl-T` traces · `Ctrl-W h/j/k/l` panes, `Ctrl-W o` toggles the list · `Ctrl-C` clears the field, stops the turn, twice quits |
| Message, INSERT | `Enter` sends (queued while a turn runs) · `Alt-Enter`/`Ctrl-J` new line · `Esc` NORMAL · `@` file mention (`#file(path)`) · `/` commands and `/skill:<id>` · `Ctrl-V`/`Alt-V` paste an image (NORMAL too) · `Ctrl-N`/`Ctrl-P` move in suggestions · `Ctrl-W`/`Ctrl-U` delete |
| Message, NORMAL | `i a I A o O` · `h l w b e W B E 0 ^ $ gg G` · `j`/`k` lines, past the edge the sent history · `x X s S D C` · `d c y` with a motion, `dd cc yy`, counts · `p P` · `u Ctrl-R` · `r ~ J` · `Enter` sends |
| Transcript | `j k` blocks · `{ }` previous/next message · `gg G` · `Ctrl-D Ctrl-U Ctrl-F Ctrl-B Ctrl-E Ctrl-Y` scroll · `Enter`/`za`/`l`/`h` toggle, open, close a call or thought · `zR zM` all · `o`/`gd` open the sub-agent of a `harness::spawn` · `t` traces of the conversation · `i`/`Esc` back to the message |
| Conversation list | `j k gg G` · `Enter`/`l` open · `o`/`n` new · `r`/`cw` rename · `dd` delete · `R` reload |
| Traces | `j k gg G Ctrl-D Ctrl-U` · `/` filter by name · `e` errors only · `Enter` open a trace, then span details · `h l Tab` list and span tree · `r` reload · `q` back |
| Approval card | `1`/`y` allow once · `2`/`a` allow the function for this session · `3`/`n` deny, then tell the agent what to do · `j k Enter` |
| Pickers | type to filter · `Ctrl-J`/`Ctrl-K` or arrows · `Enter` · `Esc` |

The cursor is a block in NORMAL mode and a bar while typing.

### Images

`Ctrl-V` or `Alt-V` in the message field pastes the image in the clipboard.
Pasting the path of an image file (PNG, JPEG, WebP, GIF), or dropping the
file on the terminal, attaches that file; several paths attach several
images, and any other paste is text. Each image becomes an `[Image #N]`
placeholder at the cursor, which Backspace and Delete remove whole. When the
message is sent, the images its placeholders name (at most 8) go with it as
image blocks of a structured `harness::send` message, as from the web
console. An image over 3.5 MB or 1568 px on its longest edge is downscaled
first; a file over 32 MB is refused.

The clipboard read is the one of the machine the TUI runs on, with `xclip`,
then `wl-paste` (wl-clipboard), then `pngpaste` on macOS. Over SSH, a
clipboard bridge such as cc-clip, which provides `xclip` on the remote host
and answers it with your local clipboard, makes `Ctrl-V` paste what you
copied locally.

The layout is a single column, in the style of Claude Code: each function
call is a `⏺ Verb(target)` block with its outcome under `⎿`, edits show
their diff, back-to-back lookups fold into one "Explored" block, and an
approval holds the run as a card above the message field. A status line
carries the mode, the permission mode, running sub-agents, observers,
queued messages and context use; the hint line below it changes with the
focus.

A ```` ```mermaid ```` fence is drawn as a text diagram once it closes; a
drawing wider than the window is drawn again with its long labels split
over several lines. It shows its source instead, under a faint
`mermaid · not drawn: <reason>` line, when its type is unsupported, it
does not parse, it is over 20 KB or it is still wider than the window.

## What it covers

| Feature | Functions |
| --- | --- |
| Send, queue, stop | `harness::send`, `harness::status`, `harness::stop`, `harness::unqueue` |
| Live transcript | `session::on-message-added`, `session::on-message-updated`, `session::messages-tail`, `session::messages-range` |
| Conversation list | `session::list` and the `session::on-*` lifecycle events |
| Rename, fork, delete | `session::set-meta`, `session::fork`, `harness::delete-session-tree` |
| Questions from the agent | `harness::ask` cards, answered as `Header: answer` lines |
| Approvals and permission modes | `approval::on-pending-created`, `approval::list-pending`, `approval::resolve`, `approval::approve-always`, `approval::get-settings`, `approval::set-mode` (need approval-gate) |
| Queued message edits, observers | `harness::edit_queued`, `harness::observers::list`, `harness::on-observers-changed` |
| Compaction | `harness::compact` |
| Models, effort, agent profiles, skills | `router::models::list`, `router::provider::list`, `directory::agents::list`, `directory::skills::*` |
| File mentions | `coder::search` |
| Pasted images | image blocks on `harness::send` and `harness::edit_queued` |
| Sub-agents | `harness::session-tree` |
| Context usage | `harness::status` (`context`) |
| Traces | `engine::traces::list`, `engine::traces::tree` |

The function policy of a send is the console's structural floor: everything
through `agent_call`, minus `approval::*`, `configuration::register`,
`configuration::ensure` and `shell::workspace::*`.

Not in the terminal: pages and renderers that workers inject into the
console, images, provider configuration forms and voice.

## Layout

| File | Role |
| --- | --- |
| `src/engine.rs` | The iii connection; observers forward events into the app channel |
| `src/model.rs` | Wire types and the transcript: entries reconciled by revision, folded into display items |
| `src/app.rs` | State, live events and background calls |
| `src/folder.rs` | The folder's last conversation, looked up at startup |
| `src/app/keys.rs` | Key handling: vim modes, operators, panes, the `:` command line |
| `src/ui.rs` | Drawing, with a per-width line cache for the transcript |
| `src/markdown.rs`, `src/mermaid.rs`, `src/text.rs` | Markdown rendering, mermaid diagrams and word wrap |
| `src/composer.rs` | The multi-line message editor: vim motions and undo |
| `src/traces.rs` | The trace explorer |

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```
