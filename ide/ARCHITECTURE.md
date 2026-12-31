# shell — architecture and operator notes

The published `README.md` and `skills/SKILL.md` for this worker are hand-maintained. This file holds the operator/contributor material that does not belong in the published surfaces: full configuration table, threat model, wire shapes for the streaming functions, troubleshooting, tests, and deferred work.

## Build and wire-up

```bash
# 1. Install the iii engine (drops the binary at $HOME/.local/bin/iii by default).
curl -fsSL https://install.iii.dev/iii/main/install.sh | sh

# 2. Build this worker.
cargo build --release --bin iii-shell

# 3. Wire the binary where the engine looks (registered worker name = `shell`,
#    per worker-compose.yaml — fall back to ~/.iii/workers/iii-shell if your
#    engine resolves by binary name).
mkdir -p ~/.iii/workers
ln -sfn $(pwd)/target/release/iii-shell ~/.iii/workers/ide

# 4. Start the engine (it spawns the worker). Pin fs.host_roots or set
#    fs.allow_unjailed: true in config.yaml first — the worker refuses to
#    start unjailed by default.
iii -c ./config.yaml
```

`iii call compose::add worker=ide` does not pull `iii-sandbox` along — run `iii call compose::add worker=iii-sandbox` separately before using `shell::exec { target: sandbox }` or any `shell::fs::*` sandbox-target path. Plain host-targeted `shell::exec` works without it.

## Injected console UI (`ui/`, `src/ui.rs`)

The worker ships UI into any running console (SOP:
`workers/docs/sops/injectable-console-ui.md`): the shell explorer page
(page `ide` — files/git/search sidebar beside the console's shared Monaco
editor and `FileDiff`) and the `shell::*` function-call renderers (moved
out of the console SPA; the console's `first-party/shell` family is gone).
The explorer acts through the worker's own functions: `coder::tree/read-file/
create-file/search` and `shell::exec` (git, argv form, `cwd`-scoped).

The explorer is shaped like VS Code so it needs no learning: an activity
bar (Explorer, Search, Source control, Timeline) on the sidebar's outer
edge, one tab strip for everything the main pane shows, breadcrumbs,
right-click menus on files, folders and tabs, and inline create/rename
rows. A tab is a file (real content, editable) or a diff of one file
against one source; what a click opens is decided by the view it comes
from: Explorer opens files, Source control opens a change against HEAD
(or, from its Stash and History tabs, a file of a stash or a commit
against its parent), Timeline opens the diff of one turn.
Its structure, one module per concern under `ui/src/page/`:

| Module | Owns |
|---|---|
| `tabs.ts` + `diff-source.ts` | Tab identity and semantics: `file:<path>` and `diff:<source>:<path>` ids, preview/pin rules, the diff sources (uncommitted, revision, staged, unstaged, turn, compare, change) and which of them persist. `staged`/`unstaged` are only reopened from persisted tabs now. |
| `diff-load.ts` + `DiffTab.tsx` | The two sides of a diff tab, per source (`git show` for HEAD/index/revisions, `coder::read-file` for the working copy, `shell::turns::get` for a turn's pre-image and the body it left behind, `coder::change-diff` for a recorded change), and the read-only diff pane with the verbs that fit the source. Only the active diff loads; contents are cached per tab and re-read when the disk moved. |
| `use-workspace-tree.ts` + `tree-model.ts` | The file tree as a value: a shallow first listing (`coder::tree`, depth 3), a per-folder fetch when a folder is expanded, and watcher bursts (`shell::on-changed`) patched in place. |
| `FilesTab.tsx` | The Explorer view over `@pierre/trees` (virtualized rows): context menus, F2 rename, inline new file/folder, delete with confirmation, Git letters per row. |
| `SearchTab.tsx` + `search-model.ts` | Search as you type over `coder::search` (`respect_gitignore`), results grouped by file with the hit highlighted inside a short window of its line, keyboard-walkable, virtualized (`VirtualList.tsx`). |
| `SourceControlTab.tsx` + `CommitView.tsx` + `CommitBox.tsx` + `ChangesTree.tsx` + `commit-tree.ts` + `use-source-control.ts` | The Commit / Stash / History panel. Commit tab: every uncommitted change (HEAD → working copy, no staged/unstaged split) in Changes and Unversioned files groups, folders folded like `a/b/c`, a tick per change for the next commit (tracked changes start ticked, unversioned start unticked), Rollback of any number of files through `RollbackDialog.tsx`, and the commit box: Amend, recent messages, Generate, Commit / Commit and push, and commit options (sign-off, Git hooks, author). A commit `git add`s the ticked paths and runs `git commit -- <paths>`, so nothing else in the index rides along. |
| `use-commit-message.ts` | Generate: describes the ticked changes (`describe-changes.ts`, without the content of protected files) and calls `shell::scm::commit-message` with the chat composer's model as `fallback_model`. `message-versions.ts` keeps the versions Undo steps back through. |
| `WrittenText.tsx` + `written-texts.ts` + `writing-scope.ts` | Generate, Shorter, Try again and Undo under any one-line field (`TextDialog`, `BranchNameForm`), given a `write` function. `written-texts.ts` gathers what a branch's name or a stash's message is written from, with `describe-changes.ts` too; `writing-scope.ts` names the chat project and the repository of the checkout, whose `writing` settings in the router count; when they can't be read, Generate says so and asks no model. |
| `StashView.tsx` + `HistoryView.tsx` + `git-log.ts` + `git-actions.ts` | Stash tab (list, files, Apply, Pop, As new branch, Drop, Stash changes) and History tab (first-parent log of the current branch as one lane, refs, filter, the commit's files, Revert, New branch), all over `shell::exec` git in argv form. |
| `TimelineTab.tsx` + `turn-revert.ts` + `use-turn-summary.ts` | Every Harness turn of the chat, newest first, as a folder-like group named after the message that started it (the harness `turn-started` event's `message_preview`), holding the files it changed — sub-agent work included, tagged with the agent. A turn or a file rolls back through `shell::turns::revert`; the newest turn feeds the chat footer pill. |
| `EditorPane.tsx` + `large-file.ts` + `file-bytes.ts` | The shared Monaco `CodeEditor` in `fill` mode, an 8 MiB read budget with a read-only line window past it, pictures, sound, video and fonts streamed in 1 MiB chunks over `shell::workspace::read-bytes`. A read that finds the file gone becomes the "no longer here" state; a loaded buffer whose file goes away stays editable so a save puts it back, and reloads by itself when the file returns. |
| `rich-preview.tsx` + `preview-state.ts` | Which files have a preview, and which open as one (`opensAsPreview`: the text says little to a person, as in a table or a Mermaid file). Markdown does when the person set `renderMarkdown`: the page hands that on as `richPreview`. A preview reads the buffer the editor holds, so it follows unsaved edits; what it worked out and the reader's place live on the file's cache entry and go with the tab. A file it cannot show, or one that breaks its preview, ends in a `PreviewNotice` with Show source, never in a crashed page. |
| `DelimitedPreview.tsx` + `DataGrid.tsx` + `delimited.ts` | CSV and TSV as a table: the delimiter found from the first records, at most 100,000 rows and 1,000 columns, only the cells on screen in the page, the selected cell's whole value below. Values are text, never markup or links. |
| `PreviewGuard.tsx` | Around every preview of a file. While one is open, a note in this tab's `sessionStorage` says so, written one task before the preview draws, because Firefox stores it only when that task is over; it goes when the preview closes, the page is left or its tab is hidden. A page that crashed never takes it back, and one that stood still for more than about three seconds leaves it there, because a reload waits until the page answers again. The next time a sentence with Open anyway stands in place of the preview. Asking without need is worse than missing one, so some things do not count: the time after `beforeunload`, when the browser may be asking whether to leave; a stall after which the page ran well for ten times as long, or five minutes, with the file open; and, in a duplicated tab, the notes of the first one, which is asked over a `BroadcastChannel` whether it still runs. |
| `binary-load.ts` + `BinaryPreview.tsx` + `MediaPreview.tsx` + `FontPreview.tsx` | Files shown from their bytes (`binaryFileOf` in `file-kinds.ts`), up to 64 MiB, each behind one object URL that the page revokes with the tab. Sound and video use the browser's player, never start by themselves and let go of the file when the tab is left; a file whose first bytes are plain text (a Git LFS pointer, a playlist) opens in the editor whatever its name. A film that holds only the address of another one, or whose tracks have their data at one, is refused (`film-source.ts`): WebKit asks for the first kind. So is one whose header is broken, because a player may read on where the check stops. `file-refresh.ts` follows an open file that was written on disk by its bytes: one that turned from text into something else, or back, is read anew and never put into the editor as it is; what plays is left alone, and a pause does not swap it either: it is read again when its tab comes back, or at the next write after it stopped. A font loads under a made-up family name and leaves the page with its preview. |
| `NotebookPreview.tsx` + `notebook.ts` + `saved-html.ts` + `saved-drawings.ts` + `view-cost.ts` | A Jupyter notebook (format 4) as saved: Markdown, code, text, errors, pictures, at most 2,000 cells. Everything a view draws, cells and outputs of any kind, comes from one budget (`view-cost.ts`). A Markdown text or a frame counts as the most one can come to, whatever is in it; code, colours, HTML tags and spans are counted. Cells that do not fit wait for Show more, outputs of one cell that do not fit are named, and what is too much by itself is shown as it is written. Markdown goes through the console's `InertMarkdown`, which looks up and loads nothing by itself; a console without it shows a cell's Markdown as it is written. Saved HTML goes only into a `sandbox=""` frame that shows only pictures in the file; the tags that would lead out of the frame are renamed, those that could multiply too, and a note says what is left out (`saved-html.ts`). The finished page is read with the browser's parser: when a drawing in it is not built as plainly as those of matplotlib or Graphviz (`copiesOf` in `saved-drawings.ts`, for SVG outputs too), it could come to a billion elements, so a box with Show drawing stands in its place until the reader asks. The answer is not kept. Such a frame cannot report its height, so `frameHeight` guesses it. |
| `document/read.ts` + `document/text.ts` + `document/parts.ts` + `document/worker.ts` + `document/DocumentPreview.tsx` + `document/WorkerNotice.tsx` | Office files, OpenDocument, RTF and EPUB as the Markdown the `document` worker makes of them, in the console's `InertMarkdown`, with the pictures below. That worker gets bytes this page has read, never a path: a console call carries no scope, so by path it would open files the IDE itself may not. At most 32 MiB and the first 100,000 characters, handed to `InertMarkdown` in parts it formats; a table too large for one, or one that Markdown would show without a value, is a `DataGrid`, and one with a row that fits its header in no way, or in more than one, is its source, and the notes are a list below, because Markdown's own would show only beside their mark; at most 24 pictures and no SVG, what the worker gives at a time, and fewer when they do not fit into the 16 MiB message the engine sends a page. RTF is text, so it is a rich preview over the editor's buffer instead (`document/RtfPreview.tsx`). Without the worker the pane offers to add or start it, on a click, only in the project that has this IDE; one setup runs for all documents. |
| `PdfPreview.tsx` + `pdf-text.ts` | A PDF in the browser's own viewer, in an iframe with the file's object URL; `pdfWay` says how for each engine. Firefox draws it in a sandbox that keeps message boxes and printing away. Chromium draws nothing in a sandbox, so there it waits for Show PDF, each time. WebKit and a browser without a viewer get a link to a new tab, and the text from `pdf::extract-text` or `document::to-markdown`, which are sent the bytes and never a path. |
| `EditorTabs.tsx`, `Breadcrumbs.tsx`, `ContextMenu.tsx`, `ActivityBar.tsx`, `ViewHeader.tsx` | Chrome. |
| `nav-history.ts` | Back/forward across opened tabs (`Shift+Alt+←/→`); the recently opened list the empty pane offers. |
| `pane-scope.ts` + `persist.ts` + `root-memory.ts` | One page instance per pane: its state key (`paneId`, `tabId` on older consoles), the state it persists (folder, pinned or not, view, options, terminal layout) through `shell::ui-state::get`/`set` — one JSON file per pane under the worker's data directory (`src/ui_state.rs`, below) — and what was open per folder so switching folders and back finds the tabs again. The load that seeds a pane retries on any failure (a pane that boots believing nothing was stored would save its defaults over the stored state); only a clean "nothing stored" is final. The terminal leases and the functions the pane's observers call (for `shell::on-changed` and the harness turn events) are keyed the same way, so two panes of one tab never share a terminal or hear each other's folder. |
| `missing-files.ts` + `PaneNotice.tsx` + `load-error.ts` | Tabs that outlive their files: the set of open file paths the page knows are gone (fed by a stat probe after a restore, the editor's own read, and the live feed; cleared when the file comes back or the tab closes), the one shape every "cannot show content" state takes (icon, title, path, one line, the verbs out), and the worker's `C211` read failure told apart from the rest. |
| `ShellLauncher.tsx` | The empty pane: the wordmark, the folder sentence with the console's `DirectoryPicker` (the chat composer's, also the header's picker), one card per surface with its key and what is behind it (change and turn counts, the last turn's name), the files opened last. |

Building the worker therefore needs Node + pnpm on PATH: `build.rs` runs
`pnpm install && pnpm build` in `ui/` when `ui/dist/` is missing or stale and
`include_str!`s the outputs (`SKIP_UI_BUILD=1` uses existing `ui/dist/`
as-is). Dev loop: `cd ui && pnpm watch` plus `III_IDE_UI_WATCH=1` on the
worker — open console tabs hot-swap the assets. UI parser/format tests:
`cd ui && pnpm test`.

## CLI flags

| flag | default | purpose |
|------|---------|---------|
| `--config <path>` | `./config.yaml` | Optional seed config: the YAML is passed as `initial_value` when registering the schema with the `configuration` worker on first boot. It is **not** the live source of truth — the live value is fetched over RPC after registration. When the file is absent and nothing is stored yet, the worker seeds a built-in zero-config default (`ShellConfig::seed_default()`, unjailed by explicit opt-in) instead. |
| `--url <ws-url>` | `ws://127.0.0.1:49134` | iii engine WebSocket. Also read from the `III_URL` env var (the flag wins). A pre-connect probe logs one ERROR with a fix hint when the engine is unreachable; the SDK then retries forever with a 2s backoff. |
| `--version` | — | print the worker version |

Logging is controlled by the `RUST_LOG` env var (tracing `EnvFilter` syntax; default `info`).

## Configuration

The shell worker integrates with the central `configuration` worker rather than reading a static file at runtime:

1. On boot it registers a schema with id `shell`; the YAML at `--config <path>` (default `./config.yaml`) is sent as the `initial_value` (populates the first-boot default). If the file is missing or unreadable the worker warns and, when no value is stored yet, seeds the built-in zero-config default (`ShellConfig::seed_default()`) so it still boots.
2. It immediately fetches the live value over RPC and activates the security policy and fs backend from that response.
3. It then observes `configuration::on-updated` (filtered on `input.id` and `input.event_type: configuration:updated`) with its internal `shell::on-config-change` function and runs a **fail-closed** boot reconcile before exposing any public function. The reconcile re-fetches the authoritative value (closing the race where an update lands between the initial fetch and the observer becoming active). If that re-fetch fails the worker aborts startup — it exits rather than serve a possibly stale security policy, and no `shell::*` / `shell::fs::*` function is ever exposed.
4. Each `configuration:updated` event for its entry reaches `shell::on-config-change`. When the config for schema id `shell` changes, the worker hot-reloads the security policy and fs backend atomically.
5. If the incoming config is invalid or unsafe (e.g. schema validation passes but the worker cannot build it — bad denylist regex, unreachable jail root), the worker keeps the last-good runtime and logs an error — it does **not** crash, and it does **not** retry (re-fetching returns the same bad value, so a retry would storm). The rejection is recorded and surfaced by `shell::config-status` (a `rejected` outcome with a non-zero `rejected_reloads` count) so the divergence between the central store and the enforced policy is detectable instead of silent.
6. A reload that widens the jail (clearing `host_roots`) succeeds, but is logged as a privilege change.

## Full YAML defaults

These are the CODE defaults (`ShellConfig::default()` — fail-closed: `env.inherit
false`, unjailed refused unless explicitly opted in). The shipped seed
`config.yaml` / `seed_default()` is deliberately more permissive for dev use:
`env.inherit true`, unjailed but with the opt-in given explicitly
(`fs.allow_unjailed: true`), `max_timeout_ms 120000`, catastrophic-only
denylist.

| key | default | enforced where |
|-----|---------|----------------|
| `max_timeout_ms` | `30000` | foreground `exec` hard cap; per-call `timeout_ms` clamped to this |
| `max_bg_timeout_ms` | `0` | host bg job hard cap in ms; `0` = unbounded (separate from `max_timeout_ms`, which bounds foreground exec) |
| `default_timeout_ms` | `10000` | applied when caller omits `timeout_ms` |
| `max_output_bytes` | `1048576` (1 MiB) | stdout/stderr truncated; `*_truncated` flagged |
| `working_dir` | `null` | pins cwd for spawned commands when set |
| `env.inherit` | `false` | forward the worker's FULL env to children, except `III_URL`, `III_COMPOSE_NAMESPACE`, `III_COMPOSE_FILE`, `III_COMPOSE_DIR` and `III_CONFIG_NAME` unless `env.allow` lists them; when `false`, only `env.allow` keys (plus the telemetry opt-outs `III_TELEMETRY_ENABLED`, `III_TELEMETRY_DEV` and the CI markers, when set) are forwarded |
| `env.allow` | `[PATH, HOME, LANG, LC_ALL, TERM]` | forwarding allowlist when `env.inherit` is false. No effect on the per-call `env` override, which is deny-only (gated solely by the hardcoded dangerous-key list) |
| `denylist_patterns` | `[]` | advisory regex tripwire on `argv.join(" ")` |
| `max_concurrent_jobs` | `16` | rejects new `exec_bg` past the cap |
| `job_retention_secs` | `3600` | finished jobs evicted by a background reaper (interval `min(30s, retention/2)`) — the primary prune path; prune-on-`shell::list` remains as a harmless secondary trigger |
| `fs.host_roots` | `[]` | jail roots; first = primary; required non-empty unless `fs.allow_unjailed: true` |
| `fs.allow_unjailed` | `false` | explicit opt-in to running with an empty `host_roots` |
| `fs.max_read_bytes` | `0` (unlimited) | pre-flight cap via `fs::metadata` (`S218`) |
| `fs.max_write_bytes` | `0` (unlimited) | mid-stream cap during write (`S218`) |
| `fs.denylist_paths` | `[]` | absolute-prefix denylist; rejected with `S215` |
| `fs.allow_special_bits` | `false` | setuid/setgid/sticky bits in `mkdir`/`chmod`/`write` modes are rejected with `S210` unless `true` |
| `fs.exec_confinement` | `off` | `landlock`: a host `exec`/`exec_bg` carrying `fs_scope` may write only under its root, grants, the root's git dir and `fs.exec_writable` (Landlock in `pre_exec`); fails closed with `S222` without Landlock |
| `fs.exec_writable` | `[/tmp, /dev, ~/.cache, ~/.cargo, ~/.local/share/pnpm, ~/.gnupg]` | extra writable paths for a confined exec; `~/` = `$HOME`, missing paths skipped |
| `sandbox.enabled` | `true` | `false` → every sandbox-target call returns `S210` |

## Threat model

The host backend's path-validation gate is check-then-use: there is a TOCTOU window between validation and the `std::fs::*` call. Validation walks to the longest existing ancestor, canonicalizes that (resolving symlinks in the existing portion), and lexically collapses the non-existent tail before the jail-root containment check — so a symlink whose target escapes the jail cannot slip through the lexical fallback. The worker is intended for trusted caller pipelines; for untrusted input, use the sandbox backend.

Host-targeted calls run with the shell worker's OS permissions. The denylist is regex over `argv.join(" ")` and only catches honest typos — a caller invoking a shell or interpreter (`sh`, `node`, `python`, …) can bypass it by construction. The actual security boundary is `target: { kind: "sandbox", sandbox_id }`.

Command policy is deny-only: the shell never decides which commands are *allowed* — that (ask/allow) layer is the approval-gate's; the shell only refuses catastrophic patterns.

## Streaming wire shapes

`shell::fs::write` and `shell::fs::read` use `iii_sdk::channels::StreamChannelRef` instead of inline base64. The other eight `fs::*` ops are unchanged.

### `shell::fs::write` request

```jsonc
{
  "target": { "kind": "host" },          // default; or { "kind": "sandbox", "sandbox_id": "<uuid>" }
  "path": "/abs/path",
  "mode": "0644",
  "parents": false,
  "content": {                           // caller-allocated StreamChannelRef
    "channel_id": "...",
    "access_key": "...",
    "direction": "read"
  }
}
```

```rust
let ch = iii.create_channel(Some(64)).await?;
let reader_ref = ch.reader_ref.clone();
let writer = ch.writer;
let bytes = my_bytes;
let writer_task = tokio::spawn(async move {
    writer.write(&bytes).await?;
    writer.close().await
});
let resp: WriteResponse = serde_json::from_value(
    iii.call(CallRequest::new("shell::fs::write", json!({
        "target": { "kind": "host" },
        "path": "/tmp/x",
        "mode": "0644",
        "parents": false,
        "content": reader_ref,
    })))
    .await?,
)?;
writer_task.await??;
```

Response: `{ "bytes_written": N, "path": "/abs/path" }`.

### `shell::fs::read` response

Request: `{ "target": ..., "path": "/abs/path" }`.

```jsonc
{
  "content": { "channel_id": "...", "access_key": "...", "direction": "read" },
  "size": 1234,
  "mode": "0644",
  "mtime": 1714780800
}
```

```rust
let resp: ReadResponse = serde_json::from_value(
    iii.call(CallRequest::new("shell::fs::read", json!({
        "target": { "kind": "host" }, "path": "/tmp/x"
    })))
    .await?,
)?;
let reader = ChannelReader::new(iii.address(), &resp.content);
let bytes = reader.read_all().await?;
```

## Console-only functions

Registered with `internal: true` (or documented as control plane) — the
explorer page calls them; agents should not need them.

| Function | Purpose |
|---|---|
| `shell::workspace::read-bytes` | One bounded byte range of a file, base64, at most 4 MiB raw per call: `{ path, offset?, length? }` → `{ path, size, offset, length, content, mtime, eof }`. The page streams a large image chunk by chunk instead of asking `coder::read-file` for one 14 MiB frame. Jailed through the `coder::*` resolver. |
| `shell::turns::get` | Now also carries, per file, `agent` (the sub-agent session and display name when a child made the change) and `after` (the body the turn left behind: the first later turn's pre-image of the same path, inflated from the blob store; absent when the working copy is the after side). Turns carry `title`, the `message_preview` from the harness `turn-started` event. |
| `shell::turns::revert` | Undo one turn's recorded changes from the pre-image blob store: `{ session_id, turn_id, paths? }` → per-file `{ path, kind, action, success, error? }` plus `reverted` / `failed` counts. Created files are removed, modified and deleted files get their stored body back, moved files return to their source path. Bodies the hooks never stored (over 64 KiB, binary, watcher-observed) are reported as `unavailable`, never guessed. Paths pass the operator denylist and non-accessible globs; containment is not re-checked because the paths are the worker's own records. |
| `shell::scm::commit-message-config` / `shell::scm::commit-message` | The Commit panel's Generate button (`src/functions/scm.rs`). `commit-message-config {}` → `{ model \| null, thinking, instructions }` reads the `commit_messages` block of the LIVE config (`ShellConfig.commit_messages`, hot-reloaded like every other key; `config.yaml` seeds `model: null, thinking: low, instructions: ""`). `commit-message { changes, recent_subjects?, scope?, fallback_model?, previous?, change? }` → `{ message, model }`: a model set in the config writes through `router::complete` (120 s, 1024 output tokens, `thinking_level` omitted for `thinking: default`); with none set, `router::draft` does (`src/functions/commit_draft.rs`); when that function doesn't exist, `fallback_model` does, else `NO_MODEL`. The function's metadata brings the kind `commit` to the router. The calls are worker-to-worker and need no permission or manifest entry; the agent deny for `shell::scm::*` in `iii-permissions.yaml` is what keeps it console-only. The UI owns git and the diff text; this worker owns the rules and picks who writes. Errors: `NO_MODEL`, `EMPTY_CHANGES`, `ROUTER_FAILED`, `EMPTY_MESSAGE`; the codes of `router::draft` are mapped to these. A turn the router ends in error comes back as `Ok` with `stop_reason: "error"` and is mapped to `ROUTER_FAILED`. |
| `shell::scm::branch-name` / `shell::scm::stash-message` | One table of kinds (`src/functions/texts.rs`), each written by `router::draft`: `{ text, scope?, previous?, change? }` → `{ text, model }`. Each function carries its kind in `metadata.writing_kind`. |
| `shell::scm::repository` | Which repository a folder belongs to (`src/functions/repository.rs`), for the scope of a written text, the link after publishing to GitHub and the chat's side panel: `{ path }` → `{ repository, host }`. It reads the address of `origin`, with a short form from `url.<base>.insteadOf` written out, and returns only `owner/name` and the host, so that no result or trace has the address. |
| `shell::ui-state::get` / `shell::ui-state::set` | The explorer page's per-pane state (browsed folder, open tabs, expanded folders, view, options, terminal layout): `get { key, legacy_key? }` → `{ key, state \| null }`, `set { key, state }` → `{ key, bytes }`; `key` is the console pane id, `legacy_key` the workspace tab id older saves were keyed by. Both `trace_hidden`. |

**Where the pane state lives** (`src/ui_state.rs`): one JSON file per
pane key under `data/ide/ui-state/panes/` (resolved against
`III_COMPOSE_DIR` like `turns.data_dir`; the key is percent-encoded into
the file name). It is developer-local runtime state, so it sits in the
gitignored `data/` tree — NOT in the engine's `configuration` store, which
persists into the project's committable `config/` folder. A `set` writes
only that pane's file (temp + rename, under one store-wide mutex): panes
never clobber each other, two writers of one pane serialize, and a reader
never sees a torn document. A missing or unparsable file reads as
"nothing stored". Until 0.12.x the page read-modify-wrote one `shell-ui`
configuration entry holding every pane; at boot, before these functions
are exposed, the worker imports whatever that entry still holds (files
already present win) and blanks the entry, so `config/shell-ui.yaml` can
be deleted. Files for panes that no longer exist are not pruned (the
entry never pruned them either).

**Sub-agent changes are recorded under the spawning turn.** The harness
stamps `parent_session_id` / `parent_turn_id` into a child session's turn
metadata, which reaches the shell's pre/post-call hooks as `metadata`,
and its `harness::on-turn-started` event carries `parent`. `TurnLog` keeps a
child → parent map from both, resolves every hooked or watcher-observed
change to the top-level ancestor's turn (`resolve_root`), and records
the child as the file's `agent`. Child sessions keep no record of their
own; a child's `harness::on-turn-completed` closes nothing.

**A shared workspace is recorded by the session at work.** The workspace
watch (`turn_observe.rs`) records writes the hooks never see, and two
chats in one folder each watch it — a watch cannot tell who wrote. So an
observed write is the session's only when it can be: the pre/post hooks
claim each path a `shell::fs::*` / `coder::*` call touches for the
top-level session, for `CLAIM_TTL_MS` past the call, and `fold_observed`
drops paths another session holds (that session's hook recorded them, with
the pre-image); and every hooked call, `shell::exec` included, marks the
top-level session as working until it returns plus `ACTIVITY_GRACE_MS`
(`TurnLog::is_working`, reset when the turn completes), so where another
top-level session's watch covers the same path, `TurnObservers::own_changes`
keeps a write only for a session at work. A lone watch keeps everything it
sees, as before; a parent and its sub-agents never contest each other.

`coder::search` grew two flags the page relies on: `respect_gitignore`
(walk with `.gitignore`/`.ignore` rules inside a repository) and
`fuzzy_paths` (quick-open ranking of path matches, best first). Content
scanning runs the regex over each file's bytes and fans files out across
a small thread pool while results are consumed in walk order, so caps and
budgets cut at the same place every time.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `fs.host_roots is empty and fs.allow_unjailed is false — refusing to start unjailed` | Default config no longer permits running unjailed. | Set `fs.host_roots` to at least one directory, OR set `fs.allow_unjailed: true`. |
| Worker never connects to engine | Engine isn't running or isn't bound on the URL the worker is configured for. | Start the engine first; check `--url` matches. The default WS port is 49134. |
| Engine started but doesn't see the worker | Binary isn't symlinked at `~/.iii/workers/ide`. | `ln -sfn $(pwd)/target/release/iii-shell ~/.iii/workers/ide` |
| `S215 path escapes the fs jail roots` on a path inside the jail | A symlink in the path resolves outside the jail. | Resolve the symlink yourself, or move the target inside a jail root. |

## Tests

- `tests/e2e/` — TypeScript harness. The default suite (`run-tests.sh`) covers happy paths, safety guardrails, jobs lifecycle, fs across host and sandbox targets, adversarial protocol-break suites for streaming/exec/jobs/encoding/concurrency, plus vulnerability-regression cases under `cases-vuln-repro.ts`. The jailed mode (`run-tests.sh --suite=jailed`, against `config-jailed.yaml`) covers the symlink-parent jail-escape regression. Case count drifts as cases are added/removed — treat `run-tests.sh`'s own summary line (or `reports/report.json`'s `total`) as ground truth rather than a number in this doc.
- `tests/*.rs` — Rust integration tests (`jobs_lifecycle`, `host_fs_branches`, `sandbox_dispatch`, `function_handlers`) covering the host backend branches, sandbox forwarder, and every typed-registration handler. Run with `cargo test`.
- Line coverage measured with `cargo tarpaulin` sits around 65%; `jobs.rs` is at 100% and the sandbox dispatch path is fully exercised.

## What this is NOT

- **Not a PTY.** Interactive shells, TUIs, password prompts all break.
- **Not an isolation boundary itself.** Host-targeted calls run with the shell worker's OS permissions. For process isolation, set `target: { kind: "sandbox", sandbox_id }` — that path forwards through `iii-sandbox`'s microVM. The denylist still applies on top of either backend.
- **Not a streaming surface for `exec`.** Foreground `shell::exec` returns once the process exits and stdout/stderr are captured whole. Live streaming is `shell::exec_stream` (deferred).
- **Not per-caller-isolated.** The JOBS registry is a process-wide singleton. `shell::list` redacts argv/stdout/stderr to limit blast radius; full records are cap-gated by `job_id`.

## Deferred

- `shell::exec_stream` — live stdout/stderr via iii Streams (for long-running commands). Next iteration.
- Per-caller JOBS scoping (would replace the redact-summary-only mitigation in `shell::list` with proper isolation).
