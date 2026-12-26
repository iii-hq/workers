---
name: ide
tags: shell, exec, filesystem, jobs, sandbox
description: >-
  Run Unix commands and structured filesystem ops from the iii engine: exec,
  background jobs, and a structured fs (ls/stat/mkdir/rm/chmod/mv/grep/sed/
  read/write, jailed only if fs.host_roots is configured), all forwardable
  into a sandbox microVM.
---

# shell

The shell worker is the single door every agent uses to touch the OS: run a
build, call a CLI, read a file, list a directory. Routing it all through
`shell::*` and `shell::fs::*` keeps a denylist, timeouts, output
caps, and an optional host-root jail (unjailed by default — see Boundaries)
in one enforceable place. Both surfaces take an
optional `target` field that forwards the call into a live `iii-sandbox`
microVM, so the same denylist gates host and sandbox execution alike.

Host-targeted `shell::exec` is not an isolation boundary. The denylist is a
regex tripwire on `argv.join(" ")`, and any interpreter (`sh`,
`node`, `python3`) can construct any forbidden token at runtime to bypass it.
Run untrusted input with `target: { kind: "sandbox", sandbox_id }`. Prefer the
`shell::fs::*` backends over `exec`-ing `ls`/`stat`/`grep`/`rg`: they stay
in-process, honor `fs.host_roots` when it's configured, and return
structured results.

Sandbox forwarding (and `shell::fs::*` into a VM) requires the `iii-sandbox`
worker; `iii call compose::add worker=ide` does not pull it in. To surface `shell::*` to LLM
agents, pair with the `skills` worker.

## When to Use

- Run a one-shot command and block for its full output: `git status`, `wc`,
  `head`, a quick compile probe (`shell::exec`).
- Kick off long work (build, watcher, wide grep) without blocking the turn,
  observe its completion, then read its output (`shell::exec_bg` +
  `shell::on-job-finished` + `shell::status`).
- Survey or terminate in-flight background jobs (`shell::list`, `shell::kill`).
- List, stat, or read files with structured output instead of shelling out to
  `ls`/`stat`/`cat` (`shell::fs::ls`, `shell::fs::stat`, `shell::fs::read`).
- Search or rewrite across a tree without spawning `rg`/`sed`
  (`shell::fs::grep`, `shell::fs::sed`).
- Create, move, remove, or re-permission paths (jailed only if
  `fs.host_roots` is set)
  (`shell::fs::mkdir`, `shell::fs::mv`, `shell::fs::rm`, `shell::fs::chmod`).
- Persist a generated artefact, or bootstrap files into a sandbox, by streaming
  bytes to a path (`shell::fs::write` with a `target`).

## Boundaries

- Host `shell::exec` is not a security sandbox: the denylist is bypassable by
  any interpreter. Run untrusted commands with `target: sandbox`
  (needs `iii-sandbox`).
- `shell::fs::*` honors `fs.host_roots` as a jail WHEN it's set — empty (the
  shipped default) means unjailed, confined only by `fs.denylist_paths` — and
  always refuses denylisted paths regardless; paths must be absolute (unless
  jailed, where a relative path resolves against the primary root) and
  symlinks are never followed.
- In a harness session every call carries a trusted `fs_scope.root`. Under
  the `workspace` boundary (harness `filesystem_boundary`), `coder::*`,
  `shell::fs::*` and an exec `cwd` refuse paths outside that root and the
  session's grants (`C220`/`S220`, `C215`/`S215`); under `configured_roots`
  the root is only the default directory for relative paths.
- A host `shell::exec` running `git worktree add` that creates a worktree and
  names its directory on the command line moves the session there, for the
  rest of the turn and later turns. Run it as the only call of its step; use
  relative paths in the new worktree only after the session-context note
  confirms the move (calls already written in the same step are re-anchored).
  Under `workspace` the old checkout leaves scope and the new worktree needs
  no grant; under `landlock` it must be where the exec can write (root,
  grants, `fs.exec_writable`).
  `git worktree remove` of the worktree you are rooted in returns the session
  to the main checkout, and `git worktree move` of it takes you along. Under
  `landlock` that way back needs the worktree's parent and the main checkout
  writable for the exec; otherwise git empties the worktree, unregisters it
  and fails, and you stay in the empty directory. For a worktree meant for a child or a side look, pass
  `follow_worktree: false` on the call: a worktree it adds does not move you
  (removing or moving the one you are rooted in still takes you back or
  along). `worktree::create` does not move you either.
- With `fs.exec_confinement: landlock`, a session's host `shell::exec` /
  `exec_bg` can write only under its root, its grants, the repository's git
  dir and `fs.exec_writable` (`/tmp`, `/dev`, caches, toolchains); reads stay
  open. Without Landlock such a call fails closed with `S222`.
- Sandbox-backed background jobs cannot be hard-killed: `shell::kill` flips the
  record but the in-VM process runs until its `timeout_ms` (or `sandbox::stop`).
- Not for inlining file bytes into an LLM tool result: `shell::fs::read`/
  `write` move bytes over channels; use the `harness` worker's
  `harness::fs::read_inline` wrapper for inline reads on the web surface.
- No batch or glob form for single-path ops (`mv`, `rm`, `stat`, …); loop in the
  caller.
- Not a package manager, editor, or migration tool; for SQL use the `database`
  worker.

## Functions

- `shell::exec`: run a command in the foreground and return its
  stdout, stderr, exit code, and timing; blocks until exit or timeout. On the
  host target a process the command leaves in the background is not waited for
  (`output_open: true`): each stream is read until a second of silence after
  the command exits, or until the timeout if that process keeps writing. Start
  one that must stay up with `shell::exec_bg`. Sandbox
  execution is fully valid (`target: { kind: "sandbox", sandbox_id }`); only the
  host-only override fields — `stdin` (string piped to the program's stdin, then
  EOF), plus `cwd`/`env` — are rejected with `S210` when supplied on a sandbox
  target, because the sandbox exec protocol does not forward them.
- `shell::exec_bg`: spawn a command as a background job and return
  a `job_id` immediately. Host-targeted jobs run until they exit, `shell::kill`
  terminates them, or `harness::stop` stops the session that started them — unbounded by default, capped only when the operator sets a
  positive `max_bg_timeout_ms` (default `0` = unbounded), after which a runaway
  job is killed and its status becomes `killed`. Sandbox jobs honor `timeout_ms`.
  Same optional host-only `stdin` as `shell::exec`. Host commands run without a
  terminal: one that needs it (a password or host-key prompt) fails, and a job
  that stays stopped for 30 seconds is killed with the reason in its stderr.
- `shell::status`: fetch one job's full record: state, exit code, and captured
  stdout/stderr. A running host job shows the last 8 KiB of each stream, flagged
  truncated when there is more, and the kept output once it ends. A missing id
  (never existed, aged out past `job_retention_secs`, or lost when the worker
  restarted; job records live only in its memory) returns an `S211` ("no such
  job") error.
- `shell::list`: enumerate current jobs as lightweight summaries (no argv,
  stdout, or stderr).
- `shell::kill`: terminate a running background job by `job_id`.
- `shell::servers::list`: the programs that listen on a port and were started
  from a chat (port, address, name, folder, `session_id`, `can_stop`, and in
  `also_ends` the ports of those that end with it); `all: true` adds the
  others, and one that can't be looked into (often another user's) has a port
  and no name. `url` is a guess:
  nothing has asked the port. A server
  without `session_id` is another chat's or nobody's. Look here before you start
  a second dev server.
- `shell::servers::stop-own`: stop one that was started in your own chat, by its
  `id`, with what it started and what is in `also_ends`. If one of them is
  another chat's or nobody's, it is refused (`not_this_chat`): ask the person, who can stop it in the console.
- `shell::config-status` *(operator/automation only — not agent-callable)*:
  report the last hot-reload outcome — `last_outcome` (`applied`/`rejected`),
  `last_error`, and `rejected_reloads` (count since boot). A rejected outcome or
  non-zero count means a stored config was refused and shell is enforcing an
  older policy than the central store. Takes no arguments.
- `shell::fs::ls`: list a directory's entries with structured metadata.
- `shell::fs::stat`: read one path's metadata (size, mode, symlink flag).
- `shell::fs::mkdir`: create a directory, optionally with missing parents. Returns `{ created: bool, path: string, already_existed: bool }`.
- `shell::fs::rm`: remove a file or directory, optionally recursive. Returns `{ removed: bool, path: string, was_present: bool }`.
- `shell::fs::chmod`: change a path's mode, and optionally its uid/gid. Returns `{ entries_changed: u64, path: string, recursive: bool }`. **Note**: the field was renamed from `updated` to `entries_changed` — callers relying on `updated` must migrate.
- `shell::fs::mv`: rename or move one path within the jail. Returns `{ moved: bool, src: string, dst: string, overwrote: bool }`.
- `shell::fs::grep`: recursive regex search across a tree, returning structured
  matches.
- `shell::fs::sed`: regex find-and-replace across one file or many.
- `shell::fs::write`: write a file. Simplest form is inline string `content`
  (host target only): `{ path, content: "file text" }`, with `mode` (octal,
  default `"0644"`) and `parents: true`. A `ContentRef` object in `content`
  instead streams large/staged payloads via a channel (temp file + atomic
  rename) and is **required** for sandbox targets. Batch form: pass
  `files: [{ path, content, mode?, parents? }, ...]` to write several files in
  one host call; the response then carries per-file `files: [{ path,
  bytes_written }]` (a single-file write leaves `files` empty).
- `shell::fs::read`: stream a file's bytes out through a channel.

Every `shell::fs::*` call accepts the same optional `target` as `exec`, so host
and sandbox share one wire shape; reads and writes move bytes over SDK channels
rather than inlining them.

## Observable functions

The worker hosts five private event functions: observe them, never call
them. An agent observes through `harness::observe`
(`{ function_id, args?, filters?, once? }`); a worker uses `iii.observe`.

- `shell::on-job-finished`, args `{ job_id? }`: called once when a
  background job finishes, is killed, or fails, with
  `{ job_id, argv, status, exit_code, started_at_ms, finished_at_ms, duration_ms, stopped_by? }`.
  `stopped_by: "person"` is no crash: a person stopped it, so don't start it
  again unasked.
  Pass your own `job_id` to `shell::exec_bg` and observe it before starting
  the job, or observe the returned one: an observer added after its job
  finished receives the event while the job is retained. Read the output
  with `shell::status`.
- `shell::on-changed`, args `{ path, include_ignored? }`: a system-level
  directory watch. Every change under `path` reaches the observer, whoever
  made it: `coder::*` calls, `shell::exec` side effects, or an editor
  outside the engine. Event: `{ path, kind, root, dir, ignored }` with
  `kind` ∈ `created | modified | deleted`, `path` relative to `root`, `dir`
  true for directories (skip those when opening files). Events coalesce per
  path in a short window (create + write = `created`; deletion supersedes),
  `.git` internals are filtered, and delivery is fire-and-forget. Ignored
  paths (git-ignored, or `data/`, `config/`, `.iii/`, `node_modules/`
  outside a repository) are not delivered unless the observer sets
  `include_ignored: true`: an observer on a project root would otherwise fire on
  the engine's own data writes. Read content on demand via
  `coder::read-file`; the event carries none.
- `shell::on-git-changed`, args `{ path }`: one call per ~200 ms batch when
  the repository `path` sits in changes state, with
  `{ path, worktree?, git_dir?, common_dir?, changes }` (`head`, `index`,
  `refs`, `worktrees`, `repository`).
- `shell::servers::on-changed`, args `{ all? }`: what `shell::servers::list`
  answers, once at first and again when it changes, without any `session_id`
  and `job_id`: list again to see which are yours.
- `shell::turns::on-changed`, no args (filter on `input.session_id`):
  `{ session_id }` when a session's change history (`shell::turns::list`)
  changes.

## Code files (`coder::*`)

The shell worker also serves the `coder::*` code-file surface (formerly a
standalone worker) over the **same jail** (`fs.host_roots`): `coder::info`
(discover roots/caps first), `coder::read-file` (windowed + batch reads),
`coder::search` (add `respect_gitignore: true` to skip ignored files,
`fuzzy_paths: true` to rank path matches like an editor's quick open),
`coder::list-folder`, `coder::tree`, and the batched
`coder::create-file` / `coder::update-file` / `coder::delete-file` /
`coder::move`. Prefer these structured ops over editing files through
`shell::exec`. They return `C2xx` error codes (distinct from `shell::*`'s
`S2xx`); protected paths are the shared `code.non_accessible_globs`.
`coder::list-templates` lists the worker templates (`code.templates`: a local
`dir`, or a cached git clone) with their language and the compose containers
they need.
`coder::scaffold-worker { template, name, directory?, operation_id?, start_after? }`
writes one into a missing or empty folder whose last segment is `name`
(default `workers/<name>`), all or nothing, then adds it to the stack in the
same call (`compose::add` with the worker, its `start_after` and the
`requires` the stack lacks): a name the stack already has fails `C235`
before any write, and the result carries `operation_id` and `started`, or
`start_error` with the files kept. `start: false` writes the files only and
returns `compose_add`, the `compose::add` payload to send whole, adding
`start_after` to its entry and missing `requires` as more entries (never the
bare `worker` string form, which drops the scripts). It adds to the stack
the ide runs in, so a harness session without `compose::add`, or whose
`compose::add` the approval gate would not allow outright, gets the files
only, with a note (an explicit `start: true` is refused there); its own
`compose::add` then goes through approval as usual.
