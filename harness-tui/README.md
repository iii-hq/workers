# harness-tui

A terminal client for the iii agent harness: chat with an agent, follow its
sub-agents, answer its questions, approve its calls and read the engine's
traces without leaving the terminal.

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
| `--session`, `-s` | a new conversation | Open an existing session |
| `--cwd` | the current directory | The agent's filesystem scope (`fs_scope.root`) |
| `--model`, `-m` | the agent profile's model | `provider::model` for the next sends |
| `--agent`, `-a` | `default` | Agent profile of new conversations |

## Keys

| Key | Action |
| --- | --- |
| `Enter` | Send (queued when a turn is running) |
| `Alt-Enter`, `Ctrl-J` | New line |
| `@` | Mention a file of the working directory (`#file(path)`) |
| `/` | Commands and skills: `/compact`, `/model`, `/tree`, `/skill:<id>`, ... |
| `Esc` | Stop the running turn, or back to the message field |
| `Tab` | Message field, then transcript, then conversation list |
| `Ctrl-K` | Command palette |
| `Ctrl-N` | New conversation |
| `Ctrl-P` / `Ctrl-E` | Model / reasoning effort |
| `Ctrl-G` | Sub-agent tree of the conversation |
| `Ctrl-T` | Trace explorer |
| `Ctrl-Y` | Pending approvals |
| `Ctrl-B` | Show or hide the conversation list |
| `F1` | Every shortcut |
| `Ctrl-C` twice | Quit |

In the transcript: `j`/`k` move between blocks, `Enter` expands a function
call (arguments and result) or a thought, `o` opens the sub-agent a
`harness::spawn` started, `t` opens the traces of the conversation.

## What it covers

| Feature | Functions |
| --- | --- |
| Send, queue, stop | `harness::send`, `harness::status`, `harness::stop`, `harness::unqueue` |
| Live transcript | `session::on-message-added`, `session::on-message-updated`, `session::messages-tail`, `session::messages-range` |
| Conversation list | `session::list` and the `session::on-*` lifecycle events |
| Rename, fork, delete | `session::set-meta`, `session::fork`, `harness::delete-session-tree` |
| Questions from the agent | `harness::ask` cards, answered as `Header: answer` lines |
| Approvals | `approval::on-pending-created`, `approval::list-pending`, `approval::resolve` (needs approval-gate) |
| Compaction | `harness::compact` |
| Models, effort, agent profiles, skills | `router::models::list`, `router::provider::list`, `directory::agents::list`, `directory::skills::*` |
| File mentions | `coder::search` |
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
| `src/app.rs` | State, keys, live events and background calls |
| `src/ui.rs` | Drawing, with a per-width line cache for the transcript |
| `src/markdown.rs`, `src/text.rs` | Markdown rendering and word wrap |
| `src/composer.rs` | The multi-line message editor |
| `src/traces.rs` | The trace explorer |

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```
