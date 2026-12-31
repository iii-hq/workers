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

## Install

Run this command from any directory to install or update `harness-tui` from the `main` branch on GitHub.

```bash
cargo install --git https://github.com/iii-hq/workers.git --branch main --locked --force harness-tui
```

To install a local checkout, run `cargo install --path . --locked --force` from the `harness-tui` crate directory.

## Run

With an engine running, start `harness-tui` from your project directory.
To run from source, use `cargo run --release --locked -- --engine-url ws://127.0.0.1:49134` from the crate directory.

For a first install, create a project from the Harness template and start
its default Compose stack:

```bash
iii project init my-harness --template harness
cd my-harness
iii compose --up
```

In a second terminal, run `harness-tui` from the same project directory.
The template starts the router with no model provider.

If the HTTP worker reports `Address in use` on port 3111, set
`containers.http.config_override.port` to a free port such as 3121 in
`worker-compose.yaml`. Keep its host set to `127.0.0.1`, then restart
`iii compose --up`. The MCP endpoint follows the HTTP port. The TUI
connects to the WebSocket address under `engine.url`.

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

### Connect your first model

When the router has no usable chat model, a card appears above the message
field. Press `Enter` to connect a provider, or `Esc` to browse sessions.
You can also use `:connect`, `/connect` or **Connect a model provider** in
the command palette. If the router cannot answer, `Enter` retries the check.

Choose a ready provider to see its models. When ADE is available, the picker
also identifies supported CLI accounts already signed in on the engine host.
If the provider is missing, press `Enter` to add it to the project's
`worker-compose.yaml` and start it. Once it registers, the TUI opens setup.
For Codex or Claude Code, use your CLI login on the engine host and press
`Enter` to check it. For an API-key provider, type or paste the key in the
masked field. Confirming saves it in the engine's secrets vault and points
the router at its reference. You can leave setup with `Esc` and return with
`:connect`. The provider stays installed.

The model picker highlights the provider's default. Choosing a model returns
you to the composer with your draft intact. Press `Enter` to send it.

## Keys

Vim bindings are on by default; `--no-vim` keeps a plain editor where `Esc`
stops the turn. `F1` or `:help` lists every shortcut.

Press `Ctrl-K` to list and search commands. In Vim mode, press `Esc`, then
`:` and `Enter` to open the same list. An empty `:` also accepts `Tab`.
In the transcript, the palette starts with actions for the selected message.
Open a function result, preview a message image, or ask a side question from there.
After a command prefix, `Tab` completes the name. You can open the list by
name with `:commands` or `:palette`.

| Where | Keys |
| --- | --- |
| Everywhere | `Ctrl-S` search conversations and messages · `F2` artifacts · `Ctrl-O` expand every call and thought · `Shift-Tab` permission mode (ask · auto · full) · `:` command line (`:q`, `:new`, `:model`, `:e <session>`, `:compact`, `:rename <title>`, `:perm <mode>` (`:perm off` clears the choice), `:traces this`, Tab completes) · `Ctrl-K` palette · `Ctrl-N` new conversation · `Ctrl-P` model · `Ctrl-G` sub-agents · `Ctrl-T` traces · `Ctrl-W h/j/k/l` panes, `Ctrl-W o` toggles the list · `Ctrl-C` clears the field, stops the turn, twice quits |
| Message, INSERT | `Enter` sends (queued while a turn runs) · `Alt-Enter`/`Ctrl-J` new line · `Esc` NORMAL · `@` file mention (`#file(path)`) · `/` commands and `/skill:<id>` · `Ctrl-V`/`Alt-V` paste an image (NORMAL too) · `Ctrl-N`/`Ctrl-P` move in suggestions · `Ctrl-W`/`Ctrl-U` delete |
| Message, NORMAL | `i a I A o O` · `h l w b e W B E 0 ^ $ gg G` · `j`/`k` lines, past the edge the sent history · `x X s S D C` · `d c y` with a motion, `dd cc yy`, counts · `p P` · `u Ctrl-R` · `r ~ J` · `Enter` sends |
| Transcript | `j k` blocks · `{ }` previous/next message · `gg G` · `Ctrl-D Ctrl-U Ctrl-F Ctrl-B Ctrl-E Ctrl-Y` scroll · `Enter`/`za`/`l`/`h` toggle, open, close a call or thought · `zR zM` all · `o`/`gd` open the sub-agent of a `harness::spawn` · `t` traces of the conversation · `s` side chat from the selected message · `:changes` edits of the selected turn · `i`/`Esc` back to the message |
| Conversation list | `j k gg G` · `Enter`/`l` open · `o`/`n` new · `r`/`cw` rename · `dd` delete · `R` reload |
| Traces | `j k gg G Ctrl-D Ctrl-U` · `/` filter by name · `e` errors only · `Enter` open a trace, then span details · `h l Tab` list and span tree · `r` reload · `q` back |
| Approval card | `1`/`y` allow once · `2`/`a` allow the function for this session · `3`/`n` deny, then tell the agent what to do · `j k Enter`. A call held for a folder names it, and can be allowed for that call only (`y`) or denied (`2`/`n`). Allowing a folder, or a call in another namespace, works only while the card shows all of it. A press answers the request on screen: when it was decided elsewhere, or the call is held again since, nothing is allowed and no rule for the session is stored |
| Pickers | type to filter · `Ctrl-J`/`Ctrl-K` or arrows · `Enter` · `Esc` |

The cursor is a block in NORMAL mode and a bar while typing.

### Find a message and review a turn

Press `Ctrl-S` to see recent conversations. Each count shows how many of the
conversation's sub-agents are active. The count pulses while they run. A
question mark counts those waiting for an answer. A sub-agent that finishes
while you are elsewhere is marked unread until you visit it.

Highlight a conversation and press `L` (Shift-L) or `→` to open its sub-agent
tree. Press `Enter` to open the selected sub-agent. Press `←` with the composer
empty or in NORMAL mode to return to the same tree row. From the tree, press
`←` or `Esc` to return to the same search.

Type words from a title or from a user or assistant message to search the full
history, or a pull request (`#12`, `owner/repo#12` or its link) to find the
conversations that created or mention it, or a branch to find the ones that were
on it at their last turn. A match shows its excerpt. Press `Enter` to open the
conversation at that message. File mentions in a resumed conversation use its
recorded working folder.

Press `F2` to open the artifacts panel. It lists pull requests with available
check results, links, attachments, images, sub-agents and side chats. Type
to filter. Press `Enter` for details or to open a child conversation. In
artifact details, `Enter` jumps to the source message. `Esc` goes back and
`F2` closes the panel. The command palette also lists `:artifacts`.

Select an image in `F2` and press `Enter` to preview it. This works for
draft images, sent and received images, and image files in the conversation's
working folder. The TUI checks for the Kitty graphics protocol at startup.
It reads the selected image on demand and fits it to the panel. Text-only
terminals show the image details. Inside tmux, previews use the outer
terminal's Kitty Unicode placeholders and require tmux passthrough.
Supported formats are PNG, JPEG, WebP and GIF (first frame).

Use `:changes` to review file creation and edits reported by the coder
worker. From the transcript it shows the selected turn. From the composer
it shows the latest turn. Select a file to see its operations, their
reported outcomes and the requested edits. Wide panels show Before and After
columns. Narrow panels show a unified diff. Select an operation with `←` or
`→`, scroll with `↑` / `↓` or Page Up/Down, and press `s` to put the file
and selected change into an editable side-chat draft. Press `F3` to return
to the same change.

### Drafts and side chats

Text and pasted images stay with their conversation when you switch sessions.
An existing session saves its draft after a short typing pause. Leaving or
quitting a new conversation with unsent text saves it in the conversation
list. Opening the session again restores the draft. A message whose reply was
lost when you quit is saved as a draft too: sending it again after reopening
can deliver it twice.

Select a message in the transcript and press `s` to ask a side question
with the history up to that message. From the composer, `:side` uses the
latest eligible message. The side chat opens in a second pane, to the right
of the main chat (below it in terminals under 80 columns). A light travels
along the divider when the pane opens. Both panes
receive live replies and keep separate drafts. Press `F3` or click a pane
to switch input. Side chats stay out of the session list and search.
Use `:summarize` in the side chat, then `:bring-back` when the
summary is ready. The parent draft's border pulses when the summary arrives.
You can edit or send the draft. `:parent` returns to the parent, `:side-keep` makes the side chat
independent, and `:side-close` closes it. A side chat with messages or a
draft remains available through the parent's `F2` panel.

### Images

`Ctrl-V` or `Alt-V` in the message field pastes the image in the clipboard.
Pasting the path of an image file (PNG, JPEG, WebP, GIF), or dropping the
file on the terminal, attaches that file; several paths attach several
images, and any other paste is text. Each image becomes an `[Image #N]`
placeholder at the cursor, which Backspace and Delete remove whole. When the
message is sent, the images its placeholders name (at most 8) go with it as
image blocks of a structured `harness::send` message, as from the web
console; a placeholder that attaches nothing goes out as
`[Image #N (not attached)]`. An image over 3.5 MB or 1568 px on its longest
edge is downscaled first; a file over 32 MB is refused.

The clipboard read is the one of the machine the TUI runs on, with `xclip`,
then `wl-paste` (wl-clipboard), then `pngpaste` on macOS. Over SSH, a
clipboard bridge such as cc-clip, which provides `xclip` on the remote host
and answers it with your local clipboard, makes `Ctrl-V` paste what you
copied locally.

Three small `i` letters light up in sequence while the chat waits for a reply.
Each running function call shows moving letters beside its name. After ten
seconds on the TUI's clock, its heading also shows elapsed seconds. A finished
call shows `✓` for success or `×` for an error. A collapsed call keeps the outcome on its heading. Enter on that heading opens the input and result.
Edits show their diff, back-to-back lookups and shell commands share one activity row, and an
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
| Secrets the agent asks for | `harness::ask::secret` shows what is asked for; it is entered in the console only |
| Approvals and permission modes | `approval::on-pending-created`, `approval::list-pending`, `approval::resolve`, `approval::approve-always`, `approval::get-settings`, `approval::set-mode` (need approval-gate) |
| Queued message edits, observers | `harness::edit_queued`, `harness::observers::list`, `harness::on-observers-changed` |
| Compaction | `harness::compact` |
| Models, effort, agent profiles, skills | `router::models::list`, `router::provider::list`, `directory::agents::list`, `directory::skills::*` |
| History search | `session::search`, `session::messages-tail` |
| Drafts and images | `session::get`, `session::set-draft`, `session::put-attachment`, `session::get-attachment` |
| Artifacts and side chats | `harness::context-items`, `harness::side-chat::{open,close,keep,summarize}` |
| Turn edits | `session::messages-tail`, `session::messages-range` |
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
