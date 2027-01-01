# ide

Run Unix commands, background jobs, and structured filesystem operations from the iii engine, on the host or forwarded into a sandbox microVM.

### Native Windows host runtime

The interactive terminal uses ConPTY and the worker's `ComSpec` (normally `cmd.exe`). Pass an explicit executable and `args` to run another program. Per-call environment overrides cannot select `ComSpec` or change `Path`; Windows environment names are case-insensitive. Ctrl+C initiates worker shutdown. Host cancellation targets the owned child handle, not an arbitrary PID; it does not guarantee termination of descendants. Scoped host exec requiring Landlock returns `S222` before spawning on Windows. A working directory is not a confinement boundary.

## Notice: renamed from `shell`

This worker used to be called `shell`. Only its identity changed, so nothing that talks to it needs to be rewritten:

- worker name, binary, Cargo package and registry entry: `shell` → `ide` (`iii call compose::add worker=ide`, `npx skills add iii-hq/workers --skill ide`)
- source directory: `shell/` → `ide/`; dependents pin `ide` in their `iii.worker.yaml`
- renamed with it (2026-09-17): the console page id, the UI asset scope (`ide/page.js`, `data-iii-ui="ide"`) and the configuration entry are `ide`; a stored `shell` configuration value is carried over to `ide` once on boot
- unchanged on purpose: the `shell::*` function ids (`shell::exec`, `shell::fs::*`, `shell::pty::*`, …), `coder::*` and the `data/shell/` data directory

## Install

```sh
iii call compose::add worker=ide
```

Sandbox-targeted execution and `shell::fs::*` forwarding need the `iii-sandbox` worker; `iii call compose::add worker=ide` does not pull it in. To surface `shell::*` to LLM agents, pair with `iii-directory`:

```sh
iii call compose::add worker=iii-sandbox worker=iii-directory
```

## Skills

Install the `shell` agent skill for Claude Code, Cursor, and 30+ other agents:

```bash
npx skills add iii-hq/workers --skill ide
```

Browse or install every worker skill at once:

```bash
npx skills add iii-hq/workers --list
npx skills add iii-hq/workers --all
```

## Running

The binary needs no required environment variables — it boots against a local
engine with pure defaults. The full operator surface:

| Knob | Default | What it does |
|---|---|---|
| `--url <URL>` / `III_URL` env var | `ws://127.0.0.1:49134` | WebSocket URL of the iii engine. The CLI flag wins over the env var. |
| `--config <path>` | `./config.yaml` | Seed config sent as `initial_value` on FIRST registration only; the stored value wins afterwards (see [Configure](#configure)). |
| `--version` | — | Print the worker version (also registered with the engine as worker metadata). |
| `RUST_LOG` env var | `info` | Log filter (tracing `EnvFilter` syntax, e.g. `RUST_LOG=ide=debug,info`). |

If the engine is unreachable at boot, a pre-connect probe (run detached, so it
never delays startup) logs one ERROR ("engine unreachable at <host>:<port> —
is the iii engine running? Set --url or the III_URL env var...", logging the
resolved host/port rather than the raw URL) and the worker keeps retrying in
the background every 2s — it never exits, so supervised deployments recover
as soon as the engine is up.

A `--config` seed file that exists but fails to parse (for example, one still
carrying 0.6.x keys) aborts boot rather than silently falling back to the
permissive built-in default — see [Upgrading to 0.7.0](#upgrading-to-070). A
genuinely missing file still falls through gracefully to the stored value or
the built-in zero-config default.

## Configure

Settings are managed through the central `configuration` worker. On boot, the shell worker registers its schema (id `shell`) and fetches the live value over RPC — that live value is the authoritative config, not a local file. The optional `--config <path>` flag (default `./config.yaml`) provides the `initial_value` sent on first registration only; once registered, subsequent boots pull the stored value from the `configuration` worker. When the config changes, the worker hot-reloads the security policy and fs backend automatically (see [Hot-reload](#hot-reload)).

The worker refuses to start unless `fs.host_roots` is set, or `fs.allow_unjailed: true` is explicitly opted in, because an unset root exposes the whole host filesystem behind only the advisory denylist.

By default, `mkdir`/`chmod`/`write` reject modes carrying setuid/setgid/sticky bits (the top octal digit, e.g. `4755`) with `S210`, since they are a privilege-escalation primitive when the worker runs as root. Set `fs.allow_special_bits: true` only if your workload genuinely needs them.

```yaml
max_timeout_ms: 120000       # foreground exec hard cap; per-call timeout_ms is clamped to this
max_bg_timeout_ms: 0         # host bg job hard cap in ms; 0 = unbounded (foreground uses max_timeout_ms)
default_timeout_ms: 30000    # applied when the caller omits timeout_ms (code default 10000)
max_output_bytes: 1048576    # 1 MiB; stdout/stderr past this set *_truncated
env:
  inherit: true              # forward the worker's env to children; per-call dangerous keys still blocked
  # a command does not inherit III_URL, III_COMPOSE_NAMESPACE, III_COMPOSE_FILE, III_COMPOSE_DIR or III_CONFIG_NAME (its `iii` finds its own project's engine); pass III_URL in the call's `env` or list the key in allow to hand it one
  # with inherit: false, git over SSH needs SSH_AUTH_SOCK in allow, which gives every child command the agent's keys: add it only if that is intended
  allow: [PATH, HOME, LANG, LC_ALL, TERM]  # forwarded when inherit is false, along with the engine's telemetry opt-outs (III_TELEMETRY_ENABLED, III_TELEMETRY_DEV, CI markers); has no effect on per-call `env` (deny-only — dangerous keys never settable)

# Command policy is deny-only: allow/ask policy lives in the approval-gate.
# denylist_patterns are advisory regex over argv.join(" "), a tripwire for
# catastrophic mistakes only, NOT a security boundary. Command-shaped
# patterns are anchored to argv[0] (tolerating a sudo/doas/nohup/env/timeout
# wrapper) so `grep -rn shutdown src/` is not rejected but `sudo shutdown -h
# now` still is; argument-shaped ones (rm -rf /) stay unanchored. See the
# shipped config.yaml for the full patterns.
denylist_patterns:
  - "rm\\s+-rf\\s+/"
  - "^(\\S*/)?mkfs"
  - "^(\\S*/)?dd\\s+if="

max_concurrent_jobs: 16      # exec_bg past this is rejected
job_retention_secs: 3600     # finished jobs pruned after this

fs:
  host_roots: []             # jail roots for shell::fs::*/cwd; empty = unjailed (the shipped default); first entry = primary
  allow_unjailed: true       # explicit opt-in to running with no jail root (required whenever host_roots is empty)
  max_read_bytes: 16777216   # 0 = unlimited (reads stream; cap bounds caller cost)
  max_write_bytes: 16777216  # 0 = unlimited
  denylist_paths: [/etc/passwd, /etc/shadow]  # primary protection while unjailed; defense in depth once you set host_roots
  allow_special_bits: false  # permit setuid/setgid/sticky bits in mode (default false)
  exec_confinement: "off"    # landlock = a host exec carrying fs_scope writes only under its root, grants, git dir and exec_writable; fails closed (S222) without Landlock
  exec_writable: [/tmp, /dev, ~/.cache, ~/.cargo, ~/.local/share/pnpm, ~/.gnupg]  # extra writable paths for a confined exec; missing paths skipped

sandbox:
  enabled: true              # false -> every target: sandbox call returns S210

commit_messages:             # the Commit panel's Generate button (read live on every call)
  model: null                # router model id ("provider::model" or bare); null = the router's small model, or the chat's model with an llm-router too old for that
  thinking: low              # default|minimal|low|medium|high|xhigh; "default" sends no reasoning override; the router's `writing` settings have their own
  instructions: ""           # free text appended to the prompt, e.g. "Use Conventional Commits"

code:
  templates:                 # worker templates for coder::list-templates / coder::scaffold-worker
    dir: null                # local templates checkout (repo root or its iii/ dir), read on every call; III_TEMPLATE_DIR overrides
    url: https://github.com/iii-hq/templates.git  # shallow-cloned when dir is unset; III_TEMPLATE_URL overrides
    ref: main                # branch or tag to clone
    cache_dir: data/shell/templates  # clone cache; relative paths resolve against III_COMPOSE_DIR
    refresh_secs: 600        # clone again after this long (or on coder::list-templates refresh: true)
```

### Zero-config default

With no `--config` file and no value stored in the `configuration` worker, the worker seeds a built-in default on first registration — so it boots with nothing configured (database-style). That built-in default is the shipped [`config.yaml`](config.yaml): unjailed (`fs.allow_unjailed: true`, empty `host_roots`), env forwarded, deny-only exec with a catastrophic-only denylist (kept in sync by a unit test). Unjailed means `shell::fs::*` and `shell::exec`'s per-call `cwd` operate against the real filesystem, confined only by `fs.denylist_paths` — matching `shell::exec` itself, which has never been confinement-based. `coder::*` follows the same policy, keeping the engine workspace cwd + `/tmp` only as relative-path anchors. Set `fs.host_roots` to jail all of them. If the stored value is later nulled, the worker does not silently fall back to this seed: boot fails closed and a hot-reload keeps the last-good config. A config that is *present* but leaves `fs.host_roots` unset (without `fs.allow_unjailed: true`) also fails closed — the failure mode only disappears once you explicitly opt in, one way or another.

Host `shell::exec` is not a security boundary: any interpreter (`sh`, `node`, `python3`) can construct a denylisted token at runtime and bypass the regex. Run untrusted input with `target: { kind: "sandbox", sandbox_id }`, which forwards through the `iii-sandbox` microVM. The denylist still applies on top of either backend.

### Per-call `cwd`, `env`, and `stdin` (host target)

`shell::exec` and `shell::exec_bg` each accept optional fields so an agent can scope a single command to a directory, set specific env values, and feed it standard input without wrapping everything in `sh -lc` (which would blur what the argv actually was):

- **`cwd`** (string): the working directory for this one call. It is confined to the fs jail **exactly** like `shell::fs::*` paths — jail-relative when `fs.host_roots` is set (else absolute), canonicalized, and required to resolve inside a jail root and miss `denylist_paths`. A `cwd` that escapes the jail returns `S215`; one that doesn't exist or isn't a directory returns `S211`/`S210`. Omit it to use the configured `working_dir` (unchanged default).
- **`env`** (object of string→string): per-call environment values. Deny-only, like the exec/fs command policy: a key may be set to **any** value **except** an exec-hijacking key — `PATH`, `IFS`, `HOME`, every `LD_*`/`DYLD_*` variant, and other loader/lookup-path and interpreter startup-file keys (`GCONV_PATH`, `BASH_ENV`, `ENV`, `PYTHONSTARTUP`, `PERL5OPT`, `RUBYOPT`, `NODE_OPTIONS`, …), which are rejected unconditionally. `env.allow` plays **no role** in this gate at all — that list's only job is which vars get *forwarded* from the worker's own environment when `env.inherit` is false (see [Configure](#configure)); it has nothing to do with what a per-call override may set. Supplying a dangerous key rejects the **whole call** with `S210` (the offending key is named); the env is never silently dropped. A per-call value overrides the value that would otherwise be forwarded for that key. So an agent can do `NODE_ENV=test` freely, but can never inject `PATH`, `HOME`, or `LD_PRELOAD`.
- **`stdin`** (string): written to the program's standard input, which is then closed (EOF). Use it to feed `tee`, `patch`, `cat`, or any stdin filter instead of a shell heredoc. Omit it and stdin is `/dev/null`.

One variable is the worker's own: `III_STARTED_FROM_SESSION`, the iii session id of the chat a command was started from. Everything the command starts inherits it, so a server it leaves running can be shown with its chat. The harness names the session on an agent's `shell::exec` and `shell::exec_bg`; a page names it for a person in [`started_for`](#background-job-completion-shellon-job-finished). Without a chat, and in a terminal, the variable is not there. A call whose `env` names it is refused (`S210`). It is for showing, and gives one right: that chat's agent may stop the server with `shell::servers::stop-own`. That is safe with a variable any program can write, because a program can only write it for itself and for what it starts: a wrong one gives that program away and no other. An `III_SESSION_ID` the worker itself was started with reaches no command and no terminal either.

All three fields are **host-only**. The `sandbox::exec` protocol does not forward `cwd`/`env`/`stdin`, so a sandbox-targeted call that supplies any of them is rejected with `S210` rather than silently ignoring it. Omit them and behaviour is identical to prior versions.

### Git reads (host target)

A `git --no-optional-locks <subcommand>` sent through `shell::exec` that reads (`status`, `diff`, `log`, `show`, `blame`, `stash list` and the like) runs git by itself: without the file watcher, hooks, filters, merge drivers, diff tools and signature programs set up in the repository, and without fetching anything. The IDE page, the GitHub page and the console's side panel send their reads this way. Any other git runs as given, and so do `archive`, `describe`, `difftool`, `pack-redundant`, `range-diff`, `stash show` and `whatchanged`, and every git sent through `shell::exec_bg`. What to expect from such a read:

- A file that only a filter makes equal to the last commit, as with Git LFS, can show as changed until an ordinary `git status` has run in the folder, also in the question before a worktree is removed. The page sees to that itself after its own checkout, merge, rebase, pull, revert, rollback or stash, in a worktree it makes, and before it merges one without squash.
- A diff has such a file as it is on disk, not as it would be committed. So the page's Generate gives the model only its name, and Copy as patch and Create patch ask to leave it out.
- Changes inside a submodule do not mark it as changed; a new commit there does, unless its `ignore` setting is `all`. Such a submodule is left out, staged or not.
- In a partial clone, what needs an object the clone does not have fails with git's own message.
- A filter, merge driver or hook whose name has a `=` in it, or is not UTF-8, cannot be switched off, so the read fails and names it.
- The names of filters, merge drivers and hooks are looked up right before the read, so one that is added in between is not switched off.
- `reflog -p`, `status -v -v`, and an explicit `--textconv` or `--ext-diff`, still use the diff tools set up.

### Harness session scope (`fs_scope`)

The harness stamps a trusted `fs_scope { root, grants, boundary }` on every `shell::*`/`coder::*` call of a session. What `root` means depends on `boundary`, which the harness's `filesystem_boundary` config picks (`auto`, the default, is `workspace` only in a project that has approval-gate):

- `workspace`: `coder::*`, `shell::fs::*` and an exec `cwd` stay inside `root` plus `grants` (`C220`/`S220` for a path in an allowed root but outside the session, `C215`/`S215` otherwise).
- `configured_roots`: `root` only anchors relative paths and is the default exec `cwd`; `fs.host_roots` is the jail.

**What only a person changes.** An agent's calls that write files (`coder::*`, `shell::fs::*`, `shell::turns::revert`) leave iii's own files in the folder it runs in alone, whatever `root`, `grants` and `boundary` are:

- in `config/`, the permission and Chat settings: the entries `approval-gate`, `harness` and `harness-chat`, by their name alone or after `<namespace>-`. The `id` in a file counts as well as its name, as for the engine;
- in `data/`: `harness-projects.json`, `harness-folders.json`, `state/`, `session-manager/`, `queue/`, `shell/` and `configuration/`.

A delete, a move or a chmod of a folder that holds one of them is refused too. The answer is `C220`/`S220` without a folder request, so there is no card, and it tells the agent what to ask the person. A recursive `shell::fs::sed` over such a folder needs a narrower `path` or an `include_glob`. The other settings files in `config/`, reads, and what a person does in the IDE page and the console are as before.

What a host `shell::exec`/`exec_bg` process writes is a separate switch: with `fs.exec_confinement: landlock`, a scoped exec may write only under `root`, `grants`, the root's git dir and `fs.exec_writable`, in either mode. Reads stay open, and setuid binaries do not work in a confined exec. Without Landlock the exec fails closed with `S222`. Unscoped execs (the console terminal, other workers) and sandbox targets are never confined.

### The session follows a worktree it creates

When a session's host `shell::exec` runs `git worktree add`, git registers a new worktree, and that directory's name appears on the command line, the session moves there: `shell::turns::on-post-call` answers the harness with `mutations.fs_scope.root`, and the rest of the turn and later turns run in the new worktree (in the same subdirectory when the root was one and it exists there). The proof is git's worktree list before and after the call, not the exit code or argv parsing, so `-C`, `sh -c` and relative paths work; a directory named only through a shell variable or a script, or whose name has whitespace, does not move the session.

- Run the `git worktree add` as the only call of its step. Use relative paths in the new worktree only after the session-context note confirms the move; calls already written in the same step are re-anchored to it.
- Under `workspace` the old checkout leaves the session's scope and the new worktree needs no grant. With `fs.exec_confinement: landlock` the worktree must be where the exec could write (the root, a grant or `fs.exec_writable`); under `configured_roots` it must be inside `fs.host_roots`. A denylisted directory is never adopted.
- `git worktree remove` of the worktree the session is rooted in returns it to the repository's main checkout, and `git worktree move` of it takes the session along; moving any other worktree does not move the session. With `fs.exec_confinement: landlock` that way back needs the worktree's parent and the main checkout writable for the exec (a grant or `fs.exec_writable`); otherwise the exec cannot delete its own root, so git empties the worktree, drops its registration and then fails, and the session stays in that empty directory.
- With `follow_worktree: false` on the call (a boolean, default `true`), the session stays in its folder: a worktree that call adds does not move it. The session's own worktree behaves as above: moved, it takes the session along; removed, the session returns to the main checkout, even when the same call adds another worktree (unless that one is at or under the removed folder).
- For a worktree meant for a child or a side look, pass `follow_worktree: false` or use `worktree::create`; neither moves the caller.

## Quick start

```sh
npm install iii-sdk
```

```ts
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')

const result = await iii.call({
  function_id: 'shell::exec',
  payload: { command: 'echo', args: ['hello'] },
})

console.log(result)
```

A script like this started through `shell::exec` or `shell::exec_bg` does not see the worker's `III_URL`, so it falls back to `ws://127.0.0.1:49134`: pass `III_URL` in that call's `env` (or list it in `env.allow`) to point it at an engine.

The example runs on the host. The same payload retargets at a microVM with `target: { kind: 'sandbox', sandbox_id: '<uuid>' }`. The other entry points are `shell::exec_bg`, `shell::status`, `shell::kill`, `shell::list`, `shell::config-status`, plus the `shell::fs::*` family (`ls`, `stat`, `read`, `write`, `grep`, `sed`, `mkdir`, `rm`, `chmod`, `mv`).

## Functions

| Function | Purpose |
|---|---|
| `shell::exec` | Run a command in the foreground; returns stdout, stderr, exit code, and timing. Blocks until exit or timeout; on the host target a process the command leaves in the background is not waited for (`output_open: true`): each stream is read until a second of silence after the command exits, or until the timeout if that process keeps writing. Start one that must stay up with `shell::exec_bg`. Accepts optional host-only `cwd` (confined to `fs.host_roots` when set, else absolute), `env` (deny-only, gated by a dangerous-key denylist), and `stdin` (string piped to the program's stdin, then EOF) — see [Per-call `cwd`, `env`, and `stdin`](#per-call-cwd-env-and-stdin-host-target). `follow_worktree: false` keeps the session in its folder when the command adds a git worktree — see [The session follows a worktree it creates](#the-session-follows-a-worktree-it-creates). |
| `shell::exec_bg` | Spawn a command as a background job; returns `{ job_id, argv }` immediately. Accepts an optional caller-chosen `job_id` on host and sandbox targets so you can [observe its completion before starting the job](#background-job-completion-shellon-job-finished). Host-targeted jobs run until they exit or `shell::kill` terminates them — unbounded by default, and capped only when the operator sets a positive `max_bg_timeout_ms` (default `0` = unbounded), after which a runaway job is killed and its status becomes `killed`. Sandbox jobs honor `timeout_ms`. Same optional host-only `cwd`/`env`/`stdin` as `shell::exec`. Host commands run in their own session, without a terminal: one that needs it (a password or host-key prompt) fails, and a job that stays stopped for 30 seconds is killed with the reason in its stderr. `description` says what the job is, for the person who sees it in the Chat ("Dev server"). A job that still runs when the worker ends is killed with it, [also after a crash](#background-jobs-and-the-worker). |
| `shell::status` | Fetch one job's full record: state, exit code, and captured stdout/stderr. A running host job shows the last 8 KiB of each stream, flagged truncated when there is more, and the first `max_output_bytes` once it ends (a stream that a grandchild holds open past the job's end keeps the last 8 KiB). A missing id — one that never existed, aged out past `job_retention_secs`, or was lost when the worker restarted (job records live only in its memory) — returns an `S211` ("no such job") error that says so. |
| `shell::list` | Enumerate current jobs as lightweight summaries; argv, stdout, and stderr are redacted. |
| `shell::kill` | Terminate a running background job by `job_id`, or what a finished job of a harness session left running in its process group (its `status` stays what it was). Sandbox jobs cannot be hard-killed: the record flips to `killed` but the in-VM process runs until its `timeout_ms` (or `sandbox::stop`). |
| `shell::kill-session-jobs` | *(harness-internal — not agent-callable)* Kill every running background job of the given `session_ids`, and what a finished one left running in its process group; returns `{ killed }`. The harness stamps the calling session on each agent's `shell::exec_bg`, and `harness::stop` calls this for the stopped session tree. A job whose call named no session never matches. |
| `shell::background::list`, `::read`, `::stop` | *(harness-internal — not agent-callable)* The background jobs of `session_ids` for the person's Chat, which reads them through the harness's `iii::background::*`: see [Background jobs in the Chat](#background-jobs-in-the-chat-shellbackground). |
| `shell::servers::list` | The programs that listen on a port and were started from a chat; `{ all: true }` adds the others. Read only. See [Running servers](#running-servers-shellservers). |
| `shell::servers::stop` | *(the person's click, not agent-callable)* Stop one server by its `id`: `{ id, asked? }` → `{ state: "stopped" \| "gone" }`. See [Running servers](#running-servers-shellservers). |
| `shell::servers::stop-own` | An agent's stop, for a server that was started in its own chat: `{ id }` → `{ state: "stopped" \| "gone" }`. See [Running servers](#running-servers-shellservers). |
| `shell::config-status` | *(operator/automation only — not agent-callable)* Report the last hot-reload outcome: `last_outcome` (`applied`/`rejected`), `last_error`, and `rejected_reloads` (count since boot). A rejected outcome or non-zero count means a stored config was refused and shell is enforcing an older policy than the central store. Takes no arguments. |
| `shell::fs::ls` | List a directory's entries with structured metadata, sorted by name and paginated: `page` (1-based, default 1), `page_size` (default 500, max 2000); the response carries `total`, `page`, `page_size`, `has_more`. |
| `shell::fs::stat` | Read one path's metadata (size, mode, symlink flag). |
| `shell::fs::mkdir` | Create a directory, optionally with missing parents. Returns `{ created, path, already_existed }`. |
| `shell::fs::rm` | Remove a file or directory, optionally recursive. Returns `{ removed, path, was_present }`. |
| `shell::fs::chmod` | Change a path's mode, and optionally its uid/gid. Returns `{ entries_changed, path, recursive }`. (**Breaking**: field renamed from `updated` to `entries_changed`.) |
| `shell::fs::mv` | Rename or move one path within the jail. Returns `{ moved, src, dst, overwrote }`. |
| `shell::fs::grep` | Recursive regex search across a tree; returns structured matches. Keys are singular `include_glob`/`exclude_glob`; the case flag is `ignore_case`. |
| `shell::fs::sed` | Regex find-and-replace across one file or many. |
| `shell::fs::write` | Write a file. Simplest form passes inline string `content` (host target only): `{ path, content: "file text" }`, with `mode` (octal, default `"0644"`) and `parents: true` to create parents. A `ContentRef` object in `content` instead streams large/staged payloads through an SDK channel (temp file + atomic rename) and is **required** for sandbox targets — an inline string on a sandbox target returns `S210`. Batch form: pass `files: [{ path, content, mode?, parents? }, ...]` (host, inline per file) to write several files in one call; the response then carries per-file `files: [{ path, bytes_written }]`. A single-file write leaves `files` empty and returns `{ bytes_written, path }`. Supplying both single `path`/`content` and `files` returns `S210`. |
| `shell::fs::read` | Stream a file's bytes out through an SDK channel. For an inline read on the web surface, use the `harness::fs::read_inline` wrapper instead. |
| `shell::scm::commit-message-config` | *(console only)* The live `commit_messages` settings: `{}` → `{ model: string \| null, thinking, instructions }`. See [Commit messages](#commit-messages-shellscm). |
| `shell::scm::commit-message` | *(console only)* Write a git commit message for a diff, through `router::draft` unless a model is set: `{ changes, recent_subjects?, scope?, fallback_model?, previous?, change? }` → `{ message, model }`. See [Commit messages](#commit-messages-shellscm). |
| `shell::scm::branch-name`, `shell::scm::stash-message` | *(console only)* Write that text through `router::draft`: `{ text, scope?, previous?, change? }` → `{ text, model }`. See [Other texts](#other-texts). |
| `shell::scm::repository` | *(console only)* The repository of a folder: `{ path }` → `{ repository: "owner/name" \| null, host: "github.com" \| null }`, from its git remote `origin`; both or neither. The remote's address stays in the worker, because it can hold a password. `GIT_FAILED` when git couldn't be asked. |

Every `shell::fs::*` call accepts the same optional `target` as `exec`, so host and sandbox share one wire shape.

## Code surface (`coder::*`)

The shell worker also serves the **`coder::*`** code-file functions (the former
standalone `coder` worker, folded in). They are agent-ergonomic, structured
file operations that share `shell::fs::*`'s jail (`fs.host_roots`). When it's
empty (the shipped default — see [Zero-config default](#zero-config-default)),
both surfaces are unjailed and `coder::*` keeps the engine workspace cwd +
`/tmp` only as relative-path anchors.

| Function | Purpose |
|---|---|
| `coder::info` | Discover the jail: roots, caps, response budgets, exclude/non-accessible globs. Call first. |
| `coder::read-file` | Windowed reads (`line_from`/`line_to`), `stat` probe, byte-budgeted full reads, and multi-file batch reads. |
| `coder::search` | Literal/regex content + path search over a folder or one file, with context lines, bounded by match/byte budgets. `respect_gitignore: true` skips what `.gitignore` hides; `fuzzy_paths: true` ranks path matches quick-open style, best first. |
| `coder::list-folder` | Paginated single-folder listing. |
| `coder::tree` | Recursive depth- and per-folder-bounded directory snapshot. |
| `coder::create-file` / `coder::update-file` / `coder::delete-file` / `coder::move` | Batched create, line/regex edits, delete, and atomic rename/move. After create or update writes a `worker-compose.yaml`, the worker asks `compose::validate` about it, and that file's result carries a `notice` when the validator refuses the file's format (codes `INVALID_COMPOSE_FILE`, `UNSUPPORTED_WORKER_SOURCE` and `RESERVED_ENV_OVERRIDE`). The write stands. Each entry is checked after the whole call has written, so two entries that name one file are both judged on what the file holds then. A file with a `$` or a `\` in it, or over `max_read_bytes`, is not checked, and on Windows no file is; a file that mentions `env_file` gets no notice for a reserved name. |
| `coder::list-templates` | The worker templates `coder::scaffold-worker` creates from, with their language and the compose containers they need. Read from `code.templates`: a local `dir`, or a cached shallow clone of `url` at `ref` (`refresh: true` clones it again). |
| `coder::scaffold-worker` | Create a worker from a template in a missing or empty folder whose last segment is the worker name (default `workers/<name>`), all or nothing, with the template's name token replaced in paths and text, and return `compose_add`, the `compose::add` payload to send whole, adding `start_after` to its entry and missing `requires` as more entries (`{ workers: [compose] }`; the bare `worker` string form drops the scripts). Writes go through the `coder::create-file` path and show in the turn summary. |

Roots come from `fs.host_roots` (with the cwd+`/tmp` fallback noted above);
protection globs come from `code.non_accessible_globs` in the shipped
`config.yaml`'s `code:` block — the **same** list `shell::fs::*` enforces.
`coder::*` returns its own `C2xx` codes. Since 0.10.0, shared `C2xx` and
`S2xx` numbers mean the same failure class; coder-only failures are called
out explicitly below:

| Code | Meaning | fs twin |
|---|---|---|
| `C210` | Malformed input: bad payload, illegal line numbers, overlapping ops. | `S210` |
| `C211` | Path not found, permission denied, matched `non_accessible_globs`, or under `fs.denylist_paths` — deliberately ONE code and wording for all four, so a caller can't probe for a denied path's existence. The wording names `coder::info`'s `non_accessible_globs`, so an agent can check a path against them and tell the person it is protected. | `S211` |
| `C213` | `create-file`/`move` saw an existing target and `overwrite=false`. | `S213` |
| `C215` | Path escapes every allowed root, lexically or through a symlink (jailed mode only). | `S215` |
| `C216` | Underlying I/O error. | `S216` |
| `C218` | File exceeds `max_read_bytes`/`max_write_bytes`. | `S218` |
| `C220` | Path resolves inside a configured root but outside the per-call `scope_root` the session is scoped to, or an agent's write reaches [what only a person changes](#harness-session-scope-fs_scope). | `S220` |
| `C221` | Optimistic whole-file save conflict: the file no longer matches `expected_revision`; no bytes were written. | n/a |
| `C230` | Worker templates unavailable: `code.templates.dir` holds no template manifest, or the templates repo cannot be cloned and no cached copy exists. | n/a |
| `C231` | `coder::scaffold-worker` named a template that does not exist or has no `worker:` block. | n/a |
| `C232` | Worker name breaks `^[a-z][a-z0-9]*(-[a-z0-9]+)*$` (1–63 characters), or the scaffold `directory` does not end with the worker name. | n/a |
| `C233` | Scaffold target directory exists and is not empty; nothing was written. | n/a |
| `C234` | Invalid template: a bad `template.yaml` or `worker:` block, a `files:` entry that is absolute, contains `..`, is missing or leaves `worker.dir` through a symlink, a worker file that is not UTF-8 text (binary files are not supported), or no `containers.<worker.compose>` in its `worker-compose.yaml`. Nothing was written. | n/a |
| `C235` | `coder::scaffold-worker` with `start` (the default) found a container named after the worker already in the stack: adding it would repoint that container at the new folder. Checked before any write, so nothing was written; pick another name, or pass `start: false`. | n/a |

No separate install: `iii call compose::add worker=ide` brings the whole surface.

## Terminal sessions (`shell::pty::*`)

The console's terminal runs on this worker: `shell::pty::open` starts a
persistent host PTY, `write` sends base64 keystrokes, `resize` follows the
pane, `attach`/`detach` survive a reload (buffered output replays from a
sequence number, out of a 2 MiB ring buffer), and `close` terminates the
session. These are console plumbing — flagged `internal` and `trace_hidden`,
so their spans stay out of the default trace view; one span per keystroke
buries the work worth reading.

What is typed and what the terminal shows go to the page that opened it, and
nowhere else. `open`, `write`, `attach` and `adopt` carry them, or the keys to
the session: they cannot be observed (`NOT_OBSERVABLE`), their input, answer and
error text are not in the traces, and an error does not repeat what was typed.
The ADE registers the page's own output function so that nobody else observes it
either.

A session runs the user's login shell by default, or the program a caller
names:

| Field on `open` | Meaning |
|---|---|
| `program` | Program to run instead of the login shell, resolved on PATH. A caller that can open a login shell can already run any program by typing it, so this is reach, not privilege — it is what lets a session BE one program, with no shell around it. |
| `args` | argv for `program`; ignored without it. |
| `env` | Extra environment for the session. Deny-only exactly like `shell::exec`'s per-call `env`: an exec-hijacking key (`PATH`, `LD_*`, `DYLD_*`, `BASH_ENV`, ...) refuses the whole call, and so does a key that is not a variable name (`[A-Za-z_][A-Za-z0-9_]*`) — a key like `PATH=/tmp/evil` would otherwise carry its own assignment past the `PATH` rule. |

`cwd` resolves through the same jail as `shell::fs::*`, so what it can reach is
whatever that config says:

- `fs.host_roots` set: a session can only start inside a configured root.
- `fs.allow_unjailed: true` with `fs.host_roots` empty (**the shipped
  default**): there is no root to be inside, and `cwd` reaches the real
  filesystem, held back only by `fs.denylist_paths`.

Either way this bounds where a session STARTS. A login shell can then `cd`
anywhere its user can, which is the point of a terminal.

Output goes to a browser-registered console handler and nowhere else:
`iii::<worker>-ui::pty-output::console-<browser-id>`. The `<worker>-ui`
segment is not pinned to this worker's own page — a worker that runs its own
program in a session serves its own console page, and therefore its own
handler — but the shape is enforced, so a session can never be pointed at an
arbitrary function on the bus.

Each pane carries a font-size stepper (8–40 px, 14 by default; Ctrl or ⌘ +
scroll does the same). The size is a browser preference rather than a worker
setting — the same person reading the same engine from a laptop and from a
wall display wants two different answers — so it is stored per browser and
read by every terminal the console renders, this worker's panes and the
agent-CLI pages alike. A change refits the pane, which resizes the PTY
through the ordinary `shell::pty::resize` path.

### Taking a session back (`shell::pty::adopt`)

The reconnect token is what proves a caller opened a session, and a browser
that loses its storage loses the token while the program keeps running — an
agent still working in a workspace nobody can reach. `shell::pty::adopt` is
the way back, under two rules that keep it from being a way in:

- **The session must be unattached.** A terminal someone is watching is never
  taken from them; only one nobody holds.
- **The new output handler must name the same console page as the old one.**
  The browser id may differ — that is the point — but `iii::claude-ui::…`
  cannot adopt a session whose output went to `iii::pi-ui::…`.

Credentials rotate on adoption, so whatever the previous owner still held
stops working, and an in-flight retry of the old attach cannot resurrect it.
`shell::pty::sessions` is how a page finds its orphan: every session reports
`ui`, the console page it belongs to (a page, never a browser), whether or not
anyone is attached.

`shell::pty::sessions` lists live sessions with their program, cwd, status,
last sequence number, replayable frames and bytes, and current output target.
No credentials: it exists to separate a terminal that shows nothing because
no output arrived from one whose frames the browser dropped.

## Running servers (`shell::servers::*`)

`shell::servers::list` says which programs on this machine listen on a port and
which chat they were started from, so that a chat can show its dev servers.
`shell::servers::on-changed` ([below](#observable-functions)) brings the same
answer when it changes, but for no observer a server's `session_id` or `job_id`:
an agent may observe too, and who may know the chats asks
`shell::servers::list` when the event comes. `{ servers, supported, read_at_ms,
localhost? }`, sorted by port:

| Field of a server | Meaning |
|---|---|
| `id` | Names this program and this port, to stop it. A later program with the same process number has another one. |
| `port`, `host` | Where it listens. `host` is the widest of its addresses: `0.0.0.0` or `::` is the whole network. A program on IPv4 and IPv6 is one server, on two ports it is two, and two programs on one port are two. Helpers in its process group that got the port from it (gunicorn's workers) are part of it. A helper in a group of its own is a server of its own, since a stop of the first one doesn't reach it; Linux tells only one holder of a shared socket, so there it is listed once the first one has let go of it. |
| `url` | `http://localhost:<port>`, a guess. The worker sends no request to any port: a stray one has broken programs that were no web servers. |
| `name` | The program, or the script behind an interpreter (`vite`, not `node`). Never an argument and never the command line, which can hold a password. Absent when the system tells only that the port is taken. |
| `folder`, `started_at_ms` | Its working folder, and when it started. |
| `session_id` | The chat it was started from; a sub-agent's own. Absent when it was started from none (only with `{ all: true }`), for other chats' when a call comes from a chat, and always in the event. |
| `from` | `agent`, `terminal` or `script` (a page started it for a person, such as a project's script; `job_id` names it, and once that job has ended, what it left running says `agent` and has no `job_id`). A terminal of this worker doesn't know its chat yet, so what a person starts in one is only in `{ all: true }`. |
| `job_id` | The background job it runs in, for `shell::status`; for an agent's job also when its command has ended and the server is what it left running. The id is one of this worker's: another shell worker may have the same. Absent wherever the chat is withheld. |
| `group` | Names its process group, to compare with another worker's list of commands that has the same key (`iii_processes::group_key`). Absent when the group's first process has ended and nobody keeps its number. |
| `can_stop`, `why_not` | `false` when a signal to its process group would also reach a part of iii, an agent or a terminal's shell, or when the system doesn't let the worker look into it, with the reason in words. An agent is known when iii started it. Of those somebody starts by hand, Claude Code, Codex, OpenCode and Gemini CLI are known by their program's name; any other is a program like the rest, and ends with a server in its group. |
| `also_ends` | The ports of the other servers in its process group, which end with it, sorted. Counted are all that could be listed, whichever chat they belong to and also without `{ all: true }`. Left out when there are none. |
| `ask_first` | It, or one that ends with it, was started from no chat, or its process group has a program of another chat, whether that one listens or not: stop it only after a question to the person that names the program and its folder. |

**Whose it is** it says itself: a command of this worker has
[`III_STARTED_FROM_SESSION`](#per-call-cwd-env-and-stdin-host-target), an ACP
agent and Claude Code's shells `III_SESSION_ID`, and whatever they start
inherits it, also when the command that started it has ended. Any program can
write any chat into it, but only for itself and for what it starts. Not listed, `all` or not: the
engine, compose and workers, an agent's own process with its helper programs,
and the port a browser is driven through.

**A program the worker can't look into** has a port and an address on Linux and
nothing else, not even a `name`, and can't be stopped here. That is another
user's program, one of its own user that hides itself (`sshd` with a forwarded
port), and in a container also another user's for a worker that runs as root,
unless it has `CAP_SYS_PTRACE`. While somebody observes, the worker looks once a
minute whether it can by now. macOS doesn't tell of other users' ports at all.

**How new it is.** Calls of `shell::servers::list` within a second share one
reading, and `read_at_ms` says when that was. A stop always reads anew.

**Which `localhost`.** The ports are on the one of the `ide` worker. `localhost`
in the answer names it: a worker that shares it has the same
`iii_processes::localhost_key()`, one on another machine or in a container with
a network of its own has another. Without it that is not known.

**Stopping** asks the server's process group to end (SIGTERM) and ends what
still runs after 3 seconds, also one that a server started in its place when it
was asked. The answer is `stopped` once the group is empty. That doesn't say the
port is free: a helper in a group of its own can still hold it, and is then a
server of its own in the next reading. Everything is read again first, so an `id`
of a program that has ended does nothing: `gone`, no error. Two servers that one
command started in one group end together (`also_ends`). There are two functions,
so that what a caller may do never depends on its arguments:

- `shell::servers::stop` is the person's click and reaches every server that
  can be stopped. The harness refuses it to agents, code-runner to scripts, and
  the worker refuses a call that comes from a chat (`not_for_agents`). Without
  `asked: true`, one with `ask_first` is refused with `ask_first`. The worker
  can't prove that a person clicked: a call that doesn't come from a chat counts as
  the person's, also when a program makes it, and `asked` is its word. On the
  machine itself that gives nothing new, since a program that runs there as the same
  user can end these processes without iii.
- `shell::servers::stop-own` is an agent's and reaches what was started in its
  own chat, anything else is `not_this_chat`, also when only a program that ends
  with it names another chat or none. That counts every process in its group,
  not only those that listen. One whose environment can't be read, often
  another user's, counts as the chat's when the program that began its session still
  runs and was started by this worker for the chat: nobody gets into a session who
  wasn't started in it. What another one in the group says of itself doesn't count
  for it. Otherwise it is `not_this_chat`
  too. The chat comes from the harness, in
  the call's metadata, and only on the calls of its own turns. It counts only
  when the harness itself makes the call: the worker asks the engine
  (`engine::workers::info`) whether the calling connection is the one that
  registered `harness::send` in this worker's namespace. A call by another
  harness's agent, a script, a shell or an observer is refused with `no_chat`,
  whatever its metadata says, and so is every call on an engine that doesn't say
  who calls. When the engine doesn't answer the question, it is
  `caller_unknown`, and nothing is stopped. A listener with a list of exposed
  functions has to expose `engine::workers::info` to this worker for that. A
  sub-agent's servers are not its parent's.

Both refuse a server with `can_stop: false` as `cannot_stop`. A background job
stopped this way says so as after a stop in the Chat: `stopped_by` is `user` with
the `note` for its agent, or `agent` after `shell::servers::stop-own`. `user` names
the person's control, and is no proof of who used it. A job that had already ended
by itself says nothing of the sort.

**Beside the Chat's Stop** ([`shell::background::stop`](#background-jobs-in-the-chat-shellbackground)):
that one ends a command an agent left running, whether it listens on a port or
not, and answers at once. This one ends what has a port, wherever it was started:
also by `shell::exec`, by a page, before the worker restarted, or in a process
group of its own that the Chat's Stop doesn't reach. For a server in an agent's
background job both signal the same process group and leave the same record. Only
this one looks first who else is in the group, and answers once it is empty.

Linux and macOS. Where ports can't be read, `supported` is `false` and the list
is empty.

## Commit messages (`shell::scm::*`)

The Commit panel's **Generate** button writes a commit message for the ticked
changes. By default [`llm-router`](https://github.com/iii-hq/workers/blob/main/llm-router/README.md)
writes it with a small model, in the style you set there. The page runs git
and prepares the diff text, and this worker brings the rules for a commit
message. Both functions are console-only (`internal: true`, denied to agents in
`iii-permissions.yaml`: a call spends model budget outside the harness loop's
accounting). Every way needs a provider on `llm-router`.

Who writes:

1. The model in `commit_messages.model`, when you set one.
2. `router::draft`, with the model, thinking and style of the router's `writing`
   settings.
3. The chat's model (`fallback_model`), when `llm-router` is too old to have
   `router::draft`.

After a message was written, **Shorter** and **Try again** under the field change
it, and **Undo** steps back through the versions to what you had typed. When you
edit a written message it is yours: the versions between are gone, and **Restore
draft** swaps it with what you had typed before.

| Function | Request | Response |
|---|---|---|
| `shell::scm::commit-message-config` | `{}` | `{ "model": string \| null, "thinking": string, "instructions": string }` from the live config (`model` trimmed, blank → `null`). |
| `shell::scm::commit-message` | `{ "changes": string, "recent_subjects"?: string[], "scope"?: string[], "fallback_model"?: string \| null, "previous"?: string, "change"?: "shorter" \| "again" }` | `{ "message": string, "model": string }`, `model` being the one that wrote it. |

- **Change a message**: `previous` is the message, `change` says how: `shorter`,
  or `again` for another version. Without `previous`, `change` is ignored.
- **Settings of a project or repository**: `scope` goes to `router::draft` as it is. The
  page sends `["project:<id>", "repo:<owner>/<name>"]`: the chat project whose
  folder holds the checkout (for a worktree, the main checkout) and the
  repository of the remote `origin`, in small letters. Without a harness, a project
  or such a remote that part is left out. When it can't be read, Generate stops and
  says why: the setting it would miss can name another model. The other ways to
  write don't know a scope, so it goes on without one when `commit_messages.model`
  is set or the router has no `router::draft`.
- **Protected files**: of a file `code.non_accessible_globs` protects, the page
  sends the name and not the content.
- **Rules**: an imperative summary of at most 72 characters, an optional
  72-column body, in the style of `recent_subjects`. They are the kind `commit` of
  `router::draft`, so the router's `writing` settings for that kind count too.
  `commit_messages.instructions` win over all of these.
- **Your own model, or the chat's**: asked through `router::complete` (120 s
  timeout, at most 1024 output tokens). `provider::model` is split on the first
  `::` into the router's `provider` and `model`; a bare id sends only `model`.
  `commit_messages.thinking` is sent as `thinking_level`; `default` omits it.
- **A long diff**: 60000 characters are read, and the page sends no more: it keeps
  the start and marks the cut with `[diff truncated]`. Of a longer `changes` from
  another caller, `router::draft` keeps the start and the end, the other ways the start.

### Other texts

**Generate** also writes, with the same Shorter, Try again and Undo, where there is
something to write from:

- a stash's message, from the changes set aside;
- the name of a new branch, from the uncommitted changes it takes along, the
  commit it starts at or the stash it unpacks;
- a new name for a branch, from the subjects of its own commits.

Only `router::draft` writes these. Of a protected file (`code.non_accessible_globs`)
the page sends the name and never the content, for a commit message too.

| Function | Kind | What `text` holds | What comes back |
|---|---|---|---|
| `shell::scm::branch-name` | `branch` | What the branch is for, and recent branch names | A name git takes, at most 64 characters. It may be in use already |
| `shell::scm::stash-message` | `stash` | The changes set aside | One line |

Both take `{ "text": string, "scope"?: string[], "previous"?: string, "change"?: "shorter" \| "again" }`
and answer `{ "text": string, "model": string }`. They are console-only too.

Errors carry `{ code, message }`:

| Code | Meaning |
|---|---|
| `NO_MODEL` | Nothing can write now: `router::draft` found no model that answers, or it doesn't exist and no model was set or passed. |
| `EMPTY_CHANGES` | `changes` is empty or whitespace. |
| `EMPTY_TEXT` | `text` is empty or whitespace. |
| `NO_WRITER` | There is no `router::draft`, and only it writes this kind: start or update `llm-router`. |
| `ROUTER_FAILED` | The call failed. For `router::complete` (provider not configured, `llm-router` not installed, timeout, or a turn that ended in an error) the message names the router's reason; for `router::draft` only a code, never your text. |
| `EMPTY_MESSAGE` | The model answered with no usable text. |

## Two surfaces, one contract

`shell::fs::*` and `coder::*` are two views of the same filesystem, served by
this one worker under ONE policy: the same jail (`fs.host_roots`), the same
unjailed opt-in (`fs.allow_unjailed`), the same protected globs
(`code.non_accessible_globs`), the same operator denylist
(`fs.denylist_paths`), and — since 0.10.0 — the same error-code semantics
(equal digits, equal meaning) and the same existence redaction (a denied path
reads exactly like a missing one on both surfaces).

They differ in ergonomics, and each operation has a twin:

| Task | `coder::*` (agent-ergonomic) | `shell::fs::*` (byte-level) |
|---|---|---|
| read | `coder::read-file` — inline text, windowed, batched | `shell::fs::read` — streams bytes via channel |
| create | `coder::create-file` — batched inline text | `shell::fs::write` — inline or streamed, modes |
| edit | `coder::update-file` — line ops + regex, post-apply echoes | `shell::fs::sed` — regex replace across files |
| delete | `coder::delete-file` — batched, per-entry errors | `shell::fs::rm` — single path |
| list | `coder::list-folder` / `coder::tree` — paginated, noise-filtered | `shell::fs::ls` — single directory, paginated |
| move | `coder::move` — batched, cross-root copy+delete | `shell::fs::mv` — single path |
| search | `coder::search` — budgeted, context lines | `shell::fs::grep` — raw matches |
| introspect | `coder::info` — mode, roots, caps, globs | `shell::fs::stat` — one path's metadata |

Conventions (hold these when adding functions to either surface):

- **Batching**: `coder::*` operations are batched with per-entry error
  isolation. `shell::fs::*` point operations are single-path (`write` and
  `sed` are the historical exceptions).
- **Naming**: `coder::*` uses verb-noun kebab (`read-file`); `shell::fs::*`
  uses the unix tool name (`read`, `ls`, `mv`). Follow the surface you are
  extending.
- **Errors**: one `{ code, message }` envelope; C/S codes with equal digits
  mean the same failure class (see [Errors](#errors)). Redaction: never let
  a denied path read differently from a missing one.
- **Discovery**: `coder::info` is the agent-facing contract report.
  `shell::config-status` (reload health), `shell::workspace::*` (console
  working-directory picker and the explorer's chunked byte reads) and
  `shell::turns::*` (per-session change history and its `revert`) are
  operator/console control plane, not functions for agents to call.
- **Sandbox**: `shell::fs::*`/`shell::exec` accept `target: sandbox`;
  `coder::*` is host-only.

## Turn history retention

The IDE reconciles its private turn snapshot repositories at startup, after
`session::on-deleted`, and every five minutes. It removes refs that no retained
turn references, and removes a repository when it has no retained snapshots or
other refs. Session records are removed only when `session::get` confirms the
session is absent. A missing workspace alone does not discard its history.
Unavailable session lookups preserve history and are retried; corrupt local
records defer reconciliation, including records that omit the `turns` field.
Lookup failures are limited to three per pass, and subsequent passes resume
after the last checked session. A failed repository is left for retry while
other repositories are processed. Foreign refs and their symbolic target chains
are preserved, including root refs such as a detached `HEAD` and `ORIG_HEAD`.
An unborn `HEAD` does not prevent orphan repository cleanup.

Pruning a turn or changing its root commits the updated record immediately;
background maintenance releases the obsolete refs without adding Git cleanup
to the session update. The worker logs the number of records, refs and
repositories removed, and reports repository failures separately.

`turns.max_blob_bytes` limits the separate pre-image blob store under `objects/`.
It is not a quota for the Git repositories under `repos/`: valid snapshots remain
available for review and revert. Objects released from a shared repository are
reclaimed by Git's normal garbage collection; an orphan repository is removed
with all of its packs and indexes.

The real-engine regression requires Git 2.45 or newer on `PATH` for its
`for-each-ref --include-root-refs` inventory. It checks this capability before
creating fixtures or starting the engine. This is a test-only requirement;
production reconciliation does not use that option.

To run the startup and session-deletion regression with a real engine and worker:

```sh
cargo build --locked --release --bin ide
III_BIN="$(command -v iii)" III_IDE_BIN="$PWD/target/release/ide" \
  cargo test --locked --test turn_retention -- --ignored --nocapture
```

The test starts an isolated engine and uses temporary repositories and a controlled
session catalog. Set `III_IDE_BIN` to the actual binary path if Cargo's target
directory is overridden.

## Observable functions

The worker hosts five event functions for observers (a sixth,
`shell::background::on-changed`, is [the harness's](#background-jobs-in-the-chat-shellbackground)). Each is private (only this worker
calls it) and its handler returns the event it is called with, so its
observers observe the event. iii delivers each call to the observers that
want it.

| Function | Called when | Args | Event |
|---|---|---|---|
| `shell::on-job-finished` | A background job finishes, is killed, or fails. An observer with a `job_id` added after its job finished receives the retained completion once it is accepted, from a call only that observer receives. | `{ job_id? }` | `{ job_id, argv, status, exit_code, started_at_ms, finished_at_ms, duration_ms, stopped_by?, note? }` |
| `shell::servers::on-changed` | The running servers changed. A new observer gets the answer as it is once it is accepted. While somebody observes, the machine is read every 3 seconds, once for all observers; else it is not read at all. A server leaves when it was missing twice, so that a restart doesn't show. An answer that couldn't be sent is sent in the next round, as it is then. Keep the highest `read_at_ms`: two answers can arrive the other way round. No server has its `session_id` or `job_id` here; ask `shell::servers::list` for them. | `{ all? }` | [`{ servers, supported, read_at_ms, localhost? }`](#running-servers-shellservers) |
| `shell::on-changed` | A file or directory under the observed directory changes. | `{ path, include_ignored? }` | `{ path, kind, root, dir, ignored }` |
| `shell::on-git-changed` | The repository `args.path` sits in changes state: HEAD, the index, refs, another worktree, or the repository itself appearing or going (a path in no repository is watched for a `.git`). One call per ~200 ms batch. `.git` is what `shell::on-changed` leaves out. | `{ path }` | `{ path, worktree?, git_dir?, common_dir?, changes: ["head" \| "index" \| "refs" \| "worktrees" \| "repository"] }` |
| `shell::turns::on-changed` | A session's change history (`shell::turns::list`) is stored again: a turn opened or closed, a change recorded. At most one call per session per ~200 ms. | none; filter on `input.session_id` | `{ session_id }` |

An observer of `shell::on-changed` or `shell::on-git-changed` whose `path`
the path policy refuses, or that is not a directory, is rejected with
`INVALID_PATH`; one whose watcher does not start is rejected with
`WATCH_FAILED`.

One observer per consumer pattern:

```ts
// each target receives the Observed envelope; the event is its `output`

// observe one background job, once
iii.observe(
  { function_id: 'shell::on-job-finished', args: { job_id }, capture: ['output'] },
  'builds::on-job-finished',
  { max_fires: 1 },
)

// follow a directory
iii.observe(
  { function_id: 'shell::on-changed', args: { path: '/some/dir' }, capture: ['output'] },
  'indexer::on-file-changed',
)

// follow one session's change history
iii.observe(
  {
    function_id: 'shell::turns::on-changed',
    filters: { 'input.session_id': { $eq: sessionId } },
    capture: ['output'],
  },
  'review::on-turns-changed',
)
```

### Background job completion (`shell::on-job-finished`)

Choose a job ID, observe its completion, then start the job with
`shell::exec_bg` using that same ID. The observer tells you when the job
ends without polling `shell::status`.

`shell::exec_bg` accepts an optional `job_id` on both host and sandbox targets.
It must be a string containing at least one non-whitespace character. Omitting
it or passing `null` generates a `job-<UUID>` ID. A supplied ID is reserved
atomically before the command starts or the sandbox execution request is
sent. If that ID already belongs to a running job or a retained finished job,
the request is rejected without executing the command or changing the
original job.

IDs belong to one worker process. Generate a fresh, globally unique ID for
every execution, even after an older record has been pruned. This field is
not an idempotency key: resubmitting an ID does not resume or return its
original job.

`started_for` is for a page that starts a command for a person, such as a
project's script: the iii session id of the chat to show it with. The command's
server is then listed with that chat, and its agent may stop it
([Running servers](#running-servers-shellservers)). The job isn't the chat's own,
so stopping the chat leaves it running. A call that already comes from a chat keeps
that one, and a sandbox job has none.

The function's args accept one field:

| Field | Type | Default | Meaning |
|---|---|---|---|
| `job_id` | Optional string | Every job | Receive the named job's completion. Omit it to receive future completions of all background jobs in this worker process. |

An observer with a `job_id` also receives the result if its job has already
completed, including a job that finished before `shell::exec_bg` returned.
Once iii accepts the observer, the worker calls the function again with the
retained event and `{ "for_observer": "<observer id>" }` as the call's
metadata, and the function's match hook gives that call to that observer
alone. iii delivers it as it delivers a live completion: as the `Observed`
envelope with the fields the observer's `capture` asks for, through its
filters and firing. Each observer of a job receives its completion once
each time iii adds it, from the live call or from the replay. An observer
without a `job_id` receives future completions only; it does not replay
existing records.

iii removes an observer from this worker when the observing worker's
connection drops, and adds it again when that worker comes back (it
reattaches, or observes again under the same observer id). An observer
added again after its job finished receives the retained completion from a
replay: for the first time when the job ended while its worker was away,
and a second time when it received the completion before the connection
dropped. An observer with `max_fires: 1` ends with its first delivery, so it
receives the completion once.

For a harness agent, generate a new ID, such as `job-` followed by a UUID.
Call `harness::observe` with that ID and wait for it to return before starting
the job. Save its returned `observer_id` for cleanup if execution cannot
start. Omitting `target` notifies the calling session; sibling workers observe
with their own function as the target, as above:

```json
{
  "function_id": "shell::on-job-finished",
  "args": { "job_id": "<new-unique-job-id>" },
  "once": true,
  "lifecycle": { "expires_in_ms": 3600000 }
}
```

Then call `shell::exec_bg` with the same ID and await its response:

```json
{
  "job_id": "<new-unique-job-id>",
  "command": "pnpm",
  "args": ["build"],
  "cwd": "/path/to/project"
}
```

If `shell::exec_bg` fails before starting a job, the function is never called
for that attempted job. Remove the observer by calling `harness::unobserve`
with the saved observer ID:

```json
{ "id": "<returned-observer-id>" }
```

Set `expires_in_ms` to how long the job should take (one hour in this example):
a one-shot observer without it expires after ten minutes. An expiry notification
reports that the observer ended; it is not a job completion event, and the job may
still be running. Observe again to keep waiting: a job that ended in the gap is
replayed while its record remains in memory.

The job can also start first: call `shell::exec_bg` without `job_id`:

```json
{ "command": "pnpm", "args": ["build"], "cwd": "/path/to/project" }
```

Then call `harness::observe` with the generated `job_id` from the response. A
job that already completed is replayed while its record remains in memory:

```json
{
  "function_id": "shell::on-job-finished",
  "args": { "job_id": "<returned-job-id>" },
  "once": true,
  "lifecycle": { "expires_in_ms": 3600000 }
}
```

The completion event contains:

| Field | Type | Meaning |
|---|---|---|
| `job_id` | String | The ID returned by `shell::exec_bg`. |
| `argv` | Array of strings | The command and arguments as spawned. |
| `status` | String | `finished`, `killed`, or `failed`; never `running`. |
| `exit_code` | Integer or `null` | The process exit code, when available. |
| `started_at_ms` | Non-negative integer | Job start time in milliseconds since the Unix epoch. |
| `finished_at_ms` | Non-negative integer | Completion time in milliseconds since the Unix epoch. |
| `duration_ms` | Non-negative integer | Elapsed milliseconds, clamped to zero if the clock moved backwards. |
| `stopped_by` | String, optional | Who ended a `killed` job: `user` (the person, from the Chat, by stopping the session or with `shell::servers::stop`), `agent` (`shell::kill`, `shell::servers::stop-own`) or `timeout`. `restart` when this worker was restarted (below). Absent when nobody asked for it. |
| `note` | String, optional | Only when the person stopped it: that it did not fail, and not to start it again unless they ask. `shell::status` carries both fields too. |

The event excludes stdout and stderr. Read captured output with
`shell::status` using `{ "job_id": "<returned-job-id>" }`.

Replay and output retrieval depend on the job record remaining in this
worker's memory. Finished records are pruned after `job_retention_secs`
(default `3600`, one hour after completion), and a worker restart loses them. A
host job of a chat that was still running at the restart comes back without its
output and with `stopped_by: "restart"`: `killed` when it ended with the worker, also
after a crash ([below](#background-jobs-and-the-worker)), `failed` when it was lost sight of; `stderr` then says whether it may still run. Its
`job_id` can be used again. An observer of that job is notified then, unless the id is in
use again by the time it observes; one that stays observing perhaps hears it a second
time. The chat gets a line that names the program.
Observe and retrieve output within that window; a pruned record cannot be
replayed and `shell::status` returns `S211`. Delivery is best effort, without
retries or a durable event history.

### Background jobs and the worker

A host job that still runs when the worker ends is killed (SIGKILL) with everything
in its process group. On Linux and macOS that also holds when the worker is killed
itself or crashes: a second process, `ide job-guard`, waits for the worker's end and
writes a line for each job it ended to the worker's stderr, with the process number
that the worker's log gives beside the job's id. It goes by that number and by when
the process started, never by a job's id, and knows only what its own worker told it.
What a job's command left running when it ended stays. The guard can't help when it is
killed too, for example by `killall -9 ide`.

### Background jobs in the Chat (`shell::background::*`)

The harness shows the person what a conversation's agents left running
(`iii::background::*`, tech-specs/2026-12-chat-harnesses H26). It asks this
worker, which knows the jobs and their output, by the sessions it stamped on
each `shell::exec_bg`. A `session_id` in the payload counts here only when the
call's metadata names the same session (`__harness_session`, which the harness has
stamped since 1.13.0). Without it the job is not listed, read, stopped or told of
here; it still ends with that session (`shell::kill-session-jobs`), so an older
harness loses nothing. A caller can only say that of the job it starts, never end
another's. The mark is no credential.
An agent can't write it in a call or an observer of its own, nor through `fp` or a
`code-runner` guest, but whatever has its own connection to the engine can: any
worker, a `sandbox-code-runner` guest, a script a command starts.

All four are internal and refused to agents whatever a policy says: `shell::list`
leaves argv out because a command line can hold a secret, and these carry it.

| Function | Answers |
|---|---|
| `shell::background::list { session_ids }` | `{ jobs, now_ms }`: every job of those sessions still kept, running or not. |
| `shell::background::read { session_ids, id, after?, limit? }` | `{ id, state, exit_code?, stopped_by?, rev, from, next, text, more, truncated }`: stdout and stderr as they came, from the byte offset `after` (default: the newest 64 KiB). The last 256 KiB are kept. With `after`, `truncated` says that some of what was asked for is gone; without it, that there is output before `from`, which another read may still have. A sandbox job's output comes when it ends, all of its stdout and then its stderr. |
| `shell::background::stop { session_ids, id }` | `{ id, state: "stopping", via }` at once. `SIGTERM` goes to the job's process group, and `SIGKILL` once nothing runs in it or 3 s later. `via` is `pending` for a stop already on its way, for a sandbox job, which gets no signal (it stays `stopping`, and runs on in its microVM until it ends, its `timeout_ms` or `sandbox::stop`), and for a job whose command ended and left only a process outside its group: no signal reaches that one, and the job ends as `exited`. |
| `shell::background::on-changed` | Observed only: a job, with `change` (`added`, `output`, `state`) and `now_ms`, at most 4 times a second while it only writes. |

A job is `{ id, job_id, session_id, tool_call_id?, command, program, group?, description?,
state, exit_code?, stopped_by?, started_at_ms, ended_at_ms?, stop_requested_at_ms?,
last_line?, bytes, rev }`. `id` is this run's, and `job_id` what `shell::status` and
`shell::on-job-finished` call the job. `state` is `running`, `stopping`, `exited` (with
`exit_code`, 128 + the signal for one a signal ended) or `stopped` (with
`stopped_by`). `rev` goes up with every change. `description` is what the
caller of `shell::exec_bg` said the job is, for the person ("Dev server"), and
`program` the name of what runs, without an argument. `group` names its process
group as `shell::servers::list` does. A job another session owns is `S211`, as one that never was. Jobs live in this
worker's memory: the harness marks as lost those a restart took.

For the agent a job is its command. When the command ends, the job does, at most
10 s later if something it started still holds the output: `shell::status` says
so, `shell::on-job-finished` is called, its slot is free and the host cap is over.
For the person it is what runs. While anything runs in the job's process group
(`npm run dev &`, with its output here or in a file), the job here is `running`,
its output goes on, and Stop, `shell::kill` and the stop of the conversation end
it. If the person did, `shell::status` tells the agent. A worker that stops leaves
it running, and no longer knows it. How many jobs may leave something running has
no limit.

### Live change feed (`shell::on-changed`)

`shell::on-changed` is backed by a system-level directory watch (FSEvents on
macOS, inotify on Linux, via the `notify` crate). An observer names the
directory in its args:

```ts
iii.observe(
  { function_id: 'shell::on-changed', args: { path: '/some/dir' }, capture: ['output'] },
  'my-worker::on-changed',
)
```

Paths the root ignores — git-ignored inside a repository; `data/`,
`config/`, `.iii/`, `node_modules/` and the root `.gitignore` outside one —
are **not delivered** unless the observer also sets `include_ignored: true`.
A watch on a project root would otherwise fire on the engine's own
`data/observability` and `data/session-manager` writes, i.e. on the
observer's own transcript. The workspace UI opts in to count them.

The worker calls the function once per change, and iii delivers the call to
the observers of the watch that saw it. The engine hands each target its
observer's `metadata`; the harness matches a notification to its `__binding` that
way.

Observers of one directory (and `include_ignored` setting) share one
watch: the first starts it, and the watch stops when its last observer is
removed (the console disposes a closed tab's observer). The watch puts one
OS watch on each directory, `.git` and symlinks left out, and gitignored
trees too unless the observer sets `include_ignored: true`. It takes at most
32768 directories (a sixteenth of the host's `fs.inotify.max_user_watches`
when that is less), breadth-first from the root: on a bigger tree, changes
deeper down go unreported and the worker logs a warning once; the observer
is never refused for it. On macOS one recursive FSEvents watch covers the
whole tree instead. `args.path` goes through the same path policy as every
`coder::*` call — jail containment (`fs.host_roots`), the operator denylist,
canonicalization — and must be a directory: watching a tree is a read of
every filename under it, so a path you can't read is a path you can't watch.

The payload is lean — `{ path, kind, root, dir, ignored }` with `kind` ∈
`created | modified | deleted`, `path` relative to the watched `root`,
`dir` true when the path is a directory (an observer that opens files must
skip those; deleted paths can't be probed and report false), and `ignored`
true when git ignores the path (always false outside a repository). An
observer that wants content asks `coder::read-file`; one that wants the
diff asks git.

Semantics:

- **Catches every writer** — an agent calling `coder::*`, a
  `shell::exec` command's side effects, or an editor outside the engine
  entirely. Nothing is coupled to the harness and no other worker is
  involved.
- **Coalesced**: raw OS events storm, so each watcher batches per path
  in a 200 ms window; kinds merge toward the visible outcome (a create
  plus the write that fills it is `created`, a deletion supersedes what
  came before, a create-after-delete is `created`). `.git` internals
  are filtered — the visible outcome arrives as worktree events of its
  own.
- **Best-effort fan-out**: the worker calls the function without waiting
  for a reply; a slow or absent observer never delays anything.

The console explorer page observes this on its browsed root: the tree and
git panels refresh live, a clean active buffer follows the disk (a dirty
one keeps the user's edits), and the last written file follows the
writer into view as a diff — git baseline in a repo, empty baseline for
created files, the page's last-seen content otherwise. Hidden segments,
noise directories (`target`, `node_modules`, `dist`, `build`, …) at any
depth, and build/temp artifact extensions never steal the view.

## Hot-reload

When the `configuration` worker pushes an updated config, the shell worker swaps in the new security policy and fs backend atomically. A few things to know:

- Each call executes against one consistent runtime snapshot; there is no mid-call config change.
- Already-running background jobs are **not** retroactively re-checked when the policy tightens — they continue under the policy that was active when they were spawned.
- A reload that widens the jail (for example, clearing `host_roots`) succeeds but is logged as a privilege change.
- If the incoming config is invalid or unsafe, the worker keeps the last-good runtime and logs an error. The rejection is also surfaced through `shell::config-status` (a `rejected` outcome with a non-zero `rejected_reloads` count), so the divergence between the central store and the policy shell is actually enforcing is detectable instead of silent. Rejections are kept last-good and not retried (re-fetching returns the same bad value), so they will not retry-storm.
- At boot the reconcile against the configuration worker is **fail-closed**: the worker refuses to start (and exposes no functions) if it cannot confirm the authoritative config, so it never serves a possibly stale security policy.

## Errors

Returned error bodies carry a stable `code` field. Denylist rejections come back as a plain message (`command matches denylist: <pattern>`) rather than an S-code.

| Code | Meaning |
|---|---|
| `S200` | In-VM execution failure on a sandbox target. |
| `S210` | Invalid request: non-absolute path, empty command or pattern, bad octal mode, malformed payload, `sandbox.enabled: false` on a sandbox-targeted call, a `cwd` that is not a directory, an `env` key in the dangerous-key denylist, `cwd`/`env`/`stdin` supplied on a sandbox target (host-only), an inline string `content` on a sandbox-targeted `shell::fs::write`, or both single `path`/`content` and `files` on `shell::fs::write`. |
| `S211` | Path not found, permission denied, matched the protected globs, or under `fs.denylist_paths` — ONE code and wording for all four (redaction: a denied path reads exactly like a missing one). Includes a `cwd` that does not exist. |
| `S212` | Wrong file type for the operation (for example, a file where a directory was expected). |
| `S213` | Path already exists. |
| `S214` | Directory not empty (non-recursive `rm`). |
| `S215` | Path (or a per-call `cwd`) escapes the `fs.host_roots` jail — exclusively a confinement escape; denylist and permission-denied fold into `S211`. |
| `S216` | Generic shell-internal failure: host spawn error, channel error, or a bad engine response. |
| `S217` | Invalid regex passed to `grep`/`sed`. |
| `S218` | `fs.max_read_bytes` / `fs.max_write_bytes` cap exceeded. |
| `S220` | Path (or a per-call `cwd`) is inside an allowed root but outside the session's `fs_scope.root` and grants (`workspace` boundary), or an agent's write reaches [what only a person changes](#harness-session-scope-fs_scope). |
| `S222` | A scoped host exec under `fs.exec_confinement: landlock` could not be confined (no Landlock: kernel, seccomp, non-Linux); it did not run. Set `fs.exec_confinement: off` to run unconfined. |
| `S300` | Sandbox VM boot failed (needs a virtualization host: Apple Silicon or `/dev/kvm`). |

Sandbox-forwarded `fs::*`/`exec` errors can also surface engine codes verbatim instead of collapsing to `S216`: `S001`–`S004` (sandbox lifecycle), `S100`–`S102` (image/VM/resource), `S300`, `S400`, and the sandbox router's `S301` (adapter not connected; retryable), `S302` (adapter on another contract major), `S303` (no adapter bound) and `S304` (adapter lacks the operation). Branch on the specific code where relevant; only an unrecognized engine code falls back to `S216`.

## Upgrading to 0.10.0

- **BREAKING: three `coder::*` error codes renumbered** to align with the
  `S2xx` scheme (equal digits now mean the same failure class on both
  surfaces): already-exists `C217` → `C213`; too-large `C213` → `C218`;
  outside-session `C218` → `C220`. Consumers branching on the old numbers
  must update; the approval-gate's jail-scope allowlist ships the matching
  change in the same release wave.
- **BREAKING: `shell::fs::*` existence redaction.** Permission-denied,
  protected-glob (`code.non_accessible_globs`), and `fs.denylist_paths`
  rejections now return `S211` with the same "not found or not accessible"
  wording as a missing path, instead of `S215`. `S215` is now exclusively a
  jail-confinement escape. Callers must not distinguish "missing" from
  "denied" — that distinction was an existence-probing side channel.
- **`coder::*` is permissive when unjailed.** With the explicit opt-in
  (`fs.allow_unjailed: true`, empty `fs.host_roots`) the coder surface now
  follows the same deny-only policy as `shell::fs::*`: absolute paths
  anywhere on the host, the cwd + `/tmp` fallback roots demoted to
  relative-path anchors, and the harness-selected working directory trusted
  as the anchor. `fs.denylist_paths` now applies to `coder::*` in every
  mode. Jailed deployments (explicit `fs.host_roots`) are unchanged.
  `coder::info` reports the effective `mode`.

## Upgrading to 0.8.0

- **BREAKING: `allowlist` removed.** The command allowlist is gone — the
  shell is deny-only now (see [Configure](#configure)); allow/ask policy
  lives entirely in the approval-gate. Any stored config still carrying the
  key, including the inert `allowlist: []` written by older seeds, fails
  closed at boot with a migration hint. Rewrite the stored value to drop it:

  ```ts
  import { registerWorker } from 'iii-sdk'
  const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')
  const { value } = await iii.call({ function_id: 'configuration::get', payload: { id: 'shell' } })
  delete value.allowlist
  await iii.call({ function_id: 'configuration::set', payload: { id: 'shell', value } })
  ```

  If you seed from a `--config` file instead, just delete the `allowlist: []` line.

- **BREAKING (fresh installs only): the fs jail is unjailed by default.** The
  shipped `config.yaml` now sets `fs.allow_unjailed: true` with empty
  `fs.host_roots` — `shell::fs::*` and `shell::exec`'s per-call `cwd` operate
  against the real filesystem by default (see
  [Zero-config default](#zero-config-default)). This only affects a
  genuinely fresh install or a config that gets nulled — an existing
  deployment with an explicit `fs.host_roots` already in its stored config is
  unaffected; the stored value always wins over the seed. To keep the old
  jailed-to-`/tmp` behavior, set it explicitly:

  ```yaml
  fs:
    host_roots: [/tmp]
  ```

- **The per-call `env` override is deny-only.** `env.allow` no longer gates
  which keys `shell::exec`/`exec_bg`'s per-call `env` may set — only the
  hardcoded dangerous-key list does (see [Per-call `cwd`, `env`, and
  `stdin`](#per-call-cwd-env-and-stdin-host-target)). This is a pure
  widening: nothing that worked before now fails, and no stored config needs
  a rewrite. `env.allow` keeps its other job (forwarding when `env.inherit`
  is false) unchanged.

## Upgrading to 0.7.0

- **BREAKING: env config keys renamed and nested.** The top-level `inherit_env`
  and `allowed_env` keys are replaced by one `env` block — no legacy aliases:

  ```yaml
  # 0.6.x                                # 0.7.0
  inherit_env: true                      env:
  allowed_env: [PATH, HOME, LANG]          inherit: true
                                           allow: [PATH, HOME, LANG]
  ```

  The old keys are **rejected at parse** with a migration hint ("config keys
  removed in 0.7.0: `inherit_env` -> `env.inherit` ..."), because serde would
  otherwise ignore them silently and boot with env forwarding OFF. A stored
  configuration value still carrying the old keys makes the worker fail closed
  at boot; rewrite it via `configuration::set` (id `shell`) with the nested
  shape. **Sequencing matters**: update the binary FIRST, then the stored
  value — writing the new shape while 0.6.x is still running makes the old
  worker hot-reload it, ignore the unknown `env` block, and silently stop
  forwarding env until restart. A **half-migration** (nesting the OLD key
  names under the new block, e.g. `env: { inherit_env: true }`) is also
  rejected — `env` denies unknown fields — rather than silently falling back
  to the wider default `allow` list.
  A `--config` seed file carrying any of these removed keys now **aborts
  boot** rather than warning and falling back to the permissive built-in
  seed; only a genuinely missing seed file falls through gracefully.
- **BREAKING: `fs.host_root` (single-root alias) removed.** The 0.6.x
  one-entry alias for the jail root is **rejected at parse** with a migration
  hint ("config key removed in 0.7.0: `fs.host_root` -> `fs.host_roots`
  (one-entry list)"). Replace it with the list form:

  ```yaml
  # 0.6.x                                # 0.7.0
  fs:                                    fs:
    host_root: /srv/app                    host_roots: [/srv/app]
  ```

  Same fail-closed rationale as the env keys: serde would otherwise ignore
  the stale key and the worker would see no jail configured at all.
- **BREAKING: `code.base_path`/`code.base_paths` removed from the schema and
  REJECTED at parse.** They were inert even before removal — the code
  resolver has taken its roots from `fs.host_roots` since the coder merge —
  but this is a hard migration: "never had an effect" is not an exception. A
  stored value still carrying either fails closed with a hint naming both
  keys, same as every other removed key. Set the jail once via
  `fs.host_roots`.
- **The one-shot coder→shell config migration is removed.** 0.7.0 no longer
  folds a legacy standalone-`coder` configuration entry into the `shell`
  value at boot, and the hidden `migrated_from_coder` marker field is
  REJECTED at parse rather than silently tolerated. Boot also no longer
  probes `configuration::get` for the `coder` entry, so the
  "configuration 'coder' not found" WARN retries at startup are gone.
  **Two distinct upgrade scenarios**:
  - An install that ALREADY has a `shell` entry (it went through the fold
    under 0.6.x, so the entry carries `migrated_from_coder: true`) now fails
    closed at 0.7.0 boot with a migration hint, instead of silently parsing
    past the marker.
  - An install with ONLY a standalone `coder` entry and NO `shell` entry at
    all has nothing to reject — it still boots 0.7.0 with the generic
    permissive `/tmp` dev seed for `shell`, silently, because there is no
    stored `shell` value to fail closed on. The old `coder` roots and
    protected globs are NOT carried over. Boot 0.6.x once first (it performs
    the migration and writes the `shell` entry) before upgrading to 0.7.0 to
    avoid this.
- **`--version` added**, and `--url`/`III_URL` and `RUST_LOG` are now
  documented (see [Running](#running)).
- **Unreachable-engine boot is loud**: one ERROR naming the host/port and the
  fix hint, instead of only the SDK's silent retry WARNs. The probe runs
  detached so it never delays boot.
- **Every config field now carries a schema description**, so the console
  configuration UI documents each knob inline.
- **Command-shaped denylist patterns tolerate a wrapper prefix**
  (`sudo`/`doas`/`nohup`/`env`/`timeout [duration]`, optionally
  path-qualified): `sudo shutdown -h now` trips the tripwire again.

## Upgrading to 0.4.0

0.4.0 is a breaking release. Migrating from 0.3.x:

- **`shell::fs::chmod` response field renamed** `updated` → `entries_changed`; read `entries_changed`. Inbound legacy `{ updated }` from an older engine still deserializes (serde alias), but new consumers should read `entries_changed`.
- **`mkdir`/`rm`/`mv` gained structured fields** (`path`/`already_existed`, `path`/`was_present`, `src`/`dst`/`overwrote`) alongside the original boolean. Additive: existing readers of `created`/`removed`/`moved` keep working.
- **Configuration moved to the central `configuration` worker** (database-style) with hot-reload. `--config` is now a first-boot seed only; the live value from the configuration worker wins once an entry exists. `--manifest` was removed (the interface is collected live).
- **New read-only `shell::config-status`** reports the last hot-reload outcome. Operator/automation only; it is denied to agents.
- **Error envelope: the S-code is now the top-level wire `code`.** Every S-coded failure returns `{ "code": "S211", "message": "no such job: ..." }` with the S-code as the top-level `code`. Previously the code was buried — handlers returned the `{code,message}` JSON stringified into `message` under the generic `invocation_failed` code. Consumers that branched on `code == "invocation_failed"` or parsed the embedded JSON out of the message must update to read `error.code` directly.
- **Host background jobs are unbounded by default.** A host-targeted `shell::exec_bg` job runs until it exits or `shell::kill` terminates it — long installs, builds, dev-servers, and tails are not killed. To force-kill a runaway host bg job, set a positive `max_bg_timeout_ms` (new operator config field, default `0` = unbounded; separate from `max_timeout_ms`, which bounds foreground `shell::exec`); a job that exceeds it is killed and its status becomes `killed`. Sandbox jobs still honor `timeout_ms`.
- **Per-call `env` denylist broadened.** The always-rejected key set now includes `HOME` and loader/lookup-path keys (`LD_*`, `DYLD_*`, `GCONV_PATH`, …) **and** interpreter/shell startup-file keys (`BASH_ENV`, `ENV`, `PYTHONSTARTUP`, `PERL5OPT`, `RUBYOPT`, `NODE_OPTIONS`). These are rejected even if listed in `allowed_env`. `LD_*`/`DYLD_*` are matched by family prefix, so a loader variable not in the explicit list is still rejected. Note that `HOME` is in the default `allowed_env` for the worker's own forwarded env but is **not** settable per-call.
- **Sandbox-forwarded fs/exec errors can now surface engine S-codes** that 0.3.7 collapsed to `S216` — e.g. `S001`–`S004` (lifecycle), `S100`–`S102` (image/VM), `S300`, and `S400`. Branch on the specific code where relevant.

## Troubleshooting

- **`fs.host_roots is empty ... refusing to start unjailed`**: set `fs.host_roots` to at least one directory, or set `fs.allow_unjailed: true`.
- **`S215 path escapes the fs jail roots` on a path inside the jail**: a symlink in the path resolves outside the jail. Resolve it yourself, or move the target inside a jail root.
- **`S300` on a sandbox target**: the host cannot boot microVMs. Sandbox execution requires Apple Silicon or `/dev/kvm`.
- **Worker never connects**: the engine is not running or not bound on the configured `--url`. Start the engine first; the default WebSocket port is 49134.
- **`config keys removed in 0.7.0: ...` at boot or on reload**: the seed file or the stored configuration value still uses the 0.6.x `inherit_env`/`allowed_env` keys (nest them under `env:` as `inherit`/`allow`) or the single-root `fs.host_root` alias (use `fs.host_roots: [<path>]`) — see [Upgrading to 0.7.0](#upgrading-to-070).
- **`` `allowlist` (removed in 0.8.0, no replacement) `` at boot or on reload**: the seed file or the stored configuration value still carries the removed `allowlist` key (even an empty `allowlist: []` trips this) — see [Upgrading to 0.8.0](#upgrading-to-080) for the fix.
- **A relative path (including `~`) passed to `shell::fs::*`/`cwd` behaves unexpectedly**: paths are never shell-expanded. `~` is not resolved to your home directory — when jailed, a relative path (including one starting with `~`) resolves against the primary `fs.host_roots` entry, so `~/foo` is interpreted as a path literally named `~` under that root, not your home directory; when unjailed, only absolute paths are accepted at all, so a relative path (including `~/foo`) is rejected outright. Pass an absolute, already-expanded path instead.

For the threat model, streaming wire shapes, and contributor build steps, see [ARCHITECTURE.md](ARCHITECTURE.md).

## License

Apache 2.0 — see [LICENSE](https://github.com/iii-hq/workers/blob/main/LICENSE).
